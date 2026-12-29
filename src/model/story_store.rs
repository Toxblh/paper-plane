//! Everything TDLib tells the session about stories: the two story lists,
//! the active stories of every announced chat, a cache of full stories and
//! the stealth mode state.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use glib::Properties;
use glib::subclass::Signal;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::model::StoryListKind;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::StoryStore)]
    pub(crate) struct StoryStore {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) main_list: OnceCell<model::ActiveStoriesList>,
        pub(super) archive_list: OnceCell<model::ActiveStoriesList>,
        /// Active stories by poster chat, including chats shown in no list.
        pub(super) active: RefCell<HashMap<i64, model::ActiveStories>>,
        /// Full stories by `(poster chat, story id)`.
        pub(super) stories: RefCell<HashMap<(i64, i32), Rc<tdlib::types::Story>>>,
        /// Unix time until which stealth mode is active; 0 when disabled.
        #[property(get)]
        pub(super) stealth_active_until: Cell<i32>,
        /// Unix time when stealth mode can be enabled again; 0 without cooldown.
        #[property(get)]
        pub(super) stealth_cooldown_until: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StoryStore {
        const NAME: &'static str = "StoryStore";
        type Type = super::StoryStore;
    }

    #[glib::derived_properties]
    impl ObjectImpl for StoryStore {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // (poster chat id, story id): the cached story changed.
                    Signal::builder("story-changed")
                        .param_types([i64::static_type(), i32::static_type()])
                        .build(),
                    // (poster chat id, story id): the story became inaccessible.
                    Signal::builder("story-deleted")
                        .param_types([i64::static_type(), i32::static_type()])
                        .build(),
                    // (poster chat id, temporary story id, final story id).
                    Signal::builder("story-post-succeeded")
                        .param_types([
                            i64::static_type(),
                            i32::static_type(),
                            i32::static_type(),
                        ])
                        .build(),
                    // (poster chat id): the active stories of the chat
                    // changed (appeared, were read, went away).
                    Signal::builder("active-stories-changed")
                        .param_types([i64::static_type()])
                        .build(),
                    // (readable reason).
                    Signal::builder("story-post-failed")
                        .param_types([String::static_type()])
                        .build(),
                ]
            })
        }
    }
}

glib::wrapper! {
    pub(crate) struct StoryStore(ObjectSubclass<imp::StoryStore>);
}

impl StoryStore {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    /// The story list of `kind`; `None` kind has no list.
    pub(crate) fn list(&self, kind: StoryListKind) -> Option<model::ActiveStoriesList> {
        let imp = self.imp();
        let session = self.session()?;
        match kind {
            StoryListKind::None => None,
            StoryListKind::Main => Some(
                imp.main_list
                    .get_or_init(|| model::ActiveStoriesList::new(&session, kind))
                    .clone(),
            ),
            StoryListKind::Archive => Some(
                imp.archive_list
                    .get_or_init(|| model::ActiveStoriesList::new(&session, kind))
                    .clone(),
            ),
        }
    }

    /// The active stories of a chat, when TDLib announced any.
    pub(crate) fn active_stories(&self, chat_id: i64) -> Option<model::ActiveStories> {
        self.imp().active.borrow().get(&chat_id).cloned()
    }

    /// The cached full story.
    pub(crate) fn story(&self, chat_id: i64, story_id: i32) -> Option<Rc<tdlib::types::Story>> {
        self.imp().stories.borrow().get(&(chat_id, story_id)).cloned()
    }

    /// Stores a story received from a request and returns the shared copy.
    /// Does not emit `story-changed`: the caller already has the story.
    pub(crate) fn cache_story(&self, story: tdlib::types::Story) -> Rc<tdlib::types::Story> {
        let story = Rc::new(story);
        self.imp()
            .stories
            .borrow_mut()
            .insert((story.poster_chat_id, story.id), story.clone());
        story
    }

    /// The full story: from the cache, or through `getStory` (a network
    /// request unless TDLib has it locally). An expired or deleted story
    /// answers with an error.
    pub(crate) async fn fetch_story(
        &self,
        chat_id: i64,
        story_id: i32,
    ) -> Result<Rc<tdlib::types::Story>, tdlib::types::Error> {
        if let Some(story) = self.story(chat_id, story_id) {
            return Ok(story);
        }
        let Some(session) = self.session() else {
            return Err(tdlib::types::Error {
                code: 500,
                message: "The session is gone".to_owned(),
            });
        };
        let tdlib::enums::Story::Story(story) =
            tdlib::functions::get_story(chat_id, story_id, false, session.client_().id()).await?;
        Ok(self.cache_story(story))
    }

