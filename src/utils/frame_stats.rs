//! Frame statistics in the log, for judging smoothness on a device nobody
//! can look at (a phone with a real account: no screenshots, only counters).
//!
//! Off by default and free then: nothing is connected. Switched on by
//! `PAPER_PLANE_FRAME_STATS=1` in the environment, or at run time by the
//! `frame-stats` application action (Devel builds only), which is reachable
//! over D-Bus like the automation bridge:
//!
//! ```sh
//! gdbus call --session --dest io.github.toxblh.Strizh.Devel \
//!   --object-path /io/github/toxblh/Strizh/Devel \
//!   --method org.gtk.Actions.Activate frame-stats '[<true>]' '{}'
//! ```
//!
//! While on, every window's `GdkFrameClock` is watched. Lines go to stderr
//! (the journal, for an app started from the shell), prefixed `frame-stats:`:
//!
//! - once per window, when it starts being watched: `env ...` with the GSK
//!   renderer, the GDK backend, GL vendor / renderer / version, the DRM
//!   drivers, scale, surface size, the monitor's refresh rate, GTK and
//!   libadwaita versions, and the `low-gfx` / `narrow` classes;
//! - every [`PERIOD`] in which at least [`MIN_FRAMES`] frames were painted:
//!   one line of numbers, see [`format_line`].
//!
//! What the numbers are:
//!
//! - `ivl_ms`: the time between two painted frames, from the frame clock's
//!   frame time. With a 60 Hz screen a smooth animation is 16.7 everywhere;
//!   33 is one missed refresh. An interval over [`GAP_MS`] is not an
//!   animation frame (nothing asked for a frame in between): it is counted
//!   in `gaps` and left out of the other numbers.
//! - `work_ms`: what the main thread spent inside the frame, from
//!   `before-paint` to `after-paint` (tick callbacks, style, layout,
//!   snapshot, the renderer's command submission). `draw_ms` is the part
//!   after layout (snapshot and render). Neither includes the time the GPU
//!   needs to execute the commands.
//!
//!   Long intervals with short work mean the GPU (or the compositor) does
//!   not keep up; long work means our process is the slow part; long
//!   intervals with short work *and* `kind=single` mean the main loop was
//!   busy outside the frame (a decode or a model update between frames).
//! - `layouts`: frames that ran a layout pass.
//! - `kind`: what most frames of the period were. `transition`: within
//!   [`TRANSITION_MS`] of a change of the visible page or dialog; `scroll`:
//!   a scrolled window moved since the previous frame; `anim`: another frame
//!   followed the previous one directly; `single`: a frame on its own.
//! - `page`: `list`, `chat` (one pane), `both` (two panes), `dialog:<type>`
//!   or `window:<type>` for a secondary window. Type names only: nothing
//!   from the account is ever logged.
//!
//! `PAPER_PLANE_FRAME_STATS=2` (or the `frame-stats-nodes` action, for one
//! line now) adds `frame-stats: nodes ...` after each line: what the window's
//! render node tree is made of, see [`NodeCounts`]. Building it costs about
//! one frame's snapshot, outside the measured frames.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

use crate::config;

/// How often a line is written while frames are painted.
pub(crate) const PERIOD: Duration = Duration::from_secs(5);
/// A period with fewer frames than this is dropped.
pub(crate) const MIN_FRAMES: usize = 5;
/// A longer interval between two frames is idle time, not a slow frame.
pub(crate) const GAP_MS: f64 = 250.0;
/// How long after a page or dialog change frames count as its transition.
pub(crate) const TRANSITION_MS: f64 = 600.0;
/// How often the scrolled windows of a window are looked up again.
const RESCAN_US: i64 = 1_000_000;

/// The value below which `q` (0..=1) of the sorted values lie: the smallest
/// value with at least that share of the values at or below it ("nearest
/// rank"). 0 for no values.
pub(crate) fn percentile(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (q.clamp(0.0, 1.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

/// Mean, percentiles and extremes of a set of durations in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Summary {
    pub(crate) count: usize,
    pub(crate) mean: f64,
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) p99: f64,
    pub(crate) max: f64,
    pub(crate) over_20: usize,
    pub(crate) over_34: usize,
}

impl Summary {
    /// Sorts `values` in place.
    pub(crate) fn of(values: &mut [f64]) -> Self {
        values.sort_by(f64::total_cmp);
        let count = values.len();
        if count == 0 {
            return Self::default();
        }
        Self {
            count,
            mean: values.iter().sum::<f64>() / count as f64,
            p50: percentile(values, 0.5),
            p95: percentile(values, 0.95),
            p99: percentile(values, 0.99),
            max: values[count - 1],
            over_20: values.iter().filter(|value| **value > 20.0).count(),
            over_34: values.iter().filter(|value| **value > 34.0).count(),
        }
    }
}

/// What a frame was painted for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Transition,
    Scroll,
    Anim,
    Single,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Transition, Kind::Scroll, Kind::Anim, Kind::Single];

    fn name(self) -> &'static str {
        match self {
            Kind::Transition => "transition",
            Kind::Scroll => "scroll",
            Kind::Anim => "anim",
            Kind::Single => "single",
        }
    }
}

