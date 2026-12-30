use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use thiserror::Error;

use crate::model;
use crate::types::ChatId;
use crate::utils;

/// The first screenful: what `fetch()` asks for at once, and what the
/// `loading` property covers. Two to three phone screens of rows.
const CHATS_FIRST_PAGE: i32 = 30;
/// How many chats to request per `loadChats` batch after that.
const CHATS_FETCH_LIMIT: i32 = 30;
/// Up to this many chats the background loader keeps a brisk pace, so a
/// reader who starts scrolling right away does not catch up with it.
const CHATS_EAGER_COUNT: usize = 200;
const CHATS_EAGER_INTERVAL_MS: u64 = 100;
/// Beyond that the rest trickles in, one batch at a time at low priority:
/// a 2000-chat account spreads its ~60 remaining batches over ~25 s of idle
/// time instead of 100 requests in the first five seconds.
const CHATS_IDLE_INTERVAL_MS: u64 = 400;

thread_local! {
    /// The list the user is looking at: the last one `fetch()` was called on
    /// (the sidebar calls it whenever it shows a list). Only this one is
    /// loaded in the background; the others resume when they are shown again.
    static ACTIVE_LIST: RefCell<Option<glib::WeakRef<ChatList>>> = const { RefCell::new(None) };
}

/// A mapped row this close to the end of the loaded chats asks for more.
const CHATS_NEAR_END: usize = 10;

fn is_near_end(position: usize, len: usize) -> bool {
    position + CHATS_NEAR_END >= len
}

/// What the background loader does next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PumpStep {
    /// Nothing to do, or not this list's turn: the task ends. `fetch()`,
    /// `load_more()` and `load_all()` start it again.
    Stop,
    /// Somebody is waiting for more chats: load a batch right away.
    LoadNow,
    /// Idle loading: wait this many milliseconds at low priority, then load
    /// a batch if that is still wanted.
    LoadAfter(u64),
}

#[derive(Debug, Clone, Copy, Default)]
struct PumpState {
    /// TDLib reported the end of the list.
    loaded: bool,
    /// Batches asked for by `load_more()` (the reader reached the end).
    urgent: u32,
    /// `load_all()` is waiting for the whole list.
    want_all: bool,
    /// This is the list on screen.
    active: bool,
    /// Chats in the list so far.
    len: usize,
}

fn pump_step(state: PumpState) -> PumpStep {
    if state.loaded {
        PumpStep::Stop
    } else if state.want_all || state.urgent > 0 {
        PumpStep::LoadNow
    } else if !state.active {
        PumpStep::Stop
    } else if state.len < CHATS_EAGER_COUNT {
        PumpStep::LoadAfter(CHATS_EAGER_INTERVAL_MS)
    } else {
        PumpStep::LoadAfter(CHATS_IDLE_INTERVAL_MS)
    }
}

#[derive(Debug, Error)]
pub(crate) enum ChatListError {
    #[error("{0}")]
    NotFolder(String),
    #[error("TDLib error: {0:?}")]
    Tdlib(tdlib::types::Error),
}

/// Sort key for a chat within the list: `(-order, chat_id)`. The negated order
/// gives a descending sort, and the chat id breaks ties so chats sharing an
/// `order` (e.g. several with `order == 0`) still get distinct, stable keys.
type SortKey = (i64, ChatId);

#[derive(Debug)]
struct Entry<T> {
    key: SortKey,
    item: T,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, glib::Enum)]
