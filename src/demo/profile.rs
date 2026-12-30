//! Profiles: users, groups, members, contacts and the block list.

use super::*;

/// (user, role) for the members of the fixture groups.
const GROUP_MEMBERS: &[(i64, Role)] = &[
    (DARIA, Role::Creator),
    (ME, Role::Admin),
    (BORIS, Role::Member),
    (CHEN, Role::Member),
    (ALICE, Role::Member),
    (EMMA, Role::Member),
    (BOT, Role::Member),
];
const BASIC_GROUP_MEMBERS: &[(i64, Role)] = &[
    (GRACE, Role::Creator),
    (ME, Role::Member),
    (EMMA, Role::Member),
    (FARID, Role::Member),
];
const CHANNEL_MEMBERS: &[(i64, Role)] = &[(DARIA, Role::Creator), (ALICE, Role::Admin), (ME, Role::Member)];

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Creator,
    Admin,
    Member,
}

fn admin_rights() -> Value {
    obj(
        "chatAdministratorRights",
        j!({
            "can_manage_chat": true, "can_change_info": true, "can_delete_messages": true,
            "can_invite_users": true, "can_restrict_members": true, "can_pin_messages": true,
            "can_manage_video_chats": true, "can_manage_topics": true,
        }),
    )
}

pub(super) fn admin_status() -> Value {
    obj(
        "chatMemberStatusAdministrator",
        j!({ "can_be_edited": false, "rights": admin_rights() }),
    )
}

fn member(user_id: i64, role: Role, index: usize) -> Value {
    let status = match role {
        Role::Creator => obj("chatMemberStatusCreator", j!({ "is_member": true })),
        Role::Admin => admin_status(),
        Role::Member => obj("chatMemberStatusMember", j!({})),
    };
    obj(
        "chatMember",
        j!({
            "member_id": json(user_sender(user_id)),
            "tag": match role { Role::Creator => "organiser", _ => "" },
            "inviter_user_id": if role == Role::Creator { 0 } else { DARIA },
            "joined_chat_date": NOW - 86400 * (300 - 20 * index as i32),
            "status": status,
        }),
    )
}

