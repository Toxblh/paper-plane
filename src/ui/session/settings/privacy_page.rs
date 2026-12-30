use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::UserPrivacySetting;

use super::ActiveSessionsPage;
use super::BlockedUsersPage;
use super::PasscodePage;
use super::PrivacyRulePage;
use super::TwoStepPage;
use super::navigation_row;
use super::push_page;
use super::show_error;
use crate::i18n::gettext_f;
use crate::i18n::gettext_noop;
use crate::model::privacy_rules::PrivacyBase;
use crate::model::privacy_rules::PrivacyRules;
use crate::ui;
use crate::utils;

/// The privacy settings shown, in display order, with their (untranslated)
/// titles.
const PRIVACY_SETTINGS: [(UserPrivacySetting, &str); 14] = [
    (
        UserPrivacySetting::ShowPhoneNumber,
        gettext_noop("Phone Number"),
    ),
    (
        UserPrivacySetting::AllowFindingByPhoneNumber,
        gettext_noop("Who Can Find Me by My Number"),
    ),
    (
        UserPrivacySetting::ShowStatus,
        gettext_noop("Last Seen and Online"),
    ),
    (
        UserPrivacySetting::ShowProfilePhoto,
        gettext_noop("Profile Photos"),
    ),
    (UserPrivacySetting::ShowBio, gettext_noop("Bio")),
    (
        UserPrivacySetting::ShowBirthdate,
        gettext_noop("Date of Birth"),
    ),
    (
        UserPrivacySetting::ShowProfileAudio,
        gettext_noop("Profile Music"),
    ),
    (
        UserPrivacySetting::ShowLinkInForwardedMessages,
        gettext_noop("Forwarded Messages"),
    ),
    (UserPrivacySetting::AllowCalls, gettext_noop("Calls")),
    (
        UserPrivacySetting::AllowPeerToPeerCalls,
        gettext_noop("Peer-to-Peer in Calls"),
    ),
    (
        UserPrivacySetting::AllowPrivateVoiceAndVideoNoteMessages,
        gettext_noop("Voice Messages"),
    ),
    (
        UserPrivacySetting::AllowChatInvites,
        gettext_noop("Groups and Channels"),
    ),
    (UserPrivacySetting::AutosaveGifts, gettext_noop("Gifts")),
    (
        UserPrivacySetting::AllowUnpaidMessages,
        gettext_noop("Messages Without a Fee"),
    ),
];

/// The default auto-delete times offered, in seconds; TDLib takes whole
/// days up to a year.
const AUTO_DELETE_CHOICES: [i32; 4] = [0, 86_400, 7 * 86_400, 31 * 86_400];

/// The offered auto-delete times with the current one added when it is
/// none of them (set by another client), in ascending order.
pub(crate) fn auto_delete_choices(current: i32) -> Vec<i32> {
    let mut choices = AUTO_DELETE_CHOICES.to_vec();
    if current > 0 && !choices.contains(&current) {
        choices.push(current);
        choices.sort_unstable();
    }
    choices
}

/// "Off", "1 day", "1 week", "1 month", "N days".
pub(crate) fn auto_delete_label(seconds: i32) -> String {
    let days = seconds / 86_400;
    match days {
        _ if seconds <= 0 => gettext("Off"),
        0 | 1 => gettext("1 day"),
        7 => gettext("1 week"),
        30 | 31 => gettext("1 month"),
        365 | 366 => gettext("1 year"),
        days => crate::i18n::ngettext_f(
            "{num} day",
            "{num} days",
            days as u32,
            &[("num", &days.to_string())],
        ),
    }
}

/// The choices of the account self-destruct period, in days, in the order of
/// the combo row.
const ACCOUNT_TTL_DAYS: [i32; 6] = [30, 90, 180, 365, 548, 730];

/// The word that has to be typed to delete the account.
const DELETE_CONFIRMATION_WORD: &str = "DELETE";

/// Position of the choice closest to `days` in [`ACCOUNT_TTL_DAYS`].
pub(crate) fn account_ttl_position(days: i32) -> usize {
    ACCOUNT_TTL_DAYS
        .iter()
        .enumerate()
        .min_by_key(|(_, choice)| (**choice - days).abs())
        .map(|(position, _)| position)
        .unwrap_or(0)
}

/// One-line description of a rule list, e.g. "My Contacts (+2, −1)".
pub(crate) fn rules_summary(rules: &PrivacyRules) -> String {
    let base = match rules.base {
        PrivacyBase::Everybody => gettext("Everybody"),
        PrivacyBase::Contacts => gettext("My Contacts"),
        PrivacyBase::Nobody => gettext("Nobody"),
    };
    let mut exceptions = Vec::new();
    if rules.allow_count() > 0 {
        exceptions.push(format!("+{}", rules.allow_count()));
    }
    if rules.restrict_count() > 0 {
        exceptions.push(format!("−{}", rules.restrict_count()));
    }
    if exceptions.is_empty() {
        base
    } else {
        format!("{base} ({})", exceptions.join(", "))
    }
}

