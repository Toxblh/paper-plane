use std::cell::Cell;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use ui::MessageBaseExt;

use super::base::MessageHandler;
use super::thumb::ThumbLoader;
use super::thumb::ThumbSource;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/app/drey/paper-plane/ui/session/content/message_row/story.ui")]
    #[properties(wrapper_type = super::MessageStory)]
    pub(crate) struct MessageStory {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) handler: MessageHandler,
        pub(super) thumb: ThumbLoader,
        /// Bumped on every rebind and unmap, so a late `getStory` answer for
        /// a recycled row is dropped.
        pub(super) generation: Cell<u64>,
        /// The (poster chat, story) whose `getStory` answer is on screen.
        pub(super) fetched: Cell<Option<(i64, i32)>>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) picture: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) kind_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) poster_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) status_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageStory {
        const NAME: &'static str = "PaplMessageStory";
        type Type = super::MessageStory;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("messagestory");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageStory {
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

    impl WidgetImpl for MessageStory {
        fn map(&self) {
            self.parent_map();
            self.thumb.map();
            self.obj().fetch_story();
        }

        fn unmap(&self) {
            self.thumb.unmap();
            self.generation.set(self.generation.get().wrapping_add(1));
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageStory {}

    #[gtk::template_callbacks]
    impl MessageStory {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }

        /// A click on the card opens the story in the viewer.
        #[template_callback]
        fn on_released(&self, n_press: i32, _x: f64, _y: f64, gesture: &gtk::GestureClick) {
            let obj = self.obj();
            // An expired story has nothing to show; a double click is the
            // row's (default reaction).
            if n_press != 1 || obj.has_css_class("expired") {
                return;
            }
            let Some((chat_id, story_id, _)) = self
                .message
                .upgrade()
                .as_ref()
                .and_then(super::MessageStory::story_key)
            else {
                return;
            };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let target = (chat_id, story_id).to_variant();
            if let Err(e) = obj.activate_action("session.open-story", Some(&target)) {
                log::warn!("Failed to open the story: {e}");
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageStory(ObjectSubclass<imp::MessageStory>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MessageBaseExt for MessageStory {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();
        imp.message_bubble.update_from_message(message, false);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| obj.update_row(message)
        ));
        imp.handler.set(message, handler_id);
        // The row reads `message` (weak) for its actions, so it is set first.
        imp.message.set(Some(message));
        self.update_row(message);

        self.notify("message");
    }
}

impl MessageStory {
    fn story_key(message: &model::Message) -> Option<(i64, i32, bool)> {
        match message.content().0 {
            tdlib::enums::MessageContent::MessageStory(data) => {
                Some((data.story_poster_chat_id, data.story_id, data.via_mention))
            }
            _ => None,
        }
    }

    fn update_row(&self, message: &model::Message) {
        let Some((chat_id, story_id, via_mention)) = Self::story_key(message) else {
            return;
        };
        let imp = self.imp();
        let session = message.chat_().session_();

        imp.kind_label.set_label(&if via_mention {
            gettext("Mentioned you in a story")
        } else {
            gettext("Story")
        });
        let poster = session
            .try_chat(chat_id)
            .map(|chat| chat.title())
            .unwrap_or_default();
        imp.poster_label.set_label(&poster);
        imp.poster_label.set_visible(!poster.is_empty());

        if imp.fetched.get() != Some((chat_id, story_id)) {
            // A recycled row: nothing of the previous story may linger.
            imp.generation.set(imp.generation.get().wrapping_add(1));
            imp.fetched.set(None);
            imp.thumb.clear();
            imp.status_label.set_label("");
            imp.message_bubble.set_label(String::new());
            self.remove_css_class("expired");
            self.fetch_story();
        }
    }

    /// Asks TDLib for the story (a network request unless cached), only while
    /// the row is on screen.
    fn fetch_story(&self) {
        let imp = self.imp();
        if !self.is_mapped() {
            return;
        }
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let Some((chat_id, story_id, _)) = Self::story_key(&message) else {
            return;
        };
        if imp.fetched.get() == Some((chat_id, story_id)) {
            return;
        }
        let generation = imp.generation.get();
        let session = message.chat_().session_();
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_story(chat_id, story_id, false, client_id).await;
                let imp = obj.imp();
                if imp.generation.get() != generation {
                    return;
                }
                imp.fetched.set(Some((chat_id, story_id)));
                match result {
                    Ok(tdlib::enums::Story::Story(story)) => obj.show_story(story, &session),
                    Err(e) => {
                        // TDLib answers an expired or deleted story with an error.
                        log::debug!("Story {chat_id}/{story_id} is unavailable: {e:?}");
                        imp.thumb.clear();
                        imp.status_label
                            .set_label(&gettext("This story has expired"));
                        obj.add_css_class("expired");
                    }
                }
            }
        ));
    }

    fn show_story(&self, story: tdlib::types::Story, session: &model::ClientStateSession) {
        use tdlib::enums::StoryContent;

        let imp = self.imp();
        let (source, status) = match &story.content {
            StoryContent::Photo(data) => (
                ThumbSource::from_photo(&data.photo, 160),
                strings::format_date_time(story.date),
            ),
            StoryContent::Video(data) => (
                ThumbSource::from_thumbnail(
                    data.video.minithumbnail.clone(),
                    data.video.thumbnail.as_ref(),
                    data.video.width,
                    data.video.height,
                ),
                strings::format_date_time(story.date),
            ),
            StoryContent::Live(_) => (ThumbSource::default(), gettext("Live story")),
            StoryContent::Unsupported => (
                ThumbSource::default(),
                gettext("This story is not supported by your version of Paper Plane"),
            ),
        };
        if source.is_empty() {
            imp.thumb.clear();
        } else {
            imp.thumb.set(&imp.picture, source, session);
        }
        imp.status_label.set_label(&status);
        imp.message_bubble
            .set_label(utils::parse_formatted_text(story.caption));
    }
}
