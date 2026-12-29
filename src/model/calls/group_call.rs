//! Video chats and group calls: the call object and its participant list.

use std::cell::Cell;
use std::cell::RefCell;
use std::marker::PhantomData;

use gio::prelude::*;
use gio::subclass::prelude::*;
use glib::Properties;
use gtk::gio;
use gtk::glib;
use tdlib::enums::MessageSender;

/// The identifier of a participant: a user identifier, or a chat identifier
/// (always negative for the chats that can join a video chat).
pub(crate) fn sender_id(sender: &MessageSender) -> i64 {
    match sender {
        MessageSender::User(data) => data.user_id,
        MessageSender::Chat(data) => data.chat_id,
    }
}

/// The order given to participants that are only known by their identifier
/// (`updateGroupCallParticipants`): it sorts below every real order.
const PLACEHOLDER_ORDER: &str = " ";

/// What [`OrderedKeys::apply`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    None,
    Inserted(usize),
    Removed(usize),
    /// The entry stays at this position.
    Updated(usize),
    /// The entry left `from`; `to` is its position after the removal.
    Moved {
        from: usize,
        to: usize,
    },
}

/// The participants' identifiers, sorted the way TDLib asks for: orders are
/// compared lexicographically, the bigger one is higher in the list, and an
/// empty order removes the participant. Equal orders keep a stable sequence
/// by identifier.
#[derive(Debug, Default)]
pub(crate) struct OrderedKeys {
    entries: Vec<(i64, String)>,
}

impl OrderedKeys {
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn position(&self, id: i64) -> Option<usize> {
        self.entries.iter().position(|(entry, _)| *entry == id)
    }

    #[cfg(test)]
    pub(crate) fn ids(&self) -> Vec<i64> {
        self.entries.iter().map(|(id, _)| *id).collect()
    }

    #[cfg(test)]
    pub(crate) fn order(&self, id: i64) -> Option<&str> {
        self.entries
            .iter()
            .find(|(entry, _)| *entry == id)
            .map(|(_, order)| order.as_str())
    }

    fn insertion_index(&self, id: i64, order: &str) -> usize {
        self.entries.partition_point(|(entry, entry_order)| {
            entry_order.as_str() > order || (entry_order == order && *entry < id)
        })
    }

    pub(crate) fn apply(&mut self, id: i64, order: &str) -> Change {
        let current = self.position(id);
        if order.is_empty() {
            return match current {
                Some(position) => {
                    self.entries.remove(position);
                    Change::Removed(position)
                }
                None => Change::None,
            };
        }
        match current {
            None => {
                let position = self.insertion_index(id, order);
                self.entries.insert(position, (id, order.to_owned()));
                Change::Inserted(position)
            }
            Some(from) => {
                if self.entries[from].1 == order {
                    return Change::Updated(from);
                }
                self.entries.remove(from);
                let to = self.insertion_index(id, order);
                self.entries.insert(to, (id, order.to_owned()));
                if from == to {
                    Change::Updated(from)
                } else {
                    Change::Moved { from, to }
                }
            }
        }
    }
}

