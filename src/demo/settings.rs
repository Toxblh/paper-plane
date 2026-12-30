//! Account settings: sessions, privacy, storage, language, chat folders.

use super::*;

/// (id, name, icon) of the chat folders the account starts with.
const FOLDERS: &[(i32, &str, &str)] = &[
    (FOLDER_HIKING, "Hiking", "Travel"),
    (FOLDER_PEOPLE, "People", "Private"),
    // More tabs than a phone is wide: the strip scrolls, a swipe has
    // somewhere to go.
    (FOLDER_WORK, "Work", "Work"),
    (FOLDER_NEWS, "News", "Channels"),
    (FOLDER_GROUPS, "Groups", "Groups"),
    (FOLDER_BOTS, "Bots", "Bots"),
];

fn folder_name(name: &str) -> Value {
    obj("chatFolderName", j!({ "text": ftext(name), "animate_custom_emoji": true }))
}

impl World {
    pub(super) fn answer_settings(&mut self, name: &str, request: &Value) -> Option<Reply> {
        let int = |key: &str| int(request, key);
        Some(match name {
            "getActiveSessions" => Reply::new(self.sessions()),
            "getConnectedWebsites" => {
                let websites: Vec<Value> = [
                    (1, "trailmaps.example.org", "Firefox 131", "Linux", "Zurich, Switzerland", 12),
                    (2, "hutbooking.example.com", "Safari 18", "iOS", "Bern, Switzerland", 80),
                ]
                .into_iter()
                .map(|(id, domain, browser, platform, location, days)| {
                    obj(
                        "connectedWebsite",
                        j!({
                            "id": int64(id), "domain_name": domain, "bot_user_id": BOT,
                            "browser": browser, "platform": platform,
                            "log_in_date": NOW - 86400 * days, "last_active_date": NOW - 3600 * days,
                            "ip_address": "203.0.113.24", "location": location,
                        }),
                    )
                })
                .collect();
                Reply::new(obj("connectedWebsites", j!({ "websites": websites })))
            }
            "getUserPrivacySettingRules" => {
                let setting = request["setting"]["@type"].as_str().unwrap_or_default();
                let rules: Vec<Value> = match setting.trim_start_matches("userPrivacySetting") {
                    "ShowPhoneNumber" | "AllowFindingByPhoneNumber" | "AllowCalls" | "ShowBirthdate" => {
                        vec![obj("userPrivacySettingRuleAllowContacts", j!({}))]
                    }
                    "AllowChatInvites" => vec![
                        obj("userPrivacySettingRuleRestrictUsers", j!({ "user_ids": [PROMO] })),
                        obj("userPrivacySettingRuleAllowContacts", j!({})),
                    ],
                    "ShowStatus" => vec![
                        obj("userPrivacySettingRuleAllowUsers", j!({ "user_ids": [ALICE, DARIA] })),
                        obj("userPrivacySettingRuleAllowContacts", j!({})),
                    ],
                    "AllowPeerToPeerCalls" | "ShowLinkInForwardedMessages" => {
                        vec![obj("userPrivacySettingRuleRestrictAll", j!({}))]
                    }
                    _ => vec![obj("userPrivacySettingRuleAllowAll", j!({}))],
                };
                Reply::new(obj("userPrivacySettingRules", j!({ "rules": rules })))
            }
            "getAccountTtl" => Reply::new(obj("accountTtl", j!({ "days": 548 }))),
            "getPasswordState" => Reply::new(obj(
                "passwordState",
                j!({
                    "has_password": true, "password_hint": "the first summit",
                    "has_recovery_email_address": true, "login_email_address_pattern": "a***n@example.org",
                }),
            )),
            "getStorageStatistics" | "optimizeStorage" => Reply::new(self.storage_statistics()),
            "getStorageStatisticsFast" => Reply::new(obj(
                "storageStatisticsFast",
                j!({
                    "files_size": 412_500_000_i64, "file_count": 1284, "database_size": 18_400_000,
                    "language_pack_database_size": 1_200_000, "log_size": 310_000,
                }),
            )),
            "getDatabaseStatistics" => Reply::new(obj("databaseStatistics", j!({ "statistics": "demo" }))),
            "getNetworkStatistics" => Reply::new(network_statistics()),
            "getLocalizationTargetInfo" => {
                let packs: Vec<Value> = [
                    ("en", "English", "English", 100),
                    ("de", "German", "Deutsch", 100),
                    ("es", "Spanish", "Español", 100),
                    ("fr", "French", "Français", 99),
                    ("it", "Italian", "Italiano", 100),
                    ("nl", "Dutch", "Nederlands", 98),
                    ("pt-br", "Portuguese (Brazil)", "Português (Brasil)", 100),
                    ("ru", "Russian", "Русский", 100),
                    ("uk", "Ukrainian", "Українська", 97),
                    ("ar", "Arabic", "العربية", 96),
                    ("ja", "Japanese", "日本語", 91),
                ]
                .into_iter()
                .map(|(id, name, native, percent)| {
                    obj(
                        "languagePackInfo",
                        j!({
                            "id": id, "name": name, "native_name": native, "plural_code": id,
                            "is_official": true, "is_rtl": id == "ar", "is_installed": id == "en",
                            "total_string_count": 4200, "translated_string_count": 42 * percent,
                            "translation_url": format!("https://translations.telegram.org/{id}/"),
                        }),
                    )
                })
                .collect();
                Reply::new(obj("localizationTargetInfo", j!({ "language_packs": packs })))
            }
            "getCountries" => {
                let countries: Vec<Value> = [
                    ("CH", "Switzerland", "🇨🇭", "41"),
                    ("DE", "Germany", "🇩🇪", "49"),
                    ("FR", "France", "🇫🇷", "33"),
                    ("GB", "United Kingdom", "🇬🇧", "44"),
                    ("IT", "Italy", "🇮🇹", "39"),
                    ("NL", "Netherlands", "🇳🇱", "31"),
                    ("US", "United States", "🇺🇸", "1"),
                ]
                .into_iter()
                .map(|(code, name, flag, calling)| {
                    obj(
                        "countryInfo",
                        j!({
                            "country_code": code, "name": name, "english_name": name,
                            "flag_emoji": flag, "calling_codes": [calling],
                        }),
                    )
                })
                .collect();
                Reply::new(obj("countries", j!({ "countries": countries })))
            }
            "getInstalledBackgrounds" => {
                let backgrounds: Vec<Value> = [
                    (1, "Dusk", vec![0x2a3b5c, 0x7a5c8f, 0xd98c6b, 0x39507a]),
                    (2, "Meadow", vec![0xdbe6a3, 0x8fc49b, 0x5fa58c, 0xf2e9b5]),
                    (3, "Glacier", vec![0xcfe8f5, 0x9cc9e8, 0xe9f4fa, 0x7fb2d9]),
                    (4, "Ember", vec![0xf6c38a, 0xe98a6d, 0xd96a7a, 0xf8dba8]),
                ]
                .into_iter()
                .map(|(id, name, colors)| {
                    obj(
                        "background",
                        j!({
                            "id": int64(id), "is_default": id == 1, "is_dark": id == 1, "name": name,
                            "type": obj("backgroundTypeFill", j!({
                                "fill": obj("backgroundFillFreeformGradient", j!({ "colors": colors })),
                            })),
                        }),
                    )
                })
                .collect();
                Reply::new(obj("backgrounds", j!({ "backgrounds": backgrounds })))
            }
            "getChatFolder" => {
                let id = int("chat_folder_id") as i32;
                FOLDERS.iter().find(|(folder, ..)| *folder == id)?;
                Reply::new(self.chat_folder(id))
            }
            "getRecommendedChatFolders" => {
                let folder = obj(
                    "chatFolder",
                    j!({
                        "name": folder_name("Unread"), "icon": obj("chatFolderIcon", j!({ "name": "Unread" })),
                        "color_id": -1, "exclude_read": true,
                        "include_contacts": true, "include_non_contacts": true, "include_groups": true,
                        "include_channels": true, "include_bots": true,
                    }),
                );
                let recommended = obj(
                    "recommendedChatFolder",
                    j!({ "folder": folder, "description": "New messages from all chats." }),
                );
                Reply::new(obj("recommendedChatFolders", j!({ "chat_folders": [recommended] })))
            }
            "getChatFolderDefaultIconName" => Reply::new(obj("chatFolderIcon", j!({ "name": "Custom" }))),
            "setScopeNotificationSettings" => Reply::ok().with_updates(vec![obj(
                "updateScopeNotificationSettings",
                j!({ "scope": request["scope"], "notification_settings": request["notification_settings"] }),
            )]),
            "setReactionNotificationSettings" => Reply::ok().with_updates(vec![obj(
                "updateReactionNotificationSettings",
                j!({ "notification_settings": request["notification_settings"] }),
            )]),
            "terminateAllOtherSessions" | "terminateSession" | "disconnectWebsite" | "disconnectAllWebsites" => {
                Reply::ok()
            }
            _ => return None,
        })
    }

