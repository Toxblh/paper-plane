//! A navigation page that is drawn from one image while it slides.
//!
//! Every frame of a transition draws the page that comes and the page that
//! goes whole (180–260 operations on the phone, 5–6 ms, where a frame of a
//! scrolling list has 50). Nothing on the two pages changes meanwhile, so
//! from the moment the transition starts to its end the page's content is
//! a node named [`SLIDE_MARK`]: a GTK with `build-aux/patches/gtk/0026`
//! draws it into an image once and draws the image in the frames after
//! that. Any other GTK draws it as it is.
//!
//! A page whose content does change during the transition (a chat that is
//! still being filled) would have its image made again in every frame, so
//! after the second snapshot within one transition the page is drawn as it
//! is. `PAPER_PLANE_SLIDE_IMAGE=0`: always as it is.

use std::cell::Cell;

use adw::subclass::prelude::*;
use gtk::glib;
use gtk::gsk;
use gtk::prelude::*;

/// The message of the debug node that says its child is a page in a
/// transition (GTK patch 0026).
const SLIDE_MARK: &str = "pp-cache-near";

/// Snapshots of one transition that are marked: the one the transition
/// starts with, and one more (a caret that blinks, a badge).
const MARKED_SNAPSHOTS: u32 = 2;

fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_SLIDE_IMAGE").is_none_or(|value| value != "0"))
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct SlidePage {
        /// In a transition.
        pub(super) sliding: Cell<bool>,
        /// Snapshots taken in this transition.
        pub(super) snapshots: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SlidePage {
        const NAME: &'static str = "PaplSlidePage";
        type Type = super::SlidePage;
        type ParentType = adw::NavigationPage;
    }

    impl ObjectImpl for SlidePage {}

    impl WidgetImpl for SlidePage {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if !self.sliding.get() || self.snapshots.get() >= MARKED_SNAPSHOTS {
                self.parent_snapshot(snapshot);
                return;
            }
            self.snapshots.set(self.snapshots.get() + 1);
            let content = gtk::Snapshot::new();
            self.parent_snapshot(&content);
            if let Some(node) = content.to_node() {
                snapshot.append_node(gsk::DebugNode::new(&node, SLIDE_MARK.into()));
            }
        }

        fn unmap(&self) {
            self.set_sliding(false);
            self.parent_unmap();
        }
    }

    impl NavigationPageImpl for SlidePage {
        fn showing(&self) {
            self.parent_showing();
            self.set_sliding(true);
        }

        fn shown(&self) {
            self.parent_shown();
            self.set_sliding(false);
        }

        fn hiding(&self) {
            self.parent_hiding();
            self.set_sliding(true);
        }

        fn hidden(&self) {
            self.parent_hidden();
            self.set_sliding(false);
        }
    }

    impl SlidePage {
        fn set_sliding(&self, sliding: bool) {
            if !enabled() || self.sliding.replace(sliding) == sliding {
                return;
            }
            self.snapshots.set(0);
            self.obj().queue_draw();
        }
    }
}

glib::wrapper! {
    pub(crate) struct SlidePage(ObjectSubclass<imp::SlidePage>)
        @extends gtk::Widget, adw::NavigationPage,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}
