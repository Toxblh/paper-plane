//! Who may run a video decoder right now.
//!
//! Every inline video (a GIF, a video note, a video sticker, a video played in
//! its bubble) is a `gtk::MediaFile`, which is a GStreamer pipeline with its
//! own threads and buffers. This module keeps their number bounded:
//!
//! - at most [`activity::max_playing_videos`] play at once, the ones that are
//!   most visible in their scrolled view; the others show a still frame;
//! - nothing plays in a window nobody looks at ([`activity::should_animate`]),
//!   and nothing starts by itself while saving power
//!   ([`activity::autoplay_media`]);
//! - a pipeline that lost its turn is paused at once and released (dropped,
//!   which takes it to the NULL state and frees the decoder) after
//!   [`RELEASE_GRACE`]; its last frame stays on screen.
//!
//! Widgets use [`GatedMedia`]: give it the file with [`GatedMedia::set_source`],
//! call [`GatedMedia::attach`] on `map` and [`GatedMedia::detach`] on `unmap`.
//! The lower level is [`request`], which only hands out the turns.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::rc::Weak;
use std::time::Duration;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;

use crate::ui::activity;
use crate::utils;

/// How long a paused pipeline is kept before it is released. Long enough to
/// scroll a little back and forth or to glance at another window without
/// building the pipeline again, short enough that decoders do not pile up.
pub(crate) const RELEASE_GRACE: Duration = Duration::from_secs(3);

/// Scrolling re-ranks the candidates at most this often.
const SCROLL_REBALANCE_INTERVAL: Duration = Duration::from_millis(150);

/// How often a widget that has no size yet (it was mapped but not laid out)
/// is looked at again before it is left for the next scroll.
const MAX_LAYOUT_RETRIES: u8 = 20;

/// The part of a widget that has to be inside its scrolled view to play.
const MIN_VISIBLE: f32 = 0.2;
/// The same for one that plays already, so that it does not flicker at the edge.
const MIN_VISIBLE_PLAYING: f32 = 0.1;
/// What a playing candidate is worth in the ranking, against swapping two
/// candidates back and forth while they are about equally visible.
const PLAYING_BONUS: f32 = 0.2;
/// How much the distance from the centre of the view counts.
const DISTANCE_WEIGHT: f32 = 0.3;

/// Why a widget wants to play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Priority {
    /// It would start by itself (a GIF, a video note, a sticker).
    Autoplay,
    /// The user asked for it: it plays whatever the cap and the power saving
    /// say, as long as it is on screen, and counts against the cap.
    Requested,
}

/// One widget that wants to play, as the ranking sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub(crate) id: u64,
    pub(crate) requested: bool,
    pub(crate) playing: bool,
    /// Part of the widget inside its scrolled view, 0 to 1.
    pub(crate) visible: f32,
    /// Distance of its centre from the centre of the view: 0 in the middle,
    /// 1 at the edge or beyond.
    pub(crate) distance: f32,
}

impl Candidate {
    fn is_eligible(&self) -> bool {
        let min = if self.playing {
            MIN_VISIBLE_PLAYING
        } else {
            MIN_VISIBLE
        };
        self.visible >= min
    }

    fn score(&self) -> f32 {
        let bonus = if self.playing { PLAYING_BONUS } else { 0.0 };
        self.visible - DISTANCE_WEIGHT * self.distance.clamp(0.0, 1.0) + bonus
    }
}

/// Chooses who plays: every requested candidate that is on screen, then the
/// best ranked autoplay candidates up to `cap` in total (none when `autoplay`
/// is off). Returns the ids in ranking order.
pub(crate) fn select(candidates: &[Candidate], cap: usize, autoplay: bool) -> Vec<u64> {
    let mut granted: Vec<u64> = candidates
        .iter()
        .filter(|candidate| candidate.requested && candidate.is_eligible())
        .map(|candidate| candidate.id)
        .collect();
    if !autoplay {
        return granted;
    }

    let mut rest: Vec<&Candidate> = candidates
        .iter()
        .filter(|candidate| !candidate.requested && candidate.is_eligible())
        .collect();
    rest.sort_by(|a, b| {
        b.score()
            .total_cmp(&a.score())
            // Older first: a stable order for equal candidates.
            .then(a.id.cmp(&b.id))
    });
    let free = cap.saturating_sub(granted.len());
    granted.extend(rest.into_iter().take(free).map(|candidate| candidate.id));
    granted
}

