//! The seasonal snowfall over the sidebar and the chat (24 December to
//! 5 January).
//!
//! A few dozen small dots drawn as plain render nodes: no shader (the old
//! `gsk::GLShader` one does not exist on the `ngl`/`vulkan` renderers and
//! sampled 25 times per pixel on `gl`). It redraws 25 times a second, only
//! while mapped and while the window is not suspended. Every redraw damages
//! most of the window, so on a device that runs on a battery the effect is
//! off unless `PAPER_PLANE_SNOW=1` asks for it (`PAPER_PLANE_SNOW=0` turns it
//! off anywhere).

use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Time between redraws: 25 frames a second is smooth for slow flakes.
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(40);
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
    let speed = 18.0 + 30.0 * hash(index, 78.233);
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
        pub(super) suspended_watch:
            RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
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
            obj.watch_suspended();
            obj.update_timer();
        }

        fn unmap(&self) {
            self.obj().stop();
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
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
    fn window(&self) -> Option<gtk::Window> {
        self.root().and_downcast::<gtk::Window>()
    }

    /// Follows the toplevel's `suspended` state while mapped.
    fn watch_suspended(&self) {
        let imp = self.imp();
        if imp.suspended_watch.borrow().is_some() {
            return;
        }
        let Some(window) = self.window() else {
            return;
        };
        let handler = window.connect_suspended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.update_timer()
        ));
        imp.suspended_watch
            .replace(Some((window.downgrade(), handler)));
    }

    /// Runs the redraw timer exactly while the snow can be seen: mapped and
    /// the window not suspended (covered, minimised, screen off).
    fn update_timer(&self) {
        let imp = self.imp();
        let active = self.is_mapped() && !self.window().is_some_and(|window| window.is_suspended());

        if !active {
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
                    if obj.is_mapped() {
                        obj.queue_draw();
                        glib::ControlFlow::Continue
                    } else {
                        // Unmap removes the timer; never outlive it.
                        obj.imp().timer.take();
                        glib::ControlFlow::Break
                    }
                }
            ),
        );
        imp.timer.replace(Some(timer));
        self.queue_draw();
    }

    /// Stops all work; called on unmap and dispose.
    fn stop(&self) {
        let imp = self.imp();
        if let Some(timer) = imp.timer.take() {
            timer.remove();
        }
        if let Some((window, handler)) = imp.suspended_watch.take()
            && let Some(window) = window.upgrade()
        {
            window.disconnect(handler);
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
        assert!(after.y > before.y + 17.0 && after.y < before.y + 49.0);
        // The same moment gives the same picture: nothing is stored.
        assert_eq!(flake(3, 1.0, 360.0, 720.0), flake(3, 1.0, 360.0, 720.0));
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
