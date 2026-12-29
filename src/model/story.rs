//! Pure story logic shared by the model and the story UI: privacy settings
//! mapping, posting limits as readable text, display durations.

use gettextrs::gettext;

use crate::i18n::gettext_f;
use crate::utils;

/// How long a photo story stays on screen, in seconds.
pub(crate) const PHOTO_STORY_DURATION: f64 = 5.0;

/// Active periods `postStory` accepts, in seconds (6, 12, 24 and 48 hours).
/// Only Telegram Premium users may pick anything but 24 hours.
pub(crate) const ACTIVE_PERIODS: [i32; 4] = [6 * 3600, 12 * 3600, 86400, 2 * 86400];

/// The default (and, without Premium, only) active period.
pub(crate) const DEFAULT_ACTIVE_PERIOD: i32 = 86400;

/// The active periods a user may choose from.
pub(crate) fn allowed_active_periods(is_premium: bool) -> &'static [i32] {
    if is_premium {
        &ACTIVE_PERIODS
    } else {
        &ACTIVE_PERIODS[2..3]
    }
}

/// Who may see a story.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum StoryPrivacyKind {
    #[default]
    Everyone,
    Contacts,
    CloseFriends,
    SelectedUsers,
}

impl StoryPrivacyKind {
    pub(crate) const ALL: [Self; 4] = [
        Self::Everyone,
        Self::Contacts,
        Self::CloseFriends,
        Self::SelectedUsers,
    ];

    pub(crate) fn label(self) -> String {
        match self {
            Self::Everyone => gettext("Everyone"),
            Self::Contacts => gettext("My Contacts"),
            Self::CloseFriends => gettext("Close Friends"),
            Self::SelectedUsers => gettext("Selected Users"),
        }
    }

    /// Whether the kind carries a user list, and what the list means.
    pub(crate) fn user_list_title(self) -> Option<String> {
        match self {
            Self::Everyone | Self::Contacts => Some(gettext("Hide From")),
            Self::CloseFriends => None,
            Self::SelectedUsers => Some(gettext("Show To")),
        }
    }

    /// The badge shown next to the poster name in the viewer: nothing for
    /// public stories.
    pub(crate) fn badge(self) -> Option<(&'static str, String)> {
        match self {
            Self::Everyone => None,
            Self::Contacts => Some(("contact-new-symbolic", gettext("Contacts"))),
            Self::CloseFriends => Some(("starred-symbolic", gettext("Close Friends"))),
            Self::SelectedUsers => Some(("system-users-symbolic", gettext("Selected Users"))),
        }
    }
}

/// A story privacy choice in editable form.
///
/// `user_ids` are the *excluded* users for [`StoryPrivacyKind::Everyone`] and
/// [`StoryPrivacyKind::Contacts`], the *allowed* users for
/// [`StoryPrivacyKind::SelectedUsers`], and unused for close friends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StoryPrivacy {
    pub(crate) kind: StoryPrivacyKind,
    pub(crate) user_ids: Vec<i64>,
}

impl StoryPrivacy {
    pub(crate) fn from_td(settings: &tdlib::enums::StoryPrivacySettings) -> Self {
        use tdlib::enums::StoryPrivacySettings::*;

        match settings {
            Everyone(data) => Self {
                kind: StoryPrivacyKind::Everyone,
                user_ids: data.except_user_ids.clone(),
            },
            Contacts(data) => Self {
                kind: StoryPrivacyKind::Contacts,
                user_ids: data.except_user_ids.clone(),
            },
            CloseFriends => Self {
                kind: StoryPrivacyKind::CloseFriends,
                user_ids: Vec::new(),
            },
            SelectedUsers(data) => Self {
                kind: StoryPrivacyKind::SelectedUsers,
                user_ids: data.user_ids.clone(),
            },
        }
    }

