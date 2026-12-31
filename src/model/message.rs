use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::expressions;
use crate::model;
use crate::types::MessageSenderId;
use crate::utils;

#[derive(Clone, Debug, glib::Boxed)]
#[boxed_type(name = "MessageSender")]
pub(crate) enum MessageSender {
    User(model::User),
    Chat(model::Chat),
}

impl MessageSender {
    pub(crate) fn new(
        session: &model::ClientStateSession,
        sender: &tdlib::enums::MessageSender,
    ) -> Self {
        use tdlib::enums::MessageSender::*;

        match sender {
            User(data) => Self::User(session.user_or_fetch(data.user_id)),
            Chat(data) => Self::Chat(session.chat_or_placeholder(data.chat_id)),
        }
    }

    pub(crate) fn as_user(&self) -> Option<&model::User> {
        match self {
            Self::User(user) => Some(user),
            _ => None,
        }
    }

    pub(crate) fn id(&self) -> MessageSenderId {
        match self {
            Self::User(user) => user.id(),
            Self::Chat(chat) => chat.id(),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::Message)]
    pub(crate) struct Message {
        #[property(get, set, construct_only)]
        pub(super) chat: glib::WeakRef<model::Chat>,
        #[property(get, set, construct_only)]
        pub(super) id: Cell<i64>,
        #[property(get, set, construct_only)]
        pub(super) sender: OnceCell<MessageSender>,
        #[property(get, set, construct_only)]
        pub(super) is_outgoing: Cell<bool>,
        #[property(get, set, construct_only)]
        pub(super) can_be_edited: Cell<bool>,
        #[property(get, set, construct_only)]
        pub(super) can_be_deleted_only_for_self: Cell<bool>,
        #[property(get, set, construct_only)]
        pub(super) can_be_deleted_for_all_users: Cell<bool>,
        /// Whether `getMessageProperties` was already asked for this message.
        pub(super) properties_requested: Cell<bool>,
        /// The last `getMessageProperties` answer: what the menus gate
        /// their rows with (forward, pin, reply, link…).
        pub(super) properties: RefCell<Option<tdlib::types::MessageProperties>>,
        #[property(get, set, construct_only)]
        pub(super) sending_state: RefCell<Option<model::BoxedMessageSendingState>>,
        #[property(get, set, construct_only)]
        pub(super) date: Cell<i32>,
        #[property(get, set, construct_only)]
        pub(super) interaction_info: OnceCell<model::MessageInteractionInfo>,
        #[property(get, set, construct_only)]
        pub(super) forward_info: RefCell<Option<model::MessageForwardInfo>>,
        #[property(get, set, construct_only)]
        pub(super) reply_to: RefCell<Option<model::BoxedMessageReplyTo>>,
        #[property(get, set, construct_only, nullable)]
        pub(super) reply_markup: RefCell<Option<model::BoxedReplyMarkup>>,
        /// Album grouping key; 0 when the message is not part of a media album.
        #[property(get, set, construct_only)]
        pub(super) media_album_id: Cell<i64>,
        #[property(get)]
        pub(super) content: RefCell<model::BoxedMessageContent>,
        #[property(get)]
        pub(super) is_edited: Cell<bool>,
        #[property(get)]
        pub(super) is_pinned: Cell<bool>,
        /// Forum/thread topic the message belongs to, when TDLib tagged it.
        pub(super) topic_id: RefCell<Option<tdlib::enums::MessageTopic>>,
        /// Whether the content may be saved locally or copied; false in
        /// chats with protected content and for self-destructing media.
        #[property(get)]
        pub(super) can_be_saved: Cell<bool>,
        /// How the message self-destructs, if it does.
        pub(super) self_destruct_type: RefCell<Option<tdlib::enums::MessageSelfDestructType>>,
        /// Seconds left on a running self-destruct timer as of
        /// `self_destruct_stamp` (monotonic µs); 0 while the timer waits for
        /// the content to be opened.
        pub(super) self_destruct_left: Cell<f64>,
        pub(super) self_destruct_stamp: Cell<i64>,
        /// Seconds left before the message self-destructs; 0 if the timer
        /// has not started. Notified when the timer starts.
        #[property(get = Self::self_destruct_in)]
        pub(super) self_destruct_in: std::marker::PhantomData<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Message {
        const NAME: &'static str = "Message";
        type Type = super::Message;
    }

    impl ObjectImpl for Message {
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