#[enum_type(name = "ChatListType")]
pub(crate) enum ChatListType {
    #[default]
    Main,
    Archive,
    Folder,
}
impl From<ChatListType> for Option<tdlib::enums::ChatList> {
    fn from(list_type: ChatListType) -> Self {
        match list_type {
            ChatListType::Main => None,
            ChatListType::Archive => Some(tdlib::enums::ChatList::Archive),
            ChatListType::Folder => Some(tdlib::enums::ChatList::Folder(
                tdlib::types::ChatListFolder { chat_folder_id: 0 },
            )),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ChatList)]
    pub(crate) struct ChatList {
        // Chats sorted ascending by `SortKey`. A plain `Vec` gives O(1) indexed
        // access for `item()` (which GtkListView calls constantly), while the
        // `index` map turns "find this chat" into an O(1) key lookup plus an
        // O(log n) binary search instead of an O(n) scan that upgrades a weak
        // reference for every element.
        pub(super) list: RefCell<Vec<Entry<model::ChatListItem>>>,
        // chat id -> the chat's current negated order (the first half of its
        // `SortKey`), so a chat can be located without scanning `list`.
        pub(super) index: RefCell<HashMap<ChatId, i64>>,
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        #[property(get, set, construct_only)]
        pub(super) list_type: RefCell<model::BoxedChatListType>,
        #[property(get, set)]
        pub(super) icon: RefCell<String>,
        #[property(get, set)]
        pub(super) title: RefCell<String>,
        #[property(get, set)]
        pub(super) unread_chat_count: Cell<i32>,
        #[property(get, set)]
        pub(super) unread_message_count: Cell<i32>,
        /// The same two counts without muted chats (`unread_unmuted_count`).
        #[property(get, set)]
        pub(super) unread_unmuted_chat_count: Cell<i32>,
        #[property(get, set)]
        pub(super) unread_unmuted_message_count: Cell<i32>,
        // `true` while the first screenful is on its way; drives the sidebar
        // loading spinner. The rest of the list arrives in the background
        // without it (see `fetch()`).
        #[property(get, set)]
        pub(super) loading: Cell<bool>,
        #[property(get = |this: &Self| this.list.borrow().len() as u32)]
        pub(super) len: PhantomData<u32>,
        // Set once the list has been fully loaded, so re-displaying it does not
        // kick off a redundant fetch.
        pub(super) loaded: Cell<bool>,
        // The first screenful has been requested and answered.
        pub(super) first_page_done: Cell<bool>,
        // The background loader task is alive.
        pub(super) pump_running: Cell<bool>,
        // Batches asked for by `load_more()` and not loaded yet.
        pub(super) urgent: Cell<u32>,
        // `load_all()` is waiting for the whole list.
        pub(super) want_all: Cell<bool>,
        // The last batch failed for another reason than "no more chats".
        pub(super) failed: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatList {
        const NAME: &'static str = "ChatList";
        type Type = super::ChatList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatList {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            self.obj()
                .connect_items_changed(|obj, _, _, _| obj.notify("len"));
        }
    }

    impl ListModelImpl for ChatList {
        fn item_type(&self) -> glib::Type {
            model::ChatListItem::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|entry| entry.item.upcast_ref())
                .cloned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatList(ObjectSubclass<imp::ChatList>)
        @implements gio::ListModel;
}

/// The number an unread badge shows: unread chats or, with `count_messages`,
/// unread messages; muted chats count only with `include_muted`. Each pair
/// is `(all, unmuted)`.
pub(crate) fn badge_count(
    include_muted: bool,
    count_messages: bool,
    chats: (i32, i32),
    messages: (i32, i32),
) -> i32 {
    let (all, unmuted) = if count_messages { messages } else { chats };
    if include_muted { all } else { unmuted }.max(0)
}

impl ChatList {
    /// The unread badge number of this list (see [`badge_count`]).
    pub(crate) fn badge_count(&self, include_muted: bool, count_messages: bool) -> i32 {
        badge_count(
            include_muted,
            count_messages,
            (self.unread_chat_count(), self.unread_unmuted_chat_count()),
            (
                self.unread_message_count(),
                self.unread_unmuted_message_count(),
            ),
        )
    }

    pub(crate) fn new(
        session: &model::ClientStateSession,
        list_type: tdlib::enums::ChatList,
    ) -> Self {
        glib::Object::builder()
            .property("session", session)
            .property("list-type", model::BoxedChatListType(list_type))
            .build()
    }

    weak_getter!(session_, session, model::ClientStateSession);