/// Classifies a frame. `since_page_change_ms` is the time since the visible
/// page or dialog last changed, `interval_ms` the time since the previous
/// frame (`None` for the first one).
pub(crate) fn classify(
    since_page_change_ms: Option<f64>,
    scrolled: bool,
    interval_ms: Option<f64>,
    refresh_ms: f64,
) -> Kind {
    if since_page_change_ms.is_some_and(|ms| ms <= TRANSITION_MS) {
        Kind::Transition
    } else if scrolled {
        Kind::Scroll
    } else if interval_ms.is_some_and(|ms| ms <= consecutive_limit(refresh_ms)) {
        Kind::Anim
    } else {
        Kind::Single
    }
}

/// Up to which interval a frame counts as following the previous one
/// directly: three refresh cycles (two missed ones), 50 ms when the refresh
/// interval is unknown.
fn consecutive_limit(refresh_ms: f64) -> f64 {
    if refresh_ms > 0.0 {
        refresh_ms * 3.0 + 1.0
    } else {
        50.0
    }
}

/// The frames of one period.
#[derive(Debug, Default)]
pub(crate) struct Period {
    intervals: Vec<f64>,
    work: Vec<f64>,
    draw: Vec<f64>,
    gaps: usize,
    layouts: usize,
    kinds: [usize; 4],
    /// Frames that took longer than [`BUDGET_MS`], by the part that took
    /// most of them: before the drawing (tick callbacks, style validation
    /// and layout: a tick callback added after this watcher runs after its
    /// mark for the update, so the two are not told apart), and the
    /// drawing (snapshot and the renderer).
    over_budget: [usize; 2],
}

/// What a frame may take on a 240 Hz display, in ms.
pub(crate) const BUDGET_MS: f64 = 4.0;

impl Period {
    pub(crate) fn frames(&self) -> usize {
        self.work.len()
    }

    /// Adds a frame: the interval to the previous one (if any), the time
    /// spent in it, the part of that after layout, whether it had a layout
    /// pass, and its kind.
    pub(crate) fn push(
        &mut self,
        interval_ms: Option<f64>,
        work_ms: f64,
        draw_ms: f64,
        layout: bool,
        kind: Kind,
    ) {
        if work_ms > BUDGET_MS {
            self.over_budget[usize::from(draw_ms > work_ms - draw_ms)] += 1;
        }
        match interval_ms {
            Some(ms) if ms > GAP_MS => self.gaps += 1,
            Some(ms) => self.intervals.push(ms),
            None => (),
        }
        self.work.push(work_ms);
        self.draw.push(draw_ms);
        self.layouts += usize::from(layout);
        self.kinds[Kind::ALL.iter().position(|k| *k == kind).unwrap_or(0)] += 1;
    }

    /// The kind most frames had; ties go to the first of transition, scroll,
    /// anim, single.
    pub(crate) fn main_kind(&self) -> Kind {
        let mut best = 0;
        for index in 1..self.kinds.len() {
            if self.kinds[index] > self.kinds[best] {
                best = index;
            }
        }
        Kind::ALL[best]
    }
}

/// The line for one period. `tail` is appended as it is (page and classes).
pub(crate) fn format_line(period: &mut Period, refresh_ms: f64, tail: &str) -> String {
    let frames = period.frames();
    let kind = period.main_kind();
    let ivl = Summary::of(&mut period.intervals);
    let work = Summary::of(&mut period.work);
    let draw = Summary::of(&mut period.draw);
    let kinds = Kind::ALL
        .iter()
        .zip(period.kinds)
        .map(|(kind, count)| format!("{}:{count}", kind.name()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "frame-stats: kind={} frames={frames} ivl_ms mean={:.1} p50={:.1} p95={:.1} p99={:.1} \
         max={:.1} over20={} over34={} gaps={} work_ms p50={:.1} p95={:.1} max={:.1} \
         draw_ms p50={:.1} p95={:.1} max={:.1} layouts={} over4={} \
         (before-draw:{} draw:{}) refresh_ms={refresh_ms:.2} \
         kinds={kinds} {tail}",
        kind.name(),
        ivl.mean,
        ivl.p50,
        ivl.p95,
        ivl.p99,
        ivl.max,
        ivl.over_20,
        ivl.over_34,
        period.gaps,
        work.p50,
        work.p95,
        work.max,
        draw.p50,
        draw.p95,
        draw.max,
        period.layouts,
        period.over_budget.iter().sum::<usize>(),
        period.over_budget[0],
        period.over_budget[1],
    )
}

/// What identifies the visible page, to notice that it changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PageState {
    dialog: usize,
    collapsed: bool,
    shows_content: bool,
}

/// One watched window.
struct Watcher {
    window: glib::WeakRef<gtk::Window>,
    window_handlers: RefCell<Vec<glib::SignalHandlerId>>,
    clock: RefCell<Option<(gdk::FrameClock, Vec<glib::SignalHandlerId>)>>,
    split_view: glib::WeakRef<adw::NavigationSplitView>,
    /// Scrolled windows and the value their vertical adjustment had at the
    /// previous frame.
    scrolled: RefCell<Vec<(glib::WeakRef<gtk::Adjustment>, f64)>>,
    scanned_at: Cell<i64>,
    period: RefCell<Period>,
    flush_timer: RefCell<Option<glib::SourceId>>,
    /// Monotonic time (µs) of `before-paint` and of the end of layout.
    frame_start: Cell<i64>,
    update_end: Cell<Option<i64>>,
    layout_end: Cell<Option<i64>>,
    painted: Cell<bool>,
    /// Frame time (µs) of the previous painted frame.
    last_frame: Cell<Option<i64>>,
    page: Cell<PageState>,
    page_changed_at: Cell<Option<i64>>,
}

