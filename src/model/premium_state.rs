//! Premium and Business account state.
//!
//! [`PremiumState`] is the per-session store for the pieces of Premium and
//! Business state TDLib only delivers through updates (quick reply
//! shortcuts). The rest of the module names Premium features and limits.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::prelude::*;
use glib::subclass::Signal;
use glib::subclass::prelude::*;
use gtk::glib;
use tdlib::enums::PremiumFeature;
use tdlib::enums::PremiumLimitType;
use tdlib::types::QuickReplyMessage;
use tdlib::types::QuickReplyShortcut;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct PremiumState {
        /// Shortcuts by id, from `updateQuickReplyShortcut`.
        pub(super) shortcuts: RefCell<HashMap<i32, QuickReplyShortcut>>,
        /// The order announced by `updateQuickReplyShortcuts`.
        pub(super) shortcut_order: RefCell<Vec<i32>>,
        /// Messages of the shortcuts whose list was loaded.
        pub(super) shortcut_messages: RefCell<HashMap<i32, Vec<QuickReplyMessage>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PremiumState {
        const NAME: &'static str = "PremiumState";
        type Type = super::PremiumState;
    }

    impl ObjectImpl for PremiumState {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // The list of shortcuts, or one of them, changed.
                    Signal::builder("quick-replies-changed").build(),
                    // The messages of a shortcut changed.
                    Signal::builder("quick-reply-messages-changed")
                        .param_types([i32::static_type()])
                        .build(),
                ]
            })
        }
    }
}

glib::wrapper! {
    pub(crate) struct PremiumState(ObjectSubclass<imp::PremiumState>);
}

impl Default for PremiumState {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl PremiumState {
    /// The quick reply shortcuts in server order.
    pub(crate) fn quick_reply_shortcuts(&self) -> Vec<QuickReplyShortcut> {
        let imp = self.imp();
        ordered_shortcuts(&imp.shortcuts.borrow(), &imp.shortcut_order.borrow())
    }

    /// The loaded messages of a shortcut (empty until
    /// `loadQuickReplyShortcutMessages` answered through an update).
    pub(crate) fn quick_reply_messages(&self, shortcut_id: i32) -> Vec<QuickReplyMessage> {
        self.imp()
            .shortcut_messages
            .borrow()
            .get(&shortcut_id)
            .cloned()
            .unwrap_or_default()
    }

    /// `updateQuickReplyShortcut`: a shortcut was added or changed.
    pub(crate) fn apply_shortcut(&self, shortcut: QuickReplyShortcut) {
        self.imp()
            .shortcuts
            .borrow_mut()
            .insert(shortcut.id, shortcut);
        self.emit_by_name::<()>("quick-replies-changed", &[]);
    }

    /// `updateQuickReplyShortcutDeleted`.
    pub(crate) fn remove_shortcut(&self, shortcut_id: i32) {
        let imp = self.imp();
        imp.shortcuts.borrow_mut().remove(&shortcut_id);
        imp.shortcut_order
            .borrow_mut()
            .retain(|id| *id != shortcut_id);
        imp.shortcut_messages.borrow_mut().remove(&shortcut_id);
        self.emit_by_name::<()>("quick-replies-changed", &[]);
    }

    /// `updateQuickReplyShortcuts`: the new order of all shortcuts.
    pub(crate) fn set_shortcut_order(&self, shortcut_ids: Vec<i32>) {
        self.imp().shortcut_order.replace(shortcut_ids);
        self.emit_by_name::<()>("quick-replies-changed", &[]);
    }

    /// `updateQuickReplyShortcutMessages`: the full message list of a shortcut.
    pub(crate) fn set_shortcut_messages(&self, shortcut_id: i32, messages: Vec<QuickReplyMessage>) {
        self.imp()
            .shortcut_messages
            .borrow_mut()
            .insert(shortcut_id, messages);
        self.emit_by_name::<()>("quick-reply-messages-changed", &[&shortcut_id]);
    }

    pub(crate) fn connect_quick_replies_changed<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("quick-replies-changed", false, move |values| {
            f(&values[0].get::<Self>().unwrap());
            None
        })
    }

