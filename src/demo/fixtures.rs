//! The made-up account: users, chats and the messages in them.

use tdlib::enums;
use tdlib::types;

use super::*;

impl World {
    // ---- fixture construction -------------------------------------------

    pub(super) fn add_user(&mut self, id: i64, first: &str, last: &str, username: &str, online: bool) {
        let status = if online {
            enums::UserStatus::Online(types::UserStatusOnline { expires: NOW + 300 })
        } else {
            enums::UserStatus::Offline(types::UserStatusOffline {
                was_online: NOW - 5400,
            })
        };
        self.users.insert(
            id,
            types::User {
                id,
                first_name: first.to_owned(),
                last_name: last.to_owned(),
                usernames: (!username.is_empty()).then(|| types::Usernames {
                    active_usernames: vec![username.to_owned()],
                    editable_username: username.to_owned(),
                    ..zero()
                }),
                phone_number: if id == BOT { String::new() } else { format!("7999000{id:04}") },
                status,
                accent_color_id: (id % 7) as i32,
                is_contact: id != ME && id != BOT && id != PROMO,
                is_mutual_contact: id != ME && id != BOT && id != PROMO,
                have_access: true,
                r#type: if id == BOT {
                    enums::UserType::Bot(zero())
                } else {
                    enums::UserType::Regular
                },
                ..zero()
            },
        );
    }

    pub(super) fn add_chat(&mut self, id: i64, title: &str, kind: enums::ChatType, order: i64, pinned: bool) {
        let all = enums::ChatList::Main;
        self.chats.insert(
            id,
            types::Chat {
                id,
                title: title.to_owned(),
                r#type: kind,
                accent_color_id: (id.unsigned_abs() % 7) as i32,
                permissions: types::ChatPermissions {
                    can_send_basic_messages: true,
                    can_send_audios: true,
                    can_send_documents: true,
                    can_send_photos: true,
                    can_send_videos: true,
                    can_send_video_notes: true,
                    can_send_voice_notes: true,
                    can_send_polls: true,
                    can_send_other_messages: true,
                    can_add_link_previews: true,
                    ..zero()
                },
                positions: vec![types::ChatPosition {
                    list: all.clone(),
                    order,
                    is_pinned: pinned,
                    source: None,
                }],
                chat_lists: vec![all],
                can_be_deleted_only_for_self: true,
                notification_settings: types::ChatNotificationSettings {
                    use_default_mute_for: true,
                    use_default_sound: true,
                    use_default_show_preview: true,
                    ..zero()
                },
                available_reactions: enums::ChatAvailableReactions::All(
                    types::ChatAvailableReactionsAll { max_reaction_count: 11 },
                ),
                ..zero()
            },
        );
        self.messages.insert(id, Vec::new());
    }

    /// A solid two-colour gradient PNG standing in for a photo.
    pub(super) fn image_file(&mut self, name: &str, width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> types::File {
        let path = self.media_dir.join(format!("{name}.png"));
        // An empty file is a leftover of an interrupted earlier write.
        if std::fs::metadata(&path).map_or(true, |m| m.len() == 0) {
            let buffer = image::RgbImage::from_fn(width, height, |x, y| {
                let t = (x + y) as f32 / (width + height) as f32;
                let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
                image::Rgb([mix(from[0], to[0]), mix(from[1], to[1]), mix(from[2], to[2])])
            });
            // Write under another name and rename: a start killed half-way
            // must not leave a truncated PNG that every later run keeps.
            let partial = self.media_dir.join(format!("{name}.partial.png"));
            let written = buffer
                .save(&partial)
                .map_err(|e| e.to_string())
                .and_then(|()| std::fs::rename(&partial, &path).map_err(|e| e.to_string()));
            if let Err(e) = written {
                log::warn!("Demo mode: cannot write {}: {e}", path.display());
            }
        }
        self.local_file(&path)
    }

    pub(super) fn local_file(&mut self, path: &std::path::Path) -> types::File {
        let size = std::fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let id = self.next_file_id;
        self.next_file_id += 1;
        let file = types::File {
            id,
            size,
            expected_size: size,
            local: types::LocalFile {
                path: path.to_string_lossy().into_owned(),
                can_be_downloaded: true,
                can_be_deleted: true,
                is_downloading_completed: true,
                downloaded_prefix_size: size,
                downloaded_size: size,
                ..zero()
            },
            remote: types::RemoteFile {
                id: format!("demo-{id}"),
                unique_id: format!("demo-u-{id}"),
                is_uploading_completed: true,
                uploaded_size: size,
                ..zero()
            },
        };
        self.files.insert(id, file.clone());
        file
    }

    pub(super) fn photo(&mut self, name: &str, width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> types::Photo {
        let file = self.image_file(name, width, height, from, to);
        types::Photo {
            sizes: vec![types::PhotoSize {
                r#type: "x".into(),
                photo: file,
                width: width as i32,
                height: height as i32,
                ..zero()
            }],
            ..zero()
        }
    }

    /// Appends a message; `minutes_ago` sets its date relative to the fixture clock.
    pub(super) fn post(
        &mut self,
        chat_id: i64,
        sender: enums::MessageSender,
        minutes_ago: i32,
        content: enums::MessageContent,
    ) -> &mut types::Message {
        let id = self.next_message_id;
        self.next_message_id += ID_STEP;
        let is_outgoing = matches!(&sender, enums::MessageSender::User(u) if u.user_id == ME);
        let is_channel_post = chat_id == CHANNEL_CHAT;
        let list = self.messages.entry(chat_id).or_default();
        list.push(types::Message {
            id,
            sender_id: sender,
            chat_id,
            is_outgoing,
            is_channel_post,
            can_be_saved: true,
            date: NOW - minutes_ago * 60,
            content,
            ..zero()
        });
        list.last_mut().unwrap()
    }

    pub(super) fn text(&mut self, chat_id: i64, sender: i64, minutes_ago: i32, text: &str) -> &mut types::Message {
        self.post(
            chat_id,
            user_sender(sender),
            minutes_ago,
            enums::MessageContent::MessageText(types::MessageText {
                text: plain(text),
                ..zero()
            }),
        )
    }

    pub(super) fn populate(&mut self) {
        use enums::MessageContent as C;
        use enums::TextEntityType as E;

        self.add_user(ME, "Anton", "Demo", "demo_me", true);
        self.add_user(ALICE, "Alice", "Freeman", "alice", true);
        self.add_user(BORIS, "Boris", "Ivanov", "boris", false);
        self.add_user(CHEN, "Chen", "Wei", "", false);
        self.add_user(DARIA, "Daria", "Sokolova", "daria", true);
        self.add_user(BOT, "Weather Bot", "", "demo_weather_bot", false);
        self.add_user(EMMA, "Emma", "Larsen", "emma_l", false);
        self.add_user(FARID, "Farid", "Karimov", "", true);
        self.add_user(GRACE, "Grace", "Okafor", "grace_o", false);
        self.add_user(PROMO, "Promo", "Offers", "promo_offers", false);

        for (id, channel, members) in [(GROUP_SUPERGROUP, false, 42), (CHANNEL_SUPERGROUP, true, 12840)] {
            self.supergroups.insert(
                id,
                types::Supergroup {
                    id,
                    date: NOW - 86400 * 300,
                    status: enums::ChatMemberStatus::Member(zero()),
                    member_count: members,
                    is_channel: channel,
                    usernames: Some(types::Usernames {
                        active_usernames: vec![if channel { "demo_news" } else { "demo_group" }.to_owned()],
                        ..zero()
                    }),
                    ..zero()
                },
            );
        }

        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });
        let supergroup = |supergroup_id, is_channel| {
            enums::ChatType::Supergroup(types::ChatTypeSupergroup {
                supergroup_id,
                is_channel,
            })
        };
        // Orders only need to be distinct and descending in list order.
        self.add_chat(ALICE, "Alice Freeman", private(ALICE), 9_000, true);
        self.add_chat(GROUP_CHAT, "Weekend Hikers", supergroup(GROUP_SUPERGROUP, false), 8_000, false);
        self.add_chat(CHANNEL_CHAT, "Demo News", supergroup(CHANNEL_SUPERGROUP, true), 7_000, false);
        self.add_chat(BORIS, "Boris Ivanov", private(BORIS), 6_000, false);
        self.add_chat(BOT, "Weather Bot", private(BOT), 5_000, false);
        self.add_chat(ME, "Saved Messages", private(ME), 4_000, false);
        self.add_chat(CHEN, "Chen Wei", private(CHEN), 3_000, false);

        // --- Alice: the everyday conversation, runs of both sides ----------
        self.text(ALICE, ALICE, 60 * 26, "Hey! Are you coming on Saturday?");
        self.text(ALICE, ALICE, 60 * 26, "We meet at nine at the station");
        self.text(ALICE, ME, 60 * 25, "Yes");
        let first = self.text(ALICE, ME, 60 * 25, "I'll bring the map and a thermos. Do we need anything else for the route, or is the usual kit enough for a day trip like this one?").id;
        let m = self.post(
            ALICE,
            user_sender(ALICE),
            200,
            C::MessageText(types::MessageText {
                text: rich(
                    "Usual kit is fine. Check the forecast though, last time it was raining the whole way back.",
                    &[("Check the forecast", E::Bold), ("the whole way back", E::Italic)],
                ),
                ..zero()
            }),
        );
        m.reply_to = Some(enums::MessageReplyTo::Message(types::MessageReplyToMessage {
            chat_id: ALICE,
            message_id: first,
            ..zero()
        }));
        m.interaction_info = Some(types::MessageInteractionInfo {
            reactions: Some(types::MessageReactions {
                reactions: vec![reaction("👍", 1, true)],
                ..zero()
            }),
            ..zero()
        });
        let photo = self.photo("trail", 1280, 853, [38, 110, 82], [222, 196, 120]);
        self.post(
            ALICE,
            user_sender(ALICE),
            190,
            C::MessagePhoto(types::MessagePhoto {
                photo,
                caption: plain("The view from the ridge last year"),
                ..zero()
            }),
        );
        self.post(
            ALICE,
            user_sender(ME),
            185,
            C::MessageText(types::MessageText {
                text: rich(
                    "Nice. Route notes:\nlet km = 14.5;\nlet ascent = 620;\nShould take about five hours with stops. Spoiler: there is a cafe at the end.",
                    &[
                        ("let km = 14.5;\nlet ascent = 620;", E::Pre),
                        ("five hours", E::Underline),
                        ("there is a cafe at the end", E::Spoiler),
                    ],
                ),
                ..zero()
            }),
        );
        let album = 777;
        for (i, (w, h, a, b)) in [
            (900u32, 1200u32, [200u8, 90, 60], [250u8, 210, 120]),
            (1200, 900, [60, 90, 200], [150, 220, 250]),
            (1000, 1000, [90, 60, 160], [240, 150, 200]),
        ]
        .into_iter()
        .enumerate()
        {
            let photo = self.photo(&format!("album{i}"), w, h, a, b);
            let m = self.post(
                ALICE,
                user_sender(ME),
                120,
                C::MessagePhoto(types::MessagePhoto {
                    photo,
                    caption: if i == 0 { plain("Gear check") } else { plain("") },
                    ..zero()
                }),
            );
            m.media_album_id = album;
        }
        let m = self.post(
            ALICE,
            user_sender(ALICE),
            90,
            C::MessageText(types::MessageText {
                text: rich(
                    "Trail description is here: https://example.org/trails/ridge-loop",
                    &[("https://example.org/trails/ridge-loop", E::Url)],
                ),
                link_preview: Some(types::LinkPreview {
                    url: "https://example.org/trails/ridge-loop".into(),
                    display_url: "example.org/trails/ridge-loop".into(),
                    site_name: "Example Trails".into(),
                    title: "Ridge Loop — 14.5 km day hike".into(),
                    description: plain("A moderate loop with one long climb, open ridge walking and a descent through beech forest."),
                    ..zero()
                }),
                ..zero()
            }),
        );
        m.edit_date = NOW - 80 * 60;
        self.post(
            ALICE,
            user_sender(ALICE),
            60,
            C::MessageContact(types::MessageContact {
                contact: types::Contact {
                    phone_number: "79990000005".into(),
                    first_name: "Daria".into(),
                    last_name: "Sokolova".into(),
                    user_id: DARIA,
                    ..zero()
                },
            }),
        );
        self.post(
            ALICE,
            user_sender(ME),
            50,
            C::MessageDice(types::MessageDice {
                emoji: "🎲".into(),
                value: 5,
                ..zero()
            }),
        );
        self.text(ALICE, ALICE, 12, "Deal 🙂");
        self.text(ALICE, ALICE, 11, "See you at nine");
        self.text(ALICE, ME, 3, "See you!");

        // --- Group: several authors, service messages, poll, forward -------
        self.post(
            GROUP_CHAT,
            user_sender(DARIA),
            60 * 50,
            C::MessageChatAddMembers(types::MessageChatAddMembers {
                member_user_ids: vec![CHEN],
            }),
        );
        self.text(GROUP_CHAT, DARIA, 60 * 30, "Welcome, Chen!");
        self.text(GROUP_CHAT, CHEN, 60 * 30, "Thanks, happy to be here");
        self.text(GROUP_CHAT, BORIS, 400, "Who is driving on Saturday?");
        self.text(GROUP_CHAT, BORIS, 399, "I have two free seats");
        let options = ["Train", "Boris' car", "Bikes"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| types::PollOption {
                id: i.to_string(),
                text: plain(name),
                voter_count: [5, 2, 1][i],
                vote_percentage: [62, 25, 13][i],
                is_chosen: i == 0,
                ..zero()
            })
            .collect();
        self.post(
            GROUP_CHAT,
            user_sender(DARIA),
            380,
            C::MessagePoll(types::MessagePoll {
                poll: types::Poll {
                    id: 1,
                    question: plain("How do we get there?"),
                    options,
                    total_voter_count: 8,
                    can_see_results: true,
                    ..zero()
                },
                ..zero()
            }),
        );
        let m = self.text(GROUP_CHAT, CHEN, 300, "Forecast for the ridge: clear until 15:00, then showers.");
        m.forward_info = Some(types::MessageForwardInfo {
            origin: enums::MessageOrigin::Channel(types::MessageOriginChannel {
                chat_id: CHANNEL_CHAT,
                message_id: ID_STEP,
                ..zero()
            }),
            date: NOW - 320 * 60,
            ..zero()
        });
        let doc_path = self.media_dir.join("route.gpx");
        if !doc_path.exists() {
            let _ = std::fs::write(&doc_path, "<gpx version=\"1.1\"></gpx>\n".repeat(400));
        }
        let document = self.local_file(&doc_path);
        self.post(
            GROUP_CHAT,
            user_sender(ME),
            240,
            C::MessageDocument(types::MessageDocument {
                document: types::Document {
                    file_name: "ridge-loop.gpx".into(),
                    mime_type: "application/gpx+xml".into(),
                    document,
                    ..zero()
                },
                caption: plain("Track for your watches"),
            }),
        );
        let m = self.post(
            GROUP_CHAT,
            user_sender(BORIS),
            200,
            C::MessageText(types::MessageText {
                text: rich(
                    "Chen said:\nclear until 15:00, then showers\nSo we start early. @daria can you book the cafe?",
                    &[("clear until 15:00, then showers", E::BlockQuote), ("@daria", E::Mention)],
                ),
                ..zero()
            }),
        );
        m.interaction_info = Some(types::MessageInteractionInfo {
            reactions: Some(types::MessageReactions {
                reactions: vec![reaction("👍", 4, false), reaction("🔥", 2, true), reaction("😁", 1, false)],
                ..zero()
            }),
            ..zero()
        });
        self.post(
            GROUP_CHAT,
            user_sender(DARIA),
            150,
            C::MessageLocation(types::MessageLocation {
                location: types::Location {
                    latitude: 55.7522,
                    longitude: 37.6156,
                    horizontal_accuracy: 0.0,
                },
            }),
        );
        let pinned = self.text(GROUP_CHAT, DARIA, 140, "Meeting point: main entrance, 9:00 sharp. Tickets are on me.").id;
        self.post(
            GROUP_CHAT,
            user_sender(DARIA),
            139,
            C::MessagePinMessage(types::MessagePinMessage { message_id: pinned }),
        );
        self.text(GROUP_CHAT, CHEN, 30, "Booked 👌");
        self.text(GROUP_CHAT, BORIS, 20, "Great, see you all");

        // --- Channel: posts with views -------------------------------------
        for (ago, body) in [
            (60 * 48, "Version 1.0 of the trail map is out. Offline tiles, contour lines and winter routes."),
            (60 * 20, "Maintenance on the ridge shelter this weekend: the upper hut is closed on Sunday."),
            (95, "Forecast for the ridge: clear until 15:00, then showers."),
        ] {
            let m = self.post(
                CHANNEL_CHAT,
                chat_sender(CHANNEL_CHAT),
                ago,
                C::MessageText(types::MessageText {
                    text: plain(body),
                    ..zero()
                }),
            );
            m.interaction_info = Some(types::MessageInteractionInfo {
                view_count: 3200 + ago,
                forward_count: 14,
                reactions: Some(types::MessageReactions {
                    reactions: vec![reaction("❤", 120, false), reaction("👍", 87, false)],
                    ..zero()
                }),
                ..zero()
            });
        }
        let photo = self.photo("channel", 1600, 900, [30, 60, 120], [240, 170, 90]);
        self.post(
            CHANNEL_CHAT,
            chat_sender(CHANNEL_CHAT),
            40,
            C::MessagePhoto(types::MessagePhoto {
                photo,
                caption: rich(
                    "Sunrise from the upper hut. Photo of the week.",
                    &[("Photo of the week", E::Bold)],
                ),
                ..zero()
            }),
        );

        // --- Shorter chats --------------------------------------------------
        self.text(BORIS, BORIS, 60 * 5, "Can you send me the track?");
        self.text(BORIS, ME, 60 * 5 - 2, "Sent it to the group");
        self.text(BORIS, BORIS, 240, "Got it, thanks");

        self.text(BOT, ME, 500, "/forecast");
        let m = self.text(BOT, BOT, 500, "Saturday: 12°C, clear until 15:00, wind 4 m/s.");
        m.reply_markup = Some(enums::ReplyMarkup::InlineKeyboard(types::ReplyMarkupInlineKeyboard {
            rows: vec![vec![
                types::InlineKeyboardButton {
                    text: "Hourly".into(),
                    r#type: enums::InlineKeyboardButtonType::Callback(types::InlineKeyboardButtonTypeCallback {
                        data: "hourly".into(),
                    }),
                    ..zero()
                },
                types::InlineKeyboardButton {
                    text: "Open site".into(),
                    r#type: enums::InlineKeyboardButtonType::Url(types::InlineKeyboardButtonTypeUrl {
                        url: "https://example.org".into(),
                    }),
                    ..zero()
                },
            ]],
        }));

        self.text(ME, ME, 60 * 72, "Packing list: map, thermos, first aid kit, headlamp");
        self.text(CHEN, CHEN, 60 * 96, "Nice to meet you!");

    }
}

