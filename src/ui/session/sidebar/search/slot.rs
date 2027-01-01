//! A place in the list of search results.
//!
//! The list on screen holds places, not results: a new search gives the
//! places it already has other results to show and adds or drops places at
//! the end. A `GtkListView` keeps the row of an item that stays in its
//! model, and makes a row for every item that is new to it, whatever rows
//! it has just let go. With the results themselves as items every search
//! (every letter typed) made every row again; with places the rows stay
//! and each is told what to show (`Row::set_item`).

use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::Slot)]
    pub(crate) struct Slot {
        /// What the row of this place shows: a `Chat`, a `User`, a `Section`
        /// or a boxed `Hit`.
        #[property(get, set = Self::set_content, nullable, explicit_notify)]
        pub(super) content: RefCell<Option<glib::Object>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Slot {
        const NAME: &'static str = "PaplSidebarSearchSlot";
        type Type = super::Slot;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Slot {}

    impl Slot {
        fn set_content(&self, content: Option<glib::Object>) {
            if *self.content.borrow() == content {
                return;
            }
            self.content.replace(content);
            self.obj().notify_content();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Slot(ObjectSubclass<imp::Slot>);
}

impl Slot {
    pub(crate) fn new(content: &glib::Object) -> Self {
        glib::Object::builder().property("content", content).build()
    }
}