    pub(crate) fn to_td(&self) -> tdlib::enums::StoryPrivacySettings {
        use tdlib::enums::StoryPrivacySettings;
        use tdlib::types;

        match self.kind {
            StoryPrivacyKind::Everyone => {
                StoryPrivacySettings::Everyone(types::StoryPrivacySettingsEveryone {
                    except_user_ids: self.user_ids.clone(),
                })
            }
            StoryPrivacyKind::Contacts => {
                StoryPrivacySettings::Contacts(types::StoryPrivacySettingsContacts {
                    except_user_ids: self.user_ids.clone(),
                })
            }
            StoryPrivacyKind::CloseFriends => StoryPrivacySettings::CloseFriends,
            StoryPrivacyKind::SelectedUsers => {
                StoryPrivacySettings::SelectedUsers(types::StoryPrivacySettingsSelectedUsers {
                    user_ids: self.user_ids.clone(),
                })
            }
        }
    }

    /// Switches the kind. The user list is kept only between the two kinds
    /// where it means the same thing (an exclusion list).
    pub(crate) fn with_kind(&self, kind: StoryPrivacyKind) -> Self {
        use StoryPrivacyKind::*;

        let keeps_list = matches!(
            (self.kind, kind),
            (Everyone | Contacts, Everyone | Contacts) | (SelectedUsers, SelectedUsers)
        );
        Self {
            kind,
            user_ids: if keeps_list {
                self.user_ids.clone()
            } else {
                Vec::new()
            },
        }
    }

    /// Whether the choice can be submitted: "selected users" needs users.
    pub(crate) fn is_valid(&self) -> bool {
        self.kind != StoryPrivacyKind::SelectedUsers || !self.user_ids.is_empty()
    }
}

/// How long a story is shown before the viewer advances, in seconds; `None`
/// for content that cannot be played (live and unsupported stories).
pub(crate) fn story_duration(content: &tdlib::enums::StoryContent) -> Option<f64> {
    use tdlib::enums::StoryContent::*;

    match content {
        Photo(_) => Some(PHOTO_STORY_DURATION),
        Video(data) => Some(if data.video.duration > 0.0 {
            data.video.duration
        } else {
            PHOTO_STORY_DURATION
        }),
        Live(_) | Unsupported => None,
    }
}

/// Why a story cannot be posted, as text for the user; `None` when posting
/// is allowed.
pub(crate) fn can_post_story_error(result: &tdlib::enums::CanPostStoryResult) -> Option<String> {
    use tdlib::enums::CanPostStoryResult::*;

    Some(match result {
        Ok(_) => return None,
        PremiumNeeded => gettext("Telegram Premium is needed to post a story."),
        BoostNeeded => gettext("The chat must be boosted first to post a story."),
        ActiveStoryLimitExceeded => gettext(
            "The limit of active stories is reached. Delete an active story or wait until one expires.",
        ),
        WeeklyLimitExceeded(data) => gettext_f(
            "The weekly limit of stories is reached. Try again in {time}.",
            &[("time", &utils::human_friendly_duration(data.retry_after))],
        ),
        MonthlyLimitExceeded(data) => gettext_f(
            "The monthly limit of stories is reached. Try again in {time}.",
            &[("time", &utils::human_friendly_duration(data.retry_after))],
        ),
        LiveStoryIsActive(_) => {
            gettext("A live story is active. End it before posting a new story.")
        }
    })
}