mod participant_imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::GroupCallParticipant)]
    pub(crate) struct GroupCallParticipant {
        /// `None` for a participant only known by identifier.
        pub(super) data: RefCell<Option<tdlib::types::GroupCallParticipant>>,
        #[property(get, set, construct_only)]
        pub(super) sender_id: Cell<i64>,
        #[property(get = Self::is_placeholder)]
        pub(super) is_placeholder: PhantomData<bool>,
        #[property(get = Self::is_current_user)]
        pub(super) is_current_user: PhantomData<bool>,
        #[property(get = Self::is_speaking)]
        pub(super) is_speaking: PhantomData<bool>,
        #[property(get = Self::is_hand_raised)]
        pub(super) is_hand_raised: PhantomData<bool>,
        #[property(get = Self::is_muted_for_all_users)]
        pub(super) is_muted_for_all_users: PhantomData<bool>,
        #[property(get = Self::is_muted_for_current_user)]
        pub(super) is_muted_for_current_user: PhantomData<bool>,
        #[property(get = Self::can_unmute_self)]
        pub(super) can_unmute_self: PhantomData<bool>,
        #[property(get = Self::volume_level)]
        pub(super) volume_level: PhantomData<i32>,
        #[property(get = Self::has_video)]
        pub(super) has_video: PhantomData<bool>,
        #[property(get = Self::bio)]
        pub(super) bio: PhantomData<String>,
        /// The level measured by the media engine, `0.0..=1.0`.
        #[property(get)]
        pub(super) audio_level: Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GroupCallParticipant {
        const NAME: &'static str = "GroupCallParticipant";
        type Type = super::GroupCallParticipant;
    }

    #[glib::derived_properties]
    impl ObjectImpl for GroupCallParticipant {}

    impl GroupCallParticipant {
        fn read<T: Default>(&self, f: impl Fn(&tdlib::types::GroupCallParticipant) -> T) -> T {
            self.data.borrow().as_ref().map(f).unwrap_or_default()
        }

        fn is_placeholder(&self) -> bool {
            self.data.borrow().is_none()
        }

        fn is_current_user(&self) -> bool {
            self.read(|data| data.is_current_user)
        }

        fn is_speaking(&self) -> bool {
            self.read(|data| data.is_speaking)
        }

        fn is_hand_raised(&self) -> bool {
            self.read(|data| data.is_hand_raised)
        }

        fn is_muted_for_all_users(&self) -> bool {
            self.read(|data| data.is_muted_for_all_users)
        }

        fn is_muted_for_current_user(&self) -> bool {
            self.read(|data| data.is_muted_for_current_user)
        }

        fn can_unmute_self(&self) -> bool {
            self.read(|data| data.can_unmute_self)
        }

        fn volume_level(&self) -> i32 {
            self.read(|data| data.volume_level)
        }

        fn has_video(&self) -> bool {
            self.read(|data| data.video_info.is_some() || data.screen_sharing_video_info.is_some())
        }

        fn bio(&self) -> String {
            self.read(|data| data.bio.clone())
        }
    }
}

glib::wrapper! {
    /// A participant of a video chat or group call.
    pub(crate) struct GroupCallParticipant(ObjectSubclass<participant_imp::GroupCallParticipant>);
}

impl GroupCallParticipant {
    fn new(sender_id: i64) -> Self {
        glib::Object::builder()
            .property("sender-id", sender_id)
            .build()
    }

    /// The TDLib object; `None` for a participant only known by identifier.
    pub(crate) fn td(&self) -> Option<tdlib::types::GroupCallParticipant> {
        self.imp().data.borrow().clone()
    }

    /// The identifier to pass to TDLib.
    pub(crate) fn message_sender(&self) -> MessageSender {
        match self.imp().data.borrow().as_ref() {
            Some(data) => data.participant_id.clone(),
            None => MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: self.sender_id(),
            }),
        }
    }

    pub(crate) fn audio_source_id(&self) -> i32 {
        self.imp()
            .data
            .borrow()
            .as_ref()
            .map(|data| data.audio_source_id)
            .unwrap_or(0)
    }

    pub(crate) fn update_audio_level(&self, level: f32) {
        if self.audio_level() != level {
            self.imp().audio_level.set(level);
            self.notify_audio_level();
        }
    }

    fn update(&self, new: tdlib::types::GroupCallParticipant) {
        let old = self.imp().data.replace(Some(new.clone()));
        let Some(old) = old else {
            // A placeholder got its data: everything may have changed.
            self.notify_is_placeholder();
            self.notify_is_current_user();
            self.notify_is_speaking();
            self.notify_is_hand_raised();
            self.notify_is_muted_for_all_users();
            self.notify_is_muted_for_current_user();
            self.notify_can_unmute_self();
            self.notify_volume_level();
            self.notify_has_video();
            self.notify_bio();
            return;
        };
        if old.is_current_user != new.is_current_user {
            self.notify_is_current_user();
        }
        if old.is_speaking != new.is_speaking {
            self.notify_is_speaking();
        }
        if old.is_hand_raised != new.is_hand_raised {
            self.notify_is_hand_raised();
        }
        if old.is_muted_for_all_users != new.is_muted_for_all_users {
            self.notify_is_muted_for_all_users();
        }
        if old.is_muted_for_current_user != new.is_muted_for_current_user {
            self.notify_is_muted_for_current_user();
        }
        if old.can_unmute_self != new.can_unmute_self {
            self.notify_can_unmute_self();
        }
        if old.volume_level != new.volume_level {
            self.notify_volume_level();
        }
        if (old.video_info.is_some() || old.screen_sharing_video_info.is_some())
            != (new.video_info.is_some() || new.screen_sharing_video_info.is_some())
        {
            self.notify_has_video();
        }
        if old.bio != new.bio {
            self.notify_bio();
        }
    }
}

