//! The chat page with room for a panel under it.
//!
//! On the one-pane layout the emoji and sticker picker is not a page of its
//! own: it takes the lower part of the chat page, where the on-screen
//! keyboard would be, and the chat (header, history, composer) keeps the rest.
//! The split has to be decided at allocation time, from the height the page
//! really got: that height changes when the on-screen keyboard comes up for
//! the panel's search field, and nothing notifies about it.
//!
//! The panel is not part of the minimum size, so opening it never makes the
//! window ask for more room than the shell gives it.

use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::ui::session::adaptive;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct BottomPanelBin {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) panel: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BottomPanelBin {
        const NAME: &'static str = "PaplBottomPanelBin";
        type Type = super::BottomPanelBin;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for BottomPanelBin {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![glib::ParamSpecObject::builder::<gtk::Widget>("child").build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => {
                    if let Some(old) = self.child.take() {
                        old.unparent();
                    }
                    let child: Option<gtk::Widget> = value.get().unwrap();
                    if let Some(child) = &child {
                        child.set_parent(&*self.obj());
                    }
                    self.child.replace(child);
                }
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
            if let Some(panel) = self.panel.take() {
                panel.unparent();
            }
        }
    }

    impl WidgetImpl for BottomPanelBin {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.child
                .borrow()
                .as_ref()
                .map_or(gtk::SizeRequestMode::ConstantSize, |child| {
                    child.request_mode()
                })
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match &*self.child.borrow() {
                Some(child) => child.measure(orientation, for_size),
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let child = self.child.borrow();
            let chat_min = child.as_ref().map_or(0, |child| {
                child.measure(gtk::Orientation::Vertical, width).0
            });

            let mut panel_height = 0;
            if let Some(panel) = self.panel.borrow().as_ref().filter(|p| p.is_visible()) {
                let wanted = adaptive::picker_panel_height(height, chat_min);
                let panel_min = panel.measure(gtk::Orientation::Vertical, width).0;
                // A window too short for both shows the chat alone.
                let fits = wanted >= panel_min;
                panel.set_child_visible(fits);
                if fits {
                    panel_height = wanted;
                    panel.size_allocate(
                        &gtk::Allocation::new(0, height - panel_height, width, panel_height),
                        -1,
                    );
                }
            }

            if let Some(child) = &*child {
                child.size_allocate(
                    &gtk::Allocation::new(0, 0, width, (height - panel_height).max(chat_min)),
                    -1,
                );
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct BottomPanelBin(ObjectSubclass<imp::BottomPanelBin>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl BottomPanelBin {
    /// Puts `panel` under the chat, or takes the current one out. The panel
    /// takes room only while it is visible.
    pub(crate) fn set_panel(&self, panel: Option<&gtk::Widget>) {
        let imp = self.imp();
        if let Some(old) = imp.panel.take() {
            old.unparent();
        }
        if let Some(panel) = panel {
            panel.set_parent(self);
            imp.panel.replace(Some(panel.clone()));
        }
        self.queue_resize();
    }
}
