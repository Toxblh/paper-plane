use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/contact.ui")]
    #[properties(wrapper_type = super::MessageContact)]
    pub(crate) struct MessageContact {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) phone_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) add_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageContact {
        const NAME: &'static str = "PaplMessageContact";
        type Type = super::MessageContact;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageContact {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl WidgetImpl for MessageContact {}
    impl ui::MessageBaseImpl for MessageContact {}

    #[gtk::template_callbacks]
    impl MessageContact {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        #[template_callback]
        fn on_message_clicked(&self) {
            self.obj().open_chat();
        }

        #[template_callback]
        fn on_add_clicked(&self) {
            self.obj().add_contact();
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageContact(ObjectSubclass<imp::MessageContact>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageContact {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.message_bubble.update_from_message(message, false);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| obj.update_row(message)
        ));
        imp.handler.set(message, handler_id);
        self.update_row(message);

        imp.message.set(Some(message));
        self.notify("message");
    }
}

impl MessageContact {
    fn contact(&self) -> Option<(model::Message, tdlib::types::Contact)> {
        let message = self.imp().message.upgrade()?;
        match message.content().0 {
            tdlib::enums::MessageContent::MessageContact(data) => Some((message, data.contact)),
            _ => None,
        }
    }

    fn update_row(&self, message: &model::Message) {
        let tdlib::enums::MessageContent::MessageContact(data) = message.content().0 else {
            return;
        };
        let imp = self.imp();
        let contact = data.contact;
        let session = message.chat_().session_();

        let name = strings::contact_name(&contact.first_name, &contact.last_name);
        imp.name_label.set_label(&name);
        imp.phone_label
            .set_label(&format_phone_number(&contact.phone_number));
        imp.phone_label
            .set_visible(!contact.phone_number.is_empty());

        // A contact with a Telegram account shows its real avatar and can be
        // messaged; a bare phone number gets initials and can only be saved.
        let user = (contact.user_id != 0).then(|| session.user_or_fetch(contact.user_id));
        match &user {
            Some(user) => {
                imp.avatar.set_custom_text(None);
                imp.avatar.set_item(Some(user.clone().upcast()));
            }
            None => {
                imp.avatar.set_item(None);
                imp.avatar.set_custom_text(Some(&name));
            }
        }
        let is_me = contact.user_id == session.me_().id();
        imp.message_button.set_visible(user.is_some());
        imp.add_button
            .set_visible(!is_me && !user.as_ref().is_some_and(|user| user.is_contact()));
    }

    fn open_chat(&self) {
        let Some((message, contact)) = self.contact() else {
            return;
        };
        if contact.user_id == 0 {
            return;
        }
        let client_id = message.chat_().session_().client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::create_private_chat(contact.user_id, false, client_id).await
                {
                    Ok(tdlib::enums::Chat::Chat(chat)) => {
                        if let Some(session) = utils::ancestor::<_, ui::Session>(&obj) {
                            session.select_chat(chat.id);
                        }
                    }
                    Err(e) => {
                        log::warn!("Failed to open the chat with a contact: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }

    fn add_contact(&self) {
        let Some((message, contact)) = self.contact() else {
            return;
        };
        let client_id = message.chat_().session_().client_().id();
        let imported = tdlib::types::ImportedContact {
            phone_number: contact.phone_number,
            first_name: contact.first_name,
            last_name: contact.last_name,
            note: tdlib::types::FormattedText {
                text: String::new(),
                entities: Vec::new(),
            },
        };
        self.imp().add_button.set_sensitive(false);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                // A known user is saved directly; a bare phone number goes
                // through the import, which also finds the account if any.
                let result = if contact.user_id != 0 {
                    tdlib::functions::add_contact(contact.user_id, imported, false, client_id).await
                } else {
                    tdlib::functions::import_contacts(vec![imported], client_id)
                        .await
                        .map(|_| ())
                };
                let add_button = &obj.imp().add_button;
                add_button.set_sensitive(true);
                match result {
                    Ok(()) => {
                        add_button.set_visible(false);
                        utils::show_toast(&obj, gettext("Contact added"));
                    }
                    Err(e) => {
                        log::warn!("Failed to add a contact: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }
}

/// TDLib hands phone numbers over as bare digits; show them with the
/// international prefix.
pub(crate) fn format_phone_number(phone_number: &str) -> String {
    let trimmed = phone_number.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('+')
        || !trimmed.chars().all(|c| c.is_ascii_digit())
    {
        trimmed.to_string()
    } else {
        format!("+{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    use super::format_phone_number;

    #[test]
    fn phone_numbers_get_the_international_prefix() {
        assert_eq!(format_phone_number("15551234567"), "+15551234567");
        assert_eq!(format_phone_number("+15551234567"), "+15551234567");
        assert_eq!(format_phone_number("555 12 34"), "555 12 34");
        assert_eq!(format_phone_number(""), "");
    }
}
