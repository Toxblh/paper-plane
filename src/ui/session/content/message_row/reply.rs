use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::ParamSpec;
use glib::Properties;
use glib::Value;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::MessageReply)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/reply.ui")]
    pub(crate) struct MessageReply {
        pub(super) sender_color_class: RefCell<Option<String>>,
        /// Follows the name of the replied-to message's sender.
        pub(super) name_watch: super::super::base::NameWatch,
        /// Counts the binds, so a lookup that returns after the header was
        /// bound to another message is dropped.
        pub(super) generation: Cell<u64>,
        /// Whether clicks reach the header through its message row
        /// ([`MessageReply::activate`]) instead of a gesture of its own.
        #[property(get, set, construct_only)]
        pub(super) routed: Cell<bool>,
        /// The replied-to message id when it can be jumped to (0 otherwise), so
        /// clicking the preview can jump to it.
        pub(super) replied_message_id: Cell<i64>,
        /// The chat the replied-to message lives in; when it differs from the
        /// viewing chat the jump switches chats (Replies chat quotes).
        pub(super) replied_chat_id: Cell<i64>,

        #[property(get, set, construct_only)]
        pub(super) message: glib::WeakRef<model::Message>,
        /// The message the header is bound to now (`message` only seeds it).
        pub(super) bound: glib::WeakRef<model::Message>,

        #[template_child]
        pub(super) separator: TemplateChild<gtk::Separator>,
        #[template_child]
        pub(super) labels_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) message_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReply {
        const NAME: &'static str = "PaplMessageReply";
        type Type = super::MessageReply;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.set_css_name("messagereply");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageReply {
        fn properties() -> &'static [ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &Value, pspec: &ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &ParamSpec) -> Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.message_label.set_label(&gettext("Loading…"));

            let obj = self.obj();

            // Clicking the reply preview jumps to the original message. Inside a
            // message bubble the row's own click gesture delivers the click.
            obj.set_cursor_from_name(Some("pointer"));
            if !self.routed.get() {
                let click = gtk::GestureClick::new();
                click.connect_released(clone!(
                    #[weak]
                    obj,
                    move |gesture, _, _, _| {
                        if obj.activate() {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                        }
                    }
                ));
                obj.add_controller(click);
            }

            if let Some(message) = self.message.upgrade() {
                obj.rebind(&message);
            }
        }

        fn dispose(&self) {
            self.dispose_template();
        }
    }

    impl WidgetImpl for MessageReply {}
}