type GrantCallback = Rc<dyn Fn(bool)>;

struct Entry {
    id: u64,
    widget: glib::WeakRef<gtk::Widget>,
    priority: Cell<Priority>,
    granted: Cell<bool>,
    callback: GrantCallback,
    /// Rankings that found the widget without a size.
    layout_retries: Cell<u8>,
    /// The adjustments of the scrolled view around the widget.
    scroll: RefCell<Vec<(glib::WeakRef<gtk::Adjustment>, glib::SignalHandlerId)>>,
}

#[derive(Default)]
struct Registry {
    entries: RefCell<Vec<Rc<Entry>>>,
    next_id: Cell<u64>,
    idle_pending: Cell<bool>,
    scroll_pending: Cell<bool>,
    activity: RefCell<Option<activity::Subscription>>,
}

thread_local! {
    static REGISTRY: Registry = Registry::default();
}

/// A place in the queue for a decoder. Dropping it leaves the queue.
#[must_use = "dropping the slot gives it up"]
pub(crate) struct Slot(u64);

impl Slot {
    /// Changes why the widget wants to play.
    pub(crate) fn set_priority(&self, priority: Priority) {
        let changed = REGISTRY.with(|registry| {
            registry
                .entries
                .borrow()
                .iter()
                .find(|entry| entry.id == self.0)
                .is_some_and(|entry| entry.priority.replace(priority) != priority)
        });
        if changed {
            schedule_rebalance();
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let _ = REGISTRY.try_with(|registry| {
            let entry = {
                let mut entries = registry.entries.borrow_mut();
                entries
                    .iter()
                    .position(|entry| entry.id == self.0)
                    .map(|index| entries.remove(index))
            };
            if let Some(entry) = entry {
                for (adjustment, handler) in entry.scroll.take() {
                    if let Some(adjustment) = adjustment.upgrade() {
                        adjustment.disconnect(handler);
                    }
                }
                schedule_rebalance();
            }
        });
    }
}

/// Asks for a turn for `widget`, which must be in its window already (call
/// it from `map`). `on_grant(true)` is called when it may play and
/// `on_grant(false)` when it has to stop; never from inside this call, and
/// the first call is `true` (a new slot starts without a turn).
pub(crate) fn request(
    widget: &impl IsA<gtk::Widget>,
    priority: Priority,
    on_grant: impl Fn(bool) + 'static,
) -> Slot {
    let widget = widget.as_ref();
    REGISTRY.with(|registry| {
        if registry.activity.borrow().is_none() {
            let subscription = activity::connect_changed(schedule_rebalance);
            registry.activity.replace(Some(subscription));
        }

        let scroll: Vec<_> = widget
            .ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>()
            .map(|scrolled| {
                [scrolled.vadjustment(), scrolled.hadjustment()]
                    .into_iter()
                    .flat_map(|adjustment| {
                        // Scrolling, and content that grows or shrinks around
                        // the widget.
                        let scrolled =
                            adjustment.connect_value_changed(|_| schedule_scroll_rebalance());
                        let resized = adjustment.connect_changed(|_| schedule_scroll_rebalance());
                        [
                            (adjustment.downgrade(), scrolled),
                            (adjustment.downgrade(), resized),
                        ]
                    })
                    .collect()
            })
            .unwrap_or_default();

        let id = registry.next_id.get();
        registry.next_id.set(id + 1);
        registry.entries.borrow_mut().push(Rc::new(Entry {
            id,
            widget: widget.downgrade(),
            priority: Cell::new(priority),
            granted: Cell::new(false),
            callback: Rc::new(on_grant),
            layout_retries: Cell::new(0),
            scroll: RefCell::new(scroll),
        }));
        schedule_rebalance();
        Slot(id)
    })
}

fn schedule_rebalance() {
    let _ = REGISTRY.try_with(|registry| {
        if registry.idle_pending.replace(true) {
            return;
        }
        glib::idle_add_local_once(|| {
            REGISTRY.with(|registry| registry.idle_pending.set(false));
            rebalance();
        });
    });
}

fn schedule_scroll_rebalance() {
    REGISTRY.with(|registry| {
        if registry.scroll_pending.replace(true) {
            return;
        }
        glib::timeout_add_local_once(SCROLL_REBALANCE_INTERVAL, || {
            REGISTRY.with(|registry| registry.scroll_pending.set(false));
            rebalance();
        });
    });
}

/// Where `widget` is in its scrolled view (or its window, when it is in
/// none): the visible part of its area and the distance from the centre.
/// `None` while it has no size (mapped, but not laid out yet).
fn placement(widget: &gtk::Widget) -> Option<(f32, f32)> {
    let container = widget
        .ancestor(gtk::ScrolledWindow::static_type())
        .or_else(|| widget.root().map(|root| root.upcast()));
    let Some(container) = container else {
        return Some((1.0, 0.0));
    };
    let bounds = widget.compute_bounds(&container)?;
    let (width, height) = (container.width() as f32, container.height() as f32);
    if bounds.width() <= 0.0 || bounds.height() <= 0.0 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let view = graphene::Rect::new(0.0, 0.0, width, height);
    let visible = view.intersection(&bounds).map_or(0.0, |shown| {
        (shown.width() * shown.height()) / (bounds.width() * bounds.height())
    });
    let center = bounds.center();
    let dx = (center.x() - width / 2.0) / (width / 2.0);
    let dy = (center.y() - height / 2.0) / (height / 2.0);
    Some((visible, dx.abs().max(dy.abs()).min(1.0)))
}

fn rebalance() {
    let entries: Vec<Rc<Entry>> = REGISTRY.with(|registry| registry.entries.borrow().clone());
    if entries.is_empty() {
        return;
    }

    let candidates: Vec<Candidate> = entries
        .iter()
        .filter_map(|entry| {
            let widget = entry.widget.upgrade()?;
            if !activity::should_animate(&widget) {
                return None;
            }
            let Some((visible, distance)) = placement(&widget) else {
                // Not laid out yet: look again shortly, a few times.
                let retries = entry.layout_retries.get();
                if retries < MAX_LAYOUT_RETRIES {
                    entry.layout_retries.set(retries + 1);
                    schedule_scroll_rebalance();
                }
                return None;
            };
            entry.layout_retries.set(0);
            Some(Candidate {
                id: entry.id,
                requested: entry.priority.get() == Priority::Requested,
                playing: entry.granted.get(),
                visible,
                distance,
            })
        })
        .collect();
    let granted = select(
        &candidates,
        activity::max_playing_videos(),
        activity::autoplay_media(),
    );

    // Stop the losers first, so that the cap also holds in between.
    let mut changes: Vec<(GrantCallback, bool)> = Vec::new();
    for wanted in [false, true] {
        for entry in &entries {
            let grant = granted.contains(&entry.id);
            if grant == wanted && entry.granted.replace(grant) != grant {
                changes.push((entry.callback.clone(), grant));
            }
        }
    }
    for (callback, grant) in changes {
        callback(grant);
    }
}

type MediaHook = Box<dyn Fn(&gtk::MediaFile)>;

struct Inner {
    widget: glib::WeakRef<gtk::Widget>,
    /// Puts a paintable (the playing media, or its last frame) on screen.
    show: Box<dyn Fn(&gdk::Paintable)>,
    path: RefCell<Option<String>>,
    looped: Cell<bool>,
    priority: Cell<Priority>,
    media: RefCell<Option<gtk::MediaFile>>,
    slot: RefCell<Option<Slot>>,
    release: RefCell<Option<glib::SourceId>>,
    /// Called for every pipeline built for the source.
    configure: RefCell<Option<MediaHook>>,
    /// Called after the pipeline was released.
    on_released: RefCell<Option<Box<dyn Fn()>>>,
}

/// A looping (or one-shot) muted video that plays only while it has a turn.
///
/// It owns the `gtk::MediaFile`: built when the turn comes, paused when it is
/// lost, released [`RELEASE_GRACE`] later with its last frame left on screen.
/// The widget only says what to play and when it is mapped.
pub(crate) struct GatedMedia(Rc<Inner>);

impl std::fmt::Debug for GatedMedia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatedMedia")
            .field("path", &self.0.path.borrow())
            .field("has_media", &self.0.media.borrow().is_some())
            .finish()
    }
}

