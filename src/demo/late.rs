//! A chat whose messages change their height some time after the history
//! page they came with was served, as real ones do: a link preview that
//! TDLib delivers after the text, a photo that turns out to have another
//! shape, an album member that is replaced, reactions that arrive, an edit
//! that makes a short text long. Every such change is an update pushed from
//! a timer thread, 0.3 to 1.8 s after `getChatHistory` answered with the
//! message, so the rows are being scrolled when they grow.
//!
//! It is the test of what the history does with its scroll position while
//! rows above, on and below the screen resize (docs/dev-touch-rig.md).
//! Each message changes once per run; the world then holds its final form.

use std::time::Duration;

use super::*;

pub(super) const LATELAB: i64 = 15;
/// Messages of the chat (an album counts as its members).
pub(super) const LATE_MESSAGES: usize = 700;

/// What arrives late for one message.
pub(super) enum Late {
    Content(enums::MessageContent),
    /// The content, as an edit.
    Edit(enums::MessageContent),
    Reactions,
}

impl World {
    pub(super) fn populate_late_lab(&mut self) {
        use enums::TextEntityType as E;
        let private = |user_id| enums::ChatType::Private(types::ChatTypePrivate { user_id });

        self.add_user(LATELAB, "Lena", "Latecomer", "lena_late", false);
        self.add_chat(LATELAB, "Lena Latecomer", private(LATELAB), 870, false);

        // A few pictures, shared by all the messages: a wide one that a late
        // update replaces by a tall one, and the reverse.
        let wide = self.photo("late-wide", 1200, 500, [40, 90, 150], [190, 220, 240]);
        let tall = self.photo("late-tall", 900, 1200, [150, 70, 50], [240, 210, 150]);
        let square = self.photo("late-square", 1000, 1000, [70, 130, 80], [220, 230, 160]);
        let card = self.photo("late-card", 1280, 720, [90, 60, 140], [230, 180, 220]);
        let photo_content = |photo: &types::Photo, caption: &str| -> enums::MessageContent {
            typed(obj("messagePhoto", j!({ "photo": json(photo.clone()), "caption": ftext(caption) })))
        };
        let link_text = |n: usize| {
            rich(
                &format!("Stage {n} is described at https://example.org/trails/ridge-loop"),
                &[("https://example.org/trails/ridge-loop", E::Url)],
            )
        };
        let mut preview = self.trail_link_preview();
        preview.r#type = typed(obj("linkPreviewTypeArticle", j!({ "photo": json(card) })));

        let mut album_id = 15_000;
        let mut n = 0;
        while n < LATE_MESSAGES {
            let ago = (LATE_MESSAGES - n) as i32 * 9 + 20;
            let sender = if n % 4 == 3 { ME } else { LATELAB };
            match n % 10 {
                // A link whose preview comes after the text.
                0 => {
                    let text = link_text(n);
                    let id = self
                        .post(
                            LATELAB,
                            user_sender(sender),
                            ago,
                            enums::MessageContent::MessageText(types::MessageText { text: text.clone(), ..zero() }),
                        )
                        .id;
                    self.late.insert(
                        (LATELAB, id),
                        Late::Content(enums::MessageContent::MessageText(types::MessageText {
                            text,
                            link_preview: Some(preview.clone()),
                            ..zero()
                        })),
                    );
                }
                // A photo that changes its shape: wide to tall, tall to wide.
                2 => {
                    let (first, then) = if n % 20 == 2 { (&wide, &tall) } else { (&tall, &wide) };
                    let id = self.post(LATELAB, user_sender(sender), ago, photo_content(first, "")).id;
                    self.late
                        .insert((LATELAB, id), Late::Content(photo_content(then, "")));
                }
                // An album of three, one member of which is replaced.
                4 => {
                    album_id += 1;
                    for (i, photo) in [&square, &wide, &tall].into_iter().enumerate() {
                        let caption = if i == 0 { "Three from that day" } else { "" };
                        let m = self.post(LATELAB, user_sender(sender), ago, photo_content(photo, caption));
                        m.media_album_id = album_id;
                        let id = m.id;
                        if i == 1 {
                            self.late
                                .insert((LATELAB, id), Late::Content(photo_content(&tall, "")));
                        }
                    }
                    n += 2;
                }
                // Reactions that arrive.
                7 => {
                    let id = self.text(LATELAB, sender, ago, &format!("Note {n}: the hut is open until October")).id;
                    self.late.insert((LATELAB, id), Late::Reactions);
                }
                // A short text edited into a long one.
                8 => {
                    let id = self.text(LATELAB, sender, ago, &format!("Note {n}: wait")).id;
                    let long = format!(
                        "Note {n}: wait, the upper route is closed after the rockfall. Take the left bank to the \
                         second larch, cross at the ford and keep to the cairns from there; it adds an hour, \
                         and there is no water before the saddle, so fill up at the spring."
                    );
                    self.late.insert(
                        (LATELAB, id),
                        Late::Edit(enums::MessageContent::MessageText(types::MessageText {
                            text: plain(&long),
                            ..zero()
                        })),
                    );
                }
                _ => {
                    let body = match n % 3 {
                        0 => format!("Note {n}"),
                        1 => format!("Note {n}: checked the bridge, it holds, and the water at the spring is fine"),
                        _ => format!("Note {n}: two lines here,\nthe second one is the important one"),
                    };
                    self.text(LATELAB, sender, ago, &body);
                }
            }
            n += 1;
        }
    }