    pub(crate) fn connect_quick_reply_messages_changed<F: Fn(&Self, i32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("quick-reply-messages-changed", false, move |values| {
            f(
                &values[0].get::<Self>().unwrap(),
                values[1].get::<i32>().unwrap(),
            );
            None
        })
    }
}

/// The shortcuts in the announced order. Shortcuts the order does not mention
/// yet (their `updateQuickReplyShortcut` came first) follow, by id; ids
/// without data are skipped.
pub(crate) fn ordered_shortcuts(
    shortcuts: &HashMap<i32, QuickReplyShortcut>,
    order: &[i32],
) -> Vec<QuickReplyShortcut> {
    let mut result: Vec<QuickReplyShortcut> = order
        .iter()
        .filter_map(|id| shortcuts.get(id).cloned())
        .collect();
    let mut rest: Vec<&QuickReplyShortcut> = shortcuts
        .values()
        .filter(|shortcut| !order.contains(&shortcut.id))
        .collect();
    rest.sort_by_key(|shortcut| shortcut.id);
    result.extend(rest.into_iter().cloned());
    result
}

/// Whether a TDLib error says the feature needs Telegram Premium / Business.
pub(crate) fn is_premium_required(error: &tdlib::types::Error) -> bool {
    let message = error.message.to_ascii_uppercase();
    message.contains("PREMIUM_ACCOUNT_REQUIRED")
        || message.contains("PREMIUM_REQUIRED")
        || message.contains("BUSINESS_REQUIRED")
        || message.contains("PREMIUM SUBSCRIPTION IS REQUIRED")
        || message.contains("NEED_PREMIUM")
}

/// Title and one-line description of a Premium feature.
pub(crate) fn premium_feature_text(feature: &PremiumFeature) -> (String, String) {
    use PremiumFeature::*;
    let (title, description) = match feature {
        IncreasedLimits => (
            gettext("Doubled Limits"),
            gettext("More channels, folders, pinned chats and public links."),
        ),
        IncreasedUploadFileSize => (
            gettext("4 GB Uploads"),
            gettext("Send files up to 4 GB each."),
        ),
        ImprovedDownloadSpeed => (
            gettext("Faster Downloads"),
            gettext("No more limits on the speed media and documents download with."),
        ),
        VoiceRecognition => (
            gettext("Voice-to-Text"),
            gettext("Read the transcript of any voice or video message."),
        ),
        DisabledAds => (
            gettext("No Ads"),
            gettext("No sponsored messages in public channels."),
        ),
        UniqueReactions => (
            gettext("More Reactions"),
            gettext("React with any emoji, several reactions per message."),
        ),
        UniqueStickers => (
            gettext("Premium Stickers"),
            gettext("Exclusive stickers with full-screen effects."),
        ),
        CustomEmoji => (
            gettext("Animated Emoji"),
            gettext("Use emoji from any pack in messages and captions."),
        ),
        AdvancedChatManagement => (
            gettext("Advanced Chat Management"),
            gettext(
                "Choose the default folder, auto-archive and hide new chats from non-contacts.",
            ),
        ),
        ProfileBadge => (
            gettext("Profile Badge"),
            gettext("A badge next to your name shows that you support Telegram."),
        ),
        EmojiStatus => (
            gettext("Emoji Status"),
            gettext("Show an emoji next to your name to tell what you are up to."),
        ),
        AnimatedProfilePhoto => (
            gettext("Animated Profile Photos"),
            gettext("Video avatars play in chats and the chat list."),
        ),
        ForumTopicIcon => (
            gettext("Topic Icons"),
            gettext("Use any custom emoji as the icon of a forum topic."),
        ),
        AppIcons => (
            gettext("App Icons"),
            gettext("Additional application icons in the official apps."),
        ),
        RealTimeChatTranslation => (
            gettext("Real-Time Translation"),
            gettext("Translate whole chats and channels as you read."),
        ),
        UpgradedStories => (
            gettext("Upgraded Stories"),
            gettext("Priority order, stealth mode, permanent view history and more."),
        ),
        ChatBoost => (
            gettext("Chat Boosts"),
            gettext("Boost channels and groups to unlock features for them."),
        ),
        AccentColor => (
            gettext("Name and Profile Colors"),
            gettext("Choose a color and an icon for your replies and your profile."),
        ),
        BackgroundForBoth => (
            gettext("Wallpapers for Both Sides"),
            gettext("Set a chat wallpaper for you and the person you talk to."),
        ),
        SavedMessagesTags => (
            gettext("Tags for Saved Messages"),
            gettext("Organize Saved Messages with tags and find them faster."),
        ),
        MessagePrivacy => (
            gettext("Message Privacy"),
            gettext("Restrict who can start a chat with you."),
        ),
        LastSeenTimes => (
            gettext("Last Seen Times"),
            gettext("See last seen and read times even when you hide yours."),
        ),
        Business => (
            gettext("Telegram Business"),
            gettext("Opening hours, location, quick replies, greeting and away messages."),
        ),
        MessageEffects => (
            gettext("Message Effects"),
            gettext("Add animated effects to the messages you send."),
        ),
        Checklists => (
            gettext("Checklists"),
            gettext("Plan and track tasks together in any chat."),
        ),
        PaidMessages => (
            gettext("Paid Messages"),
            gettext("Charge Stars for messages from people you do not know."),
        ),
        ProtectPrivateChatContent => (
            gettext("Content Protection"),
            gettext("Disable forwarding and saving in your private chats."),
        ),
        TextComposition => (
            gettext("AI Text Composition"),
            gettext("Rewrite, fix and restyle your messages with AI."),
        ),
        RichMessages => (
            gettext("Rich Messages"),
            gettext("Send messages with headings, tables and other rich formatting."),
        ),
    };
    (title, description)
}

