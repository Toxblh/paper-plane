//! Demo mode: a small made-up Telegram account served from memory.
//!
//! Started with `PAPER_PLANE_DEMO=1`. No TDLib instance is created and nothing
//! touches the network; requests are answered by [`World`] through
//! `tdlib::mock`. It exists so the UI can be looked at and screenshotted with
//! every kind of message and every screen populated, which the test data
//! center cannot provide unattended.
//!
//! How a request is answered, in order:
//!
//! 1. a handler in one of the area modules (`extras`, `messages`, `profile`,
//!    `search`, `settings`, `stories`, `premium`, `stickers`);
//! 2. functions that only acknowledge (`= Ok` in the schema) answer `ok`,
//!    except the ones in [`REFUSED`];
//! 3. the read-side functions in [`EMPTY`] answer with the neutral value of
//!    their result class (an empty list);
//! 4. everything else answers error 404, the same thing callers already
//!    handle when TDLib refuses a request.
//!
//! Every reply and update is checked against the TL schema before it is sent
//! (see [`schema::validate`]), because the generated bindings abort on a
//! response they cannot deserialise.

mod emoji;
mod extras;
mod feed;
mod fixtures;
mod late;
mod messages;
mod premium;
mod profile;
mod roles;
mod schema;
mod search;
mod settings;
mod stickers;
mod stories;
mod storm;
mod walls;

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::PathBuf;

use gtk::glib;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use serde_json::json as j;
use tdlib::enums;
use tdlib::mock::Reply;
use tdlib::types;

const ME: i64 = 1;
const ALICE: i64 = 2;
const BORIS: i64 = 3;
const CHEN: i64 = 4;
const DARIA: i64 = 5;
const BOT: i64 = 6;
const EMMA: i64 = 7;
const FARID: i64 = 8;
const GRACE: i64 = 9;
/// Not a contact; sits in the block list.
const PROMO: i64 = 10;

const GROUP_SUPERGROUP: i64 = 100;
const CHANNEL_SUPERGROUP: i64 = 101;
const BASIC_GROUP: i64 = 200;
const GROUP_CHAT: i64 = -1_000_000_000_100;
const CHANNEL_CHAT: i64 = -1_000_000_000_101;
const BASIC_GROUP_CHAT: i64 = -200;

const FOLDER_HIKING: i32 = 2;
const FOLDER_PEOPLE: i32 = 3;
const FOLDER_WORK: i32 = 4;
const FOLDER_NEWS: i32 = 5;
const FOLDER_GROUPS: i32 = 6;
const FOLDER_BOTS: i32 = 7;

/// Server message ids are multiples of 2^20.
const ID_STEP: i64 = 1 << 20;
const NOW: i32 = 1_798_534_000;

/// Acknowledging these would leave the UI waiting for a state change the demo
/// never makes (or, for `loadChats`, never stop the paging loop).
const REFUSED: &[&str] = &[
    "loadChats",
    "logOut",
    "deleteAccount",
    "close",
    "destroy",
    "requestQrCodeAuthentication",
    "setAuthenticationPhoneNumber",
    "setAuthenticationEmailAddress",
    "checkAuthenticationCode",
    "checkAuthenticationEmailCode",
    "checkAuthenticationPassword",
    "recoverAuthenticationPassword",
    "requestAuthenticationPasswordRecovery",
    "resendAuthenticationCode",
    "resetAuthenticationEmailAddress",
    "registerUser",
    "loadGroupCallParticipants",
    "loadQuickReplyShortcuts",
    "loadQuickReplyShortcutMessages",
    "acceptCall",
    "sendCallSignalingData",
    "inviteVideoChatParticipants",
    "startScheduledVideoChat",
    "sendGift",
    "sellGift",
    "checkPhoneNumberCode",
    "checkLoginEmailAddressCode",
    "addChatFolderByInviteLink",
];