struct State {
    enabled: Cell<bool>,
    /// Write the node counts after every line.
    nodes: Cell<bool>,
    watchers: RefCell<Vec<Rc<Watcher>>>,
    app_handler: RefCell<Option<(gtk::Application, glib::SignalHandlerId)>>,
}

thread_local! {
    static STATE: State = const {
        State {
            enabled: Cell::new(false),
            nodes: Cell::new(false),
            watchers: RefCell::new(Vec::new()),
            app_handler: RefCell::new(None),
        }
    };
}

/// What `PAPER_PLANE_FRAME_STATS` asks for: 0 nothing, 1 the statistics,
/// 2 the node counts with them.
fn requested_by_env() -> u8 {
    match std::env::var("PAPER_PLANE_FRAME_STATS").as_deref() {
        Err(_) | Ok("" | "0") => 0,
        Ok("2") => 2,
        Ok(_) => 1,
    }
}

/// Call once at application start-up. Starts the statistics when the
/// environment asks for them and, on Devel builds, adds the `frame-stats`
/// action (boolean parameter) that switches them at run time.
pub(crate) fn init(app: &impl IsA<gtk::Application>) {
    let app = app.as_ref();
    if config::PROFILE == "Devel" {
        let action = gio::SimpleAction::new("frame-stats", Some(glib::VariantTy::BOOLEAN));
        action.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, parameter| {
                set_enabled(
                    &app,
                    parameter
                        .and_then(glib::Variant::get::<bool>)
                        .unwrap_or(true),
                );
            }
        ));
        app.add_action(&action);

        let action = gio::SimpleAction::new("frame-stats-nodes", None);
        action.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| {
                for window in app.windows() {
                    if window.is_mapped() {
                        eprintln!("frame-stats: nodes {}", NodeCounts::of_window(&window));
                    }
                }
            }
        ));
        app.add_action(&action);
    }
    let level = requested_by_env();
    STATE.with(|state| state.nodes.set(level >= 2));
    if level >= 1 {
        set_enabled(app, true);
    }
}

/// Starts or stops watching the windows of `app`.
pub(crate) fn set_enabled(app: &gtk::Application, enabled: bool) {
    let was = STATE.with(|state| state.enabled.replace(enabled));
    if was == enabled {
        return;
    }
    if enabled {
        eprintln!("frame-stats: on");
        let handler = app.connect_window_added(|_, window| watch(window));
        STATE.with(|state| state.app_handler.replace(Some((app.clone(), handler))));
        for window in app.windows() {
            watch(&window);
        }
    } else {
        if let Some((app, handler)) = STATE.with(|state| state.app_handler.take()) {
            app.disconnect(handler);
        }
        for watcher in STATE.with(|state| state.watchers.take()) {
            watcher.detach();
            if let Some(window) = watcher.window.upgrade() {
                for handler in watcher.window_handlers.take() {
                    window.disconnect(handler);
                }
            }
        }
        eprintln!("frame-stats: off");
    }
}

fn watch(window: &gtk::Window) {
    let known = STATE.with(|state| {
        let mut watchers = state.watchers.borrow_mut();
        watchers.retain(|watcher| watcher.window.upgrade().is_some());
        watchers
            .iter()
            .any(|watcher| watcher.window.upgrade().as_ref() == Some(window))
    });
    if known {
        return;
    }
    let watcher = Rc::new(Watcher {
        window: window.downgrade(),
        window_handlers: RefCell::default(),
        clock: RefCell::default(),
        split_view: glib::WeakRef::new(),
        scrolled: RefCell::default(),
        scanned_at: Cell::new(0),
        period: RefCell::default(),
        flush_timer: RefCell::default(),
        frame_start: Cell::new(0),
        update_end: Cell::new(None),
        layout_end: Cell::new(None),
        painted: Cell::new(false),
        last_frame: Cell::new(None),
        page: Cell::default(),
        page_changed_at: Cell::new(None),
    });
    // The frame clock exists from realize to unrealize.
    let handlers = vec![
        window.connect_realize({
            let watcher = Rc::downgrade(&watcher);
            move |_| {
                if let Some(watcher) = watcher.upgrade() {
                    watcher.attach();
                }
            }
        }),
        window.connect_unrealize({
            let watcher = Rc::downgrade(&watcher);
            move |_| {
                if let Some(watcher) = watcher.upgrade() {
                    watcher.detach();
                }
            }
        }),
    ];
    watcher.window_handlers.replace(handlers);
    if window.is_realized() {
        watcher.attach();
    }
    STATE.with(|state| state.watchers.borrow_mut().push(watcher));
}

impl Watcher {
    fn attach(self: &Rc<Self>) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let Some(clock) = window.frame_clock() else {
            return;
        };
        self.detach();
        self.last_frame.set(None);

