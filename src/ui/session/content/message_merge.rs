//! Whether two neighbouring messages read as one same-author run.
//!
//! A port of the iOS client's `chatMessageMerge(upper:lower:)`
//! (`ChatMessageItemCommon/Sources/ChatMessageMergeFingerprint.swift`): each
//! message is projected to a [`MergeFingerprint`] and the decision is taken
//! pairwise from the two projections, so it stays a pure function.
//!
//! Not ported, because the model does not carry the data: the anonymous-admin
//! signature comparison, paid-star messages, imported-forward dates and the
//! ephemeral/welcome namespaces. Messages of different chats never meet in one
//! history here, so the same-chat check is gone too.

use crate::model;

/// How long two messages of one author may be apart and still merge (iOS: 10 minutes,
/// strictly less).
pub(crate) const MERGE_INTERVAL: i32 = 10 * 60;

/// The result of the pairwise decision, ordered so that `min` picks the weaker merge
/// (the iOS raw values).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Merge {
    /// Separate runs.
    None,
    /// One run (one avatar, one name), but the content does not join shapes: stickers.
    Semantic,
    /// One run.
    Full,
}

/// Who a message is visually attributed to. A forward shown under its origin
/// (Saved Messages, the Replies chat) never merges with a plain message of the
/// same peer, which is what iOS gets from comparing `sourceAuthorInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Author {
    SenderUser(i64),
    SenderChat(i64),
    ForwardUser(i64),
    ForwardChat(i64),
    ForwardName(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MergeFingerprint {
    pub(crate) author: Author,
    pub(crate) incoming: bool,
    pub(crate) timestamp: i32,
    /// The weakest merge the message's content allows (iOS `mediaMergeableStyle`).
    pub(crate) content: Merge,
    pub(crate) has_inline_keyboard: bool,
    /// Sent on behalf of the group itself (an anonymous admin).
    pub(crate) sent_as_group: bool,
}

/// Whether `upper` merges with the message right below it, `lower`.
pub(crate) fn chat_message_merge(upper: &MergeFingerprint, lower: &MergeFingerprint) -> Merge {
    let same_author = upper.author == lower.author && upper.incoming == lower.incoming;
    let close =
        (i64::from(upper.timestamp) - i64::from(lower.timestamp)).abs() < i64::from(MERGE_INTERVAL);
    if !(same_author && close) {
        return Merge::None;
    }

    // Our own messages posted as the group stay apart (read from the upper one only).
    if upper.sent_as_group && !upper.incoming {
        return Merge::None;
    }

    // An inline keyboard hangs under the upper message: nothing joins it from below.
    let upper_content = if upper.has_inline_keyboard {
        Merge::None
    } else {
        upper.content
    };
    upper_content.min(lower.content)
}

impl MergeFingerprint {
    /// `is_service` is the caller's rule for messages shown as centred event lines.
    pub(crate) fn new(message: &model::Message, is_service: bool) -> Self {
        use tdlib::enums::MessageContent;

        let author = match message.attributed_forward_origin() {
            Some(model::MessageForwardOrigin::User(user)) => Author::ForwardUser(user.id()),
            Some(
                model::MessageForwardOrigin::Chat { chat, .. }
                | model::MessageForwardOrigin::Channel { chat, .. },
            ) => Author::ForwardChat(chat.id()),
            Some(
                model::MessageForwardOrigin::HiddenUser { sender_name }
                | model::MessageForwardOrigin::MessageImport { sender_name },
            ) => Author::ForwardName(sender_name),
            None => match message.sender() {
                model::MessageSender::User(user) => Author::SenderUser(user.id()),
                model::MessageSender::Chat(chat) => Author::SenderChat(chat.id()),
            },
        };

        let chat = message.chat_();
        let is_group = match chat.chat_type() {
            model::ChatType::BasicGroup(_) => true,
            model::ChatType::Supergroup(supergroup) => !supergroup.is_channel(),
            _ => false,
        };
        let sent_as_group = is_group && author == Author::SenderChat(chat.id());

        let content = if is_service {
            Merge::None
        } else {
            match message.content().0 {
                MessageContent::MessageSticker(_) => Merge::Semantic,
                MessageContent::MessageVideoNote(_) => Merge::None,
                MessageContent::MessageStory(data) if data.via_mention => Merge::None,
                _ => Merge::Full,
            }
        };

        let has_inline_keyboard = matches!(
            message.reply_markup(),
            Some(model::BoxedReplyMarkup(tdlib::enums::ReplyMarkup::InlineKeyboard(keyboard)))
                if !keyboard.rows.is_empty()
        );

        Self {
            author,
            incoming: !message.is_outgoing(),
            timestamp: message.date(),
            content,
            has_inline_keyboard,
            sent_as_group,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(author: i64, timestamp: i32) -> MergeFingerprint {
        MergeFingerprint {
            author: Author::SenderUser(author),
            incoming: true,
            timestamp,
            content: Merge::Full,
            has_inline_keyboard: false,
            sent_as_group: false,
        }
    }

    #[test]
    fn same_author_close_in_time_merges() {
        assert_eq!(
            chat_message_merge(&message(1, 100), &message(1, 160)),
            Merge::Full
        );
    }

    #[test]
    fn different_authors_do_not_merge() {
        assert_eq!(
            chat_message_merge(&message(1, 100), &message(2, 101)),
            Merge::None
        );
    }

    #[test]
    fn same_id_user_and_chat_are_different_authors() {
        let mut lower = message(1, 101);
        lower.author = Author::SenderChat(1);
        assert_eq!(chat_message_merge(&message(1, 100), &lower), Merge::None);
    }

    #[test]
    fn incoming_and_outgoing_do_not_merge() {
        let mut lower = message(1, 101);
        lower.incoming = false;
        assert_eq!(chat_message_merge(&message(1, 100), &lower), Merge::None);
    }

    #[test]
    fn threshold_is_ten_minutes_exclusive() {
        assert_eq!(
            chat_message_merge(&message(1, 0), &message(1, 599)),
            Merge::Full
        );
        assert_eq!(
            chat_message_merge(&message(1, 0), &message(1, 600)),
            Merge::None
        );
        // The order of the timestamps does not matter (edits, scheduled sends).
        assert_eq!(
            chat_message_merge(&message(1, 599), &message(1, 0)),
            Merge::Full
        );
    }

    #[test]
    fn extreme_timestamps_do_not_overflow() {
        assert_eq!(
            chat_message_merge(&message(1, i32::MIN), &message(1, i32::MAX)),
            Merge::None
        );
    }

    #[test]
    fn service_message_breaks_the_run_on_either_side() {
        let mut service = message(1, 101);
        service.content = Merge::None;
        assert_eq!(chat_message_merge(&message(1, 100), &service), Merge::None);
        assert_eq!(chat_message_merge(&service, &message(1, 102)), Merge::None);
    }

    #[test]
    fn sticker_merges_only_semantically() {
        let mut sticker = message(1, 101);
        sticker.content = Merge::Semantic;
        assert_eq!(
            chat_message_merge(&message(1, 100), &sticker),
            Merge::Semantic
        );
        assert_eq!(
            chat_message_merge(&sticker, &message(1, 102)),
            Merge::Semantic
        );
    }

    #[test]
    fn inline_keyboard_blocks_the_message_below_only() {
        let mut with_keyboard = message(1, 100);
        with_keyboard.has_inline_keyboard = true;
        assert_eq!(
            chat_message_merge(&with_keyboard, &message(1, 101)),
            Merge::None
        );
        assert_eq!(
            chat_message_merge(&message(1, 99), &with_keyboard),
            Merge::Full
        );
    }

    #[test]
    fn forward_attribution_separates_from_plain_messages() {
        let mut forwarded = message(1, 101);
        forwarded.author = Author::ForwardUser(1);
        assert_eq!(
            chat_message_merge(&message(1, 100), &forwarded),
            Merge::None
        );

        let mut other_forward = message(1, 102);
        other_forward.author = Author::ForwardName("Ann".into());
        assert_eq!(chat_message_merge(&forwarded, &other_forward), Merge::None);
        assert_eq!(
            chat_message_merge(&other_forward, &other_forward.clone()),
            Merge::Full
        );
    }

    #[test]
    fn own_messages_as_the_group_stay_apart() {
        let mut upper = message(1, 100);
        upper.author = Author::SenderChat(7);
        upper.sent_as_group = true;
        upper.incoming = false;
        let mut lower = upper.clone();
        lower.timestamp = 101;
        assert_eq!(chat_message_merge(&upper, &lower), Merge::None);

        // Somebody else's anonymous posts do merge.
        upper.incoming = true;
        lower.incoming = true;
        assert_eq!(chat_message_merge(&upper, &lower), Merge::Full);
    }
}
