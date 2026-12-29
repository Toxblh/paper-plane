//! Search: chats, messages, shared media, calls and downloads.

use super::*;

/// Does `content` belong under a `searchMessagesFilter*`?
pub(super) fn matches_filter(message: &types::Message, filter: &str) -> bool {
    use enums::MessageContent as C;
    let content = &message.content;
    match filter.trim_start_matches("searchMessagesFilter") {
        "" | "Empty" => true,
        "Animation" => matches!(content, C::MessageAnimation(_)),
        "Audio" => matches!(content, C::MessageAudio(_)),
        "Document" => matches!(content, C::MessageDocument(_)),
        "Photo" => matches!(content, C::MessagePhoto(_)),
        "Video" => matches!(content, C::MessageVideo(_)),
        "PhotoAndVideo" => matches!(content, C::MessagePhoto(_) | C::MessageVideo(_)),
        "VoiceNote" => matches!(content, C::MessageVoiceNote(_)),
        "VideoNote" => matches!(content, C::MessageVideoNote(_)),
        "VoiceAndVideoNote" => matches!(content, C::MessageVoiceNote(_) | C::MessageVideoNote(_)),
        "Poll" => matches!(content, C::MessagePoll(_)),
        "Url" => match content {
            C::MessageText(text) => text.text.entities.iter().any(|e| {
                matches!(e.r#type, enums::TextEntityType::Url | enums::TextEntityType::TextUrl(_))
            }),
            _ => false,
        },
        "ChatPhoto" => matches!(content, C::MessageChatChangePhoto(_)),
        "Pinned" => message.is_pinned,
        "UnreadMention" => message.contains_unread_mention,
        "UnreadReaction" => !message.unread_reactions.is_empty(),
        // Plain mentions, unread poll votes and failed sends: the demo has none.
        _ => false,
    }
}

/// The text a query is matched against.
pub(super) fn searchable_text(message: &types::Message) -> String {
    use enums::MessageContent as C;
    match &message.content {
        C::MessageText(c) => c.text.text.clone(),
        C::MessagePhoto(c) => c.caption.text.clone(),
        C::MessageVideo(c) => c.caption.text.clone(),
        C::MessageAnimation(c) => c.caption.text.clone(),
        C::MessageVoiceNote(c) => c.caption.text.clone(),
        C::MessageAudio(c) => format!("{} {} {}", c.audio.title, c.audio.performer, c.caption.text),
        C::MessageDocument(c) => format!("{} {}", c.document.file_name, c.caption.text),
        C::MessagePoll(c) => c.poll.question.text.clone(),
        C::MessageVenue(c) => format!("{} {}", c.venue.title, c.venue.address),
        C::MessageGame(c) => c.game.title.clone(),
        C::MessageInvoice(c) => c.product_info.title.clone(),
        C::MessageChecklist(c) => c.list.title.text.clone(),
        C::MessagePaidMedia(c) => c.caption.text.clone(),
        _ => String::new(),
    }
}

impl World {
    pub(super) fn answer_search(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        Some(match name {
            "searchChatMessages" => {
                let chat_id = int("chat_id");
                let list = self.messages.get(&chat_id)?;
                let filter = request["filter"]["@type"].as_str().unwrap_or_default();
                let query = string(request, "query");
                let sender = &request["sender_id"];
                let topic = request["topic_id"]["saved_messages_topic_id"].as_i64();
                let matching: Vec<&types::Message> = list
                    .iter()
                    .rev()
                    .filter(|m| matches_filter(m, filter))
                    .filter(|m| query.is_empty() || matches_query(query, &[&searchable_text(m)]))
                    .filter(|m| sender.is_null() || json(&m.sender_id) == *sender)
                    .filter(|m| {
                        topic.is_none_or(|topic| {
                            matches!(&m.topic_id, Some(enums::MessageTopic::SavedMessages(t)) if t.saved_messages_topic_id == topic)
                        })
                    })
                    .collect();
                let total = matching.len();
                let limit = int("limit");
                let found = window(matching.into_iter(), int("from_message_id"), int("offset"), limit);
                // A full page may have more behind it.
                let next = match found.last() {
                    Some(last) if found.len() as i64 == limit => last.id,
                    _ => 0,
                };
                Reply::new(obj(
                    "foundChatMessages",
                    j!({ "total_count": total, "messages": json(found), "next_from_message_id": next }),
                ))
            }
            "getChatMessageCount" => {
                let filter = request["filter"]["@type"].as_str().unwrap_or_default();
                let count = self
                    .messages
                    .get(&int("chat_id"))?
                    .iter()
                    .filter(|m| matches_filter(m, filter))
                    .count();
                Reply::new(obj("count", j!({ "count": count })))
            }
            "searchMessages" | "searchOutgoingDocumentMessages" => {
                let filter = request["filter"]["@type"].as_str().unwrap_or_default();
                let query = string(request, "query");
                let mut found: Vec<&types::Message> = self
                    .messages
                    .values()
                    .flatten()
                    .filter(|m| matches_filter(m, filter))
                    .filter(|m| matches_query(query, &[&searchable_text(m)]))
                    .filter(|_| !query.is_empty() || !filter.is_empty())
                    .collect();
                found.sort_by_key(|m| std::cmp::Reverse((m.date, m.id)));
                Reply::new(found_messages(found, string(request, "offset"), int("limit")))
            }
            "searchCallMessages" => {
                let only_missed = flag(request, "only_missed");
                let mut found: Vec<&types::Message> = self
                    .messages
                    .values()
                    .flatten()
                    .filter(|m| match &m.content {
                        enums::MessageContent::MessageCall(call) => {
                            !only_missed
                                || (!m.is_outgoing && matches!(call.discard_reason, enums::CallDiscardReason::Missed))
                        }
                        _ => false,
                    })
                    .collect();
                found.sort_by_key(|m| std::cmp::Reverse((m.date, m.id)));
                Reply::new(found_messages(found, string(request, "offset"), int("limit")))
            }
            "searchChats" | "searchChatsOnServer" | "searchRecentlyFoundChats" | "getRecentlyFoundChats" => {
                let query = string(request, "query");
                let mut chats: Vec<&types::Chat> = self
                    .chats
                    .values()
                    .filter(|c| {
                        let username = self.chat_public_name(c.id).unwrap_or_default();
                        matches_query(query, &[&c.title, &username])
                    })
                    .collect();
                chats.sort_by_key(|c| std::cmp::Reverse(c.positions.first().map(|p| p.order).unwrap_or_default()));
                let ids: Vec<i64> = chats.iter().map(|c| c.id).collect();
                Reply::new(obj(
                    "chats",
                    j!({ "total_count": ids.len(), "chat_ids": page(&ids, 0, int("limit")) }),
                ))
            }
            "searchPublicChats" => {
                let query = string(request, "query");
                let ids: Vec<i64> = self
                    .chats
                    .keys()
                    .filter(|id| {
                        self.chat_public_name(**id)
                            .is_some_and(|username| query.trim().len() >= 3 && matches_query(query, &[&username]))
                    })
                    .copied()
                    .collect();
                Reply::new(obj("chats", j!({ "total_count": ids.len(), "chat_ids": ids })))
            }
            "searchPublicChat" => {
                let username = string(request, "username").trim_start_matches('@').to_lowercase();
                let id = *self
                    .chats
                    .keys()
                    .find(|id| self.chat_public_name(**id).is_some_and(|n| n.to_lowercase() == username))?;
                let chat = self.chat_with_last_message(&self.chats[&id]);
                Reply::new(json(enums::Chat::Chat(chat)))
            }
            "searchHashtags" => {
                let prefix = string(request, "prefix").to_lowercase();
                let hashtags: Vec<&str> = ["hiking", "ridgeloop", "huts", "forecast"]
                    .into_iter()
                    .filter(|tag| tag.starts_with(&prefix))
                    .collect();
                Reply::new(obj("hashtags", j!({ "hashtags": hashtags })))
            }
            "searchFileDownloads" => {
                let query = string(request, "query");
                let only_active = flag(request, "only_active");
                let files: Vec<Value> = self
                    .messages
                    .values()
                    .flatten()
                    .filter_map(|m| match &m.content {
                        enums::MessageContent::MessageDocument(c) => Some((m, &c.document.document, c.document.file_name.clone())),
                        enums::MessageContent::MessageAudio(c) => Some((m, &c.audio.audio, c.audio.file_name.clone())),
                        enums::MessageContent::MessageVideo(c) => Some((m, &c.video.video, c.video.file_name.clone())),
                        _ => None,
                    })
                    .filter(|(_, file, name)| {
                        file.local.is_downloading_completed && !only_active && matches_query(query, &[name])
                    })
                    .map(|(m, file, _)| {
                        obj(
                            "fileDownload",
                            j!({
                                "file_id": file.id, "message": json(m),
                                "add_date": m.date + 60, "complete_date": m.date + 75,
                            }),
                        )
                    })
                    .collect();
                Reply::new(obj(
                    "foundFileDownloads",
                    j!({
                        "total_counts": obj("downloadedFileCounts", j!({ "completed_count": files.len() })),
                        "files": files,
                    }),
                ))
            }
            _ => return None,
        })
    }

    /// The public username of a chat: a supergroup's or a user's.
    fn chat_public_name(&self, chat_id: i64) -> Option<String> {
        let usernames = match &self.chats.get(&chat_id)?.r#type {
            enums::ChatType::Supergroup(data) => self.supergroups.get(&data.supergroup_id)?.usernames.as_ref(),
            enums::ChatType::Private(data) => self.users.get(&data.user_id)?.usernames.as_ref(),
            _ => None,
        }?;
        usernames.active_usernames.first().cloned()
    }
}

/// `foundMessages` paged with a numeric offset carried in the string field.
fn found_messages(found: Vec<&types::Message>, offset: &str, limit: i64) -> Value {
    let offset: usize = offset.parse().unwrap_or(0);
    let limit = if limit <= 0 { 50 } else { limit as usize };
    let total = found.len();
    let messages: Vec<&types::Message> = found.into_iter().skip(offset).take(limit).collect();
    let next = if offset + messages.len() < total {
        (offset + messages.len()).to_string()
    } else {
        String::new()
    };
    obj(
        "foundMessages",
        j!({ "total_count": total, "messages": json(messages), "next_offset": next }),
    )
}
