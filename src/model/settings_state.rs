//! Account settings that TDLib only delivers through updates and that no
//! model object tracks yet. Kept per client so the settings pages can show the
//! current value instead of a guess.

use std::cell::RefCell;
use std::collections::HashMap;

use tdlib::enums::ReactionNotificationSource;
use tdlib::types::ReactionNotificationSettings;

thread_local! {
    static REACTION_NOTIFICATION_SETTINGS: RefCell<HashMap<i32, ReactionNotificationSettings>> =
        RefCell::new(HashMap::new());
}

/// Records `updateReactionNotificationSettings` for a client.
pub(crate) fn set_reaction_notification_settings(
    client_id: i32,
    settings: ReactionNotificationSettings,
) {
    REACTION_NOTIFICATION_SETTINGS.with_borrow_mut(|map| {
        map.insert(client_id, settings);
    });
}

/// The reaction notification settings of a client. Before the first update
/// arrives this is the server default (everything on, default sound).
pub(crate) fn reaction_notification_settings(client_id: i32) -> ReactionNotificationSettings {
    REACTION_NOTIFICATION_SETTINGS
        .with_borrow(|map| map.get(&client_id).cloned())
        .unwrap_or(ReactionNotificationSettings {
            message_reaction_source: ReactionNotificationSource::All,
            story_reaction_source: ReactionNotificationSource::All,
            poll_vote_source: ReactionNotificationSource::All,
            sound_id: -1,
            show_preview: true,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_kept_per_client() {
        assert_eq!(
            reaction_notification_settings(901).message_reaction_source,
            ReactionNotificationSource::All
        );

        let mut settings = reaction_notification_settings(901);
        settings.message_reaction_source = ReactionNotificationSource::None;
        settings.show_preview = false;
        set_reaction_notification_settings(901, settings.clone());

        assert_eq!(reaction_notification_settings(901), settings);
        assert!(reaction_notification_settings(902).show_preview);
    }
}
