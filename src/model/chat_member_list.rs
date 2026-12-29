//! Members of a basic group or supergroup as a paginated `GListModel`.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

/// Page size of `getSupergroupMembers` (the server maximum is 200).
const PAGE_SIZE: i32 = 100;

/// Which members a [`ChatMemberList`] shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum MemberFilter {
    /// Recently active members (everybody, for small groups).
    #[default]
    Recent,
    Administrators,
    Bots,
    /// Restricted members matching the query (empty for all).
    Restricted(String),
    /// Banned members matching the query (empty for all).
    Banned(String),
    /// Members whose name or username matches the query.
    Search(String),
}

impl MemberFilter {
    /// The same kind of list narrowed to `query`; an empty query on a search
    /// falls back to the recent members.
    pub(crate) fn with_query(&self, query: &str) -> Self {
        let query = query.trim().to_owned();
        match self {
            Self::Restricted(_) => Self::Restricted(query),
            Self::Banned(_) => Self::Banned(query),
            Self::Recent | Self::Search(_) => {
                if query.is_empty() {
                    Self::Recent
                } else {
                    Self::Search(query)
                }
            }
            Self::Administrators => Self::Administrators,
            Self::Bots => Self::Bots,
        }
    }

    fn supergroup_filter(&self) -> tdlib::enums::SupergroupMembersFilter {
        use tdlib::enums::SupergroupMembersFilter as F;
        match self {
            Self::Recent => F::Recent,
            Self::Administrators => F::Administrators,
            Self::Bots => F::Bots,
            Self::Restricted(query) => {
                F::Restricted(tdlib::types::SupergroupMembersFilterRestricted {
                    query: query.clone(),
                })
            }
            Self::Banned(query) => F::Banned(tdlib::types::SupergroupMembersFilterBanned {
                query: query.clone(),
            }),
            Self::Search(query) => F::Search(tdlib::types::SupergroupMembersFilterSearch {
                query: query.clone(),
            }),
        }
    }

    /// The `searchChatMembers` arguments used for basic groups, whose member
    /// list has no server-side pagination.
    fn basic_group_filter(&self) -> (String, Option<tdlib::enums::ChatMembersFilter>) {
        use tdlib::enums::ChatMembersFilter as F;
        match self {
            Self::Recent => (String::new(), Some(F::Members)),
            Self::Administrators => (String::new(), Some(F::Administrators)),
            Self::Bots => (String::new(), Some(F::Bots)),
            Self::Restricted(query) => (query.clone(), Some(F::Restricted)),
            Self::Banned(query) => (query.clone(), Some(F::Banned)),
            Self::Search(query) => (query.clone(), Some(F::Members)),
        }
    }
}

/// Coarse role of a member, used for the role label and for deciding which
/// management actions make sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MemberRole {
    Owner,
    Administrator,
    Member,
    Restricted,
    Left,
    Banned,
}

impl MemberRole {
    pub(crate) fn from_status(status: &tdlib::enums::ChatMemberStatus) -> Self {
        use tdlib::enums::ChatMemberStatus::*;
        match status {
            Creator(_) => Self::Owner,
            Administrator(_) => Self::Administrator,
            Member(_) => Self::Member,
            Restricted(_) => Self::Restricted,
            Left => Self::Left,
            Banned(_) => Self::Banned,
        }
    }
}

mod member_imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatMember {
        pub(super) sender: OnceCell<model::MessageSender>,
        pub(super) status: RefCell<Option<tdlib::enums::ChatMemberStatus>>,
        pub(super) tag: RefCell<String>,
        pub(super) joined_date: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatMember {
        const NAME: &'static str = "ChatMember";
        type Type = super::ChatMember;
    }

    impl ObjectImpl for ChatMember {}
}

glib::wrapper! {
    /// One member of a chat with its status.
    pub(crate) struct ChatMember(ObjectSubclass<member_imp::ChatMember>);
}

