use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::SessionDeviceType;

use super::ConnectedWebsitesPage;
use super::DynamicRows;
use super::confirm_destructive;
use super::date_text;
use super::push_page;
use super::show_error;
use crate::i18n::gettext_f;
use crate::ui;
use crate::utils;

/// The auto-terminate periods of the combo row, in days.
const SESSION_TTL_DAYS: [i32; 5] = [7, 30, 90, 180, 365];

/// Position of the choice closest to `days` in [`SESSION_TTL_DAYS`].
pub(crate) fn session_ttl_position(days: i32) -> usize {
    SESSION_TTL_DAYS
        .iter()
        .enumerate()
        .min_by_key(|(_, choice)| (**choice - days).abs())
        .map(|(position, _)| position)
        .unwrap_or(0)
}

/// Whether `text` looks like a QR login link (`tg://login?token=…`).
pub(crate) fn is_qr_login_link(text: &str) -> bool {
    text.strip_prefix("tg://login?token=")
        .is_some_and(|token| !token.is_empty() && !token.contains(char::is_whitespace))
}

fn device_icon(device_type: &SessionDeviceType) -> &'static str {
    use SessionDeviceType::*;

    match device_type {
        Android | Iphone => "phone-symbolic",
        Ipad => "tablet-symbolic",
        Brave | Chrome | Edge | Firefox | Opera | Safari | Vivaldi => "web-browser-symbolic",
        Apple | Linux | Mac | Ubuntu | Windows => "computer-symbolic",
        Xbox => "input-gaming-symbolic",
        Unknown => "computer-symbolic",
    }
}