impl World {
    pub(super) fn answer_profile(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        Some(match name {
            "getUserFullInfo" => {
                let user_id = int("user_id");
                self.users.get(&user_id)?;
                Reply::new(self.user_full_info(user_id))
            }
            "getUserProfilePhotos" => {
                let photos = self.profile_photos(int("user_id"));
                Reply::new(obj(
                    "chatPhotos",
                    j!({ "total_count": photos.len(), "photos": page(&photos, int("offset"), int("limit")) }),
                ))
            }
            "getSupergroupFullInfo" => {
                let id = int("supergroup_id");
                let supergroup = self.supergroups.get(&id)?.clone();
                let invite_link = (!supergroup.is_channel).then(|| {
                    obj(
                        "chatInviteLink",
                        j!({
                            "invite_link": "https://t.me/+DemoWeekendHikers", "creator_user_id": DARIA,
                            "date": NOW - 86400 * 200, "member_count": 17, "is_primary": true,
                        }),
                    )
                });
                let (small, big) = if supergroup.is_channel {
                    ("avatar-channel-s", "avatar-channel")
                } else {
                    ("avatar-group-s", "avatar-group")
                };
                let photo = self.chat_photo(900 + id, small, big);
                Reply::new(obj(
                    "supergroupFullInfo",
                    j!({
                        "photo": photo,
                        "description": if supergroup.is_channel {
                            "News for people who walk uphill for fun: trail conditions, hut openings, forecasts.\nContact: @daria"
                        } else {
                            "Day hikes every other weekend. Bring water, be on time.\nRoutes and tracks are pinned."
                        },
                        "member_count": supergroup.member_count,
                        "administrator_count": 2,
                        "linked_chat_id": match id {
                            CHANNEL_SUPERGROUP => GROUP_CHAT,
                            GROUP_SUPERGROUP => CHANNEL_CHAT,
                            _ => 0,
                        },
                        "can_get_members": !supergroup.is_channel,
                        "can_hide_members": !supergroup.is_channel,
                        "is_all_history_available": true,
                        "invite_link": invite_link,
                        "bot_commands": if supergroup.is_channel { j!([]) } else { j!([self.bot_commands()]) },
                    }),
                ))
            }
            "getBasicGroupFullInfo" => {
                if int("basic_group_id") != BASIC_GROUP {
                    return Some(not_found());
                }
                let members: Vec<Value> = BASIC_GROUP_MEMBERS
                    .iter()
                    .enumerate()
                    .map(|(i, (id, role))| member(*id, *role, i))
                    .collect();
                Reply::new(obj(
                    "basicGroupFullInfo",
                    j!({
                        "description": "One book a fortnight. Spoilers after the 15th.",
                        "creator_user_id": GRACE,
                        "members": members,
                    }),
                ))
            }
            "getSupergroupMembers" => {
                let members = self.members(
                    if int("supergroup_id") == CHANNEL_SUPERGROUP { CHANNEL_CHAT } else { GROUP_CHAT },
                    request["filter"]["@type"].as_str().unwrap_or_default(),
                    request["filter"]["query"].as_str().unwrap_or_default(),
                );
                Reply::new(obj(
                    "chatMembers",
                    j!({ "total_count": members.len(), "members": page(&members, int("offset"), int("limit")) }),
                ))
            }
            "searchChatMembers" => {
                let members = self.members(
                    int("chat_id"),
                    request["filter"]["@type"].as_str().unwrap_or_default(),
                    string(request, "query"),
                );
                Reply::new(obj(
                    "chatMembers",
                    j!({ "total_count": members.len(), "members": page(&members, 0, int("limit")) }),
                ))
            }
            "getChatMember" => {
                let user_id = request["member_id"]["user_id"].as_i64().unwrap_or_default();
                let list = member_list(int("chat_id"));
                let (index, (_, role)) = list.iter().enumerate().find(|(_, (id, _))| *id == user_id)?;
                Reply::new(member(user_id, *role, index))
            }
            "getChatAdministrators" => {
                let admins: Vec<Value> = member_list(int("chat_id"))
                    .iter()
                    .filter(|(_, role)| *role != Role::Member)
                    .map(|(id, role)| {
                        obj(
                            "chatAdministrator",
                            j!({ "user_id": id, "is_owner": *role == Role::Creator }),
                        )
                    })
                    .collect();
                Reply::new(obj("chatAdministrators", j!({ "administrators": admins })))
            }
            "getGroupsInCommon" => {
                let user_id = int("user_id");
                let mut chat_ids = Vec::new();
                if GROUP_MEMBERS.iter().any(|(id, _)| *id == user_id) {
                    chat_ids.push(GROUP_CHAT);
                }
                if BASIC_GROUP_MEMBERS.iter().any(|(id, _)| *id == user_id) {
                    chat_ids.push(BASIC_GROUP_CHAT);
                }
                Reply::new(obj("chats", j!({ "total_count": chat_ids.len(), "chat_ids": chat_ids })))
            }
            "getContacts" => {
                let ids = self.contact_ids("");
                Reply::new(obj("users", j!({ "total_count": ids.len(), "user_ids": ids })))
            }
            "searchContacts" => {
                let ids = self.contact_ids(string(request, "query"));
                Reply::new(obj(
                    "users",
                    j!({ "total_count": ids.len(), "user_ids": page(&ids, 0, int("limit")) }),
                ))
            }
            "searchUserByPhoneNumber" => {
                let digits: String = string(request, "phone_number").chars().filter(char::is_ascii_digit).collect();
                let user = self
                    .users
                    .values()
                    .find(|u| !digits.is_empty() && u.phone_number.ends_with(&digits))?;
                Reply::new(json(enums::User::User(user.clone())))
            }
            "addContact" | "removeContacts" => {
                let add = name == "addContact";
                let ids: Vec<i64> = if add {
                    vec![int("user_id")]
                } else {
                    request["user_ids"]
                        .as_array()
                        .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
                        .unwrap_or_default()
                };
                let mut updates = Vec::new();
                for id in ids {
                    if let Some(user) = self.users.get_mut(&id) {
                        user.is_contact = add;
                        user.is_mutual_contact = false;
                        updates.push(json(enums::Update::User(types::UpdateUser { user: user.clone() })));
                    }
                }
                Reply::ok().with_updates(updates)
            }
            "getBlockedMessageSenders" => {
                let senders: Vec<Value> = self.blocked.iter().map(|id| json(user_sender(*id))).collect();
                Reply::new(obj(
                    "messageSenders",
                    j!({ "total_count": senders.len(), "senders": page(&senders, int("offset"), int("limit")) }),
                ))
            }
            "setMessageSenderBlockList" => {
                let user_id = request["sender_id"]["user_id"].as_i64().unwrap_or_default();
                let block = !request["block_list"].is_null();
                self.blocked.retain(|id| *id != user_id);
                if block {
                    self.blocked.push(user_id);
                }
                let mut updates = Vec::new();
                if let Some(chat) = self.chats.get_mut(&user_id) {
                    chat.block_list = block.then_some(enums::BlockList::Main);
                    updates.push(obj(
                        "updateChatBlockList",
                        j!({ "chat_id": user_id, "block_list": request["block_list"] }),
                    ));
                }
                Reply::ok().with_updates(updates)
            }
            "getChatEventLog" => Reply::new(self.event_log(int("chat_id"))),
            "getChatBoostStatus" => Reply::new(obj(
                "chatBoostStatus",
                if int("chat_id") == GROUP_CHAT {
                    j!({
                        "boost_url": "https://t.me/boost?c=100", "level": 1, "boost_count": 5,
                        "current_level_boost_count": 4, "next_level_boost_count": 8,
                        "premium_member_count": 9, "premium_member_percentage": 21.4,
                    })
                } else {
                    j!({
                        "boost_url": "https://t.me/boost/demo_news", "level": 3, "boost_count": 41,
                        "current_level_boost_count": 30, "next_level_boost_count": 60,
                        "premium_member_count": 870, "premium_member_percentage": 6.8,
                    })
                },
            )),
            "getChatInviteLinks" => {
                let links = if flag(request, "is_revoked") {
                    vec![obj(
                        "chatInviteLink",
                        j!({
                            "invite_link": "https://t.me/+DemoOldSpringLink", "name": "Spring trip",
                            "creator_user_id": ME, "date": NOW - 90 * 86_400, "member_count": 6,
                            "is_revoked": true,
                        }),
                    )]
                } else {
                    vec![
                        obj(
                            "chatInviteLink",
                            j!({
                                "invite_link": if int("chat_id") == GROUP_CHAT {
                                    "https://t.me/+DemoWeekendHikers"
                                } else {
                                    "https://t.me/+DemoPrimaryLink"
                                },
                                "creator_user_id": ME, "date": NOW - 200 * 86_400, "member_count": 17,
                                "is_primary": true,
                            }),
                        ),
                        obj(
                            "chatInviteLink",
                            j!({
                                "invite_link": "https://t.me/+DemoClubNewsletter", "name": "Club newsletter",
                                "creator_user_id": ME, "date": NOW - 20 * 86_400, "member_limit": 50,
                                "member_count": 12,
                            }),
                        ),
                        obj(
                            "chatInviteLink",
                            j!({
                                "invite_link": "https://t.me/+DemoByApproval", "name": "By approval",
                                "creator_user_id": ME, "date": NOW - 3 * 86_400,
                                "expiration_date": NOW + 4 * 86_400, "pending_join_request_count": 2,
                                "creates_join_request": true,
                            }),
                        ),
                    ]
                };
                Reply::new(obj("chatInviteLinks", j!({ "total_count": links.len(), "invite_links": links })))
            }
            "getChatJoinRequests" => {
                let requests = vec![
                    obj("chatJoinRequest", j!({ "user_id": FARID, "date": NOW - 7_200, "bio": "Trail runner, new in town." })),
                    obj("chatJoinRequest", j!({ "user_id": GRACE, "date": NOW - 30_000, "bio": "Photographer. Slow on climbs." })),
                ];
                Reply::new(obj("chatJoinRequests", j!({ "total_count": requests.len(), "requests": requests })))
            }
            "getChatNotificationSettingsExceptions" => {
                let ids: Vec<i64> = self
                    .chats
                    .values()
                    .filter(|c| !c.notification_settings.use_default_mute_for)
                    .map(|c| c.id)
                    .collect();
                Reply::new(obj("chats", j!({ "total_count": ids.len(), "chat_ids": ids })))
            }
            "checkChatUsername" => Reply::new(obj("checkChatUsernameResultOk", j!({}))),
            "setChatTitle" => {
                let chat_id = int("chat_id");
                let title = string(request, "title").to_owned();
                self.chats.get_mut(&chat_id)?.title = title.clone();
                Reply::ok().with_updates(vec![obj("updateChatTitle", j!({ "chat_id": chat_id, "title": title }))])
            }
            "setName" | "setBio" | "setUsername" => {
                let me = self.users.get_mut(&ME)?;
                match name {
                    "setName" => {
                        me.first_name = string(request, "first_name").to_owned();
                        me.last_name = string(request, "last_name").to_owned();
                    }
                    "setUsername" => {
                        let username = string(request, "username").to_owned();
                        me.usernames = (!username.is_empty()).then(|| types::Usernames {
                            active_usernames: vec![username.clone()],
                            editable_username: username,
                            ..zero()
                        });
                    }
                    _ => self.own_bio = string(request, "bio").to_owned(),
                }
                let user = self.users[&ME].clone();
                Reply::ok().with_updates(vec![
                    json(enums::Update::User(types::UpdateUser { user })),
                    obj(
                        "updateUserFullInfo",
                        j!({ "user_id": ME, "user_full_info": self.user_full_info(ME) }),
                    ),
                ])
            }
            _ => return None,
        })
    }