mod list_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct GroupCallParticipantList {
        pub(super) keys: RefCell<OrderedKeys>,
        /// The objects, in the order of `keys`.
        pub(super) list: RefCell<Vec<super::GroupCallParticipant>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GroupCallParticipantList {
        const NAME: &'static str = "GroupCallParticipantList";
        type Type = super::GroupCallParticipantList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for GroupCallParticipantList {}

    impl ListModelImpl for GroupCallParticipantList {
        fn item_type(&self) -> glib::Type {
            super::GroupCallParticipant::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|participant| participant.clone().upcast())
        }
    }
}

glib::wrapper! {
    /// The participants of a group call, highest order first.
    pub(crate) struct GroupCallParticipantList(ObjectSubclass<list_imp::GroupCallParticipantList>)
        @implements gio::ListModel;
}

impl Default for GroupCallParticipantList {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl GroupCallParticipantList {
    pub(crate) fn participant(&self, sender_id: i64) -> Option<GroupCallParticipant> {
        let position = self.imp().keys.borrow().position(sender_id)?;
        self.imp().list.borrow().get(position).cloned()
    }

    pub(crate) fn participant_by_audio_source(&self, source: i32) -> Option<GroupCallParticipant> {
        self.imp()
            .list
            .borrow()
            .iter()
            .find(|participant| participant.audio_source_id() == source)
            .cloned()
    }

    /// Applies `updateGroupCallParticipant`.
    pub(crate) fn apply(&self, td: tdlib::types::GroupCallParticipant) {
        let id = sender_id(&td.participant_id);
        let order = td.order.clone();
        self.reorder(id, &order, Some(td));
    }

    /// Applies `updateGroupCallParticipants`: every listed user has to be
    /// shown even when nothing else is known about them, and placeholders of
    /// users that left the list go away.
    pub(crate) fn set_known_user_ids(&self, user_ids: &[i64]) {
        let stale: Vec<i64> = self
            .imp()
            .list
            .borrow()
            .iter()
            .filter(|participant| {
                participant.is_placeholder() && !user_ids.contains(&participant.sender_id())
            })
            .map(|participant| participant.sender_id())
            .collect();
        for id in stale {
            self.reorder(id, "", None);
        }
        for id in user_ids {
            if self.participant(*id).is_none() {
                self.reorder(*id, PLACEHOLDER_ORDER, None);
            }
        }
    }

    pub(crate) fn clear(&self) {
        let removed = self.imp().list.borrow().len() as u32;
        if removed == 0 {
            return;
        }
        self.imp().keys.take();
        self.imp().list.take();
        self.items_changed(0, removed, 0);
    }

