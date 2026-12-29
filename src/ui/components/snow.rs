//! The seasonal snowfall over the sidebar and the chat (24 December to
//! 5 January).
//!
//! A few dozen small dots drawn as plain render nodes: no shader (the old
//! `gsk::GLShader` one does not exist on the `ngl`/`vulkan` renderers and
//! sampled 25 times per pixel on `gl`).
//!
//! What it costs is the frame, not the dots: every redraw is a full cycle of
//! the window's frame clock. So the flakes fall slowly and are redrawn 10
//! times a second (25 before: 7.4 % of a core on the development machine),
//! and only while somebody can see them (`ui::activity::should_animate`:
//! mapped, window focused, not suspended, session not idle). The effect is
//! off, with no timer and nothing drawn:
//!
//! - outside the season, and with `PAPER_PLANE_SNOW=0`;
//! - on a device that runs on a battery, unless `PAPER_PLANE_SNOW=1`;
//! - while the window has the `low-gfx` class (the phone layout on a touch
//!   device) or the activity gate reports power saving.

use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Time between redraws. The slowest flake moves 0.8 px and the fastest
/// 2.2 px per redraw, which still reads as falling.
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);
/// Fall speed in pixels per second: the slowest flake and the range above it.
const MIN_SPEED: f32 = 8.0;
const SPEED_RANGE: f32 = 14.0;
/// One flake per this many square pixels of the widget, within the bounds.
const AREA_PER_FLAKE: f32 = 12_000.0;
const MIN_FLAKES: usize = 12;
const MAX_FLAKES: usize = 48;

/// A flake at one moment: centre, radius and opacity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Flake {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) radius: f32,
    pub(crate) alpha: f32,
}

/// How many flakes fall over a `width`×`height` area.
pub(crate) fn flake_count(width: f32, height: f32) -> usize {
    if width <= 0.0 || height <= 0.0 {
        return 0;
    }
    ((width * height / AREA_PER_FLAKE) as usize).clamp(MIN_FLAKES, MAX_FLAKES)
}

/// A pseudo-random number in `0.0..1.0` that is stable for a flake, so that
/// nothing has to be stored between frames.
fn hash(index: usize, salt: f32) -> f32 {
    ((index as f32 + 1.0) * salt).sin().abs().fract()
}

/// Where flake `index` is `seconds` after the start: it falls at its own
/// speed, sways sideways, twinkles, and re-enters at the top after leaving at
/// the bottom.
pub(crate) fn flake(index: usize, seconds: f32, width: f32, height: f32) -> Flake {
    let radius = 1.0 + 1.5 * hash(index, 12.9898);
    let speed = MIN_SPEED + SPEED_RANGE * hash(index, 78.233);
    let sway = 6.0 + 10.0 * hash(index, 37.719);
    let phase = std::f32::consts::TAU * hash(index, 4.1414);

    // The fall wraps over the height plus the flake, so it enters and leaves
    // out of sight.
    let span = height + 2.0 * radius;
    let y = (hash(index, 93.989) * span + speed * seconds).rem_euclid(span) - radius;
    let x = (hash(index, 51.127) * width + sway * (seconds * 0.6 + phase).sin()).rem_euclid(width);
    let alpha = 0.25 + 0.25 * (0.5 + 0.5 * (seconds * (0.5 + hash(index, 7.77)) + phase).sin());

    Flake {
        x,
        y,
        radius,
        alpha,
    }
}

/// Whether a `/sys/class/power_supply` entry is the battery the device runs
/// on (not the one of a mouse or a headset, whose scope is `Device`).
pub(crate) fn is_system_battery(supply_type: &str, scope: Option<&str>) -> bool {
    supply_type.trim() == "Battery" && scope.is_none_or(|scope| scope.trim() != "Device")
}

/// The decision from `PAPER_PLANE_SNOW` and the power source.
pub(crate) fn snow_allowed(env: Option<&str>, on_battery_device: bool) -> bool {
    match env.map(str::trim) {
        Some("1" | "true" | "on") => true,
        Some("0" | "false" | "off") => false,
        _ => !on_battery_device,
    }
}

fn has_system_battery() -> bool {
    let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        let Ok(supply_type) = std::fs::read_to_string(path.join("type")) else {
            return false;
        };
        let scope = std::fs::read_to_string(path.join("scope")).ok();
        is_system_battery(&supply_type, scope.as_deref())
    })
}