    /// Called with a page of history that is about to be answered: what is
    /// late for its messages is applied to the world now and sent as updates
    /// later, from a thread. The page itself still has the early form.
    pub(super) fn schedule_late(&mut self, messages: &[types::Message]) {
        // Without the mock nothing would receive the updates (unit tests).
        if self.late.is_empty() || !tdlib::mock::is_installed() {
            return;
        }
        let client_id = self.client_id;
        let mut due: Vec<(u64, Vec<Value>)> = Vec::new();
        for message in messages {
            let Some(late) = self.late.remove(&(message.chat_id, message.id)) else {
                continue;
            };
            let (chat_id, message_id) = (message.chat_id, message.id);
            // Spread over a second and a half, the same for every run.
            let delay_ms = 300 + (message_id / ID_STEP) as u64 * 373 % 1500;
            let Some(stored) = self.message_mut(chat_id, message_id) else {
                continue;
            };
            let content_update = |content: &enums::MessageContent| {
                obj(
                    "updateMessageContent",
                    j!({ "chat_id": chat_id, "message_id": message_id, "new_content": json(content) }),
                )
            };
            let updates = match late {
                Late::Content(content) => {
                    stored.content = content;
                    vec![content_update(&stored.content)]
                }
                Late::Edit(content) => {
                    stored.content = content;
                    stored.edit_date = NOW;
                    vec![
                        content_update(&stored.content),
                        obj(
                            "updateMessageEdited",
                            j!({ "chat_id": chat_id, "message_id": message_id, "edit_date": NOW }),
                        ),
                    ]
                }
                Late::Reactions => {
                    for (emoji, count) in [("👍", 3), ("🔥", 1), ("❤", 2)] {
                        let info = stored.interaction_info.get_or_insert_with(zero);
                        let reactions = info.reactions.get_or_insert_with(zero);
                        reactions.reactions.push(reaction(emoji, count, false));
                    }
                    vec![obj(
                        "updateMessageInteractionInfo",
                        j!({
                            "chat_id": chat_id, "message_id": message_id,
                            "interaction_info": stored.interaction_info.clone().map(json),
                        }),
                    )]
                }
            };
            let updates: Vec<Value> = updates
                .into_iter()
                .filter(|update| match schema::validate(update, "Update") {
                    Ok(()) => true,
                    Err(e) => {
                        log::error!("Demo mode: dropped a bad late update: {e}");
                        false
                    }
                })
                .collect();
            due.push((delay_ms, updates));
        }
        if due.is_empty() {
            return;
        }
        due.sort_by_key(|(delay_ms, _)| *delay_ms);
        std::thread::spawn(move || {
            let mut slept = 0;
            for (delay_ms, updates) in due {
                std::thread::sleep(Duration::from_millis(delay_ms - slept));
                slept = delay_ms;
                for update in updates {
                    tdlib::mock::push_update(client_id, update);
                }
            }
        });
    }
}