/// Standard base64, for the `bytes` fields of TDLib's JSON.
pub(super) fn base64(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, byte)| n | (*byte as u32) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// A voice-note waveform: 5-bit samples packed little-endian, as Telegram
/// stores them.
pub(super) fn waveform(samples: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; (samples.len() * 5).div_ceil(8)];
    for (i, sample) in samples.iter().enumerate() {
        let value = (*sample & 31) as u16;
        let bit = i * 5;
        out[bit / 8] |= (value << (bit % 8)) as u8;
        if bit % 8 > 3 {
            out[bit / 8 + 1] |= (value >> (8 - bit % 8)) as u8;
        }
    }
    out
}

impl World {
    /// A file that exists on the "server" only: the not-downloaded state.
    pub(super) fn remote_file(&mut self, size: i64) -> types::File {
        let id = self.next_file_id;
        self.next_file_id += 1;
        let file = types::File {
            id,
            size,
            expected_size: size,
            local: types::LocalFile {
                can_be_downloaded: true,
                ..zero()
            },
            remote: types::RemoteFile {
                id: format!("demo-{id}"),
                unique_id: format!("demo-u-{id}"),
                is_uploading_completed: true,
                uploaded_size: size,
                ..zero()
            },
        };
        self.files.insert(id, file.clone());
        file
    }