/// The text for a failed `postStory` (`updateStoryPostFailed`).
pub(crate) fn post_failed_text(
    error: &tdlib::types::Error,
    error_type: Option<&tdlib::enums::CanPostStoryResult>,
) -> String {
    error_type
        .and_then(can_post_story_error)
        .unwrap_or_else(|| {
            gettext_f(
                "The story could not be posted: {error}",
                &[("error", &error.message)],
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_round_trip() {
        let cases = [
            StoryPrivacy {
                kind: StoryPrivacyKind::Everyone,
                user_ids: vec![],
            },
            StoryPrivacy {
                kind: StoryPrivacyKind::Everyone,
                user_ids: vec![1, 2],
            },
            StoryPrivacy {
                kind: StoryPrivacyKind::Contacts,
                user_ids: vec![7],
            },
            StoryPrivacy {
                kind: StoryPrivacyKind::CloseFriends,
                user_ids: vec![],
            },
            StoryPrivacy {
                kind: StoryPrivacyKind::SelectedUsers,
                user_ids: vec![3, 4, 5],
            },
        ];
        for case in cases {
            assert_eq!(StoryPrivacy::from_td(&case.to_td()), case);
        }
    }

    #[test]
    fn privacy_maps_lists_to_the_right_field() {
        use tdlib::enums::StoryPrivacySettings;

        let everyone = StoryPrivacy {
            kind: StoryPrivacyKind::Everyone,
            user_ids: vec![1],
        };
        assert!(matches!(
            everyone.to_td(),
            StoryPrivacySettings::Everyone(data) if data.except_user_ids == [1]
        ));
        let contacts = StoryPrivacy {
            kind: StoryPrivacyKind::Contacts,
            user_ids: vec![2],
        };
        assert!(matches!(
            contacts.to_td(),
            StoryPrivacySettings::Contacts(data) if data.except_user_ids == [2]
        ));
        let selected = StoryPrivacy {
            kind: StoryPrivacyKind::SelectedUsers,
            user_ids: vec![3],
        };
        assert!(matches!(
            selected.to_td(),
            StoryPrivacySettings::SelectedUsers(data) if data.user_ids == [3]
        ));
        // A stale list never leaks into close friends.
        let close = StoryPrivacy {
            kind: StoryPrivacyKind::CloseFriends,
            user_ids: vec![9],
        };
        assert_eq!(close.to_td(), StoryPrivacySettings::CloseFriends);
    }

    #[test]
    fn switching_kind_keeps_only_compatible_lists() {
        let everyone = StoryPrivacy {
            kind: StoryPrivacyKind::Everyone,
            user_ids: vec![1, 2],
        };
        // Exclusions survive between "everyone" and "contacts".
        assert_eq!(
            everyone.with_kind(StoryPrivacyKind::Contacts).user_ids,
            [1, 2]
        );
        // An exclusion list must never become an allow list.
        assert!(
            everyone
                .with_kind(StoryPrivacyKind::SelectedUsers)
                .user_ids
                .is_empty()
        );
        assert!(
            everyone
                .with_kind(StoryPrivacyKind::CloseFriends)
                .user_ids
                .is_empty()
        );

        let selected = StoryPrivacy {
            kind: StoryPrivacyKind::SelectedUsers,
            user_ids: vec![5],
        };
        assert!(
            selected
                .with_kind(StoryPrivacyKind::Everyone)
                .user_ids
                .is_empty()
        );
        assert_eq!(
            selected.with_kind(StoryPrivacyKind::SelectedUsers).user_ids,
            [5]
        );
    }

    #[test]
    fn selected_users_needs_users() {
        assert!(StoryPrivacy::default().is_valid());
        assert!(
            !StoryPrivacy {
                kind: StoryPrivacyKind::SelectedUsers,
                user_ids: vec![],
            }
            .is_valid()
        );
        assert!(
            StoryPrivacy {
                kind: StoryPrivacyKind::SelectedUsers,
                user_ids: vec![1],
            }
            .is_valid()
        );
    }

    #[test]
    fn active_periods() {
        assert_eq!(allowed_active_periods(true), [21600, 43200, 86400, 172800]);
        assert_eq!(allowed_active_periods(false), [DEFAULT_ACTIVE_PERIOD]);
    }

    #[test]
    fn durations() {
        use tdlib::enums::StoryContent;

        assert_eq!(
            story_duration(&StoryContent::Photo(Default::default())),
            Some(PHOTO_STORY_DURATION)
        );
        assert_eq!(story_duration(&StoryContent::Unsupported), None);
        assert_eq!(
            story_duration(&StoryContent::Live(Default::default())),
            None
        );
    }

    #[test]
    fn can_post_ok_has_no_error() {
        assert_eq!(
            can_post_story_error(&tdlib::enums::CanPostStoryResult::Ok(Default::default())),
            None
        );
    }
}
