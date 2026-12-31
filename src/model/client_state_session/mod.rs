use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;

use glib::Properties;
use glib::clone;
use glib::prelude::*;
use glib::subclass::prelude::*;
use gtk::glib;

use crate::model;
use crate::types::ChatId;
use crate::types::SecretChatId;
use crate::types::UserId;
use crate::utils;

mod downloads;
mod options;
mod server_state;

pub(crate) use self::server_state::PendingTermsOfService;
pub(crate) use self::server_state::ServiceNotification;
pub(crate) use self::server_state::ServiceNotificationKind;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::ClientStateSession)]
    pub(crate) struct ClientStateSession {
        pub(super) chats: RefCell<HashMap<i64, model::Chat>>,
        pub(super) users: RefCell<HashMap<i64, model::User>>,
        pub(super) basic_groups: RefCell<HashMap<i64, model::BasicGroup>>,
        pub(super) supergroups: RefCell<HashMap<i64, model::Supergroup>>,
        pub(super) secret_chats: RefCell<HashMap<SecretChatId, model::SecretChat>>,
        /// Accent colour tables from `updateAccentColors` / `updateProfileAccentColors`.
        pub(super) accent_colors: RefCell<model::AccentColorTable>,
        pub(super) downloading_files:
            RefCell<HashMap<i32, Vec<async_channel::Sender<tdlib::types::File>>>>,
        /// Keeps the account's storage policy following the settings (see
        /// `model::storage_policy`).
        pub(super) storage_settings: OnceCell<gtk::gio::Settings>,
        /// The session-wide audio player; see `downloads.rs` for the accessor.
        pub(super) audio_player: OnceCell<model::AudioPlayer>,
        /// TDLib's download list; see `downloads.rs` for the accessor.
        pub(super) downloads: OnceCell<model::DownloadList>,

        #[property(get, set, construct_only)]
        pub(super) client: glib::WeakRef<model::Client>,
        #[property(get)]
        pub(super) me: glib::WeakRef<model::User>,
        #[property(get = Self::main_chat_list)]
        pub(super) main_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::archive_chat_list)]
        pub(super) archive_chat_list: OnceCell<model::ChatList>,
        #[property(get = Self::chat_folder_list)]
        pub(super) chat_folder_list: OnceCell<model::ChatFolderList>,
        /// Saved Messages topics, filled by `updateSavedMessagesTopic`.
        pub(super) saved_messages_topics: OnceCell<model::SavedMessagesTopicList>,
        /// Calls, video chats and group calls (see `call_manager()`).
        pub(super) call_manager: OnceCell<model::calls::CallManager>,
        /// Story lists, active stories and the story cache (see `story_store()`).
        pub(super) story_store: OnceCell<model::StoryStore>,
        #[property(get)]
        pub(super) private_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) group_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        #[property(get)]
        pub(super) channel_chats_notification_settings:
            RefCell<model::BoxedScopeNotificationSettings>,
        /// The user's server-side default ("favorite") reaction, delivered via
        /// `updateDefaultReactionType`. Not a GObject property because
        /// `ReactionType` has no meaningful default value.
        pub(super) default_reaction_type: RefCell<Option<model::BoxedReactionType>>,
        /// Cache of resolved standard-emoji reaction assets (static icon, animations),
        /// keyed by emoji. Reaction emoji are a tiny, heavily repeated set, so caching
        /// avoids an async round-trip per reaction chip and gives the tap-burst a
        /// ready source for the animations the badge just resolved.
        pub(super) emoji_reactions:
            RefCell<HashMap<String, std::rc::Rc<tdlib::types::EmojiReaction>>>,
        /// Whole Telegram Stars owned by the user, from `updateOwnedStarCount`.
        #[property(get)]
        pub(super) star_balance: std::cell::Cell<i64>,
        /// The full owned Star amount (with nanostars) behind `star-balance`.
        pub(super) star_amount: RefCell<tdlib::types::StarAmount>,
        /// Premium/Business state delivered through updates (quick replies).
        pub(super) premium_state: OnceCell<model::PremiumState>,
        /// The default chat backgrounds from `updateDefaultBackground`:
        /// `[light, dark]`; `None` means the built-in one.
        pub(super) default_backgrounds: RefCell<[Option<tdlib::types::Background>; 2]>,
        /// Bumped whenever a default background changes, for observers of
        /// `default_background()`.
        #[property(get)]
        pub(super) default_background_serial: std::cell::Cell<u32>,
        /// TDLib option values from `updateOption` (see `server_state.rs`
        /// for the accessors and the `option-changed` signal).
        pub(super) options: RefCell<options::OptionStore>,
        /// Service notifications not shown yet (`take_service_notification`).
        pub(super) service_notifications:
            RefCell<std::collections::VecDeque<server_state::ServiceNotification>>,
        /// Terms of service waiting for the user's decision.
        pub(super) terms_of_service: RefCell<Option<server_state::PendingTermsOfService>>,
        /// The first session waiting for an "Is it you?" answer.
        pub(super) unconfirmed_session: RefCell<Option<tdlib::types::UnconfirmedSession>>,
        /// The actions currently suggested by the server.
        pub(super) suggested_actions: RefCell<Vec<tdlib::enums::SuggestedAction>>,
        /// The free speech recognition allowance, once announced.
        pub(super) speech_recognition_trial:
            RefCell<Option<tdlib::types::UpdateSpeechRecognitionTrial>>,
        /// The emoji chat themes from `updateEmojiChatThemes`.
        pub(super) emoji_chat_themes: RefCell<Vec<tdlib::types::EmojiChatTheme>>,
        /// The emoji usable as reactions, from `updateActiveEmojiReactions`.
        pub(super) active_emoji_reactions: RefCell<Vec<String>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientStateSession {
        const NAME: &'static str = "ClientStateSession";
        type Type = super::ClientStateSession;
    }

    impl ObjectImpl for ClientStateSession {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: std::sync::OnceLock<Vec<glib::subclass::Signal>> =
                std::sync::OnceLock::new();
            SIGNALS.get_or_init(server_state::signals)
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            // Seed the chat lists from the local database right away. The
            // server-side option below is a request that can stay pending
            // indefinitely without connectivity, so it must not gate the load.
            obj.fetch_chats();

            // When TDLib may delete downloaded files: the user's choice, for
            // this account too, before its optimizer can run with defaults.
            let _ = self
                .storage_settings
                .set(model::storage_policy::follow(obj.client_().id()));

            utils::spawn(clone!(
                #[weak]
                obj,
                async move {
                    if let Err(e) = tdlib::functions::set_option(
                        "notification_group_count_max".to_string(),
                        Some(tdlib::enums::OptionValue::Integer(
                            tdlib::types::OptionValueInteger { value: 5 },
                        )),
                        obj.client_().id(),
                    )
                    .await
                    {
                        log::warn!("Error setting the notification_group_count_max option: {e:?}");
                    }
                }
            ));
        }
    }

    impl ClientStateSession {
        /// Returns the main chat list.
        pub(crate) fn main_chat_list(&self) -> model::ChatList {
            self.main_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Main))
                .to_owned()
        }

        /// Returns the list of archived chats.
        pub(crate) fn archive_chat_list(&self) -> model::ChatList {
            self.archive_chat_list
                .get_or_init(|| model::ChatList::new(&self.obj(), tdlib::enums::ChatList::Archive))
                .to_owned()
        }

        pub(crate) fn chat_folder_list(&self) -> model::ChatFolderList {
            self.chat_folder_list
                .get_or_init(|| model::ChatFolderList::from(&*self.obj()))
                .to_owned()
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientStateSession(ObjectSubclass<imp::ClientStateSession>);
}

