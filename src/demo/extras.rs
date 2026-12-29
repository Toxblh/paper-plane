//! The second set of fixtures: what the visual tour needs to show the
//! features that came after the first demo world (action bar, unread
//! mentions and reactions, send-as, transcriptions, sponsored messages, poll
//! voters, code blocks, a long history, GIFs, animated stickers, chat
//! backgrounds, a secret chat, a forum, payments, calls).
//!
//! Media the app cannot draw itself (video, `.tgs`, `.tgv`) is optional: a
//! file of the expected name in the demo media directory is used when it is
//! there, otherwise the message shows its not-downloaded state.
//! `build-aux/dev-drive.sh demo-media` makes those files with ffmpeg and gzip.

use super::*;

pub(super) const UNKNOWN: i64 = 11;
pub(super) const ARCHIVIST: i64 = 12;
pub(super) const FORUM_SUPERGROUP: i64 = 103;
pub(super) const FORUM_CHAT: i64 = -1_000_000_000_103;
pub(super) const SECRET_ID: i32 = 7001;
/// TDLib numbers secret chats from -2 000 000 000 000.
pub(super) const SECRET_CHAT: i64 = -2_000_000_000_000 + SECRET_ID as i64;
/// Messages in the long chat: enough for several history pages and the trim.
pub(super) const LONG_HISTORY: usize = 2000;
pub(super) const GIF_COUNT: usize = 6;

/// Forum topics: id, name, icon colour, general, pinned, closed, unread.
const TOPICS: &[(i32, &str, i32, bool, bool, bool, i32)] = &[
    (1, "General", 0x6FB9F0, true, false, false, 0),
    (2, "Trail maintenance", 0xFFD67E, false, true, false, 3),
    (3, "Gear talk", 0xCB86DB, false, false, false, 1),
    (4, "Winter 2025", 0x8EEE98, false, false, true, 0),
];

/// Who voted for which option of the group's open poll.
const STOVE_VOTERS: &[&[i64]] = &[&[BORIS, CHEN, DARIA], &[GRACE], &[]];

const RUST_SNIPPET: &str = "/// Total ascent of a track, in metres.\npub fn ascent(points: &[Point]) -> f64 {\n    points\n        .windows(2)\n        .map(|w| (w[1].ele - w[0].ele).max(0.0))\n        .sum()\n}";

const PYTHON_SNIPPET: &str = "import gpxpy\n\ndef load(path: str) -> list[tuple[float, float]]:\n    with open(path) as f:  # one track per file\n        gpx = gpxpy.parse(f)\n    return [(p.latitude, p.longitude) for p in gpx.walk(only_points=True)]";

/// Whether the tour asked for one of the start-up prompts
/// (`PAPER_PLANE_DEMO_PROMPTS=session,suggest,notify`, or `all`).
fn prompt_enabled(name: &str) -> bool {
    std::env::var("PAPER_PLANE_DEMO_PROMPTS")
        .is_ok_and(|value| value.split(',').any(|part| part == name || part == "all" || part == "1"))
}

fn connection_state(name: &str) -> Value {
    obj("updateConnectionState", j!({ "state": { "@type": format!("connectionState{name}") } }))
}

/// The connection states TDLib walks through at start. With
/// `PAPER_PLANE_DEMO_CONNECTION=connecting|updating|waiting|proxy` the walk
/// stops at that state, so the sidebar header can be looked at.
pub(super) fn connection_updates() -> Vec<Value> {
    let hold = std::env::var("PAPER_PLANE_DEMO_CONNECTION").unwrap_or_default();
    match hold.as_str() {
        "waiting" => vec![connection_state("WaitingForNetwork")],
        "proxy" => vec![connection_state("ConnectingToProxy")],
        "connecting" => vec![connection_state("Connecting")],
        "updating" => vec![connection_state("Connecting"), connection_state("Updating")],
        _ => vec![
            connection_state("Connecting"),
            connection_state("Updating"),
            connection_state("Ready"),
        ],
    }
}

/// A picture that is recognisable as a wallpaper: rings on a gradient.
fn draw_wallpaper(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        let t = y as f32 / height as f32;
        let base = [
            (40.0 + 60.0 * t) as u8,
            (70.0 + 90.0 * t) as u8,
            (120.0 + 70.0 * (1.0 - t)) as u8,
        ];
        let (cx, cy) = ((x % 180) as f32 - 90.0, (y % 180) as f32 - 90.0);
        let distance = (cx * cx + cy * cy).sqrt();
        let ring = (distance > 48.0 && distance < 56.0) || distance < 10.0;
        if ring {
            image::Rgb([base[0].saturating_add(50), base[1].saturating_add(50), base[2].saturating_add(40)])
        } else {
            image::Rgb(base)
        }
    })
}