    fn sessions(&self) -> Value {
        let sessions: Vec<Value> = [
            (1, true, "Mac", "Paper Plane", "0.1.0-devel", "MacBook Air", "macOS", "15.2", "Zurich, Switzerland", 0),
            (2, false, "Iphone", "Telegram iOS", "11.5", "iPhone 15", "iOS", "18.2", "Zurich, Switzerland", 40),
            (3, false, "Linux", "Paper Plane", "0.1.0", "ThinkPad X1", "Linux", "GNOME 48", "Bern, Switzerland", 60 * 26),
            (4, false, "Firefox", "Telegram Web", "2.1", "Firefox 131", "Web", "Windows 11", "Milan, Italy", 60 * 24 * 9),
            (5, false, "Android", "Telegram Android", "11.5.3", "Pixel 8", "Android", "15", "Innsbruck, Austria", 60 * 24 * 31),
        ]
        .into_iter()
        .map(|(id, current, device, app, version, model, platform, system, location, idle_minutes)| {
            obj(
                "session",
                j!({
                    "id": int64(id), "is_current": current,
                    "can_accept_secret_chats": id != 4, "can_accept_calls": id != 4,
                    "device_type": obj(&format!("sessionDeviceType{device}"), j!({})),
                    "api_id": 1000 + id, "application_name": app, "application_version": version,
                    "is_official_application": app.starts_with("Telegram"),
                    "device_model": model, "platform": platform, "system_version": system,
                    "log_in_date": NOW - 86400 * (20 * id as i32), "last_active_date": NOW - 60 * idle_minutes,
                    "ip_address": format!("198.51.100.{}", 10 + id), "location": location,
                }),
            )
        })
        .collect();
        obj("sessions", j!({ "sessions": sessions, "inactive_session_ttl_days": 180 }))
    }

