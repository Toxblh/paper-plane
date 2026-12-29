//! Helpers shared by the media viewer, the message context menu and the media
//! rows: exporting, copying and revealing a message's media file.

pub(crate) mod actions;
pub(crate) mod mosaic_box;
pub(crate) mod zoom_picture;

use crate::model;
use crate::model::auto_download::ChatKind;
use crate::model::auto_download::MediaKind;
use crate::model::auto_download::NetworkKind;

/// The auto-download chat kind of a message, from where it is and who sent
/// it. As in the Android client, a contact's message in a group follows the
/// rules for contacts.
fn auto_download_chat_kind(
    is_channel: bool,
    is_group: bool,
    peer_is_contact: bool,
    sender_is_contact: bool,
) -> ChatKind {
    if is_channel {
        ChatKind::Channel
    } else if is_group {
        if sender_is_contact {
            ChatKind::Contact
        } else {
            ChatKind::Group
        }
    } else if peer_is_contact {
        ChatKind::Contact
    } else {
        ChatKind::PrivateChat
    }
}

/// Whether a media row may fetch a `size`-byte file of `message` without the
/// user asking (the auto-download settings). The user's own messages are
/// never held back: their files are local already.
pub(crate) fn may_auto_download(message: &model::Message, kind: MediaKind, size: i64) -> bool {
    if message.is_outgoing() {
        return true;
    }
    let sender_is_contact = message
        .sender()
        .as_user()
        .is_some_and(|user| user.is_contact());
    let chat_kind = match message.chat_().chat_type() {
        model::ChatType::Private(user) => {
            auto_download_chat_kind(false, false, user.is_contact(), sender_is_contact)
        }
        model::ChatType::Secret(secret) => auto_download_chat_kind(
            false,
            false,
            secret.user().is_some_and(|user| user.is_contact()),
            sender_is_contact,
        ),
        model::ChatType::BasicGroup(_) => {
            auto_download_chat_kind(false, true, false, sender_is_contact)
        }
        model::ChatType::Supergroup(group) => {
            auto_download_chat_kind(group.is_channel(), true, false, sender_is_contact)
        }
    };
    model::auto_download::should_auto_download(kind, chat_kind, size, NetworkKind::current())
}

/// The size to judge a file by: its real size, or TDLib's estimate while
/// that is unknown.
pub(crate) fn file_size(file: &tdlib::types::File) -> i64 {
    if file.size > 0 {
        file.size
    } else {
        file.expected_size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_kind_follows_the_chat_and_the_sender() {
        assert_eq!(
            auto_download_chat_kind(true, true, false, true),
            ChatKind::Channel
        );
        assert_eq!(
            auto_download_chat_kind(false, true, false, false),
            ChatKind::Group
        );
        assert_eq!(
            auto_download_chat_kind(false, true, false, true),
            ChatKind::Contact
        );
        assert_eq!(
            auto_download_chat_kind(false, false, true, true),
            ChatKind::Contact
        );
        assert_eq!(
            auto_download_chat_kind(false, false, false, false),
            ChatKind::PrivateChat
        );
    }
}