impl GatedMedia {
    /// `widget` is what is ranked by visibility; `show` displays a paintable
    /// in it and must not keep the widget alive.
    pub(crate) fn new(
        widget: &impl IsA<gtk::Widget>,
        show: impl Fn(&gdk::Paintable) + 'static,
    ) -> Self {
        Self(Rc::new(Inner {
            widget: widget.as_ref().downgrade(),
            show: Box::new(show),
            path: RefCell::new(None),
            looped: Cell::new(true),
            priority: Cell::new(Priority::Autoplay),
            media: RefCell::new(None),
            slot: RefCell::new(None),
            release: RefCell::new(None),
            configure: RefCell::new(None),
            on_released: RefCell::new(None),
        }))
    }

    /// Sets a hook that sees every pipeline built for the source, to connect
    /// to its signals.
    pub(crate) fn set_configure(&self, configure: impl Fn(&gtk::MediaFile) + 'static) {
        self.0.configure.replace(Some(Box::new(configure)));
    }

    /// Sets a hook called after the pipeline was released while the source
    /// was kept (the turn was lost for longer than the grace).
    pub(crate) fn set_on_released(&self, on_released: impl Fn() + 'static) {
        self.0.on_released.replace(Some(Box::new(on_released)));
    }

    /// The file to play, replacing any previous one. Playback starts when
    /// the widget is attached and gets its turn.
    pub(crate) fn set_source(&self, path: &str, looped: bool, priority: Priority) {
        self.clear();
        self.0.path.replace(Some(path.to_owned()));
        self.0.looped.set(looped);
        self.0.priority.set(priority);
    }

