use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::types::PasswordState;

use super::confirm_destructive;
use super::show_error;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

/// Why a new password cannot be submitted, if it cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasswordProblem {
    Empty,
    Mismatch,
    CurrentMissing,
    HintIsPassword,
}

/// Checks the password form before anything is sent.
pub(crate) fn check_new_password(
    has_password: bool,
    current: &str,
    new: &str,
    confirmation: &str,
    hint: &str,
) -> Result<(), PasswordProblem> {
    if has_password && current.is_empty() {
        Err(PasswordProblem::CurrentMissing)
    } else if new.is_empty() {
        Err(PasswordProblem::Empty)
    } else if new != confirmation {
        Err(PasswordProblem::Mismatch)
    } else if hint == new {
        // The hint is shown to anybody who has the login code.
        Err(PasswordProblem::HintIsPassword)
    } else {
        Ok(())
    }
}

/// Where a password reset (`resetPassword`) stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResetState {
    /// No reset was requested.
    NotRequested,
    /// Requested; the password can be removed after this date.
    Pending(i32),
    /// The waiting period is over: `resetPassword` removes the password now.
    Ready,
}

/// Reads `passwordState.pending_reset_date` at Unix time `now`.
pub(crate) fn reset_state(pending_reset_date: i32, now: i64) -> ResetState {
    if pending_reset_date <= 0 {
        ResetState::NotRequested
    } else if i64::from(pending_reset_date) > now {
        ResetState::Pending(pending_reset_date)
    } else {
        ResetState::Ready
    }
}

settings_page! {
    /// Two-step verification: the password, its recovery email and the login
    /// email.
    TwoStepPage,
    "PaplSettingsTwoStepPage",
    "/io/github/toxblh/strizh/ui/session/settings/two_step_page.ui",
    children {
        status_row: adw::ActionRow,
        password_group: adw::PreferencesGroup,
        current_password_row: adw::PasswordEntryRow,
        new_password_row: adw::PasswordEntryRow,
        confirm_password_row: adw::PasswordEntryRow,
        hint_row: adw::EntryRow,
        initial_recovery_email_row: adw::EntryRow,
        save_password_row: adw::ButtonRow,
        remove_password_row: adw::ButtonRow,
        recovery_group: adw::PreferencesGroup,
        recovery_status_row: adw::ActionRow,
        recovery_email_row: adw::EntryRow,
        recovery_code_group: adw::PreferencesGroup,
        recovery_code_row: adw::EntryRow,
        resend_recovery_code_row: adw::ButtonRow,
        cancel_recovery_row: adw::ButtonRow,
        show_recovery_email_row: adw::ButtonRow,
        forgot_group: adw::PreferencesGroup,
        reset_status_row: adw::ActionRow,
        request_recovery_row: adw::ButtonRow,
        password_recovery_code_row: adw::EntryRow,
        recovered_password_row: adw::PasswordEntryRow,
        recovered_hint_row: adw::EntryRow,
        recover_password_row: adw::ButtonRow,
        reset_password_row: adw::ButtonRow,
        cancel_reset_row: adw::ButtonRow,
        login_email_group: adw::PreferencesGroup,
        login_email_status_row: adw::ActionRow,
        login_email_row: adw::EntryRow,
        login_email_code_row: adw::EntryRow,
        resend_login_email_code_row: adw::ButtonRow,
    }
    state {
        state: RefCell<Option<PasswordState>>,
    }
}

