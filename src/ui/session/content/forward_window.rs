use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;

use crate::model;
use crate::types::ChatId;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/forward_window.ui")]
    pub(crate) struct ForwardWindow {
        pub(super) session: RefCell<Option<ui::Session>>,
        /// The window the dialog is presented over.
        pub(super) parent: glib::WeakRef<gtk::Window>,
        pub(super) from_chat_id: Cell<ChatId>,
        pub(super) message_ids: RefCell<Vec<MessageId>>,
        pub(super) search_text: RefCell<String>,
        /// The forum whose topic step is currently shown (forward target).
        pub(super) forum_chat: RefCell<Option<model::Chat>>,
        /// A story to share instead of messages: (poster chat id, story id).
        pub(super) story: Cell<Option<(ChatId, i32)>>,
        /// Pick the chat to answer the one message in instead of forwarding
        /// it there.
        pub(super) reply: Cell<bool>,
        #[template_child]
        pub(super) forward_options: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) hide_sender_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub(super) remove_caption_check: TemplateChild<gtk::CheckButton>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) forward_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) topic_list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) topics_back_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) filter_model: TemplateChild<gtk::FilterListModel>,
        #[template_child]
        pub(super) custom_filter: TemplateChild<gtk::CustomFilter>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ForwardWindow {
        const NAME: &'static str = "PaplForwardWindow";
        type Type = super::ForwardWindow;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ForwardWindow {
        fn constructed(&self) {
            self.parent_constructed();

            // A caption can only be dropped from a copy, which has no
            // sender header either.
            self.remove_caption_check.connect_toggled(clone!(
                #[weak(rename_to = obj)]
                self,
                move |check| {
                    if check.is_active() {
                        obj.hide_sender_check.set_active(true);
                    }
                    obj.hide_sender_check.set_sensitive(!check.is_active());
                }
            ));

            // Match chats whose title contains the current search text.
            self.custom_filter.set_filter_func(clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                false,
                move |item| {
                    let search = obj.search_text.borrow().to_lowercase();
                    if search.is_empty() {
                        return true;
                    }
                    item.downcast_ref::<model::ChatListItem>()
                        .map(|item| item.chat_().title().to_lowercase().contains(&search))
                        .unwrap_or(false)
                }
            ));
        }
    }

    impl WidgetImpl for ForwardWindow {}
    impl AdwDialogImpl for ForwardWindow {}

    #[gtk::template_callbacks]
    impl ForwardWindow {
        #[template_callback]
        fn search_changed(&self) {
            self.search_text
                .replace(self.search_entry.text().to_string());
            self.custom_filter.changed(gtk::FilterChange::Different);
        }

        #[template_callback]
        fn list_activate(&self, pos: u32) {
            let obj = self.obj();
            let Some(item) = self
                .list_view
                .model()
                .and_then(|model| model.item(pos))
                .and_downcast::<model::ChatListItem>()
            else {
                return;
            };

            let chat = item.chat_();
            // A topics-mode forum asks *which* topic to forward into first
            // (tdesktop); unified-mode forums forward at chat level.
            if chat.is_forum() && chat.view_as_topics() {
                obj.enter_topic_step(&chat);
                return;
            }
            obj.forward_to(chat.id(), None);
            obj.close();
        }

        #[template_callback]
        fn topic_activate(&self, pos: u32) {
            let obj = self.obj();
            let Some(chat) = self.forum_chat.borrow().clone() else {
                return;
            };
            let Some(topic) = self
                .topic_list_view
                .model()
                .and_then(|model| model.item(pos))
                .and_downcast::<model::Topic>()
            else {
                return;
            };
            let topic = tdlib::enums::MessageTopic::Forum(tdlib::types::MessageTopicForum {
                forum_topic_id: topic.forum_topic_id(),
            });
            obj.forward_to(chat.id(), Some(topic));
            obj.close();
        }

        #[template_callback]
        fn back_to_chats(&self) {
            self.forward_stack.set_visible_child_name("chats");
            self.topics_back_button.set_visible(false);
            self.search_entry.set_sensitive(true);
        }
    }
}