    pub(crate) fn has_source(&self) -> bool {
        self.0.path.borrow().is_some()
    }

    /// The pipeline, while there is one (playing or paused).
    pub(crate) fn media(&self) -> Option<gtk::MediaFile> {
        self.0.media.borrow().clone()
    }

    pub(crate) fn priority(&self) -> Priority {
        self.0.priority.get()
    }

    pub(crate) fn set_priority(&self, priority: Priority) {
        self.0.priority.set(priority);
        if let Some(slot) = self.0.slot.borrow().as_ref() {
            slot.set_priority(priority);
        }
    }

    /// Forgets the source and releases the pipeline at once.
    pub(crate) fn clear(&self) {
        let inner = &self.0;
        inner.slot.take();
        inner.cancel_release();
        inner.path.take();
        if let Some(media) = inner.media.take() {
            utils::retire_media(&media);
        }
    }

    /// The widget is mapped: queue for a turn.
    pub(crate) fn attach(&self) {
        let inner = &self.0;
        if inner.path.borrow().is_none() || inner.slot.borrow().is_some() {
            return;
        }
        let Some(widget) = inner.widget.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(inner);
        let slot = request(&widget, inner.priority.get(), move |granted| {
            if let Some(inner) = weak.upgrade() {
                Inner::on_grant(&inner, granted);
            }
        });
        inner.slot.replace(Some(slot));
    }

    /// The widget is unmapped: leave the queue and pause. The pipeline is
    /// released after the grace unless the widget is attached and gets a
    /// turn again before that.
    pub(crate) fn detach(&self) {
        let inner = &self.0;
        inner.slot.take();
        let media = inner.media.borrow().clone();
        if let Some(media) = media {
            media.pause();
            Inner::schedule_release(inner);
        }
    }
}

impl Drop for GatedMedia {
    fn drop(&mut self) {
        self.clear();
    }
}

impl Inner {
    fn cancel_release(&self) {
        if let Some(source) = self.release.take() {
            source.remove();
        }
    }

    fn on_grant(inner: &Rc<Self>, granted: bool) {
        if !granted {
            let media = inner.media.borrow().clone();
            if let Some(media) = media {
                media.pause();
                Self::schedule_release(inner);
            }
            return;
        }

        inner.cancel_release();
        let existing = inner.media.borrow().clone();
        let media = match existing {
            Some(media) => media,
            None => {
                let Some(path) = inner.path.borrow().clone() else {
                    return;
                };
                let media = gtk::MediaFile::for_filename(&path);
                media.set_muted(true);
                media.set_loop(inner.looped.get());
                // Swap the still for the video once there is a frame to show.
                let weak: Weak<Self> = Rc::downgrade(inner);
                let show_when_prepared = move |media: &gtk::MediaFile| {
                    if media.is_prepared()
                        && let Some(inner) = weak.upgrade()
                        && inner.media.borrow().as_ref() == Some(media)
                    {
                        (inner.show)(media.upcast_ref());
                    }
                };
                media.connect_prepared_notify(show_when_prepared.clone());
                inner.media.replace(Some(media.clone()));
                if let Some(configure) = inner.configure.borrow().as_ref() {
                    configure(&media);
                }
                show_when_prepared(&media);
                media
            }
        };
        media.play();
    }