        let weak = Rc::downgrade(self);
        let handlers = vec![
            clock.connect_before_paint({
                let weak = weak.clone();
                move |_| {
                    if let Some(watcher) = weak.upgrade() {
                        watcher.frame_start.set(glib::monotonic_time());
                        watcher.update_end.set(None);
                        watcher.layout_end.set(None);
                        watcher.painted.set(false);
                    }
                }
            }),
            // Connected after GTK's own handlers of these three signals, so
            // this runs when the tick callbacks and the style validation,
            // the layout pass, and the rendering, are done.
            clock.connect_update({
                let weak = weak.clone();
                move |_| {
                    if let Some(watcher) = weak.upgrade() {
                        watcher.update_end.set(Some(glib::monotonic_time()));
                    }
                }
            }),
            clock.connect_layout({
                let weak = weak.clone();
                move |_| {
                    if let Some(watcher) = weak.upgrade() {
                        watcher.layout_end.set(Some(glib::monotonic_time()));
                    }
                }
            }),
            clock.connect_paint({
                let weak = weak.clone();
                move |_| {
                    if let Some(watcher) = weak.upgrade() {
                        watcher.painted.set(true);
                    }
                }
            }),
            clock.connect_after_paint(move |clock| {
                if let Some(watcher) = weak.upgrade()
                    && watcher.painted.get()
                {
                    watcher.frame_done(clock);
                }
            }),
        ];
        self.clock.replace(Some((clock, handlers)));

        // The renderer and the classes settle with the first frames.
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(Duration::from_secs(2), move || {
            if let Some(window) = weak.upgrade().and_then(|watcher| watcher.window.upgrade())
                && window.is_realized()
            {
                eprintln!("frame-stats: env {}", describe_environment(&window));
            }
        });
    }

    fn detach(&self) {
        if let Some(timer) = self.flush_timer.take() {
            timer.remove();
        }
        self.flush();
        if let Some((clock, handlers)) = self.clock.take() {
            for handler in handlers {
                clock.disconnect(handler);
            }
        }
    }

    fn frame_done(self: &Rc<Self>, clock: &gdk::FrameClock) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let now = glib::monotonic_time();
        let frame_time = clock.frame_time();
        let start = self.frame_start.get();
        let work_ms = (now - start) as f64 / 1000.0;
        let draw_ms = (now - self.layout_end.get().or(self.update_end.get()).unwrap_or(start)) as f64 / 1000.0;
        let interval_ms = self
            .last_frame
            .replace(Some(frame_time))
            .map(|last| (frame_time - last) as f64 / 1000.0);

        let page = self.page_state(&window);
        if self.page.replace(page) != page {
            self.page_changed_at.set(Some(frame_time));
            self.scanned_at.set(0);
        }
        if frame_time - self.scanned_at.get() >= RESCAN_US {
            self.scanned_at.set(frame_time);
            self.rescan(&window);
        }
        let mut scrolled = false;
        for (adjustment, last) in self.scrolled.borrow_mut().iter_mut() {
            if let Some(adjustment) = adjustment.upgrade() {
                let value = adjustment.value();
                scrolled |= value != *last;
                *last = value;
            }
        }

        let kind = classify(
            self.page_changed_at
                .get()
                .map(|at| (frame_time - at) as f64 / 1000.0),
            scrolled,
            interval_ms,
            refresh_interval_ms(clock),
        );
        self.period.borrow_mut().push(
            interval_ms,
            work_ms,
            draw_ms,
            self.layout_end.get().is_some(),
            kind,
        );

        // One timer per period, armed by its first frame: nothing runs
        // while nothing is painted.
        if self.flush_timer.borrow().is_none() {
            let weak = Rc::downgrade(self);
            let timer = glib::timeout_add_local_once(PERIOD, move || {
                if let Some(watcher) = weak.upgrade() {
                    watcher.flush_timer.take();
                    watcher.flush();
                }
            });
            self.flush_timer.replace(Some(timer));
        }
    }

    /// Writes the line of the period that ends now and starts a new one.
    fn flush(&self) {
        let mut period = self.period.take();
        if period.frames() < MIN_FRAMES {
            return;
        }
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let refresh_ms = self
            .clock
            .borrow()
            .as_ref()
            .map_or(0.0, |(clock, _)| refresh_interval_ms(clock));
        let tail = format!(
            "page={} low_gfx={} narrow={}",
            self.page_name(&window),
            u8::from(window.has_css_class("low-gfx")),
            u8::from(window.has_css_class("narrow")),
        );
        eprintln!("{}", format_line(&mut period, refresh_ms, &tail));
        if STATE.with(|state| state.nodes.get()) && window.is_mapped() {
            eprintln!("frame-stats: nodes {}", NodeCounts::of_window(&window));
        }
    }

    fn page_state(&self, window: &gtk::Window) -> PageState {
        let dialog = window
            .downcast_ref::<adw::ApplicationWindow>()
            .and_then(|window| window.visible_dialog())
            .map_or(0, |dialog| dialog.as_ptr() as usize);
        let split_view = self.split_view.upgrade();
        PageState {
            dialog,
            collapsed: split_view.as_ref().is_some_and(|view| view.is_collapsed()),
            shows_content: split_view.as_ref().is_some_and(|view| view.shows_content()),
        }
    }

    fn page_name(&self, window: &gtk::Window) -> String {
        if let Some(dialog) = window
            .downcast_ref::<adw::ApplicationWindow>()
            .and_then(|window| window.visible_dialog())
        {
            return format!("dialog:{}", dialog.type_().name());
        }
        match self.split_view.upgrade() {
            Some(view) if !view.is_collapsed() => "both".to_owned(),
            Some(view) if view.shows_content() => "chat".to_owned(),
            Some(_) => "list".to_owned(),
            None => format!("window:{}", window.type_().name()),
        }
    }

    /// Looks up the split view and the mapped scrolled windows again.
    fn rescan(&self, window: &gtk::Window) {
        if self.split_view.upgrade().is_none() {
            self.split_view
                .set(crate::utils::descendant::<_, adw::NavigationSplitView>(window).as_ref());
        }
        let mut found = Vec::new();
        mapped_scrolled_windows(window.upcast_ref(), &mut found);
        // Keep the values seen at the previous frame for the ones still there.
        let mut scrolled = self.scrolled.borrow_mut();
        for (adjustment, value) in &mut found {
            if let Some((_, last)) = scrolled.iter().find(|(old, _)| old == adjustment) {
                *value = *last;
            }
        }
        *scrolled = found;
    }
}