impl ClientStateSession {
    pub(crate) fn new(client: &model::Client, me: tdlib::types::User) -> Self {
        let obj: Self = glib::Object::builder().property("client", client).build();
        obj.imp().me.set(Some(&obj.upsert_user(me)));
        obj
    }

    weak_getter!(client_, client, model::Client);
    weak_getter!(me_, me, model::User);

    fn chat_list(&self, chat_list: tdlib::enums::ChatList) -> model::ChatList {
        match chat_list {
            tdlib::enums::ChatList::Main => self.main_chat_list(),
            tdlib::enums::ChatList::Archive => self.archive_chat_list(),
            tdlib::enums::ChatList::Folder(folder) => self
                .chat_folder_list()
                .get_or_create(folder.chat_folder_id.into()),
        }
    }

    /// The owner of calls, video chats and group calls (created on first
    /// use; the call updates are routed to it in `handle_update`).
    pub(crate) fn call_manager(&self) -> model::calls::CallManager {
        self.imp()
            .call_manager
            .get_or_init(|| model::calls::CallManager::new(self))
            .clone()
    }

    /// The Saved Messages topic list (created on first use; TDLib fills it
    /// through `updateSavedMessagesTopic` after `loadSavedMessagesTopics`).
    pub(crate) fn saved_messages_topics(&self) -> model::SavedMessagesTopicList {
        self.imp()
            .saved_messages_topics
            .get_or_init(model::SavedMessagesTopicList::default)
            .clone()
    }

    /// Everything known about stories (created on first use; TDLib fills it
    /// through the story updates routed in `handle_update`).
    pub(crate) fn story_store(&self) -> model::StoryStore {
        self.imp()
            .story_store
            .get_or_init(|| model::StoryStore::new(self))
            .clone()
    }

