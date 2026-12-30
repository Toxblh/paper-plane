use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::NotificationSettingsScope;

use super::DynamicRows;
use super::confirm_destructive;
use super::peer_row;
use super::row_button;
use super::show_error;
use crate::i18n::gettext_f;
use crate::model;
use crate::model::notification_mute;
use crate::strings;
use crate::ui;
use crate::utils;

settings_page! {
    /// Chats with their own notification settings in one scope.
    NotificationExceptionsPage,
    "PaplSettingsNotificationExceptionsPage",
    "/io/github/toxblh/strizh/ui/session/settings/notification_exceptions_page.ui",
    children {
        exceptions_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
        remove_all_row: adw::ButtonRow,
    }
    state {
        scope: RefCell<Option<NotificationSettingsScope>>,
        rows: DynamicRows,
        chats: RefCell<Vec<model::Chat>>,
    }
}

/// What a chat's own settings do, for the row subtitle.
fn exception_text(settings: &tdlib::types::ChatNotificationSettings, now: i64) -> String {
    if settings.use_default_mute_for {
        gettext("Custom sound or preview")
    } else if settings.mute_for <= 0 {
        gettext("Always notify")
    } else {
        match notification_mute::mute_until(now, settings.mute_for) {
            Some(until) => gettext_f(
                "Muted until {date}",
                &[(
                    "date",
                    &strings::format_date_time(until.min(i64::from(i32::MAX)) as i32),
                )],
            ),
            None => gettext("Muted"),
        }
    }
}

impl NotificationExceptionsPage {
    pub(crate) fn new(session: &ui::Session, scope: NotificationSettingsScope) -> Self {
        let obj = Self::create(session);
        obj.set_title(&match scope {
            NotificationSettingsScope::PrivateChats => gettext("Private Chat Exceptions"),
            NotificationSettingsScope::GroupChats => gettext("Group Exceptions"),
            NotificationSettingsScope::ChannelChats => gettext("Channel Exceptions"),
        });
        obj.imp().scope.replace(Some(scope));

        obj.imp().remove_all_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.remove_all().await;
                });
            }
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
        let Some(scope) = imp.scope.borrow().clone() else {
            return;
        };

        let chat_ids = match tdlib::functions::get_chat_notification_settings_exceptions(
            Some(scope),
            false,
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::Chats::Chats(chats)) => chats.chat_ids,
            Err(e) => {
                show_error(self, &gettext("Failed to load the exceptions"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the exceptions"));
                return;
            }
        };

        let model = self.model();
        let mut chats = Vec::new();
        for chat_id in chat_ids {
            if let Some(chat) = model.chat_or_fetch(chat_id).await {
                chats.push(chat);
            }
        }

        self.show(chats);
    }

    fn show(&self, chats: Vec<model::Chat>) {
        let imp = self.imp();
        let now = glib::DateTime::now_utc()
            .map(|now| now.to_unix())
            .unwrap_or(0);

        imp.rows.clear(&imp.exceptions_group);
        for chat in &chats {
            let row = peer_row(
                chat,
                &chat.title(),
                &exception_text(&chat.notification_settings().0, now),
            );
            let remove_button = row_button("edit-delete-symbolic", &gettext("Remove Exception"));
            remove_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                chat,
                move |_| {
                    utils::spawn(async move {
                        obj.remove(&chat).await;
                    });
                }
            ));
            row.add_suffix(&remove_button);
            imp.rows.add(&imp.exceptions_group, &row);
        }

        imp.placeholder_row.set_title(&gettext("No exceptions"));
        imp.placeholder_row.set_visible(chats.is_empty());
        imp.remove_all_row.set_visible(chats.len() > 1);
        imp.chats.replace(chats);
    }

    async fn remove(&self, chat: &model::Chat) {
        if let Err(e) = notification_mute::reset_chat_notification_settings(chat).await {
            show_error(self, &gettext("Failed to remove the exception"), &e);
            return;
        }
        let chats: Vec<model::Chat> = self
            .imp()
            .chats
            .borrow()
            .iter()
            .filter(|other| *other != chat)
            .cloned()
            .collect();
        self.show(chats);
    }

    async fn remove_all(&self) {
        if !confirm_destructive(
            self,
            &gettext("Remove All Exceptions?"),
            &gettext("All chats of this kind will follow the default notification settings again."),
            &gettext("_Remove All"),
        )
        .await
        {
            return;
        }

        let chats = self.imp().chats.borrow().clone();
        let mut remaining = Vec::new();
        for chat in chats {
            if let Err(e) = notification_mute::reset_chat_notification_settings(&chat).await {
                show_error(self, &gettext("Failed to remove the exception"), &e);
                remaining.push(chat);
            }
        }
        self.show(remaining);
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types::ChatNotificationSettings;

    use super::*;

    #[test]
    fn exception_text_tells_muted_from_unmuted() {
        let unmuted = ChatNotificationSettings {
            use_default_mute_for: false,
            mute_for: 0,
            ..Default::default()
        };
        let forever = ChatNotificationSettings {
            use_default_mute_for: false,
            mute_for: notification_mute::MUTE_FOREVER,
            ..Default::default()
        };
        let default_mute = ChatNotificationSettings {
            use_default_mute_for: true,
            ..Default::default()
        };
        let texts = [
            exception_text(&unmuted, 0),
            exception_text(&forever, 0),
            exception_text(&default_mute, 0),
        ];
        assert_ne!(texts[0], texts[1]);
        assert_ne!(texts[1], texts[2]);
        assert_ne!(texts[0], texts[2]);
    }
}