/// Read-side functions whose honest demo answer is "nothing there".
const EMPTY: &[&str] = &[
    "getSavedAnimations",
    "getArchivedStickerSets",
    "getCustomEmojiStickers",
    "getForumTopicDefaultIcons",
    "searchStickers",
    "searchStickerSets",
    "searchEmojis",
    "getRecentInlineBots",
    "getChatSponsoredMessages",
    "getChatFolderInviteLinks",
    "getSavedNotificationSounds",
    "getProxies",
    "getTemporaryPasswordState",
    "getBusinessChatLinks",
    "getDefaultEmojiStatuses",
    "getThemedEmojiStatuses",
    "getRecentEmojiStatuses",
    "getTimeZones",
    "getAvailableChatBoostSlots",
    "getForumTopics",
    "searchPublicPosts",
    "getInlineQueryResults",
    "getNewChatPrivacySettings",
    "getReadDatePrivacySettings",
    "importContacts",
    "getChatsForChatFolderInviteLink",
    "getQuickReplyShortcutMessages",
    "getStoryInteractions",
    "getGroupCallParticipants",
];

pub(crate) fn is_enabled() -> bool {
    std::env::var_os("PAPER_PLANE_DEMO").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Installs the in-memory backend. Call before the first client is created.
pub(crate) fn install() {
    let mut world = World::new();
    tdlib::mock::install(move |client_id, request| world.handle(client_id, request));
    log::info!("Demo mode: serving a made-up account, no network access");
}

fn json<T: Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("demo fixture must serialise")
}

/// A value of a generated TDLib type with every field at its neutral value.
///
/// The generated structs only derive `Default` when no field is an enum, which
/// rules out nearly everything a fixture needs. The neutral value is built
/// from the TL schema instead and read back through the type's own
/// deserialiser, so it is correct by construction for any schema version.
fn zero<T: DeserializeOwned>() -> T {
    let type_name = std::any::type_name::<T>().rsplit("::").next().unwrap_or_default();
    let mut constructor = type_name.to_owned();
    if let Some(first) = constructor.get_mut(..1) {
        first.make_ascii_lowercase();
    }
    serde_json::from_value(schema::neutral_object(&constructor, 0))
        .unwrap_or_else(|e| panic!("no neutral value for {type_name}: {e}"))
}

/// A TDLib object as JSON: the constructor's neutral fields overridden by
/// `patch`. The shorter way to write fixtures that are only ever sent, never
/// inspected; the schema check on the way out catches a mistyped field.
fn obj(constructor: &str, patch: Value) -> Value {
    schema::object(constructor, patch)
}

/// Reads a typed value out of fixture JSON, e.g. a message content.
fn typed<T: DeserializeOwned>(value: Value) -> T {
    let shown = value.get("@type").cloned().unwrap_or_default();
    serde_json::from_value(value).unwrap_or_else(|e| panic!("bad demo fixture {shown}: {e}"))
}

/// 64-bit integers travel as strings in TDLib's JSON.
fn int64(value: i64) -> Value {
    Value::String(value.to_string())
}

fn utf16_len(text: &str) -> i32 {
    text.encode_utf16().count() as i32
}

/// Text with entities given as `(substring, type)`; offsets are UTF-16 units
/// as in the Telegram API.
fn rich(text: &str, marks: &[(&str, enums::TextEntityType)]) -> types::FormattedText {
    let entities = marks
        .iter()
        .filter_map(|(needle, kind)| {
            let byte_offset = text.find(needle)?;
            Some(types::TextEntity {
                offset: utf16_len(&text[..byte_offset]),
                length: utf16_len(needle),
                r#type: kind.clone(),
            })
        })
        .collect();
    types::FormattedText {
        text: text.to_owned(),
        entities,
    }
}

fn plain(text: &str) -> types::FormattedText {
    rich(text, &[])
}

/// `formattedText` as JSON.
fn ftext(text: &str) -> Value {
    json(plain(text))
}