    fn reorder(&self, id: i64, order: &str, td: Option<tdlib::types::GroupCallParticipant>) {
        let imp = self.imp();
        let change = imp.keys.borrow_mut().apply(id, order);
        // The storage is updated before `items-changed` is emitted and no
        // borrow is held while it runs. A move keeps the object's identity.
        match change {
            Change::None => {}
            Change::Inserted(position) => {
                let participant = GroupCallParticipant::new(id);
                if let Some(td) = td {
                    participant.update(td);
                }
                imp.list.borrow_mut().insert(position, participant);
                self.items_changed(position as u32, 0, 1);
            }
            Change::Removed(position) => {
                imp.list.borrow_mut().remove(position);
                self.items_changed(position as u32, 1, 0);
            }
            Change::Updated(position) => {
                let participant = imp.list.borrow()[position].clone();
                if let Some(td) = td {
                    participant.update(td);
                }
            }
            Change::Moved { from, to } => {
                let participant = imp.list.borrow_mut().remove(from);
                self.items_changed(from as u32, 1, 0);
                imp.list.borrow_mut().insert(to, participant.clone());
                self.items_changed(to as u32, 0, 1);
                if let Some(td) = td {
                    participant.update(td);
                }
            }
        }
    }
}

/// How the current user takes part in a group call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "GroupCallJoinState")]
pub(crate) enum JoinState {
    #[default]
    NotJoined,
    Joining,
    /// Looking at the call without joining: this build has no media engine.
    Viewing,
    Joined,
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::GroupCall)]
    pub(crate) struct GroupCall {
        pub(super) data: RefCell<Option<tdlib::types::GroupCall>>,
        #[property(get, set, construct_only)]
        pub(super) id: Cell<i32>,
        #[property(get = Self::title)]
        pub(super) title: PhantomData<String>,
        #[property(get = Self::participant_count)]
        pub(super) participant_count: PhantomData<i32>,
        #[property(get = Self::is_active)]
        pub(super) is_active: PhantomData<bool>,
        #[property(get = Self::is_joined)]
        pub(super) is_joined: PhantomData<bool>,
        #[property(get = Self::is_video_chat)]
        pub(super) is_video_chat: PhantomData<bool>,
        #[property(get = Self::can_be_managed)]
        pub(super) can_be_managed: PhantomData<bool>,
        #[property(get = Self::scheduled_start_date)]
        pub(super) scheduled_start_date: PhantomData<i32>,
        #[property(get = Self::is_recording)]
        pub(super) is_recording: PhantomData<bool>,
        /// The emoji of `updateGroupCallVerificationState`, space separated;
        /// empty while the state of a conference call is not verified.
        #[property(get)]
        pub(super) verification_emojis: RefCell<String>,
        #[property(get, builder(JoinState::default()))]
        pub(super) join_state: Cell<JoinState>,
        pub(super) participants: super::GroupCallParticipantList,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for GroupCall {
        const NAME: &'static str = "GroupCall";
        type Type = super::GroupCall;
    }

    #[glib::derived_properties]
    impl ObjectImpl for GroupCall {}

    impl GroupCall {
        fn read<T: Default>(&self, f: impl Fn(&tdlib::types::GroupCall) -> T) -> T {
            self.data.borrow().as_ref().map(f).unwrap_or_default()
        }

        fn title(&self) -> String {
            self.read(|data| data.title.clone())
        }

        fn participant_count(&self) -> i32 {
            self.read(|data| data.participant_count)
        }

        fn is_active(&self) -> bool {
            self.read(|data| data.is_active)
        }

        fn is_joined(&self) -> bool {
            self.read(|data| data.is_joined)
        }

        fn is_video_chat(&self) -> bool {
            self.read(|data| data.is_video_chat)
        }

        fn can_be_managed(&self) -> bool {
            self.read(|data| data.can_be_managed || data.is_owned)
        }

        fn scheduled_start_date(&self) -> i32 {
            self.read(|data| data.scheduled_start_date)
        }

        fn is_recording(&self) -> bool {
            self.read(|data| data.record_duration > 0)
        }
    }
}

glib::wrapper! {
    /// A video chat (bound to a chat) or a group call (a conference).
    pub(crate) struct GroupCall(ObjectSubclass<imp::GroupCall>);
}

impl GroupCall {
    pub(super) fn new(id: i32) -> Self {
        glib::Object::builder().property("id", id).build()
    }

    /// The TDLib object; `None` until `getGroupCall` answered.
    pub(crate) fn td(&self) -> Option<tdlib::types::GroupCall> {
        self.imp().data.borrow().clone()
    }

    pub(crate) fn participants(&self) -> GroupCallParticipantList {
        self.imp().participants.clone()
    }

