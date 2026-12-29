use std::cell::RefCell;

use gettextrs::gettext;
use gtk::glib;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::snippet::snippet_markup;
use crate::model;
use crate::strings;
use crate::ui;

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct MessageRow {
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) query: RefCell<String>,
        pub(super) avatar: ui::Avatar,
        pub(super) title: gtk::Label,
        pub(super) date: gtk::Label,
        pub(super) snippet: gtk::Label,
    }

    impl Default for MessageRow {
        fn default() -> Self {
            Self {
                message: Default::default(),
                query: Default::default(),
                avatar: ui::Avatar::new(),
                title: gtk::Label::builder()
                    .ellipsize(pango::EllipsizeMode::End)
                    .xalign(0.0)
                    .hexpand(true)
                    .build(),
                date: gtk::Label::builder().single_line_mode(true).build(),
                snippet: gtk::Label::builder()
                    .ellipsize(pango::EllipsizeMode::End)
                    .xalign(0.0)
                    .single_line_mode(true)
                    .use_markup(true)
                    .build(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageRow {
        const NAME: &'static str = "PaplSidebarSearchMessageRow";
        type Type = super::MessageRow;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BoxLayout>();
            // Shares the chat/user result row's spacing rules.
            klass.set_css_name("sidebarsearchitemrow");
        }
    }

    impl ObjectImpl for MessageRow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();

            self.avatar.set_size(32);
            self.avatar.set_valign(gtk::Align::Center);
            self.avatar.set_parent(obj);

            self.title.add_css_class("heading");
            self.date.add_css_class("caption");
            self.date.add_css_class("dim-label");
            self.date.add_css_class("numeric");
            self.snippet.add_css_class("small-body");
            self.snippet.add_css_class("dim-label");

            let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            head.append(&self.title);
            head.append(&self.date);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
            text.set_hexpand(true);
            text.set_valign(gtk::Align::Center);
            text.append(&head);
            text.append(&self.snippet);
            text.set_parent(obj);
        }

        fn dispose(&self) {
            let mut child = self.obj().first_child();
            while let Some(widget) = child {
                child = widget.next_sibling();
                widget.unparent();
            }
        }
    }

    impl WidgetImpl for MessageRow {}
}

glib::wrapper! {
    /// A found message in the global search: the chat's avatar and title, the
    /// date and a one-line snippet with the match emphasised.
    pub(crate) struct MessageRow(ObjectSubclass<imp::MessageRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MessageRow {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl MessageRow {
    pub(crate) fn set_message(&self, message: &model::Message, query: &str) {
        let imp = self.imp();
        if imp.message.upgrade().as_ref() == Some(message) && *imp.query.borrow() == query {
            return;
        }
        imp.message.set(Some(message));
        imp.query.replace(query.to_owned());

        let chat = message.chat_();
        imp.avatar.set_item(Some(chat.clone().upcast()));
        imp.title.set_label(&if chat.is_own_chat() {
            gettext("Saved Messages")
        } else {
            chat.title()
        });
        imp.date
            .set_label(&super::super::timestamp_text(message.date() as i64));

        // In groups the snippet names who wrote the message.
        let mut text = String::new();
        let is_group = match chat.chat_type() {
            model::ChatType::BasicGroup(_) => true,
            model::ChatType::Supergroup(group) => !group.is_channel(),
            model::ChatType::Private(_) | model::ChatType::Secret(_) => false,
        };
        if is_group {
            text.push_str(&strings::message_sender(&message.sender(), false));
            text.push_str(": ");
        }
        let prefix_len = text.chars().count();
        text.push_str(&strings::message_content(message));
        // The sender prefix must stay visible, so only the content is windowed
        // when the match sits deep inside a long message.
        let markup = if prefix_len == 0 {
            snippet_markup(&text, query)
        } else {
            let (prefix, content) = text.split_at(
                text.char_indices()
                    .nth(prefix_len)
                    .map(|(index, _)| index)
                    .unwrap_or(text.len()),
            );
            format!(
                "{}{}",
                glib::markup_escape_text(prefix),
                snippet_markup(content, query)
            )
        };
        imp.snippet.set_markup(&markup);
    }
}