glib::wrapper! {
    pub(crate) struct ForwardWindow(ObjectSubclass<imp::ForwardWindow>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ForwardWindow {
    pub(crate) fn new(
        parent: Option<&gtk::Window>,
        session: &ui::Session,
        from_chat_id: ChatId,
        message_ids: Vec<MessageId>,
    ) -> Self {
        let obj: Self = glib::Object::new();

        let imp = obj.imp();
        imp.parent.set(parent);
        imp.session.replace(Some(session.clone()));
        imp.from_chat_id.set(from_chat_id);
        imp.message_ids.replace(message_ids);

        if let Some(model) = session.model() {
            imp.filter_model.set_model(Some(&model.main_chat_list()));
        }

        obj
    }

    /// A picker that shares the story `story_id` of `story_poster_chat_id`
    /// into the chosen chat (`inputMessageStory`).
    pub(crate) fn new_for_story(
        parent: Option<&gtk::Window>,
        session: &ui::Session,
        story_poster_chat_id: ChatId,
        story_id: i32,
    ) -> Self {
        let obj = Self::new(parent, session, story_poster_chat_id, Vec::new());
        let imp = obj.imp();
        imp.story.set(Some((story_poster_chat_id, story_id)));
        imp.forward_options.set_visible(false);
        obj.set_title(&gettextrs::gettext("Share Story To…"));
        obj
    }

    /// A picker of the chat in which to answer the message `message_id` of
    /// `from_chat_id`: the reply waits there as a draft
    /// (`inputMessageReplyToExternalMessage`) and that chat is opened.
    pub(crate) fn new_for_reply(
        parent: Option<&gtk::Window>,
        session: &ui::Session,
        from_chat_id: ChatId,
        message_id: MessageId,
    ) -> Self {
        let obj = Self::new(parent, session, from_chat_id, vec![message_id]);
        let imp = obj.imp();
        imp.reply.set(true);
        imp.forward_options.set_visible(false);
        obj.set_title(&gettextrs::gettext("Reply In…"));
        obj
    }

    /// Shows the dialog over the window given at construction: a bottom
    /// sheet on a phone, a floating dialog on a wide window.
    pub(crate) fn present(&self) {
        let parent = self.imp().parent.upgrade();
        AdwDialogExt::present(self, parent.as_ref());
    }

    /// Swaps the picker to the chosen forum's topic step: full topic rows over
    /// the (lazily fetched) topic list; chat search is meaningless there.
    fn enter_topic_step(&self, chat: &model::Chat) {
        let imp = self.imp();
        imp.forum_chat.replace(Some(chat.clone()));
        let list = chat.forum_topic_list();
        let filter = gtk::CustomFilter::new(|item| {
            !item
                .downcast_ref::<model::Topic>()
                .is_some_and(|topic| topic.is_hidden())
        });
        let filtered = gtk::FilterListModel::new(Some(list), Some(filter));
        imp.topic_list_view
            .set_model(Some(&gtk::NoSelection::new(Some(filtered))));
        imp.topic_list_view
            .set_factory(Some(&super::super::sidebar::topic_row_factory(chat)));
        imp.forward_stack.set_visible_child_name("topics");
        imp.topics_back_button.set_visible(true);
        imp.search_entry.set_sensitive(false);
    }

    fn forward_to(&self, to_chat_id: ChatId, topic: Option<tdlib::enums::MessageTopic>) {
        let imp = self.imp();
        let Some(session) = imp.session.borrow().clone() else {
            return;
        };
        let Some(model) = session.model() else {
            return;
        };
        let client_id = model.client_().id();
        let from_chat_id = imp.from_chat_id.get();
        let message_ids = imp.message_ids.borrow().clone();
        let story = imp.story.get();
        if imp.reply.get() {
            let Some(message_id) = message_ids.first().copied() else {
                return;
            };
            utils::spawn(async move {
                let draft = tdlib::types::DraftMessage {
                    reply_to: Some(tdlib::enums::InputMessageReplyTo::ExternalMessage(
                        tdlib::types::InputMessageReplyToExternalMessage {
                            chat_id: from_chat_id,
                            message_id,
                            ..Default::default()
                        },
                    )),
                    date: glib::DateTime::now_local().map_or(0, |now| now.to_unix() as i32),
                    content: tdlib::enums::DraftMessageContent::Text(
                        tdlib::types::DraftMessageContentText {
                            text: tdlib::types::FormattedText::default(),
                            link_preview_options: None,
                        },
                    ),
                    effect_id: 0,
                    suggested_post_info: None,
                };
                // The composer of the chosen chat takes the reply from its
                // draft as the chat opens.
                match tdlib::functions::set_chat_draft_message(
                    to_chat_id,
                    topic,
                    Some(draft),
                    client_id,
                )
                .await
                {
                    Ok(()) => session.select_chat(to_chat_id),
                    Err(e) => {
                        log::warn!("Failed to start a reply in another chat: {e:?}");
                        utils::show_toast(&session, e.message);
                    }
                }
            });
            return;
        }
        let options = ForwardOptions {
            hide_sender: imp.hide_sender_check.is_active(),
            remove_caption: imp.remove_caption_check.is_active(),
        };

        utils::spawn(async move {
            let result = if let Some((story_poster_chat_id, story_id)) = story {
                let content = tdlib::enums::InputMessageContent::InputMessageStory(
                    tdlib::types::InputMessageStory {
                        story_poster_chat_id,
                        story_id,
                    },
                );
                tdlib::functions::send_message(to_chat_id, topic, None, None, content, client_id)
                    .await
                    .map(|_| ())
            } else if let [message_id] = message_ids[..] {
                // One message: the forwarded input content carries the copy
                // options itself.
                let content = forwarded_content(from_chat_id, message_id, options);
                tdlib::functions::send_message(to_chat_id, topic, None, None, content, client_id)
                    .await
                    .map(|_| ())
            } else {
                // Several: one request, so albums stay albums.
                tdlib::functions::forward_messages(
                    to_chat_id,
                    topic,
                    from_chat_id,
                    message_ids,
                    None,
                    options.send_copy(),
                    options.remove_caption,
                    client_id,
                )
                .await
                .map(|_| ())
            };
            if let Err(e) = result {
                log::warn!("Failed to forward a message: {e:?}");
                utils::show_toast(&session, e.message);
            }
        });
    }
}

/// The choices of the forward dialog.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct ForwardOptions {
    hide_sender: bool,
    remove_caption: bool,
}

impl ForwardOptions {
    /// Hiding the sender means sending a copy; so does dropping the caption,
    /// which a true forward cannot do.
    fn send_copy(self) -> bool {
        self.hide_sender || self.remove_caption
    }
}

/// `inputMessageForwarded` for one message with the dialog's options.
fn forwarded_content(
    from_chat_id: ChatId,
    message_id: MessageId,
    options: ForwardOptions,
) -> tdlib::enums::InputMessageContent {
    let copy_options = options
        .send_copy()
        .then_some(tdlib::types::MessageCopyOptions {
            send_copy: true,
            replace_caption: options.remove_caption,
            // No new caption: replacing by nothing removes it.
            new_caption: None,
            new_show_caption_above_media: false,
        });
    tdlib::enums::InputMessageContent::InputMessageForwarded(tdlib::types::InputMessageForwarded {
        from_chat_id,
        message_id,
        in_game_share: false,
        replace_video_start_timestamp: false,
        new_video_start_timestamp: 0,
        copy_options,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_options(options: ForwardOptions) -> Option<tdlib::types::MessageCopyOptions> {
        match forwarded_content(1, 2, options) {
            tdlib::enums::InputMessageContent::InputMessageForwarded(data) => data.copy_options,
            other => panic!("unexpected content: {other:?}"),
        }
    }

    #[test]
    fn plain_forward_has_no_copy_options() {
        assert_eq!(copy_options(ForwardOptions::default()), None);
    }

    #[test]
    fn hiding_the_sender_sends_a_copy_with_its_caption() {
        let options = copy_options(ForwardOptions {
            hide_sender: true,
            remove_caption: false,
        })
        .unwrap();
        assert!(options.send_copy && !options.replace_caption);
    }

    #[test]
    fn removing_the_caption_implies_a_copy() {
        let options = ForwardOptions {
            hide_sender: false,
            remove_caption: true,
        };
        assert!(options.send_copy());
        let options = copy_options(options).unwrap();
        assert!(options.send_copy && options.replace_caption && options.new_caption.is_none());
    }
}
