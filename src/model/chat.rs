use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use glib::subclass::Signal;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::types::ChatId;
use crate::types::MessageId;
use crate::utils;

/// Telegram's system "Replies" bot user id (global, not per account). TDLib
/// delivers the chat title untranslated, so the client localizes it.
const REPLIES_BOT_USER_ID: ChatId = 1271266957;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "ChatType")]
pub(crate) enum ChatType {
    Private(model::User),
    BasicGroup(model::BasicGroup),
    Supergroup(model::Supergroup),
    Secret(model::SecretChat),
}

impl ChatType {
    pub(crate) fn from_td_object(
        _type: &tdlib::enums::ChatType,
        session: &model::ClientStateSession,
    ) -> Self {
        use tdlib::enums::ChatType::*;

        match _type {
            Private(data) => {
                let user = session.user_or_fetch(data.user_id);
                Self::Private(user)
            }
            BasicGroup(data) => {
                // The type-before-id guarantee covers the update stream but not
                // direct request results; a placeholder keeps chat
                // construction from panicking and converges when the real
                // object arrives.
                let basic_group = session.basic_group_or_fetch(data.basic_group_id);
                Self::BasicGroup(basic_group)
            }
            Supergroup(data) => {
                let supergroup = session.supergroup_or_fetch(data.supergroup_id, data.is_channel);
                Self::Supergroup(supergroup)
            }
            Secret(data) => {
                let secret_chat = session.secret_chat(data.secret_chat_id.into());
                Self::Secret(secret_chat)
            }
        }
    }

    pub(crate) fn user(&self) -> Option<model::User> {
        Some(match self {
            ChatType::Private(user) => user.to_owned(),
            ChatType::Secret(secret_chat) => secret_chat.user_(),
            _ => return None,
        })
    }

    pub(crate) fn basic_group(&self) -> Option<&model::BasicGroup> {
        Some(match self {
            ChatType::BasicGroup(basic_group) => basic_group,
            _ => return None,
        })
    }

    pub(crate) fn supergroup(&self) -> Option<&model::Supergroup> {
        Some(match self {
            ChatType::Supergroup(supergroup) => supergroup,
            _ => return None,
        })
    }
}

/// The bar TDLib wants shown at the top of the chat (`chat.action_bar`).
#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedChatActionBar", nullable)]
pub(crate) struct BoxedChatActionBar(pub(crate) tdlib::enums::ChatActionBar);

/// The identity messages are sent under (`chat.message_sender_id`).
#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedChatMessageSender", nullable)]
pub(crate) struct BoxedChatMessageSender(pub(crate) tdlib::enums::MessageSender);

#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedChatBackground", nullable)]
pub(crate) struct BoxedChatBackground(pub(crate) tdlib::types::ChatBackground);

#[derive(Clone, Debug, PartialEq, glib::Boxed)]
#[boxed_type(name = "BoxedChatTheme", nullable)]
pub(crate) struct BoxedChatTheme(pub(crate) tdlib::enums::ChatTheme);

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Chat)]
    pub(crate) struct Chat {
        /// Every message of this chat that something still shows or refers
        /// to, by id. The entries are weak: see [`super::WeakTable`].
        pub(super) messages: RefCell<super::WeakTable<model::Message>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) id: Cell<ChatId>,
        #[property(get, set, construct_only)]
        pub(super) chat_type: OnceCell<ChatType>,
        #[property(get)]
        pub(super) block_list: RefCell<Option<model::BoxedBlockList>>,
        #[property(get)]
        pub(super) title: RefCell<String>,
        #[property(get)]
        pub(super) avatar: RefCell<Option<model::Avatar>>,
        #[property(get)]
        pub(super) last_read_outbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) last_read_inbox_message_id: Cell<MessageId>,
        #[property(get)]
        pub(super) is_marked_as_unread: Cell<bool>,
        /// Forum chats: whether the user sees the chat as a topic list. Owned by
        /// TDLib (`view_as_topics`), toggled via `toggleChatViewAsTopics`.
        #[property(get)]
        pub(super) view_as_topics: Cell<bool>,
        /// The forum topic list, created on first use (forums only).
        pub(super) forum_topic_list: RefCell<Option<model::ForumTopicList>>,
        #[property(get)]
        pub(super) last_message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) unread_mention_count: Cell<i32>,
        #[property(get)]
        pub(super) unread_count: Cell<i32>,
        /// Number of messages with unread reactions (`updateChatUnreadReactionCount`,
        /// `updateMessageUnreadReactions`); drives the heart badge of the chat row.
        #[property(get)]
        pub(super) unread_reaction_count: Cell<i32>,
        #[property(get)]
        pub(super) draft_message: RefCell<Option<model::BoxedDraftMessage>>,
        #[property(get)]
        pub(super) notification_settings: RefCell<model::BoxedChatNotificationSettings>,
        #[property(get = Self::actions)]
        pub(super) actions: OnceCell<model::ChatActionList>,
        #[property(get)]
        pub(super) permissions: RefCell<model::BoxedChatPermissions>,
        /// Which reactions the chat allows (`All` vs a restricted `Some(list)`); used to
        /// constrain the reaction picker so it never offers a disallowed reaction.
        pub(super) available_reactions: RefCell<Option<tdlib::enums::ChatAvailableReactions>>,
        /// Bot commands available in this chat (private bot chat, or the bots of
        /// a group), fetched on chat switch; drives the composer's menu button
        /// and '/'-completion.
        #[property(get = Self::bot_commands)]
        pub(super) bot_commands: RefCell<model::BoxedBotCommands>,
        /// The bot's `botMenuButton`; when it carries a URL the menu button
        /// opens that Web App instead of the command list.
        #[property(get = Self::bot_menu_button, nullable)]
        pub(super) bot_menu_button: RefCell<Option<model::BoxedBotMenuButton>>,
        /// Message whose reply markup (bot keyboard or force-reply) is the chat's
        /// default one; 0 if none (`updateChatReplyMarkup`).
        #[property(get)]
        pub(super) reply_markup_message_id: Cell<MessageId>,
        /// Whether the chat has scheduled messages (`updateChatHasScheduledMessages`).
        #[property(get)]
        pub(super) has_scheduled_messages: Cell<bool>,
        /// The bar for new and unknown chats (`updateChatActionBar`); `None`
        /// when TDLib wants no bar.
        #[property(get, nullable)]
        pub(super) action_bar: RefCell<Option<BoxedChatActionBar>>,
        /// Who the user writes as in this chat (`updateChatMessageSender`);
        /// `None` when the chat has no choice of sender.
        #[property(get, nullable)]
        pub(super) message_sender_id: RefCell<Option<BoxedChatMessageSender>>,
        /// Auto-delete (or secret chat self-destruct) timer in seconds, 0 when
        /// off (`updateChatMessageAutoDeleteTime`).
        #[property(get)]
        pub(super) message_auto_delete_time: Cell<i32>,
        /// The background set for this chat (`updateChatBackground`).
        #[property(get, nullable)]
        pub(super) background: RefCell<Option<BoxedChatBackground>>,
        /// The theme set for this chat (`updateChatTheme`).
        #[property(get, nullable)]
        pub(super) theme: RefCell<Option<BoxedChatTheme>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Chat {
        const NAME: &'static str = "Chat";
        type Type = super::Chat;
    }

    impl ObjectImpl for Chat {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("new-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                    Signal::builder("deleted-message")
                        .param_types([model::Message::static_type()])
                        .build(),
                ]
            })
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl Chat {
        pub(crate) fn actions(&self) -> model::ChatActionList {
            self.actions
                .get_or_init(|| model::ChatActionList::from(&*self.obj()))
                .to_owned()
        }

        pub(crate) fn bot_commands(&self) -> model::BoxedBotCommands {
            self.bot_commands.borrow().clone()
        }

        pub(crate) fn bot_menu_button(&self) -> Option<model::BoxedBotMenuButton> {
            self.bot_menu_button.borrow().clone()
        }
    }
}