    impl Message {
        fn self_destruct_in(&self) -> f64 {
            let left = self.self_destruct_left.get();
            if left <= 0.0 {
                return 0.0;
            }
            let elapsed = (glib::monotonic_time() - self.self_destruct_stamp.get()) as f64
                / 1_000_000.0;
            // A running timer never reports 0: that value means "not started".
            (left - elapsed).max(0.001)
        }
    }
}

glib::wrapper! {
    pub(crate) struct Message(ObjectSubclass<imp::Message>);
}

impl Message {
    pub(crate) fn new(chat: &model::Chat, td_message: tdlib::types::Message) -> Self {
        let obj: Self = glib::Object::builder()
            .property("chat", chat)
            .property("id", td_message.id)
            .property(
                "sender",
                model::MessageSender::new(&chat.session_(), &td_message.sender_id),
            )
            .property("is-outgoing", td_message.is_outgoing)
            // Initial guesses until `ensure_properties` lands (see there).
            .property("can-be-edited", td_message.is_outgoing)
            .property("can-be-deleted-only-for-self", true)
            .property(
                "can-be-deleted-for-all-users",
                td_message.is_outgoing && !chat.is_own_chat(),
            )
            .property(
                "sending-state",
                td_message
                    .sending_state
                    .map(model::BoxedMessageSendingState),
            )
            .property("date", td_message.date)
            .property(
                "interaction-info",
                model::MessageInteractionInfo::from(td_message.interaction_info),
            )
            .property(
                "forward-info",
                td_message
                    .forward_info
                    .map(|forward_info| model::MessageForwardInfo::new(chat, forward_info)),
            )
            .property(
                "reply-to",
                td_message.reply_to.map(model::BoxedMessageReplyTo),
            )
            .property("media-album-id", td_message.media_album_id)
            .property(
                "reply-markup",
                td_message.reply_markup.map(model::BoxedReplyMarkup),
            )
            .build();

        let imp = obj.imp();

        imp.content
            .replace(model::BoxedMessageContent(td_message.content));
        imp.is_edited.set(td_message.edit_date > 0);
        imp.is_pinned.set(td_message.is_pinned);
        *imp.topic_id.borrow_mut() = td_message.topic_id;
        imp.can_be_saved.set(td_message.can_be_saved);
        *imp.self_destruct_type.borrow_mut() = td_message.self_destruct_type;
        imp.self_destruct_left.set(td_message.self_destruct_in);
        imp.self_destruct_stamp.set(glib::monotonic_time());

        obj.ensure_properties();

        obj
    }