    /// Starts loading this list and marks it as the one on screen.
    ///
    /// The first screenful ([`CHATS_FIRST_PAGE`] chats, answered from TDLib's
    /// local database when it has them) is requested at once; `loading` is
    /// `true` until it has arrived. The rest follows in the background, one
    /// batch at a time at low priority, and only while this list is the one
    /// on screen: showing another list pauses this one, showing it again
    /// resumes it. [`Self::load_more`] hurries the next batch along and
    /// [`Self::load_all`] waits for the whole list.
    ///
    /// Idempotent: the sidebar calls it every time a list becomes visible.
    pub(crate) fn fetch(&self) {
        ACTIVE_LIST.with(|active| active.replace(Some(self.downgrade())));

        let imp = self.imp();
        if imp.loaded.get() {
            return;
        }
        if imp.first_page_done.get() {
            self.ensure_pump();
            return;
        }
        // Never run two first-page requests concurrently. The flag is set
        // synchronously here (before spawning) so two fetch() calls in the same
        // main-loop tick can't both start one.
        if self.loading() {
            return;
        }
        self.set_loading(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let client_id = obj.session_().client_().id();

                // `getChats` answers from the local database when it can (even
                // without connectivity) and loads from the server otherwise;
                // TDLib emits the new-chat and position updates for the
                // returned chats, which populate this model.
                if let Err(e) = tdlib::functions::get_chats(
                    Some(obj.list_type().0),
                    CHATS_FIRST_PAGE,
                    client_id,
                )
                .await
                {
                    log::warn!("GetChats failed: {e:?}");
                }

                obj.imp().first_page_done.set(true);
                obj.set_loading(false);
                obj.ensure_pump();
            }
        ));
    }

    /// Asks for the next batch now instead of whenever the background loader
    /// gets to it: for a reader who has scrolled to the end of what is
    /// loaded. Cheap to call repeatedly (from a scroll handler); at most two
    /// batches are queued.
    pub(crate) fn load_more(&self) {
        let imp = self.imp();
        if imp.loaded.get() {
            return;
        }
        imp.urgent.set((imp.urgent.get() + 1).min(2));
        self.ensure_pump();
    }

    /// Tells the list on screen that the row of `chat_id` has been mapped.
    /// When that row is among the last [`CHATS_NEAR_END`] loaded ones the
    /// reader is about to reach the end, and the next batch is fetched right
    /// away. This is what makes scrolling faster than the background loader
    /// work; rows of other lists (pickers, search) are ignored.
    pub(crate) fn note_chat_shown(chat_id: ChatId) {
        let Some(list) =
            ACTIVE_LIST.with(|active| active.borrow().as_ref().and_then(glib::WeakRef::upgrade))
        else {
            return;
        };
        let imp = list.imp();
        if imp.loaded.get() {
            return;
        }
        let near_end = {
            let Some(order) = imp.index.borrow().get(&chat_id).copied() else {
                return;
            };
            let entries = imp.list.borrow();
            is_near_end(position_of(&entries, (order, chat_id)), entries.len())
        };
        if near_end {
            list.load_more();
        }
    }

    /// Loads the whole list, whether it is on screen or not, and returns when
    /// it is complete (or a batch failed). For operations that must see every
    /// chat, such as "mark folder as read": `fetch()` alone no longer waits
    /// for more than the first screenful.
    // Not called yet: `sidebar/chat_folder/row.rs` (another work package)
    // still polls `loading()` after `fetch()`; it has to switch to this.
    pub(crate) async fn load_all(&self) {
        let imp = self.imp();
        if !imp.first_page_done.get() {
            // Run the first page without stealing the "on screen" mark.
            let on_screen = ACTIVE_LIST.with(|active| active.borrow().clone());
            self.fetch();
            if on_screen.is_some() {
                ACTIVE_LIST.with(|active| active.replace(on_screen));
            }
            while !imp.first_page_done.get() {
                glib::timeout_future(std::time::Duration::from_millis(50)).await;
            }
        }
        imp.want_all.set(true);
        imp.failed.set(false);
        loop {
            if imp.loaded.get() || imp.failed.get() {
                break;
            }
            self.ensure_pump();
            glib::timeout_future(std::time::Duration::from_millis(50)).await;
        }
        imp.want_all.set(false);
    }

    fn is_active(&self) -> bool {
        ACTIVE_LIST.with(|active| {
            active
                .borrow()
                .as_ref()
                .and_then(glib::WeakRef::upgrade)
                .is_some_and(|list| &list == self)
        })
    }

    fn pump_state(&self) -> PumpState {
        let imp = self.imp();
        PumpState {
            loaded: imp.loaded.get(),
            urgent: imp.urgent.get(),
            want_all: imp.want_all.get(),
            active: self.is_active(),
            len: imp.list.borrow().len(),
        }
    }