glib::wrapper! {
    pub(crate) struct Chat(ObjectSubclass<imp::Chat>);
}

impl Chat {
    pub(crate) fn new(session: &model::ClientStateSession, td_chat: tdlib::types::Chat) -> Self {
        let obj: Self = glib::Object::builder()
            .property("session", session)
            .property("id", td_chat.id)
            .property(
                "chat-type",
                ChatType::from_td_object(&td_chat.r#type, session),
            )
            .build();

        let imp = obj.imp();

        imp.block_list
            .replace(td_chat.block_list.map(model::BoxedBlockList));
        imp.title.replace(obj.localized_title(td_chat.title));
        imp.avatar.replace(td_chat.photo.map(model::Avatar::from));
        imp.last_read_outbox_message_id
            .set(td_chat.last_read_outbox_message_id);
        imp.last_read_inbox_message_id
            .set(td_chat.last_read_inbox_message_id);
        imp.is_marked_as_unread.set(td_chat.is_marked_as_unread);
        imp.view_as_topics.set(td_chat.view_as_topics);
        imp.last_message.replace(
            td_chat
                .last_message
                .map(|message| obj.upsert_message(message)),
        );
        imp.unread_mention_count.set(td_chat.unread_mention_count);
        imp.unread_count.set(td_chat.unread_count);
        imp.unread_reaction_count.set(td_chat.unread_reaction_count);
        imp.draft_message
            .replace(td_chat.draft_message.map(model::BoxedDraftMessage));
        imp.notification_settings
            .replace(model::BoxedChatNotificationSettings(
                td_chat.notification_settings,
            ));
        imp.permissions
            .replace(model::BoxedChatPermissions(td_chat.permissions));
        imp.available_reactions
            .replace(Some(td_chat.available_reactions));
        imp.reply_markup_message_id
            .set(td_chat.reply_markup_message_id);
        imp.has_scheduled_messages
            .set(td_chat.has_scheduled_messages);
        imp.action_bar
            .replace(td_chat.action_bar.map(BoxedChatActionBar));
        imp.message_sender_id
            .replace(td_chat.message_sender_id.map(BoxedChatMessageSender));
        imp.message_auto_delete_time
            .set(td_chat.message_auto_delete_time);
        imp.background
            .replace(td_chat.background.map(BoxedChatBackground));
        imp.theme.replace(td_chat.theme.map(BoxedChatTheme));

        obj
    }

    /// Placeholder for a chat referenced (as a message sender) before TDLib
    /// announced it. Sender chats are always supergroups or channels, so the
    /// id range identifies the type; `update_from_td` completes the object in
    /// place once the real announcement arrives.
    pub(crate) fn new_placeholder_for_sender(
        session: &model::ClientStateSession,
        chat_id: ChatId,
    ) -> Self {
        let (supergroup_id, is_channel) = if chat_id < -1000000000000000 {
            (-(chat_id + 1000000000000000), true)
        } else {
            (-(chat_id + 1000000000000), false)
        };
        let chat_type =
            ChatType::Supergroup(session.supergroup_or_fetch(supergroup_id, is_channel));
        glib::Object::builder()
            .property("session", session)
            .property("id", chat_id)
            .property("chat-type", chat_type)
            .build()
    }

    /// Applies a real `tdlib::types::Chat` to an existing (placeholder) object
    /// so everything already bound to it — messages, rows, headers — converges
    /// on the true data without orphaning references.
    pub(crate) fn update_from_td(&self, td_chat: tdlib::types::Chat) {
        self.set_block_list(td_chat.block_list.map(model::BoxedBlockList));
        self.set_title(self.localized_title(td_chat.title));
        self.set_avatar(td_chat.photo.map(model::Avatar::from));
        self.set_last_read_outbox_message_id(td_chat.last_read_outbox_message_id);
        self.set_last_read_inbox_message_id(td_chat.last_read_inbox_message_id);
        self.set_marked_as_unread(td_chat.is_marked_as_unread);
        self.set_view_as_topics(td_chat.view_as_topics);
        self.set_last_message(
            td_chat
                .last_message
                .map(|message| self.upsert_message(message)),
        );
        self.set_unread_mention_count(td_chat.unread_mention_count);
        self.set_unread_count(td_chat.unread_count);
        self.set_unread_reaction_count(td_chat.unread_reaction_count);
        self.set_draft_message(td_chat.draft_message.map(model::BoxedDraftMessage));
        self.set_notification_settings(model::BoxedChatNotificationSettings(
            td_chat.notification_settings,
        ));
        self.set_permissions(model::BoxedChatPermissions(td_chat.permissions));
        self.set_reply_markup_message_id(td_chat.reply_markup_message_id);
        self.set_has_scheduled_messages(td_chat.has_scheduled_messages);
        self.set_action_bar(td_chat.action_bar);
        self.set_message_sender_id(td_chat.message_sender_id);
        self.set_message_auto_delete_time(td_chat.message_auto_delete_time);
        self.set_background(td_chat.background);
        self.set_theme(td_chat.theme);
        self.imp()
            .available_reactions
            .replace(Some(td_chat.available_reactions));
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        let imp = self.imp();

        match update {
            ChatAction(update) => {
                self.actions().handle_update(update);
                // TODO: Remove this at some point. Widgets should use the `items-changed` signal
                // for updating their state in the future.
                self.notify_actions();
            }
            ChatDraftMessage(update) => {
                self.set_draft_message(update.draft_message.map(model::BoxedDraftMessage));
            }
            ChatBlockList(update) => {
                self.set_block_list(update.block_list.map(model::BoxedBlockList))
            }
            ChatIsMarkedAsUnread(update) => self.set_marked_as_unread(update.is_marked_as_unread),
            ChatViewAsTopics(update) => self.set_view_as_topics(update.view_as_topics),
            ChatLastMessage(update) => {
                self.set_last_message(update.last_message.map(|m| self.upsert_message(m)));
            }
            ChatNotificationSettings(update) => {
                self.set_notification_settings(model::BoxedChatNotificationSettings(
                    update.notification_settings,
                ));
            }
            ChatPermissions(update) => {
                self.set_permissions(model::BoxedChatPermissions(update.permissions))
            }
            ChatAvailableReactions(update) => {
                self.imp()
                    .available_reactions
                    .replace(Some(update.available_reactions));
            }
            ChatPhoto(update) => self.set_avatar(update.photo.map(Into::into)),
            ChatReadInbox(update) => {
                self.set_last_read_inbox_message_id(update.last_read_inbox_message_id);
                self.set_unread_count(update.unread_count);
            }
            ChatReadOutbox(update) => {
                self.set_last_read_outbox_message_id(update.last_read_outbox_message_id);
            }
            ChatTitle(update) => self.set_title(update.title),
            ChatUnreadMentionCount(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            DeleteMessages(data) => {
                // FIXME: This should be removed after we notify opened and closed chats to TDLib
                // See discussion here: https://t.me/tdlibchat/65304
                if !data.from_cache {
                    let mut messages = imp.messages.borrow_mut();
                    let deleted_messages: Vec<model::Message> = data
                        .message_ids
                        .into_iter()
                        .filter_map(|id| messages.remove(id))
                        .collect();

                    drop(messages);
                    for message in deleted_messages {
                        self.emit_by_name::<()>("deleted-message", &[&message]);
                    }
                }
            }
            MessageContent(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageEdited(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageContentOpened(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageIsPinned(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageInteractionInfo(ref data) => {
                if let Some(message) = self.message(data.message_id) {
                    message.handle_update(update);
                }
            }
            MessageSendSucceeded(data) => {
                self.replace_sent_message(data.message, data.old_message_id)
            }
            // A failed send swaps the temporary id too; the message stays in
            // the history with `messageSendingStateFailed`, which the bubble
            // shows as an error mark with "Resend" / "Delete" in its menu.
            MessageSendFailed(data) => self.replace_sent_message(data.message, data.old_message_id),
            NewMessage(data) => {
                let message = self.upsert_message(data.message);
                self.emit_by_name::<()>("new-message", &[&message]);
            }
            MessageMentionRead(update) => {
                self.set_unread_mention_count(update.unread_mention_count)
            }
            ChatUnreadReactionCount(update) => {
                self.set_unread_reaction_count(update.unread_reaction_count)
            }
            MessageUnreadReactions(update) => {
                self.set_unread_reaction_count(update.unread_reaction_count)
            }
            ChatReplyMarkup(update) => self.set_reply_markup_message_id(
                update
                    .reply_markup_message
                    .map(|message| message.id)
                    .unwrap_or_default(),
            ),
            ChatHasScheduledMessages(update) => {
                self.set_has_scheduled_messages(update.has_scheduled_messages)
            }
            ChatActionBar(update) => self.set_action_bar(update.action_bar),
            ChatMessageSender(update) => self.set_message_sender_id(update.message_sender_id),
            ChatMessageAutoDeleteTime(update) => {
                self.set_message_auto_delete_time(update.message_auto_delete_time)
            }
            ChatBackground(update) => self.set_background(update.background),
            ChatTheme(update) => self.set_theme(update.theme),
            _ => {}
        }
    }

    /// Finishes an optimistic send (`updateMessageSendSucceeded` /
    /// `updateMessageSendFailed`): TDLib replaces the temporary message id by
    /// the final one, so the model re-keys the same object and the history
    /// re-inserts it at its final position.
    fn replace_sent_message(&self, td_message: tdlib::types::Message, old_message_id: i64) {
        let imp = self.imp();
        let message_id = td_message.id;
        let old_message = imp.messages.borrow_mut().remove(old_message_id);
        if let Some(message) = old_message.as_ref() {
            self.emit_by_name::<()>("deleted-message", &[message]);
        }

        let message = if let Some(message) = self.message(message_id).or(old_message) {
            message.update_from_td_message(td_message);
            imp.messages.borrow_mut().insert(message_id, &message);
            message
        } else {
            self.upsert_message(td_message)
        };
        self.emit_by_name::<()>("new-message", &[&message]);
    }

    weak_getter!(session_, session, model::ClientStateSession);

    pub(crate) fn is_blocked(&self) -> bool {
        matches!(
            self.block_list(),
            Some(model::BoxedBlockList(tdlib::enums::BlockList::Main))
        )
    }

    fn set_block_list(&self, block_list: Option<model::BoxedBlockList>) {
        if self.block_list() == block_list {
            return;
        }
        self.imp().block_list.replace(block_list);
        self.notify_block_list();
    }

    fn set_title(&self, title: String) {
        let title = self.localized_title(title);
        if self.title() == title {
            return;
        }
        self.imp().title.replace(title);
        self.notify_title();
    }

    /// Whether this is the private chat with the system "Replies" bot.
    pub(crate) fn is_replies_chat(&self) -> bool {
        match self.chat_type() {
            ChatType::Private(user) => {
                user.id() == REPLIES_BOT_USER_ID || user.username() == "replies"
            }
            _ => false,
        }
    }

    /// Maps TDLib's untranslated Replies chat title to the UI locale.
    fn localized_title(&self, title: String) -> String {
        if self.is_replies_chat() {
            gettext("Replies")
        } else {
            title
        }
    }

    fn set_avatar(&self, avatar: Option<model::Avatar>) {
        if self.avatar() == avatar {
            return;
        }
        self.imp().avatar.replace(avatar);
        self.notify_avatar();
    }

    fn set_last_read_outbox_message_id(&self, id: MessageId) {
        if self.last_read_outbox_message_id() == id {
            return;
        }
        self.imp().last_read_outbox_message_id.set(id);
        self.notify_last_read_outbox_message_id();
    }

    fn set_last_read_inbox_message_id(&self, id: MessageId) {
        if self.last_read_inbox_message_id() == id {
            return;
        }
        self.imp().last_read_inbox_message_id.set(id);
        self.notify_last_read_inbox_message_id();
    }

    fn set_marked_as_unread(&self, is_marked_as_unread: bool) {
        if self.is_marked_as_unread() == is_marked_as_unread {
            return;
        }
        self.imp().is_marked_as_unread.set(is_marked_as_unread);
        self.notify_is_marked_as_unread();
    }

    fn set_last_message(&self, last_message: Option<model::Message>) {
        if self.last_message() == last_message {
            return;
        }
        self.imp().last_message.replace(last_message);
        self.notify_last_message();
    }

    fn set_unread_mention_count(&self, unread_mention_count: i32) {
        if self.unread_mention_count() == unread_mention_count {
            return;
        }
        self.imp().unread_mention_count.set(unread_mention_count);
        self.notify_unread_mention_count();
    }

    fn set_unread_count(&self, unread_count: i32) {
        if self.unread_count() == unread_count {
            return;
        }
        self.imp().unread_count.set(unread_count);
        self.notify_unread_count()
    }

    fn set_unread_reaction_count(&self, unread_reaction_count: i32) {
        if self.unread_reaction_count() == unread_reaction_count {
            return;
        }
        self.imp().unread_reaction_count.set(unread_reaction_count);
        self.notify_unread_reaction_count();
    }

    /// Marks every reaction in the chat as read (`readAllChatReactions`).
    pub(crate) async fn read_all_reactions(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::read_all_chat_reactions(self.id(), self.session_().client_().id()).await
    }

    fn set_view_as_topics(&self, view_as_topics: bool) {
        if self.view_as_topics() == view_as_topics {
            return;
        }
        self.imp().view_as_topics.set(view_as_topics);
        self.notify_view_as_topics();
    }

    /// The chat's forum topic list, created (and first fetched) on demand.
    /// Only meaningful for forum chats; see [`Chat::is_forum`].
    pub(crate) fn forum_topic_list(&self) -> model::ForumTopicList {
        let imp = self.imp();
        if imp.forum_topic_list.borrow().is_none() {
            let list = model::ForumTopicList::new(self);
            list.refresh();
            *imp.forum_topic_list.borrow_mut() = Some(list.clone());
            return list;
        }
        imp.forum_topic_list.borrow().clone().unwrap()
    }

    /// The forum topic list only if it has already been created — used by the
    /// update router, which must not fetch topic lists for forums the user has
    /// never opened.
    pub(crate) fn try_forum_topic_list(&self) -> Option<model::ForumTopicList> {
        self.imp().forum_topic_list.borrow().clone()
    }

    /// Whether this chat is a forum supergroup (a supergroup with topics).
    #[allow(dead_code)] // called by the forum UI in the next change
    pub(crate) fn is_forum(&self) -> bool {
        self.chat_type()
            .supergroup()
            .is_some_and(|supergroup| supergroup.is_forum())
    }

    fn set_draft_message(&self, draft_message: Option<model::BoxedDraftMessage>) {
        if self.draft_message() == draft_message {
            return;
        }
        self.imp().draft_message.replace(draft_message);
        self.notify_draft_message();
    }

    fn set_notification_settings(
        &self,
        notification_settings: model::BoxedChatNotificationSettings,
    ) {
        if self.notification_settings() == notification_settings {
            return;
        }
        self.imp()
            .notification_settings
            .replace(notification_settings);
        self.notify_notification_settings();
    }

    /// The Telegram-issued verification state of the chat's participant or group,
    /// if any. Resolved through the chat type (private user or supergroup).
    pub(crate) fn verification_status(&self) -> Option<tdlib::types::VerificationStatus> {
        match self.chat_type() {
            model::ChatType::Private(user) => user.verification_status().map(|v| v.0),
            model::ChatType::Supergroup(supergroup) => {
                supergroup.verification_status().map(|v| v.0)
            }
            _ => None,
        }
    }

    /// Whether the chat's notifications are effectively muted, resolving the
    /// chat's own setting against the session's scope default.
    pub(crate) fn is_muted(&self) -> bool {
        let session = self.session_();
        let scope = match self.chat_type() {
            model::ChatType::Private(_) | model::ChatType::Secret(_) => {
                session.private_chats_notification_settings()
            }
            model::ChatType::Supergroup(ref supergroup) if supergroup.is_channel() => {
                session.channel_chats_notification_settings()
            }
            _ => session.group_chats_notification_settings(),
        };
        resolve_muted(&self.notification_settings().0, &scope.0)
    }

    /// Mutes the chat for `seconds` (0 unmutes), keeping every other
    /// notification setting. Unmuting falls back to the scope default when
    /// that default is itself unmuted, so the chat follows later changes of
    /// the default again (the official clients do the same).
    pub(crate) async fn set_mute_for(&self, seconds: i32) -> Result<(), tdlib::types::Error> {
        let session = self.session_();
        let scope = match self.chat_type() {
            model::ChatType::Private(_) | model::ChatType::Secret(_) => {
                session.private_chats_notification_settings()
            }
            model::ChatType::Supergroup(ref supergroup) if supergroup.is_channel() => {
                session.channel_chats_notification_settings()
            }
            _ => session.group_chats_notification_settings(),
        };
        let settings = with_mute_for(self.notification_settings().0, scope.0.mute_for, seconds);
        tdlib::functions::set_chat_notification_settings(
            self.id(),
            settings,
            session.client_().id(),
        )
        .await
    }

    /// Whether a notification of this chat makes a sound: off only when the
    /// chat itself picked the silent sound.
    pub(crate) fn is_sound_enabled(&self) -> bool {
        let settings = self.notification_settings().0;
        settings.use_default_sound || settings.sound_id != 0
    }

    /// Turns the notification sound of this chat off (the silent sound) or
    /// back to the default, keeping every other notification setting.
    pub(crate) async fn set_sound_enabled(&self, enabled: bool) -> Result<(), tdlib::types::Error> {
        let settings = with_sound(self.notification_settings().0, enabled);
        tdlib::functions::set_chat_notification_settings(
            self.id(),
            settings,
            self.session_().client_().id(),
        )
        .await
    }

    pub(crate) fn is_own_chat(&self) -> bool {
        self.chat_type().user() == Some(self.session_().me_())
    }

    pub(crate) fn available_reactions(&self) -> Option<tdlib::enums::ChatAvailableReactions> {
        self.imp().available_reactions.borrow().clone()
    }

    fn set_bot_commands(&self, commands: Vec<tdlib::types::BotCommand>) {
        let next = model::BoxedBotCommands(commands);
        if *self.imp().bot_commands.borrow() == next {
            return;
        }
        self.imp().bot_commands.replace(next);
        self.notify("bot-commands");
    }

    fn set_bot_menu_button(&self, button: Option<tdlib::types::BotMenuButton>) {
        let next = button.map(model::BoxedBotMenuButton);
        if *self.imp().bot_menu_button.borrow() == next {
            return;
        }
        self.imp().bot_menu_button.replace(next);
        self.notify("bot-menu-button");
    }

    fn clear_bot_commands(&self) {
        self.set_bot_commands(Vec::new());
        self.set_bot_menu_button(None);
    }

    /// Fetches this chat's commands (and bot menu button): `botInfo` for a
    /// private chat with a bot, `bot_commands` from the group full info
    /// otherwise. TDLib caches full-info responses, so calling this on every
    /// chat switch is cheap; results notify only when they changed.
    pub(crate) fn fetch_bot_commands(&self) {
        let client_id = self.session_().client_().id();
        match self.chat_type() {
            model::ChatType::Private(user) => {
                let user_id = user.id();
                utils::spawn(clone!(
                    #[weak(rename_to = chat)]
                    self,
                    async move {
                        match tdlib::functions::get_user_full_info(user_id, client_id).await {
                            Ok(tdlib::enums::UserFullInfo::UserFullInfo(info)) => {
                                match info.bot_info {
                                    Some(bot) => {
                                        chat.set_bot_commands(bot.commands);
                                        chat.set_bot_menu_button(bot.menu_button);
                                    }
                                    None => chat.clear_bot_commands(),
                                }
                            }
                            Err(e) => {
                                log::debug!("Failed to fetch bot info for {user_id}: {e:?}")
                            }
                        }
                    }
                ));
            }
            model::ChatType::Supergroup(data) => {
                let supergroup_id = data.id();
                utils::spawn(clone!(
                    #[weak(rename_to = chat)]
                    self,
                    async move {
                        let result =
                            tdlib::functions::get_supergroup_full_info(supergroup_id, client_id)
                                .await;
                        match result {
                            Ok(tdlib::enums::SupergroupFullInfo::SupergroupFullInfo(info)) => {
                                chat.set_bot_commands(group_bot_commands(
                                    &chat.session_(),
                                    &info.bot_commands,
                                ));
                                chat.set_bot_menu_button(None);
                            }
                            Err(e) => log::debug!("Failed to fetch group commands: {e:?}"),
                        }
                    }
                ));
            }
            model::ChatType::BasicGroup(data) => {
                let basic_group_id = data.id();
                utils::spawn(clone!(
                    #[weak(rename_to = chat)]
                    self,
                    async move {
                        let result =
                            tdlib::functions::get_basic_group_full_info(basic_group_id, client_id)
                                .await;
                        match result {
                            Ok(tdlib::enums::BasicGroupFullInfo::BasicGroupFullInfo(info)) => {
                                chat.set_bot_commands(group_bot_commands(
                                    &chat.session_(),
                                    &info.bot_commands,
                                ));
                                chat.set_bot_menu_button(None);
                            }
                            Err(e) => log::debug!("Failed to fetch group commands: {e:?}"),
                        }
                    }
                ));
            }
            model::ChatType::Secret(_) => {}
        }
    }

    fn set_reply_markup_message_id(&self, message_id: MessageId) {
        if self.reply_markup_message_id() == message_id {
            return;
        }
        self.imp().reply_markup_message_id.set(message_id);
        self.notify_reply_markup_message_id();
    }

    fn set_has_scheduled_messages(&self, has_scheduled_messages: bool) {
        if self.has_scheduled_messages() == has_scheduled_messages {
            return;
        }
        self.imp()
            .has_scheduled_messages
            .set(has_scheduled_messages);
        self.notify_has_scheduled_messages();
    }

    fn set_action_bar(&self, action_bar: Option<tdlib::enums::ChatActionBar>) {
        let action_bar = action_bar.map(BoxedChatActionBar);
        if *self.imp().action_bar.borrow() == action_bar {
            return;
        }
        self.imp().action_bar.replace(action_bar);
        self.notify_action_bar();
    }

    fn set_message_sender_id(&self, sender: Option<tdlib::enums::MessageSender>) {
        let sender = sender.map(BoxedChatMessageSender);
        if *self.imp().message_sender_id.borrow() == sender {
            return;
        }
        self.imp().message_sender_id.replace(sender);
        self.notify_message_sender_id();
    }

    fn set_message_auto_delete_time(&self, seconds: i32) {
        if self.message_auto_delete_time() == seconds {
            return;
        }
        self.imp().message_auto_delete_time.set(seconds);
        self.notify_message_auto_delete_time();
    }

    fn set_background(&self, background: Option<tdlib::types::ChatBackground>) {
        let background = background.map(BoxedChatBackground);
        if *self.imp().background.borrow() == background {
            return;
        }
        self.imp().background.replace(background);
        self.notify_background();
    }

    fn set_theme(&self, theme: Option<tdlib::enums::ChatTheme>) {
        let theme = theme.map(BoxedChatTheme);
        if *self.imp().theme.borrow() == theme {
            return;
        }
        self.imp().theme.replace(theme);
        self.notify_theme();
    }

    /// Dismisses the chat's action bar (`removeChatActionBar`); TDLib answers
    /// with `updateChatActionBar`.
    pub(crate) async fn remove_action_bar(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::remove_chat_action_bar(self.id(), self.session_().client_().id()).await
    }

    /// The identities the user may write as here (`getChatAvailableMessageSenders`).
    pub(crate) async fn available_message_senders(
        &self,
    ) -> Result<Vec<tdlib::types::ChatMessageSender>, tdlib::types::Error> {
        let tdlib::enums::ChatMessageSenders::ChatMessageSenders(data) =
            tdlib::functions::get_chat_available_message_senders(
                self.id(),
                self.session_().client_().id(),
            )
            .await?;
        Ok(data.senders)
    }

    /// Fetches the message `message_id` of this chat replies to
    /// (`getRepliedMessage`): works for origins in other chats and for
    /// messages the client has not loaded.
    pub(crate) async fn fetch_replied_message(
        &self,
        message_id: MessageId,
    ) -> Result<model::Message, tdlib::types::Error> {
        let session = self.session_();
        let tdlib::enums::Message::Message(message) =
            tdlib::functions::get_replied_message(self.id(), message_id, session.client_().id())
                .await?;
        session.ensure_sender_chats(std::iter::once(&message)).await;
        let chat = if message.chat_id == self.id() {
            self.clone()
        } else {
            session
                .try_chat(message.chat_id)
                .ok_or_else(|| tdlib::types::Error {
                    code: 404,
                    message: "Chat of the replied message is unknown".to_owned(),
                })?
        };
        Ok(chat.upsert_message(message))
    }

    fn set_permissions(&self, permissions: model::BoxedChatPermissions) {
        if self.permissions() == permissions {
            return;
        }
        self.imp().permissions.replace(permissions);
        self.notify_permissions();
    }

    pub(crate) fn connect_new_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("new-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    pub(crate) fn connect_deleted_message<F: Fn(&Self, model::Message) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("deleted-message", true, move |values| {
            let obj = values[0].get().unwrap();
            let message = values[1].get().unwrap();
            f(obj, message);
            None
        })
    }

    /// Returns the `Message` of the specified id, if it is alive: shown by a
    /// history window, the chat's last message, or held by a row (a reply
    /// header, a pinned bar). A message nothing refers to any more is gone
    /// from here too; [`Self::fetch_message`] brings it back from TDLib.
    pub(crate) fn message(&self, id: MessageId) -> Option<model::Message> {
        self.imp().messages.borrow().get(id)
    }

    /// Forgets the ids of messages that have been freed. Called when a
    /// history window goes away (the chat was closed); the table also does
    /// it on its own as it grows. Returns how many ids were dropped.
    pub(crate) fn prune_messages(&self) -> usize {
        self.imp().messages.borrow_mut().prune()
    }

    pub(crate) fn upsert_message(&self, td_message: tdlib::types::Message) -> model::Message {
        let id = td_message.id;
        if let Some(message) = self.message(id) {
            message.update_from_td_message(td_message);
            return message;
        }

        let message = model::Message::new(self, td_message);
        self.imp().messages.borrow_mut().insert(id, &message);
        message
    }

    /// Returns the `Message` of the specified id, if present in the cache. Otherwise it
    /// fetches it from the server and then it returns the result.
    pub(crate) async fn fetch_message(
        &self,
        id: MessageId,
    ) -> Result<model::Message, tdlib::types::Error> {
        if let Some(message) = self.message(id) {
            return Ok(message);
        }

        let client_id = self.session_().client_().id();
        let result = tdlib::functions::get_message(self.id(), id, client_id).await;

        let message = result.map(|r| {
            let tdlib::enums::Message::Message(message) = r;
            message
        })?;
        self.session_()
            .ensure_sender_chats(std::iter::once(&message))
            .await;
        Ok(self.upsert_message(message))
    }

    /// Loads a page of messages newest-first. `from_id` is the newest id to
    /// exclude (0 for the latest page); a negative `offset` shifts the window
    /// toward newer messages, so a window *around* `from_id` can be fetched in one
    /// request.
    pub(crate) async fn get_chat_history_around(
        &self,
        from_id: MessageId,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let result =
            tdlib::functions::get_chat_history(self.id(), from_id, offset, limit, false, client_id)
                .await;

        let tdlib::enums::Messages::Messages(data) = result?;

        self.session_()
            .ensure_sender_chats(data.messages.iter().flatten())
            .await;
        let loaded_messages: Vec<model::Message> = data
            .messages
            .into_iter()
            .flatten()
            .map(|m| self.upsert_message(m))
            .collect();

        Ok(loaded_messages)
    }

    /// Loads a comment thread's messages. `self` must be the discussion chat and
    /// `message_thread_id` the thread's unique id — TDLib keys thread history by it
    /// (it equals the anchor message id inside the discussion group, *not* the
    /// channel post id). Newest-first, like the other history loaders.
    pub(crate) async fn get_thread_history(
        &self,
        message_thread_id: i64,
        from_id: MessageId,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let result = tdlib::functions::get_message_thread_history(
            self.id(),
            message_thread_id,
            from_id,
            offset,
            limit,
            client_id,
        )
        .await;

        let tdlib::enums::Messages::Messages(data) = result?;

        self.session_()
            .ensure_sender_chats(data.messages.iter().flatten())
            .await;
        Ok(data
            .messages
            .into_iter()
            .flatten()
            .map(|m| self.upsert_message(m))
            .collect())
    }

    /// Loads a forum topic's messages of `self`, newest-first, like the other
    /// history loaders. `forum_topic_id` is TDLib's topic key (General is 1).
    pub(crate) async fn get_forum_topic_history(
        &self,
        forum_topic_id: i32,
        from_id: MessageId,
        offset: i32,
        limit: i32,
    ) -> Result<Vec<model::Message>, tdlib::types::Error> {
        let client_id = self.session_().client_().id();
        let result = tdlib::functions::get_forum_topic_history(
            self.id(),
            forum_topic_id,
            from_id,
            offset,
            limit,
            client_id,
        )
        .await;

        let tdlib::enums::Messages::Messages(data) = result?;

        self.session_()
            .ensure_sender_chats(data.messages.iter().flatten())
            .await;
        Ok(data
            .messages
            .into_iter()
            .flatten()
            .map(|m| self.upsert_message(m))
            .collect())
    }

    pub(crate) async fn mark_as_read(&self) -> Result<(), tdlib::types::Error> {
        // A forum's unread lives on its topics (the chat counter stays 0):
        // credit each topic's newest message through the topic-history
        // source, the way tdesktop marks the whole forum read.
        if self.is_forum() {
            let client_id = self.session_().client_().id();
            let chat_id = self.id();
            let topic_source = Some(tdlib::enums::MessageSource::ForumTopicHistory);
            match self
                .try_forum_topic_list()
                .filter(|list| list.n_items() > 0)
            {
                Some(list) => {
                    for i in 0..list.n_items() {
                        let Some(topic) = list.item(i).and_downcast::<model::Topic>() else {
                            continue;
                        };
                        if topic.unread_count() == 0 {
                            continue;
                        }
                        if let Some(message) = topic.last_message() {
                            tdlib::functions::view_messages(
                                chat_id,
                                vec![message.id()],
                                topic_source.clone(),
                                true,
                                client_id,
                            )
                            .await?;
                        }
                    }
                }
                // The list is not fetched yet: ask TDLib for the topics.
                // shortcut: one page of 100; deeper forums need pagination
                // when someone hits it.
                None => {
                    if let Ok(tdlib::enums::ForumTopics::ForumTopics(data)) =
                        tdlib::functions::get_forum_topics(
                            chat_id,
                            String::new(),
                            0,
                            0,
                            0,
                            100,
                            client_id,
                        )
                        .await
                    {
                        for topic in &data.topics {
                            if topic.unread_count == 0 {
                                continue;
                            }
                            let Some(message) = &topic.last_message else {
                                continue;
                            };
                            tdlib::functions::view_messages(
                                chat_id,
                                vec![message.id],
                                topic_source.clone(),
                                true,
                                client_id,
                            )
                            .await?;
                        }
                    }
                }
            }
            if let Some(list) = self.try_forum_topic_list() {
                list.schedule_refresh();
            }
        }

        if let Some(message) = self.last_message() {
            tdlib::functions::view_messages(
                self.id(),
                vec![message.id()],
                None,
                true,
                self.session_().client_().id(),
            )
            .await?;
        }

        tdlib::functions::toggle_chat_is_marked_as_unread(
            self.id(),
            false,
            self.session_().client_().id(),
        )
        .await
    }

    pub(crate) async fn mark_as_unread(&self) -> Result<(), tdlib::types::Error> {
        tdlib::functions::toggle_chat_is_marked_as_unread(
            self.id(),
            true,
            self.session_().client_().id(),
        )
        .await
    }
}

/// Whether a chat is muted, given its own notification settings and the session's
/// scope default for its chat type. When the chat defers to the default the scope
/// decides; otherwise the chat's own `mute_for` does.
/// The smallest table size at which freed entries are swept.
const WEAK_TABLE_MIN_SWEEP: usize = 64;

/// An id → object index that does not keep its objects alive.
///
/// `Chat` used to own every message it had ever seen, so a session's memory
/// grew with every page scrolled through and never shrank (about 1–3 KiB per
/// message). Now the owners are the things that show a message: the history
/// window (bounded, and dropped when the chat is closed), the chat's
/// `last_message`, and rows holding a reply or pinned target. When the last
/// of them lets go the message is freed; an update for it then finds nothing
/// to update, which is right, since nothing shows it.
///
/// A freed message leaves a dead entry behind. They are swept when the table
/// has doubled since the last sweep (amortised O(1) per insert) and on
/// [`Self::prune`].
#[derive(Debug)]
pub(crate) struct WeakTable<T: glib::prelude::ObjectType> {
    entries: HashMap<i64, glib::WeakRef<T>>,
    sweep_at: usize,
}

impl<T: glib::prelude::ObjectType> Default for WeakTable<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            sweep_at: WEAK_TABLE_MIN_SWEEP,
        }
    }
}

impl<T: glib::prelude::ObjectType> WeakTable<T> {
    fn get(&self, id: i64) -> Option<T> {
        self.entries.get(&id).and_then(glib::WeakRef::upgrade)
    }

