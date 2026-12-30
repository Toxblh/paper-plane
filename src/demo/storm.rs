//! A large account and its start-up, for measuring the chat list.
//!
//! `PAPER_PLANE_DEMO_STORM=600` adds that many chats to the demo account,
//! spread over the main list, the archive and the six folders (most chats
//! sit in two or three lists). Unlike the other fixtures they are not sent
//! at start-up: they arrive the way TDLib delivers a real account, as the
//! answer to `getChats` / `loadChats` of a list, thirty at a time, each chat
//! with several `updateChatLastMessage` and `updateChatPosition` in a row and
//! the updates of the chats of one batch interleaved. A chat gets a
//! provisional place first and moves to its final one a few updates later,
//! and a position is only sent for a list that has been loaded that far,
//! which is what makes the same chat show up in the folder lists later.
//!
//! `PAPER_PLANE_DEMO_STORM_LIVE=delay_s:count:interval_ms` then plays an
//! account in use: after the delay, `count` times a new message in one of
//! the storm chats (which moves it to the top of each of its lists), one
//! every `interval_ms`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use super::*;

const FIRST_USER: i64 = 200_000;
const FIRST_SUPERGROUP: i64 = 300_000;
/// Orders of the storm chats go down from here in steps of [`ORDER_STEP`].
const TOP_ORDER: i64 = 10_000_000;
const ORDER_STEP: i64 = 100;
/// Distinct avatar pictures; every chat that has one gets its own file id,
/// as on a real account, so each is decoded for itself.
const AVATAR_PICTURES: usize = 24;

const FIRST_NAMES: &[&str] = &[
    "Анна", "Mikhail", "Олег", "Sofia", "Tariq", "Юлия", "Pedro", "Наташа", "Liam", "Вера", "Kenji", "Игорь",
    "Marta", "Денис", "Aisha", "Павел",
];
const LAST_NAMES: &[&str] = &[
    "Кузнецова", "Berg", "Смирнов", "Rossi", "Haddad", "Орлова", "Alves", "Белова", "Murphy", "Sato", "Попов",
    "Nowak", "Лебедев",
];
const GROUP_NAMES: &[&str] = &[
    "Дом и двор", "Rust Moscow", "Велопоход", "Family", "Отдел продаж", "Book club", "Соседи 12-й этаж",
    "Linux phones", "Родительский чат 3Б", "Climbing gym",
];
const CHANNEL_NAMES: &[&str] = &[
    "Новости города", "Tech Digest", "Погода сегодня", "Kernel Weekly", "Рецепты", "Space News 🚀", "Афиша",
];
const TEXTS: &[&str] = &[
    "Ок, договорились",
    "See you tomorrow at nine",
    "Привет! Ты уже видел, что они выкатили? Я посмотрел — там всё переделано…",
    "Спасибо 🙏",
    "ahah 😂😂 yes",
    "Встреча переносится на четверг — в 15:00, переговорка на втором этаже",
    "The build is green again, I merged the fix and tagged the release. Next step is the changelog, \
     then we can announce it in the channel and close the milestone for good.",
    "Фото",
    "Да",
    "Можешь прислать адрес? Навигатор ведёт куда-то не туда, а я уже рядом, кажется",
    "🔥🔥🔥",
    "Завтра обещают дождь ☔️, возьми зонт",
    "https://example.org/a/very/long/link/that/goes/on/and/on?with=parameters&and=more",
    "Напоминаю: до пятницы нужно сдать отчёт, проверить список и ответить на письмо. Если что-то не \
     успеваете — напишите заранее, перенесём. И ещё: в понедельник офис закрыт, работаем из дома.",
    "ok",
    "«Кавычки» и тире — без эмодзи",
];

