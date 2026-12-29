use std::cell::Cell;

use glib::Properties;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Where a topic with `order` belongs in a list sorted by descending order
/// (ties broken by descending id, like TDLib's chat lists).
fn insert_position(sorted: &[(i64, i64)], order: i64, id: i64) -> usize {
    sorted.partition_point(|&(other_order, other_id)| (other_order, other_id) > (order, id))
}

mod imp {
    use super::*;

    #[derive(Debug, Properties)]
    #[properties(wrapper_type = super::SavedMessagesTopicList)]
    pub(crate) struct SavedMessagesTopicList {
        /// `glib::BoxedAnyObject`s holding a `tdlib::types::SavedMessagesTopic`,
        /// sorted by descending `order`.
        pub(super) store: gio::ListStore,
        /// Approximate total number of topics (`updateSavedMessagesTopicCount`).
        #[property(get, set)]
        pub(super) topic_count: Cell<i32>,
    }

    impl Default for SavedMessagesTopicList {
        fn default() -> Self {
            Self {
                store: gio::ListStore::new::<glib::BoxedAnyObject>(),
                topic_count: Cell::new(0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SavedMessagesTopicList {
        const NAME: &'static str = "SavedMessagesTopicList";
        type Type = super::SavedMessagesTopicList;
    }

    #[glib::derived_properties]
    impl ObjectImpl for SavedMessagesTopicList {}
}

glib::wrapper! {
    /// The Saved Messages topics TDLib announced through
    /// `updateSavedMessagesTopic`, kept in display order.
    pub(crate) struct SavedMessagesTopicList(ObjectSubclass<imp::SavedMessagesTopicList>);
}

impl Default for SavedMessagesTopicList {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SavedMessagesTopicList {
    /// The list model of topics (`glib::BoxedAnyObject` of
    /// `tdlib::types::SavedMessagesTopic`).
    pub(crate) fn store(&self) -> gio::ListStore {
        self.imp().store.clone()
    }

    fn keys(&self) -> Vec<(i64, i64)> {
        let store = &self.imp().store;
        (0..store.n_items())
            .filter_map(|i| store.item(i).and_downcast::<glib::BoxedAnyObject>())
            .map(|item| {
                let topic = item.borrow::<tdlib::types::SavedMessagesTopic>();
                (topic.order, topic.id)
            })
            .collect()
    }

    /// Applies `updateSavedMessagesTopic`: a topic with order 0 leaves the
    /// list, any other is inserted or moved to its sorted position.
    pub(crate) fn apply(&self, topic: tdlib::types::SavedMessagesTopic) {
        let store = &self.imp().store;
        if let Some(position) = self.keys().iter().position(|&(_, id)| id == topic.id) {
            store.remove(position as u32);
        }
        if topic.order == 0 {
            return;
        }
        let position = insert_position(&self.keys(), topic.order, topic.id);
        store.insert(position as u32, &glib::BoxedAnyObject::new(topic));
    }
}

#[cfg(test)]
mod tests {
    use super::insert_position;

    #[test]
    fn topics_sort_by_descending_order() {
        let sorted = [(30, 1), (20, 2), (10, 3)];
        assert_eq!(insert_position(&sorted, 40, 9), 0);
        assert_eq!(insert_position(&sorted, 25, 9), 1);
        assert_eq!(insert_position(&sorted, 5, 9), 3);
        assert_eq!(insert_position(&[], 5, 9), 0);
    }

    #[test]
    fn equal_orders_break_ties_by_descending_id() {
        let sorted = [(20, 7), (20, 3)];
        assert_eq!(insert_position(&sorted, 20, 5), 1);
        assert_eq!(insert_position(&sorted, 20, 9), 0);
        assert_eq!(insert_position(&sorted, 20, 1), 2);
    }
}
