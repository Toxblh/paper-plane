use super::*;

fn world() -> World {
    World::new()
}

/// A request with every common parameter set to something that exists.
fn request(world: &World, name: &str, chat_id: i64, user_id: i64) -> Value {
    let message_id = world.messages[&chat_id].last().map(|m| m.id).unwrap_or_default();
    j!({
        "@type": name,
        "chat_id": chat_id,
        "user_id": user_id,
        "message_id": message_id,
        "message_ids": [message_id],
        "from_chat_id": chat_id,
        "supergroup_id": GROUP_SUPERGROUP,
        "basic_group_id": BASIC_GROUP,
        "story_poster_chat_id": ALICE,
        "story_id": 1,
        "set_id": 4001,
        "chat_folder_id": FOLDER_HIKING,
        "saved_messages_topic_id": ME,
        "file_id": 1,
        "limit": 20,
        "offset": 0,
        "name": "trail_critters",
        "username": "demo_news",
        "query": "",
        "text": { "text": "see https://example.org/trails/ridge-loop", "entities": [] },
        "url": "https://t.me/demo_news/1001",
        "link": "https://example.org",
        "member_id": { "@type": "messageSenderUser", "user_id": DARIA },
        "sender_id": Value::Null,
        "limit_type": { "@type": "premiumLimitTypeChatFolderCount" },
        "setting": { "@type": "userPrivacySettingShowStatus" },
        "reaction_type": { "@type": "reactionTypeEmoji", "emoji": "👍" },
        "is_pinned": true,
        "option_ids": [0],
        "title": "Renamed",
        "input_message_content": {
            "@type": "inputMessageText",
            "text": { "text": "hello", "entities": [] },
        },
        "input_message_contents": [
            { "@type": "inputMessageDice", "emoji": "🎲" },
            { "@type": "inputMessageDice", "emoji": "🎯" },
        ],
        "scope": { "@type": "notificationSettingsScopeGroupChats" },
        "notification_settings": match name {
            "setScopeNotificationSettings" => schema::neutral_object("scopeNotificationSettings", 0),
            "setReactionNotificationSettings" => schema::neutral_object("reactionNotificationSettings", 0),
            _ => schema::neutral_object("chatNotificationSettings", 0),
        },
    })
}

#[test]
fn neutral_values_exist_for_the_big_types() {
    let message: types::Message = zero();
    assert_eq!(message.id, 0);
    assert!(message.reply_to.is_none());
    let chat: types::Chat = zero();
    assert!(chat.positions.is_empty());
    let _: types::User = zero();
    let _: types::Supergroup = zero();
    let _: types::LinkPreview = zero();
    let _: types::Messages = zero();
}

#[test]
fn entity_offsets_are_utf16() {
    let text = rich("🙂 bold", &[("bold", enums::TextEntityType::Bold)]);
    assert_eq!(text.entities[0].offset, 3);
    assert_eq!(text.entities[0].length, 4);
}

#[test]
fn history_pages_backwards_without_overlap() {
    let world = world();
    let first = world.history(ALICE, 0, 0, 5);
    assert_eq!(first.len(), 5);
    assert!(first.windows(2).all(|w| w[0].id > w[1].id));
    let second = world.history(ALICE, first.last().unwrap().id, 0, 5);
    assert!(second.first().unwrap().id < first.last().unwrap().id);
}

#[test]
fn history_with_negative_offset_includes_newer() {
    let world = world();
    let all = world.history(ALICE, 0, 0, 100);
    let middle = all[all.len() / 2].id;
    let around = world.history(ALICE, middle, -2, 5);
    assert!(around.iter().any(|m| m.id > middle));
    assert!(around.iter().any(|m| m.id < middle));
}

#[test]
fn every_update_round_trips_through_the_schema() {
    for update in world().initial_updates() {
        schema::validate(&update, "Update").expect("update must fit the schema");
        serde_json::from_value::<enums::Update>(update).expect("update must deserialise");
    }
}