impl TwoStepPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        // Every row runs one async method of the page.
        macro_rules! on_activated {
            ($row:ident, $method:ident) => {
                imp.$row.connect_activated(clone!(
                    #[weak]
                    obj,
                    move |_| {
                        utils::spawn(async move {
                            obj.$method().await;
                        });
                    }
                ));
            };
        }
        macro_rules! on_apply {
            ($row:ident, $method:ident) => {
                imp.$row.connect_apply(clone!(
                    #[weak]
                    obj,
                    move |_| {
                        utils::spawn(async move {
                            obj.$method().await;
                        });
                    }
                ));
            };
        }

        on_activated!(save_password_row, save_password);
        on_activated!(remove_password_row, remove_password);
        on_activated!(resend_recovery_code_row, resend_recovery_code);
        on_activated!(cancel_recovery_row, cancel_recovery_change);
        on_activated!(resend_login_email_code_row, resend_login_email_code);
        on_activated!(show_recovery_email_row, show_recovery_email);
        on_activated!(request_recovery_row, request_password_recovery);
        on_activated!(recover_password_row, recover_password);
        on_activated!(reset_password_row, reset_password);
        on_activated!(cancel_reset_row, cancel_password_reset);
        on_apply!(password_recovery_code_row, check_password_recovery_code);
        on_apply!(recovery_email_row, set_recovery_email);
        on_apply!(recovery_code_row, check_recovery_code);
        on_apply!(login_email_row, set_login_email);
        on_apply!(login_email_code_row, check_login_email_code);

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.load().await;
            }
        ));
        obj
    }

    async fn load(&self) {
        match tdlib::functions::get_password_state(self.client_id()).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => self.show_state(state),
            Err(e) => {
                show_error(self, &gettext("Failed to load the password state"), &e);
                self.imp()
                    .status_row
                    .set_subtitle(&gettext("Could not load"));
            }
        }
    }

    fn has_password(&self) -> bool {
        self.imp()
            .state
            .borrow()
            .as_ref()
            .is_some_and(|state| state.has_password)
    }

    fn show_state(&self, state: PasswordState) {
        let imp = self.imp();
        let has_password = state.has_password;

        imp.status_row.set_subtitle(&if !has_password {
            gettext("Off")
        } else if state.password_hint.is_empty() {
            gettext("On")
        } else {
            gettext_f("On · hint: {hint}", &[("hint", &state.password_hint)])
        });

        imp.password_group.set_sensitive(true);
        imp.password_group.set_title(&if has_password {
            gettext("Change the Password")
        } else {
            gettext("Set a Password")
        });
        imp.save_password_row.set_title(&if has_password {
            gettext("Change Password")
        } else {
            gettext("Set Password")
        });
        imp.current_password_row.set_visible(has_password);
        imp.initial_recovery_email_row.set_visible(!has_password);
        imp.remove_password_row.set_visible(has_password);

        imp.recovery_group.set_visible(has_password);
        imp.recovery_status_row
            .set_subtitle(&if state.has_recovery_email_address {
                gettext("Set")
            } else {
                gettext("Not set")
            });

        match &state.recovery_email_address_code_info {
            Some(code_info) => {
                imp.recovery_code_group.set_visible(true);
                imp.recovery_code_group.set_description(Some(&gettext_f(
                    "A code was sent to {email}. The recovery email changes once you enter it.",
                    &[("email", &code_info.email_address_pattern)],
                )));
            }
            None => imp.recovery_code_group.set_visible(false),
        }

        // Recovering a forgotten password.
        imp.forgot_group.set_visible(has_password);
        imp.request_recovery_row
            .set_visible(state.has_recovery_email_address);
        imp.show_recovery_email_row
            .set_visible(state.has_recovery_email_address);
        if !has_password {
            self.show_recovery_form(false);
        }
        let now = glib::DateTime::now_utc().map_or(0, |now| now.to_unix());
        match reset_state(state.pending_reset_date, now) {
            ResetState::NotRequested => {
                imp.reset_status_row.set_visible(false);
                imp.cancel_reset_row.set_visible(false);
                imp.reset_password_row.set_title(&gettext("Reset the Password"));
            }
            ResetState::Pending(date) => {
                imp.reset_status_row.set_visible(true);
                imp.reset_status_row.set_subtitle(&gettext_f(
                    "Requested. The password can be removed after {date}.",
                    &[("date", &super::date_text(date))],
                ));
                imp.cancel_reset_row.set_visible(true);
                imp.reset_password_row.set_title(&gettext("Check the Reset"));
            }
            ResetState::Ready => {
                imp.reset_status_row.set_visible(true);
                imp.reset_status_row
                    .set_subtitle(&gettext("The waiting period is over."));
                imp.cancel_reset_row.set_visible(true);
                imp.reset_password_row
                    .set_title(&gettext("Remove the Password Now"));
            }
        }

        imp.login_email_group.set_sensitive(true);
        imp.login_email_status_row
            .set_subtitle(&if state.login_email_address_pattern.is_empty() {
                gettext("Not set")
            } else {
                state.login_email_address_pattern.clone()
            });

        imp.state.replace(Some(state));
    }

    fn clear_password_rows(&self) {
        let imp = self.imp();
        imp.current_password_row.set_text("");
        imp.new_password_row.set_text("");
        imp.confirm_password_row.set_text("");
        imp.hint_row.set_text("");
        imp.initial_recovery_email_row.set_text("");
    }

    async fn save_password(&self) {
        let imp = self.imp();
        let has_password = self.has_password();
        let current = imp.current_password_row.text().to_string();
        let new = imp.new_password_row.text().to_string();
        let hint = imp.hint_row.text().trim().to_string();

        if let Err(problem) = check_new_password(
            has_password,
            &current,
            &new,
            &imp.confirm_password_row.text(),
            &hint,
        ) {
            utils::show_toast(
                self,
                match problem {
                    PasswordProblem::CurrentMissing => gettext("Enter the current password"),
                    PasswordProblem::Empty => gettext("Enter a new password"),
                    PasswordProblem::Mismatch => gettext("The passwords do not match"),
                    PasswordProblem::HintIsPassword => {
                        gettext("The hint must not be the password itself")
                    }
                },
            );
            return;
        }

        // The recovery email is only part of this form when the password is
        // new; an existing one is changed in its own group.
        let recovery_email = if has_password {
            String::new()
        } else {
            imp.initial_recovery_email_row.text().trim().to_string()
        };

        match tdlib::functions::set_password(
            current,
            new,
            hint,
            !recovery_email.is_empty(),
            recovery_email,
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                self.clear_password_rows();
                utils::show_toast(
                    self,
                    if has_password {
                        gettext("The password was changed")
                    } else {
                        gettext("The password was set")
                    },
                );
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to set the password"), &e),
        }
    }

    async fn remove_password(&self) {
        let imp = self.imp();
        let current = imp.current_password_row.text().to_string();
        if current.is_empty() {
            utils::show_toast(self, gettext("Enter the current password"));
            return;
        }
        if !confirm_destructive(
            self,
            &gettext("Turn Two-Step Verification Off?"),
            &gettext("Logging in will only need the code again."),
            &gettext("_Turn Off"),
        )
        .await
        {
            return;
        }

        match tdlib::functions::set_password(
            current,
            String::new(),
            String::new(),
            false,
            String::new(),
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                self.clear_password_rows();
                utils::show_toast(self, gettext("Two-step verification is off"));
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to remove the password"), &e),
        }
    }

    async fn set_recovery_email(&self) {
        let imp = self.imp();
        let current = imp.current_password_row.text().to_string();
        let email = imp.recovery_email_row.text().trim().to_string();
        if current.is_empty() {
            utils::show_toast(self, gettext("Enter the current password"));
            return;
        }
        if email.is_empty() {
            return;
        }

        match tdlib::functions::set_recovery_email_address(current, email, self.client_id()).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                imp.recovery_email_row.set_text("");
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to set the recovery email"), &e),
        }
    }

    async fn check_recovery_code(&self) {
        let imp = self.imp();
        let code = imp.recovery_code_row.text().trim().to_string();
        if code.is_empty() {
            return;
        }

        match tdlib::functions::check_recovery_email_address_code(code, self.client_id()).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                imp.recovery_code_row.set_text("");
                utils::show_toast(self, gettext("The recovery email was confirmed"));
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to confirm the recovery email"), &e),
        }
    }

    async fn resend_recovery_code(&self) {
        match tdlib::functions::resend_recovery_email_address_code(self.client_id()).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                utils::show_toast(self, gettext("The code was sent again"));
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to resend the code"), &e),
        }
    }

    async fn cancel_recovery_change(&self) {
        match tdlib::functions::cancel_recovery_email_address_verification(self.client_id()).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => self.show_state(state),
            Err(e) => show_error(self, &gettext("Failed to cancel the change"), &e),
        }
    }

    /// Shows the address behind the recovery email pattern; TDLib wants the
    /// current password for it.
    async fn show_recovery_email(&self) {
        let imp = self.imp();
        let current = imp.current_password_row.text().to_string();
        if current.is_empty() {
            utils::show_toast(self, gettext("Enter the current password"));
            imp.current_password_row.grab_focus();
            return;
        }
        match tdlib::functions::get_recovery_email_address(current, self.client_id()).await {
            Ok(tdlib::enums::RecoveryEmailAddress::RecoveryEmailAddress(address)) => {
                imp.recovery_status_row
                    .set_subtitle(&if address.recovery_email_address.is_empty() {
                        gettext("Not set")
                    } else {
                        address.recovery_email_address
                    });
            }
            Err(e) => show_error(self, &gettext("Failed to load the recovery email"), &e),
        }
    }

    /// Shows or hides the rows that finish a recovery by email.
    fn show_recovery_form(&self, visible: bool) {
        let imp = self.imp();
        imp.password_recovery_code_row.set_visible(visible);
        imp.recovered_password_row.set_visible(visible);
        imp.recovered_hint_row.set_visible(visible);
        imp.recover_password_row.set_visible(visible);
        if !visible {
            imp.password_recovery_code_row.set_text("");
            imp.recovered_password_row.set_text("");
            imp.recovered_hint_row.set_text("");
        }
    }

    async fn request_password_recovery(&self) {
        match tdlib::functions::request_password_recovery(self.client_id()).await {
            Ok(tdlib::enums::EmailAddressAuthenticationCodeInfo::EmailAddressAuthenticationCodeInfo(code_info)) => {
                self.show_recovery_form(true);
                self.imp().password_recovery_code_row.grab_focus();
                utils::show_toast(
                    self,
                    gettext_f(
                        "A code was sent to {email}",
                        &[("email", &code_info.email_address_pattern)],
                    ),
                );
            }
            Err(e) => show_error(self, &gettext("Failed to send the recovery code"), &e),
        }
    }

    /// Checks the code before a new password is typed for nothing.
    async fn check_password_recovery_code(&self) {
        let imp = self.imp();
        let code = imp.password_recovery_code_row.text().trim().to_string();
        if code.is_empty() {
            return;
        }
        match tdlib::functions::check_password_recovery_code(code, self.client_id()).await {
            Ok(()) => {
                utils::show_toast(self, gettext("The code is correct"));
                imp.recovered_password_row.grab_focus();
            }
            Err(e) => show_error(self, &gettext("The code was not accepted"), &e),
        }
    }

    async fn recover_password(&self) {
        let imp = self.imp();
        let code = imp.password_recovery_code_row.text().trim().to_string();
        if code.is_empty() {
            utils::show_toast(self, gettext("Enter the code from the email"));
            return;
        }
        let new_password = imp.recovered_password_row.text().to_string();
        let hint = imp.recovered_hint_row.text().trim().to_string();
        if !new_password.is_empty() && hint == new_password {
            utils::show_toast(self, gettext("The hint must not be the password itself"));
            return;
        }
        let removes = new_password.is_empty();

        match tdlib::functions::recover_password(code, new_password, hint, self.client_id()).await
        {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => {
                self.show_recovery_form(false);
                self.clear_password_rows();
                utils::show_toast(
                    self,
                    if removes {
                        gettext("Two-step verification is off")
                    } else {
                        gettext("The password was changed")
                    },
                );
                self.show_state(state);
            }
            Err(e) => show_error(self, &gettext("Failed to recover the password"), &e),
        }
    }

    /// Requests the reset, or completes it once the waiting period is over.
    async fn reset_password(&self) {
        let pending = self
            .imp()
            .state
            .borrow()
            .as_ref()
            .is_some_and(|state| state.pending_reset_date > 0);
        if !pending
            && !confirm_destructive(
                self,
                &gettext("Reset the Password?"),
                &gettext(
                    "If you have no access to the recovery email, the password can be removed after a waiting period of 7 days. The request can be cancelled from any of your devices meanwhile.",
                ),
                &gettext("_Reset"),
            )
            .await
        {
            return;
        }

        match tdlib::functions::reset_password(self.client_id()).await {
            Ok(tdlib::enums::ResetPasswordResult::Ok) => {
                utils::show_toast(self, gettext("Two-step verification is off"));
            }
            Ok(tdlib::enums::ResetPasswordResult::Pending(data)) => {
                utils::show_toast(
                    self,
                    gettext_f(
                        "The password can be removed after {date}",
                        &[("date", &super::date_text(data.pending_reset_date))],
                    ),
                );
            }
            Ok(tdlib::enums::ResetPasswordResult::Declined(data)) => {
                utils::show_toast(
                    self,
                    gettext_f(
                        "A reset was cancelled recently. Try again after {date}",
                        &[("date", &super::date_text(data.retry_date))],
                    ),
                );
            }
            Err(e) => show_error(self, &gettext("Failed to reset the password"), &e),
        }
        self.load().await;
    }

    async fn cancel_password_reset(&self) {
        match tdlib::functions::cancel_password_reset(self.client_id()).await {
            Ok(()) => utils::show_toast(self, gettext("The reset was cancelled")),
            Err(e) => show_error(self, &gettext("Failed to cancel the reset"), &e),
        }
        self.load().await;
    }

    fn show_login_email_code_sent(
        &self,
        code_info: &tdlib::types::EmailAddressAuthenticationCodeInfo,
    ) {
        let imp = self.imp();
        imp.login_email_code_row.set_visible(true);
        imp.resend_login_email_code_row.set_visible(true);
        imp.login_email_code_row.grab_focus();
        utils::show_toast(
            self,
            gettext_f(
                "A code was sent to {email}",
                &[("email", &code_info.email_address_pattern)],
            ),
        );
    }

    async fn set_login_email(&self) {
        let email = self.imp().login_email_row.text().trim().to_string();
        if email.is_empty() {
            return;
        }

        match tdlib::functions::set_login_email_address(email, self.client_id()).await {
            Ok(tdlib::enums::EmailAddressAuthenticationCodeInfo::EmailAddressAuthenticationCodeInfo(code_info)) => {
                self.show_login_email_code_sent(&code_info)
            }
            Err(e) => show_error(self, &gettext("Failed to set the login email"), &e),
        }
    }

    async fn resend_login_email_code(&self) {
        match tdlib::functions::resend_login_email_address_code(self.client_id()).await {
            Ok(tdlib::enums::EmailAddressAuthenticationCodeInfo::EmailAddressAuthenticationCodeInfo(code_info)) => {
                self.show_login_email_code_sent(&code_info)
            }
            Err(e) => show_error(self, &gettext("Failed to resend the code"), &e),
        }
    }

    async fn check_login_email_code(&self) {
        let imp = self.imp();
        let code = imp.login_email_code_row.text().trim().to_string();
        if code.is_empty() {
            return;
        }

        let result = tdlib::functions::check_login_email_address_code(
            tdlib::enums::EmailAddressAuthentication::Code(
                tdlib::types::EmailAddressAuthenticationCode { code },
            ),
            self.client_id(),
        )
        .await;

        match result {
            Ok(()) => {
                imp.login_email_code_row.set_text("");
                imp.login_email_row.set_text("");
                imp.login_email_code_row.set_visible(false);
                imp.resend_login_email_code_row.set_visible(false);
                utils::show_toast(self, gettext("The login email was changed"));
                self.load().await;
            }
            Err(e) => show_error(self, &gettext("Failed to confirm the login email"), &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_password_needs_a_matching_confirmation() {
        assert_eq!(
            check_new_password(false, "", "secret", "secret", ""),
            Ok(())
        );
        assert_eq!(
            check_new_password(false, "", "secret", "secrex", ""),
            Err(PasswordProblem::Mismatch)
        );
        assert_eq!(
            check_new_password(false, "", "", "", ""),
            Err(PasswordProblem::Empty)
        );
    }

    #[test]
    fn reset_states() {
        assert_eq!(reset_state(0, 1_000), ResetState::NotRequested);
        assert_eq!(reset_state(2_000, 1_000), ResetState::Pending(2_000));
        // At the date and after it the password can be removed.
        assert_eq!(reset_state(1_000, 1_000), ResetState::Ready);
        assert_eq!(reset_state(500, 1_000), ResetState::Ready);
    }

    #[test]
    fn changing_needs_the_current_password() {
        assert_eq!(
            check_new_password(true, "", "new", "new", ""),
            Err(PasswordProblem::CurrentMissing)
        );
        assert_eq!(
            check_new_password(true, "old", "new", "new", "a hint"),
            Ok(())
        );
    }

    #[test]
    fn the_hint_must_not_reveal_the_password() {
        assert_eq!(
            check_new_password(false, "", "secret", "secret", "secret"),
            Err(PasswordProblem::HintIsPassword)
        );
    }
}
