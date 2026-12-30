//! Chats that differ only in what the account is in them, for the menus:
//! a group as a plain member, a channel as its owner and a channel as an
//! admin. (Weekend Hikers is a group as an admin, Demo News a channel as a
//! subscriber, Book Club a basic group as a member.) Also the answer to
//! `getMessageProperties`, derived from the role as the server would.

use super::*;

pub(super) const MEMBER_GROUP_SUPERGROUP: i64 = 104;
pub(super) const MEMBER_GROUP_CHAT: i64 = -1_000_000_000_104;
pub(super) const OWNED_CHANNEL_SUPERGROUP: i64 = 105;
pub(super) const OWNED_CHANNEL_CHAT: i64 = -1_000_000_000_105;
pub(super) const ADMIN_CHANNEL_SUPERGROUP: i64 = 106;
pub(super) const ADMIN_CHANNEL_CHAT: i64 = -1_000_000_000_106;
/// A bot nothing was written to yet: its chat shows "Start".
pub(super) const FRESH_BOT: i64 = 17;

/// What the account may do in a chat, as far as messages go.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Standing {
    Owner,
    /// With every right the fixtures give an admin.
    Admin,
    Member,
    /// Left, banned or never joined.
    Outside,
}

impl World {
    pub(super) fn populate_roles(&mut self) {
        let channel_admin = obj(
            "chatMemberStatusAdministrator",
            j!({
                "can_be_edited": false,
                "rights": obj("chatAdministratorRights", j!({
                    "can_manage_chat": true, "can_post_messages": true, "can_edit_messages": true,
                    "can_delete_messages": true, "can_invite_users": true,
                })),
            }),
        );
        for (id, chat_id, title, username, is_channel, members, status, order) in [
            (
                MEMBER_GROUP_SUPERGROUP,
                MEMBER_GROUP_CHAT,
                "Climbing Club",
                "demo_climbing",
                false,
                1204,
                obj("chatMemberStatusMember", j!({})),
                2_300,
            ),
            (
                OWNED_CHANNEL_SUPERGROUP,
                OWNED_CHANNEL_CHAT,
                "Trail Diary",
                "demo_trail_diary",
                true,
                87,
                obj("chatMemberStatusCreator", j!({ "is_member": true })),
                2_200,
            ),
            (
                ADMIN_CHANNEL_SUPERGROUP,
                ADMIN_CHANNEL_CHAT,
                "Hut Wardens",
                "demo_hut_wardens",
                true,
                640,
                channel_admin,
                2_100,
            ),
        ] {
            self.supergroups.insert(
                id,
                types::Supergroup {
                    id,
                    date: NOW - 86400 * 90,
                    status: typed(status),
                    member_count: members,
                    is_channel,
                    usernames: Some(types::Usernames {
                        active_usernames: vec![username.to_owned()],
                        ..zero()
                    }),
                    ..zero()
                },
            );
            self.add_chat(
                chat_id,
                title,
                enums::ChatType::Supergroup(types::ChatTypeSupergroup {
                    supergroup_id: id,
                    is_channel,
                }),
                order,
                false,
            );
        }

        // Members of a basic group pin by default.
        if let Some(chat) = self.chats.get_mut(&BASIC_GROUP_CHAT) {
            chat.permissions.can_pin_messages = true;
        }
        self.populate_outbox();

        self.add_user(FRESH_BOT, "Quiz Bot", "", "demo_quiz_bot", false);
        if let Some(user) = self.users.get_mut(&FRESH_BOT) {
            user.r#type = enums::UserType::Bot(zero());
            user.phone_number = String::new();
            user.is_contact = false;
            user.is_mutual_contact = false;
        }
        self.add_chat(
            FRESH_BOT,
            "Quiz Bot",
            enums::ChatType::Private(types::ChatTypePrivate { user_id: FRESH_BOT }),
            2_050,
            false,
        );

        self.text(MEMBER_GROUP_CHAT, GRACE, 60 * 9, "Wall is open late on Thursday this week.");
        self.text(MEMBER_GROUP_CHAT, FARID, 60 * 8, "Anyone has a spare belay device?");
        self.text(MEMBER_GROUP_CHAT, ME, 60 * 7, "I have one, will bring it.");
        self.text(MEMBER_GROUP_CHAT, GRACE, 60 * 6, "Reminder: helmets are not optional on the outdoor day.");

        for (chat_id, posts) in [
            (
                OWNED_CHANNEL_CHAT,
                [
                    "Day 1. Valley to the first hut, 14 km, rain from noon.",
                    "Day 2. Over the saddle in fog; the cairns are closer together than the map says.",
                    "Day 3. Rest day. Dried everything.",
                ],
            ),
            (
                ADMIN_CHANNEL_CHAT,
                [
                    "Upper hut: water is off until the pipe is replaced.",
                    "Lower hut: firewood delivered, please stack it under the roof.",
                    "Rota for August is pinned in the wardens' group.",
                ],
            ),
        ] {
            for (index, text) in posts.into_iter().enumerate() {
                let m = self.post(
                    chat_id,
                    chat_sender(chat_id),
                    60 * (30 - 10 * index as i32),
                    enums::MessageContent::MessageText(types::MessageText {
                        text: plain(text),
                        ..zero()
                    }),
                );
                m.is_channel_post = true;
                // The owner's channel: the posts are the account's own.
                m.is_outgoing = chat_id == OWNED_CHANNEL_CHAT;
                m.interaction_info = Some(types::MessageInteractionInfo {
                    view_count: 40 + 13 * index as i32,
                    ..zero()
                });
            }
        }
    }