/// The limit types of the standard limits table, in the order the official
/// apps list them.
pub(crate) fn standard_limit_types() -> Vec<PremiumLimitType> {
    use PremiumLimitType::*;
    vec![
        SupergroupCount,
        PinnedChatCount,
        CreatedPublicChatCount,
        SavedAnimationCount,
        FavoriteStickerCount,
        BioLength,
        CaptionLength,
        ChatFolderCount,
        ChatFolderChosenChatCount,
        ShareableChatFolderCount,
        ChatFolderInviteLinkCount,
        PinnedArchivedChatCount,
        PinnedSavedMessagesTopicCount,
        MessageTextLength,
        ActiveStoryCount,
        WeeklyPostedStoryCount,
        MonthlyPostedStoryCount,
        StoryCaptionLength,
        StorySuggestedReactionAreaCount,
        SimilarChatCount,
        OwnedBotCount,
        CustomTextCompositionStyleCount,
    ]
}

/// Title of a Premium limit.
pub(crate) fn premium_limit_title(limit_type: &PremiumLimitType) -> String {
    use PremiumLimitType::*;
    match limit_type {
        SupergroupCount => gettext("Groups and Channels"),
        PinnedChatCount => gettext("Pinned Chats"),
        CreatedPublicChatCount => gettext("Public Links"),
        SavedAnimationCount => gettext("Saved GIFs"),
        FavoriteStickerCount => gettext("Favorite Stickers"),
        ChatFolderCount => gettext("Folders"),
        ChatFolderChosenChatCount => gettext("Chats per Folder"),
        PinnedArchivedChatCount => gettext("Pinned Chats in Archive"),
        PinnedSavedMessagesTopicCount => gettext("Pinned Saved Chats"),
        MessageTextLength => gettext("Message Length"),
        CaptionLength => gettext("Caption Length"),
        BioLength => gettext("Bio Length"),
        ChatFolderInviteLinkCount => gettext("Invite Links per Folder"),
        ShareableChatFolderCount => gettext("Shared Folders"),
        ActiveStoryCount => gettext("Active Stories"),
        WeeklyPostedStoryCount => gettext("Stories per Week"),
        MonthlyPostedStoryCount => gettext("Stories per Month"),
        StoryCaptionLength => gettext("Story Caption Length"),
        StorySuggestedReactionAreaCount => gettext("Reaction Areas on a Story"),
        SimilarChatCount => gettext("Similar Channels"),
        OwnedBotCount => gettext("Owned Bots"),
        CustomTextCompositionStyleCount => gettext("Custom Writing Styles"),
    }
}

/// One line of the limits table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LimitRow {
    pub(crate) title: String,
    pub(crate) default_value: i32,
    pub(crate) premium_value: i32,
}