    pub(super) fn thumbnail(&mut self, name: &str, width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> Value {
        let file = self.image_file(name, width, height, from, to);
        obj(
            "thumbnail",
            j!({
                "format": { "@type": "thumbnailFormatPng" },
                "width": width,
                "height": height,
                "file": json(file),
            }),
        )
    }

    /// The blurred preview shown before any file is there: a tiny JPEG.
    pub(super) fn minithumbnail(width: u32, height: u32, from: [u8; 3], to: [u8; 3]) -> Value {
        let scale = 40.0 / width.max(height) as f32;
        let (w, h) = (
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
        );
        let buffer = image::RgbImage::from_fn(w, h, |x, y| {
            let t = (x + y) as f32 / (w + h) as f32;
            let mix = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t) as u8;
            image::Rgb([mix(from[0], to[0]), mix(from[1], to[1]), mix(from[2], to[2])])
        });
        let mut data = Vec::new();
        if let Err(e) = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 70).encode_image(&buffer) {
            log::warn!("Demo mode: cannot encode a minithumbnail: {e}");
        }
        obj("minithumbnail", j!({ "width": w, "height": h, "data": base64(&data) }))
    }

    /// Small and big avatar files for a user or chat.
    fn avatar_files(&mut self, name: &str, from: [u8; 3], to: [u8; 3]) -> (types::File, types::File) {
        (
            self.image_file(&format!("avatar-{name}-s"), 160, 160, from, to),
            self.image_file(&format!("avatar-{name}"), 640, 640, from, to),
        )
    }

    fn set_user_avatar(&mut self, user_id: i64, name: &str, from: [u8; 3], to: [u8; 3]) {
        let (small, big) = self.avatar_files(name, from, to);
        if let Some(user) = self.users.get_mut(&user_id) {
            user.profile_photo = Some(types::ProfilePhoto {
                id: 9000 + user_id,
                small: small.clone(),
                big: big.clone(),
                ..zero()
            });
        }
        self.set_chat_avatar(user_id, small, big);
    }

    fn set_chat_avatar(&mut self, chat_id: i64, small: types::File, big: types::File) {
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            chat.photo = Some(types::ChatPhotoInfo {
                small,
                big,
                ..zero()
            });
        }
    }

    /// The chat that shows every content type the first chats do not: media
    /// that plays, stickers, payments, games, giveaways, checklists, calls.
    pub(super) fn populate_media_chat(&mut self) {
        self.add_chat(
            DARIA,
            "Daria Sokolova",
            enums::ChatType::Private(types::ChatTypePrivate { user_id: DARIA }),
            5_500,
            false,
        );
        self.add_chat(
            BASIC_GROUP_CHAT,
            "Book Club",
            enums::ChatType::BasicGroup(types::ChatTypeBasicGroup {
                basic_group_id: BASIC_GROUP,
            }),
            2_000,
            false,
        );
        self.add_chat(
            EMMA,
            "Emma Larsen",
            enums::ChatType::Private(types::ChatTypePrivate { user_id: EMMA }),
            1_000,
            false,
        );

        self.set_user_avatar(ALICE, "alice", [236, 112, 99], [245, 183, 177]);
        self.set_user_avatar(DARIA, "daria", [72, 149, 239], [170, 120, 250]);
        self.set_user_avatar(GRACE, "grace", [46, 160, 110], [200, 230, 120]);
        self.set_user_avatar(ME, "me", [250, 170, 60], [240, 90, 90]);
        let (small, big) = self.avatar_files("channel", [30, 60, 120], [240, 170, 90]);
        self.set_chat_avatar(CHANNEL_CHAT, small, big);
        let (small, big) = self.avatar_files("group", [38, 110, 82], [222, 196, 120]);
        self.set_chat_avatar(GROUP_CHAT, small, big);

        let daria = user_sender(DARIA);
        let me = user_sender(ME);
        let post = |world: &mut World, sender: &enums::MessageSender, ago: i32, content: Value| {
            world.post(DARIA, sender.clone(), ago, typed(content)).id
        };

        self.text(DARIA, DARIA, 60 * 30, "Sending you everything from the trip, brace yourself");

        let thumbnail = self.thumbnail("video-thumb", 640, 360, [20, 40, 70], [120, 190, 230]);
        let file = self.optional_file("summit.mp4", 18_400_000);
        post(
            self,
            &daria,
            60 * 29,
            obj(
                "messageVideo",
                j!({
                    "video": obj("video", j!({
                        "duration": 94, "width": 1280, "height": 720,
                        "file_name": "summit.mp4", "mime_type": "video/mp4",
                        "supports_streaming": true, "thumbnail": thumbnail, "video": json(file),
                        "minithumbnail": Self::minithumbnail(640, 360, [20, 40, 70], [120, 190, 230]),
                    })),
                    "caption": ftext("The last hundred metres to the summit"),
                }),
            ),
        );

        let thumbnail = self.thumbnail("gif-thumb", 480, 360, [240, 200, 80], [240, 110, 60]);
        let file = self.optional_file("marmot.mp4", 820_000);
        post(
            self,
            &daria,
            60 * 29 - 1,
            obj(
                "messageAnimation",
                j!({
                    "animation": obj("animation", j!({
                        "duration": 4, "width": 480, "height": 360,
                        "file_name": "marmot.mp4", "mime_type": "video/mp4",
                        "thumbnail": thumbnail, "animation": json(file),
                        "minithumbnail": Self::minithumbnail(480, 360, [240, 200, 80], [240, 110, 60]),
                    })),
                    "caption": ftext(""),
                }),
            ),
        );

        let cover = self.thumbnail("audio-cover", 320, 320, [90, 40, 120], [230, 120, 160]);
        let file = self.remote_file(7_300_000);
        let audio_id = post(
            self,
            &me,
            60 * 28,
            obj(
                "messageAudio",
                j!({
                    "audio": obj("audio", j!({
                        "duration": 214, "title": "Morning on the Ridge", "performer": "The Switchbacks",
                        "file_name": "morning-on-the-ridge.mp3", "mime_type": "audio/mpeg",
                        "album_cover_thumbnail": cover, "audio": json(file),
                    })),
                    "caption": ftext("Our soundtrack"),
                }),
            ),
        );

        let samples: Vec<u8> = (0..100u32)
            .map(|i| (4.0 + 27.0 * ((i as f32 * 0.31).sin() * (i as f32 * 0.07).cos()).abs()) as u8)
            .collect();
        let file = self.remote_file(96_000);
        post(
            self,
            &daria,
            60 * 27,
            obj(
                "messageVoiceNote",
                j!({
                    "voice_note": obj("voiceNote", j!({
                        "duration": 23, "waveform": base64(&waveform(&samples)),
                        "mime_type": "audio/ogg", "voice": json(file),
                    })),
                    "caption": ftext(""),
                }),
            ),
        );

        let thumbnail = self.thumbnail("round-thumb", 384, 384, [60, 130, 90], [210, 230, 150]);
        let file = self.remote_file(2_100_000);
        post(
            self,
            &daria,
            60 * 27 - 1,
            obj(
                "messageVideoNote",
                j!({
                    "video_note": obj("videoNote", j!({
                        "duration": 12, "length": 384, "thumbnail": thumbnail, "video": json(file),
                        "minithumbnail": Self::minithumbnail(384, 384, [60, 130, 90], [210, 230, 150]),
                    })),
                }),
            ),
        );

        let sticker = self.stickers[0].clone();
        post(self, &me, 60 * 26, obj("messageSticker", j!({ "sticker": json(sticker) })));

        post(
            self,
            &daria,
            60 * 25,
            obj(
                "messageCall",
                j!({
                    "unique_id": "501", "is_video": false, "duration": 312,
                    "discard_reason": { "@type": "callDiscardReasonHungUp" },
                }),
            ),
        );
        post(
            self,
            &me,
            60 * 24,
            obj(
                "messageCall",
                j!({
                    "unique_id": "502", "is_video": true, "duration": 0,
                    "discard_reason": { "@type": "callDiscardReasonMissed" },
                }),
            ),
        );

        let tasks: Vec<Value> = [
            ("Book the hut", Some(DARIA)),
            ("Print the permits", Some(ME)),
            ("Buy gas canisters", None),
            ("Charge the headlamps", None),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (title, done_by))| {
            obj(
                "checklistTask",
                j!({
                    "id": i + 1,
                    "text": ftext(title),
                    "completed_by": done_by.map(|id| json(user_sender(id))),
                    "completion_date": if done_by.is_some() { NOW - 3600 * 20 } else { 0 },
                }),
            )
        })
        .collect();
        post(
            self,
            &daria,
            60 * 22,
            obj(
                "messageChecklist",
                j!({
                    "list": obj("checklist", j!({
                        "title": ftext("Before we leave"), "tasks": tasks,
                        "others_can_add_tasks": true, "can_add_tasks": true,
                        "others_can_mark_tasks_as_done": true, "can_mark_tasks_as_done": true,
                    })),
                }),
            ),
        );

        post(
            self,
            &daria,
            60 * 21,
            obj(
                "messageVenue",
                j!({
                    "venue": obj("venue", j!({
                        "location": { "@type": "location", "latitude": 46.5586, "longitude": 8.5612, "horizontal_accuracy": 0.0 },
                        "title": "Ridge Hut", "address": "Upper trail, 2 140 m",
                    })),
                }),
            ),
        );

        let photo = self.photo("invoice", 800, 800, [250, 220, 150], [220, 120, 60]);
        let invoice = self.post(
            DARIA,
            daria.clone(),
            60 * 20,
            typed(obj(
                "messageInvoice",
                j!({
                    "product_info": obj("productInfo", j!({
                        "title": "Hut booking, 2 nights",
                        "description": ftext("Two bunks in the upper hut, breakfast included."),
                        "photo": json(photo),
                    })),
                    "currency": "EUR", "total_amount": 8400, "is_test": true,
                }),
            )),
        );
        invoice.via_bot_user_id = BOT;
        invoice.reply_markup = Some(enums::ReplyMarkup::InlineKeyboard(types::ReplyMarkupInlineKeyboard {
            rows: vec![vec![types::InlineKeyboardButton {
                text: "Pay €84.00".into(),
                r#type: enums::InlineKeyboardButtonType::Buy,
                ..zero()
            }]],
        }));

        let photo = self.photo("game", 640, 360, [40, 40, 90], [150, 80, 200]);
        let game = self.post(
            DARIA,
            daria.clone(),
            60 * 19,
            typed(obj(
                "messageGame",
                j!({
                    "game": obj("game", j!({
                        "id": "77", "short_name": "peakrunner", "title": "Peak Runner",
                        "text": ftext(""), "description": "Run the ridge, dodge the marmots. Daria scored 4 210.",
                        "photo": json(photo),
                    })),
                }),
            )),
        );
        game.via_bot_user_id = BOT;

        let giveaway = self.post(
            DARIA,
            daria.clone(),
            60 * 18,
            typed(obj(
                "messageGiveaway",
                j!({
                    "parameters": obj("giveawayParameters", j!({
                        "boosted_chat_id": CHANNEL_CHAT,
                        "winners_selection_date": NOW + 86400 * 5,
                        "only_new_members": false, "has_public_winners": true,
                        "prize_description": "Trail map prints",
                    })),
                    "winner_count": 5,
                    "prize": { "@type": "giveawayPrizePremium", "month_count": 6 },
                }),
            )),
        );
        giveaway.forward_info = Some(types::MessageForwardInfo {
            origin: enums::MessageOrigin::Channel(types::MessageOriginChannel {
                chat_id: CHANNEL_CHAT,
                message_id: 5 * ID_STEP,
                ..zero()
            }),
            date: NOW - 60 * 60 * 40,
            ..zero()
        });

        let photo = self.photo("paid", 1200, 800, [30, 30, 40], [90, 90, 120]);
        let paid = self.post(
            DARIA,
            daria.clone(),
            60 * 17,
            typed(obj(
                "messagePaidMedia",
                j!({
                    "star_count": 25,
                    "media": [obj("paidMediaPhoto", j!({ "photo": json(photo) }))],
                    "caption": ftext("Full-resolution panorama for subscribers"),
                }),
            )),
        );
        paid.forward_info = Some(types::MessageForwardInfo {
            origin: enums::MessageOrigin::Channel(types::MessageOriginChannel {
                chat_id: CHANNEL_CHAT,
                message_id: 6 * ID_STEP,
                ..zero()
            }),
            date: NOW - 60 * 60 * 30,
            ..zero()
        });

        post(
            self,
            &daria,
            60 * 16,
            obj("messageStory", j!({ "story_poster_chat_id": ALICE, "story_id": 1 })),
        );

        let options: Vec<Value> = ["Marmot", "Ibex", "Chamois", "Eagle"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                obj(
                    "pollOption",
                    j!({
                        "id": i.to_string(), "text": ftext(name),
                        "voter_count": ([0, 1, 0, 0][i]), "vote_percentage": ([0, 100, 0, 0][i]),
                        "is_chosen": i == 1,
                    }),
                )
            })
            .collect();
        post(
            self,
            &daria,
            60 * 15,
            obj(
                "messagePoll",
                j!({
                    "poll": obj("poll", j!({
                        "id": "2", "question": ftext("Quiz: which one whistled at us?"),
                        "options": options, "total_voter_count": 1, "can_see_results": true,
                        "type": obj("pollTypeQuiz", j!({ "correct_option_ids": [0] })),
                    })),
                }),
            ),
        );

        let reply = self.text(DARIA, ME, 60 * 14, "That track is going straight into the playlist");
        reply.reply_to = Some(enums::MessageReplyTo::Message(types::MessageReplyToMessage {
            chat_id: DARIA,
            message_id: audio_id,
            ..zero()
        }));
        self.text(DARIA, DARIA, 60 * 13, "Told you 🎧");

        // A missed call in an older chat as well, for the calls history.
        self.post(
            BORIS,
            user_sender(BORIS),
            100,
            typed(obj(
                "messageCall",
                j!({
                    "unique_id": "503", "is_video": false, "duration": 0,
                    "discard_reason": { "@type": "callDiscardReasonMissed" },
                }),
            )),
        );
        self.post(
            CHEN,
            me.clone(),
            60 * 95,
            typed(obj(
                "messageCall",
                j!({
                    "unique_id": "504", "is_video": false, "duration": 67,
                    "discard_reason": { "@type": "callDiscardReasonHungUp" },
                }),
            )),
        );

        // The basic group and one more private chat.
        self.post(
            BASIC_GROUP_CHAT,
            user_sender(GRACE),
            60 * 24 * 9,
            enums::MessageContent::MessageBasicGroupChatCreate(types::MessageBasicGroupChatCreate {
                title: "Book Club".into(),
                member_user_ids: vec![ME, GRACE, EMMA, FARID],
            }),
        );
        self.text(BASIC_GROUP_CHAT, GRACE, 60 * 24 * 8, "First pick: \"The Living Mountain\". Two weeks?");
        self.text(BASIC_GROUP_CHAT, EMMA, 60 * 24 * 8 - 20, "Two weeks works");
        self.text(BASIC_GROUP_CHAT, FARID, 60 * 24 * 7, "Ordered my copy");
        self.text(EMMA, EMMA, 60 * 24 * 6, "Do you still have my copy of the map?");
        self.text(EMMA, ME, 60 * 24 * 6 - 30, "Yes, bringing it on Saturday");

        // Saved Messages: own notes and things kept from other chats.
        for (ago, origin_chat, body) in [
            (60 * 70, ALICE, "We meet at nine at the station"),
            (60 * 69, CHANNEL_CHAT, "Maintenance on the ridge shelter this weekend: the upper hut is closed on Sunday."),
        ] {
            let origin = if origin_chat == CHANNEL_CHAT {
                enums::MessageOrigin::Channel(types::MessageOriginChannel {
                    chat_id: origin_chat,
                    message_id: 2 * ID_STEP,
                    ..zero()
                })
            } else {
                enums::MessageOrigin::User(types::MessageOriginUser {
                    sender_user_id: origin_chat,
                })
            };
            let m = self.text(ME, ME, ago, body);
            m.forward_info = Some(types::MessageForwardInfo {
                origin,
                date: NOW - ago * 60 - 600,
                ..zero()
            });
            m.topic_id = Some(enums::MessageTopic::SavedMessages(types::MessageTopicSavedMessages {
                saved_messages_topic_id: origin_chat,
            }));
        }
        self.text(ME, ME, 60 * 10, "Hut phone: ask Daria. Gate code is on the booking mail.");

        // Scheduled messages.
        for (chat_id, in_minutes, body) in [
            (ALICE, 60 * 14, "Good morning! Leaving the house now."),
            (ALICE, 60 * 40, "Photos are uploaded, link in the group."),
        ] {
            let id = self.next_message_id + 1;
            self.next_message_id += ID_STEP;
            self.scheduled.entry(chat_id).or_default().push(types::Message {
                id,
                sender_id: user_sender(ME),
                chat_id,
                is_outgoing: true,
                can_be_saved: true,
                date: NOW + in_minutes * 60,
                scheduling_state: Some(enums::MessageSchedulingState::SendAtDate(
                    types::MessageSchedulingStateSendAtDate {
                        send_date: NOW + in_minutes * 60,
                        ..zero()
                    },
                )),
                content: enums::MessageContent::MessageText(types::MessageText {
                    text: plain(body),
                    ..zero()
                }),
                ..zero()
            });
        }
        if let Some(chat) = self.chats.get_mut(&ALICE) {
            chat.has_scheduled_messages = true;
        }
    }

    /// Everything that depends on the complete set of chats and messages.
    pub(super) fn finish_fixtures(&mut self) {
        // Saved Messages topics, the pinned message flag, comment threads.
        if let Some(list) = self.messages.get_mut(&ME) {
            for m in list.iter_mut().filter(|m| m.topic_id.is_none()) {
                m.topic_id = Some(enums::MessageTopic::SavedMessages(types::MessageTopicSavedMessages {
                    saved_messages_topic_id: ME,
                }));
            }
        }
        let pinned: Vec<(i64, i64)> = self
            .messages
            .iter()
            .flat_map(|(chat_id, list)| {
                list.iter().filter_map(|m| match &m.content {
                    enums::MessageContent::MessagePinMessage(p) => Some((*chat_id, p.message_id)),
                    _ => None,
                })
            })
            .collect();
        for (chat_id, message_id) in pinned {
            if let Some(m) = self.message_mut(chat_id, message_id) {
                m.is_pinned = true;
            }
        }
        self.populate_comments();

        // Folder membership: chats sit in the main list and in their folders.
        let hiking = enums::ChatList::Folder(types::ChatListFolder {
            chat_folder_id: FOLDER_HIKING,
        });
        let people = enums::ChatList::Folder(types::ChatListFolder {
            chat_folder_id: FOLDER_PEOPLE,
        });
        let folder = |chat_folder_id| {
            enums::ChatList::Folder(types::ChatListFolder { chat_folder_id })
        };
        let (work, news, groups, bots) = (
            folder(FOLDER_WORK),
            folder(FOLDER_NEWS),
            folder(FOLDER_GROUPS),
            folder(FOLDER_BOTS),
        );
        for chat in self.chats.values_mut() {
            let order = chat.positions[0].order;
            let lists: &[&enums::ChatList] = match chat.id {
                GROUP_CHAT => &[&hiking, &groups],
                CHANNEL_CHAT => &[&hiking, &news],
                BASIC_GROUP_CHAT => &[&groups, &work],
                ALICE | DARIA => &[&hiking, &people],
                BORIS | CHEN => &[&people, &work],
                BOT => &[&bots],
                feed::FEED_CHAT => &[&news],
                id if id > 0 && id != ME => &[&people],
                _ => &[],
            };
            for list in lists {
                chat.positions.push(types::ChatPosition {
                    list: (*list).clone(),
                    order,
                    is_pinned: false,
                    source: None,
                });
                chat.chat_lists.push((*list).clone());
            }
        }

        // Unread state and last-read markers.
        let last_ids: Vec<(i64, i64)> = self
            .messages
            .iter()
            .filter_map(|(chat, list)| Some((*chat, list.last()?.id)))
            .collect();
        for (chat_id, last_id) in last_ids {
            let unread = match chat_id {
                GROUP_CHAT | extras::UNKNOWN => 2,
                extras::FORUM_CHAT => 4,
                CHANNEL_CHAT => 1,
                _ => 0,
            };
            let list = &self.messages[&chat_id];
            let read_inbox = list[list.len().saturating_sub(1 + unread as usize)].id;
            let chat = self.chats.get_mut(&chat_id).unwrap();
            chat.unread_count = unread;
            chat.last_read_inbox_message_id = read_inbox;
            chat.last_read_outbox_message_id = last_id;
        }
        if let Some(chat) = self.chats.get_mut(&CHANNEL_CHAT) {
            chat.notification_settings.use_default_mute_for = false;
            chat.notification_settings.mute_for = i32::MAX;
        }
        if let Some(group) = self.supergroups.get_mut(&GROUP_SUPERGROUP) {
            group.status = typed(profile::admin_status());
            group.has_linked_chat = true;
        }
        if let Some(channel) = self.supergroups.get_mut(&CHANNEL_SUPERGROUP) {
            channel.has_linked_chat = true;
            channel.active_story_state = Some(enums::ActiveStoryState::Unread);
        }
        for (name, value) in [
            ("version", "1.8.66"),
            ("language_pack_id", "en"),
            ("localization_target", "tdesktop"),
            ("t_me_url", "https://t.me/"),
        ] {
            self.options.insert(
                name.into(),
                enums::OptionValue::String(types::OptionValueString { value: value.into() }),
            );
        }
        for (name, value) in [
            ("message_text_length_max", 4096),
            ("message_caption_length_max", 1024),
            ("poll_answer_count_max", 12),
            ("pinned_chat_count_max", 5),
            ("paid_message_star_count_max", 10_000),
            ("basic_group_size_max", 200),
            ("supergroup_size_max", 200_000),
            ("chat_folder_count_max", 10),
            ("bio_length_max", 70),
            ("story_caption_length_max", 200),
            ("unix_time", NOW as i64),
        ] {
            self.options.insert(
                name.into(),
                enums::OptionValue::Integer(types::OptionValueInteger { value }),
            );
        }
    }
}
