//! The media viewer's canvas: shows one paintable (a photo texture or a
//! playing media stream) fitted into the widget, with zoom (scroll, pinch,
//! double click), drag-to-pan and 90° rotation. The geometry lives in
//! [`crate::utils::viewer_math`].

use std::cell::Cell;
use std::cell::RefCell;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::utils::viewer_math;
use crate::utils::viewer_math::Swipe;

/// Pointer travel (px) after which a press counts as a drag, not a click.
const DRAG_THRESHOLD: f64 = 6.0;

type SwipeCallback = Box<dyn Fn(Swipe)>;
type ClickCallback = Box<dyn Fn(bool)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct ZoomPicture {
        pub(super) paintable: RefCell<Option<gdk::Paintable>>,
        pub(super) paintable_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) zoom: Cell<f64>,
        /// Image centre relative to the widget centre.
        pub(super) pan: Cell<(f64, f64)>,
        /// Clockwise quarter turns, 0–3.
        pub(super) rotation: Cell<u8>,
        /// Scale of the viewer's reveal about the bottom centre; 0 means none.
        pub(super) reveal_scale: Cell<f32>,
        pub(super) pointer: Cell<(f64, f64)>,
        pub(super) drag_start_pan: Cell<(f64, f64)>,
        pub(super) dragged: Cell<bool>,
        pub(super) pinch_start_zoom: Cell<f64>,
        pub(super) on_swipe: RefCell<Option<SwipeCallback>>,
        pub(super) on_click: RefCell<Option<ClickCallback>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ZoomPicture {
        const NAME: &'static str = "PaplZoomPicture";
        type Type = super::ZoomPicture;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("zoompicture");
        }
    }

    impl ObjectImpl for ZoomPicture {
        fn constructed(&self) {
            self.parent_constructed();
            self.zoom.set(viewer_math::MIN_ZOOM);
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            obj.setup_controllers();
        }

        fn dispose(&self) {
            self.obj().set_paintable(gdk::Paintable::NONE);
        }
    }

    impl WidgetImpl for ZoomPicture {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(paintable) = self.paintable.borrow().clone() else {
                return;
            };
            let obj = self.obj();
            let (fit_w, fit_h) = obj.fitted_size();
            if fit_w <= 0.0 || fit_h <= 0.0 {
                return;
            }
            let zoom = self.zoom.get();
            let rotation = self.rotation.get();
            // The size to draw the unrotated paintable at.
            let (draw_w, draw_h) = if rotation % 2 == 1 {
                (fit_h * zoom, fit_w * zoom)
            } else {
                (fit_w * zoom, fit_h * zoom)
            };
            let (pan_x, pan_y) = self.pan.get();
            let centre_x = obj.width() as f64 / 2.0 + pan_x;
            let centre_y = obj.height() as f64 / 2.0 + pan_y;

            snapshot.save();
            let reveal = self.reveal_scale.get();
            if reveal > 0.0 && reveal != 1.0 {
                let (width, height) = (obj.width() as f32, obj.height() as f32);
                snapshot.translate(&graphene::Point::new(width / 2.0, height));
                snapshot.scale(reveal, reveal);
                snapshot.translate(&graphene::Point::new(-width / 2.0, -height));
            }
            snapshot.translate(&graphene::Point::new(centre_x as f32, centre_y as f32));
            snapshot.rotate(90.0 * f32::from(rotation));
            snapshot.translate(&graphene::Point::new(
                (-draw_w / 2.0) as f32,
                (-draw_h / 2.0) as f32,
            ));
            paintable.snapshot(snapshot, draw_w, draw_h);
            snapshot.restore();
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            // The viewport changed: the old pan may now leave an empty band.
            let obj = self.obj();
            self.pan.set(obj.clamped_pan(self.pan.get()));
        }
    }
}