#[test]
fn unknown_requests_are_refused_not_faked() {
    let mut world = world();
    let reply = world.answer("getBankCardInfo", &serde_json::json!({}));
    assert_eq!(reply.response["@type"], "error");
}

#[test]
fn messages_are_in_id_and_date_order() {
    let world = world();
    for (chat_id, list) in &world.messages {
        assert!(list.windows(2).all(|w| w[0].id < w[1].id), "ids in chat {chat_id}");
        assert!(list.windows(2).all(|w| w[0].date <= w[1].date), "dates in chat {chat_id}");
        for message in list {
            schema::validate(&json(message), "message").unwrap_or_else(|e| panic!("chat {chat_id}: {e}"));
        }
    }
}

/// The safety net behind every handler: whatever a function answers, for any
/// of the fixture chats and users, must be what the bindings can read.
#[test]
fn every_reply_fits_the_schema() {
    let mut names: Vec<&str> = schema::function_names().collect();
    names.sort_unstable();
    let mut answered = 0;
    for (chat_id, user_id) in [(ALICE, ALICE), (GROUP_CHAT, DARIA), (CHANNEL_CHAT, BOT), (ME, ME), (DARIA, BORIS), (BASIC_GROUP_CHAT, GRACE)] {
        // One world per pass, rebuilt only after a request that changed it.
        let mut world = world();
        for name in &names {
            let reply = world.answer(name, &request(&world, name, chat_id, user_id));
            if !reply.updates.is_empty() || reply.response["@type"] == "ok" {
                world = self::world();
            }
            for update in &reply.updates {
                schema::validate(update, "Update").unwrap_or_else(|e| panic!("update after {name}: {e}"));
            }
            if reply.response["@type"] == "error" {
                continue;
            }
            answered += 1;
            let class = schema::return_class(name).unwrap();
            schema::validate(&reply.response, class).unwrap_or_else(|e| panic!("{name} in chat {chat_id}: {e}"));
        }
    }
    assert!(answered > 600, "only {answered} requests were answered");
}

#[test]
fn replies_deserialise_through_the_bindings() {
    let mut world = world();
    let mut ask = |name: &str, chat_id: i64| {
        let request = request(&world, name, chat_id, ALICE);
        world.answer(name, &request).response
    };
    serde_json::from_value::<enums::Sessions>(ask("getActiveSessions", ALICE)).unwrap();
    serde_json::from_value::<enums::UserFullInfo>(ask("getUserFullInfo", ALICE)).unwrap();
    serde_json::from_value::<enums::SupergroupFullInfo>(ask("getSupergroupFullInfo", GROUP_CHAT)).unwrap();
    serde_json::from_value::<enums::ChatMembers>(ask("getSupergroupMembers", GROUP_CHAT)).unwrap();
    serde_json::from_value::<enums::FoundChatMessages>(ask("searchChatMessages", ALICE)).unwrap();
    serde_json::from_value::<enums::StickerSet>(ask("getStickerSet", ALICE)).unwrap();
    serde_json::from_value::<enums::Story>(ask("getStory", ALICE)).unwrap();
    serde_json::from_value::<enums::StarTransactions>(ask("getStarTransactions", ALICE)).unwrap();
    serde_json::from_value::<enums::PremiumFeatures>(ask("getPremiumFeatures", ALICE)).unwrap();
    serde_json::from_value::<enums::WebPageInstantView>(ask("getWebPageInstantView", ALICE)).unwrap();
    serde_json::from_value::<enums::StorageStatistics>(ask("getStorageStatistics", ALICE)).unwrap();
}