    /// The chats with active stories of a story list, in display order.
    pub(crate) fn story_list(&self, kind: model::StoryListKind) -> Option<model::ActiveStoriesList> {
        self.story_store().list(kind)
    }

    /// Returns the `model::SecretChat` of the specified id, if present.
    pub(crate) fn try_secret_chat(&self, id: SecretChatId) -> Option<model::SecretChat> {
        self.imp().secret_chats.borrow().get(&id).cloned()
    }

    /// Returns the `model::Chat` of the specified id, if present.
    pub(crate) fn try_chat(&self, id: ChatId) -> Option<model::Chat> {
        self.imp().chats.borrow().get(&id).cloned()
    }

    /// Returns the `model::Chat` of the specified id. Panics if the chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::Chat` exists in the list.
    pub(crate) fn chat(&self, id: ChatId) -> model::Chat {
        self.try_chat(id)
            .unwrap_or_else(|| panic!("Failed to get expected model::Chat {id}"))
    }

    /// Returns the `model::Chat` of the specified id, materializing it through
    /// `getChat` when the chat never surfaced in an update (e.g. a discussion
    /// group only referenced by a channel's `linked_chat_id`, reached through
    /// the Replies bot). Returns `None` when TDLib cannot provide the chat.
    pub(crate) async fn chat_or_fetch(&self, id: ChatId) -> Option<model::Chat> {
        if let Some(chat) = self.try_chat(id) {
            return Some(chat);
        }
        let client_id = self.client_().id();
        if let Err(e) = tdlib::functions::get_chat(id, client_id).await {
            log::warn!("Failed to fetch chat {id}: {e:?}");
            return None;
        }
        // The chat lands in our map through `updateNewChat`; normally the
        // update precedes the response, but give the update loop a beat in
        // case the response was processed first.
        for _ in 0..20 {
            if let Some(chat) = self.try_chat(id) {
                return Some(chat);
            }
            glib::timeout_future(std::time::Duration::from_millis(50)).await;
        }
        log::warn!("Chat {id} did not materialize after getChat");
        None
    }

    pub(crate) fn upsert_user(&self, td_user: tdlib::types::User) -> model::User {
        let mut users = self.imp().users.borrow_mut();

        match users.entry(td_user.id) {
            Entry::Occupied(entry) => {
                let user = entry.get();
                user.update(td_user);
                user.to_owned()
            }
            Entry::Vacant(entry) => {
                let user = model::User::new(self, td_user);
                entry.insert(user.clone());
                user
            }
        }
    }