glib::wrapper! {
    pub(crate) struct ZoomPicture(ObjectSubclass<imp::ZoomPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ZoomPicture {
    /// Shows `paintable` (or nothing). The view (zoom, pan, rotation) is
    /// kept, so a crisp photo can replace its placeholder in place; call
    /// [`Self::reset_view`] when switching to another item.
    pub(crate) fn set_paintable(&self, paintable: Option<&impl IsA<gdk::Paintable>>) {
        let imp = self.imp();
        if let Some(old) = imp.paintable.take() {
            for handler in imp.paintable_handlers.take() {
                old.disconnect(handler);
            }
        }
        if let Some(paintable) = paintable {
            let paintable = paintable.as_ref();
            let contents = paintable.connect_invalidate_contents(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.queue_draw()
            ));
            let size = paintable.connect_invalidate_size(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let imp = obj.imp();
                    imp.pan.set(obj.clamped_pan(imp.pan.get()));
                    obj.queue_draw();
                }
            ));
            imp.paintable_handlers.replace(vec![contents, size]);
            imp.paintable.replace(Some(paintable.clone()));
        }
        imp.pan.set(self.clamped_pan(imp.pan.get()));
        self.queue_draw();
    }

    /// Back to the fitted, unrotated view.
    /// Draws the picture scaled about the bottom centre while the viewer
    /// reveals itself (1 or 0: as is). The viewer scales only the picture:
    /// text drawn at a new scale in every frame is rasterised anew each time.
    pub(crate) fn set_reveal_scale(&self, scale: f32) {
        if self.imp().reveal_scale.replace(scale) != scale {
            self.queue_draw();
        }
    }

    pub(crate) fn reset_view(&self) {
        let imp = self.imp();
        imp.zoom.set(viewer_math::MIN_ZOOM);
        imp.pan.set((0.0, 0.0));
        imp.rotation.set(0);
        self.queue_draw();
    }

    pub(crate) fn zoom(&self) -> f64 {
        self.imp().zoom.get()
    }

    /// Multiplies the zoom by `factor`, about the centre of the view.
    pub(crate) fn zoom_by(&self, factor: f64) {
        self.set_zoom_about(self.zoom() * factor, (0.0, 0.0));
    }

    /// Back to the fitted size, keeping the rotation.
    pub(crate) fn reset_zoom(&self) {
        self.set_zoom_about(viewer_math::MIN_ZOOM, (0.0, 0.0));
    }

    /// Rotates by `quarter_turns` × 90° clockwise (negative: anticlockwise).
    pub(crate) fn rotate(&self, quarter_turns: i32) {
        let imp = self.imp();
        let rotation = (i32::from(imp.rotation.get()) + quarter_turns).rem_euclid(4) as u8;
        imp.rotation.set(rotation);
        imp.pan.set(self.clamped_pan(imp.pan.get()));
        self.queue_draw();
    }

    /// `f` is called when an unzoomed image is swiped sideways or down.
    pub(crate) fn connect_swipe(&self, f: impl Fn(Swipe) + 'static) {
        self.imp().on_swipe.replace(Some(Box::new(f)));
    }

    /// `f` is called on a primary click that was not a drag; its argument
    /// tells whether the click landed on the image (`false`: the backdrop).
    pub(crate) fn connect_clicked(&self, f: impl Fn(bool) + 'static) {
        self.imp().on_click.replace(Some(Box::new(f)));
    }

    fn viewport(&self) -> (f64, f64) {
        (self.width() as f64, self.height() as f64)
    }

    /// The on-screen size of the rotated image at zoom 1.
    fn fitted_size(&self) -> (f64, f64) {
        let imp = self.imp();
        let Some(paintable) = imp.paintable.borrow().clone() else {
            return (0.0, 0.0);
        };
        let image = (
            paintable.intrinsic_width() as f64,
            paintable.intrinsic_height() as f64,
        );
        viewer_math::fit_size(image, self.viewport(), imp.rotation.get())
    }

    fn content_size(&self) -> (f64, f64) {
        let (width, height) = self.fitted_size();
        let zoom = self.zoom();
        (width * zoom, height * zoom)
    }

    fn clamped_pan(&self, pan: (f64, f64)) -> (f64, f64) {
        viewer_math::clamp_pan(pan, self.content_size(), self.viewport())
    }

    /// Sets the zoom, keeping the image point under `anchor` (relative to
    /// the widget centre) where it is.
    fn set_zoom_about(&self, zoom: f64, anchor: (f64, f64)) {
        let imp = self.imp();
        let old_zoom = imp.zoom.get();
        let zoom = viewer_math::clamp_zoom(zoom);
        if zoom == old_zoom {
            return;
        }
        let pan = viewer_math::zoom_about(imp.pan.get(), anchor, old_zoom, zoom);
        imp.zoom.set(zoom);
        imp.pan.set(self.clamped_pan(pan));
        self.queue_draw();
    }

    /// Widget coordinates → offset from the widget centre.
    fn anchor_at(&self, x: f64, y: f64) -> (f64, f64) {
        let (width, height) = self.viewport();
        (x - width / 2.0, y - height / 2.0)
    }

    fn is_on_image(&self, x: f64, y: f64) -> bool {
        let (anchor_x, anchor_y) = self.anchor_at(x, y);
        let (pan_x, pan_y) = self.imp().pan.get();
        let (width, height) = self.content_size();
        (anchor_x - pan_x).abs() <= width / 2.0 && (anchor_y - pan_y).abs() <= height / 2.0
    }

    fn setup_controllers(&self) {
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, x, y| obj.imp().pointer.set((x, y))
        ));
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, dy| {
                let (x, y) = obj.imp().pointer.get();
                obj.set_zoom_about(
                    viewer_math::scroll_zoom(obj.zoom(), dy),
                    obj.anchor_at(x, y),
                );
                glib::Propagation::Stop
            }
        ));
        self.add_controller(scroll);

        let pinch = gtk::GestureZoom::new();
        pinch.connect_begin(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _| obj.imp().pinch_start_zoom.set(obj.zoom())
        ));
        pinch.connect_scale_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |gesture, scale| {
                let anchor = gesture
                    .bounding_box_center()
                    .map(|(x, y)| obj.anchor_at(x, y))
                    .unwrap_or_default();
                obj.set_zoom_about(obj.imp().pinch_start_zoom.get() * scale, anchor);
            }
        ));
        self.add_controller(pinch);

        let drag = gtk::GestureDrag::new();
        drag.set_button(gdk::BUTTON_PRIMARY);
        drag.connect_drag_begin(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _| {
                let imp = obj.imp();
                imp.dragged.set(false);
                imp.drag_start_pan.set(imp.pan.get());
            }
        ));
        drag.connect_drag_update(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, dx, dy| {
                let imp = obj.imp();
                if dx.abs() + dy.abs() > DRAG_THRESHOLD {
                    imp.dragged.set(true);
                }
                if obj.zoom() > viewer_math::MIN_ZOOM {
                    let (start_x, start_y) = imp.drag_start_pan.get();
                    imp.pan.set(obj.clamped_pan((start_x + dx, start_y + dy)));
                    obj.queue_draw();
                }
            }
        ));
        drag.connect_drag_end(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, dx, dy| {
                let imp = obj.imp();
                if !imp.dragged.get() || obj.zoom() > viewer_math::MIN_ZOOM {
                    return;
                }
                let Some(swipe) = viewer_math::classify_swipe(dx, dy) else {
                    return;
                };
                // The callback may replace the paintable or close the viewer;
                // hold no borrow that it could need mutably.
                let callback = imp.on_swipe.take();
                if let Some(callback) = callback {
                    callback(swipe);
                    if imp.on_swipe.borrow().is_none() {
                        imp.on_swipe.replace(Some(callback));
                    }
                }
            }
        ));
        self.add_controller(drag);

        let click = gtk::GestureClick::new();
        click.set_button(gdk::BUTTON_PRIMARY);
        click.connect_released(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, n_press, x, y| {
                let imp = obj.imp();
                if imp.dragged.get() {
                    return;
                }
                if n_press == 2 {
                    let target = if obj.zoom() > viewer_math::MIN_ZOOM {
                        viewer_math::MIN_ZOOM
                    } else {
                        viewer_math::DOUBLE_CLICK_ZOOM
                    };
                    obj.set_zoom_about(target, obj.anchor_at(x, y));
                    return;
                }
                let on_image = obj.is_on_image(x, y);
                let callback = imp.on_click.take();
                if let Some(callback) = callback {
                    callback(on_image);
                    if imp.on_click.borrow().is_none() {
                        imp.on_click.replace(Some(callback));
                    }
                }
            }
        ));
        self.add_controller(click);
    }
}