    /// Fetches the active stories of a chat that is in no loaded list
    /// (`getChatActiveStories`) and tracks them like an update would.
    pub(crate) async fn fetch_active_stories(
        &self,
        chat_id: i64,
    ) -> Result<Option<model::ActiveStories>, tdlib::types::Error> {
        let Some(session) = self.session() else {
            return Ok(None);
        };
        let tdlib::enums::ChatActiveStories::ChatActiveStories(active) =
            tdlib::functions::get_chat_active_stories(chat_id, session.client_().id()).await?;
        self.apply_active_stories(active);
        Ok(self.active_stories(chat_id))
    }

    fn apply_active_stories(&self, td: tdlib::types::ChatActiveStories) {
        let imp = self.imp();
        let chat_id = td.chat_id;
        let is_empty = td.stories.is_empty();

        let existing = self.active_stories(chat_id);
        let item = match existing {
            Some(item) => item,
            None => {
                if is_empty {
                    return;
                }
                let Some(chat) = self.session().and_then(|session| session.try_chat(chat_id))
                else {
                    log::warn!("Active stories of the unknown chat {chat_id}");
                    return;
                };
                let item = model::ActiveStories::new(&chat);
                imp.active.borrow_mut().insert(chat_id, item.clone());
                item
            }
        };

        item.update(td);

        if is_empty {
            imp.active.borrow_mut().remove(&chat_id);
        }
        for kind in [StoryListKind::Main, StoryListKind::Archive] {
            if let Some(list) = self.list(kind) {
                if is_empty {
                    list.remove(chat_id);
                } else {
                    list.sync(&item);
                }
            }
        }
        self.emit_by_name::<()>("active-stories-changed", &[&chat_id]);
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update;

        let imp = self.imp();
        match update {
            Update::Story(data) => {
                let (chat_id, story_id) = (data.story.poster_chat_id, data.story.id);
                self.cache_story(data.story);
                self.emit_by_name::<()>("story-changed", &[&chat_id, &story_id]);
            }
            Update::StoryDeleted(data) => {
                imp.stories
                    .borrow_mut()
                    .remove(&(data.story_poster_chat_id, data.story_id));
                self.emit_by_name::<()>(
                    "story-deleted",
                    &[&data.story_poster_chat_id, &data.story_id],
                );
            }
            Update::StoryPostSucceeded(data) => {
                let (chat_id, story_id) = (data.story.poster_chat_id, data.story.id);
                imp.stories
                    .borrow_mut()
                    .remove(&(chat_id, data.old_story_id));
                self.cache_story(data.story);
                self.emit_by_name::<()>(
                    "story-post-succeeded",
                    &[&chat_id, &data.old_story_id, &story_id],
                );
                self.emit_by_name::<()>("story-changed", &[&chat_id, &story_id]);
            }
            Update::StoryPostFailed(data) => {
                let text = model::story::post_failed_text(&data.error, data.error_type.as_ref());
                let (chat_id, story_id) = (data.story.poster_chat_id, data.story.id);
                self.cache_story(data.story);
                self.emit_by_name::<()>("story-changed", &[&chat_id, &story_id]);
                self.emit_by_name::<()>("story-post-failed", &[&text]);
            }
            Update::ChatActiveStories(data) => self.apply_active_stories(data.active_stories),
            Update::StoryListChatCount(data) => {
                if let Some(list) = self.list(StoryListKind::from_td(Some(&data.story_list))) {
                    list.set_chat_count(data.chat_count);
                }
            }
            Update::StoryStealthMode(data) => {
                if imp.stealth_active_until.replace(data.active_until_date)
                    != data.active_until_date
                {
                    self.notify_stealth_active_until();
                }
                if imp.stealth_cooldown_until.replace(data.cooldown_until_date)
                    != data.cooldown_until_date
                {
                    self.notify_stealth_cooldown_until();
                }
            }
            other => log::warn!("Unexpected update routed to the story store: {other:?}"),
        }
    }

    pub(crate) fn connect_active_stories_changed<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("active-stories-changed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj, values[1].get().unwrap());
            None
        })
    }

    pub(crate) fn connect_story_changed<F: Fn(&Self, i64, i32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("story-changed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj, values[1].get().unwrap(), values[2].get().unwrap());
            None
        })
    }

    pub(crate) fn connect_story_deleted<F: Fn(&Self, i64, i32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("story-deleted", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj, values[1].get().unwrap(), values[2].get().unwrap());
            None
        })
    }

    pub(crate) fn connect_story_post_succeeded<F: Fn(&Self, i64, i32, i32) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("story-post-succeeded", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(
                &obj,
                values[1].get().unwrap(),
                values[2].get().unwrap(),
                values[3].get().unwrap(),
            );
            None
        })
    }

    pub(crate) fn connect_story_post_failed<F: Fn(&Self, String) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("story-post-failed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(&obj, values[1].get().unwrap());
            None
        })
    }
}