/// The vertical adjustments of the mapped scrolled windows under `widget`,
/// with their values. Subtrees that are not mapped (pages that are not
/// shown) and the content of a scrolled window (the rows of a list: most of
/// the widgets of a window) are not walked: this runs once a second while
/// frames are painted, inside the frame it would otherwise measure.
fn mapped_scrolled_windows(
    widget: &gtk::Widget,
    found: &mut Vec<(glib::WeakRef<gtk::Adjustment>, f64)>,
) {
    let mut next = widget.first_child();
    while let Some(child) = next {
        if child.is_mapped() {
            if let Some(scrolled) = child.downcast_ref::<gtk::ScrolledWindow>() {
                let adjustment = scrolled.vadjustment();
                found.push((adjustment.downgrade(), adjustment.value()));
            } else {
                mapped_scrolled_windows(&child, found);
            }
        }
        next = child.next_sibling();
    }
}

/// What a render node tree is made of. Counts only: no text, no pixels.
///
/// What the numbers mean for GTK's GPU renderers (`gsk/gpu/gskgpunodeprocessor.c`
/// of GTK 4.22 and 4.24): `offscreen` counts the nodes that are always drawn
/// into a texture of their own first (blend, mask, cross-fade, blur, blurred
/// shadows, repeat, colour matrix); `cpu` the ones that need a CPU-drawn
/// image: cairo nodes are rasterised and uploaded again in every frame that
/// draws them, fill and stroke masks are cached for as long as the path
/// object lives (so only a path rebuilt per frame costs); `nested_rounded` the
/// rounded clips inside another rounded clip, which need a clip mask (another
/// texture) unless one contains the other. Opacity does not go off-screen
/// by itself, but a container under it whose children overlap does
/// (`opacity-group`). `glyphs` and the plain counts are the draw calls'
/// instances.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeCounts {
    pub(crate) total: usize,
    pub(crate) depth: usize,
    pub(crate) text: usize,
    pub(crate) glyphs: usize,
    pub(crate) texture: usize,
    pub(crate) color: usize,
    pub(crate) gradient: usize,
    pub(crate) border: usize,
    pub(crate) outset_shadow: usize,
    pub(crate) inset_shadow: usize,
    pub(crate) clip: usize,
    pub(crate) rounded_clip: usize,
    pub(crate) nested_rounded: usize,
    pub(crate) opacity: usize,
    pub(crate) transform: usize,
    pub(crate) offscreen: usize,
    pub(crate) cpu: usize,
    pub(crate) other: usize,
    /// The node types behind `offscreen` and `cpu`.
    pub(crate) detail: std::collections::BTreeMap<&'static str, usize>,
    /// With `GTK_DEBUG=snapshot` (GTK then names the widget of every node):
    /// the widget types that the `offscreen`, `cpu` and `nested_rounded`
    /// nodes come from, with their number and their summed area in
    /// thousands of logical pixels (what an off-screen pass or an upload
    /// costs grows with it).
    pub(crate) owners: std::collections::BTreeMap<String, (usize, usize)>,
}

impl NodeCounts {
    /// Counts the nodes `window` would be drawn from right now.
    pub(crate) fn of_window(window: &gtk::Window) -> Self {
        let snapshot = gtk::Snapshot::new();
        gtk::WidgetPaintable::new(Some(window)).snapshot(
            &snapshot,
            f64::from(window.width()),
            f64::from(window.height()),
        );
        let mut counts = Self::default();
        if let Some(node) = snapshot.to_node() {
            counts.add(&node, 1, false, false, None);
        }
        counts
    }