    fn storage_statistics(&self) -> Value {
        let by_type = |entries: &[(&str, i64, i32)]| -> Vec<Value> {
            entries
                .iter()
                .map(|(kind, size, count)| {
                    obj(
                        "storageStatisticsByFileType",
                        j!({ "file_type": obj(&format!("fileType{kind}"), j!({})), "size": size, "count": count }),
                    )
                })
                .collect()
        };
        let chats: Vec<Value> = [
            (CHANNEL_CHAT, vec![("Photo", 96_400_000, 412), ("Video", 148_000_000, 23)]),
            (GROUP_CHAT, vec![("Photo", 41_200_000, 188), ("Document", 6_300_000, 14), ("VoiceNote", 2_900_000, 31)]),
            (ALICE, vec![("Photo", 38_800_000, 171), ("Video", 52_000_000, 9)]),
            (DARIA, vec![("Audio", 14_600_000, 4), ("Animation", 5_100_000, 12)]),
            (0, vec![("Sticker", 4_800_000, 380), ("ProfilePhoto", 2_400_000, 40)]),
        ]
        .into_iter()
        .map(|(chat_id, entries)| {
            obj(
                "storageStatisticsByChat",
                j!({
                    "chat_id": chat_id,
                    "size": entries.iter().map(|e| e.1).sum::<i64>(),
                    "count": entries.iter().map(|e| e.2).sum::<i32>(),
                    "by_file_type": by_type(&entries),
                }),
            )
        })
        .collect();
        let size: i64 = chats.iter().filter_map(|c| c["size"].as_i64()).sum();
        let count: i64 = chats.iter().filter_map(|c| c["count"].as_i64()).sum();
        obj("storageStatistics", j!({ "size": size, "count": count, "by_chat": chats }))
    }

    fn chat_folder(&self, id: i32) -> Value {
        let list = enums::ChatList::Folder(types::ChatListFolder { chat_folder_id: id });
        let included: Vec<i64> = self
            .chats
            .values()
            .filter(|c| c.chat_lists.contains(&list))
            .map(|c| c.id)
            .collect();
        let (_, name, icon) = FOLDERS.iter().find(|(folder, ..)| *folder == id).unwrap_or(&FOLDERS[0]);
        obj(
            "chatFolder",
            j!({
                "name": folder_name(name),
                "icon": obj("chatFolderIcon", j!({ "name": icon })),
                "color_id": id % 7,
                "included_chat_ids": included,
            }),
        )
    }