    /// Starts the background loader unless it is running, has nothing to do,
    /// or the first page is still on its way (which starts it when done).
    fn ensure_pump(&self) {
        let imp = self.imp();
        if !imp.first_page_done.get()
            || imp.pump_running.get()
            || pump_step(self.pump_state()) == PumpStep::Stop
        {
            return;
        }
        imp.pump_running.set(true);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.run_pump().await;
                obj.imp().pump_running.set(false);
            }
        ));
    }

    async fn run_pump(&self) {
        let imp = self.imp();
        let client_id = self.session_().client_().id();

        loop {
            match pump_step(self.pump_state()) {
                PumpStep::Stop => break,
                PumpStep::LoadNow => {}
                PumpStep::LoadAfter(milliseconds) => {
                    // Low priority: input, drawing and TDLib updates go first.
                    glib::timeout_future_with_priority(
                        glib::Priority::LOW,
                        std::time::Duration::from_millis(milliseconds),
                    )
                    .await;
                    // Shown another list, or completed, while waiting.
                    if pump_step(self.pump_state()) == PumpStep::Stop {
                        break;
                    }
                }
            }
            imp.urgent.set(imp.urgent.get().saturating_sub(1));

            let result = tdlib::functions::load_chats(
                Some(self.list_type().0),
                CHATS_FETCH_LIMIT,
                client_id,
            )
            .await;
            match result {
                Ok(_) => {}
                // Error 404 means that all chats have been loaded.
                Err(err) if err.code == 404 => {
                    imp.loaded.set(true);
                    break;
                }
                // Anything else (no connection yet, a closing client): give
                // up for now; the next `fetch()` or `load_more()` tries again.
                Err(err) => {
                    log::error!("LoadChats failed: {err:?}");
                    imp.urgent.set(0);
                    imp.failed.set(true);
                    break;
                }
            }
        }
    }

    pub(crate) fn update_chat_position(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        let _timer = crate::utils::stall_stats::scope("chat_list.position");
        let imp = self.imp();

        let chat_id = chat.id();
        let new_key = (-position.order, chat_id);

        // O(1) lookup of the chat's current key (if it is already in this list).
        let old_key = imp
            .index
            .borrow()
            .get(&chat_id)
            .map(|order| (*order, chat_id));

        match old_key {
            // Same position: nothing moved, so update the item in place and skip the
            // remove/re-add churn that would needlessly recycle the row widget.
            Some(old_key) if position.order != 0 && old_key == new_key => {
                // Clone out and drop the borrow before `update()`, which notifies and
                // could re-enter this list.
                let item = {
                    let list = imp.list.borrow();
                    list[position_of(&list, old_key)].item.clone()
                };
                item.update(position);
            }
            // `order == 0` means the chat is no longer part of this list.
            Some(old_key) if position.order == 0 => {
                let old_pos = {
                    let mut list = imp.list.borrow_mut();
                    let pos = position_of(&list, old_key);
                    list.remove(pos);
                    pos
                };
                imp.index.borrow_mut().remove(&chat_id);
                self.items_changed(old_pos as u32, 1, 0);
            }
            // The chat moved. Emit a minimal remove + insert (not a single items_changed
            // spanning the whole moved range) so GtkListView only rebinds the moved row
            // rather than every row between the old and new position on each update.
            Some(old_key) => {
                let (old_pos, item) = {
                    let mut list = imp.list.borrow_mut();
                    let old_pos = position_of(&list, old_key);
                    (old_pos, list.remove(old_pos).item)
                };
                imp.index.borrow_mut().remove(&chat_id);
                self.items_changed(old_pos as u32, 1, 0);

                // `update()` and `insert_item()` both notify and could re-enter this list,
                // so the borrow is already dropped by here.
                item.update(position);
                self.insert_item(new_key, item);
            }
            // A not-yet-tracked chat with `order == 0` is not part of this list, so
            // there is nothing to insert.
            None if position.order == 0 => {}
            None => self.insert_item(new_key, model::ChatListItem::new(chat, position)),
        }
    }

    fn insert_item(&self, key: SortKey, item: model::ChatListItem) {
        let imp = self.imp();

        let position = {
            let mut list = imp.list.borrow_mut();
            // Keys are unique, so the binary search always reports the insert point.
            let position = list.partition_point(|entry| entry.key < key);
            list.insert(position, Entry { key, item });
            position
        };
        imp.index.borrow_mut().insert(key.1, key.0);

        self.items_changed(position as u32, 0, 1);
    }

    pub(crate) async fn delete(&self) -> Result<(), ChatListError> {
        match self.list_type().0 {
            tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder { chat_folder_id }) => {
                tdlib::functions::delete_chat_folder(
                    chat_folder_id,
                    Vec::new(),
                    self.session_().client_().id(),
                )
                .await
                .map_err(ChatListError::Tdlib)
            }
            _ => Err(ChatListError::NotFolder(gettext(
                "Only folders can be deleted.",
            ))),
        }
    }
}