    fn add(
        &mut self,
        node: &gsk::RenderNode,
        depth: usize,
        in_rounded: bool,
        in_opacity: bool,
        owner: Option<&str>,
    ) {
        use gsk::RenderNodeType as T;

        // "RenderNode for <type> <address>": keep the type.
        let own_owner = node
            .downcast_ref::<gsk::DebugNode>()
            .map(|node| node.message())
            .and_then(|message| {
                Some(
                    message
                        .strip_prefix("RenderNode for ")?
                        .split(' ')
                        .next()?
                        .to_owned(),
                )
            });
        let owner = own_owner.as_deref().or(owner);
        let before = (self.offscreen, self.cpu, self.nested_rounded);

        self.total += 1;
        self.depth = self.depth.max(depth);
        let mut children: Vec<gsk::RenderNode> = Vec::new();
        let mut rounded = in_rounded;
        let mut translucent = in_opacity;
        macro_rules! child {
            ($type:ty, $($getter:ident),+) => {
                if let Some(node) = node.downcast_ref::<$type>() {
                    $(children.push(node.$getter());)+
                }
            };
        }
        match node.node_type() {
            T::ContainerNode => {
                if let Some(node) = node.downcast_ref::<gsk::ContainerNode>() {
                    children.extend((0..node.n_children()).map(|index| node.child(index)));
                }
                // Not a drawing node.
                self.total -= 1;
                // Translucent content that overlaps itself is drawn opaque
                // into a texture first (`add_container_node()`).
                if in_opacity && overlap(&children) {
                    self.offscreen += 1;
                    *self.detail.entry("opacity-group").or_default() += 1;
                    translucent = false;
                }
            }
            T::DebugNode => {
                child!(gsk::DebugNode, child);
                self.total -= 1;
            }
            T::TextNode => {
                self.text += 1;
                if let Some(node) = node.downcast_ref::<gsk::TextNode>() {
                    self.glyphs += node.num_glyphs() as usize;
                }
            }
            T::TextureNode | T::TextureScaleNode => self.texture += 1,
            T::ColorNode => self.color += 1,
            T::LinearGradientNode
            | T::RepeatingLinearGradientNode
            | T::RadialGradientNode
            | T::RepeatingRadialGradientNode
            | T::ConicGradientNode => self.gradient += 1,
            T::BorderNode => self.border += 1,
            T::OutsetShadowNode => self.outset_shadow += 1,
            T::InsetShadowNode => self.inset_shadow += 1,
            T::TransformNode => {
                self.transform += 1;
                child!(gsk::TransformNode, child);
            }
            T::OpacityNode => {
                self.opacity += 1;
                translucent = true;
                child!(gsk::OpacityNode, child);
            }
            T::ClipNode => {
                self.clip += 1;
                child!(gsk::ClipNode, child);
            }
            T::RoundedClipNode => {
                self.rounded_clip += 1;
                if let Some(node) = node.downcast_ref::<gsk::RoundedClipNode>() {
                    let child = node.child();
                    // A rounded colour is one shader, not a clip.
                    if child.node_type() != T::ColorNode {
                        self.nested_rounded += usize::from(in_rounded);
                        rounded = true;
                    }
                    children.push(child);
                }
            }
            T::ShadowNode => {
                self.offscreen += 1;
                *self.detail.entry("shadow").or_default() += 1;
                child!(gsk::ShadowNode, child);
            }
            T::BlurNode => {
                self.offscreen += 1;
                *self.detail.entry("blur").or_default() += 1;
                child!(gsk::BlurNode, child);
            }
            T::ColorMatrixNode => {
                self.offscreen += 1;
                *self.detail.entry("color-matrix").or_default() += 1;
                child!(gsk::ColorMatrixNode, child);
            }
            T::RepeatNode => {
                self.offscreen += 1;
                *self.detail.entry("repeat").or_default() += 1;
                child!(gsk::RepeatNode, child);
            }
            T::BlendNode => {
                self.offscreen += 1;
                *self.detail.entry("blend").or_default() += 1;
                child!(gsk::BlendNode, bottom_child, top_child);
            }
            T::CrossFadeNode => {
                self.offscreen += 1;
                *self.detail.entry("cross-fade").or_default() += 1;
                child!(gsk::CrossFadeNode, start_child, end_child);
            }
            T::MaskNode => {
                self.offscreen += 1;
                *self.detail.entry("mask").or_default() += 1;
                child!(gsk::MaskNode, source, mask);
            }
            T::CairoNode => {
                self.cpu += 1;
                *self.detail.entry("cairo").or_default() += 1;
            }
            T::FillNode => {
                self.cpu += 1;
                *self.detail.entry("fill").or_default() += 1;
                child!(gsk::FillNode, child);
            }
            T::StrokeNode => {
                self.cpu += 1;
                *self.detail.entry("stroke").or_default() += 1;
                child!(gsk::StrokeNode, child);
            }
            // Its children are not drawn by the GPU renderers.
            T::GlShaderNode => {
                self.cpu += 1;
                *self.detail.entry("gl-shader").or_default() += 1;
            }
            _ => self.other += 1,
        }
        if let Some(owner) = owner
            && before != (self.offscreen, self.cpu, self.nested_rounded)
        {
            let bounds = node.bounds();
            let entry = self
                .owners
                .entry(format!("{owner}:{}", node_kind(node)))
                .or_default();
            entry.0 += 1;
            entry.1 += (bounds.width() * bounds.height()) as usize;
        }
        for child in children {
            self.add(&child, depth + 1, rounded, translucent, owner);
        }
    }
}

/// Whether a node overlaps the nodes before it, as GSK's container node
/// decides it: against the bounds of all the earlier ones together.
fn overlap(nodes: &[gsk::RenderNode]) -> bool {
    let mut all: Option<graphene::Rect> = None;
    for node in nodes {
        let bounds = node.bounds();
        match all {
            Some(seen) => {
                if seen
                    .intersection(&bounds)
                    .is_some_and(|common| common.area() > 0.0)
                {
                    return true;
                }
                all = Some(seen.union(&bounds));
            }
            None => all = Some(bounds),
        }
    }
    false
}

/// A short name for the type of a node: `GskMaskNode` is `mask`.
fn node_kind(node: &gsk::RenderNode) -> String {
    let name = node.type_().name();
    name.strip_prefix("Gsk")
        .and_then(|name| name.strip_suffix("Node"))
        .unwrap_or(name)
        .to_lowercase()
}