glib::wrapper! {
    pub(crate) struct MessageReply(ObjectSubclass<imp::MessageReply>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageReply {
    pub(crate) fn new(message: &model::Message) -> Self {
        glib::Object::builder().property("message", message).build()
    }

    /// A header without a click gesture: whoever hosts it calls
    /// [`Self::activate`] for a click that lands on it.
    pub(crate) fn new_routed(message: &model::Message) -> Self {
        glib::Object::builder()
            .property("message", message)
            .property("routed", true)
            .build()
    }

    /// Jumps to the replied-to message. Returns whether there was one to jump to.
    pub(crate) fn activate(&self) -> bool {
        let imp = self.imp();
        let message_id = imp.replied_message_id.get();
        let chat_id = imp.replied_chat_id.get();
        if message_id == 0 {
            return false;
        }
        let Some(chat_history) = utils::ancestor::<_, ui::ChatHistory>(self) else {
            return false;
        };
        let viewing_same_chat =
            chat_id == 0 || chat_history.chat().is_some_and(|chat| chat.id() == chat_id);
        if viewing_same_chat {
            chat_history.focus_message(message_id);
        } else if let Some(session) = utils::ancestor::<_, ui::Session>(self) {
            session.open_message_origin(chat_id, message_id);
        }
        true
    }

    /// Shows the reply header of `message`, reusing this widget: a recycled
    /// bubble keeps its header instead of building a new one on every bind.
    pub(crate) fn rebind(&self, message: &model::Message) {
        let imp = self.imp();
        if imp.bound.upgrade().as_ref() == Some(message) {
            return;
        }
        imp.bound.set(Some(message));
        let generation = imp.generation.get() + 1;
        imp.generation.set(generation);

        // Back to the state of a new header until the lookup answers.
        imp.name_watch.clear();
        if let Some(class) = imp.sender_color_class.take() {
            self.remove_css_class(&class);
        }
        imp.sender_label.set_label("");
        imp.message_label.set_label(&gettext("Loading…"));
        imp.replied_message_id.set(0);
        imp.replied_chat_id.set(0);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            message,
            async move {
                obj.load_replied_message(&message, generation).await;
            }
        ));
    }

    async fn load_replied_message(&self, message: &model::Message, generation: u64) {
        let imp = self.imp();

        let is_outgoing = message.is_outgoing();
        let Some(reply_to) = message.reply_to() else {
            return;
        };

        match reply_to.0 {
            tdlib::enums::MessageReplyTo::Message(reply_to) => {
                // Same-chat replies focus in place; cross-chat ones (the Replies
                // chat mirrors replies from other chats) switch chats first.
                imp.replied_message_id.set(reply_to.message_id);
                imp.replied_chat_id.set(if reply_to.chat_id != 0 {
                    reply_to.chat_id
                } else {
                    message.chat_().id()
                });

                let chat = if reply_to.chat_id != 0 {
                    message.chat_().session_().try_chat(reply_to.chat_id)
                } else {
                    Some(message.chat_())
                };
                let mut replied = match chat {
                    Some(chat) => chat.fetch_message(reply_to.message_id).await.ok(),
                    None => None,
                };
                // The origin chat may be unknown to this account (left, or
                // never loaded: the Replies chat and comments quote replies
                // from arbitrary chats), or the message is not reachable by
                // id there. `getRepliedMessage` resolves it from the replying
                // message instead.
                if replied.is_none() {
                    replied = message
                        .chat_()
                        .fetch_replied_message(message.id())
                        .await
                        .ok();
                }
                // Bound to another message while the lookup ran.
                if imp.generation.get() != generation {
                    return;
                }
                match replied {
                    Some(message) => self.update_from_message(&message, is_outgoing),
                    None => {
                        // Still nothing: show the quoted fragment the reply
                        // carries, if any, instead of a bare placeholder.
                        match reply_to.quote.filter(|quote| !quote.text.text.is_empty()) {
                            Some(quote) => imp.message_label.set_label(&quote.text.text),
                            None => imp.message_label.set_label(&gettext("Deleted message")),
                        }
                    }
                };
            }
            tdlib::enums::MessageReplyTo::Story(_) => {
                imp.message_label.set_label(&gettext("Story"));
            }
        };
    }

    pub(crate) fn set_max_char_width(&self, n_chars: i32) {
        self.imp().message_label.set_max_width_chars(n_chars);
        self.imp().sender_label.set_max_width_chars(n_chars);
    }

    fn update_from_message(&self, replied_message: &model::Message, is_outgoing: bool) {
        let imp = self.imp();
        imp.name_watch.clear();

        // Remove the previous color css class
        let mut sender_color_class = imp.sender_color_class.borrow_mut();
        if let Some(class) = sender_color_class.as_ref() {
            self.remove_css_class(class);
        }
        // Show sender label, if needed
        let show_sender = !matches!(
            replied_message.chat_().chat_type(),
            model::ChatType::Supergroup(data) if data.is_channel()
        );
        if show_sender {
            // The name is evaluated here and followed with plain notify
            // handlers, not with an expression kept watching per header.
            let name = |message: &model::Message| {
                message
                    .sender_name_expression()
                    .evaluate_as::<String, glib::Object>(None)
                    .unwrap_or_default()
            };
            imp.sender_label.set_label(&name(replied_message));
            let update = clone!(
                #[weak(rename_to = label)]
                imp.sender_label,
                #[weak]
                replied_message,
                move || label.set_label(&name(&replied_message))
            );
            match replied_message.sender() {
                model::MessageSender::User(user) => {
                    imp.name_watch.watch_user(&user, move |_| update());
                }
                model::MessageSender::Chat(chat) => {
                    imp.name_watch.watch_chat(&chat, move |_| update());
                }
            }

            if !is_outgoing {
                // Color sender label
                if let model::MessageSender::User(user) = replied_message.sender() {
                    let classes = &[
                        "sender-text-red",
                        "sender-text-orange",
                        "sender-text-violet",
                        "sender-text-green",
                        "sender-text-cyan",
                        "sender-text-blue",
                        "sender-text-pink",
                    ];

                    let color_class = classes[user.id() as usize % classes.len()];
                    self.add_css_class(color_class);

                    *sender_color_class = Some(color_class.into());
                }
            }
            imp.sender_label.set_visible(true);
        }

        // Set content label expression

        let caption = strings::message_content(replied_message.clone().as_ref());
        imp.message_label.set_label(&caption);
    }
}
