//! The active (not yet expired) stories of one chat, as announced by
//! `updateChatActiveStories`.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

/// The story list a chat's active stories are shown in.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, glib::Enum)]
#[enum_type(name = "StoryListKind")]
pub(crate) enum StoryListKind {
    /// The stories are not shown in any story list.
    #[default]
    None,
    Main,
    Archive,
}

impl StoryListKind {
    pub(crate) fn from_td(list: Option<&tdlib::enums::StoryList>) -> Self {
        match list {
            None => Self::None,
            Some(tdlib::enums::StoryList::Main) => Self::Main,
            Some(tdlib::enums::StoryList::Archive) => Self::Archive,
        }
    }

    pub(crate) fn to_td(self) -> Option<tdlib::enums::StoryList> {
        match self {
            Self::None => None,
            Self::Main => Some(tdlib::enums::StoryList::Main),
            Self::Archive => Some(tdlib::enums::StoryList::Archive),
        }
    }
}

/// True if any of the stories is newer than the last read one.
pub(crate) fn has_unread(story_ids: &[i32], max_read_story_id: i32) -> bool {
    story_ids.iter().any(|id| *id > max_read_story_id)
}

/// The index of the story a viewer opens first: the oldest unread story, or
/// the first story when everything was read. Stories are in chronological
/// order (increasing identifiers), as TDLib delivers them.
pub(crate) fn first_unread_index(story_ids: &[i32], max_read_story_id: i32) -> usize {
    story_ids
        .iter()
        .position(|id| *id > max_read_story_id)
        .unwrap_or(0)
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ActiveStories)]
    pub(crate) struct ActiveStories {
        #[property(get, set, construct_only)]
        pub(super) chat: OnceCell<model::Chat>,
        /// Sort key inside the story list; 0 when the stories are not listed.
        #[property(get)]
        pub(super) order: Cell<i64>,
        #[property(get, builder(StoryListKind::default()))]
        pub(super) list: Cell<StoryListKind>,
        #[property(get)]
        pub(super) can_be_archived: Cell<bool>,
        #[property(get)]
        pub(super) max_read_story_id: Cell<i32>,
        /// Whether at least one story is unread.
        #[property(get = Self::has_unread)]
        pub(super) has_unread: std::marker::PhantomData<bool>,
        /// Whether an unread story (or, when all are read, any story) is
        /// limited to close friends: the ring is drawn green then.
        #[property(get = Self::is_for_close_friends)]
        pub(super) is_for_close_friends: std::marker::PhantomData<bool>,
        #[property(get = Self::story_count)]
        pub(super) story_count: std::marker::PhantomData<u32>,
        pub(super) stories: RefCell<Vec<tdlib::types::StoryInfo>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ActiveStories {
        const NAME: &'static str = "ActiveStories";
        type Type = super::ActiveStories;
    }

    #[glib::derived_properties]
    impl ObjectImpl for ActiveStories {}

    impl ActiveStories {
        fn has_unread(&self) -> bool {
            super::has_unread(&self.obj().story_ids(), self.max_read_story_id.get())
        }

        fn is_for_close_friends(&self) -> bool {
            let max_read = self.max_read_story_id.get();
            let stories = self.stories.borrow();
            if stories.iter().any(|story| story.story_id > max_read) {
                stories
                    .iter()
                    .any(|story| story.story_id > max_read && story.is_for_close_friends)
            } else {
                stories.iter().any(|story| story.is_for_close_friends)
            }
        }

        fn story_count(&self) -> u32 {
            self.stories.borrow().len() as u32
        }
    }
}

glib::wrapper! {
    pub(crate) struct ActiveStories(ObjectSubclass<imp::ActiveStories>);
}

impl ActiveStories {
    pub(crate) fn new(chat: &model::Chat) -> Self {
        glib::Object::builder().property("chat", chat).build()
    }

    pub(crate) fn chat_id(&self) -> i64 {
        self.chat().id()
    }

    /// The story identifiers, in chronological order.
    pub(crate) fn story_ids(&self) -> Vec<i32> {
        self.imp()
            .stories
            .borrow()
            .iter()
            .map(|story| story.story_id)
            .collect()
    }

    /// Applies an `updateChatActiveStories` payload. Every property is
    /// notified after all values were stored, so observers see one
    /// consistent state.
    pub(crate) fn update(&self, td: tdlib::types::ChatActiveStories) {
        let imp = self.imp();
        let list = StoryListKind::from_td(td.list.as_ref());

        let order_changed = imp.order.replace(td.order) != td.order;
        let list_changed = imp.list.replace(list) != list;
        let archive_changed = imp.can_be_archived.replace(td.can_be_archived) != td.can_be_archived;
        let read_changed =
            imp.max_read_story_id.replace(td.max_read_story_id) != td.max_read_story_id;
        let stories_changed = *imp.stories.borrow() != td.stories;
        if stories_changed {
            imp.stories.replace(td.stories);
        }

        if order_changed {
            self.notify_order();
        }
        if list_changed {
            self.notify_list();
        }
        if archive_changed {
            self.notify_can_be_archived();
        }
        if read_changed {
            self.notify_max_read_story_id();
        }
        if stories_changed {
            self.notify_story_count();
        }
        if read_changed || stories_changed {
            self.notify_has_unread();
            self.notify_is_for_close_friends();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unread_state() {
        assert!(has_unread(&[3, 5, 8], 5));
        assert!(!has_unread(&[3, 5, 8], 8));
        assert!(!has_unread(&[], 0));
        assert!(has_unread(&[1], 0));
    }

    #[test]
    fn opens_at_first_unread() {
        assert_eq!(first_unread_index(&[3, 5, 8], 0), 0);
        assert_eq!(first_unread_index(&[3, 5, 8], 3), 1);
        assert_eq!(first_unread_index(&[3, 5, 8], 6), 2);
        // Everything read: start over from the first story.
        assert_eq!(first_unread_index(&[3, 5, 8], 8), 0);
        assert_eq!(first_unread_index(&[], 8), 0);
    }

    #[test]
    fn list_kind_round_trip() {
        for kind in [StoryListKind::Main, StoryListKind::Archive] {
            assert_eq!(StoryListKind::from_td(kind.to_td().as_ref()), kind);
        }
        assert_eq!(StoryListKind::None.to_td(), None);
        assert_eq!(StoryListKind::from_td(None), StoryListKind::None);
    }
}