    /// Returns the `model::Chat` of the specified id, creating an in-place
    /// placeholder when a message references a sender chat that has not been
    /// announced yet (TDLib's type-before-id guarantee does not cover the
    /// `last_message` embedded in `updateNewChat` itself). The placeholder is
    /// materialized through `getChat` and completed by the resulting
    /// `updateNewChat`.
    pub(crate) fn chat_or_placeholder(&self, id: ChatId) -> model::Chat {
        if let Some(chat) = self.try_chat(id) {
            return chat;
        }
        log::warn!("Chat {id} referenced before being announced; creating a placeholder");
        let chat = model::Chat::new_placeholder_for_sender(self, id);
        self.imp().chats.borrow_mut().insert(id, chat.clone());
        let client_id = self.client_().id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::get_chat(id, client_id).await {
                log::warn!("Failed to fetch placeholder chat {id}: {e:?}");
            }
        });
        chat
    }

    /// TDLib announces chats through `updateNewChat` before any response that
    /// references them, but updates are consumed by a separate task: a response
    /// can be handled before its announcements land there. Materialize every
    /// sender chat of freshly fetched messages before they enter the model, so
    /// building a `MessageSender::Chat` never races an unknown id.
    pub(crate) async fn ensure_sender_chats<'a>(
        &self,
        messages: impl IntoIterator<Item = &'a tdlib::types::Message>,
    ) {
        let mut seen = std::collections::HashSet::new();
        for message in messages {
            if let tdlib::enums::MessageSender::Chat(data) = &message.sender_id
                && seen.insert(data.chat_id)
                && self.try_chat(data.chat_id).is_none()
            {
                self.chat_or_fetch(data.chat_id).await;
            }
        }
    }

    /// Returns the `model::User` of the specified id, or `None` if it has not been
    /// loaded yet.
    pub(crate) fn try_user(&self, user_id: UserId) -> Option<model::User> {
        self.imp().users.borrow().get(&user_id).cloned()
    }

    /// Returns the `model::User` of the specified id, inserting a placeholder and
    /// fetching the real user from TDLib in the background if it is not yet
    /// cached.
    ///
    /// The "types are returned before their ids" guarantee holds for the update
    /// stream, but not always for results of direct requests such as
    /// `getChatHistory`, which can reference a sender that has not been pushed to
    /// the client yet. Using this instead of [`Self::try_user`] there keeps message
    /// construction from panicking on a not-yet-known sender.
    pub(crate) fn user_or_fetch(&self, user_id: UserId) -> model::User {
        if let Some(user) = self.try_user(user_id) {
            return user;
        }

        log::warn!("User {user_id} referenced before being loaded; fetching it");

        let placeholder = model::User::new_placeholder(self, user_id);
        self.imp()
            .users
            .borrow_mut()
            .insert(user_id, placeholder.clone());

        let client_id = self.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                match tdlib::functions::get_user(user_id, client_id).await {
                    Ok(tdlib::enums::User::User(td_user)) => {
                        session.upsert_user(td_user);
                    }
                    Err(e) => log::warn!("Failed to fetch user {user_id}: {e:?}"),
                }
            }
        ));

        placeholder
    }

    /// The accent colour tables announced by TDLib (profile editor pickers).
    pub(crate) fn accent_colors(&self) -> std::cell::Ref<'_, model::AccentColorTable> {
        self.imp().accent_colors.borrow()
    }

    /// Returns the `model::Supergroup` of the specified id, if present.
    pub(crate) fn try_supergroup(&self, id: i64) -> Option<model::Supergroup> {
        self.imp().supergroups.borrow().get(&id).cloned()
    }

    /// Returns the `model::BasicGroup` of the specified id, if present.
    pub(crate) fn try_basic_group(&self, id: i64) -> Option<model::BasicGroup> {
        self.imp().basic_groups.borrow().get(&id).cloned()
    }

    /// Returns the `model::Supergroup` of the specified id, inserting a
    /// placeholder and fetching the real object in the background when TDLib
    /// has not announced it yet (the type-before-id guarantee covers the update
    /// stream, not direct request results).
    pub(crate) fn supergroup_or_fetch(
        &self,
        supergroup_id: i64,
        is_channel: bool,
    ) -> model::Supergroup {
        if let Some(supergroup) = self.try_supergroup(supergroup_id) {
            return supergroup;
        }
        log::warn!("Supergroup {supergroup_id} referenced before being loaded; fetching it");
        let placeholder = model::Supergroup::new_placeholder(supergroup_id, is_channel);
        self.imp()
            .supergroups
            .borrow_mut()
            .insert(supergroup_id, placeholder.clone());
        let client_id = self.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                match tdlib::functions::get_supergroup(supergroup_id, client_id).await {
                    Ok(tdlib::enums::Supergroup::Supergroup(supergroup)) => {
                        session.upsert_supergroup(supergroup);
                    }
                    Err(e) => log::warn!("Failed to fetch supergroup {supergroup_id}: {e:?}"),
                }
            }
        ));
        placeholder
    }

    /// Inserts or refreshes (in place) the `model::Supergroup` for a TDLib
    /// supergroup, so objects referenced through placeholders converge on the
    /// real data without orphaning anything already bound to them.
    pub(crate) fn upsert_supergroup(&self, td_supergroup: tdlib::types::Supergroup) {
        let mut supergroups = self.imp().supergroups.borrow_mut();
        match supergroups.entry(td_supergroup.id) {
            Entry::Occupied(entry) => entry.get().update(td_supergroup),
            Entry::Vacant(entry) => {
                entry.insert(model::Supergroup::from(td_supergroup));
            }
        }
    }

    /// Returns the `model::BasicGroup` of the specified id, inserting a
    /// placeholder and fetching the real object in the background when TDLib
    /// has not announced it yet.
    pub(crate) fn basic_group_or_fetch(&self, basic_group_id: i64) -> model::BasicGroup {
        if let Some(basic_group) = self.try_basic_group(basic_group_id) {
            return basic_group;
        }
        log::warn!("Basic group {basic_group_id} referenced before being loaded; fetching it");
        let placeholder = model::BasicGroup::new_placeholder(basic_group_id);
        self.imp()
            .basic_groups
            .borrow_mut()
            .insert(basic_group_id, placeholder.clone());
        let client_id = self.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                match tdlib::functions::get_basic_group(basic_group_id, client_id).await {
                    Ok(tdlib::enums::BasicGroup::BasicGroup(basic_group)) => {
                        session.upsert_basic_group(basic_group);
                    }
                    Err(e) => log::warn!("Failed to fetch basic group {basic_group_id}: {e:?}"),
                }
            }
        ));
        placeholder
    }

    /// Inserts or refreshes (in place) the `model::BasicGroup` for a TDLib
    /// basic group.
    pub(crate) fn upsert_basic_group(&self, td_basic_group: tdlib::types::BasicGroup) {
        let mut basic_groups = self.imp().basic_groups.borrow_mut();
        match basic_groups.entry(td_basic_group.id) {
            Entry::Occupied(entry) => entry.get().update(td_basic_group),
            Entry::Vacant(entry) => {
                entry.insert(model::BasicGroup::from(td_basic_group));
            }
        }
    }

    /// Returns the `model::SecretChat` of the specified id. Panics if the secret chat is not present.
    ///
    /// Note that TDLib guarantees that types are always returned before their ids,
    /// so if you use an id returned by TDLib, it should be expected that the
    /// relative `model::SecretChat` exists in the list.
    pub(crate) fn secret_chat(&self, id: SecretChatId) -> model::SecretChat {
        self.imp()
            .secret_chats
            .borrow()
            .get(&id)
            .expect("Failed to get expected model::SecretChat")
            .clone()
    }

    pub(crate) fn fetch_chats(&self) {
        self.archive_chat_list().fetch();
        self.main_chat_list().fetch();
    }

    /// Fetches the contacts of the user.
    pub(crate) async fn fetch_contacts(&self) -> Result<Vec<model::User>, tdlib::types::Error> {
        let result = tdlib::functions::get_contacts(self.client_().id()).await;

        result.map(|data| {
            let tdlib::enums::Users::Users(users) = data;
            users
                .user_ids
                .into_iter()
                .map(|id| self.user_or_fetch(id))
                .collect()
        })
    }

    /// The owned Telegram Stars including the nanostar part.
    pub(crate) fn star_amount(&self) -> tdlib::types::StarAmount {
        self.imp().star_amount.borrow().clone()
    }

    /// The default chat background for the light or the dark theme, as chosen
    /// on the "Chat Background" settings page; `None` is the built-in one.
    /// `default-background-serial` notifies when it changes.
    // allow(dead_code): read by the chat background in `ui/session/content`.
    #[allow(dead_code)]
    pub(crate) fn default_background(
        &self,
        for_dark_theme: bool,
    ) -> Option<tdlib::types::Background> {
        self.imp().default_backgrounds.borrow()[usize::from(for_dark_theme)].clone()
    }

    /// Premium/Business state filled by updates (quick reply shortcuts).
    pub(crate) fn premium_state(&self) -> model::PremiumState {
        self.imp()
            .premium_state
            .get_or_init(model::PremiumState::default)
            .clone()
    }

    /// The user's server-side default ("favorite") reaction, if known.
    pub(crate) fn default_reaction_type(&self) -> Option<model::BoxedReactionType> {
        self.imp().default_reaction_type.borrow().clone()
    }

    /// Resolves a standard emoji to its reaction assets (static icon and
    /// animations), caching the result. Returns `None` when the emoji has no
    /// active reaction. Concurrent resolves for the same emoji are tolerated
    /// (first writer wins); the underlying `getEmojiReaction` is a local DB read.
    pub(crate) async fn resolve_emoji_reaction(
        &self,
        emoji: String,
    ) -> Option<std::rc::Rc<tdlib::types::EmojiReaction>> {
        if let Some(cached) = self.imp().emoji_reactions.borrow().get(&emoji) {
            return Some(cached.clone());
        }

        let client_id = self.client_().id();
        let tdlib::enums::EmojiReaction::EmojiReaction(reaction) =
            tdlib::functions::get_emoji_reaction(emoji.clone(), client_id)
                .await
                .ok()?;

        let reaction = std::rc::Rc::new(reaction);
        self.imp()
            .emoji_reactions
            .borrow_mut()
            .entry(emoji)
            .or_insert_with(|| reaction.clone());
        Some(reaction)
    }

    fn set_private_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.private_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .private_chats_notification_settings
            .replace(settings);
        self.notify_private_chats_notification_settings();
    }

    fn set_group_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.group_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .group_chats_notification_settings
            .replace(settings);
        self.notify_group_chats_notification_settings();
    }

    fn set_channel_chats_notification_settings(
        &self,
        settings: model::BoxedScopeNotificationSettings,
    ) {
        if self.channel_chats_notification_settings() == settings {
            return;
        }
        self.imp()
            .channel_chats_notification_settings
            .replace(settings);
        self.notify_channel_chats_notification_settings();
    }

    fn handle_chat_position_update(
        &self,
        chat: &model::Chat,
        position: &tdlib::types::ChatPosition,
    ) {
        use tdlib::enums::ChatList::*;

        match &position.list {
            Main => {
                self.main_chat_list().update_chat_position(chat, position);
            }
            Archive => {
                self.archive_chat_list()
                    .update_chat_position(chat, position);
            }
            Folder(data) => {
                self.chat_folder_list()
                    .get_or_create(data.chat_folder_id.into())
                    .update_chat_position(chat, position);
            }
        }
    }

    /// Hands a chat-scoped update to its chat, if the chat is known.
    fn route_chat_update(&self, chat_id: ChatId, update: tdlib::enums::Update) {
        match self.try_chat(chat_id) {
            Some(chat) => chat.handle_update(update),
            None => log::debug!("Dropping an update for the unknown chat {chat_id}"),
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update::*;

        match update {
            NewChat(data) => {
                // No need to update the chat positions here, tdlib sends
                // the correct chat positions in other updates later. A
                // placeholder may already exist (referenced as a message
                // sender); complete it in place instead of orphaning it.
                self.call_manager()
                    .set_chat_video_chat(data.chat.id, &data.chat.video_chat);
                match self.try_chat(data.chat.id) {
                    Some(chat) => chat.update_from_td(data.chat),
                    None => {
                        let chat = model::Chat::new(self, data.chat);
                        self.imp().chats.borrow_mut().insert(chat.id(), chat);
                    }
                }
            }
            ChatTitle(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPhoto(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatPermissions(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatAvailableReactions(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatLastMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatPosition(ref data) => {
                self.handle_chat_position_update(&self.chat(data.chat_id), &data.position)
            }
            ChatReadInbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReadOutbox(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatDraftMessage(ref data) => {
                let chat = self.chat(data.chat_id);
                for position in &data.positions {
                    self.handle_chat_position_update(&chat, position);
                }
                chat.handle_update(update);
            }
            ChatFolders(_) => self.chat_folder_list().handle_update(update),
            ChatNotificationSettings(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatUnreadMentionCount(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatUnreadReactionCount(ref data) => {
                if let Some(chat) = self.try_chat(data.chat_id) {
                    chat.handle_update(update);
                }
            }
            MessageUnreadReactions(ref data) => {
                if let Some(chat) = self.try_chat(data.chat_id) {
                    chat.handle_update(update);
                }
            }
            SavedMessagesTopic(data) => self.saved_messages_topics().apply(data.topic),
            SavedMessagesTopicCount(data) => {
                self.saved_messages_topics().set_topic_count(data.topic_count)
            }
            ChatBlockList(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatIsMarkedAsUnread(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatViewAsTopics(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatReplyMarkup(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatHasScheduledMessages(ref data) => self.chat(data.chat_id).handle_update(update),
            ForumTopic(ref data) => {
                // Only forums whose list is already open track topic updates;
                // the router must not fetch lists for chats never visited.
                if let Some(list) = self
                    .try_chat(data.chat_id)
                    .and_then(|chat| chat.try_forum_topic_list())
                {
                    list.apply_update(data);
                }
            }
            ForumTopicInfo(ref data) => {
                if let Some(list) = self
                    .try_chat(data.info.chat_id)
                    .and_then(|chat| chat.try_forum_topic_list())
                {
                    list.apply_info_update(&data.info);
                }
            }
            DeleteMessages(ref data) => self.chat(data.chat_id).handle_update(update),
            ChatAction(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageContent(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageEdited(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageIsPinned(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageInteractionInfo(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageMentionRead(ref data) => self.chat(data.chat_id).handle_update(update),
            MessageSendSucceeded(ref data) => self.chat(data.message.chat_id).handle_update(update),
            MessageSendFailed(ref data) => self.chat(data.message.chat_id).handle_update(update),
            NewMessage(ref data) => {
                let chat = self.chat(data.message.chat_id);
                // Forums keep their topic snapshots fresh (unread counts and
                // last messages ride only on getForumTopics).
                if let Some(list) = chat.try_forum_topic_list() {
                    list.schedule_refresh();
                }
                // A ringing invitation to a conference call.
                if !data.message.is_outgoing
                    && let tdlib::enums::MessageContent::MessageGroupCall(call) =
                        &data.message.content
                    && call.is_active
                {
                    self.call_manager().announce_conference_invitation(
                        data.message.chat_id,
                        data.message.id,
                        call.is_video,
                    );
                }
                chat.handle_update(update)
            }
            BasicGroup(data) => self.upsert_basic_group(data.basic_group),
            BasicGroupFullInfo(data) => {
                if let Some(basic_group) = self.try_basic_group(data.basic_group_id) {
                    basic_group.set_full_info(data.basic_group_full_info);
                }
            }
            SupergroupFullInfo(data) => {
                if let Some(supergroup) = self.try_supergroup(data.supergroup_id) {
                    supergroup.set_full_info(data.supergroup_full_info);
                }
            }
            UserFullInfo(data) => {
                if let Some(user) = self.try_user(data.user_id) {
                    user.set_full_info(data.user_full_info);
                }
            }
            AccentColors(data) => self.imp().accent_colors.borrow_mut().set_accent_colors(data),
            ProfileAccentColors(data) => self
                .imp()
                .accent_colors
                .borrow_mut()
                .set_profile_accent_colors(data),
            File(update) => {
                self.handle_file_update(update.file);
            }
            FileDownloads(data) => self.handle_file_downloads_update(data),
            FileAddedToDownloads(data) => self.handle_file_added_to_downloads(data),
            FileDownload(data) => self.handle_file_download_update(data),
            FileRemovedFromDownloads(data) => self.handle_file_removed_from_downloads(data),
            ReactionNotificationSettings(update) => {
                model::settings_state::set_reaction_notification_settings(
                    self.client_().id(),
                    update.notification_settings,
                );
            }
            ScopeNotificationSettings(update) => {
                use tdlib::enums::NotificationSettingsScope::*;

                let settings = model::BoxedScopeNotificationSettings(update.notification_settings);
                match update.scope {
                    PrivateChats => {
                        self.set_private_chats_notification_settings(settings);
                    }
                    GroupChats => {
                        self.set_group_chats_notification_settings(settings);
                    }
                    ChannelChats => {
                        self.set_channel_chats_notification_settings(settings);
                    }
                }
            }
            SecretChat(data) => {
                // The map borrow must end before `update`: it notifies
                // `state`, and observers may look the secret chat up again.
                match self.try_secret_chat(data.secret_chat.id.into()) {
                    Some(secret_chat) => secret_chat.update(data.secret_chat),
                    None => {
                        let secret_chat = model::SecretChat::new(
                            self.user_or_fetch(data.secret_chat.user_id),
                            data.secret_chat,
                        );
                        self.imp()
                            .secret_chats
                            .borrow_mut()
                            .insert(secret_chat.id().into(), secret_chat);
                    }
                }
            }
            Story(_)
            | StoryDeleted(_)
            | StoryPostSucceeded(_)
            | StoryPostFailed(_)
            | ChatActiveStories(_)
            | StoryListChatCount(_)
            | StoryStealthMode(_) => self.story_store().handle_update(update),
            Supergroup(data) => self.upsert_supergroup(data.supergroup),
            UnreadChatCount(data) => {
                let list = self.chat_list(data.chat_list);
                list.set_unread_chat_count(data.unread_count);
                list.set_unread_unmuted_chat_count(data.unread_unmuted_count);
            }
            UnreadMessageCount(data) => {
                let list = self.chat_list(data.chat_list);
                list.set_unread_message_count(data.unread_count);
                list.set_unread_unmuted_message_count(data.unread_unmuted_count);
            }
            User(data) => {
                self.upsert_user(data.user);
            }
            UserStatus(data) => {
                // The user may not be cached yet; a later `updateUser` carries the
                // status, so it is safe to skip here rather than panic.
                if let Some(user) = self.try_user(data.user_id) {
                    user.update_status(data.status);
                }
            }
            Call(_)
            | NewCallSignalingData(_)
            | ChatVideoChat(_)
            | GroupCall(_)
            | GroupCallParticipant(_)
            | GroupCallParticipants(_)
            | GroupCallVerificationState(_)
            | NewGroupCallMessage(_)
            | NewGroupCallPaidReaction(_)
            | GroupCallMessageSendFailed(_)
            | GroupCallMessagesDeleted(_)
            | GroupCallMessageLevels(_)
            | LiveStoryTopDonors(_) => self.call_manager().handle_update(update),
            DefaultReactionType(data) => {
                self.imp()
                    .default_reaction_type
                    .replace(Some(model::BoxedReactionType(data.reaction_type)));
            }
            OwnedStarCount(data) => {
                let star_count = data.star_amount.star_count;
                self.imp().star_amount.replace(data.star_amount);
                if self.imp().star_balance.replace(star_count) != star_count {
                    self.notify_star_balance();
                }
            }
            QuickReplyShortcut(data) => self.premium_state().apply_shortcut(data.shortcut),
            QuickReplyShortcutDeleted(data) => {
                self.premium_state().remove_shortcut(data.shortcut_id)
            }
            QuickReplyShortcuts(data) => self.premium_state().set_shortcut_order(data.shortcut_ids),
            QuickReplyShortcutMessages(data) => self
                .premium_state()
                .set_shortcut_messages(data.shortcut_id, data.messages),
            DefaultBackground(data) => {
                let imp = self.imp();
                imp.default_backgrounds.borrow_mut()[usize::from(data.for_dark_theme)] =
                    data.background;
                imp.default_background_serial
                    .set(imp.default_background_serial.get().wrapping_add(1));
                self.notify_default_background_serial();
            }
            MessageContentOpened(ref data) => {
                // Only a loaded message has anything to update.
                if let Some(chat) = self.try_chat(data.chat_id) {
                    chat.handle_update(update);
                }
            }
            // Chat state consumed by `Chat::handle_update`. `try_chat`: these
            // may concern a chat TDLib has not announced to this session.
            ChatActionBar(ref data) => self.route_chat_update(data.chat_id, update),
            ChatMessageSender(ref data) => self.route_chat_update(data.chat_id, update),
            ChatMessageAutoDeleteTime(ref data) => self.route_chat_update(data.chat_id, update),
            ChatBackground(ref data) => self.route_chat_update(data.chat_id, update),
            ChatTheme(ref data) => self.route_chat_update(data.chat_id, update),
            // Account state pushed by the server (`server_state.rs`).
            Option(data) => self.handle_option_update(data),
            ServiceNotification(data) => self.handle_service_notification(data),
            TermsOfService(data) => self.handle_terms_of_service(data),
            UnconfirmedSession(data) => self.handle_unconfirmed_session(data),
            SuggestedActions(data) => self.handle_suggested_actions(data),
            SpeechRecognitionTrial(data) => self.handle_speech_recognition_trial(data),
            EmojiChatThemes(data) => self.handle_emoji_chat_themes(data),
            ActiveEmojiReactions(data) => self.handle_active_emoji_reactions(data),

            // Everything below is received and deliberately dropped. The list
            // is explicit so that a TDLib upgrade adding updates fails to
            // compile here and forces a decision; move a variant up when a
            // model starts to consume it.

            // Handled before the session sees updates (`Client::handle_update`).
            AuthorizationState(_) | ConnectionState(_) | NotificationGroup(_) => {}
            // Message state without a model field yet.
            MessageSendAcknowledged(_)
            | MessageContainsUnreadPollVotes(_)
            | MessageFactCheck(_)
            | MessageSuggestedPostInfo(_)
            | MessageLiveLocationViewed(_)
            | VideoPublished(_)
            | PendingMessage(_)
            | ActiveLiveLocationMessages(_)
            | AnimatedEmojiMessageClicked(_)
            | WebAppMessageSent(_) => {}
            // Chat state without a model field yet.
            ChatAccentColors(_)
            | ChatAddedToList(_)
            | ChatRemovedFromList(_)
            | ChatBusinessBotManageBar(_)
            | ChatEmojiStatus(_)
            | ChatPendingJoinRequests(_)
            | ChatUnreadPollVoteCount(_)
            | ChatDefaultDisableNotification(_)
            | ChatHasProtectedContent(_)
            | ChatIsTranslatable(_)
            | ChatOnlineMemberCount(_)
            | ChatJoinResult(_)
            | ChatRevenueAmount(_)
            | DirectMessagesChatTopic(_)
            | TopicMessageCount(_)
            | Community(_) => {}
            // Notifications other than the grouped ones the application shows.
            Notification(_)
            | ActiveNotifications(_)
            | HavePendingNotifications(_)
            | SpeedLimitNotification(_) => {}
            // Account, login and server-driven prompts.
            NewOauthRequest(_)
            | ApplicationVerificationRequired(_)
            | ApplicationRecaptchaVerificationRequired(_)
            | UserPrivacySettingRules(_)
            | FreezeState(_)
            | AgeVerificationParameters(_)
            | ContactCloseBirthdays(_)
            | AutosaveSettings(_) => {}
            // Files generated by the application (none are).
            FileGenerationStart(_) | FileGenerationStop(_) => {}
            // Stickers, emoji, reactions and appearance: the pickers and
            // pages ask TDLib when they open.
            StickerSet(_)
            | InstalledStickerSets(_)
            | TrendingStickerSets(_)
            | RecentStickers(_)
            | FavoriteStickers(_)
            | SavedAnimations(_)
            | SavedNotificationSounds(_)
            | WebBrowserSettings(_)
            | LanguagePackStrings(_)
            | AvailableMessageEffects(_)
            | DefaultPaidReactionType(_)
            | SavedMessagesTags(_)
            | DiceEmojis(_)
            | StakeDiceState(_)
            | AnimationSearchParameters(_)
            | TextCompositionStyles(_) => {}
            // Bots, mini apps, gifts and revenue.
            AttachmentMenuBots(_)
            | TrustedMiniAppBots(_)
            | GiftAuctionState(_)
            | ActiveGiftAuctions(_)
            | OwnedGramCount(_)
            | StarRevenueStatus(_)
            | GramRevenueStatus(_) => {}
        }
    }
}
