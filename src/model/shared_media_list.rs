//! Messages of one chat matching a shared-media filter, as a paginated
//! `GListModel` (newest first).

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

/// Page size of `searchChatMessages` (the server maximum is 100).
const PAGE_SIZE: i32 = 60;

/// The shared media tabs of a profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum SharedMediaKind {
    #[default]
    Media,
    Files,
    Links,
    Music,
    Voice,
    Gifs,
}

impl SharedMediaKind {
    pub(crate) const ALL: [Self; 6] = [
        Self::Media,
        Self::Files,
        Self::Links,
        Self::Music,
        Self::Voice,
        Self::Gifs,
    ];

    pub(crate) fn filter(self) -> tdlib::enums::SearchMessagesFilter {
        use tdlib::enums::SearchMessagesFilter as F;
        match self {
            Self::Media => F::PhotoAndVideo,
            Self::Files => F::Document,
            Self::Links => F::Url,
            Self::Music => F::Audio,
            Self::Voice => F::VoiceAndVideoNote,
            Self::Gifs => F::Animation,
        }
    }

    /// Whether the tab is a thumbnail grid rather than a list of rows.
    pub(crate) fn is_grid(self) -> bool {
        matches!(self, Self::Media | Self::Gifs)
    }
}

/// Where the next `searchChatMessages` request starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cursor {
    /// Nothing loaded yet: start from the last message.
    Start,
    /// Continue from this message identifier.
    From(i64),
    /// Everything is loaded.
    End,
}

impl Cursor {
    fn start_message_id(self) -> Option<i64> {
        match self {
            Self::Start => Some(0),
            Self::From(id) => Some(id),
            Self::End => None,
        }
    }

    /// The cursor after a response carrying `next_from_message_id`; 0 means
    /// there are no more results.
    fn advance(next_from_message_id: i64) -> Self {
        if next_from_message_id == 0 {
            Self::End
        } else {
            Self::From(next_from_message_id)
        }
    }
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct SharedMediaList {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) kind: Cell<SharedMediaKind>,
        pub(super) list: RefCell<Vec<model::Message>>,
        pub(super) cursor: Cell<Cursor>,
        pub(super) loading: Cell<bool>,
        pub(super) deleted_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    impl Default for SharedMediaList {
        fn default() -> Self {
            Self {
                chat: Default::default(),
                kind: Default::default(),
                list: Default::default(),
                cursor: Cell::new(Cursor::Start),
                loading: Default::default(),
                deleted_handler: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SharedMediaList {
        const NAME: &'static str = "SharedMediaList";
        type Type = super::SharedMediaList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for SharedMediaList {
        fn dispose(&self) {
            if let Some(handler) = self.deleted_handler.take()
                && let Some(chat) = self.chat.get()
            {
                chat.disconnect(handler);
            }
        }
    }

    impl ListModelImpl for SharedMediaList {
        fn item_type(&self) -> glib::Type {
            model::Message::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|message| message.clone().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct SharedMediaList(ObjectSubclass<imp::SharedMediaList>)
        @implements gio::ListModel;
}

impl SharedMediaList {
    pub(crate) fn new(chat: &model::Chat, kind: SharedMediaKind) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.chat.set(chat.clone()).unwrap();
        imp.kind.set(kind);

        let handler = chat.connect_deleted_message(glib::clone!(
            #[weak]
            obj,
            move |_, message| obj.remove_message(message.id())
        ));
        imp.deleted_handler.replace(Some(handler));

        obj
    }

    pub(crate) fn chat(&self) -> &model::Chat {
        self.imp().chat.get().unwrap()
    }

    pub(crate) fn kind(&self) -> SharedMediaKind {
        self.imp().kind.get()
    }

    pub(crate) fn has_more(&self) -> bool {
        self.imp().cursor.get() != Cursor::End
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.imp().loading.get()
    }

    fn remove_message(&self, message_id: i64) {
        let position = {
            let mut list = self.imp().list.borrow_mut();
            let Some(position) = list.iter().position(|message| message.id() == message_id)
            else {
                return;
            };
            list.remove(position);
            position
        };
        self.items_changed(position as u32, 1, 0);
    }

    /// Loads the next (older) page. Returns `Ok(false)` when nothing was
    /// requested (already loading, or the list is complete).
    pub(crate) async fn load_more(&self) -> Result<bool, tdlib::types::Error> {
        let imp = self.imp();
        if imp.loading.get() {
            return Ok(false);
        }
        let Some(from_message_id) = imp.cursor.get().start_message_id() else {
            return Ok(false);
        };

        let chat = self.chat().clone();
        let session = chat.session_();

        imp.loading.set(true);
        let result = tdlib::functions::search_chat_messages(
            chat.id(),
            None,
            String::new(),
            None,
            from_message_id,
            0,
            PAGE_SIZE,
            Some(self.kind().filter()),
            session.client_().id(),
        )
        .await;

        let found = match result {
            Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => found,
            Err(e) => {
                imp.loading.set(false);
                return Err(e);
            }
        };

        // Sender chats must exist before the messages enter the model.
        session.ensure_sender_chats(found.messages.iter()).await;
        imp.loading.set(false);

        imp.cursor.set(Cursor::advance(found.next_from_message_id));

        let messages: Vec<model::Message> = found
            .messages
            .into_iter()
            .map(|message| chat.upsert_message(message))
            .collect();

        let (position, added) = {
            let mut list = imp.list.borrow_mut();
            let position = list.len();
            // A message deleted and re-fetched, or an overlapping page, must
            // not appear twice.
            for message in messages {
                if !list.iter().any(|known| known.id() == message.id()) {
                    list.push(message);
                }
            }
            (position as u32, (list.len() - position) as u32)
        };
        if added > 0 {
            self.items_changed(position, 0, added);
        }

        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_walks_to_the_end() {
        assert_eq!(Cursor::Start.start_message_id(), Some(0));
        let cursor = Cursor::advance(4096);
        assert_eq!(cursor.start_message_id(), Some(4096));
        let cursor = Cursor::advance(0);
        assert_eq!(cursor, Cursor::End);
        assert_eq!(cursor.start_message_id(), None);
    }

    #[test]
    fn every_tab_has_a_distinct_filter() {
        let filters: Vec<_> = SharedMediaKind::ALL
            .iter()
            .map(|kind| kind.filter())
            .collect();
        for (index, filter) in filters.iter().enumerate() {
            assert!(!filters[index + 1..].contains(filter));
        }
        assert!(SharedMediaKind::Media.is_grid());
        assert!(!SharedMediaKind::Files.is_grid());
    }
}