    /// Applies `updateGroupCall` or the answer of `getGroupCall`.
    pub(super) fn update(&self, new: tdlib::types::GroupCall) {
        let old = self.imp().data.replace(Some(new.clone()));
        let snapshot = |data: &tdlib::types::GroupCall| {
            (
                data.title.clone(),
                data.participant_count,
                data.is_active,
                data.is_joined,
                data.is_video_chat,
                data.can_be_managed || data.is_owned,
                data.scheduled_start_date,
                data.record_duration > 0,
            )
        };
        let after = snapshot(&new);
        let Some(before) = old.as_ref().map(snapshot) else {
            self.notify_title();
            self.notify_participant_count();
            self.notify_is_active();
            self.notify_is_joined();
            self.notify_is_video_chat();
            self.notify_can_be_managed();
            self.notify_scheduled_start_date();
            self.notify_is_recording();
            return;
        };
        if before.0 != after.0 {
            self.notify_title();
        }
        if before.1 != after.1 {
            self.notify_participant_count();
        }
        if before.2 != after.2 {
            self.notify_is_active();
        }
        if before.3 != after.3 {
            self.notify_is_joined();
        }
        if before.4 != after.4 {
            self.notify_is_video_chat();
        }
        if before.5 != after.5 {
            self.notify_can_be_managed();
        }
        if before.6 != after.6 {
            self.notify_scheduled_start_date();
        }
        if before.7 != after.7 {
            self.notify_is_recording();
        }
    }

    /// Applies `updateGroupCallVerificationState`.
    pub(super) fn set_verification_emojis(&self, emojis: &[String]) {
        let emojis = emojis.join(" ");
        if *self.imp().verification_emojis.borrow() != emojis {
            self.imp().verification_emojis.replace(emojis);
            self.notify_verification_emojis();
        }
    }

