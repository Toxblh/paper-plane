//! The countdown badge of a self-destructing message.

use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::timer::short_timer_label;

/// What the badge shows.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum BadgeState {
    /// The message does not self-destruct: the badge is hidden.
    #[default]
    None,
    /// View-once content (`messageSelfDestructTypeImmediately`).
    Once,
    /// A timer that has not started yet (the content was not opened):
    /// the full time, in seconds.
    Waiting(i32),
    /// A running timer: seconds left.
    Running(f64),
}

/// The badge state of a message from its `self_destruct_type` and
/// `self_destruct_in` fields.
pub(crate) fn badge_state(
    self_destruct_type: Option<&tdlib::enums::MessageSelfDestructType>,
    self_destruct_in: f64,
) -> BadgeState {
    use tdlib::enums::MessageSelfDestructType::*;

    match self_destruct_type {
        None => BadgeState::None,
        Some(Immediately) => BadgeState::Once,
        Some(Timer(data)) => {
            if self_destruct_in > 0.0 {
                BadgeState::Running(self_destruct_in)
            } else {
                BadgeState::Waiting(data.self_destruct_time)
            }
        }
    }
}

/// The badge text; `None` hides the badge. A running countdown rounds up,
/// so "1s" stays until the message is really gone.
pub(crate) fn badge_text(state: BadgeState) -> Option<String> {
    match state {
        BadgeState::None => None,
        BadgeState::Once => Some("1".to_owned()),
        BadgeState::Waiting(seconds) => Some(short_timer_label(seconds)),
        BadgeState::Running(left) => Some(short_timer_label(left.max(0.0).ceil() as i32)),
    }
}

/// Seconds until the text of a running badge changes, given the seconds
/// `left`: the next whole second under a minute, the next whole minute, hour
/// or day above. The badge sleeps that long instead of polling.
pub(crate) fn next_refresh_in(left: f64) -> f64 {
    if left.is_nan() || left <= 0.0 {
        return 0.0;
    }
    let seconds = left.min(f64::from(i32::MAX)).ceil() as i32;
    let label = short_timer_label(seconds);
    for unit in [604_800, 86_400, 3_600, 60] {
        // The highest multiple of the unit below the shown value; the text
        // holds down to one second above it.
        let boundary = (seconds - 1) / unit * unit;
        if boundary >= 1 && short_timer_label(boundary + 1) == label {
            return left - f64::from(boundary);
        }
    }
    left - f64::from(seconds - 1)
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct SelfDestructBadge {
        pub(super) state: Cell<BadgeState>,
        /// Monotonic time (µs) at which a running timer reaches zero.
        pub(super) deadline: Cell<i64>,
        pub(super) label: gtk::Label,
        /// The one-shot timer to the next change of the text.
        pub(super) tick: RefCell<Option<glib::SourceId>>,
        /// The toplevel whose `suspended` state pauses the countdown.
        pub(super) suspended_watch:
            RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SelfDestructBadge {
        const NAME: &'static str = "PaplSelfDestructBadge";
        type Type = super::SelfDestructBadge;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("selfdestructbadge");
        }
    }

    impl ObjectImpl for SelfDestructBadge {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            let content = gtk::Box::builder().spacing(3).build();
            let icon = gtk::Image::from_icon_name("alarm-symbolic");
            icon.set_pixel_size(12);
            content.append(&icon);
            content.append(&self.label);
            obj.set_child(Some(&content));
            obj.set_halign(gtk::Align::Start);
            obj.set_valign(gtk::Align::Start);
            obj.set_visible(false);
        }

        fn dispose(&self) {
            self.obj().stop_ticking();
            self.obj().unwatch_suspended();
        }
    }

    impl WidgetImpl for SelfDestructBadge {
        // The countdown only runs while the row is on screen (AGENTS.md).
        fn map(&self) {
            self.parent_map();
            // The text may be stale: nothing ran while off screen.
            self.obj().refresh();
            self.obj().start_ticking();
        }

        fn unmap(&self) {
            self.obj().stop_ticking();
            self.obj().unwatch_suspended();
            self.parent_unmap();
        }
    }

    impl BinImpl for SelfDestructBadge {}
}