    fn insert(&mut self, id: i64, object: &T) {
        if self.entries.len() >= self.sweep_at {
            self.prune();
        }
        self.entries.insert(id, object.downgrade());
    }

    /// Forgets `id`; returns its object when that is still alive.
    fn remove(&mut self, id: i64) -> Option<T> {
        self.entries.remove(&id).and_then(|weak| weak.upgrade())
    }

    /// Sweeps the entries whose object has been freed; returns how many.
    fn prune(&mut self) -> usize {
        let before = self.entries.len();
        self.entries.retain(|_, weak| weak.upgrade().is_some());
        self.sweep_at = (self.entries.len() * 2).max(WEAK_TABLE_MIN_SWEEP);
        before - self.entries.len()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }
}

fn resolve_muted(
    settings: &tdlib::types::ChatNotificationSettings,
    scope: &tdlib::types::ScopeNotificationSettings,
) -> bool {
    if settings.use_default_mute_for {
        scope.mute_for > 0 || settings.mute_for > 0
    } else {
        settings.mute_for > 0
    }
}

/// `settings` with the mute period replaced: a positive `seconds` mutes
/// explicitly; 0 unmutes, deferring to the scope default when that default
/// (`scope_mute_for`) is unmuted and overriding it otherwise.
fn with_mute_for(
    mut settings: tdlib::types::ChatNotificationSettings,
    scope_mute_for: i32,
    seconds: i32,
) -> tdlib::types::ChatNotificationSettings {
    settings.mute_for = seconds.max(0);
    settings.use_default_mute_for = seconds <= 0 && scope_mute_for == 0;
    settings
}

/// `settings` with the sound switched: sound 0 is TDLib's "no sound".
fn with_sound(
    mut settings: tdlib::types::ChatNotificationSettings,
    enabled: bool,
) -> tdlib::types::ChatNotificationSettings {
    settings.use_default_sound = enabled;
    if !enabled {
        settings.sound_id = 0;
    }
    settings
}

/// Group commands must name their bot: a bare `/start` in a multi-bot group
/// goes to whichever bot Telegram picks, so each command is qualified with
/// `@botusername` (what Telegram Desktop shows and inserts) before merging.
fn group_bot_commands(
    session: &model::ClientStateSession,
    entries: &[tdlib::types::BotCommands],
) -> Vec<tdlib::types::BotCommand> {
    let suffixed: Vec<tdlib::types::BotCommands> = entries
        .iter()
        .map(|entry| {
            let suffix = session
                .try_user(entry.bot_user_id)
                .map(|user| user.username().to_string())
                .filter(|name| !name.is_empty())
                .map(|name| format!("@{name}"))
                .unwrap_or_default();
            tdlib::types::BotCommands {
                bot_user_id: entry.bot_user_id,
                commands: entry
                    .commands
                    .iter()
                    .map(|command| tdlib::types::BotCommand {
                        command: format!("{}{suffix}", command.command.trim_start_matches('/')),
                        ..command.clone()
                    })
                    .collect(),
            }
        })
        .collect();
    merge_bot_commands(&suffixed)
}

/// Flattens the per-bot command groups of a group chat into one list, keeping
/// the first command with each name (the menu shows one entry per command).
fn merge_bot_commands(entries: &[tdlib::types::BotCommands]) -> Vec<tdlib::types::BotCommand> {
    let mut merged: Vec<tdlib::types::BotCommand> = Vec::new();
    for entry in entries {
        for command in &entry.commands {
            if !merged.iter().any(|seen| seen.command == command.command) {
                merged.push(command.clone());
            }
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use tdlib::types::BotCommand;
    use tdlib::types::BotCommands;
    use tdlib::types::ChatNotificationSettings;
    use tdlib::types::ScopeNotificationSettings;

    use super::WEAK_TABLE_MIN_SWEEP;
    use super::WeakTable;
    use super::merge_bot_commands;
    use super::resolve_muted;

    fn bot_cmd(command: &str) -> BotCommand {
        BotCommand {
            command: command.to_string(),
            description: "description".to_string(),
            is_ephemeral: false,
        }
    }

    #[test]
    fn merge_bot_commands_keeps_first_per_command() {
        let one = BotCommands {
            bot_user_id: 1,
            commands: vec![bot_cmd("start"), bot_cmd("help")],
        };
        let two = BotCommands {
            bot_user_id: 2,
            commands: vec![bot_cmd("help"), bot_cmd("id")],
        };

        let merged = merge_bot_commands(&[one, two]);

        assert_eq!(
            merged
                .iter()
                .map(|c| c.command.as_str())
                .collect::<Vec<_>>(),
            ["start", "help", "id"]
        );
    }

    #[test]
    fn merge_bot_commands_of_nothing_is_empty() {
        assert!(merge_bot_commands(&[]).is_empty());
    }

    fn chat_settings(use_default: bool, mute_for: i32) -> ChatNotificationSettings {
        ChatNotificationSettings {
            use_default_mute_for: use_default,
            mute_for,
            ..Default::default()
        }
    }

    fn scope_settings(mute_for: i32) -> ScopeNotificationSettings {
        ScopeNotificationSettings {
            mute_for,
            ..Default::default()
        }
    }

    #[test]
    fn muting_overrides_the_scope_default() {
        let muted = super::with_mute_for(chat_settings(true, 0), 0, 3600);
        assert!(!muted.use_default_mute_for);
        assert_eq!(muted.mute_for, 3600);
        assert!(resolve_muted(&muted, &scope_settings(0)));
    }

    #[test]
    fn unmuting_follows_an_unmuted_scope_and_overrides_a_muted_one() {
        let unmuted = super::with_mute_for(chat_settings(false, 3600), 0, 0);
        assert!(unmuted.use_default_mute_for);
        assert!(!resolve_muted(&unmuted, &scope_settings(0)));

        let unmuted = super::with_mute_for(chat_settings(true, 0), 10, 0);
        assert!(!unmuted.use_default_mute_for);
        assert!(!resolve_muted(&unmuted, &scope_settings(10)));
    }

    #[test]
    fn defers_to_scope_when_use_default() {
        assert!(resolve_muted(&chat_settings(true, 0), &scope_settings(10)));
        assert!(!resolve_muted(&chat_settings(true, 0), &scope_settings(0)));
    }

    #[test]
    fn own_setting_wins_when_not_default() {
        assert!(resolve_muted(&chat_settings(false, 10), &scope_settings(0)));
        assert!(!resolve_muted(
            &chat_settings(false, 0),
            &scope_settings(10)
        ));
    }

    fn object() -> gtk::glib::Object {
        gtk::glib::Object::new::<gtk::glib::Object>()
    }

    #[test]
    fn weak_table_does_not_keep_its_objects_alive() {
        let mut table = WeakTable::<gtk::glib::Object>::default();
        let shown = object();
        table.insert(1, &shown);
        {
            let scrolled_away = object();
            table.insert(2, &scrolled_away);
            assert_eq!(table.get(2).as_ref(), Some(&scrolled_away));
        }
        // Still shown: the very same object. No longer shown: gone.
        assert_eq!(table.get(1).as_ref(), Some(&shown));
        assert_eq!(table.get(2), None);
        assert_eq!(table.get(3), None);
    }

    #[test]
    fn weak_table_prune_drops_only_dead_entries() {
        let mut table = WeakTable::<gtk::glib::Object>::default();
        let kept: Vec<_> = (0..5).map(|_| object()).collect();
        for (id, object) in kept.iter().enumerate() {
            table.insert(id as i64, object);
        }
        for id in 100..150 {
            table.insert(id, &object());
        }
        assert_eq!(table.len(), 55);
        assert_eq!(table.prune(), 50);
        assert_eq!(table.len(), 5);
        assert!((0..5).all(|id| table.get(id).is_some()));
    }

    #[test]
    fn weak_table_stays_bounded_while_pages_scroll_through() {
        // Ten thousand messages pass through; a window of 50 stays alive.
        let mut table = WeakTable::<gtk::glib::Object>::default();
        let mut window = std::collections::VecDeque::new();
        for id in 0..10_000 {
            let message = object();
            table.insert(id, &message);
            window.push_back(message);
            if window.len() > 50 {
                window.pop_front();
            }
            assert!(
                table.len() <= (2 * 51).max(WEAK_TABLE_MIN_SWEEP) + 1,
                "table grew to {} at message {id}",
                table.len()
            );
        }
        table.prune();
        assert_eq!(table.len(), 50);
    }

    #[test]
    fn weak_table_remove_returns_the_live_object() {
        let mut table = WeakTable::<gtk::glib::Object>::default();
        let message = object();
        table.insert(7, &message);
        assert_eq!(table.remove(7).as_ref(), Some(&message));
        assert_eq!(table.remove(7), None);
        table.insert(8, &object());
        assert_eq!(table.remove(8), None);
        assert_eq!(table.len(), 0);
    }
}