impl std::fmt::Display for NodeCounts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "total={} depth={} text={} glyphs={} texture={} color={} gradient={} border={} \
             outset_shadow={} inset_shadow={} clip={} rounded_clip={} nested_rounded={} \
             opacity={} transform={} offscreen={} cpu={} other={}",
            self.total,
            self.depth,
            self.text,
            self.glyphs,
            self.texture,
            self.color,
            self.gradient,
            self.border,
            self.outset_shadow,
            self.inset_shadow,
            self.clip,
            self.rounded_clip,
            self.nested_rounded,
            self.opacity,
            self.transform,
            self.offscreen,
            self.cpu,
            self.other,
        )?;
        for (name, count) in &self.detail {
            write!(f, " {name}={count}")?;
        }
        if !self.owners.is_empty() {
            write!(f, " from")?;
            for (owner, (count, area)) in &self.owners {
                write!(f, " {owner}={count}/{}k", area.div_ceil(1000))?;
            }
        }
        Ok(())
    }
}

/// The refresh interval the frame clock reports, in milliseconds; 0 when it
/// does not know one (no frame was presented yet, or the backend does not say).
fn refresh_interval_ms(clock: &gdk::FrameClock) -> f64 {
    let newest = clock.frame_counter();
    let oldest = clock.history_start().max(newest - 16);
    let mut counter = newest;
    while counter >= oldest {
        if let Some(interval) = clock
            .timings(counter)
            .map(|timings| timings.refresh_interval())
            .filter(|interval| *interval > 0)
        {
            return interval as f64 / 1000.0;
        }
        counter -= 1;
    }
    0.0
}

/// Renderer, backend, GPU and geometry of a realized window, as `key=value`
/// pairs. Hardware and library names only.
fn describe_environment(window: &gtk::Window) -> String {
    let mut parts = Vec::new();
    let quote = |value: &str| format!("{:?}", value.trim());

    parts.push(format!(
        "renderer={}",
        window.renderer().map_or_else(
            || "none".to_owned(),
            |renderer| renderer.type_().name().to_owned()
        )
    ));
    let display = WidgetExt::display(window);
    parts.push(format!("backend={}", display.type_().name()));
    if let Some(surface) = window.surface() {
        parts.push(format!(
            "scale={:.2} surface={}x{}",
            surface.scale(),
            surface.width(),
            surface.height()
        ));
        if let Some(monitor) = display.monitor_at_surface(&surface) {
            let geometry = monitor.geometry();
            parts.push(format!(
                "monitor={}x{}@{:.2}Hz",
                geometry.width(),
                geometry.height(),
                f64::from(monitor.refresh_rate()) / 1000.0
            ));
        }
        match gl_strings(&surface) {
            Some([vendor, renderer, version]) => parts.push(format!(
                "gl_vendor={} gl_renderer={} gl_version={}",
                quote(&vendor),
                quote(&renderer),
                quote(&version)
            )),
            None => parts.push("gl=unavailable".to_owned()),
        }
    }
    let drivers = drm_drivers();
    if !drivers.is_empty() {
        parts.push(format!("drm={}", drivers.join(",")));
    }
    for name in [
        "GSK_RENDERER",
        "GDK_BACKEND",
        "GDK_DEBUG",
        "GSK_DEBUG",
        "GDK_DISABLE",
    ] {
        if let Ok(value) = std::env::var(name) {
            parts.push(format!("{name}={}", quote(&value)));
        }
    }
    parts.push(format!(
        "gtk={}.{}.{} adw={}.{}.{} profile={}",
        gtk::major_version(),
        gtk::minor_version(),
        gtk::micro_version(),
        adw::major_version(),
        adw::minor_version(),
        adw::micro_version(),
        config::PROFILE,
    ));
    parts.push(format!(
        "low_gfx={} narrow={} animations={}",
        u8::from(window.has_css_class("low-gfx")),
        u8::from(window.has_css_class("narrow")),
        u8::from(
            gtk::Settings::default().is_none_or(|settings| settings.is_gtk_enable_animations())
        ),
    ));
    parts.join(" ")
}

/// The kernel drivers behind the DRM devices (`msm_dpu`, `panfrost`, ...).
/// Empty where there is no `/sys/class/drm`.
fn drm_drivers() -> Vec<String> {
    let mut drivers: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| std::fs::read_link(entry.path().join("device/driver")).ok())
        .filter_map(|target| Some(target.file_name()?.to_string_lossy().into_owned()))
        .collect();
    drivers.sort();
    drivers.dedup();
    drivers
}

