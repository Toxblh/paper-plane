//! Per-chat mute helper ("mute for 1 hour / 8 hours / 2 days / forever").
//!
//! Other areas call [`mute_chat`] directly, or install the `mute-for(i)`
//! action group from `ui::settings::chat_mute_action_group`.

use crate::model;

/// `mute_for` value that unmutes the chat.
pub(crate) const UNMUTE: i32 = 0;
pub(crate) const MUTE_1_HOUR: i32 = 60 * 60;
pub(crate) const MUTE_8_HOURS: i32 = 8 * 60 * 60;
pub(crate) const MUTE_2_DAYS: i32 = 2 * 24 * 60 * 60;
/// "Forever", as the official clients send it. TDLib treats any `mute_for`
/// above 366 days as forever.
pub(crate) const MUTE_FOREVER: i32 = i32::MAX;

/// The durations offered in a mute menu, in menu order.
pub(crate) const MUTE_CHOICES: [i32; 4] = [MUTE_1_HOUR, MUTE_8_HOURS, MUTE_2_DAYS, MUTE_FOREVER];

/// Longest `mute_for` that still has an end date (TDLib: more than 366 days
/// means forever).
const MAX_TIMED_MUTE: i32 = 366 * 24 * 60 * 60;

/// Whether `mute_for` seconds means "muted with no end date".
pub(crate) fn is_forever(mute_for: i32) -> bool {
    mute_for > MAX_TIMED_MUTE
}

/// The Unix time at which a mute of `mute_for` seconds that starts at `now`
/// ends. `None` when the chat is not muted or is muted forever.
pub(crate) fn mute_until(now: i64, mute_for: i32) -> Option<i64> {
    (mute_for > 0 && !is_forever(mute_for)).then(|| now + i64::from(mute_for))
}

/// The chat notification settings that mute the chat for `mute_for` seconds
/// (`UNMUTE` unmutes), keeping every other field.
///
/// When the request only restates what the scope default already does (unmute
/// in an unmuted scope, mute forever in a muted scope) the chat goes back to
/// following the default instead of keeping a redundant exception, as the
/// Android client does.
pub(crate) fn settings_with_mute(
    current: &tdlib::types::ChatNotificationSettings,
    scope_mute_for: i32,
    mute_for: i32,
) -> tdlib::types::ChatNotificationSettings {
    let mute_for = mute_for.max(0);
    let scope_muted = scope_mute_for > 0;
    let same_as_scope = (mute_for == 0 && !scope_muted) || (is_forever(mute_for) && scope_muted);

    tdlib::types::ChatNotificationSettings {
        use_default_mute_for: same_as_scope,
        mute_for: if same_as_scope { 0 } else { mute_for },
        ..current.clone()
    }
}

/// The scope a chat's notification defaults come from.
pub(crate) fn chat_scope(chat: &model::Chat) -> tdlib::enums::NotificationSettingsScope {
    use tdlib::enums::NotificationSettingsScope;

    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => {
            NotificationSettingsScope::PrivateChats
        }
        model::ChatType::Supergroup(ref supergroup) if supergroup.is_channel() => {
            NotificationSettingsScope::ChannelChats
        }
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => {
            NotificationSettingsScope::GroupChats
        }
    }
}

/// The session's default notification settings for a scope.
pub(crate) fn scope_settings(
    session: &model::ClientStateSession,
    scope: &tdlib::enums::NotificationSettingsScope,
) -> tdlib::types::ScopeNotificationSettings {
    use tdlib::enums::NotificationSettingsScope::*;

    match scope {
        PrivateChats => session.private_chats_notification_settings().0,
        GroupChats => session.group_chats_notification_settings().0,
        ChannelChats => session.channel_chats_notification_settings().0,
    }
}

/// Mutes `chat` for `mute_for` seconds; [`UNMUTE`] unmutes it and
/// [`MUTE_FOREVER`] mutes it with no end date.
pub(crate) async fn mute_chat(
    chat: &model::Chat,
    mute_for: i32,
) -> Result<(), tdlib::types::Error> {
    let session = chat.session_();
    let scope = scope_settings(&session, &chat_scope(chat));
    let settings = settings_with_mute(&chat.notification_settings().0, scope.mute_for, mute_for);

    tdlib::functions::set_chat_notification_settings(chat.id(), settings, session.client_().id())
        .await
}