    /// TDLib moved the edit/delete flags out of `Message` into
    /// `getMessageProperties`; fetch them once per message and notify on
    /// change. Until they land, the constructor's outgoing-based guesses hold.
    pub(crate) fn ensure_properties(&self) {
        let imp = self.imp();
        if imp.properties_requested.replace(true) {
            return;
        }
        let chat = self.chat_();
        let message_id = self.id();
        let client_id = chat.session_().client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = message)]
            self,
            async move {
                let Ok(tdlib::enums::MessageProperties::MessageProperties(props)) =
                    tdlib::functions::get_message_properties(chat.id(), message_id, client_id)
                        .await
                else {
                    message.imp().properties_requested.set(false);
                    return;
                };
                message.set_properties(props);
            }
        ));
    }

    /// What TDLib last said this message allows, `None` until the first
    /// answer.
    pub(crate) fn properties(&self) -> Option<tdlib::types::MessageProperties> {
        self.imp().properties.borrow().clone()
    }

    /// Takes a `getMessageProperties` answer (the one asked for here, or a
    /// fresher one a menu fetched as it opened).
    pub(crate) fn set_properties(&self, props: tdlib::types::MessageProperties) {
        let imp = self.imp();
        if imp.can_be_edited.get() != props.can_be_edited {
            imp.can_be_edited.set(props.can_be_edited);
            self.notify_can_be_edited();
        }
        if imp.can_be_deleted_only_for_self.get() != props.can_be_deleted_only_for_self {
            imp.can_be_deleted_only_for_self
                .set(props.can_be_deleted_only_for_self);
            self.notify_can_be_deleted_only_for_self();
        }
        if imp.can_be_saved.get() != props.can_be_saved {
            imp.can_be_saved.set(props.can_be_saved);
            self.notify_can_be_saved();
        }
        if imp.can_be_deleted_for_all_users.get() != props.can_be_deleted_for_all_users {
            imp.can_be_deleted_for_all_users
                .set(props.can_be_deleted_for_all_users);
            self.notify_can_be_deleted_for_all_users();
        }
        imp.properties.replace(Some(props));
    }

    /// Forum topic id this message belongs to, if TDLib tagged it with one.
    /// Thread/direct-messages/saved-messages topics are not forum topics.
    pub(crate) fn topic_forum_id(&self) -> Option<i32> {
        match self.imp().topic_id.borrow().as_ref() {
            Some(tdlib::enums::MessageTopic::Forum(data)) => Some(data.forum_topic_id),
            _ => None,
        }
    }

    /// How the message self-destructs (`None` for ordinary messages). Read
    /// the time left from the `self-destruct-in` property.
    pub(crate) fn self_destruct_type(&self) -> Option<tdlib::enums::MessageSelfDestructType> {
        self.imp().self_destruct_type.borrow().clone()
    }

    fn set_self_destruct(
        &self,
        self_destruct_type: Option<tdlib::enums::MessageSelfDestructType>,
        self_destruct_in: f64,
    ) {
        let imp = self.imp();
        let type_changed = *imp.self_destruct_type.borrow() != self_destruct_type;
        // TDLib repeats the remaining time with every copy of the message;
        // only a start (or a restart) of the timer is a change worth a notify.
        let was_running = imp.self_destruct_left.get() > 0.0;
        imp.self_destruct_type.replace(self_destruct_type);
        imp.self_destruct_left.set(self_destruct_in);
        imp.self_destruct_stamp.set(glib::monotonic_time());
        if type_changed || was_running != (self_destruct_in > 0.0) {
            self.notify_self_destruct_in();
        }
    }

    /// `updateMessageContentOpened`: a voice note becomes listened, a video
    /// note viewed, and a self-destruct timer starts.
    fn content_opened(&self) {
        use tdlib::enums::MessageContent;
        use tdlib::enums::MessageSelfDestructType;

        match self.content().0 {
            MessageContent::MessageVoiceNote(mut data) if !data.is_listened => {
                data.is_listened = true;
                self.set_content(model::BoxedMessageContent(
                    MessageContent::MessageVoiceNote(data),
                ));
            }
            MessageContent::MessageVideoNote(mut data) if !data.is_viewed => {
                data.is_viewed = true;
                self.set_content(model::BoxedMessageContent(
                    MessageContent::MessageVideoNote(data),
                ));
            }
            _ => {}
        }

        let imp = self.imp();
        let timer = match imp.self_destruct_type.borrow().as_ref() {
            Some(MessageSelfDestructType::Timer(data)) => Some(data.self_destruct_time),
            Some(MessageSelfDestructType::Immediately) | None => None,
        };
        if let Some(seconds) = timer
            && imp.self_destruct_left.get() <= 0.0
        {
            imp.self_destruct_left.set(f64::from(seconds));
            imp.self_destruct_stamp.set(glib::monotonic_time());
            self.notify_self_destruct_in();
        }
    }

    weak_getter!(chat_, chat, model::Chat);

    pub(crate) fn update_from_td_message(&self, td_message: tdlib::types::Message) {
        let imp = self.imp();

        if self.id() != td_message.id {
            imp.id.set(td_message.id);
            self.notify_id();
            // The message has left the outbox: what was allowed for the
            // pending copy (nothing but deleting it) no longer holds.
            imp.properties_requested.set(false);
        }

        if self.is_outgoing() != td_message.is_outgoing {
            imp.is_outgoing.set(td_message.is_outgoing);
            self.notify_is_outgoing();
        }

        // Permissions come from `ensure_properties` (a failed first attempt
        // left the guard reset, so this retries).
        self.ensure_properties();

        imp.sending_state.replace(
            td_message
                .sending_state
                .map(model::BoxedMessageSendingState),
        );
        self.notify_sending_state();

        if self.date() != td_message.date {
            imp.date.set(td_message.date);
            self.notify_date();
        }

        self.interaction_info().update(td_message.interaction_info);
        imp.forward_info.replace(
            td_message
                .forward_info
                .map(|forward_info| model::MessageForwardInfo::new(&self.chat_(), forward_info)),
        );
        self.notify_forward_info();

        let reply_to = td_message.reply_to.map(model::BoxedMessageReplyTo);
        if self.reply_to() != reply_to {
            imp.reply_to.replace(reply_to);
            self.notify_reply_to();
        }

        // A bot editing only its inline keyboard keeps the content identical, so
        // the markup notify must fire unconditionally for the bubble to rebuild.
        imp.reply_markup
            .replace(td_message.reply_markup.map(model::BoxedReplyMarkup));
        self.notify_reply_markup();

        self.set_content(model::BoxedMessageContent(td_message.content));
        self.set_is_edited(td_message.edit_date > 0);
        self.set_is_pinned(td_message.is_pinned);
        // A chat converted to a forum moves messages between topics.
        *imp.topic_id.borrow_mut() = td_message.topic_id;
        if imp.can_be_saved.get() != td_message.can_be_saved {
            imp.can_be_saved.set(td_message.can_be_saved);
            self.notify_can_be_saved();
        }
        self.set_self_destruct(td_message.self_destruct_type, td_message.self_destruct_in);
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            MessageContent(data) => {
                let new_content = model::BoxedMessageContent(data.new_content);
                self.set_content(new_content);
            }
            MessageEdited(data) => self.set_is_edited(data.edit_date > 0),
            MessageIsPinned(data) => self.set_is_pinned(data.is_pinned),
            MessageInteractionInfo(data) => self.interaction_info().update(data.interaction_info),
            MessageContentOpened(_) => self.content_opened(),
            _ => {}
        }
    }

    fn set_content(&self, content: model::BoxedMessageContent) {
        if self.content() == content {
            return;
        }
        self.imp().content.replace(content);
        self.notify_content();
    }

    fn set_is_edited(&self, is_edited: bool) {
        if self.is_edited() == is_edited {
            return;
        }
        self.imp().is_edited.set(is_edited);
        self.notify_is_edited();
    }

    fn set_is_pinned(&self, is_pinned: bool) {
        if self.is_pinned() == is_pinned {
            return;
        }
        self.imp().is_pinned.set(is_pinned);
        self.notify_is_pinned();
    }

    /// The forwarder this message is visually attributed to (avatar and bubble
    /// grouping): in Saved Messages any forward; in private and secret chats
    /// only forwards from someone other than the chat's peer — the peer's own
    /// messages need no avatar anchor (tdesktop). `None` means attribute to
    /// the sender. `MergeFingerprint::new` groups rows by the same identity.
    pub(crate) fn attributed_forward_origin(&self) -> Option<model::MessageForwardOrigin> {
        let origin = self.forward_info()?.origin();
        let chat = self.chat_();
        if chat.is_own_chat() {
            return Some(origin);
        }
        let peer = match chat.chat_type() {
            model::ChatType::Private(user) => user.id(),
            model::ChatType::Secret(secret) => secret.user()?.id(),
            _ => return None,
        };
        (!matches!(
            &origin,
            model::MessageForwardOrigin::User(user) if user.id() == peer
        ))
        .then_some(origin)
    }

    pub(crate) fn sender_name_expression(&self) -> gtk::Expression {
        match self.sender() {
            MessageSender::User(user) => {
                let user_expression = gtk::ConstantExpression::new(user);
                expressions::user_display_name(&user_expression)
            }
            MessageSender::Chat(chat) => gtk::ConstantExpression::new(chat)
                .chain_property::<model::Chat>("title")
                .upcast(),
        }
    }

    pub(crate) fn sender_display_name_expression(&self) -> gtk::Expression {
        if self.chat_().is_own_chat() {
            self.forward_info()
                .map(|forward_info| forward_info.origin())
                .map(|forward_origin| match forward_origin {
                    model::MessageForwardOrigin::User(user) => {
                        let user_expression = gtk::ObjectExpression::new(&user);
                        expressions::user_display_name(&user_expression)
                    }
                    model::MessageForwardOrigin::Chat { chat, .. }
                    | model::MessageForwardOrigin::Channel { chat, .. } => {
                        gtk::ConstantExpression::new(chat)
                            .chain_property::<model::Chat>("title")
                            .upcast()
                    }
                    model::MessageForwardOrigin::HiddenUser { sender_name }
                    | model::MessageForwardOrigin::MessageImport { sender_name } => {
                        gtk::ConstantExpression::new(sender_name).upcast()
                    }
                })
                .unwrap_or_else(|| self.sender_name_expression())
        } else {
            self.sender_name_expression()
        }
    }
}