settings_page! {
    /// Privacy rules, blocked users, security entries and account deletion.
    PrivacyPage,
    "PaplSettingsPrivacyPage",
    "/io/github/toxblh/strizh/ui/session/settings/privacy_page.ui",
    children {
        blocked_row: adw::ActionRow,
        two_step_row: adw::ActionRow,
        sessions_row: adw::ActionRow,
        passcode_row: adw::ActionRow,
        privacy_group: adw::PreferencesGroup,
        read_date_row: adw::SwitchRow,
        new_chats_row: adw::SwitchRow,
        account_ttl_row: adw::ComboRow,
        delete_account_row: adw::ButtonRow,
        change_number_row: adw::ActionRow,
        auto_delete_row: adw::ComboRow,
        close_friends_row: adw::ActionRow,
    }
    state {
        setting_rows: RefCell<Vec<(UserPrivacySetting, adw::ActionRow)>>,
        new_chat_settings: RefCell<Option<tdlib::types::NewChatPrivacySettings>>,
        /// The times behind the entries of `auto_delete_row`.
        auto_delete_choices: RefCell<Vec<i32>>,
    }
}

impl PrivacyPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        obj.setup();
        obj
    }

    fn setup(&self) {
        let imp = self.imp();

        imp.blocked_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &BlockedUsersPage::new(obj.session()))
        ));
        imp.two_step_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &TwoStepPage::new(obj.session()))
        ));
        imp.sessions_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &ActiveSessionsPage::new(obj.session()))
        ));
        imp.passcode_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &PasscodePage::new(obj.session()))
        ));

        imp.change_number_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| super::present_change_phone_number(&obj, &obj.model())
        ));
        imp.close_friends_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| push_page(&obj, &super::close_friends::close_friends_page(obj.session()))
        ));
        imp.auto_delete_row.connect_selected_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let choice = obj
                    .imp()
                    .auto_delete_choices
                    .borrow()
                    .get(row.selected() as usize)
                    .copied();
                let Some(seconds) = choice else {
                    return;
                };
                utils::spawn(async move {
                    obj.set_default_auto_delete(seconds).await;
                });
            }
        ));

        let mut setting_rows = Vec::new();
        for (setting, title) in PRIVACY_SETTINGS {
            let title = gettext(title);
            let row = navigation_row(&title, "");
            row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                #[strong]
                setting,
                move |_| {
                    push_page(
                        &obj,
                        &PrivacyRulePage::new(obj.session(), setting.clone(), &title),
                    );
                }
            ));
            imp.privacy_group.add(&row);
            setting_rows.push((setting, row));
        }
        imp.setting_rows.replace(setting_rows);

        imp.read_date_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let show_read_date = row.is_active();
                utils::spawn(async move {
                    obj.set_read_date(show_read_date).await;
                });
            }
        ));
        imp.new_chats_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let allow = row.is_active();
                utils::spawn(async move {
                    obj.set_new_chats(allow).await;
                });
            }
        ));
        imp.account_ttl_row.connect_selected_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let Some(days) = ACCOUNT_TTL_DAYS.get(row.selected() as usize).copied() else {
                    return;
                };
                utils::spawn(async move {
                    obj.set_account_ttl(days).await;
                });
            }
        ));
        imp.delete_account_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                utils::spawn(async move {
                    obj.delete_account().await;
                });
            }
        ));

        // The rule summaries are loaded when the page is shown, which also
        // refreshes them after coming back from a rule page.
        self.connect_shown(|obj| {
            utils::spawn(clone!(
                #[weak]
                obj,
                async move {
                    obj.load_rule_summaries().await;
                }
            ));
        });

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.load_account_settings().await;
            }
        ));
    }

    async fn load_rule_summaries(&self) {
        let client_id = self.client_id();
        let rows = self.imp().setting_rows.borrow().clone();
        for (setting, row) in rows {
            match tdlib::functions::get_user_privacy_setting_rules(setting, client_id).await {
                Ok(tdlib::enums::UserPrivacySettingRules::UserPrivacySettingRules(rules)) => {
                    row.set_subtitle(&rules_summary(&PrivacyRules::from_td(&rules.rules)));
                }
                Err(e) => {
                    // One failing setting (e.g. unavailable on this account)
                    // should not flood the page with toasts.
                    log::warn!("Failed to load a privacy setting: {e:?}");
                    row.set_subtitle(&gettext("Unavailable"));
                }
            }
        }
    }

    async fn load_account_settings(&self) {
        let imp = self.imp();
        let client_id = self.client_id();

        match tdlib::functions::get_read_date_privacy_settings(client_id).await {
            Ok(tdlib::enums::ReadDatePrivacySettings::ReadDatePrivacySettings(settings)) => {
                self.fill(|| imp.read_date_row.set_active(settings.show_read_date));
                imp.read_date_row.set_sensitive(true);
            }
            Err(e) => show_error(self, &gettext("Failed to load the read time setting"), &e),
        }

        match tdlib::functions::get_new_chat_privacy_settings(client_id).await {
            Ok(tdlib::enums::NewChatPrivacySettings::NewChatPrivacySettings(settings)) => {
                self.fill(|| {
                    imp.new_chats_row
                        .set_active(settings.allow_new_chats_from_unknown_users)
                });
                imp.new_chat_settings.replace(Some(settings));
                imp.new_chats_row.set_sensitive(true);
            }
            Err(e) => show_error(self, &gettext("Failed to load the new chat setting"), &e),
        }

        match tdlib::functions::get_default_message_auto_delete_time(client_id).await {
            Ok(tdlib::enums::MessageAutoDeleteTime::MessageAutoDeleteTime(time)) => {
                self.show_default_auto_delete(time.time);
                imp.auto_delete_row.set_sensitive(true);
            }
            Err(e) => show_error(
                self,
                &gettext("Failed to load the default auto-delete time"),
                &e,
            ),
        }

        match tdlib::functions::get_account_ttl(client_id).await {
            Ok(tdlib::enums::AccountTtl::AccountTtl(ttl)) => {
                self.fill(|| {
                    imp.account_ttl_row
                        .set_selected(account_ttl_position(ttl.days) as u32)
                });
                imp.account_ttl_row.set_sensitive(true);
            }
            Err(e) => show_error(
                self,
                &gettext("Failed to load the account deletion period"),
                &e,
            ),
        }
    }

    /// Fills the auto-delete row and selects `seconds`.
    fn show_default_auto_delete(&self, seconds: i32) {
        let imp = self.imp();
        let choices = auto_delete_choices(seconds);
        let labels: Vec<String> = choices.iter().copied().map(auto_delete_label).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let selected = choices
            .iter()
            .position(|choice| *choice == seconds.max(0))
            .unwrap_or(0);
        self.fill(|| {
            imp.auto_delete_row
                .set_model(Some(&gtk::StringList::new(&labels)));
            imp.auto_delete_row.set_selected(selected as u32);
        });
        imp.auto_delete_choices.replace(choices);
    }

    async fn set_default_auto_delete(&self, seconds: i32) {
        let result = tdlib::functions::set_default_message_auto_delete_time(
            tdlib::types::MessageAutoDeleteTime { time: seconds },
            self.client_id(),
        )
        .await;
        if let Err(e) = result {
            show_error(
                self,
                &gettext("Failed to change the default auto-delete time"),
                &e,
            );
            // Show what is still in effect.
            if let Ok(tdlib::enums::MessageAutoDeleteTime::MessageAutoDeleteTime(time)) =
                tdlib::functions::get_default_message_auto_delete_time(self.client_id()).await
            {
                self.show_default_auto_delete(time.time);
            }
        }
    }

    async fn set_read_date(&self, show_read_date: bool) {
        let result = tdlib::functions::set_read_date_privacy_settings(
            tdlib::types::ReadDatePrivacySettings { show_read_date },
            self.client_id(),
        )
        .await;
        if let Err(e) = result {
            show_error(self, &gettext("Failed to change the read time setting"), &e);
            self.fill(|| self.imp().read_date_row.set_active(!show_read_date));
        }
    }

    async fn set_new_chats(&self, allow: bool) {
        let imp = self.imp();
        let Some(mut settings) = imp.new_chat_settings.borrow().clone() else {
            return;
        };
        settings.allow_new_chats_from_unknown_users = allow;

        match tdlib::functions::set_new_chat_privacy_settings(settings.clone(), self.client_id())
            .await
        {
            Ok(()) => {
                imp.new_chat_settings.replace(Some(settings));
            }
            Err(e) => {
                show_error(self, &gettext("Failed to change the new chat setting"), &e);
                self.fill(|| imp.new_chats_row.set_active(!allow));
            }
        }
    }

    async fn set_account_ttl(&self, days: i32) {
        let result =
            tdlib::functions::set_account_ttl(tdlib::types::AccountTtl { days }, self.client_id())
                .await;
        if let Err(e) = result {
            show_error(
                self,
                &gettext("Failed to change the account deletion period"),
                &e,
            );
        }
    }

    /// Deletes the account after the user typed the confirmation word (and
    /// the two-step verification password when one is set).
    async fn delete_account(&self) {
        let client_id = self.client_id();

        let has_password = match tdlib::functions::get_password_state(client_id).await {
            Ok(tdlib::enums::PasswordState::PasswordState(state)) => state.has_password,
            Err(e) => {
                show_error(self, &gettext("Failed to check the account"), &e);
                return;
            }
        };

        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Delete Your Account?"),
            &gettext_f(
                "This deletes your account and all of your messages, groups and contacts on Telegram, for good. It cannot be undone.\n\nType {word} to confirm.",
                &[("word", DELETE_CONFIRMATION_WORD)],
            ),
            ("cancel", &gettext("_Cancel")),
            ("delete", &gettext("_Delete Account")),
        );
        dialog.set_response_enabled("delete", false);

        let word_entry = gtk::Entry::builder()
            .placeholder_text(DELETE_CONFIRMATION_WORD)
            .activates_default(false)
            .build();
        let password_entry = gtk::PasswordEntry::builder()
            .placeholder_text(gettext("Two-step verification password"))
            .show_peek_icon(true)
            .visible(has_password)
            .build();
        let extra = gtk::Box::new(gtk::Orientation::Vertical, 6);
        extra.append(&word_entry);
        extra.append(&password_entry);
        dialog.set_extra_child(Some(&extra));

        let update_response = clone!(
            #[weak]
            dialog,
            #[weak]
            word_entry,
            #[weak]
            password_entry,
            move || {
                let confirmed = word_entry.text() == DELETE_CONFIRMATION_WORD
                    && (!has_password || !password_entry.text().is_empty());
                dialog.set_response_enabled("delete", confirmed);
            }
        );
        word_entry.connect_changed(clone!(
            #[strong]
            update_response,
            move |_| update_response()
        ));
        password_entry.connect_changed(move |_| update_response());

        if dialog.clone().choose_future(Some(self)).await != "delete" {
            return;
        }
        // The response can only be chosen while enabled, but check again:
        // this is the one request that must never go out by accident.
        if word_entry.text() != DELETE_CONFIRMATION_WORD {
            return;
        }

        let password = password_entry.text().to_string();
        if let Err(e) = tdlib::functions::delete_account(String::new(), password, client_id).await {
            show_error(self, &gettext("Failed to delete the account"), &e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_ttl_snaps_to_the_closest_choice() {
        assert_eq!(account_ttl_position(30), 0);
        assert_eq!(account_ttl_position(90), 1);
        assert_eq!(account_ttl_position(180), 2);
        assert_eq!(account_ttl_position(365), 3);
        assert_eq!(account_ttl_position(366), 3);
        assert_eq!(account_ttl_position(548), 4);
        assert_eq!(account_ttl_position(730), 5);
        assert_eq!(account_ttl_position(10_000), 5);
        assert_eq!(account_ttl_position(0), 0);
    }

    #[test]
    fn auto_delete_offers_the_current_time() {
        assert_eq!(auto_delete_choices(0), AUTO_DELETE_CHOICES);
        assert_eq!(auto_delete_choices(7 * 86_400), AUTO_DELETE_CHOICES);
        // A time set elsewhere is listed in its place.
        assert_eq!(
            auto_delete_choices(2 * 86_400),
            [0, 86_400, 2 * 86_400, 7 * 86_400, 31 * 86_400]
        );
        assert_eq!(auto_delete_choices(365 * 86_400).last(), Some(&(365 * 86_400)));
    }

    #[test]
    fn auto_delete_labels() {
        assert_eq!(auto_delete_label(0), "Off");
        assert_eq!(auto_delete_label(86_400), "1 day");
        assert_eq!(auto_delete_label(7 * 86_400), "1 week");
        assert_eq!(auto_delete_label(31 * 86_400), "1 month");
        assert_eq!(auto_delete_label(365 * 86_400), "1 year");
        assert!(auto_delete_label(3 * 86_400).contains('3'));
    }

    #[test]
    fn summary_counts_only_effective_exceptions() {
        let rules = PrivacyRules {
            base: PrivacyBase::Contacts,
            allow_users: vec![1, 2],
            restrict_chats: vec![-3],
            ..Default::default()
        };
        let summary = rules_summary(&rules);
        assert!(summary.contains("+2"), "{summary}");
        assert!(summary.contains("−1"), "{summary}");

        let everybody = PrivacyRules {
            base: PrivacyBase::Everybody,
            allow_users: vec![1, 2],
            ..Default::default()
        };
        assert!(!rules_summary(&everybody).contains('+'));
    }
}