fn join_non_empty(parts: &[&str], separator: &str) -> String {
    parts
        .iter()
        .filter(|part| !part.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join(separator)
}

settings_page! {
    /// The devices logged in to the account, and the connected websites.
    ActiveSessionsPage,
    "PaplSettingsActiveSessionsPage",
    "/io/github/toxblh/strizh/ui/session/settings/active_sessions_page.ui",
    children {
        current_group: adw::PreferencesGroup,
        terminate_others_row: adw::ButtonRow,
        sessions_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
        ttl_row: adw::ComboRow,
        qr_link_row: adw::EntryRow,
        websites_row: adw::ActionRow,
    }
    state {
        current_rows: DynamicRows,
        other_rows: DynamicRows,
    }
}

impl ActiveSessionsPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.terminate_others_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.terminate_others().await;
                });
            }
        ));
        imp.ttl_row.connect_selected_notify(clone!(
            #[weak]
            obj,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let Some(days) = SESSION_TTL_DAYS.get(row.selected() as usize).copied() else {
                    return;
                };
                utils::spawn(async move {
                    if let Err(e) =
                        tdlib::functions::set_inactive_session_ttl(days, obj.client_id()).await
                    {
                        show_error(&obj, &gettext("Failed to change the period"), &e);
                    }
                });
            }
        ));
        imp.qr_link_row.connect_apply(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.confirm_qr_login().await;
                });
            }
        ));
        imp.websites_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| push_page(&obj, &ConnectedWebsitesPage::new(obj.session()))
        ));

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
        let imp = self.imp();

        let sessions = match tdlib::functions::get_active_sessions(self.client_id()).await {
            Ok(tdlib::enums::Sessions::Sessions(sessions)) => sessions,
            Err(e) => {
                show_error(self, &gettext("Failed to load the sessions"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the sessions"));
                return;
            }
        };

        imp.current_rows.clear(&imp.current_group);
        imp.other_rows.clear(&imp.sessions_group);

        for session in &sessions.sessions {
            let row = self.session_row(session);
            if session.is_current {
                imp.current_rows.add(&imp.current_group, &row);
            } else {
                imp.other_rows.add(&imp.sessions_group, &row);
            }
        }

        let has_others = imp.other_rows.len() > 0;
        imp.placeholder_row.set_title(&gettext("No other sessions"));
        imp.placeholder_row.set_visible(!has_others);
        imp.terminate_others_row.set_sensitive(has_others);

        self.fill(|| {
            imp.ttl_row
                .set_selected(session_ttl_position(sessions.inactive_session_ttl_days) as u32)
        });
        imp.ttl_row.set_sensitive(true);
    }

    fn session_row(&self, session: &tdlib::types::Session) -> adw::ExpanderRow {
        let title = join_non_empty(
            &[&session.application_name, &session.application_version],
            " ",
        );
        let system = join_non_empty(&[&session.platform, &session.system_version], " ");
        let mut subtitle = join_non_empty(&[&session.device_model, &system], ", ");
        if session.is_unconfirmed {
            subtitle = join_non_empty(&[&subtitle, &gettext("Unconfirmed")], " · ");
        }
        if session.is_password_pending {
            subtitle = join_non_empty(&[&subtitle, &gettext("Waiting for the password")], " · ");
        }

        let row = adw::ExpanderRow::builder()
            .title(glib::markup_escape_text(&title))
            .subtitle(glib::markup_escape_text(&subtitle))
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(device_icon(
            &session.device_type,
        )));

        let info_row = |title: String, value: String| {
            let label = gtk::Label::builder()
                .label(value)
                .selectable(true)
                .wrap(true)
                .xalign(1.0)
                .build();
            label.add_css_class("dim-label");
            let info = adw::ActionRow::builder().title(title).build();
            info.add_suffix(&label);
            info
        };

        row.add_row(&info_row(
            gettext("Location"),
            join_non_empty(&[&session.location, &session.ip_address], " · "),
        ));
        row.add_row(&info_row(
            gettext("Last Active"),
            if session.is_current {
                gettext("Online")
            } else {
                date_text(session.last_active_date)
            },
        ));
        row.add_row(&info_row(
            gettext("Logged In"),
            date_text(session.log_in_date),
        ));
        if !session.is_official_application {
            row.add_row(&info_row(gettext("Application"), gettext("Unofficial")));
        }

        let session_id = session.id;

        let calls_row = adw::SwitchRow::builder()
            .title(gettext("Accept Calls"))
            .active(session.can_accept_calls)
            .build();
        calls_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                let active = row.is_active();
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::toggle_session_can_accept_calls(
                        session_id,
                        active,
                        obj.client_id(),
                    )
                    .await
                    {
                        show_error(&obj, &gettext("Failed to change the session"), &e);
                    }
                });
            }
        ));
        row.add_row(&calls_row);

        let secret_chats_row = adw::SwitchRow::builder()
            .title(gettext("Accept Secret Chats"))
            .active(session.can_accept_secret_chats)
            .build();
        secret_chats_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                let active = row.is_active();
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::toggle_session_can_accept_secret_chats(
                        session_id,
                        active,
                        obj.client_id(),
                    )
                    .await
                    {
                        show_error(&obj, &gettext("Failed to change the session"), &e);
                    }
                });
            }
        ));
        row.add_row(&secret_chats_row);

        if !session.is_current {
            let terminate_row = adw::ButtonRow::builder()
                .title(gettext("Terminate Session"))
                .build();
            terminate_row.add_css_class("destructive-action");
            terminate_row.connect_activated(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let title = title.clone();
                    utils::spawn(async move {
                        obj.terminate(session_id, &title).await;
                    });
                }
            ));
            row.add_row(&terminate_row);
        }

        row
    }

    async fn terminate(&self, session_id: i64, title: &str) {
        if !confirm_destructive(
            self,
            &gettext("Terminate Session?"),
            &gettext_f("{device} will be logged out.", &[("device", title)]),
            &gettext("_Terminate"),
        )
        .await
        {
            return;
        }

        match tdlib::functions::terminate_session(session_id, self.client_id()).await {
            Ok(()) => self.load().await,
            Err(e) => show_error(self, &gettext("Failed to terminate the session"), &e),
        }
    }

    async fn terminate_others(&self) {
        if !confirm_destructive(
            self,
            &gettext("Terminate All Other Sessions?"),
            &gettext("Every device except this one will be logged out."),
            &gettext("_Terminate"),
        )
        .await
        {
            return;
        }

        match tdlib::functions::terminate_all_other_sessions(self.client_id()).await {
            Ok(()) => self.load().await,
            Err(e) => show_error(self, &gettext("Failed to terminate the sessions"), &e),
        }
    }

    async fn confirm_qr_login(&self) {
        let imp = self.imp();
        let link = imp.qr_link_row.text().trim().to_string();
        if !is_qr_login_link(&link) {
            utils::show_toast(
                self,
                gettext("This is not a login link. It starts with tg://login?token="),
            );
            return;
        }

        match tdlib::functions::confirm_qr_code_authentication(link, self.client_id()).await {
            Ok(tdlib::enums::Session::Session(session)) => {
                imp.qr_link_row.set_text("");
                utils::show_toast(
                    self,
                    gettext_f(
                        "Logged in: {device}",
                        &[(
                            "device",
                            &join_non_empty(
                                &[&session.application_name, &session.device_model],
                                ", ",
                            ),
                        )],
                    ),
                );
                self.load().await;
            }
            Err(e) => show_error(self, &gettext("Failed to confirm the login"), &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_ttl_snaps_to_the_closest_choice() {
        assert_eq!(session_ttl_position(7), 0);
        assert_eq!(session_ttl_position(30), 1);
        assert_eq!(session_ttl_position(183), 3);
        assert_eq!(session_ttl_position(366), 4);
        assert_eq!(session_ttl_position(1), 0);
    }

    #[test]
    fn qr_login_links_are_recognised() {
        assert!(is_qr_login_link("tg://login?token=AQIDBA"));
        assert!(!is_qr_login_link("tg://login?token="));
        assert!(!is_qr_login_link("tg://login?token=a b"));
        assert!(!is_qr_login_link("https://t.me/login/12345"));
        assert!(!is_qr_login_link("tg://resolve?domain=telegram"));
    }

    #[test]
    fn empty_parts_are_skipped_when_joining() {
        assert_eq!(join_non_empty(&["a", "", "b"], ", "), "a, b");
        assert_eq!(join_non_empty(&["", ""], ", "), "");
    }
}