    pub(super) fn set_join_state(&self, state: JoinState) {
        if self.imp().join_state.replace(state) != state {
            self.notify_join_state();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigger_order_is_higher() {
        let mut keys = OrderedKeys::default();
        assert_eq!(keys.apply(1, "b"), Change::Inserted(0));
        assert_eq!(keys.apply(2, "c"), Change::Inserted(0));
        assert_eq!(keys.apply(3, "a"), Change::Inserted(2));
        assert_eq!(keys.ids(), [2, 1, 3]);
        assert_eq!(keys.len(), 3);
    }

    #[test]
    fn orders_compare_lexicographically() {
        let mut keys = OrderedKeys::default();
        keys.apply(1, "10");
        keys.apply(2, "9");
        keys.apply(3, "100");
        // "9" > "100" > "10" as strings.
        assert_eq!(keys.ids(), [2, 3, 1]);
    }

    #[test]
    fn equal_orders_are_stable_by_identifier() {
        let mut keys = OrderedKeys::default();
        keys.apply(5, "x");
        keys.apply(3, "x");
        keys.apply(4, "x");
        assert_eq!(keys.ids(), [3, 4, 5]);
    }

    #[test]
    fn a_new_order_moves_the_participant() {
        let mut keys = OrderedKeys::default();
        keys.apply(1, "c");
        keys.apply(2, "b");
        keys.apply(3, "a");
        // The last one starts speaking and goes to the top.
        assert_eq!(keys.apply(3, "d"), Change::Moved { from: 2, to: 0 });
        assert_eq!(keys.ids(), [3, 1, 2]);
        // And back down to the middle.
        assert_eq!(keys.apply(3, "bb"), Change::Moved { from: 0, to: 1 });
        assert_eq!(keys.ids(), [1, 3, 2]);
        assert_eq!(keys.order(3), Some("bb"));
    }

    #[test]
    fn a_change_that_keeps_the_place_is_an_update() {
        let mut keys = OrderedKeys::default();
        keys.apply(1, "c");
        keys.apply(2, "a");
        assert_eq!(keys.apply(1, "c"), Change::Updated(0));
        assert_eq!(keys.apply(1, "b"), Change::Updated(0));
        assert_eq!(keys.apply(2, "aa"), Change::Updated(1));
        assert_eq!(keys.ids(), [1, 2]);
    }

    #[test]
    fn an_empty_order_removes() {
        let mut keys = OrderedKeys::default();
        keys.apply(1, "b");
        keys.apply(2, "a");
        assert_eq!(keys.apply(1, ""), Change::Removed(0));
        assert_eq!(keys.apply(1, ""), Change::None);
        assert_eq!(keys.apply(9, ""), Change::None);
        assert_eq!(keys.ids(), [2]);
    }

    #[test]
    fn placeholders_sort_last() {
        let mut keys = OrderedKeys::default();
        keys.apply(7, PLACEHOLDER_ORDER);
        keys.apply(1, "0001");
        keys.apply(2, "A");
        assert_eq!(keys.ids(), [2, 1, 7]);
    }

    fn participant(
        user_id: i64,
        order: &str,
        is_speaking: bool,
    ) -> tdlib::types::GroupCallParticipant {
        tdlib::types::GroupCallParticipant {
            participant_id: MessageSender::User(tdlib::types::MessageSenderUser { user_id }),
            audio_source_id: user_id as i32 * 10,
            screen_sharing_audio_source_id: 0,
            video_info: None,
            screen_sharing_video_info: None,
            bio: String::new(),
            is_current_user: false,
            is_speaking,
            is_hand_raised: false,
            can_be_muted_for_all_users: false,
            can_be_unmuted_for_all_users: false,
            can_be_muted_for_current_user: true,
            can_be_unmuted_for_current_user: false,
            is_muted_for_all_users: false,
            is_muted_for_current_user: false,
            can_unmute_self: false,
            volume_level: 10000,
            order: order.to_owned(),
        }
    }

    fn ids(list: &GroupCallParticipantList) -> Vec<i64> {
        (0..list.n_items())
            .map(|position| {
                list.item(position)
                    .and_downcast::<GroupCallParticipant>()
                    .unwrap()
                    .sender_id()
            })
            .collect()
    }

    #[test]
    fn list_model_follows_the_updates() {
        use std::rc::Rc;

        let list = GroupCallParticipantList::default();
        let log = Rc::new(RefCell::new(Vec::new()));
        list.connect_items_changed({
            let log = log.clone();
            move |list, position, removed, added| {
                // The model is already consistent when the signal runs.
                log.borrow_mut()
                    .push((position, removed, added, list.n_items()));
            }
        });

        list.apply(participant(1, "b", false));
        list.apply(participant(2, "a", false));
        assert_eq!(ids(&list), [1, 2]);
        assert_eq!(*log.borrow(), [(0, 0, 1, 1), (1, 0, 1, 2)]);
        log.borrow_mut().clear();

        // A move keeps the object.
        let second = list.participant(2).unwrap();
        list.apply(participant(2, "c", true));
        assert_eq!(ids(&list), [2, 1]);
        assert_eq!(*log.borrow(), [(1, 1, 0, 1), (0, 0, 1, 2)]);
        assert_eq!(list.participant(2).unwrap(), second);
        assert!(second.is_speaking());
        assert_eq!(list.participant_by_audio_source(20).unwrap(), second);
        log.borrow_mut().clear();

        // An update in place emits nothing on the model.
        list.apply(participant(2, "c", false));
        assert!(log.borrow().is_empty());
        assert!(!second.is_speaking());

        list.apply(participant(1, "", false));
        assert_eq!(ids(&list), [2]);
        assert_eq!(*log.borrow(), [(1, 1, 0, 1)]);
    }

    #[test]
    fn unknown_conference_users_are_listed() {
        let list = GroupCallParticipantList::default();
        list.apply(participant(1, "b", false));
        list.set_known_user_ids(&[1, 5, 6]);
        assert_eq!(ids(&list), [1, 5, 6]);
        assert!(list.participant(5).unwrap().is_placeholder());
        assert!(!list.participant(1).unwrap().is_placeholder());

        // A placeholder turns into a real participant in place of the list.
        list.apply(participant(6, "c", false));
        assert_eq!(ids(&list), [6, 1, 5]);
        assert!(!list.participant(6).unwrap().is_placeholder());

        // Users that left the list lose their placeholder, others stay.
        list.set_known_user_ids(&[1]);
        assert_eq!(ids(&list), [6, 1]);

        list.clear();
        assert_eq!(list.n_items(), 0);
    }
}