/// What the storm keeps besides the chats, which live in the world.
#[derive(Default)]
pub(super) struct Storm {
    /// The storm chats of each list, first in the list first.
    by_list: HashMap<i32, Vec<i64>>,
    /// How many chats of each list have been loaded.
    loaded: HashMap<i32, usize>,
    /// Chats whose `updateNewChat` has been sent, and when. Shared with the
    /// thread of the live updates, which must not name a chat before that.
    announced: Arc<Mutex<HashMap<i64, Instant>>>,
    /// The earlier of the two messages of a chat, shown first.
    first_message: HashMap<i64, types::Message>,
    /// Decides how the updates of a batch are interleaved.
    random: u64,
}

fn list_key(list: &enums::ChatList) -> i32 {
    match list {
        enums::ChatList::Main => 0,
        enums::ChatList::Archive => 1,
        enums::ChatList::Folder(folder) => 10 + folder.chat_folder_id,
    }
}

fn requested_chats() -> usize {
    std::env::var("PAPER_PLANE_DEMO_STORM")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

/// `delay_s:count:interval_ms` of `PAPER_PLANE_DEMO_STORM_LIVE`.
fn live_plan() -> Option<(u64, usize, u64)> {
    let value = std::env::var("PAPER_PLANE_DEMO_STORM_LIVE").ok()?;
    let mut parts = value.split(':').map(str::parse::<u64>);
    Some((parts.next()?.ok()?, parts.next()?.ok()? as usize, parts.next()?.ok()?))
}

impl Storm {
    pub(super) fn contains(&self, chat_id: i64) -> bool {
        self.first_message.contains_key(&chat_id)
    }

    fn next_random(&mut self, below: usize) -> usize {
        // Fixed seed: every run replays the same storm.
        self.random = self
            .random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.random >> 33) as usize) % below.max(1)
    }
}