/// Makes `chat` follow the scope defaults again (removes the exception).
pub(crate) async fn reset_chat_notification_settings(
    chat: &model::Chat,
) -> Result<(), tdlib::types::Error> {
    let settings = tdlib::types::ChatNotificationSettings {
        use_default_mute_for: true,
        use_default_sound: true,
        use_default_show_preview: true,
        use_default_mute_stories: true,
        use_default_story_sound: true,
        use_default_show_story_poster: true,
        use_default_disable_pinned_message_notifications: true,
        use_default_disable_mention_notifications: true,
        ..Default::default()
    };

    tdlib::functions::set_chat_notification_settings(
        chat.id(),
        settings,
        chat.session_().client_().id(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use tdlib::types::ChatNotificationSettings;

    use super::*;

    #[test]
    fn mute_until_adds_the_duration() {
        assert_eq!(mute_until(1_000, MUTE_1_HOUR), Some(4_600));
        assert_eq!(mute_until(1_000, MUTE_8_HOURS), Some(29_800));
        assert_eq!(mute_until(1_000, MUTE_2_DAYS), Some(173_800));
    }

    #[test]
    fn mute_until_has_no_date_for_unmuted_and_forever() {
        assert_eq!(mute_until(1_000, UNMUTE), None);
        assert_eq!(mute_until(1_000, -5), None);
        assert_eq!(mute_until(1_000, MUTE_FOREVER), None);
        assert_eq!(mute_until(1_000, MAX_TIMED_MUTE + 1), None);
        assert_eq!(
            mute_until(1_000, MAX_TIMED_MUTE),
            Some(1_000 + i64::from(MAX_TIMED_MUTE))
        );
        // Must not overflow near the end of the i32 range.
        assert_eq!(
            mute_until(i64::from(i32::MAX), MUTE_2_DAYS),
            Some(2_147_656_447)
        );
    }

    #[test]
    fn timed_mute_is_an_explicit_exception() {
        let current = ChatNotificationSettings {
            use_default_mute_for: true,
            use_default_sound: true,
            sound_id: 7,
            ..Default::default()
        };
        let settings = settings_with_mute(&current, 0, MUTE_1_HOUR);
        assert!(!settings.use_default_mute_for);
        assert_eq!(settings.mute_for, MUTE_1_HOUR);
        // Unrelated fields survive.
        assert!(settings.use_default_sound);
        assert_eq!(settings.sound_id, 7);
    }

    #[test]
    fn unmute_in_an_unmuted_scope_returns_to_the_default() {
        let current = ChatNotificationSettings {
            use_default_mute_for: false,
            mute_for: MUTE_FOREVER,
            ..Default::default()
        };
        let settings = settings_with_mute(&current, 0, UNMUTE);
        assert!(settings.use_default_mute_for);
        assert_eq!(settings.mute_for, 0);
    }

    #[test]
    fn unmute_in_a_muted_scope_is_an_exception() {
        let current = ChatNotificationSettings {
            use_default_mute_for: true,
            ..Default::default()
        };
        let settings = settings_with_mute(&current, MUTE_FOREVER, UNMUTE);
        assert!(!settings.use_default_mute_for);
        assert_eq!(settings.mute_for, 0);
    }

    #[test]
    fn mute_forever_in_a_muted_scope_returns_to_the_default() {
        let current = ChatNotificationSettings {
            use_default_mute_for: false,
            mute_for: 0,
            ..Default::default()
        };
        let settings = settings_with_mute(&current, MUTE_FOREVER, MUTE_FOREVER);
        assert!(settings.use_default_mute_for);
        assert_eq!(settings.mute_for, 0);

        let settings = settings_with_mute(&current, 0, MUTE_FOREVER);
        assert!(!settings.use_default_mute_for);
        assert_eq!(settings.mute_for, MUTE_FOREVER);
    }

    #[test]
    fn negative_durations_unmute() {
        let settings = settings_with_mute(&ChatNotificationSettings::default(), MUTE_FOREVER, -1);
        assert!(!settings.use_default_mute_for);
        assert_eq!(settings.mute_for, 0);
    }
}
