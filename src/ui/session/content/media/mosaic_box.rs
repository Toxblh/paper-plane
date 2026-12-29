//! A container that places its children on the frames of a
//! [`MosaicLayout`], scaled to the width it is given.

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::utils::mosaic_layout::MosaicLayout;
use crate::utils::mosaic_layout::scaled_frame;

/// The album never shrinks below this width; narrower bubbles would make the
/// small cells of a ten-item album unusable.
const MIN_WIDTH: i32 = 160;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MosaicBox {
        pub(super) layout: RefCell<MosaicLayout>,
        pub(super) cells: RefCell<Vec<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MosaicBox {
        const NAME: &'static str = "PaplMosaicBox";
        type Type = super::MosaicBox;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("mosaicbox");
        }
    }

    impl ObjectImpl for MosaicBox {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            for cell in self.cells.take() {
                cell.unparent();
            }
        }
    }

    impl WidgetImpl for MosaicBox {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let layout = self.layout.borrow();
            let natural_width = layout.width.round() as i32;
            if layout.frames.is_empty() || natural_width <= 0 {
                return (0, 0, -1, -1);
            }
            let minimum_width = MIN_WIDTH.min(natural_width);
            match orientation {
                gtk::Orientation::Horizontal => (minimum_width, natural_width, -1, -1),
                _ => {
                    let width = if for_size < 0 {
                        natural_width
                    } else {
                        for_size.clamp(minimum_width, natural_width)
                    };
                    let height = (layout.height * width as f64 / layout.width)
                        .round()
                        .max(1.0) as i32;
                    (height, height, -1, -1)
                }
            }
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let layout = self.layout.borrow();
            let cells = self.cells.borrow();
            // Never upscale past the natural size: a wide bubble (long
            // caption) keeps the album at its designed width, start-aligned.
            let target = (width as f64).min(layout.width);
            for (cell, frame) in cells.iter().zip(&layout.frames) {
                let (x, y, w, h) = scaled_frame(frame, layout.width, target);
                // GTK wants a measure before every allocation.
                let _ = cell.measure(gtk::Orientation::Horizontal, -1);
                cell.size_allocate(&gtk::Allocation::new(x, y, w, h), -1);
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MosaicBox(ObjectSubclass<imp::MosaicBox>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MosaicBox {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl MosaicBox {
    /// Replaces the content: `cells[i]` is placed on `layout.frames[i]`.
    pub(crate) fn set_cells(&self, layout: MosaicLayout, cells: Vec<gtk::Widget>) {
        let imp = self.imp();
        for cell in imp.cells.take() {
            cell.unparent();
        }
        for cell in &cells {
            cell.set_parent(self);
        }
        imp.layout.replace(layout);
        imp.cells.replace(cells);
        self.queue_resize();
    }
}