impl World {
    pub(super) fn populate_storm(&mut self) {
        let count = requested_chats();
        if count == 0 {
            return;
        }
        let folder = |chat_folder_id| enums::ChatList::Folder(types::ChatListFolder { chat_folder_id });
        let mut storm = Storm::default();

        // The small account stays on top, as the chats of a real one that
        // TDLib has at once; the storm is loaded below it.
        for chat in self.chats.values_mut() {
            for position in &mut chat.positions {
                position.order += 2 * TOP_ORDER;
            }
        }

        let pictures: Vec<std::path::PathBuf> = (0..AVATAR_PICTURES)
            .map(|n| {
                let shade = |k: usize| ((n * 37 + k * 71) % 200 + 40) as u8;
                let file = self.image_file(
                    &format!("avatar-storm-{n}"),
                    160,
                    160,
                    [shade(0), shade(1), shade(2)],
                    [shade(3), shade(4), shade(5)],
                );
                file.local.path.into()
            })
            .collect();

        for i in 0..count {
            let kind = i % 10;
            let (chat_id, chat_type, title, mut lists) = match kind {
                6 | 7 => {
                    let id = FIRST_SUPERGROUP + i as i64;
                    self.storm_supergroup(id, false);
                    let title = format!("{} {}", GROUP_NAMES[i % GROUP_NAMES.len()], i / GROUP_NAMES.len() + 1);
                    (-1_000_000_000_000 - id, supergroup_type(id, false), title, vec![folder(FOLDER_GROUPS)])
                }
                8 => {
                    let id = FIRST_SUPERGROUP + i as i64;
                    self.storm_supergroup(id, true);
                    let title = format!("{} {}", CHANNEL_NAMES[i % CHANNEL_NAMES.len()], i / CHANNEL_NAMES.len() + 1);
                    (-1_000_000_000_000 - id, supergroup_type(id, true), title, vec![folder(FOLDER_NEWS)])
                }
                _ => {
                    let id = FIRST_USER + i as i64;
                    let first = FIRST_NAMES[i % FIRST_NAMES.len()];
                    let last = LAST_NAMES[(i / 3) % LAST_NAMES.len()];
                    self.add_user(id, first, last, "", i % 8 == 0);
                    let list = if kind == 9 { FOLDER_BOTS } else { FOLDER_PEOPLE };
                    let private = enums::ChatType::Private(types::ChatTypePrivate { user_id: id });
                    (id, private, format!("{first} {last}"), vec![folder(list)])
                }
            };
            if i % 4 == 0 {
                lists.push(folder(FOLDER_WORK));
            }
            if i % 7 == 0 {
                lists.push(folder(FOLDER_HIKING));
            }
            lists.insert(0, if i % 12 == 11 { enums::ChatList::Archive } else { enums::ChatList::Main });

            let order = TOP_ORDER - i as i64 * ORDER_STEP;
            self.add_chat(chat_id, &title, chat_type, order, false);

            let photo = (i % 5 < 3).then(|| {
                let small = self.local_file(&pictures[i % AVATAR_PICTURES]);
                types::ChatPhotoInfo {
                    big: small.clone(),
                    small,
                    ..zero()
                }
            });
            if let (Some(photo), Some(user)) = (&photo, self.users.get_mut(&chat_id)) {
                user.profile_photo = Some(types::ProfilePhoto {
                    id: 9000 + chat_id,
                    small: photo.small.clone(),
                    big: photo.big.clone(),
                    ..zero()
                });
            }

            let sender = match kind {
                6 | 7 => user_sender(if i % 3 == 0 { ME } else { ALICE + (i % 4) as i64 }),
                8 => chat_sender(chat_id),
                _ => user_sender(if i % 3 == 0 { ME } else { chat_id }),
            };
            let text = |n: usize| {
                enums::MessageContent::MessageText(types::MessageText {
                    text: plain(TEXTS[n % TEXTS.len()]),
                    ..zero()
                })
            };
            let minutes_ago = 3 + i as i32 * 7;
            let first = self.post(chat_id, sender.clone(), minutes_ago + 40, text(i * 5 + 3)).clone();
            let last_id = self.post(chat_id, sender, minutes_ago, text(i)).id;
            storm.first_message.insert(chat_id, first);

            let chat = self.chats.get_mut(&chat_id).unwrap();
            chat.photo = photo;
            chat.positions = lists
                .iter()
                .map(|list| types::ChatPosition {
                    list: list.clone(),
                    order,
                    is_pinned: false,
                    source: None,
                })
                .collect();
            chat.chat_lists = lists.clone();
            if i % 5 == 0 {
                chat.unread_count = (i % 17) as i32 + 1;
            } else {
                chat.last_read_inbox_message_id = last_id;
            }
            chat.last_read_outbox_message_id = last_id;
            if i % 9 == 0 {
                chat.notification_settings.use_default_mute_for = false;
                chat.notification_settings.mute_for = i32::MAX;
            }
            // Ascending `i` is descending order: each list is filled in order.
            for list in &lists {
                storm.by_list.entry(list_key(list)).or_default().push(chat_id);
            }
        }
        self.storm = Some(storm);
    }

    fn storm_supergroup(&mut self, id: i64, is_channel: bool) {
        self.supergroups.insert(
            id,
            types::Supergroup {
                id,
                date: NOW - 86400 * 200,
                status: enums::ChatMemberStatus::Member(zero()),
                member_count: 30 + (id % 900) as i32,
                is_channel,
                ..zero()
            },
        );
    }