/// Index of the entry with the given (present) key. O(log n) and, unlike a scan
/// by chat id, never upgrades a weak reference.
fn position_of<T>(list: &[Entry<T>], key: SortKey) -> usize {
    list.binary_search_by(|entry| entry.key.cmp(&key))
        .expect("the key was taken from the index, so it must be present")
}

/// Relocate one entry and return its affected range and preserved model item.
///
/// The list must already contain the entry at `old_pos` and must be sorted by
/// key.
#[cfg(test)]
mod tests {
    use super::*;

    fn entry(order: i64, chat_id: ChatId) -> Entry<ChatId> {
        Entry {
            key: (-order, chat_id),
            item: chat_id,
        }
    }

    fn chat_ids(list: &[Entry<ChatId>]) -> Vec<ChatId> {
        list.iter().map(|entry| entry.item).collect()
    }

    #[test]
    fn chat_id_breaks_equal_order_ties() {
        let mut list = vec![entry(20, 1), entry(10, 2), entry(10, 4)];

        let position = list.partition_point(|entry| entry.key < (-10, 3));
        list.insert(position, entry(10, 3));

        assert_eq!(chat_ids(&list), [1, 2, 3, 4]);
        assert_eq!(position_of(&list, (-10, 3)), 2);
    }

    fn pump(urgent: u32, want_all: bool, active: bool, len: usize) -> PumpStep {
        pump_step(PumpState {
            loaded: false,
            urgent,
            want_all,
            active,
            len,
        })
    }

    #[test]
    fn only_rows_at_the_end_of_the_loaded_chats_ask_for_more() {
        assert!(!is_near_end(0, 30));
        assert!(!is_near_end(19, 30));
        assert!(is_near_end(20, 30));
        assert!(is_near_end(29, 30));
        // A short list is all "end": harmless, the first reply says 404.
        assert!(is_near_end(0, 5));
    }

    #[test]
    fn a_complete_list_never_loads() {
        let step = pump_step(PumpState {
            loaded: true,
            urgent: 2,
            want_all: true,
            active: true,
            len: 30,
        });
        assert_eq!(step, PumpStep::Stop);
    }

    #[test]
    fn only_the_list_on_screen_loads_in_the_background() {
        assert_eq!(pump(0, false, false, 30), PumpStep::Stop);
        assert_eq!(
            pump(0, false, true, 30),
            PumpStep::LoadAfter(CHATS_EAGER_INTERVAL_MS)
        );
    }

    #[test]
    fn background_loading_slows_down_after_the_first_screens() {
        assert_eq!(
            pump(0, false, true, CHATS_EAGER_COUNT - 1),
            PumpStep::LoadAfter(CHATS_EAGER_INTERVAL_MS)
        );
        assert_eq!(
            pump(0, false, true, CHATS_EAGER_COUNT),
            PumpStep::LoadAfter(CHATS_IDLE_INTERVAL_MS)
        );
        const { assert!(CHATS_IDLE_INTERVAL_MS > CHATS_EAGER_INTERVAL_MS) };
    }

    #[test]
    fn a_waiting_reader_or_operation_skips_the_wait_even_off_screen() {
        // The reader reached the end of what is loaded.
        assert_eq!(pump(1, false, true, 2000), PumpStep::LoadNow);
        // "Mark folder as read" on a folder that is not the one shown.
        assert_eq!(pump(0, true, false, 2000), PumpStep::LoadNow);
        assert_eq!(pump(1, false, false, 30), PumpStep::LoadNow);
    }

    #[test]
    fn badge_follows_the_two_settings() {
        let (chats, messages) = ((5, 2), (40, 7));
        assert_eq!(badge_count(false, false, chats, messages), 2);
        assert_eq!(badge_count(true, false, chats, messages), 5);
        assert_eq!(badge_count(false, true, chats, messages), 7);
        assert_eq!(badge_count(true, true, chats, messages), 40);
        // A count TDLib has not sent yet must not show as negative.
        assert_eq!(badge_count(true, true, (0, 0), (-1, -1)), 0);
    }
}