impl ChatMember {
    pub(crate) fn new(session: &model::ClientStateSession, member: tdlib::types::ChatMember) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.sender
            .set(model::MessageSender::new(session, &member.member_id))
            .unwrap();
        imp.status.replace(Some(member.status));
        imp.tag.replace(member.tag);
        imp.joined_date.set(member.joined_chat_date);
        obj
    }

    pub(crate) fn sender(&self) -> &model::MessageSender {
        self.imp().sender.get().unwrap()
    }

    pub(crate) fn user(&self) -> Option<model::User> {
        self.sender().as_user().cloned()
    }

    /// The TDLib sender identifier of the member.
    pub(crate) fn td_sender(&self) -> tdlib::enums::MessageSender {
        match self.sender() {
            model::MessageSender::User(user) => {
                tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                    user_id: user.id(),
                })
            }
            model::MessageSender::Chat(chat) => {
                tdlib::enums::MessageSender::Chat(tdlib::types::MessageSenderChat {
                    chat_id: chat.id(),
                })
            }
        }
    }

    pub(crate) fn status(&self) -> tdlib::enums::ChatMemberStatus {
        self.imp()
            .status
            .borrow()
            .clone()
            .unwrap_or(tdlib::enums::ChatMemberStatus::Left)
    }

    pub(crate) fn role(&self) -> MemberRole {
        MemberRole::from_status(&self.status())
    }

    /// The member tag (the administrator's custom title for administrators).
    pub(crate) fn tag(&self) -> String {
        self.imp().tag.borrow().clone()
    }

    pub(crate) fn joined_date(&self) -> i32 {
        self.imp().joined_date.get()
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ChatMemberList {
        pub(super) chat: OnceCell<model::Chat>,
        pub(super) filter: RefCell<MemberFilter>,
        pub(super) list: RefCell<Vec<super::ChatMember>>,
        pub(super) has_more: Cell<bool>,
        pub(super) loading: Cell<bool>,
        /// Bumped on every filter change so a stale response is dropped.
        pub(super) generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatMemberList {
        const NAME: &'static str = "ChatMemberList";
        type Type = super::ChatMemberList;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ChatMemberList {}

    impl ListModelImpl for ChatMemberList {
        fn item_type(&self) -> glib::Type {
            super::ChatMember::static_type()
        }

        fn n_items(&self) -> u32 {
            self.list.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.list
                .borrow()
                .get(position as usize)
                .map(|member| member.clone().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatMemberList(ObjectSubclass<imp::ChatMemberList>)
        @implements gio::ListModel;
}

impl ChatMemberList {
    pub(crate) fn new(chat: &model::Chat, filter: MemberFilter) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.chat.set(chat.clone()).unwrap();
        imp.filter.replace(filter);
        imp.has_more.set(true);
        obj
    }

    pub(crate) fn chat(&self) -> &model::Chat {
        self.imp().chat.get().unwrap()
    }

    pub(crate) fn filter(&self) -> MemberFilter {
        self.imp().filter.borrow().clone()
    }

    pub(crate) fn has_more(&self) -> bool {
        self.imp().has_more.get()
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.imp().loading.get()
    }

    /// Switches to another filter: the list is emptied and must be filled
    /// again with [`Self::load_more`].
    pub(crate) fn set_filter(&self, filter: MemberFilter) {
        let imp = self.imp();
        if *imp.filter.borrow() == filter {
            return;
        }
        imp.filter.replace(filter);
        self.clear();
    }

    /// Drops everything loaded so far, e.g. after a member was changed.
    pub(crate) fn clear(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        imp.loading.set(false);
        imp.has_more.set(true);
        let removed = {
            let mut list = imp.list.borrow_mut();
            let removed = list.len() as u32;
            list.clear();
            removed
        };
        if removed > 0 {
            self.items_changed(0, removed, 0);
        }
    }

    /// Loads the next page. Returns `Ok(false)` when nothing was requested
    /// (already loading, or the list is complete).
    pub(crate) async fn load_more(&self) -> Result<bool, tdlib::types::Error> {
        let imp = self.imp();
        if imp.loading.get() || !imp.has_more.get() {
            return Ok(false);
        }

        let chat = self.chat().clone();
        let session = chat.session_();
        let client_id = session.client_().id();
        let filter = self.filter();
        let generation = imp.generation.get();
        let offset = imp.list.borrow().len() as i32;

        imp.loading.set(true);
        let result = match chat.chat_type() {
            model::ChatType::Supergroup(supergroup) => {
                tdlib::functions::get_supergroup_members(
                    supergroup.id(),
                    Some(filter.supergroup_filter()),
                    offset,
                    PAGE_SIZE,
                    client_id,
                )
                .await
                .map(|tdlib::enums::ChatMembers::ChatMembers(members)| (members, true))
            }
            model::ChatType::BasicGroup(_) => {
                let (query, td_filter) = filter.basic_group_filter();
                tdlib::functions::search_chat_members(chat.id(), query, 200, td_filter, client_id)
                    .await
                    .map(|tdlib::enums::ChatMembers::ChatMembers(members)| (members, false))
            }
            model::ChatType::Private(_) | model::ChatType::Secret(_) => {
                Ok((tdlib::types::ChatMembers::default(), false))
            }
        };

        if imp.generation.get() != generation {
            // The filter changed while the request was in flight.
            return Ok(false);
        }
        imp.loading.set(false);

        let (members, paginated) = result?;
        let page_len = members.members.len();

        let new_members: Vec<ChatMember> = members
            .members
            .into_iter()
            .map(|member| ChatMember::new(&session, member))
            .collect();

        let (position, added) = {
            let mut list = imp.list.borrow_mut();
            let position = list.len() as u32;
            list.extend(new_members);
            (position, page_len as u32)
        };
        imp.has_more.set(has_more_after(
            paginated,
            page_len,
            position as usize + page_len,
            members.total_count,
        ));
        if added > 0 {
            self.items_changed(position, 0, added);
        }

        Ok(true)
    }
}

/// Whether another page can exist after a page of `page_len` members brought
/// the list to `loaded` of `total_count`.
fn has_more_after(paginated: bool, page_len: usize, loaded: usize, total_count: i32) -> bool {
    paginated && page_len > 0 && (loaded as i64) < total_count as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_narrows_or_resets_the_filter() {
        assert_eq!(
            MemberFilter::Recent.with_query(" ann "),
            MemberFilter::Search("ann".into())
        );
        assert_eq!(
            MemberFilter::Search("ann".into()).with_query(""),
            MemberFilter::Recent
        );
        assert_eq!(
            MemberFilter::Banned(String::new()).with_query("bob"),
            MemberFilter::Banned("bob".into())
        );
        assert_eq!(
            MemberFilter::Administrators.with_query("x"),
            MemberFilter::Administrators
        );
    }

    #[test]
    fn pagination_stops_at_the_total_or_on_an_empty_page() {
        assert!(has_more_after(true, 100, 100, 250));
        assert!(!has_more_after(true, 50, 250, 250));
        assert!(!has_more_after(true, 0, 100, 250));
        // Basic groups arrive in one piece.
        assert!(!has_more_after(false, 200, 200, 500));
    }

    #[test]
    fn role_follows_the_status() {
        use tdlib::enums::ChatMemberStatus as S;
        assert_eq!(
            MemberRole::from_status(&S::Creator(Default::default())),
            MemberRole::Owner
        );
        assert_eq!(
            MemberRole::from_status(&S::Member(Default::default())),
            MemberRole::Member
        );
        assert_eq!(MemberRole::from_status(&S::Left), MemberRole::Left);
        assert_eq!(
            MemberRole::from_status(&S::Banned(Default::default())),
            MemberRole::Banned
        );
    }
}