    pub(super) fn chat_folders_update(&self) -> Value {
        let folders: Vec<Value> = FOLDERS
            .iter()
            .map(|(id, name, icon)| {
                obj(
                    "chatFolderInfo",
                    j!({
                        "id": id, "name": folder_name(name),
                        "icon": obj("chatFolderIcon", j!({ "name": icon })), "color_id": id % 7,
                    }),
                )
            })
            .collect();
        obj("updateChatFolders", j!({ "chat_folders": folders, "main_chat_list_position": 0 }))
    }

    /// `updateUnreadChatCount` for the main list and every folder: the
    /// counters on the folder tabs.
    pub(super) fn unread_chat_count_updates(&self) -> Vec<Value> {
        let main = (enums::ChatList::Main, obj("chatListMain", j!({})));
        let folders = FOLDERS.iter().map(|(id, ..)| {
            (
                enums::ChatList::Folder(types::ChatListFolder { chat_folder_id: *id }),
                obj("chatListFolder", j!({ "chat_folder_id": id })),
            )
        });
        std::iter::once(main)
            .chain(folders)
            .map(|(list, json)| {
                let chats = || self.chats.values().filter(|c| c.chat_lists.contains(&list));
                let unread = chats().filter(|c| c.unread_count > 0).count();
                obj(
                    "updateUnreadChatCount",
                    j!({
                        "chat_list": json, "total_count": chats().count(),
                        "unread_count": unread, "unread_unmuted_count": unread,
                        "marked_as_unread_count": 0, "marked_as_unread_unmuted_count": 0,
                    }),
                )
            })
            .collect()
    }

    /// The account-wide settings TDLib announces at start-up.
    pub(super) fn settings_updates(&self) -> Vec<Value> {
        let mut updates: Vec<Value> = ["PrivateChats", "GroupChats", "ChannelChats"]
            .into_iter()
            .map(|scope| {
                obj(
                    "updateScopeNotificationSettings",
                    j!({
                        "scope": obj(&format!("notificationSettingsScope{scope}"), j!({})),
                        "notification_settings": obj("scopeNotificationSettings", j!({
                            "mute_for": if scope == "ChannelChats" { i32::MAX } else { 0 },
                            "show_preview": true, "use_default_mute_stories": true, "show_story_poster": true,
                        })),
                    }),
                )
            })
            .collect();
        let source = || obj("reactionNotificationSourceContacts", j!({}));
        updates.push(obj(
            "updateReactionNotificationSettings",
            j!({
                "notification_settings": obj("reactionNotificationSettings", j!({
                    "message_reaction_source": source(), "story_reaction_source": source(),
                    "poll_vote_source": source(), "show_preview": true,
                })),
            }),
        ));
        updates.push(obj(
            "updateOwnedStarCount",
            j!({ "star_amount": obj("starAmount", j!({ "star_count": premium::STAR_BALANCE })) }),
        ));
        updates.push(obj("updateActiveEmojiReactions", j!({ "emojis": messages::ACTIVE_REACTIONS })));
        updates.push(obj(
            "updateDefaultReactionType",
            j!({ "reaction_type": messages::emoji_reaction_type("👍") }),
        ));
        updates
    }
}

fn network_statistics() -> Value {
    let mut entries: Vec<Value> = [
        ("Photo", "WiFi", 18_400_000_i64, 212_000_000_i64),
        ("Video", "WiFi", 96_000_000, 1_480_000_000),
        ("Document", "WiFi", 12_300_000, 64_000_000),
        ("VoiceNote", "WiFi", 3_100_000, 9_800_000),
        ("None", "WiFi", 6_200_000, 31_000_000),
        ("Photo", "Mobile", 2_100_000, 38_000_000),
        ("Video", "Mobile", 0, 121_000_000),
        ("None", "Mobile", 1_400_000, 7_600_000),
        ("Photo", "MobileRoaming", 300_000, 4_200_000),
    ]
    .into_iter()
    .map(|(file, network, sent, received)| {
        obj(
            "networkStatisticsEntryFile",
            j!({
                "file_type": obj(&format!("fileType{file}"), j!({})),
                "network_type": obj(&format!("networkType{network}"), j!({})),
                "sent_bytes": sent, "received_bytes": received,
            }),
        )
    })
    .collect();
    for (network, sent, received, duration) in [("WiFi", 14_200_000_i64, 15_900_000_i64, 3120.0), ("Mobile", 2_300_000, 2_700_000, 480.0)] {
        entries.push(obj(
            "networkStatisticsEntryCall",
            j!({
                "network_type": obj(&format!("networkType{network}"), j!({})),
                "sent_bytes": sent, "received_bytes": received, "duration": duration,
            }),
        ));
    }
    obj("networkStatistics", j!({ "since_date": NOW - 86400 * 44, "entries": entries }))
}
