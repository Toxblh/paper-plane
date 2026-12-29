//! Login by email: the two authorization states TDLib enters when the account
//! requires an email address (`authorizationStateWaitEmailAddress`) and when a
//! code was sent to it (`authorizationStateWaitEmailCode`).

use std::cell::Cell;
use std::cell::RefCell;

use glib::Properties;
use glib::prelude::*;
use glib::subclass::prelude::*;
use gtk::glib;

use crate::model;

mod address_imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ClientStateAuthEmailAddress)]
    pub(crate) struct ClientStateAuthEmailAddress {
        #[property(get, set, construct_only)]
        pub(super) auth: glib::WeakRef<model::ClientStateAuth>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateAuthEmailAddress {
        const NAME: &'static str = "ClientStateAuthEmailAddress";
        type Type = super::ClientStateAuthEmailAddress;
    }

    impl ObjectImpl for ClientStateAuthEmailAddress {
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
    /// TDLib waits for the email address the login codes will be sent to.
    pub(crate) struct ClientStateAuthEmailAddress(ObjectSubclass<address_imp::ClientStateAuthEmailAddress>);
}

impl ClientStateAuthEmailAddress {
    pub(crate) fn new(auth: &model::ClientStateAuth) -> Self {
        glib::Object::builder().property("auth", auth).build()
    }

    weak_getter!(auth_, auth, model::ClientStateAuth);

    pub(crate) async fn send_email_address(
        &self,
        email_address: String,
    ) -> Result<(), tdlib::types::Error> {
        tdlib::functions::set_authentication_email_address(
            email_address,
            self.auth_().client_().id(),
        )
        .await
        .inspect_err(|e| log::error!("Failed to set the authentication email address: {e:?}"))
    }
}

mod code_imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ClientStateAuthEmailCode)]
    pub(crate) struct ClientStateAuthEmailCode {
        #[property(get, set, construct_only)]
        pub(super) auth: glib::WeakRef<model::ClientStateAuth>,
        /// The address the code went to, with most characters masked.
        #[property(get)]
        pub(super) email_address_pattern: RefCell<String>,
        /// Length of the code; 0 if unknown.
        #[property(get)]
        pub(super) code_length: Cell<i32>,
        /// Whether the email address can be reset right now.
        #[property(get)]
        pub(super) can_reset: Cell<bool>,
        /// Seconds until a requested reset takes effect; 0 if none is pending.
        #[property(get)]
        pub(super) reset_in: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateAuthEmailCode {
        const NAME: &'static str = "ClientStateAuthEmailCode";
        type Type = super::ClientStateAuthEmailCode;
    }

    impl ObjectImpl for ClientStateAuthEmailCode {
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
    /// TDLib waits for the code that was sent to the login email address.
    pub(crate) struct ClientStateAuthEmailCode(ObjectSubclass<code_imp::ClientStateAuthEmailCode>);
}

impl ClientStateAuthEmailCode {
    pub(crate) fn new(
        auth: &model::ClientStateAuth,
        data: tdlib::types::AuthorizationStateWaitEmailCode,
    ) -> Self {
        let obj: Self = glib::Object::builder().property("auth", auth).build();
        obj.set_data(data);
        obj
    }

    weak_getter!(auth_, auth, model::ClientStateAuth);

    /// Applies a new `authorizationStateWaitEmailCode` (TDLib repeats the state
    /// after a resend or a reset request).
    pub(crate) fn set_data(&self, data: tdlib::types::AuthorizationStateWaitEmailCode) {
        use tdlib::enums::EmailAddressResetState;

        let imp = self.imp();

        let (can_reset, reset_in) = match data.email_address_reset_state {
            // A wait period means the reset is offered but takes that long.
            Some(EmailAddressResetState::Available(_)) => (true, 0),
            Some(EmailAddressResetState::Pending(pending)) => (false, pending.reset_in),
            None => (false, 0),
        };

        if *imp.email_address_pattern.borrow() != data.code_info.email_address_pattern {
            imp.email_address_pattern
                .replace(data.code_info.email_address_pattern);
            self.notify_email_address_pattern();
        }
        if imp.code_length.replace(data.code_info.length) != data.code_info.length {
            self.notify_code_length();
        }
        if imp.can_reset.replace(can_reset) != can_reset {
            self.notify_can_reset();
        }
        if imp.reset_in.replace(reset_in) != reset_in {
            self.notify_reset_in();
        }
    }

    pub(crate) async fn send_code(&self, code: String) -> Result<(), tdlib::types::Error> {
        tdlib::functions::check_authentication_email_code(
            tdlib::enums::EmailAddressAuthentication::Code(
                tdlib::types::EmailAddressAuthenticationCode { code },
            ),
            self.auth_().client_().id(),
        )
        .await
        .inspect_err(|e| log::error!("Failed to check the email code: {e:?}"))
    }

    pub(crate) async fn resend_code(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::resend_authentication_code(None, self.auth_().client_().id())
            .await
            .inspect_err(|e| log::error!("Failed to resend the email code: {e:?}"))
    }

    /// Asks Telegram to drop the login email address so that the code can be
    /// sent by SMS instead. Takes effect after the server's waiting period.
    pub(crate) async fn reset_email_address(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::reset_authentication_email_address(self.auth_().client_().id())
            .await
            .inspect_err(|e| log::error!("Failed to reset the email address: {e:?}"))
    }
}
