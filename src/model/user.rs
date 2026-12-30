use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::UserId;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::User)]
    pub(crate) struct User {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<UserId>,
        #[property(get)]
        pub(super) user_type: RefCell<model::BoxedUserType>,
        #[property(get)]
        pub(super) first_name: RefCell<String>,
        #[property(get)]
        pub(super) last_name: RefCell<String>,
        #[property(get)]
        pub(super) username: RefCell<String>,
        #[property(get)]
        pub(super) phone_number: RefCell<String>,
        #[property(get)]
        pub(super) avatar: RefCell<Option<model::Avatar>>,
        #[property(get)]
        pub(super) status: RefCell<model::BoxedUserStatus>,
        #[property(get)]
        pub(super) verification_status: RefCell<Option<model::BoxedVerificationStatus>>,
        /// Whether the user is in the current user's contact list.
        #[property(get)]
        pub(super) is_contact: Cell<bool>,
        /// Identifier of the name/reply accent colour.
        #[property(get)]
        pub(super) accent_color_id: Cell<i32>,
        /// Identifier of the profile accent colour; -1 if none.
        #[property(get)]
        pub(super) profile_accent_color_id: Cell<i32>,
        /// Full info, cached once requested and kept current by
        /// `updateUserFullInfo`.
        #[property(get)]
        pub(super) full_info: RefCell<Option<model::BoxedUserFullInfo>>,
        /// Whether the user has Telegram Premium.
        #[property(get)]
        pub(super) is_premium: Cell<bool>,
        /// A Telegram support account: it can be neither reported nor blocked.
        pub(super) is_support: Cell<bool>,
        /// Custom emoji shown as the user's emoji status (for an upgraded-gift
        /// status, the gift model's emoji); 0 if none.
        #[property(get)]
        pub(super) emoji_status_custom_emoji_id: Cell<i64>,
        /// When the emoji status expires (Unix time); 0 if never or none.
        #[property(get)]
        pub(super) emoji_status_expiration_date: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for User {
        const NAME: &'static str = "User";
        type Type = super::User;
    }

    impl ObjectImpl for User {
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
    pub(crate) struct User(ObjectSubclass<imp::User>);
}

impl User {
    pub(crate) fn new(session: &model::ClientStateSession, td_user: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", td_user.id)
            .build();

        let imp = obj.imp();

        imp.user_type.replace(model::BoxedUserType(td_user.r#type));
        imp.first_name.replace(td_user.first_name);
        imp.last_name.replace(td_user.last_name);
        imp.username.replace(
            td_user
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        imp.phone_number.replace(td_user.phone_number);
        imp.avatar
            .replace(td_user.profile_photo.map(model::Avatar::from));
        imp.status.replace(model::BoxedUserStatus(td_user.status));
        imp.verification_status.replace(
            td_user
                .verification_status
                .map(model::BoxedVerificationStatus),
        );
        imp.is_contact.set(td_user.is_contact);
        imp.accent_color_id.set(td_user.accent_color_id);
        imp.profile_accent_color_id
            .set(td_user.profile_accent_color_id);
        imp.is_premium.set(td_user.is_premium);
        imp.is_support.set(td_user.is_support);
        imp.emoji_status_custom_emoji_id
            .set(emoji_status_custom_emoji_id(td_user.emoji_status.as_ref()));
        imp.emoji_status_expiration_date.set(
            td_user
                .emoji_status
                .as_ref()
                .map_or(0, |status| status.expiration_date),
        );

        obj
    }

    /// Creates a bare placeholder user with only its id, used when a user is
    /// referenced before TDLib has delivered it. All other properties take their
    /// defaults until [`Self::update`] fills them in from a real `getUser`.
    pub(crate) fn new_placeholder(session: &model::ClientStateSession, id: UserId) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("id", id)
            .build()
    }

    weak_getter!(session_, session, model::ClientStateSession);

    fn set_type(&self, user_type: model::BoxedUserType) {
        if self.user_type() == user_type {
            return;
        }
        self.imp().user_type.replace(user_type);
        self.notify_user_type();
    }

    fn set_first_name(&self, first_name: String) {
        if self.first_name() == first_name {
            return;
        }
        self.imp().first_name.replace(first_name);
        self.notify_first_name();
    }

    fn set_last_name(&self, last_name: String) {
        if self.last_name() == last_name {
            return;
        }
        self.imp().last_name.replace(last_name);
        self.notify_last_name();
    }

    fn set_username(&self, username: String) {
        if self.username() == username {
            return;
        }
        self.imp().username.replace(username);
        self.notify_username();
    }

    fn set_phone_number(&self, phone_number: String) {
        if self.phone_number() == phone_number {
            return;
        }
        self.imp().phone_number.replace(phone_number);
        self.notify_phone_number();
    }

    fn set_avatar(&self, avatar: Option<model::Avatar>) {
        if self.avatar() == avatar {
            return;
        }
        self.imp().avatar.replace(avatar);
        self.notify_avatar();
    }

    fn set_status(&self, status: model::BoxedUserStatus) {
        if self.status() == status {
            return;
        }
        self.imp().status.replace(status);
        self.notify_status();
    }

    fn set_verification_status(&self, status: Option<model::BoxedVerificationStatus>) {
        if self.verification_status() == status {
            return;
        }
        self.imp().verification_status.replace(status);
        self.notify_verification_status();
    }

    pub(crate) fn update(&self, td_user: tdlib::types::User) {
        self.set_type(model::BoxedUserType(td_user.r#type));
        self.set_first_name(td_user.first_name);
        self.set_last_name(td_user.last_name);
        self.set_username(
            td_user
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        self.set_phone_number(td_user.phone_number);
        self.set_status(model::BoxedUserStatus(td_user.status));
        self.set_avatar(td_user.profile_photo.map(Into::into));
        self.set_verification_status(
            td_user
                .verification_status
                .map(model::BoxedVerificationStatus),
        );
        if self.is_contact() != td_user.is_contact {
            self.imp().is_contact.set(td_user.is_contact);
            self.notify_is_contact();
        }
        if self.accent_color_id() != td_user.accent_color_id {
            self.imp().accent_color_id.set(td_user.accent_color_id);
            self.notify_accent_color_id();
        }
        if self.profile_accent_color_id() != td_user.profile_accent_color_id {
            self.imp()
                .profile_accent_color_id
                .set(td_user.profile_accent_color_id);
            self.notify_profile_accent_color_id();
        }
        self.imp().is_support.set(td_user.is_support);
        if self.is_premium() != td_user.is_premium {
            self.imp().is_premium.set(td_user.is_premium);
            self.notify_is_premium();
        }
        let emoji_id = emoji_status_custom_emoji_id(td_user.emoji_status.as_ref());
        if self.emoji_status_custom_emoji_id() != emoji_id {
            self.imp().emoji_status_custom_emoji_id.set(emoji_id);
            self.notify_emoji_status_custom_emoji_id();
        }
        let expiration = td_user
            .emoji_status
            .as_ref()
            .map_or(0, |status| status.expiration_date);
        if self.emoji_status_expiration_date() != expiration {
            self.imp().emoji_status_expiration_date.set(expiration);
            self.notify_emoji_status_expiration_date();
        }
    }

    /// Caches the full info delivered by `getUserFullInfo` or
    /// `updateUserFullInfo`.
    pub(crate) fn is_support(&self) -> bool {
        self.imp().is_support.get()
    }

    pub(crate) fn set_full_info(&self, full_info: tdlib::types::UserFullInfo) {
        let full_info = Some(model::BoxedUserFullInfo(full_info));
        if *self.imp().full_info.borrow() == full_info {
            return;
        }
        self.imp().full_info.replace(full_info);
        self.notify_full_info();
    }

    pub(crate) fn update_status(&self, status: tdlib::enums::UserStatus) {
        self.set_status(model::BoxedUserStatus(status));
    }
}

/// The custom emoji an emoji status is drawn with; 0 without a status.
fn emoji_status_custom_emoji_id(status: Option<&tdlib::types::EmojiStatus>) -> i64 {
    match status.map(|status| &status.r#type) {
        Some(tdlib::enums::EmojiStatusType::CustomEmoji(data)) => data.custom_emoji_id,
        Some(tdlib::enums::EmojiStatusType::UpgradedGift(data)) => data.model_custom_emoji_id,
        None => 0,
    }
}