    /// A message TDLib gave up on and one still in the outbox, at the end of
    /// the chat with Chen: the two states with a menu of their own.
    pub(super) fn populate_outbox(&mut self) {
        let failed = self.text(CHEN, ME, 3, "This one did not go through");
        failed.sending_state = Some(enums::MessageSendingState::Failed(types::MessageSendingStateFailed {
            error: types::Error {
                code: 400,
                message: "Demo: the message was not sent".into(),
            },
            can_retry: true,
            ..zero()
        }));
        let pending = self.text(CHEN, ME, 1, "Still on its way…");
        pending.sending_state = Some(enums::MessageSendingState::Pending(zero()));
    }

    /// The account's standing in `chat_id`; `None` for a private or secret
    /// chat, where there is no such thing.
    pub(super) fn standing(&self, chat_id: i64) -> Option<Standing> {
        let chat = self.chats.get(&chat_id)?;
        let status = match &chat.r#type {
            enums::ChatType::Supergroup(kind) => self.supergroups.get(&kind.supergroup_id)?.status.clone(),
            enums::ChatType::BasicGroup(_) => enums::ChatMemberStatus::Member(zero()),
            _ => return None,
        };
        Some(match status {
            enums::ChatMemberStatus::Creator(_) => Standing::Owner,
            enums::ChatMemberStatus::Administrator(_) => Standing::Admin,
            enums::ChatMemberStatus::Member(_) | enums::ChatMemberStatus::Restricted(_) => Standing::Member,
            enums::ChatMemberStatus::Left | enums::ChatMemberStatus::Banned(_) => Standing::Outside,
        })
    }

    /// `messageProperties` of a message, by the rules of the server: what a
    /// role may pin, edit and delete, where a reply or a forward is possible.
    pub(super) fn message_properties(&self, chat_id: i64, message: &types::Message) -> Value {
        let chat = self.chats.get(&chat_id);
        let standing = self.standing(chat_id);
        let is_channel = matches!(
            chat.map(|chat| &chat.r#type),
            Some(enums::ChatType::Supergroup(kind)) if kind.is_channel
        );
        let is_supergroup = !is_channel
            && matches!(chat.map(|chat| &chat.r#type), Some(enums::ChatType::Supergroup(_)));
        let is_basic_group = matches!(chat.map(|chat| &chat.r#type), Some(enums::ChatType::BasicGroup(_)));
        let is_secret = matches!(chat.map(|chat| &chat.r#type), Some(enums::ChatType::Secret(_)));
        let is_private = matches!(chat.map(|chat| &chat.r#type), Some(enums::ChatType::Private(_)));
        let is_staff = matches!(standing, Some(Standing::Owner | Standing::Admin));
        let permissions = chat.map(|chat| chat.permissions.clone()).unwrap_or_else(zero);
        let protected = chat.is_some_and(|chat| chat.has_protected_content) || !message.can_be_saved;

        let outgoing = message.is_outgoing;
        let scheduled = message.scheduling_state.is_some();
        let pending = message.sending_state.is_some();
        let on_server = !scheduled && !pending;
        let service = !matches!(
            message.content,
            enums::MessageContent::MessageText(_)
                | enums::MessageContent::MessagePhoto(_)
                | enums::MessageContent::MessageVideo(_)
                | enums::MessageContent::MessageAnimation(_)
                | enums::MessageContent::MessageAudio(_)
                | enums::MessageContent::MessageDocument(_)
                | enums::MessageContent::MessageVoiceNote(_)
                | enums::MessageContent::MessageVideoNote(_)
                | enums::MessageContent::MessageSticker(_)
                | enums::MessageContent::MessagePoll(_)
                | enums::MessageContent::MessageLocation(_)
                | enums::MessageContent::MessageVenue(_)
                | enums::MessageContent::MessageContact(_)
                | enums::MessageContent::MessageChecklist(_)
                | enums::MessageContent::MessageDice(_)
                | enums::MessageContent::MessageInvoice(_)
                | enums::MessageContent::MessageAnimatedEmoji(_)
        );
        let forwardable_content = !service
            || matches!(message.content, enums::MessageContent::MessageGame(_));
        let has_text = matches!(message.content, enums::MessageContent::MessageText(_));
        let editable_content = has_text
            || matches!(
                message.content,
                enums::MessageContent::MessagePhoto(_)
                    | enums::MessageContent::MessageVideo(_)
                    | enums::MessageContent::MessageAnimation(_)
                    | enums::MessageContent::MessageAudio(_)
                    | enums::MessageContent::MessageDocument(_)
                    | enums::MessageContent::MessagePoll(_)
            );
        let checklist = matches!(message.content, enums::MessageContent::MessageChecklist(_));
        let has_thread = message
            .interaction_info
            .as_ref()
            .is_some_and(|info| info.reply_info.is_some());

        // Who may write here.
        let can_write = match standing {
            None => !self.blocked.contains(&chat_id),
            Some(Standing::Owner | Standing::Admin) => true,
            Some(Standing::Member) => !is_channel && permissions.can_send_basic_messages,
            Some(Standing::Outside) => false,
        };
        let can_pin = match standing {
            // Both sides of a private chat pin; nobody does in a secret one.
            None => is_private,
            Some(Standing::Owner | Standing::Admin) => true,
            Some(Standing::Member) => !is_channel && permissions.can_pin_messages,
            Some(Standing::Outside) => false,
        };
        // Supergroups and channels keep one copy of a message: it is deleted
        // for everybody or not at all.
        let one_copy = is_supergroup || is_channel;
        let can_delete_for_all = if pending || scheduled {
            true
        } else if one_copy {
            is_staff || (outgoing && !is_channel)
        } else if is_basic_group {
            outgoing
        } else {
            // Private and secret chats: either side, for both.
            chat_id != ME
        };
        let can_delete_for_self = !one_copy && !is_secret && !pending;
        let can_edit = on_server
            && editable_content
            && !is_secret
            && message.forward_info.is_none()
            && (outgoing || (is_channel && is_staff));
        let can_report = on_server
            && !outgoing
            && !is_secret
            && match standing {
                Some(Standing::Member | Standing::Outside) => true,
                Some(_) => false,
                None => chat_id == BOT,
            };

        obj(
            "messageProperties",
            j!({
                "can_be_copied": !protected && forwardable_content,
                "can_be_deleted_only_for_self": can_delete_for_self,
                "can_be_deleted_for_all_users": can_delete_for_all,
                "can_be_edited": can_edit,
                "can_be_forwarded": on_server && !is_secret && !protected && forwardable_content,
                "can_be_pinned": on_server && !service && can_pin,
                "can_be_replied": on_server && can_write,
                "can_be_replied_in_another_chat": on_server && !is_secret && !protected && !service
                    && (is_channel || is_supergroup),
                "can_be_saved": !protected,
                "can_edit_scheduling_state": scheduled,
                "can_get_link": on_server && (is_supergroup || is_channel),
                "can_get_message_thread": on_server && has_thread,
                "can_get_read_date": on_server && outgoing && is_private && chat_id != ME && chat_id != BOT,
                "can_get_viewers": on_server && outgoing && (is_basic_group || is_supergroup),
                "can_report_chat": can_report,
                "can_add_tasks": checklist,
                "can_mark_tasks_as_done": checklist,
            }),
        )
    }
}