fn user_sender(user_id: i64) -> enums::MessageSender {
    enums::MessageSender::User(types::MessageSenderUser { user_id })
}

fn chat_sender(chat_id: i64) -> enums::MessageSender {
    enums::MessageSender::Chat(types::MessageSenderChat { chat_id })
}

fn reaction(emoji: &str, count: i32, chosen: bool) -> types::MessageReaction {
    types::MessageReaction {
        r#type: enums::ReactionType::Emoji(types::ReactionTypeEmoji {
            emoji: emoji.to_owned(),
        }),
        total_count: count,
        is_chosen: chosen,
        ..zero()
    }
}

/// An integer request parameter; 64-bit ones may arrive as strings.
fn int(request: &Value, key: &str) -> i64 {
    let value = &request[key];
    value
        .as_i64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
        .unwrap_or_default()
}

fn string<'a>(request: &'a Value, key: &str) -> &'a str {
    request[key].as_str().unwrap_or_default()
}

fn flag(request: &Value, key: &str) -> bool {
    request[key].as_bool().unwrap_or_default()
}

/// Case-insensitive "does any of these contain the query" for search handlers.
fn matches_query(query: &str, haystacks: &[&str]) -> bool {
    let query = query.trim().trim_start_matches('@').to_lowercase();
    query.is_empty() || haystacks.iter().any(|h| h.to_lowercase().contains(&query))
}

/// One page of `items`, for the functions that page with a numeric offset.
fn page<T: Clone>(items: &[T], offset: i64, limit: i64) -> Vec<T> {
    let limit = if limit <= 0 { items.len() } else { limit as usize };
    items.iter().skip(offset.max(0) as usize).take(limit).cloned().collect()
}

struct World {
    started: HashSet<i32>,
    users: BTreeMap<i64, types::User>,
    supergroups: BTreeMap<i64, types::Supergroup>,
    chats: BTreeMap<i64, types::Chat>,
    /// Ascending by id.
    messages: HashMap<i64, Vec<types::Message>>,
    /// Scheduled messages per chat, ascending by send date.
    scheduled: HashMap<i64, Vec<types::Message>>,
    /// Channel post id → the comments under it (in the linked group).
    comments: HashMap<i64, Vec<types::Message>>,
    files: HashMap<i32, types::File>,
    /// Stories by (poster chat, story id), as `story` objects.
    stories: BTreeMap<(i64, i32), Value>,
    blocked: Vec<i64>,
    own_bio: String,
    /// The installed set's stickers and the trending set's.
    stickers: Vec<types::Sticker>,
    trending_stickers: Vec<types::Sticker>,
    installed_sets: Vec<i64>,
    options: HashMap<String, enums::OptionValue>,
    saved_topics_sent: bool,
    active_stories_sent: bool,
    next_file_id: i32,
    next_message_id: i64,
    media_dir: PathBuf,
    /// What arrives late for a message of the late lab (`late.rs`), until it
    /// was sent.
    late: HashMap<(i64, i64), late::Late>,
    /// The client of the request being answered.
    client_id: i32,
    /// The large account of `PAPER_PLANE_DEMO_STORM` (`storm.rs`).
    storm: Option<storm::Storm>,
}

