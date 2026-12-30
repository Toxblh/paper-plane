use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use tdlib::enums::NotificationSettingsScope;
use tdlib::enums::ReactionNotificationSource;

use super::NotificationExceptionsPage;
use super::navigation_row;
use super::push_page;
use super::show_error;
use crate::model::notification_mute;
use crate::model::settings_state;
use crate::ui;
use crate::utils;

/// `sound_id` of the application default sound and of "no sound".
const SOUND_DEFAULT: i64 = -1;
const SOUND_NONE: i64 = 0;

/// The rows of one scope and the settings they edit. The settings are kept
/// here rather than re-read from the session, so that two quick changes do
/// not overwrite each other while TDLib's update is on its way.
#[derive(Debug)]
struct ScopeRows {
    scope: NotificationSettingsScope,
    settings: RefCell<tdlib::types::ScopeNotificationSettings>,
    show_row: adw::SwitchRow,
    preview_row: adw::SwitchRow,
    sound_row: adw::ComboRow,
}

settings_page! {
    /// Notification defaults per chat kind, stories, reactions and the badge.
    NotificationsPage,
    "PaplSettingsNotificationsPage",
    "/io/github/toxblh/strizh/ui/session/settings/notifications_page.ui",
    children {
        enabled_row: adw::SwitchRow,
        background_row: adw::SwitchRow,
        autostart_row: adw::SwitchRow,
        private_group: adw::PreferencesGroup,
        groups_group: adw::PreferencesGroup,
        channels_group: adw::PreferencesGroup,
        stories_row: adw::SwitchRow,
        story_poster_row: adw::SwitchRow,
        message_reactions_row: adw::ComboRow,
        story_reactions_row: adw::ComboRow,
        poll_votes_row: adw::ComboRow,
        reaction_preview_row: adw::SwitchRow,
        badge_muted_row: adw::SwitchRow,
        badge_messages_row: adw::SwitchRow,
    }
    state {
        scopes: RefCell<Vec<Rc<ScopeRows>>>,
        /// Identifiers of the entries of every sound combo row, in row order.
        sound_ids: RefCell<Vec<i64>>,
        reactions: RefCell<Option<tdlib::types::ReactionNotificationSettings>>,
    }
}

fn source_index(source: &ReactionNotificationSource) -> u32 {
    match source {
        ReactionNotificationSource::None => 0,
        ReactionNotificationSource::Contacts => 1,
        ReactionNotificationSource::All => 2,
    }
}

fn source_from_index(index: u32) -> ReactionNotificationSource {
    match index {
        0 => ReactionNotificationSource::None,
        1 => ReactionNotificationSource::Contacts,
        _ => ReactionNotificationSource::All,
    }
}