    pub(super) fn basic_group(&self) -> Value {
        obj(
            "basicGroup",
            j!({
                "id": BASIC_GROUP,
                "member_count": BASIC_GROUP_MEMBERS.len(),
                "status": obj("chatMemberStatusMember", j!({})),
                "is_active": true,
            }),
        )
    }

    fn bot_commands(&self) -> Value {
        let commands: Vec<Value> = [
            ("forecast", "Forecast for the next trip"),
            ("hourly", "Hour-by-hour forecast"),
            ("alerts", "Weather warnings for a region"),
            ("settings", "Units and language"),
        ]
        .into_iter()
        .map(|(command, description)| obj("botCommand", j!({ "command": command, "description": description })))
        .collect();
        obj("botCommands", j!({ "bot_user_id": BOT, "commands": commands }))
    }

    /// A `chatPhoto` built from two generated avatar images.
    fn chat_photo(&mut self, id: i64, small: &str, big: &str) -> Value {
        let colours = ([120, 120, 160], [200, 200, 230]);
        let small = self.image_file(small, 160, 160, colours.0, colours.1);
        let big = self.image_file(big, 640, 640, colours.0, colours.1);
        let size = |kind: &str, file: types::File, side: i32| {
            obj(
                "photoSize",
                j!({ "type": kind, "photo": json(file), "width": side, "height": side }),
            )
        };
        obj(
            "chatPhoto",
            j!({
                "id": int64(id),
                "added_date": NOW - 86400 * 30,
                "sizes": [size("a", small, 160), size("c", big, 640)],
            }),
        )
    }

