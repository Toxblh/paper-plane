use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

fn particle_texture() -> &'static gdk::Texture {
    static PARTICLE_TEXTURE: OnceLock<gdk::Texture> = OnceLock::new();
    PARTICLE_TEXTURE.get_or_init(|| {
        let bytes = glib::Bytes::from_static(include_bytes!("turbulence_2x.png"));
        gdk::Texture::from_bytes(&bytes).unwrap()
    })
}

/// The longest side of the downscaled copy of the child that stands in for a
/// blur: a few dozen pixels stretched back over the widget are smooth, and
/// need no shader (`gsk::GLShader` is gone from the default renderers).
const BLUR_SIDE: f32 = 24.0;
/// Box blur passes over the downscaled copy and their radius, in its pixels.
const BLUR_PASSES: usize = 3;
const BLUR_RADIUS: usize = 2;
/// Time between redraws of the drifting particles: 20 frames a second.
const PARTICLE_INTERVAL: std::time::Duration = std::time::Duration::from_millis(50);

/// The size of the downscaled copy for a `width`×`height` widget and the
/// factor it is scaled by.
fn blur_size(width: f32, height: f32) -> (i32, i32, f32) {
    let longest = width.max(height);
    if longest.is_nan() || longest <= 0.0 {
        return (1, 1, 1.0);
    }
    let factor = (BLUR_SIDE / longest).min(1.0);
    (
        // Less a hair, so that float noise on an exact size does not add
        // a pixel.
        ((width * factor - 0.01).ceil() as i32).max(1),
        ((height * factor - 0.01).ceil() as i32).max(1),
        factor,
    )
}

/// One box blur pass along one axis of a 4-channel image, edges clamped.
fn box_blur_axis(source: &[u8], target: &mut [u8], width: usize, height: usize, horizontal: bool) {
    let (length, lines) = if horizontal {
        (width, height)
    } else {
        (height, width)
    };
    let window = (2 * BLUR_RADIUS + 1) as u32;
    for line in 0..lines {
        for position in 0..length {
            let mut sum = [0u32; 4];
            for offset in 0..=2 * BLUR_RADIUS {
                let sample = (position + offset)
                    .saturating_sub(BLUR_RADIUS)
                    .min(length - 1);
                let (x, y) = if horizontal {
                    (sample, line)
                } else {
                    (line, sample)
                };
                let index = (y * width + x) * 4;
                for channel in 0..4 {
                    sum[channel] += u32::from(source[index + channel]);
                }
            }
            let (x, y) = if horizontal {
                (position, line)
            } else {
                (line, position)
            };
            let index = (y * width + x) * 4;
            for channel in 0..4 {
                target[index + channel] = ((sum[channel] + window / 2) / window) as u8;
            }
        }
    }
}

/// Blurs a small 4-channel image in place (a few box passes approximate a
/// gaussian).
fn blur_pixels(pixels: &mut [u8], width: usize, height: usize) {
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return;
    }
    let mut scratch = vec![0u8; pixels.len()];
    for _ in 0..BLUR_PASSES {
        box_blur_axis(pixels, &mut scratch, width, height, true);
        box_blur_axis(&scratch, pixels, width, height, false);
    }
}

