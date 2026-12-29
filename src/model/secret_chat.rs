use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

#[derive(Debug, Default, Clone, Copy, PartialEq, glib::Enum)]
#[enum_type(name = "SecretChatState")]
pub(crate) enum SecretChatState {
    #[default]
    Pending,
    Ready,
    Closed,
}

impl From<&tdlib::enums::SecretChatState> for SecretChatState {
    fn from(state: &tdlib::enums::SecretChatState) -> Self {
        use tdlib::enums::SecretChatState::*;

        match state {
            Pending => Self::Pending,
            Ready => Self::Ready,
            Closed => Self::Closed,
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::SecretChat)]
    pub(crate) struct SecretChat {
        #[property(get, set, construct_only)]
        pub(super) user: glib::WeakRef<model::User>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i32>,
        #[property(get, builder(SecretChatState::default()))]
        pub(super) state: Cell<SecretChatState>,
        /// True, if the chat was created by the current user.
        #[property(get)]
        pub(super) is_outbound: Cell<bool>,
        /// The key hash as TDLib delivers it: base64 of 36 bytes (empty until
        /// the key exchange has finished). See [`super::SecretChat::key_hash_bytes`].
        #[property(get)]
        pub(super) key_hash: RefCell<String>,
        /// The secret chat layer of the partner's application.
        #[property(get)]
        pub(super) layer: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SecretChat {
        const NAME: &'static str = "SecretChat";
        type Type = super::SecretChat;
    }

    impl ObjectImpl for SecretChat {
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
}

glib::wrapper! {
    pub(crate) struct SecretChat(ObjectSubclass<imp::SecretChat>);
}

impl SecretChat {
    pub(crate) fn new(user: model::User, td_secret_chat: tdlib::types::SecretChat) -> Self {
        let obj: Self = glib::Object::builder()
            .property("user", user)
            .property("id", td_secret_chat.id)
            .build();

        let imp = obj.imp();
        imp.state.set(SecretChatState::from(&td_secret_chat.state));
        imp.is_outbound.set(td_secret_chat.is_outbound);
        imp.key_hash.replace(td_secret_chat.key_hash);
        imp.layer.set(td_secret_chat.layer);

        obj
    }

    weak_getter!(user_, user, model::User);

    fn set_state(&self, state: SecretChatState) {
        if self.state() == state {
            return;
        }
        self.imp().state.set(state);
        self.notify_state();
    }

    pub(crate) fn update(&self, td_secret_chat: tdlib::types::SecretChat) {
        let imp = self.imp();
        if imp.is_outbound.get() != td_secret_chat.is_outbound {
            imp.is_outbound.set(td_secret_chat.is_outbound);
            self.notify_is_outbound();
        }
        if *imp.key_hash.borrow() != td_secret_chat.key_hash {
            imp.key_hash.replace(td_secret_chat.key_hash);
            self.notify_key_hash();
        }
        if imp.layer.get() != td_secret_chat.layer {
            imp.layer.set(td_secret_chat.layer);
            self.notify_layer();
        }
        // The state goes last: its observers read the key hash.
        self.set_state(SecretChatState::from(&td_secret_chat.state));
    }

    /// The raw key hash bytes (36 once the chat is ready, empty before).
    pub(crate) fn key_hash_bytes(&self) -> Vec<u8> {
        let key_hash = self.imp().key_hash.borrow();
        if key_hash.is_empty() {
            Vec::new()
        } else {
            glib::base64_decode(&key_hash)
        }
    }
}