    fn profile_photos(&mut self, user_id: i64) -> Vec<Value> {
        let Some(name) = self.avatar_name(user_id) else {
            return Vec::new();
        };
        let mut photos = vec![self.chat_photo(9000 + user_id, &format!("avatar-{name}-s"), &format!("avatar-{name}"))];
        if user_id == ALICE || user_id == ME {
            // Older pictures, so the gallery has something to page through.
            for (i, (from, to)) in [([70u8, 130, 180], [240u8, 230, 140]), ([150, 80, 160], [250, 200, 120])]
                .into_iter()
                .enumerate()
            {
                let small = format!("avatar-{name}-old{i}-s");
                let big = format!("avatar-{name}-old{i}");
                self.image_file(&small, 160, 160, from, to);
                self.image_file(&big, 640, 640, from, to);
                photos.push(self.chat_photo(9100 + user_id * 10 + i as i64, &small, &big));
            }
        }
        photos
    }

    fn avatar_name(&self, user_id: i64) -> Option<&'static str> {
        self.users.get(&user_id)?.profile_photo.as_ref()?;
        Some(match user_id {
            ME => "me",
            ALICE => "alice",
            DARIA => "daria",
            GRACE => "grace",
            _ => return None,
        })
    }

    pub(super) fn user_full_info(&mut self, user_id: i64) -> Value {
        let bio = match user_id {
            ME => self.own_bio.clone(),
            ALICE => "Maps, mountains and too many photos of both.".into(),
            BORIS => "Driver of the group. Two free seats, usually.".into(),
            DARIA => "Organising hikes since 2019. Ask me about huts.".into(),
            GRACE => "Reads on trains.".into(),
            BOT => "Forecasts for mountain regions. A demo bot.".into(),
            walls::TOUCHLAB => walls::TOUCHLAB_BIO.into(),
            _ => String::new(),
        };
        let bio_text = if user_id == walls::TOUCHLAB {
            json(rich(&bio, &[(walls::TOUCHLAB_BIO_LINK, enums::TextEntityType::Url)]))
        } else {
            ftext(&bio)
        };
        let birthdate = match user_id {
            ALICE => Some((14, 3, 1994)),
            DARIA => Some((2, 11, 0)),
            ME => Some((21, 6, 1990)),
            _ => None,
        }
        .map(|(day, month, year)| obj("birthdate", j!({ "day": day, "month": month, "year": year })));
        let photo = self.profile_photos(user_id).into_iter().next();
        let bot_info = (user_id == BOT).then(|| {
            let commands = self.bot_commands()["commands"].clone();
            obj(
                "botInfo",
                j!({
                    "short_description": "Forecasts for mountain regions",
                    "description": "Send /forecast to get the weather for your next trip.",
                    "commands": commands,
                }),
            )
        });
        let groups_in_common = GROUP_MEMBERS.iter().any(|(id, _)| *id == user_id) as i32
            + BASIC_GROUP_MEMBERS.iter().any(|(id, _)| *id == user_id) as i32;
        let is_person = user_id != BOT && user_id != ME;
        obj(
            "userFullInfo",
            j!({
                "photo": photo,
                "block_list": self.blocked.contains(&user_id).then(|| obj("blockListMain", j!({}))),
                "can_be_called": is_person,
                "supports_video_calls": is_person,
                "has_posted_to_profile_stories": self.stories.keys().any(|(chat, _)| *chat == user_id),
                "bio": (!bio.is_empty()).then_some(bio_text),
                "birthdate": birthdate,
                "personal_chat_id": if user_id == DARIA { CHANNEL_CHAT } else { 0 },
                "gift_count": if user_id == ME || user_id == ALICE { 2 } else { 0 },
                "group_in_common_count": if user_id == ME { 0 } else { groups_in_common },
                "note": (user_id == BORIS).then(|| ftext("Met on the spring ridge walk. Has a roof box.")),
                "bot_info": bot_info,
            }),
        )
    }

    fn contact_ids(&self, query: &str) -> Vec<i64> {
        self.users
            .values()
            .filter(|u| u.is_contact)
            .filter(|u| {
                let username = u.usernames.as_ref().map(|n| n.editable_username.as_str()).unwrap_or_default();
                matches_query(query, &[&format!("{} {}", u.first_name, u.last_name), username])
            })
            .map(|u| u.id)
            .collect()
    }

    fn members(&self, chat_id: i64, filter: &str, query: &str) -> Vec<Value> {
        let wanted = |user_id: i64, role: Role| -> bool {
            let Some(user) = self.users.get(&user_id) else {
                return false;
            };
            let is_bot = matches!(user.r#type, enums::UserType::Bot(_));
            let kind_matches = match filter {
                f if f.ends_with("Administrators") => role != Role::Member,
                f if f.ends_with("Bots") => is_bot,
                f if f.ends_with("Contacts") => user.is_contact,
                f if f.ends_with("Restricted") || f.ends_with("Banned") => false,
                _ => true,
            };
            kind_matches && matches_query(query, &[&format!("{} {}", user.first_name, user.last_name)])
        };
        member_list(chat_id)
            .iter()
            .enumerate()
            .filter(|(_, (id, role))| wanted(*id, *role))
            .map(|(i, (id, role))| member(*id, *role, i))
            .collect()
    }

    fn event_log(&self, chat_id: i64) -> Value {
        let pinned = self
            .messages
            .get(&chat_id)
            .and_then(|list| list.iter().find(|m| m.is_pinned))
            .cloned();
        let mut events = vec![
            (DARIA, 60 * 50, obj("chatEventMemberInvited", j!({
                "user_id": CHEN, "status": obj("chatMemberStatusMember", j!({})),
            }))),
            (DARIA, 60 * 80, obj("chatEventTitleChanged", j!({
                "old_title": "Sunday Hikers", "new_title": "Weekend Hikers",
            }))),
            (ME, 60 * 90, obj("chatEventDescriptionChanged", j!({
                "old_description": "Day hikes.",
                "new_description": "Day hikes every other weekend. Bring water, be on time.",
            }))),
            (EMMA, 60 * 120, obj("chatEventMemberJoined", j!({}))),
        ];
        if let Some(message) = pinned {
            events.insert(0, (DARIA, 139, obj("chatEventMessagePinned", j!({ "message": json(message) }))));
        }
        let events: Vec<Value> = events
            .into_iter()
            .enumerate()
            .map(|(i, (user_id, ago, action))| {
                obj(
                    "chatEvent",
                    j!({
                        "id": int64(9_000 - i as i64),
                        "date": NOW - ago * 60,
                        "member_id": json(user_sender(user_id)),
                        "action": action,
                    }),
                )
            })
            .collect();
        obj("chatEvents", j!({ "events": events }))
    }
}

fn member_list(chat_id: i64) -> &'static [(i64, Role)] {
    match chat_id {
        GROUP_CHAT => GROUP_MEMBERS,
        BASIC_GROUP_CHAT => BASIC_GROUP_MEMBERS,
        CHANNEL_CHAT => CHANNEL_MEMBERS,
        _ => &[],
    }
}