/// The limits table: one row per limit TDLib returned, in the given order.
/// Limits Premium does not raise are left out, as there is nothing to show.
pub(crate) fn limit_table(limits: &[tdlib::types::PremiumLimit]) -> Vec<LimitRow> {
    limits
        .iter()
        .filter(|limit| limit.premium_value > limit.default_value)
        .map(|limit| LimitRow {
            title: premium_limit_title(&limit.r#type),
            default_value: limit.default_value,
            premium_value: limit.premium_value,
        })
        .collect()
}

/// "×2", "×2.5": how much larger the Premium value is.
pub(crate) fn limit_multiplier_text(default_value: i32, premium_value: i32) -> String {
    if default_value <= 0 {
        return String::new();
    }
    let tenths = (premium_value as i64 * 10) / default_value as i64;
    if tenths % 10 == 0 {
        format!("×{}", tenths / 10)
    } else {
        format!("×{}.{}", tenths / 10, tenths % 10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(id: i32, name: &str) -> QuickReplyShortcut {
        QuickReplyShortcut {
            id,
            name: name.to_owned(),
            first_message: QuickReplyMessage {
                id: 0,
                sending_state: None,
                can_be_edited: false,
                reply_to_message_id: 0,
                via_bot_user_id: 0,
                media_album_id: 0,
                content: tdlib::enums::MessageContent::MessageExpiredPhoto,
                reply_markup: None,
            },
            message_count: 1,
        }
    }

    fn limit(
        r#type: PremiumLimitType,
        default_value: i32,
        premium_value: i32,
    ) -> tdlib::types::PremiumLimit {
        tdlib::types::PremiumLimit {
            r#type,
            default_value,
            premium_value,
        }
    }

    #[test]
    fn shortcuts_follow_the_announced_order() {
        let mut map = HashMap::new();
        for (id, name) in [(1, "a"), (2, "b"), (3, "c")] {
            map.insert(id, shortcut(id, name));
        }
        let names = |order: &[i32]| -> Vec<String> {
            ordered_shortcuts(&map, order)
                .into_iter()
                .map(|shortcut| shortcut.name)
                .collect()
        };
        assert_eq!(names(&[3, 1, 2]), ["c", "a", "b"]);
        // Unknown ids are skipped; unannounced shortcuts follow by id.
        assert_eq!(names(&[9, 2]), ["b", "a", "c"]);
        assert_eq!(names(&[]), ["a", "b", "c"]);
    }

    #[test]
    fn limit_table_keeps_order_and_drops_equal_limits() {
        let table = limit_table(&[
            limit(PremiumLimitType::ChatFolderCount, 10, 30),
            limit(PremiumLimitType::OwnedBotCount, 20, 20),
            limit(PremiumLimitType::BioLength, 70, 140),
        ]);
        assert_eq!(
            table,
            [
                LimitRow {
                    title: "Folders".into(),
                    default_value: 10,
                    premium_value: 30
                },
                LimitRow {
                    title: "Bio Length".into(),
                    default_value: 70,
                    premium_value: 140
                },
            ]
        );
    }

    #[test]
    fn every_standard_limit_has_a_distinct_title() {
        let titles: Vec<String> = standard_limit_types()
            .iter()
            .map(premium_limit_title)
            .collect();
        assert_eq!(titles.len(), 22);
        for (index, title) in titles.iter().enumerate() {
            assert!(!titles[..index].contains(title), "duplicate title {title}");
        }
    }

    #[test]
    fn multipliers() {
        assert_eq!(limit_multiplier_text(500, 1000), "×2");
        assert_eq!(limit_multiplier_text(10, 30), "×3");
        assert_eq!(limit_multiplier_text(4, 10), "×2.5");
        assert_eq!(limit_multiplier_text(0, 10), "");
    }

    #[test]
    fn premium_errors_are_recognised() {
        let error = |message: &str| tdlib::types::Error {
            code: 400,
            message: message.to_owned(),
        };
        assert!(is_premium_required(&error("PREMIUM_ACCOUNT_REQUIRED")));
        assert!(is_premium_required(&error(
            "Premium subscription is required"
        )));
        assert!(!is_premium_required(&error("CHAT_ADMIN_REQUIRED")));
    }
}
