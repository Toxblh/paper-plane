use gtk::cairo;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use gtk::graphene;

/// Time between redraws while spinning: 30 frames a second.
const FRAME_INTERVAL: std::time::Duration = std::time::Duration::from_millis(33);
/// Microseconds per radian of rotation.
const MICROS_PER_RADIAN: f64 = 300_000.0;
/// The arc length is drawn in this many steps of the full circle, so that a
/// slowly growing progress does not rasterise a new arc on every frame.
const PROGRESS_STEPS: f64 = 90.0;
/// The shortest arc shown, as a share of the circle.
const MIN_PROGRESS: f64 = 0.04;

/// What a rasterised arc was drawn for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ArcKey {
    /// Side of the square texture in device pixels.
    side: i32,
    /// Arc length in `PROGRESS_STEPS` of the circle.
    steps: i32,
    color: [u8; 4],
}

/// The arc length to draw for `progress`, in `PROGRESS_STEPS` of the circle.
fn arc_steps(progress: f64) -> i32 {
    let progress = if progress.is_nan() { 0.0 } else { progress };
    (progress.clamp(MIN_PROGRESS, 1.0) * PROGRESS_STEPS).round() as i32
}

/// The rotation of the arc `micros` after the start, in degrees clockwise
/// from the top.
fn rotation_degrees(micros: i64) -> f32 {
    let radians = (micros.max(0) as f64 / MICROS_PER_RADIAN) % std::f64::consts::TAU;
    radians.to_degrees() as f32
}

/// The arc from the top clockwise, drawn once with Cairo; each frame only
/// rotates the texture.
fn rasterize_arc(key: &ArcKey, scale: f64) -> Option<gdk::Texture> {
    if key.side <= 0 {
        return None;
    }
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, key.side, key.side).ok()?;
    {
        let context = cairo::Context::new(&surface).ok()?;
        let [red, green, blue, alpha] = key.color.map(|channel| f64::from(channel) / 255.0);
        context.set_source_rgba(red, green, blue, alpha);
        context.set_line_width(2.0 * scale);

        let half = f64::from(key.side) / 2.0;
        let radius = half - 2.0 * scale;
        if radius <= 0.0 {
            return None;
        }
        let start = -std::f64::consts::FRAC_PI_2;
        let sweep = f64::from(key.steps) / PROGRESS_STEPS * std::f64::consts::TAU;
        context.arc(half, half, radius, start, start + sweep);
        context.stroke().ok()?;
    }
    surface.flush();

    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let bytes = glib::Bytes::from(&*data);
    // Cairo's ARGB32 is premultiplied and native-endian.
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    Some(gdk::MemoryTexture::new(key.side, key.side, format, &bytes, stride).upcast())
}

mod imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::LoadingIndicator)]
    pub struct LoadingIndicator {
        /// Monotonic time (µs) the spinning started at.
        pub(super) start_time: Cell<i64>,
        pub(super) timer: RefCell<Option<glib::SourceId>>,
        pub(super) suspended_watch:
            RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
        pub(super) arc: RefCell<Option<(ArcKey, gdk::Texture)>>,

        #[property(get, set = Self::set_progress, minimum = 0.0, maximum = 1.0)]
        pub(super) progress: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for LoadingIndicator {
        const NAME: &'static str = "OriLoadingIndicator";
        type Type = super::LoadingIndicator;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("loadingindicator");
        }
    }

    impl ObjectImpl for LoadingIndicator {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            Self::derived_set_property(self, id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            Self::derived_property(self, id, pspec)
        }

        fn dispose(&self) {
            self.obj().stop();
        }
    }

    impl WidgetImpl for LoadingIndicator {
        // Mapped, not merely visible: a visible indicator inside a hidden or
        // scrolled-away parent must not spin.
        fn map(&self) {
            self.parent_map();
            let obj = self.obj();
            self.start_time.set(glib::monotonic_time());
            obj.watch_suspended();
            obj.update_timer();
        }

        fn unmap(&self) {
            self.obj().stop();
            self.parent_unmap();
        }

        fn unrealize(&self) {
            self.arc.take();
            self.parent_unrealize();
        }

        fn measure(&self, _orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if for_size < 0 {
                (0, 32, -1, -1)
            } else {
                (0, for_size, -1, -1)
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let size = widget.width() as f32;
            if size <= 0.0 {
                return;
            }
            let scale = widget.scale_factor().max(1);
            let color = widget.color();
            let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            let key = ArcKey {
                side: widget.width() * scale,
                steps: arc_steps(self.progress.get()),
                color: [
                    channel(color.red()),
                    channel(color.green()),
                    channel(color.blue()),
                    channel(color.alpha()),
                ],
            };

            let cached = match &*self.arc.borrow() {
                Some((cached_key, texture)) if *cached_key == key => Some(texture.clone()),
                _ => None,
            };
            let texture = match cached {
                Some(texture) => texture,
                None => {
                    let Some(texture) = rasterize_arc(&key, f64::from(scale)) else {
                        return;
                    };
                    self.arc.replace(Some((key, texture.clone())));
                    texture
                }
            };

            let half = size / 2.0;
            let elapsed = glib::monotonic_time() - self.start_time.get();

            snapshot.save();
            snapshot.translate(&graphene::Point::new(half, half));
            snapshot.rotate(rotation_degrees(elapsed));
            snapshot.translate(&graphene::Point::new(-half, -half));
            snapshot.append_texture(&texture, &graphene::Rect::new(0.0, 0.0, size, size));
            snapshot.restore();
        }
    }

    impl LoadingIndicator {
        fn set_progress(&self, progress: f64) {
            let old = self.progress.replace(progress);
            // A stopped indicator (suspended window) still shows the new arc
            // on its next frame.
            if arc_steps(old) != arc_steps(progress) {
                self.obj().queue_draw();
            }
        }
    }
}

glib::wrapper! {
    #[doc(alias = "OriLoadingIndicator")]
    /// Circular loading indicator
    ///
    /// # Properties
    /// * progress: [f64] between 0 and 1
    pub struct LoadingIndicator(ObjectSubclass<imp::LoadingIndicator>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl LoadingIndicator {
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

    /// Runs the single redraw timer exactly while the indicator can be seen:
    /// mapped and the window not suspended.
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
        if let Some((window, handler)) = imp.suspended_watch.take() {
            if let Some(window) = window.upgrade() {
                window.disconnect(handler);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_length_is_quantised_and_never_empty() {
        assert_eq!(arc_steps(0.0), 4);
        assert_eq!(arc_steps(f64::NAN), 4);
        assert_eq!(arc_steps(0.5), 45);
        assert_eq!(arc_steps(1.0), 90);
        assert_eq!(arc_steps(7.0), 90);
        // A small step of progress keeps the rasterised arc.
        assert_eq!(arc_steps(0.500), arc_steps(0.504));
    }

    #[test]
    fn rotation_wraps() {
        assert_eq!(rotation_degrees(0), 0.0);
        assert_eq!(rotation_degrees(-5), 0.0);
        // One radian after 0.3 s.
        assert!((rotation_degrees(300_000) - 57.29578).abs() < 1e-3);
        for micros in [1_i64, 1_884_955, 10_000_000, i64::MAX / 2] {
            assert!((0.0..360.0).contains(&rotation_degrees(micros)));
        }
    }
}