    /// `getChats` and `loadChats` of a list that has storm chats left: the
    /// next `limit` of them arrive as updates. `None` once the list is
    /// complete (or without a storm), which leaves the answer to the demo's
    /// usual one.
    pub(super) fn storm_load(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let list = &request["chat_list"];
        let wanted = if list.is_null() {
            enums::ChatList::Main
        } else {
            serde_json::from_value(list.clone()).unwrap_or(enums::ChatList::Main)
        };
        let key = list_key(&wanted);
        let limit = int(request, "limit").max(1) as usize;

        let mut storm = self.storm.take()?;
        let from = storm.loaded.get(&key).copied().unwrap_or(0);
        let batch: Vec<i64> = storm
            .by_list
            .get(&key)
            .map(|ids| ids.iter().skip(from).take(limit).copied().collect())
            .unwrap_or_default();
        if batch.is_empty() {
            self.storm = Some(storm);
            return None;
        }
        storm.loaded.insert(key, from + batch.len());

        // The updates of each chat in their order, those of different chats
        // mixed.
        let mut pending: Vec<std::collections::VecDeque<Value>> = batch
            .iter()
            .map(|chat_id| self.storm_chat_updates(&mut storm, *chat_id, &wanted).into())
            .collect();
        let mut updates = Vec::new();
        while !pending.is_empty() {
            // Mostly the chats at the front, as TDLib works through a batch.
            let pick = storm.next_random(pending.len().min(4));
            if let Some(update) = pending[pick].pop_front() {
                updates.push(update);
            }
            if pending[pick].is_empty() {
                pending.remove(pick);
            }
        }

        let response = if name == "getChats" {
            let mut ids: Vec<(i64, i64)> = self
                .chats
                .values()
                .filter(|chat| self.storm_visible(&storm, chat.id, &wanted))
                .filter_map(|c| Some((c.positions.iter().find(|p| p.list == wanted)?.order, c.id)))
                .collect();
            ids.sort_by(|a, b| b.cmp(a));
            json(enums::Chats::Chats(types::Chats {
                total_count: ids.len() as i32,
                chat_ids: ids.into_iter().map(|(_, id)| id).collect(),
            }))
        } else {
            Reply::ok().response
        };
        self.storm = Some(storm);
        Some(Reply::new(response).with_updates(updates))
    }

    /// Whether `chat_id` has a known place in `list`: any chat of the small
    /// demo account, a storm chat once the list was loaded down to it.
    fn storm_visible(&self, storm: &Storm, chat_id: i64, list: &enums::ChatList) -> bool {
        if !storm.contains(chat_id) {
            return true;
        }
        let key = list_key(list);
        let loaded = storm.loaded.get(&key).copied().unwrap_or(0);
        storm
            .by_list
            .get(&key)
            .is_some_and(|ids| ids.iter().take(loaded).any(|id| *id == chat_id))
    }

    fn storm_positions(&self, storm: &Storm, chat_id: i64, order_shift: i64) -> Vec<types::ChatPosition> {
        self.chats[&chat_id]
            .positions
            .iter()
            .filter(|position| self.storm_visible(storm, chat_id, &position.list))
            .map(|position| types::ChatPosition {
                order: position.order + order_shift,
                ..position.clone()
            })
            .collect()
    }