glib::wrapper! {
    /// A small "5s" pill for messages with a self-destruct timer. It counts
    /// down by itself once the timer runs.
    pub(crate) struct SelfDestructBadge(ObjectSubclass<imp::SelfDestructBadge>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SelfDestructBadge {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SelfDestructBadge {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Shows the timer of a message; pass the message's `self_destruct_type`
    /// and `self_destruct_in`. `None` hides the badge.
    pub(crate) fn set_self_destruct(
        &self,
        self_destruct_type: Option<&tdlib::enums::MessageSelfDestructType>,
        self_destruct_in: f64,
    ) {
        let imp = self.imp();
        let state = badge_state(self_destruct_type, self_destruct_in);
        imp.state.set(state);
        if let BadgeState::Running(left) = state {
            imp.deadline
                .set(glib::monotonic_time() + (left * 1_000_000.0) as i64);
        }
        self.refresh();
        // The deadline moved: the armed timer aims at the old one.
        self.stop_ticking();
        if self.is_mapped() {
            self.start_ticking();
        }
    }

    fn current_state(&self) -> BadgeState {
        let imp = self.imp();
        match imp.state.get() {
            BadgeState::Running(_) => BadgeState::Running(
                (imp.deadline.get() - glib::monotonic_time()) as f64 / 1_000_000.0,
            ),
            other => other,
        }
    }

    fn refresh(&self) {
        let state = self.current_state();
        match badge_text(state) {
            Some(text) => {
                self.imp().label.set_label(&text);
                self.set_tooltip_text(Some(&match state {
                    BadgeState::Once => gettext("Can be viewed once"),
                    _ => gettext("Self-destruct timer"),
                }));
                self.set_visible(true);
            }
            None => self.set_visible(false),
        }
    }

    fn window_suspended(&self) -> bool {
        self.root()
            .and_downcast::<gtk::Window>()
            .is_some_and(|window| window.is_suspended())
    }

    /// Follows the toplevel's `suspended` state while a countdown is shown.
    fn watch_suspended(&self) {
        let imp = self.imp();
        if imp.suspended_watch.borrow().is_some() {
            return;
        }
        let Some(window) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };
        let handler = window.connect_suspended_notify(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                obj.stop_ticking();
                if obj.is_mapped() {
                    obj.refresh();
                    obj.start_ticking();
                }
            }
        ));
        imp.suspended_watch
            .replace(Some((window.downgrade(), handler)));
    }

    fn unwatch_suspended(&self) {
        if let Some((window, handler)) = self.imp().suspended_watch.take()
            && let Some(window) = window.upgrade()
        {
            window.disconnect(handler);
        }
    }

    /// Arms the timer for the next change of the text. Runs only for a
    /// running countdown that can be seen: mapped (the caller's condition)
    /// and the window not suspended.
    fn start_ticking(&self) {
        let imp = self.imp();
        let left = match self.current_state() {
            BadgeState::Running(left) if left > 0.0 => left,
            _ => {
                self.stop_ticking();
                return;
            }
        };
        self.watch_suspended();
        if self.window_suspended() {
            self.stop_ticking();
            return;
        }
        if imp.tick.borrow().is_some() {
            return;
        }

        // A few milliseconds past the boundary, so that the rounded-up text
        // has changed for sure when the timer fires.
        let delay = std::time::Duration::from_secs_f64(next_refresh_in(left) + 0.005);
        let source = glib::timeout_add_local_once(
            delay,
            glib::clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().tick.take();
                    if obj.is_mapped() {
                        obj.refresh();
                        obj.start_ticking();
                    }
                }
            ),
        );
        imp.tick.replace(Some(source));
    }

    fn stop_ticking(&self) {
        if let Some(source) = self.imp().tick.take() {
            source.remove();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_from_message_fields() {
        use tdlib::enums::MessageSelfDestructType;
        use tdlib::types::MessageSelfDestructTypeTimer;

        assert_eq!(badge_state(None, 0.0), BadgeState::None);
        assert_eq!(
            badge_state(Some(&MessageSelfDestructType::Immediately), 0.0),
            BadgeState::Once
        );
        let timer = MessageSelfDestructType::Timer(MessageSelfDestructTypeTimer {
            self_destruct_time: 30,
        });
        assert_eq!(badge_state(Some(&timer), 0.0), BadgeState::Waiting(30));
        assert_eq!(badge_state(Some(&timer), 12.5), BadgeState::Running(12.5));
    }

    #[test]
    fn refresh_waits_for_the_next_change_of_the_text() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-9;
        // Seconds: to the next whole second.
        assert!(close(next_refresh_in(4.2), 0.2));
        assert!(close(next_refresh_in(5.0), 1.0));
        assert!(close(next_refresh_in(0.4), 0.4));
        // "1m" is shown for exactly one second, then "59s".
        assert!(close(next_refresh_in(60.0), 1.0));
        // "2m" holds from 120 s down to 61 s.
        assert!(close(next_refresh_in(100.0), 40.0));
        assert!(close(next_refresh_in(60.5), 0.5));
        // "50m" until 49 minutes are left.
        assert!(close(next_refresh_in(3000.0), 60.0));
        // "1h" for one second, then "60m".
        assert!(close(next_refresh_in(3600.0), 1.0));
        // "2h" until one hour is left; "2d" until one day is left.
        assert!(close(next_refresh_in(7000.0), 3400.0));
        assert!(close(next_refresh_in(90_000.0), 3600.0));
        // Gone or broken: at once.
        assert_eq!(next_refresh_in(0.0), 0.0);
        assert_eq!(next_refresh_in(-3.0), 0.0);
        assert_eq!(next_refresh_in(f64::NAN), 0.0);
    }

    #[test]
    fn the_text_never_changes_before_the_refresh() {
        // For every second count, the text one tick before the computed
        // refresh equals the current text, and differs right after it.
        for seconds in 1..200_000 {
            let left = f64::from(seconds);
            let wait = next_refresh_in(left);
            assert!(wait > 0.0, "{seconds}");
            let label = badge_text(BadgeState::Running(left));
            let just_before = badge_text(BadgeState::Running(left - wait + 0.5));
            let after = badge_text(BadgeState::Running(left - wait - 0.5));
            assert_eq!(label, just_before, "{seconds}");
            assert_ne!(label, after, "{seconds}");
        }
    }

    #[test]
    fn text() {
        assert_eq!(badge_text(BadgeState::None), None);
        assert_eq!(badge_text(BadgeState::Once).as_deref(), Some("1"));
        assert_eq!(badge_text(BadgeState::Waiting(30)).as_deref(), Some("30s"));
        assert_eq!(badge_text(BadgeState::Waiting(3600)).as_deref(), Some("1h"));
        // Rounds up while running, never below zero.
        assert_eq!(badge_text(BadgeState::Running(4.2)).as_deref(), Some("5s"));
        assert_eq!(badge_text(BadgeState::Running(0.4)).as_deref(), Some("1s"));
        assert_eq!(badge_text(BadgeState::Running(-2.0)).as_deref(), Some("0s"));
    }
}
