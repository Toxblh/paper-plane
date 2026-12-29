//! A story list (main or archive): the chats with active stories, in the
//! order TDLib prescribes.

use std::cell::Cell;
use std::cell::RefCell;

use glib::Properties;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::model::StoryListKind;
use crate::utils;

/// The sort key of an entry: `(order, chat_id)`, compared in descending
/// order ("Stories must be sorted by the pair (order, story_poster_chat_id)
/// in descending order").
pub(crate) type StoryListKey = (i64, i64);

/// Where an entry with `key` belongs in `sorted` (descending keys).
pub(crate) fn insert_position(sorted: &[StoryListKey], key: StoryListKey) -> usize {
    sorted.partition_point(|other| *other > key)
}

/// What an update of one chat does to the list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ListChange {
    /// Nothing moves.
    None,
    Insert(usize),
    Remove(usize),
    /// The entry leaves `from` and is inserted at `to` (an index in the list
    /// without the entry).
    Move { from: usize, to: usize },
}

/// Computes the change for a chat whose new key is `new_key` (`None` when it
/// must not be listed). `keys` is the current list, `chat_id` identifies the
/// entry.
pub(crate) fn plan_change(
    keys: &[StoryListKey],
    chat_id: i64,
    new_key: Option<StoryListKey>,
) -> ListChange {
    let current = keys.iter().position(|(_, id)| *id == chat_id);
    match (current, new_key) {
        (None, None) => ListChange::None,
        (None, Some(key)) => ListChange::Insert(insert_position(keys, key)),
        (Some(from), None) => ListChange::Remove(from),
        (Some(from), Some(key)) => {
            let mut without = keys.to_vec();
            without.remove(from);
            let to = insert_position(&without, key);
            if to == from {
                ListChange::None
            } else {
                ListChange::Move { from, to }
            }
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::ActiveStoriesList)]
    pub(crate) struct ActiveStoriesList {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only, builder(StoryListKind::default()))]
        pub(super) kind: Cell<StoryListKind>,
        /// Approximate total number of chats in the list
        /// (`updateStoryListChatCount`).
        #[property(get)]
        pub(super) chat_count: Cell<i32>,
        #[property(get)]
        pub(super) loading: Cell<bool>,
        /// True once `loadActiveStories` answered 404: nothing more to page.
        #[property(get)]
        pub(super) all_loaded: Cell<bool>,
        /// Entries with the key they were inserted under, sorted descending.
        pub(super) entries: RefCell<Vec<(StoryListKey, model::ActiveStories)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ActiveStoriesList {
        const NAME: &'static str = "ActiveStoriesList";
        type Type = super::ActiveStoriesList;
        type Interfaces = (gio::ListModel,);
    }

    #[glib::derived_properties]
    impl ObjectImpl for ActiveStoriesList {}

    impl ListModelImpl for ActiveStoriesList {
        fn item_type(&self) -> glib::Type {
            model::ActiveStories::static_type()
        }

        fn n_items(&self) -> u32 {
            self.entries.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.entries
                .borrow()
                .get(position as usize)
                .map(|(_, item)| item.clone().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct ActiveStoriesList(ObjectSubclass<imp::ActiveStoriesList>)
        @implements gio::ListModel;
}

impl ActiveStoriesList {
    pub(crate) fn new(session: &model::ClientStateSession, kind: StoryListKind) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("kind", kind)
            .build()
    }

    fn keys(&self) -> Vec<StoryListKey> {
        self.imp()
            .entries
            .borrow()
            .iter()
            .map(|(key, _)| *key)
            .collect()
    }

    /// Places `item` where its current `order` and `list` put it: inserted,
    /// moved (keeping the object identity) or removed.
    pub(crate) fn sync(&self, item: &model::ActiveStories) {
        let imp = self.imp();
        let chat_id = item.chat_id();
        let new_key = (item.list() == self.kind() && item.order() != 0 && item.story_count() > 0)
            .then(|| (item.order(), chat_id));

        let change = plan_change(&self.keys(), chat_id, new_key);
        match change {
            ListChange::None => {
                // The key may have changed without moving the entry.
                if let Some(key) = new_key
                    && let Some(entry) = imp
                        .entries
                        .borrow_mut()
                        .iter_mut()
                        .find(|(_, other)| other.chat_id() == chat_id)
                {
                    entry.0 = key;
                }
            }
            ListChange::Insert(position) => {
                imp.entries
                    .borrow_mut()
                    .insert(position, (new_key.unwrap(), item.clone()));
                self.items_changed(position as u32, 0, 1);
            }
            ListChange::Remove(position) => {
                imp.entries.borrow_mut().remove(position);
                self.items_changed(position as u32, 1, 0);
            }
            ListChange::Move { from, to } => {
                let entry = imp.entries.borrow_mut().remove(from);
                self.items_changed(from as u32, 1, 0);
                imp.entries
                    .borrow_mut()
                    .insert(to, (new_key.unwrap(), entry.1));
                self.items_changed(to as u32, 0, 1);
            }
        }
    }

    /// Drops the entry of a chat whose stories all went away.
    pub(crate) fn remove(&self, chat_id: i64) {
        let position = self
            .imp()
            .entries
            .borrow()
            .iter()
            .position(|(_, item)| item.chat_id() == chat_id);
        if let Some(position) = position {
            self.imp().entries.borrow_mut().remove(position);
            self.items_changed(position as u32, 1, 0);
        }
    }

    pub(crate) fn set_chat_count(&self, chat_count: i32) {
        if self.imp().chat_count.replace(chat_count) != chat_count {
            self.notify_chat_count();
        }
    }

    fn set_loading(&self, loading: bool) {
        if self.imp().loading.replace(loading) != loading {
            self.notify_loading();
        }
    }

    /// Asks TDLib for the next page (`loadActiveStories`); the chats arrive
    /// through `updateChatActiveStories`. Does nothing while a page is on
    /// its way or after the end was reached.
    pub(crate) fn load_more(&self) {
        if self.loading() || self.all_loaded() {
            return;
        }
        let Some(td_list) = self.kind().to_td() else {
            return;
        };
        let Some(session) = self.session() else {
            return;
        };
        let client_id = session.client_().id();
        self.set_loading(true);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::load_active_stories(td_list, client_id).await;
                if let Err(e) = result {
                    if e.code != 404 {
                        log::warn!("Failed to load active stories: {e:?}");
                    }
                    // 404 is the documented end of the list; any other error
                    // also stops paging so a failing request is not retried
                    // on every scroll.
                    obj.imp().all_loaded.set(true);
                    obj.notify_all_loaded();
                }
                obj.set_loading(false);
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descending_by_order_then_chat_id() {
        let keys = [(30, 5), (20, 9), (20, 4), (10, 1)];
        assert_eq!(insert_position(&keys, (40, 1)), 0);
        assert_eq!(insert_position(&keys, (25, 1)), 1);
        // Equal order: the larger chat id goes first.
        assert_eq!(insert_position(&keys, (20, 7)), 2);
        assert_eq!(insert_position(&keys, (20, 2)), 3);
        assert_eq!(insert_position(&keys, (5, 100)), 4);
        assert_eq!(insert_position(&[], (5, 100)), 0);
    }

    fn apply(keys: &mut Vec<StoryListKey>, chat_id: i64, new_key: Option<StoryListKey>) {
        match plan_change(keys, chat_id, new_key) {
            ListChange::None => {
                if let (Some(key), Some(entry)) =
                    (new_key, keys.iter_mut().find(|(_, id)| *id == chat_id))
                {
                    *entry = key;
                }
            }
            ListChange::Insert(position) => keys.insert(position, new_key.unwrap()),
            ListChange::Remove(position) => {
                keys.remove(position);
            }
            ListChange::Move { from, to } => {
                keys.remove(from);
                keys.insert(to, new_key.unwrap());
            }
        }
    }

    #[test]
    fn updates_keep_the_list_sorted() {
        let mut keys = Vec::new();
        apply(&mut keys, 1, Some((10, 1)));
        apply(&mut keys, 2, Some((30, 2)));
        apply(&mut keys, 3, Some((20, 3)));
        assert_eq!(keys, [(30, 2), (20, 3), (10, 1)]);

        // A new story bumps chat 1 to the front.
        apply(&mut keys, 1, Some((40, 1)));
        assert_eq!(keys, [(40, 1), (30, 2), (20, 3)]);

        // Reading everything sinks chat 1 to the end.
        apply(&mut keys, 1, Some((5, 1)));
        assert_eq!(keys, [(30, 2), (20, 3), (5, 1)]);

        // Order 0 / other list: the chat leaves.
        apply(&mut keys, 3, None);
        assert_eq!(keys, [(30, 2), (5, 1)]);

        // Unknown chat leaving is a no-op.
        apply(&mut keys, 77, None);
        assert_eq!(keys, [(30, 2), (5, 1)]);
    }

    #[test]
    fn key_change_without_move_is_not_a_move() {
        let keys = [(30, 2), (20, 3), (10, 1)];
        assert_eq!(plan_change(&keys, 3, Some((25, 3))), ListChange::None);
        assert_eq!(
            plan_change(&keys, 3, Some((35, 3))),
            ListChange::Move { from: 1, to: 0 }
        );
        assert_eq!(
            plan_change(&keys, 3, Some((1, 3))),
            ListChange::Move { from: 1, to: 2 }
        );
        assert_eq!(plan_change(&keys, 3, None), ListChange::Remove(1));
        assert_eq!(plan_change(&keys, 9, Some((15, 9))), ListChange::Insert(2));
    }
}