    /// What TDLib sends for one chat of a batch of `list`.
    fn storm_chat_updates(&self, storm: &mut Storm, chat_id: i64, list: &enums::ChatList) -> Vec<Value> {
        let chat = &self.chats[&chat_id];
        let last_message = |message: Option<types::Message>, positions| {
            json(enums::Update::ChatLastMessage(types::UpdateChatLastMessage {
                chat_id,
                last_message: message,
                positions,
            }))
        };
        let position = |order_shift: i64| {
            let position = chat.positions.iter().find(|position| position.list == *list).unwrap();
            json(enums::Update::ChatPosition(types::UpdateChatPosition {
                chat_id,
                position: types::ChatPosition {
                    order: position.order + order_shift,
                    ..position.clone()
                },
            }))
        };
        let newest = self.messages.get(&chat_id).and_then(|list| list.last().cloned());

        let mut updates = Vec::new();
        if storm.announced.lock().unwrap().insert(chat_id, Instant::now()).is_none() {
            match &chat.r#type {
                enums::ChatType::Private(private) => {
                    if let Some(user) = self.users.get(&private.user_id) {
                        updates.push(json(enums::Update::User(types::UpdateUser { user: user.clone() })));
                    }
                }
                enums::ChatType::Supergroup(supergroup) => {
                    if let Some(supergroup) = self.supergroups.get(&supergroup.supergroup_id) {
                        updates.push(json(enums::Update::Supergroup(types::UpdateSupergroup {
                            supergroup: supergroup.clone(),
                        })));
                    }
                }
                _ => {}
            }
            let mut bare = chat.clone();
            bare.positions.clear();
            updates.push(json(enums::Update::NewChat(types::UpdateNewChat { chat: bare })));

            // A provisional place by the older message, up to a dozen rows
            // below the final one, then one step up, then the final place.
            let below = -((storm.next_random(12) as i64 + 1) * ORDER_STEP + 1);
            updates.push(last_message(
                storm.first_message.get(&chat_id).cloned(),
                self.storm_positions(storm, chat_id, below),
            ));
            updates.push(position(below + ORDER_STEP));
            updates.push(last_message(newest, self.storm_positions(storm, chat_id, 0)));
            updates.push(position(0));
        } else {
            // Known from another list: it only gets its place in this one.
            updates.push(last_message(newest, self.storm_positions(storm, chat_id, 0)));
            updates.push(position(0));
        }
        updates
    }

    /// Starts the thread of `PAPER_PLANE_DEMO_STORM_LIVE`, once the client is
    /// known.
    pub(super) fn start_storm_live(&mut self) {
        let Some((delay_s, count, interval_ms)) = live_plan() else {
            return;
        };
        let Some(storm) = self.storm.as_ref() else {
            return;
        };
        let mut chats: Vec<i64> = storm.by_list.get(&0).cloned().unwrap_or_default();
        // The top of the list, where new messages are seen. A chat that has
        // not been loaded by then is left out when its turn comes.
        chats.truncate(60);
        if chats.is_empty() {
            return;
        }
        let mut random = 0x9E37_79B9_7F4A_7C15u64;
        let updates: Vec<Value> = (0..count)
            .map(|n| {
                random = random.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let chat_id = chats[(random >> 33) as usize % chats.len()];
                let chat = &self.chats[&chat_id];
                let id = self.next_message_id + n as i64 * ID_STEP;
                let sender = match &chat.r#type {
                    enums::ChatType::Private(_) => user_sender(chat_id),
                    _ if chat_id % 3 == 0 => chat_sender(chat_id),
                    _ => user_sender(ALICE + (n % 4) as i64),
                };
                let message = types::Message {
                    id,
                    sender_id: sender,
                    chat_id,
                    can_be_saved: true,
                    date: NOW + n as i32,
                    content: enums::MessageContent::MessageText(types::MessageText {
                        text: plain(TEXTS[(n * 7 + 1) % TEXTS.len()]),
                        ..zero()
                    }),
                    ..zero()
                };
                let positions = chat
                    .positions
                    .iter()
                    .map(|position| types::ChatPosition {
                        order: 3 * TOP_ORDER + (n as i64 + 1) * ORDER_STEP,
                        ..position.clone()
                    })
                    .collect();
                json(enums::Update::ChatLastMessage(types::UpdateChatLastMessage {
                    chat_id,
                    last_message: Some(message),
                    positions,
                }))
            })
            .collect();
        self.next_message_id += count as i64 * ID_STEP;

        let client_id = self.client_id;
        let announced = storm.announced.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(delay_s));
            for update in updates {
                // An update about a chat the application has not been told of
                // is one TDLib never sends. The margin lets the `updateNewChat`
                // that was just queued arrive first.
                let settled = update["chat_id"].as_i64().is_some_and(|chat_id| {
                    announced
                        .lock()
                        .unwrap()
                        .get(&chat_id)
                        .is_some_and(|at| at.elapsed() > Duration::from_secs(1))
                });
                if settled {
                    tdlib::mock::push_update(client_id, update);
                }
                std::thread::sleep(Duration::from_millis(interval_ms));
            }
        });
    }
}

fn supergroup_type(supergroup_id: i64, is_channel: bool) -> enums::ChatType {
    enums::ChatType::Supergroup(types::ChatTypeSupergroup {
        supergroup_id,
        is_channel,
    })
}
