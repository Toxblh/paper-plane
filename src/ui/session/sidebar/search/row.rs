use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct Row {
        /// A `Chat`, a `User`, a `Section` or a boxed `Hit`
        pub(super) item: glib::WeakRef<glib::Object>,
        pub(super) list_item: OnceCell<gtk::ListItem>,
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// The place of the list this row is bound to, when the list holds
        /// places, and the handler that follows what it shows.
        pub(super) slot: RefCell<Option<(super::super::slot::Slot, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Row {
        const NAME: &'static str = "PaplSidebarSearchRow";
        type Type = super::Row;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for Row {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<glib::Object>("item")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<gtk::ListItem>("list-item")
                        .write_only()
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.set_item(value.get().unwrap()),
                "list-item" => self.list_item.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "item" => obj.item().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some((slot, handler)) = self.slot.take() {
                slot.disconnect(handler);
            }
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Row {}
}

glib::wrapper! {
    pub(crate) struct Row(ObjectSubclass<imp::Row>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Row {
    /// What the list gives this row: a result, or a place of the list
    /// ([`Slot`](super::slot::Slot)), whose result the row then follows.
    pub(crate) fn set_item(&self, item: Option<&glib::Object>) {
        let imp = self.imp();
        if let Some((slot, handler)) = imp.slot.take() {
            slot.disconnect(handler);
        }
        match item.and_then(|item| item.downcast_ref::<super::slot::Slot>()) {
            Some(slot) => {
                let handler = slot.connect_content_notify(glib::clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |slot| obj.show_item(slot.content().as_ref())
                ));
                imp.slot.replace(Some((slot.clone(), handler)));
                self.show_item(slot.content().as_ref());
            }
            None => self.show_item(item),
        }
    }

    fn show_item(&self, item: Option<&glib::Object>) {
        if self.item().as_ref() == item {
            return;
        }

        let imp = self.imp();

        if item
            .as_ref()
            .map(|i| {
                i.type_() == model::Chat::static_type() || i.type_() == model::User::static_type()
            })
            .unwrap_or_default()
        {
            imp.list_item.get().unwrap().set_activatable(true);
            self.update_or_create_item_row(item);
        } else if let Some(section) = item
            .as_ref()
            .and_then(|i| i.downcast_ref::<ui::SidebarSearchSection>())
        {
            imp.list_item.get().unwrap().set_activatable(false);
            self.update_or_create_section_row(section.section_type());
        } else if let Some(hit) = item
            .as_ref()
            .and_then(|i| i.downcast_ref::<glib::BoxedAnyObject>())
            .and_then(|i| i.try_borrow::<super::Hit>().ok())
        {
            imp.list_item.get().unwrap().set_activatable(true);
            match &*hit {
                super::Hit::Message { message, query } => {
                    self.update_or_create_message_row(message, query)
                }
                super::Hit::Hashtag(tag) => {
                    self.update_or_create_text_row("system-search-symbolic", &format!("#{tag}"))
                }
                super::Hit::PublicPostsPrompt(query) => self.update_or_create_text_row(
                    "system-search-symbolic",
                    &crate::i18n::gettext_f(
                        "Search public posts for {query}",
                        &[("query", query)],
                    ),
                ),
            }
        } else {
            if let Some(child) = imp.child.take() {
                child.unparent();
            }

            if let Some(ref item) = item {
                log::warn!("Unexpected item type: {item:?}");
            }
        }

        imp.item.set(item);
        self.notify("item");
    }

    pub(crate) fn item(&self) -> Option<glib::Object> {
        self.imp().item.upgrade()
    }

    fn update_or_create_item_row(&self, item: Option<&glib::Object>) {
        let mut child_ref = self.imp().child.borrow_mut();
        match child_ref
            .as_ref()
            .and_then(|c| c.downcast_ref::<ui::SidebarSearchItemRow>())
        {
            Some(item_row) => {
                item_row.set_item(item);
            }
            None => {
                if let Some(old) = child_ref.take() {
                    old.unparent();
                }
                let item_row = ui::SidebarSearchItemRow::new(item);
                item_row.set_parent(self);
                *child_ref = Some(item_row.upcast());
            }
        }
    }

    fn update_or_create_message_row(&self, message: &model::Message, query: &str) {
        let mut child_ref = self.imp().child.borrow_mut();
        let row = match child_ref
            .as_ref()
            .and_then(|c| c.downcast_ref::<super::MessageRow>())
        {
            Some(row) => row.clone(),
            None => {
                if let Some(old) = child_ref.take() {
                    old.unparent();
                }
                let row = super::MessageRow::default();
                row.set_parent(self);
                *child_ref = Some(row.clone().upcast());
                row
            }
        };
        drop(child_ref);
        row.set_message(message, query);
    }

    /// A one-line result made of an icon and a text (hashtag suggestions and
    /// the public-posts prompt).
    fn update_or_create_text_row(&self, icon_name: &str, text: &str) {
        let mut child_ref = self.imp().child.borrow_mut();
        if let Some(old) = child_ref.take() {
            old.unparent();
        }
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        let icon = gtk::Image::from_icon_name(icon_name);
        icon.set_pixel_size(16);
        icon.set_margin_start(8);
        icon.set_margin_end(8);
        row.append(&icon);
        let label = gtk::Label::builder()
            .label(text)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .xalign(0.0)
            .hexpand(true)
            .build();
        row.append(&label);
        row.set_parent(self);
        *child_ref = Some(row.upcast());
    }

    fn update_or_create_section_row(&self, section_type: ui::SidebarSearchSectionType) {
        let mut child_ref = self.imp().child.borrow_mut();
        match child_ref
            .as_ref()
            .and_then(|c| c.downcast_ref::<ui::SidebarSearchSectionRow>())
        {
            Some(section_row) => {
                section_row.set_section_type(section_type);
            }
            None => {
                if let Some(old) = child_ref.take() {
                    old.unparent();
                }
                let section_row = ui::SidebarSearchSectionRow::new(section_type);
                section_row.set_parent(self);
                *child_ref = Some(section_row.upcast());
            }
        }
    }
}