impl World {
    fn new() -> Self {
        let media_dir = glib::user_cache_dir().join("demo-media");
        if let Err(e) = std::fs::create_dir_all(&media_dir) {
            log::warn!("Demo mode: cannot create {}: {e}", media_dir.display());
        }
        let mut world = Self {
            started: HashSet::new(),
            users: BTreeMap::new(),
            supergroups: BTreeMap::new(),
            chats: BTreeMap::new(),
            messages: HashMap::new(),
            scheduled: HashMap::new(),
            comments: HashMap::new(),
            files: HashMap::new(),
            stories: BTreeMap::new(),
            blocked: vec![PROMO],
            own_bio: "Demo account. Nothing here is real.".into(),
            stickers: Vec::new(),
            trending_stickers: Vec::new(),
            installed_sets: vec![4001],
            options: HashMap::new(),
            saved_topics_sent: false,
            active_stories_sent: false,
            next_file_id: 1,
            next_message_id: 1000 * ID_STEP,
            media_dir,
            late: HashMap::new(),
            client_id: 0,
            storm: None,
        };
        world.populate();
        world.populate_stickers();
        world.populate_media_chat();
        world.populate_stories();
        world.populate_extras();
        world.populate_walls();
        world.populate_touch_lab();
        world.populate_late_lab();
        world.populate_emoji_lab();
        world.populate_feed();
        world.populate_roles();
        world.finish_fixtures();
        world.populate_storm();
        world
    }

    // ---- request handling -------------------------------------------------

    fn handle(&mut self, client_id: i32, request: &Value) -> Reply {
        let name = request["@type"].as_str().unwrap_or_default();
        self.client_id = client_id;
        let mut reply = self.answer(name, request);
        if self.started.insert(client_id) {
            reply.updates.insert(
                0,
                json(enums::Update::AuthorizationState(types::UpdateAuthorizationState {
                    authorization_state: enums::AuthorizationState::WaitTdlibParameters,
                })),
            );
        }
        checked(name, reply)
    }

    fn answer(&mut self, name: &str, request: &Value) -> Reply {
        if let Some(reply) = self
            .answer_core(name, request)
            .or_else(|| self.answer_extras(name, request))
            .or_else(|| self.answer_messages(name, request))
            .or_else(|| self.answer_profile(name, request))
            .or_else(|| self.answer_search(name, request))
            .or_else(|| self.answer_settings(name, request))
            .or_else(|| self.answer_stories(name, request))
            .or_else(|| self.answer_premium(name, request))
            .or_else(|| self.answer_stickers(name, request))
        {
            return reply;
        }
        match schema::return_class(name) {
            Some("Ok") if !REFUSED.contains(&name) => Reply::ok(),
            Some(class) if EMPTY.contains(&name) => Reply::new(schema::neutral_of_class(class)),
            _ => not_found(),
        }
    }

    fn answer_core(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        // The storm chats of a list arrive when the list is loaded.
        if matches!(name, "getChats" | "loadChats")
            && let Some(reply) = self.storm_load(name, request)
        {
            return Some(reply);
        }
        Some(match name {
            "setTdlibParameters" => {
                self.start_storm_live();
                Reply::ok().with_updates(self.initial_updates())
            }
            "getMe" => self.user_reply(ME),
            "getUser" => self.user_reply(int("user_id")),
            "getSupergroup" => match self.supergroups.get(&int("supergroup_id")) {
                Some(s) => Reply::new(json(enums::Supergroup::Supergroup(s.clone()))),
                None => not_found(),
            },
            "getBasicGroup" => match int("basic_group_id") {
                BASIC_GROUP => Reply::new(self.basic_group()),
                _ => not_found(),
            },
            "getChat" | "createPrivateChat" => {
                let id = if name == "getChat" { int("chat_id") } else { int("user_id") };
                match self.chats.get(&id) {
                    Some(chat) => Reply::new(json(enums::Chat::Chat(self.chat_with_last_message(chat)))),
                    None => not_found(),
                }
            }
            "getChats" => {
                let list = &request["chat_list"];
                let wanted = if list.is_null() {
                    enums::ChatList::Main
                } else {
                    serde_json::from_value(list.clone()).unwrap_or(enums::ChatList::Main)
                };
                let mut ids: Vec<_> = self
                    .chats
                    .values()
                    .filter_map(|c| Some((c.positions.iter().find(|p| p.list == wanted)?.order, c.id)))
                    .collect();
                ids.sort_by(|a, b| b.cmp(a));
                Reply::new(json(enums::Chats::Chats(types::Chats {
                    total_count: ids.len() as i32,
                    chat_ids: ids.into_iter().map(|(_, id)| id).collect(),
                })))
            }
            // TDLib answers 404 once every chat of the list has been loaded.
            "loadChats" => not_found(),
            "downloadFile" | "getFile" => match self.files.get(&(int("file_id") as i32)) {
                // A synchronous download answers only with a finished file, so a
                // file that exists on the "server" alone cannot be answered: the
                // caller keeps its placeholder instead of opening an empty path.
                Some(file) if name == "downloadFile" && !file.local.is_downloading_completed => not_found(),
                Some(file) => Reply::new(json(enums::File::File(file.clone()))),
                None => not_found(),
            },
            "parseMarkdown" | "getMarkdownText" => {
                let text = request["text"]["text"].as_str().unwrap_or_default();
                Reply::new(json(enums::FormattedText::FormattedText(plain(text))))
            }
            "getOption" => {
                let value = self
                    .options
                    .get(string(request, "name"))
                    .cloned()
                    .unwrap_or(enums::OptionValue::Empty);
                Reply::new(json(value))
            }
            "setOption" => {
                let name = string(request, "name").to_owned();
                let value: enums::OptionValue =
                    serde_json::from_value(request["value"].clone()).unwrap_or(enums::OptionValue::Empty);
                self.options.insert(name.clone(), value.clone());
                Reply::ok().with_updates(vec![json(enums::Update::Option(types::UpdateOption { name, value }))])
            }
            _ => return None,
        })
    }