/// The schema mirror and the bindings must agree on every fixture message,
/// field for field: what one writes the other reads back unchanged.
#[test]
fn schema_mirror_agrees_with_the_bindings() {
    let world = world();
    for message in world.messages.values().flatten() {
        let value = json(message);
        schema::validate(&value, "message").unwrap();
        let back: types::Message = serde_json::from_value(value).unwrap();
        assert_eq!(&back, message);
    }
    // Same fields, no more and no fewer (the bindings drop bots-only ones).
    let keys = |value: &Value| -> Vec<String> {
        value.as_object().unwrap().keys().filter(|k| *k != "@type").cloned().collect()
    };
    assert_eq!(keys(&json(zero::<types::Message>())), keys(&schema::neutral_object("message", 0)));
    assert_eq!(keys(&json(zero::<types::User>())), keys(&schema::neutral_object("user", 0)));
    assert_eq!(keys(&json(zero::<types::Chat>())), keys(&schema::neutral_object("chat", 0)));
}

#[test]
fn validation_rejects_what_the_bindings_would_not_read() {
    let good = obj("chats", j!({ "total_count": 1, "chat_ids": [ALICE] }));
    assert!(schema::validate(&good, "Chats").is_ok());
    // Wrong class, a missing field, a mistyped field, a 64-bit integer as a number.
    assert!(schema::validate(&good, "Users").is_err());
    assert!(schema::validate(&j!({ "@type": "chats", "total_count": 1 }), "Chats").is_err());
    assert!(schema::validate(&obj("chats", j!({ "chat_idz": [] })), "Chats").is_err());
    assert!(schema::validate(&obj("session", j!({ "id": 5 })), "Session").is_err());
    assert!(schema::validate(&obj("session", j!({ "id": "5" })), "Session").is_ok());
    // Null only where the bindings have an `Option`.
    assert!(schema::validate(&obj("userFullInfo", j!({ "bio": Value::Null })), "UserFullInfo").is_ok());
    assert!(schema::validate(&obj("chats", j!({ "chat_ids": Value::Null })), "Chats").is_err());
}

#[test]
fn bad_fixture_becomes_an_error_not_a_panic() {
    let reply = checked("getChats", Reply::new(j!({ "@type": "chats" })));
    assert_eq!(reply.response["@type"], "error");
    let reply = checked("getChats", Reply::ok().with_updates(vec![j!({ "@type": "updateNope" })]));
    assert!(reply.updates.is_empty());
}

#[test]
fn acknowledgements_are_generic_but_not_for_state_changes() {
    let mut world = world();
    assert_eq!(world.answer("setAccentColor", &j!({})).response["@type"], "ok");
    assert_eq!(world.answer("logOut", &j!({})).response["@type"], "error");
    assert_eq!(world.answer("loadChats", &j!({})).response["@type"], "error");
    assert_eq!(world.answer("getSavedAnimations", &j!({})).response["@type"], "animations");
}

#[test]
fn sending_goes_through_pending_to_sent() {
    let mut world = world();
    let before = world.messages[&ALICE].len();
    let reply = world.answer("sendMessage", &request(&self::world(), "sendMessage", ALICE, ALICE));
    assert_eq!(reply.response["sending_state"]["@type"], "messageSendingStatePending");
    let kinds: Vec<&str> = reply.updates.iter().filter_map(|u| u["@type"].as_str()).collect();
    assert_eq!(kinds, ["updateNewMessage", "updateMessageSendSucceeded", "updateChatLastMessage"]);
    assert_eq!(reply.updates[1]["old_message_id"], reply.response["id"]);
    assert_eq!(world.messages[&ALICE].len(), before + 1);
    let stored = world.messages[&ALICE].last().unwrap();
    assert_eq!(stored.id % ID_STEP, 0);
    assert!(stored.sending_state.is_none());
}