/// Whether the effect is drawn at all in a window: not with the `low-gfx`
/// class (a phone GPU) and not while animations are reduced to save power.
pub(crate) fn effect_wanted(low_gfx: bool, power_saving: bool) -> bool {
    !low_gfx && !power_saving
}

/// Whether the effect runs on this device; decided once per process.
fn enabled() -> bool {
    thread_local! {
        static ENABLED: bool = snow_allowed(
            std::env::var("PAPER_PLANE_SNOW").ok().as_deref(),
            has_system_battery(),
        );
    }
    ENABLED.with(|enabled| *enabled)
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Snow {
        /// Monotonic time (µs) the current run of the animation started at.
        pub(super) time_start: Cell<i64>,
        pub(super) timer: RefCell<Option<glib::SourceId>>,
        /// The toplevel's style classes, watched while mapped.
        pub(super) classes_watch:
            RefCell<Option<(glib::WeakRef<gtk::Root>, glib::SignalHandlerId)>>,
        /// The activity gate (focus, suspension, idle session, power saving),
        /// listened to while mapped.
        pub(super) activity_watch: RefCell<Option<crate::ui::activity::Subscription>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Snow {
        const NAME: &'static str = "PaplSnow";
        type Type = super::Snow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Snow {
        fn constructed(&self) {
            self.parent_constructed();
            if !super::Snow::correct_date() || !enabled() {
                // Never mapped: no timer, no listener, nothing drawn.
                self.obj().set_visible(false);
            }
        }

        fn dispose(&self) {
            self.obj().stop();
        }
    }

    impl WidgetImpl for Snow {
        fn map(&self) {
            self.parent_map();
            let obj = self.obj();
            self.time_start.set(glib::monotonic_time());
            obj.watch_classes();
            obj.update_timer();
        }

        fn unmap(&self) {
            self.obj().stop();
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            if !widget.wanted() {
                return;
            }
            let width = widget.width() as f32;
            let height = widget.height() as f32;
            let count = flake_count(width, height);
            if count == 0 {
                return;
            }

            let seconds = (glib::monotonic_time() - self.time_start.get()) as f32 / 1_000_000.0;
            let color = widget.color();

            for index in 0..count {
                let flake = flake(index, seconds, width, height);
                let rect = graphene::Rect::new(
                    flake.x - flake.radius,
                    flake.y - flake.radius,
                    flake.radius * 2.0,
                    flake.radius * 2.0,
                );
                snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, flake.radius));
                snapshot.append_color(
                    &gdk::RGBA::new(
                        color.red(),
                        color.green(),
                        color.blue(),
                        color.alpha() * flake.alpha,
                    ),
                    &rect,
                );
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub struct Snow(ObjectSubclass<imp::Snow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Snow {
    /// Follows, while mapped, the toplevel's style classes (`low-gfx` comes
    /// and goes with the phone layout) and the activity gate.
    fn watch_classes(&self) {
        let imp = self.imp();
        if imp.classes_watch.borrow().is_some() {
            return;
        }
        let Some(root) = self.root() else {
            return;
        };
        let handler = root.connect_css_classes_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.update_timer()
        ));
        imp.classes_watch.replace(Some((root.downgrade(), handler)));

        let weak = self.downgrade();
        imp.activity_watch
            .replace(Some(crate::ui::activity::connect_changed(move || {
                if let Some(obj) = weak.upgrade() {
                    obj.update_timer();
                }
            })));
    }

    /// Whether flakes are drawn at all: not on a `low-gfx` window, not while
    /// power is being saved.
    fn wanted(&self) -> bool {
        let low_gfx = self
            .root()
            .is_some_and(|root| root.has_css_class("low-gfx"));
        self.is_mapped() && effect_wanted(low_gfx, crate::ui::activity::power_saving())
    }

    /// Whether the flakes move: wanted, and somebody can see them.
    fn should_run(&self) -> bool {
        self.wanted() && crate::ui::activity::should_animate(self)
    }

    /// Runs the redraw timer exactly while the snow is wanted and can be
    /// seen. Unfocused or covered, the flakes stay where they are.
    fn update_timer(&self) {
        let imp = self.imp();
        // Whatever changed, the picture may have: flakes appear or go.
        self.queue_draw();

        if !self.should_run() {
            if let Some(timer) = imp.timer.take() {
                timer.remove();
            }
            return;
        }
        if imp.timer.borrow().is_some() {
            return;
        }

        let timer = glib::timeout_add_local(
            FRAME_INTERVAL,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    if obj.should_run() {
                        obj.queue_draw();
                        glib::ControlFlow::Continue
                    } else {
                        // The watchers stop the timer; never outlive them.
                        obj.imp().timer.take();
                        glib::ControlFlow::Break
                    }
                }
            ),
        );
        imp.timer.replace(Some(timer));
    }

    /// Stops all work; called on unmap and dispose.
    fn stop(&self) {
        let imp = self.imp();
        imp.activity_watch.take();
        if let Some(timer) = imp.timer.take() {
            timer.remove();
        }
        if let Some((root, handler)) = imp.classes_watch.take()
            && let Some(root) = root.upgrade()
        {
            root.disconnect(handler);
        }
    }

    fn correct_date() -> bool {
        match glib::DateTime::now_local() {
            Ok(date_time) => {
                let month = date_time.month();
                let day = date_time.day_of_month();
                match month {
                    12 => day >= 24,
                    1 => day <= 5,
                    _ => false,
                }
            }
            Err(_) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flake_count_scales_with_the_area_within_bounds() {
        assert_eq!(flake_count(0.0, 100.0), 0);
        assert_eq!(flake_count(100.0, 100.0), MIN_FLAKES);
        // A phone screen: 360×720 logical pixels.
        assert_eq!(flake_count(360.0, 720.0), 21);
        assert_eq!(flake_count(1920.0, 1080.0), MAX_FLAKES);
    }

    #[test]
    fn flakes_stay_inside_the_area() {
        let (width, height) = (360.0, 720.0);
        for index in 0..MAX_FLAKES {
            for step in 0..400 {
                let flake = flake(index, step as f32 * 0.37, width, height);
                assert!((0.0..=width).contains(&flake.x), "{flake:?}");
                assert!(
                    (-flake.radius..=height + flake.radius).contains(&flake.y),
                    "{flake:?}"
                );
                assert!((1.0..=2.5).contains(&flake.radius));
                assert!((0.25..=0.5).contains(&flake.alpha));
            }
        }
    }

    #[test]
    fn flakes_fall() {
        // Within one pass over the screen a flake only moves down.
        let before = flake(3, 0.0, 360.0, 100_000.0);
        let after = flake(3, 1.0, 360.0, 100_000.0);
        assert!(after.y > before.y + MIN_SPEED - 1.0);
        assert!(after.y < before.y + MIN_SPEED + SPEED_RANGE + 1.0);
        // The same moment gives the same picture: nothing is stored.
        assert_eq!(flake(3, 1.0, 360.0, 720.0), flake(3, 1.0, 360.0, 720.0));
    }

    #[test]
    fn a_redraw_moves_a_flake_by_a_pixel_or_two() {
        let step = FRAME_INTERVAL.as_secs_f32();
        assert!(MIN_SPEED * step >= 0.5);
        assert!((MIN_SPEED + SPEED_RANGE) * step <= 2.5);
    }

    #[test]
    fn the_effect_is_off_on_a_phone_gpu_and_when_saving_power() {
        assert!(effect_wanted(false, false));
        assert!(!effect_wanted(true, false));
        assert!(!effect_wanted(false, true));
    }

    #[test]
    fn battery_detection() {
        assert!(is_system_battery("Battery\n", None));
        assert!(is_system_battery("Battery\n", Some("System\n")));
        // A wireless mouse reports a battery too.
        assert!(!is_system_battery("Battery\n", Some("Device\n")));
        assert!(!is_system_battery("Mains\n", None));
        assert!(!is_system_battery("USB\n", None));
    }

    #[test]
    fn environment_overrides_the_power_source() {
        assert!(snow_allowed(None, false));
        assert!(!snow_allowed(None, true));
        assert!(snow_allowed(Some("1"), true));
        assert!(!snow_allowed(Some("0"), false));
        // Anything else is ignored.
        assert!(!snow_allowed(Some("maybe"), true));
    }
}