impl NotificationsPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        obj.setup();
        obj
    }

    fn setup(&self) {
        let imp = self.imp();
        let settings = utils::PaperPlaneSettings::default();
        settings
            .bind("notifications-enabled", &*imp.enabled_row, "active")
            .build();
        settings
            .bind("run-in-background", &*imp.background_row, "active")
            .build();
        settings
            .bind("autostart", &*imp.autostart_row, "active")
            // The row's sensitivity follows another row.
            .flags(gio::SettingsBindFlags::DEFAULT | gio::SettingsBindFlags::NO_SENSITIVITY)
            .build();
        settings
            .bind("badge-include-muted", &*imp.badge_muted_row, "active")
            .build();
        settings
            .bind("badge-count-messages", &*imp.badge_messages_row, "active")
            .build();

        imp.sound_ids.replace(vec![SOUND_DEFAULT, SOUND_NONE]);

        let model = self.model();
        let scopes: Vec<Rc<ScopeRows>> = [
            (NotificationSettingsScope::PrivateChats, &*imp.private_group),
            (NotificationSettingsScope::GroupChats, &*imp.groups_group),
            (
                NotificationSettingsScope::ChannelChats,
                &*imp.channels_group,
            ),
        ]
        .into_iter()
        .map(|(scope, group)| {
            let settings = notification_mute::scope_settings(&model, &scope);
            self.build_scope(scope, settings, group)
        })
        .collect();
        imp.scopes.replace(scopes);

        self.fill(|| self.show_values());
        self.connect_story_rows();
        self.connect_reaction_rows();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.load_sounds().await;
            }
        ));
    }

    fn build_scope(
        &self,
        scope: NotificationSettingsScope,
        settings: tdlib::types::ScopeNotificationSettings,
        group: &adw::PreferencesGroup,
    ) -> Rc<ScopeRows> {
        let show_row = adw::SwitchRow::builder()
            .title(gettext("Show Notifications"))
            .build();
        let preview_row = adw::SwitchRow::builder()
            .title(gettext("Message Preview"))
            .build();
        let sound_row = adw::ComboRow::builder().title(gettext("Sound")).build();
        let exceptions_row = navigation_row(&gettext("Exceptions"), "");

        group.add(&show_row);
        group.add(&preview_row);
        group.add(&sound_row);
        group.add(&exceptions_row);

        let rows = Rc::new(ScopeRows {
            scope: scope.clone(),
            settings: RefCell::new(settings),
            show_row,
            preview_row,
            sound_row,
        });

        rows.show_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            #[strong]
            rows,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                rows.settings.borrow_mut().mute_for = if row.is_active() {
                    notification_mute::UNMUTE
                } else {
                    notification_mute::MUTE_FOREVER
                };
                obj.apply_scope(&rows);
            }
        ));
        rows.preview_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            #[strong]
            rows,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                rows.settings.borrow_mut().show_preview = row.is_active();
                obj.apply_scope(&rows);
            }
        ));
        rows.sound_row.connect_selected_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            #[strong]
            rows,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                let sound_id = obj
                    .imp()
                    .sound_ids
                    .borrow()
                    .get(row.selected() as usize)
                    .copied();
                if let Some(sound_id) = sound_id {
                    rows.settings.borrow_mut().sound_id = sound_id;
                    obj.apply_scope(&rows);
                }
            }
        ));
        exceptions_row.connect_activated(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                push_page(
                    &obj,
                    &NotificationExceptionsPage::new(obj.session(), scope.clone()),
                );
            }
        ));

        rows
    }

    /// The private scope carries the story settings every client edits.
    fn private_scope(&self) -> Option<Rc<ScopeRows>> {
        self.imp()
            .scopes
            .borrow()
            .iter()
            .find(|rows| rows.scope == NotificationSettingsScope::PrivateChats)
            .cloned()
    }

    fn connect_story_rows(&self) {
        let imp = self.imp();

        imp.stories_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                if let Some(rows) = obj.private_scope() {
                    {
                        let mut settings = rows.settings.borrow_mut();
                        settings.use_default_mute_stories = false;
                        settings.mute_stories = !row.is_active();
                    }
                    obj.apply_scope(&rows);
                }
            }
        ));
        imp.story_poster_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |row| {
                if obj.is_filling() {
                    return;
                }
                if let Some(rows) = obj.private_scope() {
                    rows.settings.borrow_mut().show_story_poster = row.is_active();
                    obj.apply_scope(&rows);
                }
            }
        ));
    }

    fn connect_reaction_rows(&self) {
        let imp = self.imp();

        for row in [
            &*imp.message_reactions_row,
            &*imp.story_reactions_row,
            &*imp.poll_votes_row,
        ] {
            row.connect_selected_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.apply_reactions()
            ));
        }
        imp.reaction_preview_row.connect_active_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.apply_reactions()
        ));
    }

    /// Puts the stored settings into the rows. Call inside `fill`.
    fn show_values(&self) {
        let imp = self.imp();

        for rows in imp.scopes.borrow().iter() {
            let settings = rows.settings.borrow();
            rows.show_row.set_active(settings.mute_for == 0);
            rows.preview_row.set_active(settings.show_preview);
        }

        if let Some(rows) = self.private_scope() {
            let settings = rows.settings.borrow();
            imp.stories_row
                .set_active(!settings.use_default_mute_stories && !settings.mute_stories);
            imp.story_poster_row.set_active(settings.show_story_poster);
        }

        let reactions = settings_state::reaction_notification_settings(self.client_id());
        imp.message_reactions_row
            .set_selected(source_index(&reactions.message_reaction_source));
        imp.story_reactions_row
            .set_selected(source_index(&reactions.story_reaction_source));
        imp.poll_votes_row
            .set_selected(source_index(&reactions.poll_vote_source));
        imp.reaction_preview_row.set_active(reactions.show_preview);
        imp.reactions.replace(Some(reactions));

        self.show_sounds(&[]);
    }

    /// Fills the sound combo rows: default, none, the saved sounds, and the
    /// current sound of a scope when it is none of those.
    fn show_sounds(&self, saved: &[tdlib::types::NotificationSound]) {
        let imp = self.imp();

        let mut ids = vec![SOUND_DEFAULT, SOUND_NONE];
        let mut titles = vec![gettext("Default"), gettext("No Sound")];
        for sound in saved {
            ids.push(sound.id);
            titles.push(if sound.title.is_empty() {
                gettext("Sound")
            } else {
                sound.title.clone()
            });
        }
        for rows in imp.scopes.borrow().iter() {
            let current = rows.settings.borrow().sound_id;
            if !ids.contains(&current) {
                ids.push(current);
                titles.push(gettext("Custom Sound"));
            }
        }

        let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
        for rows in imp.scopes.borrow().iter() {
            rows.sound_row
                .set_model(Some(&gtk::StringList::new(&titles)));
            let current = rows.settings.borrow().sound_id;
            let position = ids.iter().position(|id| *id == current).unwrap_or(0);
            rows.sound_row.set_selected(position as u32);
        }
        imp.sound_ids.replace(ids);
    }

    async fn load_sounds(&self) {
        match tdlib::functions::get_saved_notification_sounds(self.client_id()).await {
            Ok(tdlib::enums::NotificationSounds::NotificationSounds(sounds)) => {
                self.fill(|| self.show_sounds(&sounds.notification_sounds));
            }
            Err(e) => show_error(self, &gettext("Failed to load the notification sounds"), &e),
        }
    }

    fn apply_scope(&self, rows: &Rc<ScopeRows>) {
        let client_id = self.client_id();
        let scope = rows.scope.clone();
        let settings = rows.settings.borrow().clone();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) =
                    tdlib::functions::set_scope_notification_settings(scope, settings, client_id)
                        .await
                {
                    show_error(
                        &obj,
                        &gettext("Failed to change the notification settings"),
                        &e,
                    );
                }
            }
        ));
    }

    fn apply_reactions(&self) {
        if self.is_filling() {
            return;
        }
        let imp = self.imp();
        let Some(mut settings) = imp.reactions.borrow().clone() else {
            return;
        };

        settings.message_reaction_source = source_from_index(imp.message_reactions_row.selected());
        settings.story_reaction_source = source_from_index(imp.story_reactions_row.selected());
        settings.poll_vote_source = source_from_index(imp.poll_votes_row.selected());
        settings.show_preview = imp.reaction_preview_row.is_active();
        imp.reactions.replace(Some(settings.clone()));

        let client_id = self.client_id();
        // TDLib confirms with an update; keep the cache right in the meantime.
        settings_state::set_reaction_notification_settings(client_id, settings.clone());
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) =
                    tdlib::functions::set_reaction_notification_settings(settings, client_id).await
                {
                    show_error(
                        &obj,
                        &gettext("Failed to change the reaction notifications"),
                        &e,
                    );
                }
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaction_sources_map_to_combo_positions() {
        for source in [
            ReactionNotificationSource::None,
            ReactionNotificationSource::Contacts,
            ReactionNotificationSource::All,
        ] {
            assert_eq!(source_from_index(source_index(&source)), source);
        }
        assert_eq!(source_from_index(99), ReactionNotificationSource::All);
    }
}