#[test]
fn album_shares_one_album_id() {
    let mut world = world();
    let reply = world.answer("sendMessageAlbum", &request(&self::world(), "sendMessageAlbum", ALICE, ALICE));
    let messages = reply.response["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_ne!(messages[0]["media_album_id"], "0");
    assert_eq!(messages[0]["media_album_id"], messages[1]["media_album_id"]);
}

#[test]
fn scheduled_message_stays_out_of_the_history() {
    let mut world = world();
    let before = world.messages[&ALICE].len();
    let mut request = request(&world, "sendMessage", ALICE, ALICE);
    request["options"] = j!({ "scheduling_state": { "@type": "messageSchedulingStateSendAtDate", "send_date": NOW + 600, "repeat_period": 0 } });
    world.answer("sendMessage", &request);
    assert_eq!(world.messages[&ALICE].len(), before);
    let scheduled = world.answer("getChatScheduledMessages", &j!({ "chat_id": ALICE }));
    assert_eq!(scheduled.response["messages"].as_array().unwrap().len(), 3);
}

#[test]
fn deleting_the_last_message_moves_the_preview() {
    let mut world = world();
    let last = world.messages[&ALICE].last().unwrap().id;
    let reply = world.answer("deleteMessages", &j!({ "chat_id": ALICE, "message_ids": [last] }));
    assert_eq!(reply.updates[0]["@type"], "updateDeleteMessages");
    let preview = &reply.updates.last().unwrap()["last_message"]["id"];
    assert_eq!(preview.as_i64(), world.messages[&ALICE].last().map(|m| m.id));
    assert_ne!(preview.as_i64(), Some(last));
}

#[test]
fn reaction_counts_follow_the_own_choice() {
    let mut message: types::Message = zero();
    messages::set_reaction(&mut message, "🔥", true);
    messages::set_reaction(&mut message, "🔥", true);
    let count = |m: &types::Message| m.interaction_info.as_ref().unwrap().reactions.as_ref().unwrap().reactions.len();
    assert_eq!(count(&message), 1);
    let first = |m: &types::Message| m.interaction_info.as_ref().unwrap().reactions.as_ref().unwrap().reactions[0].clone();
    assert_eq!(first(&message).total_count, 1);
    messages::set_reaction(&mut message, "🔥", false);
    assert_eq!(count(&message), 0);

    let mut world = world();
    let target = world.messages[&GROUP_CHAT]
        .iter()
        .find(|m| {
            let reactions = m.interaction_info.as_ref().and_then(|info| info.reactions.as_ref());
            reactions.is_some_and(|r| r.reactions.first().is_some_and(|first| first.total_count == 4))
        })
        .unwrap()
        .id;
    let reply = world.answer(
        "addMessageReaction",
        &j!({ "chat_id": GROUP_CHAT, "message_id": target, "reaction_type": { "@type": "reactionTypeEmoji", "emoji": "👍" } }),
    );
    let reactions = &reply.updates[0]["interaction_info"]["reactions"]["reactions"];
    assert_eq!(reactions[0]["total_count"], 5);
    assert_eq!(reactions[0]["is_chosen"], true);
}

#[test]
fn poll_vote_moves_between_options() {
    let mut poll: types::Poll = zero();
    poll.options = (0..3)
        .map(|i| types::PollOption {
            voter_count: [5, 2, 1][i],
            is_chosen: i == 0,
            ..zero()
        })
        .collect();
    poll.total_voter_count = 8;
    messages::vote(&mut poll, &[2]);
    assert_eq!(poll.options.iter().map(|o| o.voter_count).collect::<Vec<_>>(), [4, 2, 2]);
    assert_eq!(poll.total_voter_count, 8);
    assert_eq!(poll.options.iter().map(|o| o.vote_percentage).sum::<i32>(), 100);
    messages::vote(&mut poll, &[]);
    assert_eq!(poll.total_voter_count, 7);
    assert!(poll.options.iter().all(|o| !o.is_chosen));
}

#[test]
fn shared_media_filters_pick_the_right_messages() {
    let mut world = world();
    let mut count = |chat_id: i64, filter: &str| {
        let reply = world.answer(
            "searchChatMessages",
            &j!({ "chat_id": chat_id, "query": "", "from_message_id": 0, "offset": 0, "limit": 50, "filter": { "@type": filter } }),
        );
        reply.response["messages"].as_array().unwrap().len()
    };
    assert_eq!(count(ALICE, "searchMessagesFilterPhoto"), 4);
    assert_eq!(count(ALICE, "searchMessagesFilterUrl"), 1);
    assert_eq!(count(GROUP_CHAT, "searchMessagesFilterDocument"), 1);
    assert_eq!(count(GROUP_CHAT, "searchMessagesFilterPinned"), 1);
    assert_eq!(count(DARIA, "searchMessagesFilterVoiceAndVideoNote"), 2);
    assert_eq!(count(DARIA, "searchMessagesFilterAudio"), 1);
    assert_eq!(count(DARIA, "searchMessagesFilterPhotoAndVideo"), 1);
}

#[test]
fn text_search_is_case_insensitive_and_pages() {
    let mut world = world();
    let reply = world.answer("searchMessages", &j!({ "query": "FORECAST", "offset": "", "limit": 2 }));
    assert_eq!(reply.response["messages"].as_array().unwrap().len(), 2);
    assert_eq!(reply.response["next_offset"], "2");
    assert!(reply.response["total_count"].as_i64().unwrap() > 2);
    let reply = world.answer("searchChats", &j!({ "query": "hik", "limit": 10 }));
    assert_eq!(reply.response["chat_ids"], j!([GROUP_CHAT]));
}

#[test]
fn calls_history_lists_calls_and_missed_ones() {
    let mut world = world();
    let all = world.answer("searchCallMessages", &j!({ "offset": "", "limit": 20, "only_missed": false }));
    assert_eq!(all.response["messages"].as_array().unwrap().len(), 4);
    assert!(world.messages[&CHEN].iter().any(|m| matches!(m.content, enums::MessageContent::MessageCall(_))));
    let missed = world.answer("searchCallMessages", &j!({ "offset": "", "limit": 20, "only_missed": true }));
    assert_eq!(missed.response["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn saved_topics_arrive_once_then_the_list_ends() {
    let mut world = world();
    let first = world.answer("loadSavedMessagesTopics", &j!({ "limit": 20 }));
    assert_eq!(first.response["@type"], "ok");
    let topics = first.updates.iter().filter(|u| u["@type"] == "updateSavedMessagesTopic").count();
    assert_eq!(topics, 3);
    assert_eq!(world.answer("loadSavedMessagesTopics", &j!({ "limit": 20 })).response["code"], 404);
    let history = world.answer(
        "getSavedMessagesTopicHistory",
        &j!({ "saved_messages_topic_id": ALICE, "from_message_id": 0, "offset": 0, "limit": 20 }),
    );
    assert_eq!(history.response["messages"].as_array().unwrap().len(), 1);
}

#[test]
fn comment_thread_hangs_off_a_channel_post() {
    let mut world = world();
    let (post_id, thread) = world.comments.iter().next().map(|(id, t)| (*id, t.clone())).unwrap();
    let info = world.answer("getMessageThread", &j!({ "chat_id": CHANNEL_CHAT, "message_id": post_id }));
    assert_eq!(info.response["chat_id"], GROUP_CHAT);
    let anchor = info.response["message_thread_id"].as_i64().unwrap();
    let history = world.answer(
        "getMessageThreadHistory",
        &j!({ "chat_id": GROUP_CHAT, "message_id": anchor, "from_message_id": 0, "offset": 0, "limit": 20 }),
    );
    assert_eq!(history.response["messages"].as_array().unwrap().len(), thread.len() - 1);
}

#[test]
fn folders_list_only_their_chats() {
    let mut world = world();
    let reply = world.answer(
        "getChats",
        &j!({ "chat_list": { "@type": "chatListFolder", "chat_folder_id": FOLDER_HIKING }, "limit": 20 }),
    );
    let ids: Vec<i64> = reply.response["chat_ids"].as_array().unwrap().iter().filter_map(Value::as_i64).collect();
    assert_eq!(ids, [ALICE, GROUP_CHAT, CHANNEL_CHAT, DARIA]);
    let main = world.answer("getChats", &j!({ "limit": 20 }));
    assert_eq!(main.response["chat_ids"].as_array().unwrap().len(), world.chats.len());
}

#[test]
fn pinning_a_chat_lifts_it_above_the_rest() {
    let mut world = world();
    let reply = world.answer(
        "toggleChatIsPinned",
        &j!({ "chat_list": { "@type": "chatListMain" }, "chat_id": CHEN, "is_pinned": true }),
    );
    assert_eq!(reply.updates[0]["position"]["is_pinned"], true);
    let main = world.answer("getChats", &j!({ "limit": 20 }));
    assert_eq!(main.response["chat_ids"][0], CHEN);
}

#[test]
fn base64_and_waveform_encode_as_telegram_does() {
    assert_eq!(fixtures::base64(b""), "");
    assert_eq!(fixtures::base64(b"f"), "Zg==");
    assert_eq!(fixtures::base64(b"fo"), "Zm8=");
    assert_eq!(fixtures::base64(b"foobar"), "Zm9vYmFy");
    // Two 5-bit samples, 31 and 1: 11111 then 00001, least significant first.
    assert_eq!(fixtures::waveform(&[31, 1]), [0b0011_1111, 0b0000_0000]);
    assert_eq!(fixtures::waveform(&[0, 31]), [0b1110_0000, 0b0000_0011]);
    assert_eq!(fixtures::waveform(&[1; 8]).len(), 5);
}

#[test]
fn query_matching_ignores_case_and_the_at_sign() {
    assert!(matches_query("", &["anything"]));
    assert!(matches_query("@DARIA", &["Daria Sokolova", "daria"]));
    assert!(!matches_query("zed", &["Daria Sokolova"]));
    assert_eq!(page(&[1, 2, 3, 4], 1, 2), [2, 3]);
    assert_eq!(page(&[1, 2, 3], 0, 0), [1, 2, 3]);
}

#[test]
fn the_group_has_one_pinned_message_for_the_bar() {
    let mut world = world();
    let reply = world.answer(
        "searchChatMessages",
        &j!({
            "chat_id": GROUP_CHAT, "topic_id": null, "query": "", "sender_id": null,
            "from_message_id": 0, "offset": 0, "limit": 100,
            "filter": { "@type": "searchMessagesFilterPinned" },
        }),
    );
    assert_eq!(reply.response["@type"], "foundChatMessages", "{:?}", reply.response);
    assert_eq!(reply.response["messages"].as_array().map(Vec::len), Some(1));
}

/// `getMessageProperties` follows the account's standing in the chat, so
/// the menus can be looked at for every role.
#[test]
fn message_properties_follow_the_role() {
    let world = world();
    let flag = |chat_id: i64, outgoing: bool, name: &str| -> bool {
        let message = world.messages[&chat_id]
            .iter()
            .rev()
            .find(|m| {
                m.is_outgoing == outgoing
                    && m.sending_state.is_none()
                    && matches!(m.content, enums::MessageContent::MessageText(_))
            })
            .unwrap_or_else(|| panic!("no such message in {chat_id}"));
        world.message_properties(chat_id, message)[name].as_bool().unwrap()
    };

    // Private chat: both sides pin, either message goes for both.
    assert!(flag(ALICE, false, "can_be_pinned"));
    assert!(flag(ALICE, false, "can_be_deleted_for_all_users"));
    assert!(flag(ALICE, false, "can_be_deleted_only_for_self"));
    assert!(!flag(ALICE, false, "can_be_edited"));
    assert!(flag(ALICE, true, "can_be_edited"));
    assert!(!flag(ALICE, false, "can_report_chat"));
    // Saved Messages: nobody else to delete for.
    assert!(!flag(ME, true, "can_be_deleted_for_all_users"));

    // Group, plain member: no pin, own messages only, others can be reported.
    assert_eq!(world.standing(roles::MEMBER_GROUP_CHAT), Some(roles::Standing::Member));
    assert!(!flag(roles::MEMBER_GROUP_CHAT, false, "can_be_pinned"));
    assert!(!flag(roles::MEMBER_GROUP_CHAT, false, "can_be_deleted_for_all_users"));
    assert!(!flag(roles::MEMBER_GROUP_CHAT, false, "can_be_deleted_only_for_self"));
    assert!(flag(roles::MEMBER_GROUP_CHAT, true, "can_be_deleted_for_all_users"));
    assert!(flag(roles::MEMBER_GROUP_CHAT, false, "can_report_chat"));
    assert!(flag(roles::MEMBER_GROUP_CHAT, false, "can_be_replied"));

    // Group, admin: pins and deletes anything, reports nothing.
    assert_eq!(world.standing(GROUP_CHAT), Some(roles::Standing::Admin));
    assert!(flag(GROUP_CHAT, false, "can_be_pinned"));
    assert!(flag(GROUP_CHAT, false, "can_be_deleted_for_all_users"));
    assert!(!flag(GROUP_CHAT, false, "can_be_edited"));
    assert!(!flag(GROUP_CHAT, false, "can_report_chat"));

    // Basic group, member: pins by the default permissions, deletes for self.
    assert!(flag(BASIC_GROUP_CHAT, false, "can_be_pinned"));
    assert!(flag(BASIC_GROUP_CHAT, false, "can_be_deleted_only_for_self"));
    assert!(!flag(BASIC_GROUP_CHAT, false, "can_be_deleted_for_all_users"));

    // Channel, subscriber: reads, forwards, answers elsewhere.
    assert_eq!(world.standing(CHANNEL_CHAT), Some(roles::Standing::Member));
    for name in ["can_be_replied", "can_be_pinned", "can_be_edited", "can_be_deleted_for_all_users"] {
        assert!(!flag(CHANNEL_CHAT, false, name), "{name}");
    }
    assert!(flag(CHANNEL_CHAT, false, "can_be_replied_in_another_chat"));
    assert!(flag(CHANNEL_CHAT, false, "can_be_forwarded"));
    assert!(flag(CHANNEL_CHAT, false, "can_get_link"));

    // Channel, admin and owner: the posts are theirs to edit, pin and delete.
    for (chat_id, standing, outgoing) in [
        (roles::ADMIN_CHANNEL_CHAT, roles::Standing::Admin, false),
        (roles::OWNED_CHANNEL_CHAT, roles::Standing::Owner, true),
    ] {
        assert_eq!(world.standing(chat_id), Some(standing));
        for name in ["can_be_replied", "can_be_pinned", "can_be_edited", "can_be_deleted_for_all_users"] {
            assert!(flag(chat_id, outgoing, name), "{chat_id} {name}");
        }
        assert!(!flag(chat_id, outgoing, "can_be_deleted_only_for_self"));
        assert!(!flag(chat_id, outgoing, "can_report_chat"));
    }

    // Secret chat: nothing leaves it.
    for name in ["can_be_forwarded", "can_be_pinned", "can_be_edited", "can_get_link"] {
        assert!(!flag(extras::SECRET_CHAT, true, name), "{name}");
    }
}

/// The outbox fixtures: nothing but deleting is allowed for them.
#[test]
fn messages_in_the_outbox_allow_nothing_but_deleting() {
    let world = world();
    let outbox: Vec<&types::Message> =
        world.messages[&CHEN].iter().filter(|m| m.sending_state.is_some()).collect();
    assert_eq!(outbox.len(), 2);
    for message in outbox {
        let properties = world.message_properties(CHEN, message);
        assert_eq!(properties["can_be_forwarded"], false);
        assert_eq!(properties["can_be_pinned"], false);
        assert_eq!(properties["can_be_replied"], false);
        assert_eq!(properties["can_be_deleted_for_all_users"], true);
    }
}