    fn user_reply(&self, user_id: i64) -> Reply {
        match self.users.get(&user_id) {
            Some(user) => Reply::new(json(enums::User::User(user.clone()))),
            None => not_found(),
        }
    }

    fn message(&self, chat_id: i64, message_id: i64) -> Option<&types::Message> {
        self.messages
            .get(&chat_id)?
            .iter()
            .find(|m| m.id == message_id)
            .or_else(|| self.scheduled.get(&chat_id)?.iter().find(|m| m.id == message_id))
            .or_else(|| {
                self.comments
                    .values()
                    .flatten()
                    .find(|m| m.chat_id == chat_id && m.id == message_id)
            })
    }

    fn message_mut(&mut self, chat_id: i64, message_id: i64) -> Option<&mut types::Message> {
        self.messages.get_mut(&chat_id)?.iter_mut().find(|m| m.id == message_id)
    }

    fn chat_with_last_message(&self, chat: &types::Chat) -> types::Chat {
        let mut chat = chat.clone();
        chat.last_message = self.messages.get(&chat.id).and_then(|list| list.last().cloned());
        chat
    }

    /// `updateChatLastMessage` for the current state of a chat.
    fn last_message_update(&self, chat_id: i64) -> Value {
        json(enums::Update::ChatLastMessage(types::UpdateChatLastMessage {
            chat_id,
            last_message: self.messages.get(&chat_id).and_then(|list| list.last().cloned()),
            positions: self.chats.get(&chat_id).map(|c| c.positions.clone()).unwrap_or_default(),
        }))
    }

    /// `getChatHistory`: newest first, starting strictly below `from_message_id`
    /// (0 means the newest). A negative offset shifts the window towards newer
    /// messages, so -1 is what includes `from_message_id` itself, as in TDLib.
    fn history(&self, chat_id: i64, from_message_id: i64, offset: i64, limit: i64) -> Vec<types::Message> {
        match self.messages.get(&chat_id) {
            Some(list) => window(list.iter().rev(), from_message_id, offset, limit),
            None => Vec::new(),
        }
    }