mod imp {
    use super::*;

    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::SpoilerOverlay)]
    pub struct SpoilerOverlay {
        pub(super) start_time: Cell<i64>,
        pub(super) reveal_progress: Cell<f32>,
        pub(super) click_point: Cell<(f32, f32)>,

        pub(super) blurred_texture_cache: RefCell<Option<(gdk::Texture, (f32, f32))>>,
        /// The slow redraw timer of the particles over a hidden child.
        pub(super) timer: RefCell<Option<glib::SourceId>>,
        pub(super) suspended_watch:
            RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,

        #[property(get)]
        pub(super) animation: OnceCell<adw::TimedAnimation>,

        #[property(get, set = Self::set_hidden)]
        pub(super) hidden: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SpoilerOverlay {
        const NAME: &'static str = "OriSpoilerOverlay";
        type Type = super::SpoilerOverlay;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for SpoilerOverlay {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn constructed(&self) {
            let widget = self.obj();

            self.reveal_progress.set(1.0);

            widget.connect_child_notify(|widget| {
                widget.imp().blurred_texture_cache.take();
            });

            self.parent_constructed();
            self.obj().connect_hidden_notify(|widget| {
                if widget.hidden() {
                    widget.imp().start_time.set(widget.time());
                }
                widget.update_timer();
            });

            let target = adw::CallbackAnimationTarget::new(clone!(
                #[weak]
                widget,
                move |progress| {
                    widget.imp().reveal_progress.set(progress as f32);
                    widget.queue_draw();
                }
            ));

            let animation = adw::TimedAnimation::builder()
                .widget(&*widget)
                .value_from(0.0)
                .value_to(1.0)
                .duration(1000)
                .easing(adw::Easing::EaseInOutCubic)
                .target(&target)
                .repeat_count(1)
                .build();

            self.animation.set(animation).unwrap();

            let controller = gtk::GestureClick::builder().button(1).build();

            controller.connect_pressed(clone!(
                #[weak]
                widget,
                move |_, _button, x, y| {
                    if widget.hidden() {
                        widget.imp().click_point.set((x as f32, y as f32));
                        widget.set_hidden(false);
                    }
                }
            ));

            self.obj().add_controller(controller);
        }

        fn dispose(&self) {
            self.obj().stop();
        }
    }

    impl WidgetImpl for SpoilerOverlay {
        // The particles drift only while the overlay is on screen.
        fn map(&self) {
            self.parent_map();
            let obj = self.obj();
            obj.watch_suspended();
            obj.update_timer();
        }

        fn unmap(&self) {
            self.obj().stop();
            self.parent_unmap();
        }

        fn unrealize(&self) {
            // The texture belongs to the renderer that is going away.
            self.blurred_texture_cache.take();
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.parent_snapshot(snapshot);

            let widget = self.obj();

            let width = widget.width() as f32;
            let height = widget.height() as f32;

            let bounds = graphene::Rect::new(0.0, 0.0, width, height);

            let (x, y) = if self.hidden.get() {
                (width * 0.5, height * 0.5)
            } else {
                self.click_point.get()
            };

            let center = &graphene::Point::new(x, y);

            let max_corner_length = [
                bounds.top_left(),
                bounds.top_right(),
                bounds.bottom_left(),
                bounds.bottom_right(),
            ]
            .into_iter()
            .map(|v| (v.distance(center)).0)
            .max_by(|this, other| this.partial_cmp(other).unwrap())
            .unwrap();

            let progress = self.reveal_progress.get();
            let radius = max_corner_length * progress;

            if radius > 0.0 {
                snapshot.push_mask(gsk::MaskMode::InvertedAlpha);

                snapshot.append_radial_gradient(
                    &bounds,
                    &graphene::Point::new(x, y),
                    radius,
                    radius,
                    0.0,
                    1.0,
                    &[
                        gsk::ColorStop::new(0.0, gdk::RGBA::BLACK),
                        gsk::ColorStop::new(progress, gdk::RGBA::BLACK),
                        gsk::ColorStop::new((progress + 0.5).min(1.0), gdk::RGBA::TRANSPARENT),
                        gsk::ColorStop::new(1.0, gdk::RGBA::TRANSPARENT),
                    ],
                );
                snapshot.pop();
            }

            self.render_blur_texture(snapshot, &bounds);

            let time = widget.time() - self.start_time.get();
            let time = time as f32 / 50000.0;

            let speed_modifiers = &[
                (0.468, 0.287),
                (0.305, 0.1967),
                (0.316, 0.3239),
                (-0.0239, 0.7745),
                (-0.0736, 0.2023),
                (0.5138, -0.15),
                (0.5603, -0.8172),
                (-0.8098, -0.8822),
            ];

            self.render_particle_layers(snapshot, &bounds, time, speed_modifiers);

            if radius > 0.0 {
                snapshot.pop();
            }
        }
    }

    impl BinImpl for SpoilerOverlay {}

    impl SpoilerOverlay {
        fn set_hidden(&self, hidden: bool) {
            let animation = self.animation.get().unwrap();
            animation.set_reverse(hidden);
            animation.play();

            self.hidden.set(hidden);
        }

        /// The stand-in for a blurred child: the child rendered once at a
        /// few dozen pixels, blurred on the CPU and stretched over the
        /// widget. Cached until the size or the child changes.
        fn render_blur_texture(&self, snapshot: &gtk::Snapshot, bounds: &graphene::Rect) {
            let current_size = (bounds.width(), bounds.height());

            match self.blurred_texture_cache.borrow().as_ref() {
                Some((texture, size)) if *size == current_size => {
                    snapshot.append_scaled_texture(texture, gsk::ScalingFilter::Linear, bounds);
                    return;
                }
                _ => {}
            };

            let backdrop = gdk::RGBA::new(0.3, 0.3, 0.3, 1.0);
            let texture = self
                .obj()
                .native()
                .and_then(|native| native.renderer())
                .and_then(|renderer| {
                    let (width, height, factor) = blur_size(bounds.width(), bounds.height());

                    let small = gtk::Snapshot::new();
                    small.scale(factor, factor);
                    small.append_color(&backdrop, bounds);
                    self.parent_snapshot(&small);
                    let node = small.to_node()?;

                    let rendered = renderer.render_texture(
                        node,
                        Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)),
                    );

                    // `download` yields premultiplied BGRA (ARGB32 in memory
                    // order on little endian), 4 bytes a pixel.
                    let (width, height) = (rendered.width(), rendered.height());
                    if width <= 0 || height <= 0 {
                        return None;
                    }
                    let stride = width as usize * 4;
                    let mut pixels = vec![0u8; stride * height as usize];
                    rendered.download(&mut pixels, stride);
                    blur_pixels(&mut pixels, width as usize, height as usize);

                    let format = if cfg!(target_endian = "little") {
                        gdk::MemoryFormat::B8g8r8a8Premultiplied
                    } else {
                        gdk::MemoryFormat::A8r8g8b8Premultiplied
                    };
                    Some(
                        gdk::MemoryTexture::new(
                            width,
                            height,
                            format,
                            &glib::Bytes::from_owned(pixels),
                            stride,
                        )
                        .upcast::<gdk::Texture>(),
                    )
                });

            match texture {
                Some(texture) => {
                    snapshot.append_scaled_texture(&texture, gsk::ScalingFilter::Linear, bounds);
                    self.blurred_texture_cache
                        .replace(Some((texture, current_size)));
                }
                None => {
                    log::debug!("no renderer for the spoiler blur, drawing a flat cover");
                    snapshot.append_color(&backdrop, bounds);
                }
            }
        }

        fn render_particle_layers(
            &self,
            snapshot: &gtk::Snapshot,
            bounds: &graphene::Rect,
            time: f32,
            speed_modifiers: &[(f32, f32)],
        ) {
            let texture = particle_texture();

            let texture_bounds = {
                // Texture have 2x size, so we divide it to scale correctly;
                let width = texture.width() as f32 / 2.0;
                let height = texture.height() as f32 / 2.0;

                graphene::Rect::new(0.0, 0.0, width, height)
            };

            for (x, y) in speed_modifiers {
                let x = x * time;
                let y = y * time;

                snapshot.push_repeat(bounds, None);
                snapshot.translate(&graphene::Point::new(x, y));
                snapshot.append_texture(texture, &texture_bounds);
                snapshot.translate(&graphene::Point::new(-x, -y));
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    #[doc(alias = "OriSpoilerOverlay")]
    /// Telegram-like spoiler widget
    ///
    /// It displays blur and particles over the widget
    /// and removes them with animation after a click
    ///
    /// # Properties
    ///
    /// * Hidden: [bool].
    /// Set to [true] to hide the child and
    /// it will appear automatically when user clicks the [overlay](super::SpoilerOverlay).
    ///
    /// * Animation: readonly [adw::TimedAnimation].
    /// Controls how overlay appears and disappears,
    /// It was made as a property to be visible in the Inspector
    ///
    /// # Bluerpint example
    /// ```blp
    /// $OriSpoilerOverlay {
    ///     child: Picture {
    ///         file: "some file";
    ///     }
    ///
    ///     hidden: true;
    /// }
    /// ```
    pub struct SpoilerOverlay(ObjectSubclass<imp::SpoilerOverlay>)
        @extends adw::Bin, gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl SpoilerOverlay {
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

    /// Runs the single particle timer exactly while the particles can be
    /// seen: the child hidden, the widget mapped, the window not suspended.
    fn update_timer(&self) {
        let imp = self.imp();
        let active = self.hidden()
            && self.is_mapped()
            && !self.window().is_some_and(|window| window.is_suspended());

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
            PARTICLE_INTERVAL,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    if obj.is_mapped() && obj.hidden() {
                        obj.queue_draw();
                        glib::ControlFlow::Continue
                    } else {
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

    /// Force remove current blur texture from the cache
    ///
    /// [SpoilerOverlay] automatically refreshes blur on size change or when the child it replaced
    /// but it doesn't handle when the child redraws something
    pub fn refresh_blur(&self) {
        self.imp().blurred_texture_cache.take();
    }

    fn time(&self) -> i64 {
        self.frame_clock()
            .and_then(|clk| clk.current_timings())
            .map(|t| t.frame_time())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_copy_is_small_and_keeps_the_aspect() {
        assert_eq!(blur_size(240.0, 120.0), (24, 12, 0.1));
        assert_eq!(blur_size(100.0, 400.0).0, 6);
        assert_eq!(blur_size(100.0, 400.0).1, 24);
        // Never enlarged, never empty.
        assert_eq!(blur_size(10.0, 8.0), (10, 8, 1.0));
        assert_eq!(blur_size(0.0, 0.0), (1, 1, 1.0));
    }

    #[test]
    fn blur_keeps_a_flat_image_and_spreads_a_dot() {
        let (width, height) = (9, 7);
        let mut flat = vec![77u8; width * height * 4];
        blur_pixels(&mut flat, width, height);
        assert!(flat.iter().all(|&value| value == 77));

        let mut dot = vec![0u8; width * height * 4];
        let centre = (3 * width + 4) * 4;
        dot[centre..centre + 4].fill(255);
        blur_pixels(&mut dot, width, height);
        // The peak dropped, the neighbours rose, and the brightest pixel
        // stayed in place.
        assert!(dot[centre] < 255 && dot[centre] > 0);
        assert!(dot[centre + 4] > 0 && dot[centre - 4] > 0);
        let brightest = dot.chunks(4).map(|pixel| pixel[0]).max().unwrap();
        assert_eq!(dot[centre], brightest);
    }

    #[test]
    fn blur_ignores_a_short_buffer() {
        let mut pixels = vec![9u8; 8];
        blur_pixels(&mut pixels, 4, 4);
        assert_eq!(pixels, vec![9u8; 8]);
    }
}