    fn schedule_release(inner: &Rc<Self>) {
        if inner.release.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(inner);
        let source = glib::timeout_add_local_once(RELEASE_GRACE, move || {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            inner.release.take();
            let Some(media) = inner.media.take() else {
                return;
            };
            // Keep the last frame instead of the pipeline.
            if media.is_prepared() {
                (inner.show)(&media.current_image());
            }
            utils::retire_media(&media);
            let on_released = inner.on_released.borrow();
            if let Some(on_released) = on_released.as_ref() {
                on_released();
            }
        });
        inner.release.replace(Some(source));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(id: u64, visible: f32, distance: f32) -> Candidate {
        Candidate {
            id,
            requested: false,
            playing: false,
            visible,
            distance,
        }
    }

    #[test]
    fn the_cap_bounds_autoplay() {
        let candidates = [
            candidate(1, 1.0, 0.8),
            candidate(2, 1.0, 0.1),
            candidate(3, 1.0, 0.4),
        ];
        // The two nearest to the centre of the view.
        assert_eq!(select(&candidates, 2, true), [2, 3]);
        assert_eq!(select(&candidates, 1, true), [2]);
        assert_eq!(select(&candidates, 0, true), Vec::<u64>::new());
        assert_eq!(select(&candidates, 6, true), [2, 3, 1]);
    }

    #[test]
    fn more_visible_wins() {
        let candidates = [candidate(1, 0.3, 0.5), candidate(2, 1.0, 0.5)];
        assert_eq!(select(&candidates, 1, true), [2]);
    }

    #[test]
    fn barely_visible_does_not_play() {
        let candidates = [candidate(1, 0.05, 0.9), candidate(2, 0.0, 1.0)];
        assert!(select(&candidates, 4, true).is_empty());
        // One that plays already keeps going a little further out.
        let playing = Candidate {
            playing: true,
            ..candidate(3, 0.15, 0.9)
        };
        assert_eq!(select(&[playing], 4, true), [3]);
        assert!(select(&[candidate(3, 0.15, 0.9)], 4, true).is_empty());
    }

    #[test]
    fn a_playing_candidate_is_not_swapped_for_an_equal_one() {
        let playing = Candidate {
            playing: true,
            ..candidate(2, 0.9, 0.5)
        };
        let candidates = [candidate(1, 1.0, 0.5), playing];
        assert_eq!(select(&candidates, 1, true), [2]);
        // A clearly better one takes over.
        let fading = Candidate {
            playing: true,
            ..candidate(2, 0.3, 0.9)
        };
        assert_eq!(select(&[candidate(1, 1.0, 0.1), fading], 1, true), [1]);
    }

    #[test]
    fn requested_plays_first_and_counts() {
        let requested = Candidate {
            requested: true,
            ..candidate(3, 0.5, 0.9)
        };
        let candidates = [candidate(1, 1.0, 0.0), candidate(2, 1.0, 0.2), requested];
        assert_eq!(select(&candidates, 2, true), [3, 1]);
        // Requested ones are not bounded by the cap.
        assert_eq!(select(&candidates, 0, true), [3]);
    }

    #[test]
    fn no_autoplay_leaves_only_requested() {
        let requested = Candidate {
            requested: true,
            ..candidate(2, 1.0, 0.0)
        };
        let candidates = [candidate(1, 1.0, 0.0), requested];
        assert_eq!(select(&candidates, 4, false), [2]);
        assert!(select(&candidates[..1], 4, false).is_empty());
    }

    #[test]
    fn equal_candidates_keep_their_order() {
        let candidates = [
            candidate(5, 1.0, 0.3),
            candidate(4, 1.0, 0.3),
            candidate(6, 1.0, 0.3),
        ];
        assert_eq!(select(&candidates, 2, true), [4, 5]);
    }
}