    /// What TDLib sends when a session becomes ready, in dependency order:
    /// users and groups before the chats that refer to them.
    fn initial_updates(&self) -> Vec<Value> {
        let option = |name: &str, value: enums::OptionValue| {
            json(enums::Update::Option(types::UpdateOption {
                name: name.into(),
                value,
            }))
        };
        let mut updates = vec![option(
            "my_id",
            enums::OptionValue::Integer(types::OptionValueInteger { value: ME }),
        )];
        updates.extend(self.options.iter().map(|(name, value)| option(name, value.clone())));
        updates.extend(extras::connection_updates());
        // The storm's users, groups and chats come with their list (`storm.rs`).
        let storm = |id: i64| self.storm.as_ref().is_some_and(|storm| storm.contains(id));
        updates.extend(
            self.users
                .values()
                .filter(|user| !storm(user.id))
                .map(|user| json(enums::Update::User(types::UpdateUser { user: user.clone() }))),
        );
        updates.extend(self.supergroups.values().filter(|s| !storm(-1_000_000_000_000 - s.id)).map(|supergroup| {
            json(enums::Update::Supergroup(types::UpdateSupergroup {
                supergroup: supergroup.clone(),
            }))
        }));
        updates.push(obj("updateBasicGroup", j!({ "basic_group": self.basic_group() })));
        updates.push(self.chat_folders_update());
        updates.extend(self.unread_chat_count_updates());
        updates.extend(self.settings_updates());
        updates.extend(self.extras_updates());
        for chat in self.chats.values().filter(|chat| !storm(chat.id)) {
            // As TDLib does: the chat arrives bare, its place in the list follows.
            let mut bare = chat.clone();
            let positions = std::mem::take(&mut bare.positions);
            updates.push(json(enums::Update::NewChat(types::UpdateNewChat { chat: bare })));
            updates.push(json(enums::Update::ChatLastMessage(types::UpdateChatLastMessage {
                chat_id: chat.id,
                last_message: self.messages.get(&chat.id).and_then(|list| list.last().cloned()),
                positions,
            })));
        }
        updates.extend(self.active_stories_updates());
        updates.push(json(enums::Update::AuthorizationState(types::UpdateAuthorizationState {
            authorization_state: enums::AuthorizationState::Ready,
        })));
        updates
    }
}

/// The window `getChatHistory` and its relatives cut out of a newest-first
/// sequence.
fn window<'a>(
    newest_first: impl Iterator<Item = &'a types::Message>,
    from_message_id: i64,
    offset: i64,
    limit: i64,
) -> Vec<types::Message> {
    let newest_first: Vec<&types::Message> = newest_first.collect();
    let start = if from_message_id == 0 {
        0
    } else {
        newest_first
            .iter()
            .position(|m| m.id < from_message_id)
            .unwrap_or(newest_first.len())
    };
    let start = (start as i64 + offset).max(0) as usize;
    newest_first
        .into_iter()
        .skip(start)
        .take(limit.max(0) as usize)
        .cloned()
        .collect()
}

fn messages_reply(messages: Vec<types::Message>) -> Reply {
    Reply::new(json(enums::Messages::Messages(types::Messages {
        total_count: messages.len() as i32,
        messages: messages.into_iter().map(Some).collect(),
    })))
}

fn not_found() -> Reply {
    Reply::error(404, "Not available in demo mode")
}

/// Replaces whatever does not fit the schema: a bad response becomes an error
/// the caller can show, a bad update is dropped. Both are logged, because
/// either is a bug in a fixture.
fn checked(name: &str, mut reply: Reply) -> Reply {
    if reply.response["@type"] != "error"
        && let Some(class) = schema::return_class(name)
        && let Err(e) = schema::validate(&reply.response, class)
    {
        log::error!("Demo mode: bad reply to {name}: {e}");
        reply.response = Reply::error(500, "Demo fixture does not match the schema").response;
    }
    reply.updates.retain(|update| match schema::validate(update, "Update") {
        Ok(()) => true,
        Err(e) => {
            log::error!("Demo mode: dropped a bad update after {name}: {e}");
            false
        }
    });
    reply
}

#[cfg(test)]
mod tests;
