use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Supergroup)]
    pub(crate) struct Supergroup {
        #[property(get, set, construct_only)]
        pub(super) id: OnceCell<i64>,
        #[property(get, set, construct_only)]
        pub(super) is_channel: OnceCell<bool>,
        #[property(get)]
        pub(super) username: RefCell<String>,
        /// The chat has an active username of any kind: it is public.
        pub(super) is_public: Cell<bool>,
        #[property(get)]
        pub(super) member_count: Cell<i32>,
        #[property(get)]
        pub(super) status: RefCell<model::BoxedChatMemberStatus>,
        #[property(get)]
        pub(super) verification_status: RefCell<Option<model::BoxedVerificationStatus>>,
        /// True for forum supergroups (topic-based chats).
        #[property(get)]
        pub(super) is_forum: Cell<bool>,
        /// Full info, cached once requested and kept current by
        /// `updateSupergroupFullInfo`.
        #[property(get)]
        pub(super) full_info: RefCell<Option<model::BoxedSupergroupFullInfo>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Supergroup {
        const NAME: &'static str = "Supergroup";
        type Type = super::Supergroup;
    }

    impl ObjectImpl for Supergroup {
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
    pub(crate) struct Supergroup(ObjectSubclass<imp::Supergroup>);
}

impl From<tdlib::types::Supergroup> for Supergroup {
    fn from(td_supergroup: tdlib::types::Supergroup) -> Self {
        let obj: Self = glib::Object::builder()
            .property("id", td_supergroup.id)
            .property("is-channel", td_supergroup.is_channel)
            .build();

        let imp = obj.imp();

        imp.is_public.set(has_active_username(&td_supergroup));
        imp.username.replace(
            td_supergroup
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        imp.member_count.set(td_supergroup.member_count);
        imp.status
            .replace(model::BoxedChatMemberStatus(td_supergroup.status));
        imp.verification_status.replace(
            td_supergroup
                .verification_status
                .map(model::BoxedVerificationStatus),
        );
        imp.is_forum.set(td_supergroup.is_forum);

        obj
    }
}

impl Supergroup {
    /// A minimal placeholder for a supergroup referenced before TDLib has
    /// announced it; refreshed in place when the real object arrives.
    pub(crate) fn new_placeholder(id: i64, is_channel: bool) -> Self {
        glib::Object::builder()
            .property("id", id)
            .property("is-channel", is_channel)
            .build()
    }

    /// Caches the full info delivered by `getSupergroupFullInfo` or
    /// `updateSupergroupFullInfo`.
    pub(crate) fn set_full_info(&self, full_info: tdlib::types::SupergroupFullInfo) {
        let full_info = Some(model::BoxedSupergroupFullInfo(full_info));
        if *self.imp().full_info.borrow() == full_info {
            return;
        }
        self.imp().full_info.replace(full_info);
        self.notify_full_info();
    }

    fn set_username(&self, username: String) {
        if self.username() == username {
            return;
        }
        self.imp().username.replace(username);
        self.notify_username();
    }

    fn set_member_count(&self, member_count: i32) {
        if self.member_count() == member_count {
            return;
        }
        self.imp().member_count.set(member_count);
        self.notify_member_count();
    }

    fn set_status(&self, status: model::BoxedChatMemberStatus) {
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

    fn set_is_forum(&self, is_forum: bool) {
        if self.is_forum() == is_forum {
            return;
        }
        self.imp().is_forum.set(is_forum);
        self.notify_is_forum();
    }

    /// Whether the group or channel can be found by a username.
    pub(crate) fn is_public(&self) -> bool {
        self.imp().is_public.get()
    }

    pub(crate) fn update(&self, td_supergroup: tdlib::types::Supergroup) {
        self.imp().is_public.set(has_active_username(&td_supergroup));
        self.set_username(
            td_supergroup
                .usernames
                .map(|u| u.editable_username)
                .unwrap_or_default(),
        );
        self.set_member_count(td_supergroup.member_count);
        self.set_status(model::BoxedChatMemberStatus(td_supergroup.status));
        self.set_verification_status(
            td_supergroup
                .verification_status
                .map(model::BoxedVerificationStatus),
        );
        self.set_is_forum(td_supergroup.is_forum);
    }
}

fn has_active_username(td_supergroup: &tdlib::types::Supergroup) -> bool {
    td_supergroup
        .usernames
        .as_ref()
        .is_some_and(|usernames| !usernames.active_usernames.is_empty())
}
