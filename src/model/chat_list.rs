use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::marker::PhantomData;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use gtk::gio;
use indexmap::IndexMap;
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
    /// The lists that hold position changes not applied yet, and the idle
    /// source that applies them (see [`ChatList::update_chat_position`]).
    static UNFLUSHED: RefCell<Vec<glib::WeakRef<ChatList>>> = const { RefCell::new(Vec::new()) };
    static FLUSH_SOURCE: RefCell<Option<glib::SourceId>> = const { RefCell::new(None) };
}

/// When the pending position changes are applied if nothing asks for them
/// sooner: once the main loop has nothing more urgent to do, which includes
/// the TDLib updates still queued (default priority), but before the frame
/// clock lays out and paints (`GDK_PRIORITY_REDRAW`, twenty below this).
const FLUSH_PRIORITY: glib::Priority = glib::Priority::HIGH_IDLE;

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

/// The one range in which a list differs after a batch of position changes:
/// the arguments of a single `items-changed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Splice {
    position: usize,
    removed: usize,
    added: usize,
}

/// Moves every chat of `batch` (chat id and its new order, each chat once)
/// to its place in `list`, in one pass over the list, and says what changed.
///
/// A chat that stays in the list keeps its item, wherever it moves; `order ==
/// 0` takes the chat out; a chat that enters gets `new_item(index in batch)`.
/// The returned range is the smallest single one: the items before and after
/// it are the same objects at the same distance from their end of the list.
/// `None` when no item moved, entered or left (an order may still have
/// changed: the first chat got a newer message and is still the first).
fn apply_batch<T: Clone>(
    list: &mut Vec<Entry<T>>,
    index: &mut HashMap<ChatId, i64>,
    batch: &[(ChatId, i64)],
    mut new_item: impl FnMut(usize) -> T,
) -> Option<Splice> {
    // Positions in the list as it is of the entries that go away (moved or
    // left), and the entries that come in (moved or new) with the position
    // their item had.
    let mut leaving = Vec::new();
    let mut entering = Vec::new();
    for (batch_index, &(chat_id, order)) in batch.iter().enumerate() {
        let old_order = index.get(&chat_id).copied();
        let new_order = (order != 0).then_some(-order);
        if old_order == new_order {
            continue;
        }
        let kept = old_order.map(|old_order| {
            let position = position_of(list, (old_order, chat_id));
            leaving.push(position);
            (position, list[position].item.clone())
        });
        match new_order {
            Some(new_order) => {
                index.insert(chat_id, new_order);
                let (origin, item) = match kept {
                    Some((position, item)) => (Some(position), item),
                    None => (None, new_item(batch_index)),
                };
                let key = (new_order, chat_id);
                entering.push((Entry { key, item }, origin));
            }
            None => {
                index.remove(&chat_id);
            }
        }
    }
    if leaving.is_empty() && entering.is_empty() {
        return None;
    }
    leaving.sort_unstable();
    entering.sort_unstable_by_key(|(entry, _)| entry.key);

    let old = std::mem::take(list);
    let old_len = old.len();
    let new_len = old_len + entering.len() - leaving.len();
    list.reserve(new_len);

    // How many items at the start, and at the end, are where they were: an
    // item counts when it comes from the same distance to that end.
    let mut same_at_start = 0;
    let mut same_at_end = 0;
    let mut place = |list: &mut Vec<Entry<T>>, entry, origin: Option<usize>| {
        let position = list.len();
        if same_at_start == position && origin == Some(position) {
            same_at_start += 1;
        }
        if origin.map(|origin| old_len - origin) == Some(new_len - position) {
            same_at_end += 1;
        } else {
            same_at_end = 0;
        }
        list.push(entry);
    };

    // Merge: the entries that stay, in their order, with the ones coming in.
    let mut leaving = leaving.into_iter().peekable();
    let mut entering = entering.into_iter().peekable();
    for (position, entry) in old.into_iter().enumerate() {
        if leaving.next_if_eq(&position).is_some() {
            continue;
        }
        while let Some((entered, origin)) = entering.next_if(|(entered, _)| entered.key < entry.key) {
            place(list, entered, origin);
        }
        place(list, entry, Some(position));
    }
    for (entered, origin) in entering {
        place(list, entered, origin);
    }

    // When every item kept its place the two counts cover each other.
    let same_at_end = same_at_end.min(old_len.min(new_len) - same_at_start);
    let splice = Splice {
        position: same_at_start,
        removed: old_len - same_at_start - same_at_end,
        added: new_len - same_at_start - same_at_end,
    };
    (splice.removed > 0 || splice.added > 0).then_some(splice)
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
        // The latest position TDLib sent for a chat since the last flush, in
        // the order the chats were first mentioned.
        pub(super) pending: RefCell<IndexMap<ChatId, (model::Chat, tdlib::types::ChatPosition)>>,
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

                // The chats that came with the answer are in the list before
                // anything asks whether it is empty.
                obj.flush();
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
        // The caller reads the list next.
        self.flush();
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

    /// Notes the place TDLib gives `chat` in this list. The list itself
    /// changes later, in [`Self::flush`]: while chats are loaded TDLib sends
    /// several positions per chat and thousands in all, and a list view pays
    /// for every `items-changed` with row work. Until the flush the model
    /// keeps showing the previous, consistent state.
    pub(crate) fn update_chat_position(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        let _timer = crate::utils::stall_stats::scope("chat_list.position");
        let imp = self.imp();

        let was_empty = {
            let mut pending = imp.pending.borrow_mut();
            let was_empty = pending.is_empty();
            // The last position of a chat is the one that counts.
            pending.insert(chat.id(), (chat.clone(), position.clone()));
            was_empty
        };
        if was_empty {
            UNFLUSHED.with(|lists| lists.borrow_mut().push(self.downgrade()));
            FLUSH_SOURCE.with(|source| {
                source.borrow_mut().get_or_insert_with(|| {
                    glib::idle_add_local_full(FLUSH_PRIORITY, || {
                        FLUSH_SOURCE.with(|source| source.take());
                        Self::flush_all();
                        glib::ControlFlow::Break
                    })
                });
            });
        }
    }

    /// Applies the pending position changes of every list: for whoever has
    /// handled a burst of updates and is about to let a frame be drawn.
    pub(crate) fn flush_all() {
        // A flush may note new positions (a handler of `items-changed`):
        // they wait for the next one.
        let lists = UNFLUSHED.with(|lists| lists.take());
        for list in lists.iter().filter_map(glib::WeakRef::upgrade) {
            list.flush();
        }
    }

    /// Applies the pending position changes of this list in one pass, with a
    /// single `items-changed` for the range that differs. Rows of chats that
    /// only moved keep their item, so a list view keeps their widgets.
    pub(crate) fn flush(&self) {
        let imp = self.imp();
        let pending = imp.pending.take();
        if pending.is_empty() {
            return;
        }
        let _timer = crate::utils::stall_stats::scope("chat_list.flush");

        let batch: Vec<(ChatId, i64)> = pending
            .iter()
            .map(|(chat_id, (_, position))| (*chat_id, position.order))
            .collect();
        // The items the batch creates: they are not to be told their
        // position a second time below.
        let mut created = vec![false; batch.len()];
        let splice = apply_batch(
            &mut imp.list.borrow_mut(),
            &mut imp.index.borrow_mut(),
            &batch,
            |batch_index| {
                created[batch_index] = true;
                let (chat, position) = &pending[batch_index];
                model::ChatListItem::new(chat, position)
            },
        );
        if let Some(splice) = splice {
            self.items_changed(
                splice.position as u32,
                splice.removed as u32,
                splice.added as u32,
            );
        }

        // What a position says besides the order (the pin). After the
        // `items-changed` and with no borrow held: it notifies, and a handler
        // may look at this list.
        for ((chat_id, (_, position)), created) in pending.iter().zip(created) {
            if created || position.order == 0 {
                continue;
            }
            let item = {
                let Some(order) = imp.index.borrow().get(chat_id).copied() else {
                    continue;
                };
                let list = imp.list.borrow();
                list[position_of(&list, (order, *chat_id))].item.clone()
            };
            item.update(position);
        }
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

    /// The list as it was before the positions were batched: every update
    /// applied at once, a move as a removal and an insertion.
    #[derive(Default)]
    struct Naive {
        list: Vec<Entry<u32>>,
        next_item: u32,
    }

    impl Naive {
        fn update(&mut self, chat_id: ChatId, order: i64) {
            let old = self.list.iter().position(|entry| entry.item_chat() == chat_id);
            let item = old.map(|position| self.list.remove(position).item);
            if order == 0 {
                return;
            }
            let item = item.unwrap_or_else(|| {
                self.next_item += 1;
                self.next_item
            });
            let key = (-order, chat_id);
            let position = self.list.partition_point(|entry| entry.key < key);
            self.list.insert(position, Entry { key, item });
        }
    }

    impl<T> Entry<T> {
        fn item_chat(&self) -> ChatId {
            self.key.1
        }
    }

    fn keys<T>(list: &[Entry<T>]) -> Vec<SortKey> {
        list.iter().map(|entry| entry.key).collect()
    }

    /// Random position changes, batched in random portions, leave the list
    /// in the order the naive model has, tell a consumer exactly what
    /// changed, and keep the item of every chat that stayed in the list.
    #[test]
    fn batched_positions_match_updates_applied_one_by_one() {
        let mut random = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |below: u64| {
            random = random
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (random >> 33) % below
        };

        for round in 0..200 {
            let chats = 1 + next(60) as ChatId;
            let mut naive = Naive::default();
            let mut list: Vec<Entry<u32>> = Vec::new();
            let mut index = HashMap::new();
            let mut next_item = 1000;
            // What a list view would hold: it only ever sees the splices.
            let mut consumer: Vec<u32> = Vec::new();

            for _ in 0..40 {
                let mut batch: IndexMap<ChatId, i64> = IndexMap::new();
                for _ in 0..next(if round % 4 == 0 { 3 } else { 50 }) {
                    let chat_id = 1 + next(chats as u64) as ChatId;
                    // Out of the list one time in six; few distinct orders,
                    // so that chats tie and the chat id decides.
                    let order = if next(6) == 0 { 0 } else { 1 + next(20) as i64 };
                    naive.update(chat_id, order);
                    batch.insert(chat_id, order);
                }
                let batch: Vec<(ChatId, i64)> = batch.into_iter().collect();

                let before: HashMap<ChatId, u32> =
                    list.iter().map(|entry| (entry.item_chat(), entry.item)).collect();
                let old_items: Vec<u32> = list.iter().map(|entry| entry.item).collect();
                let splice = apply_batch(&mut list, &mut index, &batch, |_| {
                    next_item += 1;
                    next_item
                });
                let new_items: Vec<u32> = list.iter().map(|entry| entry.item).collect();

                assert_eq!(keys(&list), keys(&naive.list), "same order as one by one");
                assert!(list.is_sorted_by_key(|entry| entry.key));
                assert_eq!(index.len(), list.len());
                assert!(list.iter().all(|entry| index[&entry.item_chat()] == entry.key.0));
                for entry in &list {
                    if let Some(item) = before.get(&entry.item_chat()) {
                        assert_eq!(entry.item, *item, "a chat that stays keeps its item");
                    }
                }

                match splice {
                    None => assert_eq!(old_items, new_items),
                    Some(Splice { position, removed, added }) => {
                        consumer.splice(
                            position..position + removed,
                            new_items[position..position + added].iter().copied(),
                        );
                        // The smallest range: it starts and ends on a difference.
                        assert_ne!(old_items.get(position), new_items.get(position));
                        assert!(removed > 0 || added > 0);
                        let (old_end, new_end) = (position + removed, position + added);
                        assert_ne!(
                            old_end.checked_sub(1).and_then(|last| old_items.get(last)),
                            new_end.checked_sub(1).and_then(|last| new_items.get(last)),
                        );
                    }
                }
                assert_eq!(consumer, new_items, "the splice describes the change exactly");
            }
        }
    }

    #[test]
    fn a_batch_reports_one_exact_range() {
        let mut list = vec![entry(50, 1), entry(40, 2), entry(30, 3), entry(20, 4)];
        let mut index: HashMap<ChatId, i64> = list.iter().map(|entry| (entry.key.1, entry.key.0)).collect();
        let mut apply = |batch: &[(ChatId, i64)]| apply_batch(&mut list, &mut index, batch, |i| batch[i].0);

        // The same order again: nothing to tell.
        assert_eq!(apply(&[(2, 40)]), None);
        // A chat that is not in the list leaves it: nothing either.
        assert_eq!(apply(&[(9, 0)]), None);
        // The third chat moves to the top: rows 0..=2 change places.
        assert_eq!(apply(&[(3, 60)]), Some(Splice { position: 0, removed: 3, added: 3 }));
        // Appended at the end, as while chats are loaded.
        assert_eq!(apply(&[(5, 10), (6, 5)]), Some(Splice { position: 4, removed: 0, added: 2 }));
        // One leaves in the middle, one enters at the end.
        assert_eq!(apply(&[(2, 0), (7, 1)]), Some(Splice { position: 2, removed: 4, added: 4 }));
        // A newer message in the first chat: a new order, the same place.
        assert_eq!(apply(&[(3, 70)]), None);
        assert_eq!(chat_ids(&list), [3, 1, 4, 5, 6, 7]);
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
