//! The notice shown in a secret chat that cannot be written to yet (or any
//! more).

use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::Properties;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::model::SecretChatState;

/// Whether messages can be sent in a secret chat of this state.
pub(crate) fn is_writable(state: SecretChatState) -> bool {
    match state {
        SecretChatState::Ready => true,
        SecretChatState::Pending | SecretChatState::Closed => false,
    }
}

/// The notice for a secret chat state; `None` when the chat is ready.
/// `partner` is the first name of the other user.
pub(crate) fn state_text(
    state: SecretChatState,
    is_outbound: bool,
    partner: &str,
) -> Option<String> {
    match state {
        SecretChatState::Ready => None,
        // The reference shows "waiting" to the creator; the invited side
        // only ever sees the key exchange.
        SecretChatState::Pending if is_outbound => Some(gettext_f(
            "Waiting for {name} to get online…",
            &[("name", partner)],
        )),
        SecretChatState::Pending => Some(gettext("Exchanging encryption keys…")),
        SecretChatState::Closed => Some(gettext("Secret chat cancelled")),
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::SecretChatStateBar)]
    pub(crate) struct SecretChatStateBar {
        /// The chat on screen; any chat type is accepted.
        #[property(get, set = Self::set_chat, nullable, explicit_notify)]
        pub(super) chat: RefCell<Option<model::Chat>>,
        /// False while the chat is a secret chat that is pending or closed:
        /// bind the composer's `sensitive` (or `visible`) to it.
        #[property(get, default = true)]
        pub(super) is_writable: Cell<bool>,
        pub(super) label: gtk::Label,
        pub(super) handler: RefCell<Option<(model::SecretChat, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SecretChatStateBar {
        const NAME: &'static str = "PaplSecretChatStateBar";
        type Type = super::SecretChatStateBar;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("secretchatstatebar");
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for SecretChatStateBar {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            self.is_writable.set(true);
            self.label.set_wrap(true);
            self.label.set_justify(gtk::Justification::Center);
            let content = gtk::Box::builder()
                .spacing(6)
                .halign(gtk::Align::Center)
                .build();
            content.append(&gtk::Image::from_icon_name("channel-secure-symbolic"));
            content.append(&self.label);
            obj.set_child(Some(&content));
            obj.set_visible(false);
        }

        fn dispose(&self) {
            self.disconnect_secret_chat();
        }
    }

    impl WidgetImpl for SecretChatStateBar {}
    impl BinImpl for SecretChatStateBar {}

    impl SecretChatStateBar {
        fn disconnect_secret_chat(&self) {
            if let Some((secret_chat, handler)) = self.handler.take() {
                secret_chat.disconnect(handler);
            }
        }

        fn set_chat(&self, chat: Option<model::Chat>) {
            let obj = self.obj();
            if *self.chat.borrow() == chat {
                return;
            }
            self.disconnect_secret_chat();

            if let Some(model::ChatType::Secret(secret_chat)) =
                chat.as_ref().map(|chat| chat.chat_type())
            {
                let handler = secret_chat.connect_state_notify(glib::clone!(
                    #[weak]
                    obj,
                    move |_| obj.refresh()
                ));
                self.handler.replace(Some((secret_chat, handler)));
            }

            self.chat.replace(chat);
            obj.refresh();
            obj.notify_chat();
        }
    }
}

glib::wrapper! {
    /// "Waiting for X to get online…" / "Secret chat cancelled". Hidden for
    /// ready secret chats and for every other chat type.
    pub(crate) struct SecretChatStateBar(ObjectSubclass<imp::SecretChatStateBar>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SecretChatStateBar {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SecretChatStateBar {
    // allow(dead_code): constructed by the chat view (see `secret_chat/mod.rs`).
    #[allow(dead_code)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn refresh(&self) {
        let imp = self.imp();
        let secret_chat = imp
            .handler
            .borrow()
            .as_ref()
            .map(|(secret_chat, _)| secret_chat.clone());

        let text = secret_chat.as_ref().and_then(|secret_chat| {
            let partner = secret_chat
                .user()
                .map(|user| user.first_name())
                .unwrap_or_default();
            state_text(secret_chat.state(), secret_chat.is_outbound(), &partner)
        });
        let writable = secret_chat
            .as_ref()
            .is_none_or(|secret_chat| is_writable(secret_chat.state()));

        match text {
            Some(text) => {
                imp.label.set_label(&text);
                self.set_visible(true);
            }
            None => self.set_visible(false),
        }
        if imp.is_writable.replace(writable) != writable {
            self.notify_is_writable();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ready_chats_are_writable() {
        assert!(is_writable(SecretChatState::Ready));
        assert!(!is_writable(SecretChatState::Pending));
        assert!(!is_writable(SecretChatState::Closed));
    }

    #[test]
    fn ready_chats_show_no_notice() {
        assert_eq!(state_text(SecretChatState::Ready, true, "Ann"), None);
        assert_eq!(state_text(SecretChatState::Ready, false, "Ann"), None);
        assert!(state_text(SecretChatState::Pending, true, "Ann").is_some());
        assert!(state_text(SecretChatState::Pending, false, "Ann").is_some());
        assert!(state_text(SecretChatState::Closed, true, "Ann").is_some());
    }
}