/// `GL_VENDOR`, `GL_RENDERER` and `GL_VERSION` of a GL context made for
/// `surface`: the GPU driver GTK draws with when the renderer is a GL one,
/// and the GL driver of the same GPU otherwise. `None` without GL.
fn gl_strings(surface: &gdk::Surface) -> Option<[String; 3]> {
    use std::ffi::CStr;
    use std::ffi::c_char;
    use std::ffi::c_uint;
    use std::ffi::c_void;

    const GL_VENDOR: c_uint = 0x1F00;
    const GL_RENDERER: c_uint = 0x1F01;
    const GL_VERSION: c_uint = 0x1F02;
    #[cfg(target_os = "macos")]
    const RTLD_DEFAULT: *mut c_void = -2isize as *mut c_void;
    #[cfg(not(target_os = "macos"))]
    const RTLD_DEFAULT: *mut c_void = std::ptr::null_mut();

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    type GetString = unsafe extern "C" fn(c_uint) -> *const c_char;

    let context = surface.create_gl_context().ok()?;
    context.realize().ok()?;
    context.make_current();
    // GTK links libepoxy, whose `epoxy_glGetString` is a variable holding
    // the function to call for the current context.
    // SAFETY: the symbol, when present, is that variable; the context made
    // current above is what the function needs; GL returns static strings.
    let strings = unsafe {
        let variable =
            dlsym(RTLD_DEFAULT, c"epoxy_glGetString".as_ptr()) as *const Option<GetString>;
        variable.as_ref().copied().flatten().map(|get| {
            [GL_VENDOR, GL_RENDERER, GL_VERSION].map(|name| {
                let string = get(name);
                if string.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(string).to_string_lossy().into_owned()
                }
            })
        })
    };
    gdk::GLContext::clear_current();
    strings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_is_the_nearest_rank() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(percentile(&values, 0.5), 50.0);
        assert_eq!(percentile(&values, 0.95), 95.0);
        assert_eq!(percentile(&values, 0.99), 99.0);
        assert_eq!(percentile(&values, 1.0), 100.0);
        assert_eq!(percentile(&values, 0.0), 1.0);
        // Out of range is clamped, not a panic.
        assert_eq!(percentile(&values, 7.0), 100.0);
        assert_eq!(percentile(&values, -1.0), 1.0);
    }

    #[test]
    fn percentile_of_few_values() {
        assert_eq!(percentile(&[], 0.5), 0.0);
        assert_eq!(percentile(&[7.0], 0.5), 7.0);
        assert_eq!(percentile(&[7.0], 0.99), 7.0);
        // Two values: the median is the lower one, anything above the upper.
        assert_eq!(percentile(&[1.0, 9.0], 0.5), 1.0);
        assert_eq!(percentile(&[1.0, 9.0], 0.51), 9.0);
        // 20 values: p95 is the 19th, p99 the 20th.
        let values: Vec<f64> = (1..=20).map(f64::from).collect();
        assert_eq!(percentile(&values, 0.95), 19.0);
        assert_eq!(percentile(&values, 0.99), 20.0);
    }

    #[test]
    fn summary_sorts_and_counts() {
        let mut values = vec![40.0, 16.0, 17.0, 16.0, 33.0, 21.0, 16.0, 17.0, 16.0, 18.0];
        let summary = Summary::of(&mut values);
        assert_eq!(summary.count, 10);
        assert!((summary.mean - 21.0).abs() < 1e-9);
        assert_eq!(summary.p50, 17.0);
        assert_eq!(summary.p95, 40.0);
        assert_eq!(summary.p99, 40.0);
        assert_eq!(summary.max, 40.0);
        assert_eq!(summary.over_20, 3);
        assert_eq!(summary.over_34, 1);
        assert_eq!(values[0], 16.0);
        assert_eq!(Summary::of(&mut []), Summary::default());
    }

    #[test]
    fn frames_are_classified() {
        // A page change wins over everything for its duration.
        assert_eq!(
            classify(Some(100.0), true, Some(16.7), 16.7),
            Kind::Transition
        );
        assert_eq!(
            classify(Some(TRANSITION_MS + 1.0), true, Some(16.7), 16.7),
            Kind::Scroll
        );
        assert_eq!(classify(None, true, None, 16.7), Kind::Scroll);
        // Up to two missed refreshes it is still the same animation.
        assert_eq!(classify(None, false, Some(16.7), 16.7), Kind::Anim);
        assert_eq!(classify(None, false, Some(50.0), 16.7), Kind::Anim);
        assert_eq!(classify(None, false, Some(60.0), 16.7), Kind::Single);
        assert_eq!(classify(None, false, None, 16.7), Kind::Single);
        // Unknown refresh interval: 50 ms.
        assert_eq!(classify(None, false, Some(49.0), 0.0), Kind::Anim);
        assert_eq!(classify(None, false, Some(51.0), 0.0), Kind::Single);
    }

    #[test]
    fn a_period_keeps_gaps_out_of_the_intervals() {
        let mut period = Period::default();
        period.push(None, 3.0, 2.0, true, Kind::Single);
        period.push(Some(16.0), 4.0, 3.0, false, Kind::Scroll);
        period.push(Some(34.5), 5.0, 4.0, false, Kind::Scroll);
        period.push(Some(GAP_MS + 1.0), 6.0, 1.0, true, Kind::Single);
        period.push(Some(17.0), 7.0, 1.0, false, Kind::Scroll);
        assert_eq!(period.frames(), 5);
        assert_eq!(period.main_kind(), Kind::Scroll);

        let line = format_line(&mut period, 16.67, "page=chat low_gfx=1 narrow=1");
        assert_eq!(
            line,
            "frame-stats: kind=scroll frames=5 ivl_ms mean=22.5 p50=17.0 p95=34.5 p99=34.5 \
             max=34.5 over20=1 over34=1 gaps=1 work_ms p50=5.0 p95=7.0 max=7.0 \
             draw_ms p50=2.0 p95=4.0 max=4.0 layouts=2 over4=3 \
             (before-draw:2 draw:1) refresh_ms=16.67 \
             kinds=transition:0,scroll:3,anim:0,single:2 page=chat low_gfx=1 narrow=1"
        );
    }

    #[test]
    fn the_main_kind_prefers_the_earlier_one_on_a_tie() {
        let mut period = Period::default();
        period.push(None, 1.0, 1.0, false, Kind::Anim);
        period.push(Some(16.0), 1.0, 1.0, false, Kind::Transition);
        assert_eq!(period.main_kind(), Kind::Transition);
        assert_eq!(Period::default().main_kind(), Kind::Transition);
    }
}