impl World {
    /// A media file that exists only when the tour prepared it.
    pub(super) fn optional_file(&mut self, name: &str, size: i64) -> types::File {
        let path = self.media_dir.join(name);
        if path.exists() {
            self.local_file(&path)
        } else {
            self.remote_file(size)
        }
    }

    fn has_media(&self, name: &str) -> bool {
        self.media_dir.join(name).exists()
    }

    pub(super) fn populate_extras(&mut self) {
        use enums::TextEntityType as E;
        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });

        self.add_user(UNKNOWN, "Mystery", "Caller", "", false);
        if let Some(user) = self.users.get_mut(&UNKNOWN) {
            user.is_contact = false;
            user.is_mutual_contact = false;
            user.phone_number.clear();
        }
        self.add_user(ARCHIVIST, "Hugo", "Archive", "hugo_archive", false);

        // --- Unknown sender: action bar, pattern background -----------------
        self.add_chat(UNKNOWN, "Mystery Caller", private(UNKNOWN), 6_500, false);
        self.text(UNKNOWN, UNKNOWN, 47, "Hello! Is this the person who sells the tent?");
        self.text(UNKNOWN, UNKNOWN, 46, "I found your number on the notice board at the hut.");
        let pattern = self.has_media("pattern.tgv").then(|| {
            let file = self.optional_file("pattern.tgv", 0);
            obj(
                "document",
                j!({ "file_name": "pattern.tgv", "mime_type": "application/x-tgwallpattern", "document": json(file) }),
            )
        });
        let pattern_background = obj(
            "chatBackground",
            j!({
                "background": obj("background", j!({
                    "id": int64(501), "name": "demo-pattern", "document": pattern,
                    "type": obj("backgroundTypePattern", j!({
                        "fill": obj("backgroundFillGradient", j!({
                            "top_color": 0x7FA381, "bottom_color": 0xFFF5C5, "rotation_angle": 45,
                        })),
                        "intensity": 50,
                    })),
                })),
            }),
        );
        if let Some(chat) = self.chats.get_mut(&UNKNOWN) {
            chat.action_bar = Some(typed(obj(
                "chatActionBarReportAddBlock",
                j!({
                    "can_unarchive": false,
                    "account_info": obj("accountInfo", j!({
                        "registration_month": 11, "registration_year": 2026, "phone_number_country_code": "PT",
                    })),
                }),
            )));
            chat.background = Some(typed(pattern_background));
            chat.can_be_reported = true;
        }

        // --- Boris: a wallpaper picture --------------------------------------
        let wallpaper_path = self.media_dir.join("wallpaper.png");
        if !wallpaper_path.exists()
            && let Err(e) = draw_wallpaper(540, 960).save(&wallpaper_path)
        {
            log::warn!("Demo mode: cannot write {}: {e}", wallpaper_path.display());
        }
        let file = self.local_file(&wallpaper_path);
        let wallpaper = obj(
            "chatBackground",
            j!({
                "background": obj("background", j!({
                    "id": int64(502), "name": "demo-wallpaper",
                    "document": obj("document", j!({
                        "file_name": "wallpaper.png", "mime_type": "image/png", "document": json(file),
                    })),
                    "type": obj("backgroundTypeWallpaper", j!({ "is_blurred": false })),
                })),
                "dark_theme_dimming": 30,
            }),
        );
        if let Some(chat) = self.chats.get_mut(&BORIS) {
            chat.background = Some(typed(wallpaper));
        }

        // --- Group: open poll, unread reaction, unread mentions, send-as ------
        let options: Vec<Value> = ["I do", "Rent one at the hut", "Cold dinner"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let voters: Vec<Value> = STOVE_VOTERS[i].iter().map(|id| json(user_sender(*id))).collect();
                obj(
                    "pollOption",
                    j!({
                        "id": i.to_string(), "text": ftext(name),
                        "voter_count": voters.len(), "vote_percentage": ([75, 25, 0][i]),
                        "recent_voter_ids": voters,
                    }),
                )
            })
            .collect();
        self.post(
            GROUP_CHAT,
            user_sender(BORIS),
            15,
            typed(obj(
                "messagePoll",
                j!({
                    "poll": obj("poll", j!({
                        "id": "3", "question": ftext("Who brings the stove?"),
                        "options": options, "total_voter_count": 4,
                        "recent_voter_ids": [json(user_sender(BORIS)), json(user_sender(CHEN)), json(user_sender(DARIA))],
                        "can_get_voters": true, "can_see_results": true, "is_anonymous": false,
                        "allows_revoting": true,
                        "type": obj("pollTypeRegular", j!({})),
                    })),
                }),
            )),
        );
        let m = self.text(GROUP_CHAT, ME, 12, "I can bring mine, it boils a litre in three minutes");
        m.interaction_info = Some(types::MessageInteractionInfo {
            reactions: Some(types::MessageReactions {
                reactions: vec![reaction("❤", 1, false)],
                ..zero()
            }),
            ..zero()
        });
        m.unread_reactions = vec![typed(obj(
            "unreadReaction",
            j!({ "type": messages::emoji_reaction_type("❤"), "sender_id": json(user_sender(DARIA)) }),
        ))];
        for (ago, sender, body) in [
            (10, DARIA, "@demo_me perfect. Can you bring a spare gas canister too?"),
            (5, CHEN, "@demo_me which pot fits on it, the 1.5 l one?"),
        ] {
            let m = self.post(
                GROUP_CHAT,
                user_sender(sender),
                ago,
                enums::MessageContent::MessageText(types::MessageText {
                    text: rich(body, &[("@demo_me", E::Mention)]),
                    ..zero()
                }),
            );
            m.contains_unread_mention = true;
        }
        // Older marks too, far above the unread divider, so that the jump
        // buttons have somewhere to go after the chat was opened.
        if let Some(list) = self.messages.get_mut(&GROUP_CHAT) {
            for message in list.iter_mut() {
                match &message.content {
                    enums::MessageContent::MessageText(text) if text.text.text.starts_with("Who is driving") => {
                        message.contains_unread_mention = true;
                    }
                    enums::MessageContent::MessageDocument(_) => {
                        message.unread_reactions = vec![typed(obj(
                            "unreadReaction",
                            j!({ "type": messages::emoji_reaction_type("🔥"), "sender_id": json(user_sender(CHEN)) }),
                        ))];
                        message.interaction_info = Some(types::MessageInteractionInfo {
                            reactions: Some(types::MessageReactions {
                                reactions: vec![reaction("🔥", 1, false)],
                                ..zero()
                            }),
                            ..zero()
                        });
                    }
                    _ => {}
                }
            }
        }
        if let Some(chat) = self.chats.get_mut(&GROUP_CHAT) {
            chat.unread_mention_count = 3;
            chat.unread_reaction_count = 2;
            chat.message_sender_id = Some(user_sender(ME));
        }

        // --- Farid: code blocks and transcribed voice notes -----------------
        self.add_chat(FARID, "Farid Karimov", private(FARID), 2_900, false);
        self.text(FARID, FARID, 60 * 9, "Did you finish the track parser?");
        let body = format!("Yes, the core is tiny:\n{RUST_SNIPPET}\nCall it as ascent(&track.points) after loading.");
        self.post(
            FARID,
            user_sender(ME),
            60 * 9 - 5,
            enums::MessageContent::MessageText(types::MessageText {
                text: rich(
                    &body,
                    &[
                        (RUST_SNIPPET, E::PreCode(types::TextEntityTypePreCode { language: "rust".into() })),
                        ("ascent(&track.points)", E::Code),
                    ],
                ),
                ..zero()
            }),
        );
        let body = format!("And my loader, for comparison:\n{PYTHON_SNIPPET}");
        self.post(
            FARID,
            user_sender(FARID),
            60 * 9 - 9,
            enums::MessageContent::MessageText(types::MessageText {
                text: rich(
                    &body,
                    &[(PYTHON_SNIPPET, E::PreCode(types::TextEntityTypePreCode { language: "python".into() }))],
                ),
                ..zero()
            }),
        );
        let shell = "$ cargo run --release -- ridge-loop.gpx\nascent: 620 m, distance: 14.5 km";
        self.post(
            FARID,
            user_sender(ME),
            60 * 8,
            enums::MessageContent::MessageText(types::MessageText {
                text: rich(shell, &[(shell, E::Pre)]),
                ..zero()
            }),
        );
        let samples: Vec<u8> = (0..100u32)
            .map(|i| (3.0 + 28.0 * ((i as f32 * 0.23).sin() * (i as f32 * 0.05).cos()).abs()) as u8)
            .collect();
        let wave = fixtures::base64(&fixtures::waveform(&samples));
        for (ago, duration, result) in [
            (
                60 * 7,
                17,
                Some(obj(
                    "speechRecognitionResultText",
                    j!({ "text": "Nice, that matches my watch. I will push the loader tonight, then we can compare the two on the long track." }),
                )),
            ),
            (
                60 * 7 - 3,
                41,
                Some(obj(
                    "speechRecognitionResultPending",
                    j!({ "partial_text": "One more thing about the cable car, it only runs until" }),
                )),
            ),
            (60 * 7 - 6, 8, None),
        ] {
            let file = self.remote_file(64_000);
            self.post(
                FARID,
                user_sender(FARID),
                ago,
                typed(obj(
                    "messageVoiceNote",
                    j!({
                        "voice_note": obj("voiceNote", j!({
                            "duration": duration, "waveform": wave, "mime_type": "audio/ogg",
                            "speech_recognition_result": result, "voice": json(file),
                        })),
                        "caption": ftext(""),
                        "is_listened": true,
                    }),
                )),
            );
        }

        // --- Grace: several GIFs at once, animated stickers ------------------
        self.add_chat(GRACE, "Grace Okafor", private(GRACE), 2_800, false);
        self.text(GRACE, GRACE, 60 * 4, "Reaction GIFs from the trip, as promised");
        let colours: [([u8; 3], [u8; 3]); GIF_COUNT] = [
            ([240, 200, 80], [240, 110, 60]),
            ([80, 160, 240], [60, 90, 200]),
            ([120, 200, 120], [40, 120, 90]),
            ([230, 120, 180], [150, 70, 200]),
            ([250, 230, 130], [120, 190, 230]),
            ([90, 90, 110], [220, 220, 230]),
        ];
        for (i, (from, to)) in colours.into_iter().enumerate() {
            let thumbnail = self.thumbnail(&format!("gif-thumb-{i}"), 320, 240, from, to);
            let file = self.optional_file(&format!("gif-{i}.mp4"), 600_000);
            self.post(
                GRACE,
                user_sender(if i % 3 == 2 { ME } else { GRACE }),
                60 * 4 - 2 - i as i32,
                typed(obj(
                    "messageAnimation",
                    j!({
                        "animation": obj("animation", j!({
                            "duration": 3, "width": 320, "height": 240,
                            "file_name": format!("gif-{i}.mp4"), "mime_type": "video/mp4",
                            "thumbnail": thumbnail, "animation": json(file),
                            "minithumbnail": Self::minithumbnail(320, 240, from, to),
                        })),
                        "caption": ftext(""),
                    }),
                )),
            );
        }
        for i in 0..2 {
            let name = format!("sticker-anim-{i}.tgs");
            if !self.has_media(&name) {
                continue;
            }
            let file = self.optional_file(&name, 0);
            self.post(
                GRACE,
                user_sender(GRACE),
                60 * 3 - i,
                typed(obj(
                    "messageSticker",
                    j!({
                        "sticker": obj("sticker", j!({
                            "id": int64(4900 + i as i64), "set_id": int64(0), "width": 512, "height": 512,
                            "emoji": "✨",
                            "format": obj("stickerFormatTgs", j!({})),
                            "full_type": obj("stickerFullTypeRegular", j!({})),
                            "sticker": json(file),
                        })),
                    }),
                )),
            );
        }
        if self.has_media("clip.mp4") {
            let thumbnail = self.thumbnail("clip-thumb", 640, 360, [30, 80, 60], [200, 220, 150]);
            let file = self.optional_file("clip.mp4", 0);
            self.post(
                GRACE,
                user_sender(GRACE),
                60 * 2,
                typed(obj(
                    "messageVideo",
                    j!({
                        "video": obj("video", j!({
                            "duration": 5, "width": 640, "height": 360,
                            "file_name": "clip.mp4", "mime_type": "video/mp4",
                            "supports_streaming": true, "thumbnail": thumbnail, "video": json(file),
                        })),
                        "caption": ftext("And one that plays"),
                    }),
                )),
            );
        }
        self.text(GRACE, ME, 60, "The marmot one is going into the group");

        // --- A long history ------------------------------------------------------
        self.add_chat(ARCHIVIST, "Hugo Archive", private(ARCHIVIST), 900, false);
        let phrases = [
            "Day log, entry",
            "Short one",
            "A longer note about the weather on the ridge, the state of the path after the rain and how long the stretch between the two huts really takes with a full pack",
            "Checked the bridge, it holds",
            "Water at the spring is fine",
            "Two lines here:\nthe second one is the important one",
        ];
        for i in 0..LONG_HISTORY {
            let sender = if i % 5 < 3 { ARCHIVIST } else { ME };
            let ago = (LONG_HISTORY - i) as i32 * 7 + 30;
            let body = format!("{} #{}", phrases[i % phrases.len()], i + 1);
            self.text(ARCHIVIST, sender, ago, &body);
        }

        // --- Secret chat with Emma -----------------------------------------------
        self.add_chat(
            SECRET_CHAT,
            "Emma Larsen",
            enums::ChatType::Secret(types::ChatTypeSecret {
                secret_chat_id: SECRET_ID,
                user_id: EMMA,
            }),
            950,
            false,
        );
        if let Some(chat) = self.chats.get_mut(&SECRET_CHAT) {
            chat.message_auto_delete_time = 86400;
            chat.has_protected_content = false;
        }
        self.text(SECRET_CHAT, EMMA, 60 * 3, "Is this the secret one? Nothing here gets forwarded.");
        self.text(SECRET_CHAT, ME, 60 * 3 - 2, "Yes. Send the gate code here.");
        let photo = self.photo("secret", 900, 1200, [60, 60, 70], [160, 150, 170]);
        let m = self.post(
            SECRET_CHAT,
            user_sender(EMMA),
            60 * 3 - 4,
            typed(obj(
                "messagePhoto",
                j!({ "photo": json(photo), "caption": ftext(""), "is_secret": true }),
            )),
        );
        m.self_destruct_type = Some(typed(obj("messageSelfDestructTypeTimer", j!({ "self_destruct_time": 10 }))));
        m.self_destruct_in = 10.0;
        self.post(SECRET_CHAT, user_sender(EMMA), 60 * 3 - 5, typed(obj("messageExpiredPhoto", j!({}))));
        self.text(SECRET_CHAT, ME, 60 * 3 - 8, "Got it, thanks");

        // --- Forum ------------------------------------------------------------------
        self.supergroups.insert(
            FORUM_SUPERGROUP,
            types::Supergroup {
                id: FORUM_SUPERGROUP,
                date: NOW - 86400 * 120,
                status: typed(profile::admin_status()),
                member_count: 318,
                is_forum: true,
                ..zero()
            },
        );
        self.add_chat(
            FORUM_CHAT,
            "Trail Builders",
            enums::ChatType::Supergroup(types::ChatTypeSupergroup {
                supergroup_id: FORUM_SUPERGROUP,
                is_channel: false,
            }),
            6_800,
            false,
        );
        if let Some(chat) = self.chats.get_mut(&FORUM_CHAT) {
            chat.view_as_topics = true;
            chat.unread_count = 4;
        }
        for (ago, topic, sender, body) in [
            (60 * 24 * 30, 4, DARIA, "Snow report thread for the season. Closed now, see you next winter."),
            (60 * 24 * 3, 1, GRACE, "Welcome to the builders' forum. Pick a topic before posting, please."),
            (60 * 24 * 2, 3, BORIS, "Which gloves survive a week of carrying rocks?"),
            (60 * 24 * 2 - 30, 3, CHEN, "Leather palm, anything else is gone in two days."),
            (60 * 20, 2, DARIA, "The washed-out section below the saddle needs three people and a day."),
            (60 * 19, 2, FARID, "I can do Sunday."),
            (60 * 5, 2, GRACE, "Tools are in the hut shed, key is with the warden."),
            (60 * 2, 1, EMMA, "New member here, hello everyone!"),
            (50, 3, ME, "Thanks, ordering a pair."),
            (25, 2, BORIS, "Sunday it is. Meet at eight at the lower car park."),
        ] {
            let m = self.text(FORUM_CHAT, sender, ago, body);
            m.topic_id = Some(enums::MessageTopic::Forum(types::MessageTopicForum { forum_topic_id: topic }));
        }
    }

    /// Updates sent at start-up besides the chats: the secret chat's state and
    /// the prompts the tour asked for.
    pub(super) fn extras_updates(&self) -> Vec<Value> {
        let mut updates = vec![obj("updateSecretChat", j!({ "secret_chat": self.secret_chat() }))];
        if prompt_enabled("session") {
            updates.push(obj(
                "updateUnconfirmedSession",
                j!({
                    "session": obj("unconfirmedSession", j!({
                        "type": obj("sessionTypeDevice", j!({ "session_id": int64(77) })),
                        "date": NOW - 1800, "device_model": "Firefox 133", "location": "Lisbon, Portugal",
                    })),
                    "unconfirmed_session_count": 1,
                }),
            ));
        }
        if prompt_enabled("suggest") {
            updates.push(obj(
                "updateSuggestedActions",
                j!({
                    "added_actions": [
                        obj("suggestedActionCheckPassword", j!({})),
                        obj("suggestedActionEnableArchiveAndMuteNewChats", j!({})),
                    ],
                    "removed_actions": [],
                }),
            ));
        }
        if prompt_enabled("notify") {
            let text = rich(
                "Demo notice: we updated the list of supported trail maps. Nothing changes for your account.",
                &[("Demo notice", enums::TextEntityType::Bold)],
            );
            updates.push(obj(
                "updateServiceNotification",
                j!({ "type": "", "content": obj("messageText", j!({ "text": json(text) })) }),
            ));
        }
        updates
    }

    fn secret_chat(&self) -> Value {
        obj(
            "secretChat",
            j!({
                "id": SECRET_ID, "user_id": EMMA,
                "state": obj("secretChatStateReady", j!({})),
                "is_outbound": true,
                "key_hash": fixtures::base64(&(0u8..36).map(|i| i.wrapping_mul(37).wrapping_add(11)).collect::<Vec<_>>()),
                "layer": 144,
            }),
        )
    }

    fn forum_topic(&self, forum_topic_id: i32) -> Option<Value> {
        let (id, name, colour, general, pinned, closed, unread) =
            *TOPICS.iter().find(|topic| topic.0 == forum_topic_id)?;
        let last = self
            .messages
            .get(&FORUM_CHAT)?
            .iter()
            .rev()
            .find(|m| forum_topic_of(m) == id)?;
        let first_date = self
            .messages
            .get(&FORUM_CHAT)?
            .iter()
            .find(|m| forum_topic_of(m) == id)
            .map(|m| m.date)
            .unwrap_or(NOW);
        Some(obj(
            "forumTopic",
            j!({
                "info": obj("forumTopicInfo", j!({
                    "chat_id": FORUM_CHAT, "forum_topic_id": id, "name": name,
                    "icon": obj("forumTopicIcon", j!({ "color": colour, "custom_emoji_id": int64(0) })),
                    "creation_date": first_date - 60,
                    "creator_id": json(user_sender(DARIA)),
                    "is_general": general, "is_closed": closed,
                })),
                "last_message": json(last),
                "order": int64(last.date as i64 + if pinned { 1_000_000_000_000 } else { 0 }),
                "is_pinned": pinned,
                "unread_count": unread,
                "last_read_inbox_message_id": if unread > 0 { 0 } else { last.id },
                "last_read_outbox_message_id": last.id,
                "notification_settings": json(types::ChatNotificationSettings {
                    use_default_mute_for: true,
                    use_default_sound: true,
                    use_default_show_preview: true,
                    ..zero()
                }),
            }),
        ))
    }

    /// Clears the unread-mention and unread-reaction marks of viewed messages,
    /// as TDLib does, and returns the updates that say so.
    pub(super) fn clear_unread_marks(&mut self, chat_id: i64, ids: &[i64]) -> Vec<Value> {
        let mut updates = Vec::new();
        let Some(chat) = self.chats.get(&chat_id) else {
            return updates;
        };
        let (mut mentions, mut reactions) = (chat.unread_mention_count, chat.unread_reaction_count);
        if let Some(list) = self.messages.get_mut(&chat_id) {
            for message in list.iter_mut().filter(|m| ids.contains(&m.id)) {
                if std::mem::take(&mut message.contains_unread_mention) {
                    mentions = (mentions - 1).max(0);
                    updates.push(obj(
                        "updateMessageMentionRead",
                        j!({ "chat_id": chat_id, "message_id": message.id, "unread_mention_count": mentions }),
                    ));
                }
                if !message.unread_reactions.is_empty() {
                    message.unread_reactions.clear();
                    reactions = (reactions - 1).max(0);
                    updates.push(obj(
                        "updateMessageUnreadReactions",
                        j!({
                            "chat_id": chat_id, "message_id": message.id,
                            "unread_reactions": [], "unread_reaction_count": reactions,
                        }),
                    ));
                }
            }
        }
        if let Some(chat) = self.chats.get_mut(&chat_id) {
            chat.unread_mention_count = mentions;
            chat.unread_reaction_count = reactions;
        }
        updates
    }

    pub(super) fn answer_extras(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        let chat_id = int("chat_id");
        Some(match name {
            "getForumTopics" if chat_id == FORUM_CHAT => {
                let query = string(request, "query");
                let mut topics: Vec<Value> = TOPICS
                    .iter()
                    .filter(|topic| matches_query(query, &[topic.1]))
                    .filter_map(|topic| self.forum_topic(topic.0))
                    .collect();
                topics.sort_by_key(|topic| {
                    std::cmp::Reverse(topic["order"].as_str().and_then(|o| o.parse::<i64>().ok()).unwrap_or(0))
                });
                // One page holds them all; a second request gets nothing.
                if int("offset_date") != 0 || int("offset_forum_topic_id") != 0 {
                    topics.clear();
                }
                Reply::new(obj("forumTopics", j!({ "total_count": TOPICS.len(), "topics": topics })))
            }
            "getForumTopic" if chat_id == FORUM_CHAT => Reply::new(self.forum_topic(int("forum_topic_id") as i32)?),
            "getForumTopicHistory" if chat_id == FORUM_CHAT => {
                let topic = int("forum_topic_id") as i32;
                let list = self.messages.get(&FORUM_CHAT)?;
                messages_reply(window(
                    list.iter().rev().filter(|m| forum_topic_of(m) == topic),
                    int("from_message_id"),
                    int("offset"),
                    int("limit"),
                ))
            }
            "getChatAvailableMessageSenders" if chat_id == GROUP_CHAT => {
                let senders: Vec<Value> = [user_sender(ME), chat_sender(GROUP_CHAT), chat_sender(CHANNEL_CHAT)]
                    .into_iter()
                    .map(|sender| obj("chatMessageSender", j!({ "sender": json(sender), "needs_premium": false })))
                    .collect();
                Reply::new(obj("chatMessageSenders", j!({ "senders": senders })))
            }
            "setChatMessageSender" => {
                let sender: enums::MessageSender = serde_json::from_value(request["message_sender_id"].clone()).ok()?;
                self.chats.get_mut(&chat_id)?.message_sender_id = Some(sender.clone());
                Reply::ok().with_updates(vec![obj(
                    "updateChatMessageSender",
                    j!({ "chat_id": chat_id, "message_sender_id": json(sender) }),
                )])
            }
            "getPollVoters" => {
                let message = self.message(chat_id, int("message_id"))?;
                let enums::MessageContent::MessagePoll(content) = &message.content else {
                    return Some(not_found());
                };
                if content.poll.is_anonymous || content.poll.id != 3 {
                    return Some(Reply::error(400, "Poll is anonymous"));
                }
                let ids = STOVE_VOTERS.get(int("option_id") as usize).copied().unwrap_or_default();
                let voters: Vec<Value> = page(ids, int("offset"), int("limit"))
                    .into_iter()
                    .enumerate()
                    .map(|(i, id)| {
                        obj(
                            "pollVoter",
                            j!({ "voter_id": json(user_sender(id)), "date": NOW - 60 * (14 - i as i32) }),
                        )
                    })
                    .collect();
                Reply::new(obj("pollVoters", j!({ "total_count": ids.len(), "voters": voters })))
            }
            "getChatSponsoredMessages" if chat_id == CHANNEL_CHAT => {
                let text = "Waterproof maps of every marked trail in the range, printed on demand.";
                let photo = self.photo("sponsor", 320, 320, [250, 200, 90], [230, 110, 70]);
                let message = obj(
                    "sponsoredMessage",
                    j!({
                        "message_id": 1, "is_recommended": false, "can_be_reported": true,
                        "content": obj("messageText", j!({ "text": ftext(text) })),
                        "sponsor": obj("advertisementSponsor", j!({
                            "url": "https://example.org/maps", "photo": json(photo), "info": "Example Maps Ltd.",
                        })),
                        "title": "Example Maps", "button_text": "Open Shop",
                        "accent_color_id": 3, "background_custom_emoji_id": int64(0),
                        "additional_info": "Printed in the valley",
                    }),
                );
                Reply::new(obj("sponsoredMessages", j!({ "messages": [message], "messages_between": 0 })))
            }
            "recognizeSpeech" => {
                let message = self.message_mut(chat_id, int("message_id"))?;
                let enums::MessageContent::MessageVoiceNote(content) = &mut message.content else {
                    return Some(Reply::error(400, "Not a voice note"));
                };
                content.voice_note.speech_recognition_result = Some(typed(obj(
                    "speechRecognitionResultText",
                    j!({ "text": "Demo transcription: see you at the car park at eight." }),
                )));
                let update = obj(
                    "updateMessageContent",
                    j!({ "chat_id": chat_id, "message_id": message.id, "new_content": json(&message.content) }),
                );
                Reply::ok().with_updates(vec![update])
            }
            "getSecretChat" if int("secret_chat_id") == SECRET_ID as i64 => Reply::new(self.secret_chat()),
            "removeChatActionBar" => {
                self.chats.get_mut(&chat_id)?.action_bar = None;
                Reply::ok().with_updates(vec![obj("updateChatActionBar", j!({ "chat_id": chat_id }))])
            }
            "getPaymentForm" => {
                let photo = self.photo("invoice", 800, 800, [250, 220, 150], [220, 120, 60]);
                Reply::new(obj(
                    "paymentForm",
                    j!({
                        "id": int64(9001),
                        "seller_bot_user_id": BOT,
                        "product_info": obj("productInfo", j!({
                            "title": "Hut booking, 2 nights",
                            "description": ftext("Two bunks in the upper hut, breakfast included."),
                            "photo": json(photo),
                        })),
                        "type": obj("paymentFormTypeRegular", j!({
                            "invoice": obj("invoice", j!({
                                "currency": "EUR",
                                "price_parts": [
                                    obj("labeledPricePart", j!({ "label": "Two bunks, two nights", "amount": 7600 })),
                                    obj("labeledPricePart", j!({ "label": "Breakfast", "amount": 800 })),
                                ],
                                "max_tip_amount": 2000, "suggested_tip_amounts": [100, 300, 500],
                                "terms_of_service_url": "https://example.org/terms",
                                "is_test": true, "need_name": true, "need_email_address": true,
                            })),
                            "payment_provider_user_id": BOT,
                            "payment_provider": obj("paymentProviderOther", j!({ "url": "https://example.org/pay" })),
                            "can_save_credentials": true,
                        })),
                    }),
                ))
            }
            "createCall" => {
                let call = obj(
                    "call",
                    j!({
                        "id": 9, "unique_id": int64(509), "user_id": int("user_id"),
                        "is_outgoing": true, "is_video": flag(request, "is_video"),
                        "state": obj("callStatePending", j!({ "is_created": true, "is_received": true })),
                    }),
                );
                Reply::new(obj("callId", j!({ "id": 9 }))).with_updates(vec![obj("updateCall", j!({ "call": call }))])
            }
            "discardCall" => {
                let call = obj(
                    "call",
                    j!({
                        "id": int("call_id"), "unique_id": int64(509), "user_id": ALICE, "is_outgoing": true,
                        "state": obj("callStateDiscarded", j!({
                            "reason": obj("callDiscardReasonHungUp", j!({})),
                        })),
                    }),
                );
                Reply::ok().with_updates(vec![obj("updateCall", j!({ "call": call }))])
            }
            "getCloseFriends" => Reply::new(obj("users", j!({ "total_count": 2, "user_ids": [ALICE, DARIA] }))),
            "getDefaultMessageAutoDeleteTime" => Reply::new(obj("messageAutoDeleteTime", j!({ "time": 0 }))),
            "getRecoveryEmailAddress" => {
                Reply::new(obj("recoveryEmailAddress", j!({ "recovery_email_address": "demo@example.org" })))
            }
            _ => return None,
        })
    }
}

pub(super) fn forum_topic_of(message: &types::Message) -> i32 {
    match &message.topic_id {
        Some(enums::MessageTopic::Forum(topic)) => topic.forum_topic_id,
        _ => 0,
    }
}
