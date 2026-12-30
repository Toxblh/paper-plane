//! Reading, sending and changing messages, and the per-chat state around them.

use super::*;

impl World {
    pub(super) fn answer_messages(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        let chat_id = int("chat_id");
        let message_id = int("message_id");
        Some(match name {
            "getChatHistory" => {
                let messages = self.history(chat_id, int("from_message_id"), int("offset"), int("limit"));
                self.schedule_late(&messages);
                messages_reply(messages)
            }
            "getMessage" | "getMessageLocally" => match self.message(chat_id, message_id) {
                Some(message) => Reply::new(json(enums::Message::Message(message.clone()))),
                None => not_found(),
            },
            "getChatPinnedMessage" => {
                match self.messages.get(&chat_id).and_then(|list| list.iter().rev().find(|m| m.is_pinned)) {
                    Some(message) => Reply::new(json(enums::Message::Message(message.clone()))),
                    None => not_found(),
                }
            }
            "getChatMessageByDate" => {
                let date = int("date") as i32;
                match self
                    .messages
                    .get(&chat_id)
                    .and_then(|list| list.iter().rev().find(|m| m.date <= date).or(list.first()))
                {
                    Some(message) => Reply::new(json(enums::Message::Message(message.clone()))),
                    None => not_found(),
                }
            }
            "getMessageProperties" => {
                let message = self.message(chat_id, message_id)?;
                let outgoing = message.is_outgoing;
                let scheduled = message.scheduling_state.is_some();
                let has_text = matches!(message.content, enums::MessageContent::MessageText(_));
                let checklist = matches!(message.content, enums::MessageContent::MessageChecklist(_));
                let has_thread = message
                    .interaction_info
                    .as_ref()
                    .is_some_and(|info| info.reply_info.is_some());
                Reply::new(obj(
                    "messageProperties",
                    j!({
                        "can_be_copied": true,
                        "can_be_deleted_only_for_self": true,
                        "can_be_deleted_for_all_users": outgoing || chat_id > 0,
                        "can_be_edited": outgoing && has_text,
                        "can_be_forwarded": !scheduled,
                        "can_be_pinned": !scheduled,
                        "can_be_replied": !scheduled,
                        "can_be_replied_in_another_chat": !scheduled,
                        "can_be_saved": true,
                        "can_edit_scheduling_state": scheduled,
                        "can_get_link": chat_id < 0,
                        "can_get_message_thread": has_thread,
                        "can_get_read_date": outgoing && chat_id > 0 && chat_id != ME,
                        "can_get_viewers": outgoing && chat_id == GROUP_CHAT,
                        "can_add_tasks": checklist,
                        "can_mark_tasks_as_done": checklist,
                    }),
                ))
            }
            "getChatScheduledMessages" => {
                let mut list = self.scheduled.get(&chat_id).cloned().unwrap_or_default();
                list.reverse();
                messages_reply(list)
            }
            "getMessageThread" => {
                let thread = self.comments.get(&message_id)?;
                let anchor = thread.first()?;
                let info = self
                    .message(chat_id, message_id)
                    .and_then(|m| m.interaction_info.as_ref()?.reply_info.clone());
                Reply::new(obj(
                    "messageThreadInfo",
                    j!({
                        "chat_id": anchor.chat_id,
                        "message_thread_id": anchor.id,
                        "reply_info": info.map(json),
                        "messages": [json(anchor)],
                    }),
                ))
            }
            "getMessageThreadHistory" => {
                let thread = self
                    .comments
                    .values()
                    .find(|thread| thread.first().is_some_and(|a| a.chat_id == chat_id && a.id == message_id))?;
                messages_reply(window(
                    thread.iter().skip(1).rev(),
                    int("from_message_id"),
                    int("offset"),
                    int("limit"),
                ))
            }
            "getSavedMessagesTopicHistory" => {
                let topic = int("saved_messages_topic_id");
                let list = self.messages.get(&ME)?;
                messages_reply(window(
                    list.iter().rev().filter(|m| saved_topic(m) == topic),
                    int("from_message_id"),
                    int("offset"),
                    int("limit"),
                ))
            }
            "loadSavedMessagesTopics" => {
                if std::mem::replace(&mut self.saved_topics_sent, true) {
                    return Some(not_found());
                }
                Reply::ok().with_updates(self.saved_topics_updates())
            }
            "getMessageAddedReactions" => self.added_reactions(chat_id, message_id, &request["reaction_type"]),
            "getMessageViewers" => {
                let viewers: Vec<Value> = [(BORIS, 150), (CHEN, 95), (DARIA, 30)]
                    .into_iter()
                    .map(|(user_id, ago)| obj("messageViewer", j!({ "user_id": user_id, "view_date": NOW - ago * 60 })))
                    .collect();
                Reply::new(obj("messageViewers", j!({ "viewers": viewers })))
            }
            "getMessageReadDate" => Reply::new(obj("messageReadDateRead", j!({ "read_date": NOW - 120 }))),
            "getMessageAvailableReactions" => {
                let reactions = |emojis: &[&str]| -> Vec<Value> {
                    emojis
                        .iter()
                        .map(|emoji| obj("availableReaction", j!({ "type": emoji_reaction_type(emoji) })))
                        .collect()
                };
                Reply::new(obj(
                    "availableReactions",
                    j!({
                        "top_reactions": reactions(&ACTIVE_REACTIONS[..7]),
                        "recent_reactions": reactions(&["👍", "🔥"]),
                        "popular_reactions": reactions(ACTIVE_REACTIONS),
                    }),
                ))
            }
            "getMessageLink" => {
                let username = self.chat_username(chat_id).unwrap_or_else(|| "c/100".into());
                Reply::new(obj(
                    "messageLink",
                    j!({ "link": format!("https://t.me/{username}/{}", message_id / ID_STEP), "is_public": true }),
                ))
            }
            "getMessageLinkInfo" => {
                let message = self.message_for_link(string(request, "url"))?;
                Reply::new(obj(
                    "messageLinkInfo",
                    j!({ "is_public": true, "chat_id": message.chat_id, "message": json(message) }),
                ))
            }
            "getCallbackQueryAnswer" => Reply::new(obj(
                "callbackQueryAnswer",
                j!({ "text": "09:00 clear, 12:00 clear, 15:00 showers, 18:00 rain" }),
            )),
            "translateMessageText" => {
                let text = self
                    .message(chat_id, message_id)
                    .and_then(|m| match &m.content {
                        enums::MessageContent::MessageText(t) => Some(t.text.text.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                Reply::new(json(enums::FormattedText::FormattedText(plain(&format!(
                    "[translated] {text}"
                )))))
            }
            "getLinkPreview" => {
                let text = request["text"]["text"].as_str().unwrap_or_default();
                if !text.contains("example.org") {
                    return Some(not_found());
                }
                Reply::new(json(enums::LinkPreview::LinkPreview(self.trail_link_preview())))
            }
            "getWebPageInstantView" => Reply::new(self.instant_view()),
            "getExternalLinkInfo" => Reply::new(obj(
                "loginUrlInfoOpen",
                j!({ "url": string(request, "link"), "skip_confirmation": false }),
            )),
            "getExternalLink" => Reply::new(obj("httpUrl", j!({ "url": string(request, "link") }))),
            "getInternalLinkType" => {
                Reply::new(obj("internalLinkTypeUnknownDeepLink", j!({ "link": string(request, "link") })))
            }

            "sendMessage" => self.send_message(request),
            "sendMessageAlbum" => self.send_album(request),
            "forwardMessages" => self.forward_messages(request),
            "sendBotStartMessage" => {
                let chat_id = if chat_id == 0 { int("bot_user_id") } else { chat_id };
                self.deliver(chat_id, vec![typed(obj("messageText", j!({ "text": ftext("/start") })))], &Value::Null)
                    .map(|(messages, updates)| {
                        Reply::new(json(enums::Message::Message(messages[0].clone()))).with_updates(updates)
                    })
                    .unwrap_or_else(not_found)
            }
            "editMessageText" | "editMessageCaption" => {
                let new_text: Option<types::FormattedText> = if name == "editMessageText" {
                    serde_json::from_value(request["input_message_content"]["text"].clone()).ok()
                } else {
                    serde_json::from_value(request["caption"].clone()).ok()
                };
                let message = self.message_mut(chat_id, message_id)?;
                let new_text = new_text.unwrap_or_else(|| plain(""));
                match &mut message.content {
                    enums::MessageContent::MessageText(text) => text.text = new_text,
                    enums::MessageContent::MessagePhoto(photo) => photo.caption = new_text,
                    enums::MessageContent::MessageVideo(video) => video.caption = new_text,
                    enums::MessageContent::MessageDocument(document) => document.caption = new_text,
                    enums::MessageContent::MessageAudio(audio) => audio.caption = new_text,
                    enums::MessageContent::MessageAnimation(animation) => animation.caption = new_text,
                    enums::MessageContent::MessageVoiceNote(voice) => voice.caption = new_text,
                    _ => return Some(Reply::error(400, "Message can't be edited")),
                }
                message.edit_date = NOW;
                let message = message.clone();
                let mut updates = vec![
                    obj(
                        "updateMessageContent",
                        j!({ "chat_id": chat_id, "message_id": message_id, "new_content": json(&message.content) }),
                    ),
                    obj(
                        "updateMessageEdited",
                        j!({ "chat_id": chat_id, "message_id": message_id, "edit_date": NOW }),
                    ),
                ];
                if self.messages[&chat_id].last().is_some_and(|m| m.id == message_id) {
                    updates.push(self.last_message_update(chat_id));
                }
                Reply::new(json(enums::Message::Message(message))).with_updates(updates)
            }
            "deleteMessages" => {
                let ids: Vec<i64> = request["message_ids"]
                    .as_array()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                Reply::ok().with_updates(self.delete(chat_id, &ids))
            }
            "deleteChatHistory" => {
                let ids: Vec<i64> = self.messages.get(&chat_id)?.iter().map(|m| m.id).collect();
                Reply::ok().with_updates(self.delete(chat_id, &ids))
            }
            "addMessageReaction" | "removeMessageReaction" | "setMessageReactions" => {
                let emojis: Vec<String> = match name {
                    "setMessageReactions" => request["reaction_types"]
                        .as_array()
                        .map(|types| types.iter().filter_map(|t| t["emoji"].as_str().map(str::to_owned)).collect())
                        .unwrap_or_default(),
                    _ => request["reaction_type"]["emoji"].as_str().map(str::to_owned).into_iter().collect(),
                };
                let message = self.message_mut(chat_id, message_id)?;
                match name {
                    "addMessageReaction" => emojis.iter().for_each(|emoji| set_reaction(message, emoji, true)),
                    "removeMessageReaction" => emojis.iter().for_each(|emoji| set_reaction(message, emoji, false)),
                    _ => {
                        let chosen: Vec<String> = chosen_reactions(message);
                        chosen
                            .iter()
                            .filter(|emoji| !emojis.contains(emoji))
                            .for_each(|emoji| set_reaction(message, emoji, false));
                        emojis.iter().for_each(|emoji| set_reaction(message, emoji, true));
                    }
                }
                let info = message.interaction_info.clone();
                Reply::ok().with_updates(vec![obj(
                    "updateMessageInteractionInfo",
                    j!({ "chat_id": chat_id, "message_id": message_id, "interaction_info": info.map(json) }),
                )])
            }
            "setPollAnswer" => {
                let chosen: Vec<i64> = request["option_ids"]
                    .as_array()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let message = self.message_mut(chat_id, message_id)?;
                let enums::MessageContent::MessagePoll(content) = &mut message.content else {
                    return Some(Reply::ok());
                };
                vote(&mut content.poll, &chosen);
                // `updatePoll` is for bots; a user sees the new votes as new content.
                let content = message.content.clone();
                Reply::ok().with_updates(vec![obj(
                    "updateMessageContent",
                    j!({ "chat_id": chat_id, "message_id": message_id, "new_content": json(content) }),
                )])
            }
            "markChecklistTasksAsDone" => {
                let ids = |key: &str| -> Vec<i64> {
                    request[key]
                        .as_array()
                        .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                        .unwrap_or_default()
                };
                let (done, not_done) = (ids("marked_as_done_task_ids"), ids("marked_as_not_done_task_ids"));
                let message = self.message_mut(chat_id, message_id)?;
                let enums::MessageContent::MessageChecklist(content) = &mut message.content else {
                    return Some(Reply::ok());
                };
                for task in &mut content.list.tasks {
                    if done.contains(&(task.id as i64)) {
                        task.completed_by = Some(user_sender(ME));
                        task.completion_date = NOW;
                    } else if not_done.contains(&(task.id as i64)) {
                        task.completed_by = None;
                        task.completion_date = 0;
                    }
                }
                let content = json(&message.content);
                Reply::ok().with_updates(vec![obj(
                    "updateMessageContent",
                    j!({ "chat_id": chat_id, "message_id": message_id, "new_content": content }),
                )])
            }
            "pinChatMessage" | "unpinChatMessage" => {
                let pin = name == "pinChatMessage";
                self.message_mut(chat_id, message_id)?.is_pinned = pin;
                Reply::ok().with_updates(vec![obj(
                    "updateMessageIsPinned",
                    j!({ "chat_id": chat_id, "message_id": message_id, "is_pinned": pin }),
                )])
            }
            "viewMessages" => {
                let newest = request["message_ids"]
                    .as_array()
                    .and_then(|ids| ids.iter().filter_map(Value::as_i64).max())
                    .unwrap_or_default();
                let unread_after = self
                    .messages
                    .get(&chat_id)?
                    .iter()
                    .filter(|m| m.id > newest && !m.is_outgoing)
                    .count() as i32;
                let viewed: Vec<i64> = request["message_ids"]
                    .as_array()
                    .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                let mut updates = self.clear_unread_marks(chat_id, &viewed);
                let chat = self.chats.get_mut(&chat_id)?;
                if newest <= chat.last_read_inbox_message_id {
                    return Some(Reply::ok().with_updates(updates));
                }
                chat.last_read_inbox_message_id = newest;
                chat.unread_count = unread_after;
                updates.push(obj(
                    "updateChatReadInbox",
                    j!({ "chat_id": chat_id, "last_read_inbox_message_id": newest, "unread_count": unread_after }),
                ));
                Reply::ok().with_updates(updates)
            }
            "toggleChatIsPinned" => {
                let pinned = flag(request, "is_pinned");
                let list: enums::ChatList =
                    serde_json::from_value(request["chat_list"].clone()).unwrap_or(enums::ChatList::Main);
                let chat = self.chats.get_mut(&chat_id)?;
                let position = chat.positions.iter_mut().find(|p| p.list == list)?;
                position.is_pinned = pinned;
                // Pinned chats sort above everything else.
                const PINNED: i64 = 1 << 40;
                position.order = position.order % PINNED + if pinned { PINNED } else { 0 };
                let position = position.clone();
                Reply::ok().with_updates(vec![obj(
                    "updateChatPosition",
                    j!({ "chat_id": chat_id, "position": json(position) }),
                )])
            }
            "toggleChatIsMarkedAsUnread" => {
                let marked = flag(request, "is_marked_as_unread");
                self.chats.get_mut(&chat_id)?.is_marked_as_unread = marked;
                Reply::ok().with_updates(vec![obj(
                    "updateChatIsMarkedAsUnread",
                    j!({ "chat_id": chat_id, "is_marked_as_unread": marked }),
                )])
            }
            "setChatDraftMessage" => {
                let draft: Option<types::DraftMessage> = serde_json::from_value(request["draft_message"].clone()).ok();
                let chat = self.chats.get_mut(&chat_id)?;
                chat.draft_message = draft.clone();
                let positions = chat.positions.clone();
                Reply::ok().with_updates(vec![obj(
                    "updateChatDraftMessage",
                    j!({ "chat_id": chat_id, "draft_message": draft.map(json), "positions": json(positions) }),
                )])
            }
            "setChatNotificationSettings" => {
                let settings: types::ChatNotificationSettings =
                    serde_json::from_value(request["notification_settings"].clone()).ok()?;
                self.chats.get_mut(&chat_id)?.notification_settings = settings.clone();
                Reply::ok().with_updates(vec![obj(
                    "updateChatNotificationSettings",
                    j!({ "chat_id": chat_id, "notification_settings": json(settings) }),
                )])
            }
            "addFileToDownloads" => match self.files.get(&(int("file_id") as i32)) {
                Some(file) => Reply::new(json(enums::File::File(file.clone()))),
                None => not_found(),
            },
            _ => return None,
        })
    }

    fn chat_username(&self, chat_id: i64) -> Option<String> {
        let supergroup_id = match &self.chats.get(&chat_id)?.r#type {
            enums::ChatType::Supergroup(data) => data.supergroup_id,
            _ => return None,
        };
        self.supergroups
            .get(&supergroup_id)?
            .usernames
            .as_ref()?
            .active_usernames
            .first()
            .cloned()
    }

    /// Resolves `https://t.me/<username>/<n>` to the n-th server message.
    fn message_for_link(&self, url: &str) -> Option<&types::Message> {
        let mut parts = url.trim_end_matches('/').rsplit('/');
        let number: i64 = parts.next()?.parse().ok()?;
        let username = parts.next()?;
        let chat_id = *self
            .chats
            .keys()
            .find(|id| self.chat_username(**id).as_deref() == Some(username))?;
        self.message(chat_id, number * ID_STEP)
    }

    // ---- sending ----------------------------------------------------------

    /// Turns `inputMessageContent` into the content the chat would show.
    fn content_from_input(&mut self, input: &Value) -> Result<enums::MessageContent, Reply> {
        let kind = input["@type"].as_str().unwrap_or_default();
        let caption = || {
            let caption = &input["caption"];
            if caption.is_null() { ftext("") } else { caption.clone() }
        };
        let content = match kind {
            "inputMessageText" => {
                let text = input["text"]["text"].as_str().unwrap_or_default();
                let preview = text.contains("example.org").then(|| json(self.trail_link_preview()));
                obj("messageText", j!({ "text": input["text"], "link_preview": preview }))
            }
            "inputMessagePhoto" => {
                let photo = &input["photo"];
                let file = self.input_file(&photo["photo"])?;
                let (width, height) = image_size(&file, photo);
                let size = obj(
                    "photoSize",
                    j!({ "type": "x", "photo": json(file), "width": width, "height": height }),
                );
                obj(
                    "messagePhoto",
                    j!({
                        "photo": obj("photo", j!({ "sizes": [size] })),
                        "caption": caption(),
                        "has_spoiler": input["has_spoiler"].as_bool().unwrap_or_default(),
                        "show_caption_above_media": input["show_caption_above_media"].as_bool().unwrap_or_default(),
                    }),
                )
            }
            "inputMessageDocument" => {
                let file = self.input_file(&input["document"]["document"])?;
                obj(
                    "messageDocument",
                    j!({
                        "document": obj("document", j!({
                            "file_name": file_name(&file), "mime_type": mime_type(&file), "document": json(file),
                        })),
                        "caption": caption(),
                    }),
                )
            }
            "inputMessageVideo" => {
                let video = &input["video"];
                let file = self.input_file(&video["video"])?;
                obj(
                    "messageVideo",
                    j!({
                        "video": obj("video", j!({
                            "duration": video["duration"].as_i64().unwrap_or_default(),
                            "width": video["width"].as_i64().unwrap_or(1280),
                            "height": video["height"].as_i64().unwrap_or(720),
                            "file_name": file_name(&file), "mime_type": mime_type(&file),
                            "supports_streaming": true, "video": json(file),
                        })),
                        "caption": caption(),
                    }),
                )
            }
            "inputMessageAnimation" => {
                let animation = &input["animation"];
                let file = self.input_file(&animation["animation"])?;
                obj(
                    "messageAnimation",
                    j!({
                        "animation": obj("animation", j!({
                            "duration": animation["duration"].as_i64().unwrap_or_default(),
                            "width": animation["width"].as_i64().unwrap_or(480),
                            "height": animation["height"].as_i64().unwrap_or(360),
                            "file_name": file_name(&file), "mime_type": mime_type(&file), "animation": json(file),
                        })),
                        "caption": caption(),
                    }),
                )
            }
            "inputMessageAudio" => {
                let audio = &input["audio"];
                let file = self.input_file(&audio["audio"])?;
                obj(
                    "messageAudio",
                    j!({
                        "audio": obj("audio", j!({
                            "duration": audio["duration"].as_i64().unwrap_or_default(),
                            "title": audio["title"].as_str().unwrap_or_default(),
                            "performer": audio["performer"].as_str().unwrap_or_default(),
                            "file_name": file_name(&file), "mime_type": mime_type(&file), "audio": json(file),
                        })),
                        "caption": caption(),
                    }),
                )
            }
            "inputMessageVoiceNote" => {
                let voice = &input["voice_note"];
                let file = self.input_file(&voice["voice_note"])?;
                obj(
                    "messageVoiceNote",
                    j!({
                        "voice_note": obj("voiceNote", j!({
                            "duration": voice["duration"].as_i64().unwrap_or_default(),
                            "waveform": voice["waveform"].as_str().unwrap_or_default(),
                            "mime_type": "audio/ogg", "voice": json(file),
                        })),
                        "caption": caption(),
                        "is_listened": true,
                    }),
                )
            }
            "inputMessageVideoNote" => {
                let note = &input["video_note"];
                let file = self.input_file(&note["video_note"])?;
                obj(
                    "messageVideoNote",
                    j!({
                        "video_note": obj("videoNote", j!({
                            "duration": note["duration"].as_i64().unwrap_or_default(),
                            "length": note["length"].as_i64().unwrap_or(384),
                            "video": json(file),
                        })),
                    }),
                )
            }
            "inputMessageSticker" => {
                let file = self.input_file(&input["sticker"]["sticker"])?;
                let sticker = self
                    .all_stickers()
                    .find(|s| s.sticker.id == file.id)
                    .cloned()
                    .unwrap_or_else(|| self.stickers[0].clone());
                obj("messageSticker", j!({ "sticker": json(sticker) }))
            }
            "inputMessageLocation" => obj("messageLocation", j!({ "location": input["location"] })),
            "inputMessageVenue" => obj("messageVenue", j!({ "venue": input["venue"] })),
            "inputMessageContact" => obj("messageContact", j!({ "contact": input["contact"] })),
            "inputMessageDice" => obj(
                "messageDice",
                j!({ "emoji": input["emoji"].as_str().unwrap_or("🎲"), "value": 4 }),
            ),
            "inputMessagePoll" => {
                let options: Vec<Value> = input["options"]
                    .as_array()
                    .map(|options| {
                        options
                            .iter()
                            .enumerate()
                            .map(|(i, option)| obj("pollOption", j!({ "id": i.to_string(), "text": option["text"] })))
                            .collect()
                    })
                    .unwrap_or_default();
                let quiz = input["type"]["@type"] == "inputPollTypeQuiz";
                let kind = if quiz {
                    obj("pollTypeQuiz", j!({ "correct_option_ids": input["type"]["correct_option_ids"] }))
                } else {
                    obj("pollTypeRegular", j!({}))
                };
                obj(
                    "messagePoll",
                    j!({
                        "poll": obj("poll", j!({
                            "id": int64(self.next_message_id), "question": input["question"], "options": options,
                            "is_anonymous": input["is_anonymous"].as_bool().unwrap_or(true),
                            "allows_multiple_answers": input["allows_multiple_answers"].as_bool().unwrap_or_default(),
                            "type": kind,
                        })),
                    }),
                )
            }
            "inputMessageChecklist" => {
                let list = &input["checklist"];
                let tasks: Vec<Value> = list["tasks"]
                    .as_array()
                    .map(|tasks| {
                        tasks
                            .iter()
                            .map(|task| obj("checklistTask", j!({ "id": task["id"], "text": task["text"] })))
                            .collect()
                    })
                    .unwrap_or_default();
                obj(
                    "messageChecklist",
                    j!({
                        "list": obj("checklist", j!({
                            "title": list["title"], "tasks": tasks,
                            "others_can_add_tasks": list["others_can_add_tasks"].as_bool().unwrap_or_default(),
                            "can_add_tasks": true,
                            "others_can_mark_tasks_as_done": list["others_can_mark_tasks_as_done"].as_bool().unwrap_or_default(),
                            "can_mark_tasks_as_done": true,
                        })),
                    }),
                )
            }
            // A forward shows the content of the source message (the demo
            // world does not add the "Forwarded from" header).
            "inputMessageForwarded" => {
                let from = input["from_chat_id"].as_i64().unwrap_or_default();
                let id = input["message_id"].as_i64().unwrap_or_default();
                match self.message(from, id) {
                    Some(message) => return Ok(message.content.clone()),
                    None => return Err(Reply::error(404, "Message not found")),
                }
            }
            other => return Err(Reply::error(400, &format!("Demo mode cannot send {other}"))),
        };
        // Whatever the request carried must still be a valid content object.
        schema::validate(&content, "MessageContent").map_err(|e| {
            log::warn!("Demo mode: cannot build content from {kind}: {e}");
            Reply::error(400, "Demo mode cannot build this message")
        })?;
        Ok(typed(content))
    }

    /// The file an `InputFile` refers to; a local path becomes a new file.
    fn input_file(&mut self, input: &Value) -> Result<types::File, Reply> {
        let found = match input["@type"].as_str() {
            Some("inputFileLocal") => {
                let path = std::path::PathBuf::from(input["path"].as_str().unwrap_or_default());
                path.is_file().then(|| self.local_file(&path))
            }
            Some("inputFileId") => self.files.get(&(input["id"].as_i64().unwrap_or_default() as i32)).cloned(),
            Some("inputFileRemote") => {
                let id = input["id"].as_str().unwrap_or_default();
                self.files.values().find(|f| f.remote.id == id).cloned()
            }
            _ => None,
        };
        found.ok_or_else(|| Reply::error(400, "File not found"))
    }

    fn send_message(&mut self, request: &Value) -> Reply {
        let content = match self.content_from_input(&request["input_message_content"]) {
            Ok(content) => content,
            Err(reply) => return reply,
        };
        match self.deliver(int(request, "chat_id"), vec![content], request) {
            Some((messages, updates)) => {
                Reply::new(json(enums::Message::Message(messages[0].clone()))).with_updates(updates)
            }
            None => not_found(),
        }
    }

    fn send_album(&mut self, request: &Value) -> Reply {
        let mut contents = Vec::new();
        for input in request["input_message_contents"].as_array().into_iter().flatten() {
            match self.content_from_input(input) {
                Ok(content) => contents.push(content),
                Err(reply) => return reply,
            }
        }
        match self.deliver(int(request, "chat_id"), contents, request) {
            Some((messages, updates)) => messages_reply(messages).with_updates(updates),
            None => not_found(),
        }
    }

    fn forward_messages(&mut self, request: &Value) -> Reply {
        let from_chat_id = int(request, "from_chat_id");
        let originals: Vec<types::Message> = request["message_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| self.message(from_chat_id, id.as_i64()?).cloned())
            .collect();
        if originals.is_empty() {
            return not_found();
        }
        let as_copy = flag(request, "send_copy");
        let contents = originals.iter().map(|m| m.content.clone()).collect();
        let Some((mut messages, mut updates)) = self.deliver(int(request, "chat_id"), contents, request) else {
            return not_found();
        };
        if !as_copy {
            // `deliver` announced the messages without their origin; patch the
            // stored ones and say so again.
            updates.clear();
            for (message, original) in messages.iter_mut().zip(&originals) {
                let origin = match (&original.forward_info, &original.sender_id) {
                    (Some(info), _) => info.origin.clone(),
                    (None, enums::MessageSender::User(user)) => enums::MessageOrigin::User(types::MessageOriginUser {
                        sender_user_id: user.user_id,
                    }),
                    (None, enums::MessageSender::Chat(chat)) => {
                        enums::MessageOrigin::Channel(types::MessageOriginChannel {
                            chat_id: chat.chat_id,
                            message_id: original.id,
                            ..zero()
                        })
                    }
                };
                message.forward_info = Some(types::MessageForwardInfo {
                    origin,
                    date: original.date,
                    ..zero()
                });
                if let Some(stored) = self.message_mut(message.chat_id, message.id) {
                    stored.forward_info = message.forward_info.clone();
                }
                updates.push(json(enums::Update::NewMessage(types::UpdateNewMessage {
                    message: message.clone(),
                })));
            }
            updates.push(self.last_message_update(int(request, "chat_id")));
        }
        messages_reply(messages).with_updates(updates)
    }

    /// Stores outgoing messages and returns them with the updates TDLib would
    /// send: each message first appears as pending under a temporary id, then
    /// `updateMessageSendSucceeded` gives it its server id. Several contents
    /// form an album. `request` supplies `reply_to` and the send options.
    pub(super) fn deliver(
        &mut self,
        chat_id: i64,
        contents: Vec<enums::MessageContent>,
        request: &Value,
    ) -> Option<(Vec<types::Message>, Vec<Value>)> {
        if !self.chats.contains_key(&chat_id) || contents.is_empty() {
            return None;
        }
        let reply_to = request["reply_to"]["message_id"].as_i64().map(|message_id| {
            enums::MessageReplyTo::Message(types::MessageReplyToMessage {
                chat_id,
                message_id,
                ..zero()
            })
        });
        let scheduling: Option<enums::MessageSchedulingState> =
            serde_json::from_value(request["options"]["scheduling_state"].clone()).ok();
        let album_id = if contents.len() > 1 { self.next_message_id } else { 0 };
        let topic_id = (chat_id == ME).then_some(enums::MessageTopic::SavedMessages(
            types::MessageTopicSavedMessages {
                saved_messages_topic_id: ME,
            },
        ));
        // A message sent into a forum topic stays in it.
        let topic_id = match request["topic_id"]["forum_topic_id"].as_i64() {
            Some(forum_topic_id) if chat_id == extras::FORUM_CHAT => {
                Some(enums::MessageTopic::Forum(types::MessageTopicForum {
                    forum_topic_id: forum_topic_id as i32,
                }))
            }
            _ => topic_id,
        };

        let mut sent = Vec::new();
        let mut updates = Vec::new();
        for content in contents {
            if let Some(state) = &scheduling {
                let id = self.next_message_id + 1;
                self.next_message_id += ID_STEP;
                let date = match state {
                    enums::MessageSchedulingState::SendAtDate(at) => at.send_date,
                    _ => NOW,
                };
                let message = types::Message {
                    id,
                    sender_id: user_sender(ME),
                    chat_id,
                    is_outgoing: true,
                    can_be_saved: true,
                    date,
                    scheduling_state: Some(state.clone()),
                    reply_to: reply_to.clone(),
                    media_album_id: album_id,
                    content,
                    ..zero()
                };
                self.scheduled.entry(chat_id).or_default().push(message.clone());
                updates.push(json(enums::Update::NewMessage(types::UpdateNewMessage {
                    message: message.clone(),
                })));
                sent.push(message);
                continue;
            }
            let message = self.post(chat_id, user_sender(ME), 0, content);
            message.reply_to = reply_to.clone();
            message.media_album_id = album_id;
            message.topic_id = topic_id.clone();
            let message = message.clone();
            let mut pending = message.clone();
            pending.id = message.id + 1;
            pending.sending_state = Some(enums::MessageSendingState::Pending(zero()));
            updates.push(json(enums::Update::NewMessage(types::UpdateNewMessage {
                message: pending.clone(),
            })));
            updates.push(obj(
                "updateMessageSendSucceeded",
                j!({ "message": json(&message), "old_message_id": pending.id }),
            ));
            sent.push(pending);
        }
        if scheduling.is_some() {
            self.scheduled.get_mut(&chat_id)?.sort_by_key(|m| m.date);
            self.chats.get_mut(&chat_id)?.has_scheduled_messages = true;
            updates.push(obj(
                "updateChatHasScheduledMessages",
                j!({ "chat_id": chat_id, "has_scheduled_messages": true }),
            ));
        } else {
            let last_id = self.messages[&chat_id].last()?.id;
            self.chats.get_mut(&chat_id)?.last_read_outbox_message_id = last_id;
            updates.push(self.last_message_update(chat_id));
        }
        Some((sent, updates))
    }

    fn delete(&mut self, chat_id: i64, ids: &[i64]) -> Vec<Value> {
        if let Some(list) = self.messages.get_mut(&chat_id) {
            list.retain(|m| !ids.contains(&m.id));
        }
        let mut updates = vec![obj(
            "updateDeleteMessages",
            j!({ "chat_id": chat_id, "message_ids": ids, "is_permanent": true }),
        )];
        if let Some(list) = self.scheduled.get_mut(&chat_id) {
            list.retain(|m| !ids.contains(&m.id));
            if list.is_empty() && self.chats.get(&chat_id).is_some_and(|c| c.has_scheduled_messages) {
                if let Some(chat) = self.chats.get_mut(&chat_id) {
                    chat.has_scheduled_messages = false;
                }
                updates.push(obj(
                    "updateChatHasScheduledMessages",
                    j!({ "chat_id": chat_id, "has_scheduled_messages": false }),
                ));
            }
        }
        updates.push(self.last_message_update(chat_id));
        updates
    }

    // ---- reactions, topics, comments --------------------------------------

    fn added_reactions(&self, chat_id: i64, message_id: i64, filter: &Value) -> Reply {
        let Some(message) = self.message(chat_id, message_id) else {
            return not_found();
        };
        let wanted = filter["emoji"].as_str();
        // Whoever else is in the chat, in a fixed order.
        let others: Vec<i64> = match chat_id {
            GROUP_CHAT => vec![BORIS, CHEN, DARIA, ALICE],
            id if id > 0 => vec![id],
            _ => vec![ALICE, BORIS, CHEN, DARIA, EMMA, FARID, GRACE],
        };
        let mut added = Vec::new();
        let reactions = message
            .interaction_info
            .iter()
            .flat_map(|info| info.reactions.iter())
            .flat_map(|reactions| reactions.reactions.iter());
        for reaction in reactions {
            let enums::ReactionType::Emoji(kind) = &reaction.r#type else {
                continue;
            };
            if wanted.is_some_and(|emoji| emoji != kind.emoji) {
                continue;
            }
            let mut senders: Vec<i64> = Vec::new();
            if reaction.is_chosen {
                senders.push(ME);
            }
            senders.extend(others.iter().cycle().skip(added.len()).take(others.len()));
            for (i, user_id) in senders.into_iter().take(reaction.total_count.min(8) as usize).enumerate() {
                added.push(obj(
                    "addedReaction",
                    j!({
                        "type": json(&reaction.r#type),
                        "sender_id": json(user_sender(user_id)),
                        "is_outgoing": user_id == ME,
                        "date": NOW - 60 * (5 + 7 * (added.len() + i) as i32),
                    }),
                ));
            }
        }
        Reply::new(obj(
            "addedReactions",
            j!({ "total_count": added.len(), "reactions": added }),
        ))
    }

    fn saved_topics_updates(&self) -> Vec<Value> {
        let Some(list) = self.messages.get(&ME) else {
            return Vec::new();
        };
        let mut topics: Vec<i64> = Vec::new();
        for message in list.iter().rev() {
            let topic = saved_topic(message);
            if !topics.contains(&topic) {
                topics.push(topic);
            }
        }
        let mut updates = vec![obj("updateSavedMessagesTopicCount", j!({ "topic_count": topics.len() }))];
        for (i, topic) in topics.iter().enumerate() {
            let kind = if *topic == ME {
                obj("savedMessagesTopicTypeMyNotes", j!({}))
            } else {
                obj("savedMessagesTopicTypeSavedFromChat", j!({ "chat_id": topic }))
            };
            let last = list.iter().rev().find(|m| saved_topic(m) == *topic);
            updates.push(obj(
                "updateSavedMessagesTopic",
                j!({
                    "topic": obj("savedMessagesTopic", j!({
                        "id": topic,
                        "type": kind,
                        "is_pinned": *topic == ME,
                        "order": int64(10_000 - i as i64),
                        "last_message": last.map(json),
                    })),
                }),
            ));
        }
        updates
    }

    /// Comments under the newest text post of the channel, kept in the linked
    /// group but outside its visible history.
    pub(super) fn populate_comments(&mut self) {
        let Some(post) = self
            .messages
            .get(&CHANNEL_CHAT)
            .and_then(|list| list.iter().rev().find(|m| matches!(m.content, enums::MessageContent::MessageText(_))))
            .cloned()
        else {
            return;
        };
        let mut next_id = 500 * ID_STEP;
        let mut make = |sender: enums::MessageSender, ago: i32, content: enums::MessageContent| {
            let id = next_id;
            next_id += ID_STEP;
            types::Message {
                id,
                is_outgoing: matches!(&sender, enums::MessageSender::User(u) if u.user_id == ME),
                sender_id: sender,
                chat_id: GROUP_CHAT,
                can_be_saved: true,
                date: NOW - ago * 60,
                content,
                ..zero()
            }
        };
        let text = |body: &str| {
            enums::MessageContent::MessageText(types::MessageText {
                text: plain(body),
                ..zero()
            })
        };
        let mut anchor = make(chat_sender(CHANNEL_CHAT), 95, post.content.clone());
        anchor.forward_info = Some(types::MessageForwardInfo {
            origin: enums::MessageOrigin::Channel(types::MessageOriginChannel {
                chat_id: CHANNEL_CHAT,
                message_id: post.id,
                ..zero()
            }),
            date: post.date,
            ..zero()
        });
        let anchor_id = anchor.id;
        let mut thread = vec![anchor];
        for (sender, ago, body) in [
            (BORIS, 90, "Showers from 15:00 means we turn around at the saddle, right?"),
            (DARIA, 84, "Yes. Summit by 13:00 or we skip it."),
            (CHEN, 70, "I'll bring the spare rain covers"),
            (ME, 62, "Thanks for the heads-up!"),
        ] {
            let mut comment = make(user_sender(sender), ago, text(body));
            comment.reply_to = Some(enums::MessageReplyTo::Message(types::MessageReplyToMessage {
                chat_id: GROUP_CHAT,
                message_id: anchor_id,
                ..zero()
            }));
            comment.topic_id = Some(enums::MessageTopic::Thread(types::MessageTopicThread {
                message_thread_id: anchor_id,
            }));
            thread.push(comment);
        }
        let reply_info = types::MessageReplyInfo {
            reply_count: thread.len() as i32 - 1,
            recent_replier_ids: vec![user_sender(ME), user_sender(CHEN), user_sender(DARIA)],
            last_message_id: thread.last().map(|m| m.id).unwrap_or_default(),
            last_read_inbox_message_id: thread.last().map(|m| m.id).unwrap_or_default(),
            ..zero()
        };
        if let Some(message) = self.message_mut(CHANNEL_CHAT, post.id) {
            match &mut message.interaction_info {
                Some(info) => info.reply_info = Some(reply_info),
                None => {
                    message.interaction_info = Some(types::MessageInteractionInfo {
                        reply_info: Some(reply_info),
                        ..zero()
                    })
                }
            }
        }
        self.comments.insert(post.id, thread);
    }

    pub(super) fn trail_link_preview(&self) -> types::LinkPreview {
        types::LinkPreview {
            url: "https://example.org/trails/ridge-loop".into(),
            display_url: "example.org/trails/ridge-loop".into(),
            site_name: "Example Trails".into(),
            title: "Ridge Loop — 14.5 km day hike".into(),
            description: plain(
                "A moderate loop with one long climb, open ridge walking and a descent through beech forest.",
            ),
            instant_view_version: 2,
            ..zero()
        }
    }

    /// The Instant View page behind the trail link.
    fn instant_view(&mut self) -> Value {
        let plain_text = |text: &str| obj("richTextPlain", j!({ "text": text }));
        let paragraph = |text: &str| obj("pageBlockParagraph", j!({ "text": plain_text(text) }));
        let photo = self.photo("trail", 1280, 853, [38, 110, 82], [222, 196, 120]);
        let items: Vec<Value> = [
            "Distance: 14.5 km",
            "Ascent: 620 m",
            "Time: about five hours with stops",
            "Water: one spring at kilometre 6",
        ]
        .into_iter()
        .map(|item| obj("pageBlockListItem", j!({ "label": "•", "blocks": [paragraph(item)] })))
        .collect();
        let blocks = vec![
            obj("pageBlockTitle", j!({ "title": plain_text("Ridge Loop — 14.5 km day hike") })),
            obj(
                "pageBlockAuthorDate",
                j!({ "author": plain_text("Example Trails"), "publish_date": NOW - 86400 * 40 }),
            ),
            obj(
                "pageBlockPhoto",
                j!({
                    "photo": json(photo),
                    "caption": obj("pageBlockCaption", j!({
                        "text": plain_text("The ridge seen from the saddle"),
                        "credit": plain_text("Photo: A. Freeman"),
                    })),
                }),
            ),
            paragraph(
                "A moderate loop with one long climb, open ridge walking and a descent through beech forest. \
                 The path is waymarked throughout and stays below the snow line from June to October.",
            ),
            obj("pageBlockHeader", j!({ "header": plain_text("At a glance") })),
            obj("pageBlockList", j!({ "items": items })),
            obj("pageBlockSubheader", j!({ "subheader": plain_text("The climb") })),
            obj(
                "pageBlockParagraph",
                j!({
                    "text": obj("richTexts", j!({
                        "texts": [
                            plain_text("From the station the trail follows the stream for two kilometres, then "),
                            obj("richTextBold", j!({ "text": plain_text("climbs steeply") })),
                            plain_text(" through larch forest to the saddle."),
                        ],
                    })),
                }),
            ),
            obj(
                "pageBlockBlockQuote",
                j!({
                    "blocks": [paragraph("Start early: afternoon showers are the rule on this ridge, not the exception.")],
                    "credit": plain_text("Hut warden"),
                }),
            ),
            obj("pageBlockDivider", j!({})),
            obj(
                "pageBlockPreformatted",
                j!({ "text": plain_text("km  0.0  station      1 120 m\nkm  6.1  saddle       1 610 m\nkm  8.4  summit       1 740 m") }),
            ),
            obj("pageBlockFooter", j!({ "footer": plain_text("Example Trails, a made-up site") })),
        ];
        obj(
            "webPageInstantView",
            j!({ "blocks": blocks, "view_count": 1840, "version": 2, "is_full": true }),
        )
    }
}

pub(super) const ACTIVE_REACTIONS: &[&str] = &[
    "👍", "❤", "🔥", "🎉", "😁", "😮", "😢", "🙏", "👏", "🤔", "👎", "🤩", "💯", "👌", "🤣", "🥰",
];

pub(super) fn emoji_reaction_type(emoji: &str) -> Value {
    obj("reactionTypeEmoji", j!({ "emoji": emoji }))
}

/// The Saved Messages topic a message of the own chat belongs to.
fn saved_topic(message: &types::Message) -> i64 {
    match &message.topic_id {
        Some(enums::MessageTopic::SavedMessages(topic)) => topic.saved_messages_topic_id,
        _ => ME,
    }
}

fn chosen_reactions(message: &types::Message) -> Vec<String> {
    message
        .interaction_info
        .iter()
        .flat_map(|info| info.reactions.iter())
        .flat_map(|reactions| reactions.reactions.iter())
        .filter(|reaction| reaction.is_chosen)
        .filter_map(|reaction| match &reaction.r#type {
            enums::ReactionType::Emoji(kind) => Some(kind.emoji.clone()),
            _ => None,
        })
        .collect()
}

/// Adds or removes the own reaction `emoji`, keeping the counters right.
pub(super) fn set_reaction(message: &mut types::Message, emoji: &str, chosen: bool) {
    let info = message.interaction_info.get_or_insert_with(zero);
    let reactions = info.reactions.get_or_insert_with(zero);
    let position = reactions
        .reactions
        .iter()
        .position(|r| matches!(&r.r#type, enums::ReactionType::Emoji(kind) if kind.emoji == emoji));
    match (position, chosen) {
        (Some(i), true) => {
            let reaction = &mut reactions.reactions[i];
            if !reaction.is_chosen {
                reaction.is_chosen = true;
                reaction.total_count += 1;
            }
        }
        (Some(i), false) => {
            let reaction = &mut reactions.reactions[i];
            if reaction.is_chosen {
                reaction.is_chosen = false;
                reaction.total_count -= 1;
            }
            if reaction.total_count <= 0 {
                reactions.reactions.remove(i);
            }
        }
        (None, true) => reactions.reactions.push(reaction(emoji, 1, true)),
        (None, false) => {}
    }
}

/// Replaces the own vote in a poll and recomputes counts and percentages.
pub(super) fn vote(poll: &mut types::Poll, chosen: &[i64]) {
    let was_voter = poll.options.iter().any(|o| o.is_chosen);
    for (i, option) in poll.options.iter_mut().enumerate() {
        let now = chosen.contains(&(i as i64));
        if option.is_chosen != now {
            option.voter_count += if now { 1 } else { -1 };
            option.is_chosen = now;
        }
    }
    poll.total_voter_count += !chosen.is_empty() as i32 - was_voter as i32;
    poll.can_see_results = true;
    let total: i32 = poll.options.iter().map(|o| o.voter_count).sum();
    for option in &mut poll.options {
        option.vote_percentage = if total > 0 {
            (option.voter_count * 100 + total / 2) / total
        } else {
            0
        };
    }
}

fn file_name(file: &types::File) -> String {
    std::path::Path::new(&file.local.path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into())
}

fn mime_type(file: &types::File) -> &'static str {
    let extension = std::path::Path::new(&file.local.path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" => "audio/mp4",
        "pdf" => "application/pdf",
        "txt" | "md" => "text/plain",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// The pixel size of a photo being sent: what the request says, else what the
/// file says, else a guess.
fn image_size(file: &types::File, input: &Value) -> (i64, i64) {
    let stated = (
        input["width"].as_i64().unwrap_or_default(),
        input["height"].as_i64().unwrap_or_default(),
    );
    if stated.0 > 0 && stated.1 > 0 {
        return stated;
    }
    image::image_dimensions(&file.local.path)
        .map(|(w, h)| (w as i64, h as i64))
        .unwrap_or((1280, 960))
}
