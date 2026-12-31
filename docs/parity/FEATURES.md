# Feature parity with the official mobile clients

State on 2026-12-30. Read-only audit: no code was changed, nothing was built or run, nothing was checked against a server.

## How to read this

- **Ours**: `src/` of this repository, working tree on top of commit `5aca2aa1` (the tree had uncommitted edits at the time, so line numbers can drift by a few lines). TDLib 1.8.66, schema `vendor/tdlib-rs/tl/api.tl`.
- **Android reference**: DrKLO/Telegram at "update to 13.5.0 (7494)". Paths are relative to `TMessagesProj/src/main/java/org/telegram/`; string keys are from `res/values/strings.xml`.
- **iOS reference**: Telegram-iOS at `4334a025`, paths relative to `submodules/`. iOS was used as a cross-check by module name and, for the two specs in section 2, by code. No iOS-only feature was found outside the ones named in the rows.
- **Status** in the "Ours" column starts with one of three words:
  - `present`: there is a reachable UI path (file and line given).
  - `partial`: something works; the cell says what is missing.
  - `absent`: no UI path. A TDLib call that exists without UI counts as absent. Features that TDLib 1.8.66 cannot serve, or that have no meaning on desktop Linux, are still listed as absent with the note "(not in TDLib 1.8.66)" or "(platform n/a)".
- **Effort**: S up to a day, M a few days, L a week or more. `–` for present rows.
- **Vis**: how visible the gap is to an ordinary user: High, Med, Low.
- "(inferred)" marks a statement that was not read directly from code.
- `session/mod.rs` is short for `src/model/client_state_session/mod.rs`.
- Some features are seen from two screens (folders from the chat list and from settings, the own QR code from contacts, profile and settings). They appear once per area, so the row count is higher than the number of distinct features by about 30.

Counts (rows of section 1, counted by script from the "Ours" column):

| Area | Rows | present | partial | absent |
|---|---|---|---|---|
| Chats list, folders, archive | 47 | 23 | 7 | 17 |
| Chat screen and composer | 71 | 42 | 9 | 20 |
| Message types and their rendering | 56 | 39 | 4 | 13 |
| Sending | 41 | 24 | 3 | 14 |
| Media | 27 | 9 | 1 | 17 |
| Search | 27 | 11 | 5 | 11 |
| Profiles and management of groups and channels | 80 | 30 | 14 | 36 |
| Stories | 35 | 13 | 3 | 19 |
| Calls | 31 | 9 | 7 | 15 |
| Bots, mini apps, inline mode, payments, Stars, gifts | 65 | 16 | 10 | 39 |
| Premium features | 34 | 10 | 9 | 15 |
| Business features | 19 | 8 | 6 | 5 |
| Contacts | 16 | 10 | 1 | 5 |
| Settings (nine tables) | 152 | 70 | 19 | 63 |
| Accounts | 26 | 14 | 2 | 10 |
| Notifications behaviour | 22 | 7 | 5 | 10 |
| Secret chats | 10 | 7 | 1 | 2 |
| Sharing in/out, deep links, instant view | 70 | 35 | 10 | 25 |
| Accessibility and keyboard | 11 | 7 | 2 | 2 |
| **Total** | **840** | **384** | **118** | **338** |

Of the 338 absent rows, 32 are marked "(platform n/a)" or "(not in TDLib 1.8.66)".

The older self-assessments are partly stale. Listed as missing in `docs/TDLIB-COVERAGE.md` but found in code now: connection state in the title, service notifications, terms of service, new-login confirmation, long-text splitting, bot login buttons, sponsored message click and report, poll voters and stop poll, transcription, send-as, media replacement on edit, phone number change, password recovery and reset, jump to mention and reaction, the new-chat action bar, unpin all, the message calendar, profile photo deletion, default auto-delete, allowed reactions, close friends, favourite stickers, and the "Hide Sender Name" / "Remove Captions" checkboxes for forwarding.

## 1. Feature tables

### Chats list, folders, archive

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Chat list loading and ordering | Paged main list ordered by last message, pinned first (`ui/DialogsActivity.java`) | present `src/model/chat_list.rs:246` | `loadChats`, `updateChatPosition` | – | High |
| Row indicators | Draft, typing, unread count, mention, reaction, pin, mute, send status, media thumbnail, verified/scam/premium status, online dot, story ring (`ui/Cells/DialogCell.java`) | present `src/ui/session/sidebar/row.blp:21-209`, `src/ui/components/chat_title.rs:239`, `src/ui/session/sidebar/avatar.rs:25` | `updateChatLastMessage`, `updateChatDraftMessage`, `updateChatAction`, `updateChatReadInbox` | – | High |
| Active video chat marker on avatar | `hasCall` badge on the avatar (`ui/Cells/DialogCell.java`) | absent (no video-chat reference in `src/ui/session/sidebar/`) | `chat.video_chat`, `updateChatVideoChat` | S | Low |
| Folder tags on rows | Coloured folder chips per chat, Premium toggle "Show Folder Tags" (`ui/FiltersSetupActivity.java:804`) | absent (no `color_id` or tags in `src/ui/session/sidebar/chat_folder/`) | `toggleChatFolderTags`, `chatFolder.color_id`, `updateChatFolders.are_tags_enabled` | M | Med |
| Two-line / three-line list layout | Setting "Chat list view" (`ui/Cells/DialogCell.java` `useThreeLinesLayout`) | absent (fixed layout `src/ui/session/sidebar/row.blp`) | – | S | Low |
| Archive entry with unread count | Archive row at the top of the list (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/mod.blp:151-186` (header button, own page `:468`) | `chatListArchive`, `updateUnreadChatCount` | – | High |
| Hide / pin the archive entry | Swipe on archive hides it, pull down reveals (`ui/DialogsActivity.java:2128`) | absent (button always shown) | – | S | Low |
| Archive / unarchive a chat | Swipe or selection menu (`ui/DialogsActivity.java:710`) | present `src/ui/session/sidebar/row_menu.blp:5-16`, `src/ui/session/sidebar/row/swipe.rs:69` | `addChatToList` | – | High |
| Archive settings | Keep unmuted chats archived, keep folder chats archived, auto-archive new non-contacts (`ui/ArchiveSettingsActivity.java`) | partial: only "archive and mute new chats" from the suggestion banner (`src/ui/session/sidebar/banners.rs:252-254`); no settings page, cannot be turned off, the two "keep archived" toggles are unreachable | `getArchiveChatListSettings`, `setArchiveChatListSettings` | S | Med |
| Pin / unpin chat | Selection menu `pin` (`ui/DialogsActivity.java:705`) | present `src/ui/session/sidebar/row_menu.blp:18-28` | `toggleChatIsPinned` | – | High |
| Reorder pinned chats | Drag pinned chats in selection mode (`ui/DialogsActivity.java`) | absent (`setPinnedChats` never called) | `setPinnedChats` | M | Med |
| Mute presets and unmute | Mute popup: 1 h, 8 h, 2 days, forever, custom, sound off, customize (`ui/Components/ChatNotificationsPopupWrapper.java`) | partial: presets `src/ui/session/sidebar/row_menu.blp:44-76`; no custom duration, no "disable sound", no "customize" | `setChatNotificationSettings` | S | Med |
| Mark as read / unread | Selection menu `read` (`ui/DialogsActivity.java:706`) | present `src/ui/session/sidebar/row_menu.blp:30-40` | `toggleChatIsMarkedAsUnread`, `viewMessages` | – | High |
| Delete chat, clear history, leave | Confirm sheet with "Also delete for …" (`ui/DialogsActivity.java:707-708`) | present `src/ui/session/sidebar/row/menu_actions.rs:406-571` | `deleteChat`, `deleteChatHistory`, `leaveChat` | – | High |
| Block user from the list | Selection menu `block` (`ui/DialogsActivity.java:711`) | present `src/ui/session/sidebar/row/menu_actions.rs:362-389` | `setMessageSenderBlockList` | – | Med |
| Swipe actions on a row | One swipe gesture (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/row/swipe.rs:57-72` (read, pin, mute, delete, archive) | as above | – | High |
| Configurable swipe action | Setting "Chat list swipe gesture": pin, read, archive, mute, delete, change folder (`ChatListSwipeGesture`) | absent (fixed set in `src/ui/session/sidebar/row/swipe.rs:96-108`) | – | S | Low |
| Multi-select with bulk actions | Long-press enters selection; bulk pin, mute, archive, delete, read, add to folder, block (`ui/DialogsActivity.java:705-715`) | absent (`src/ui/session/sidebar/selection.rs` holds one selected chat) | same calls per chat, `readChatList` | M | Med |
| Chat preview on avatar press | Peek at the chat without opening (`ui/DialogsActivity.java:8476`) | absent | `getChatHistory` | M | Low |
| Folder tabs with counters | Tab strip, swipe between folders (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/chat_folder/bar.rs`, `src/ui/session/sidebar/folder_pager.rs`, `src/ui/session/sidebar/chat_folder/row.rs:332` | `updateChatFolders`, `chatListFolder` | – | High |
| Create / edit folder | Name, included/excluded chats, chat types (`ui/FilterCreateActivity.java`) | present `src/ui/session/sidebar/chat_folder/edit_window.blp:95-193`, `edit_window.rs:522-526` | `createChatFolder`, `editChatFolder`, `getChatFolder` | – | High |
| Folder colour for tags | "Folder color in chat list" (`ui/FilterCreateActivity.java`, `FolderTagColor`) | absent | `chatFolder.color_id` | S | Low |
| Delete and reorder folders | "Edit folders", "Reorder" (`ui/FiltersSetupActivity.java`) | present `src/ui/session/sidebar/chat_folder/row.rs:251`, `:296`; `src/model/chat_folder_list.rs:191` | `deleteChatFolder`, `reorderChatFolders` | – | Med |
| Recommended folders | Listed in folder settings (`ui/FiltersSetupActivity.java`) | present `src/ui/session/settings/folders_page.rs:121-152` | `getRecommendedChatFolders` | – | Low |
| Add to / remove from folder | Selection menu (`ui/DialogsActivity.java:714-715`, `ui/Components/FiltersListBottomSheet.java`) | present `src/ui/session/sidebar/row/menu_actions.rs:255-346` | `addChatToList`, `editChatFolder` | – | Med |
| Mark a folder as read | "Mark all as read" on a tab (`MarkAllAsRead`) | partial: loops over loaded chats only (`src/ui/session/sidebar/chat_folder/row.rs:310-331`); `readChatList` not used | `readChatList` | S | Low |
| Share folder: create / copy / revoke link | "Share Folder" (`ui/FilterChatlistActivity.java`) | partial: create, copy, revoke `src/ui/session/sidebar/chat_folder/invite_links.rs:80-225`; no editing of a link's name or chats, no QR | `createChatFolderInviteLink`, `editChatFolderInviteLink`, `deleteChatFolderInviteLink` | S | Low |
| Add a shared folder by link | Preview sheet with chats to join (`ui/Components/FolderBottomSheet.java`) | partial: confirm dialog adds all chats (`src/ui/session/link_handler.rs:618-651`); no per-chat choice | `checkChatFolderInviteLink`, `addChatFolderByInviteLink` | S | Low |
| Shared folder updates | "You can join N new chats" bar (`FolderUpdatesTitle`) | absent | `getChatFolderNewChats`, `processChatFolderNewChats` | M | Low |
| Leave chats when removing a shared folder | "Remove Folder and Chats" (`ui/Components/FolderBottomSheet.java:140`) | absent | `getChatFolderChatsToLeave`, `deleteChatFolder.leave_chat_ids` | S | Low |
| Connection state in the title | "Waiting for network…", "Connecting to proxy…", "Updating…" (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/mod.rs:595-598` | `updateConnectionState` | – | High |
| Proxy button | Shield icon in the header (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/mod.blp:273` | `getProxies` | – | Med |
| New-login confirmation hint | "Someone just got access to your messages!" (`ui/Cells/UnconfirmedAuthHintCell.java`) | present `src/ui/session/sidebar/banners.rs:129-155` | `updateUnconfirmedSession`, `confirmSession`, `terminateSession` | – | High |
| Server suggestion hints | Password check, phone check, premium, birthday set-up (`ui/Cells/DialogsHintCell.java`) | partial: 12 actions shown (`src/ui/session/sidebar/banners.rs:26-37`); `SetLoginEmailAddress`, `AddLoginPasskey`, `ExtendStarSubscriptions`, `ConvertToBroadcastGroup` skipped (`:38-42`) | `updateSuggestedActions`, `hideSuggestedAction` | S | Med |
| Contacts' birthdays hint | "Birthday today" bar with gift shortcut (`ui/DialogsActivity.java:2885`, `messenger/BirthdayController.java`) | absent (`updateContactCloseBirthdays` dropped, `session/mod.rs:982`) | `updateContactCloseBirthdays`, `hideContactCloseBirthdays` | S | Med |
| Stories strip above the list | Collapsible strip (`ui/Stories/DialogStoriesCell.java`) | present `src/ui/session/sidebar/mod.blp:325` (details in Stories) | `loadActiveStories` | – | High |
| Main menu entries | New group, channel, secret chat, contacts, calls, saved messages, settings (`ui/MainTabsActivity.java`, `ui/DialogsActivity.java`) | present `src/ui/session/sidebar/mod.blp:4-91` | – | – | High |
| News and Wallet tabs | `ui/NewsActivity.java`, `ui/Wallet/WalletActivity.java` | absent (not in TDLib 1.8.66) | – | L | Low |
| Account switcher from the list | Account list in the drawer / profile tab (`ui/DialogsActivity.java`) | present `src/ui/session/sidebar/mod.rs:145`, `src/ui/session/switcher.blp` | – | – | High |
| Saved Messages as chats | "View as Chats" (`SavedViewAsChats`) | partial: list and per-topic history `src/ui/session/saved_messages/mod.rs:93-360`; no pin, no delete of a topic | `loadSavedMessagesTopics`, `getSavedMessagesTopicHistory`, `toggleSavedMessagesTopicIsPinned`, `deleteSavedMessagesTopicHistory` | S | Med |
| Forum topic list | Topics with create, edit, close, pin, hide General, delete, mute (`ui/TopicsFragment.java`) | present `src/ui/session/sidebar/topic_row.rs:75-99`, `src/ui/session/sidebar/topic_row_menu.blp` | `getForumTopics`, `createForumTopic`, `editForumTopic`, `toggleForumTopicIsClosed`, `toggleForumTopicIsPinned`, `deleteForumTopic` | – | High |
| View forum as messages | "View as messages" (`ui/TopicsFragment.java:836`) | present `src/ui/session/sidebar/mod.rs:171-186` | `toggleChatViewAsTopics` | – | Med |
| Search topics | Search field in the topic list (`ui/TopicsFragment.java`) | absent (no query in `src/ui/session/sidebar/topic_list.rs`) | `getForumTopics.query` | S | Med |
| Mark topic as read | "Mark as read" (`ui/TopicsFragment.java:2278`) | absent (not in `src/ui/session/sidebar/topic_row_menu.blp`) | `viewMessages`, `readAllForumTopicMentions`, `readAllForumTopicReactions` | S | Med |
| Reorder pinned topics | Drag (`ui/TopicsFragment.java:2363`) | absent | `setPinnedForumTopics` | S | Low |
| Too many communities | List of inactive chats to leave at the limit (`ui/TooManyCommunitiesActivity.java`) | absent | `getInactiveSupergroupChats` | S | Low |
| Empty states | `ui/Cells/DialogsEmptyCell.java` | present `src/ui/session/sidebar/chat_list.rs:375-384` | – | – | Low |

### Chat screen and composer

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Header title, avatar, verified/premium/emoji-status badge | Title bar with avatar and status emoji (`ui/Components/ChatAvatarContainer.java`) | present `src/ui/components/chat_title.rs:203` | `updateUser`, `emojiStatus` | – | High |
| Header subtitle: last seen / member count / N online | Subtitle under the title (`ui/Components/ChatAvatarContainer.java`) | absent: header holds title, topic label and typing only (`src/ui/session/content/chat_history.ui` (header bar)); `strings::user_status` is used only in the info window (`chat_info_window.rs:278`); `updateChatOnlineMemberCount` dropped (`session/mod.rs:964`) | `updateUserStatus`, `updateChatOnlineMemberCount`, `supergroupFullInfo.member_count` | S | High |
| Typing/recording status shown | Animated status replaces subtitle (`ui/Components/ChatAvatarContainer.java`) | present `src/ui/session/content/chat_history.rs:862-886` | `updateChatAction` | – | High |
| Own chat actions sent | Typing, recording voice/round, uploading, choosing sticker (`ui/ChatActivity.java`) | partial: only `Typing` and `RecordingVoiceNote` (`src/ui/session/content/chat_action_bar/mod.rs:427`, `recording.rs:148`) | `sendChatAction` | S | Low |
| Pinned message bar, cycling through pins | Bar with line indicator (`ui/Components/PinnedLineView.java`) | present `src/ui/session/content/chat_history.rs:4086` | `searchChatMessages` (`searchMessagesFilterPinned`), `updateMessageIsPinned` | – | High |
| Pinned list, unpin all | Separate pinned screen with "Unpin all" (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history.rs:460`, `chat_history/chat_bars.rs:582` | `unpinAllChatMessages` | – | Med |
| Hide/show pinned bar | Menu item (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history.rs:457,473` | – | – | Low |
| Scroll-to-bottom button | Floating button (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history.rs:424` | – | – | High |
| Jump to next unread mention | "@" button with counter (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history/jump_buttons.rs:1-6` | `searchChatMessages` (`searchMessagesFilterUnreadMention`) | – | Med |
| Jump to next unread reaction | Heart button with counter (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history/jump_buttons.rs:1-6` | `searchChatMessages` (`searchMessagesFilterUnreadReaction`) | – | Med |
| Read all mentions / reactions | Long-press menu on the buttons (`ui/ReadAllMentionsMenu.java`) | present `src/ui/session/content/chat_history/jump_buttons.rs:252-255` | `readAllChatMentions`, `readAllChatReactions` | – | Low |
| Unread divider | "Unread messages" row (`ui/Cells/ChatUnreadCell.java`) | present `src/ui/session/content/chat_history_row.rs:213` | `chat.last_read_inbox_message_id` | – | High |
| Floating date pill while scrolling | Pill sticks to the top (`ui/ChatActivity.java`, `ui/Cells/ChatActionCell.java`) | absent (inferred: day dividers exist at `chat_history_row.rs:199`, no floating widget in `chat_history.ui`) | – | S | Med |
| Jump to date | Tap on a date opens the calendar (`ui/CalendarActivity.java`) | partial: the calendar exists only as the date filter of in-chat search (`src/ui/session/content/chat_history/search.rs:1106`); day dividers are not clickable | `getChatMessageByDate`, `getChatMessageCalendar` | S | Med |
| New-chat action bar (report spam, block, add contact, share phone, invite, unarchive, join-request info) | Top panel (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history/chat_bars.rs:34-39,225-262` | `updateChatActionBar`, `removeChatActionBar` | – | High |
| Pending join requests bar for admins | Avatars + "N join requests" (`ui/ChatActivity.java`, `ui/MemberRequestsActivity.java`) | absent: `updateChatPendingJoinRequests` dropped (`session/mod.rs:959`) | `updateChatPendingJoinRequests`, `getChatJoinRequests` | S | Med |
| Video chat / group call bar | Bar above history (`ui/Components/FragmentContextView.java`) | present `src/ui/session/calls/video_chat_bar.rs` | `updateGroupCall`, `chat.video_chat` | – | Med |
| Live location sharing bar | Bar while sharing (`ui/Components/FragmentContextView.java`) | absent | `updateActiveLiveLocationMessages` | M | Low |
| Translate-whole-chat bar | "Translate to …" bar with language menu (`ui/Components/TranslateButton.java`) | absent: `updateChatIsTranslatable` dropped (`session/mod.rs:963`) | `chat.is_translatable`, `toggleChatIsTranslatable`, `translateMessageText` | M | High |
| Sponsored messages (show, click, report) | Sponsored bubble (`ui/Cells/ChatMessageCell.java`, `ui/SponsoredMessageInfoView.java`) | present `src/ui/session/content/chat_history.rs:933`, `chat_history_row.rs:219` | `getChatSponsoredMessages`, `clickChatSponsoredMessage`, `reportChatSponsoredMessage` | – | Low |
| "Start" / "Restart" button in a bot chat | Bottom button replaces the entry (`ui/ChatActivity.java`, `BotStart`) | absent: no such panel kind (`src/ui/session/content/chat_action_bar/panel.rs:73-86`); only deep-link start (`src/ui/session/link_handler.rs:683`), otherwise the user types `/start` | `sendBotStartMessage` | S | High |
| Bot commands menu button | "Menu" button lists commands or opens the web app (`ui/bots/BotCommandsMenuView.java`) | partial: commands popover and `/` completion work (`src/ui/session/content/chat_action_bar/mod.rs:917`, `src/ui/components/command_popup.rs`); a web-app menu button opens the URL in the system browser (`mod.rs:918-929`) | `userFullInfo.bot_info.commands`, `botMenuButton`, `openWebApp` | S | Med |
| Bot reply keyboard / force reply | Keyboard panel under the entry (`ui/bots/BotKeyboardView.java`) | partial: `RequestUsers`/`RequestChat`/`RequestManagedBot`/`WebApp` buttons show "not supported" toasts (`src/ui/session/content/chat_action_bar/bot_keyboard.rs:235-240`) | `shareUsersWithBot`, `shareChatWithBot`, `openWebApp` | M | Med |
| @mention suggestions | Popup above the entry (`ui/Components/MentionsContainerView.java`) | present `src/ui/components/message_entry.rs:55`, `mention_popup.rs` | `searchChatMembers` | – | High |
| Hashtag suggestions in composer | Recent hashtags popup (`ui/Components/MentionsContainerView.java`) | absent (`searchHashtags` only in sidebar search, `src/ui/session/sidebar/search/mod.rs:609`) | `searchHashtags`, `removeRecentHashtag` | S | Low |
| Emoji suggestions by keyword / `:name` | Strip above the entry (`ui/Components/SuggestEmojiView.java`) | absent | `searchEmojis`, `getKeywordEmojis` | S | Med |
| Sticker suggestions for a typed emoji | Strip above the entry (`ui/ChatActivity.java`, `SuggestStickers`) | present `src/ui/session/content/chat_action_bar/extras.rs:173` | `getStickers` | – | Med |
| Inline bot results, switch-to-PM button | Results popup (`ui/Components/MentionsContainerView.java`) | present `src/ui/session/content/chat_action_bar/inline_bots.rs`, `compose/inline_results.rs` | `getInlineQueryResults`, `sendInlineQueryResultMessage` | – | Med |
| Emoji / sticker / GIF panel (recent, favourites, sets, custom emoji, emoji and sticker search) | Tabbed panel (`ui/Components/EmojiView.java`) | present `src/ui/session/content/content_picker.rs:1202-1497,2380,2422` | `getInstalledStickerSets`, `getRecentStickers`, `getFavoriteStickers`, `searchEmojis`, `searchStickers`, `getSavedAnimations` | – | High |
| GIF search and trending in the panel | Search field + emoji categories on the GIF tab (`ui/Components/EmojiView.java`) | absent: the GIF tab shows saved GIFs only (`src/ui/session/content/content_picker.rs:1497,1962`); `@gif` works through inline bots | `getInlineQueryResults` with option `animation_search_bot_username` | S | Med |
| Sticker set management (installed, trending, archived, reorder) | `ui/StickersActivity.java`, `ui/Components/TrendingStickersAlert.java` | present `src/ui/session/content/content_picker/sticker_sets.rs:99-339` | `reorderInstalledStickerSets`, `changeStickerSet`, `getTrendingStickerSets`, `getArchivedStickerSets` | – | Med |
| Formatting menu (bold, italic, underline, mono, spoiler, quote, link, clear) | Selection menu (`ui/Components/EditTextCaption.java`) | present `src/ui/components/message_entry.rs:183-203` | `formattedText`, `textEntityType*` | – | Med |
| Send-as selector | Avatar button + popup (`ui/Components/SenderSelectPopup.java`) | present `src/ui/session/content/chat_action_bar/extras.rs:326` | `getChatAvailableMessageSenders`, `setChatMessageSender` | – | Med |
| Slow-mode countdown in composer | Send button shows remaining time (`ui/Components/ChatActivityEnterView.java`) | absent (slow mode appears only in `src/ui/session/profile/edit_chat.rs:30`) | `supergroupFullInfo.slow_mode_delay_expires_in` | S | Med |
| Bottom panels: join, mute/unmute, unblock, delete, restricted, topic closed | Replaces the entry (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_action_bar/panel.rs:73-86` | `joinChat`, `setChatNotificationSettings`, `setMessageSenderBlockList` | – | High |
| Selection mode with forward / copy / delete, range selection | Action mode bar (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history.rs:490-499,2925` | `forwardMessages`, `deleteMessages` | – | High |
| Context menu: reply, copy text, copy link, pin/unpin, edit, forward, select, resend | Long-press menu (`ui/ChatActivity.java`) | present `src/ui/session/content/message_menu.rs:36-124` | `getMessageProperties`, `getMessageLink`, `pinChatMessage`, `resendMessages` | – | High |
| Context menu: delete for me / for everyone | Delete dialog with checkbox (`ui/Components/AlertsCreator.java`) | present `src/ui/session/content/message_menu.rs:116-124`, `message_row/mod.rs:1404` | `deleteMessages` | – | High |
| Admin delete: report spam, restrict/ban, delete all from the user | Checkboxes in the delete dialog (`DeleteReportSpam`, `DeleteAllFrom`) | present `src/ui/session/content/message_delete_dialog.rs:137-311` (delete-all runs as a search loop, not `deleteChatMessagesBySender`) | `reportSupergroupSpam`, `setChatMemberStatus`, `deleteChatMessagesBySender` | – | Med |
| Save media: save as, show in folder, copy image | "Save to downloads/gallery/music" (`ui/ChatActivity.java`) | present `src/ui/session/content/message_menu.rs:250-289` | `downloadFile` | – | High |
| Report message | Report sheet (`ui/ReportBottomSheet.java`) | present `src/ui/session/content/message_menu.rs:333`, `message_menu_actions.rs:287-387` | `reportChat` | – | Low |
| Translate one message | Translate sheet with language choice (`ui/Components/TranslateAlert2.java`) | partial: translates into the interface language only (`src/ui/session/content/message_menu.rs:294`, `message_menu_actions.rs:195`); no target-language picker | `translateMessageText`, `translateText` | S | High |
| Seen by / read date | Menu row with avatars (`ui/MessageSeenView.java`, `ui/Components/MessagePrivateSeenView.java`) | present `src/ui/session/content/message_menu.rs:227`, `message_menu_people.rs:295` | `getMessageViewers`, `getMessageReadDate` | – | Med |
| Who reacted list | Reactions tab in the menu (`ui/Components/ReactedUsersListView.java`) | present `src/ui/session/content/message_menu_people.rs:74-113` | `getMessageAddedReactions` | – | Med |
| Reactions bar + full picker in the menu | Bar above the menu (`ui/Components/ReactionsContainerLayout.java`) | present `src/ui/session/content/message_menu_reactions.rs` | `getMessageAvailableReactions`, `addMessageReaction` | – | High |
| Fact check (view, admin edit) | Block under the text (`ui/Cells/ChatMessageFactCheck.java`) | absent: `updateMessageFactCheck` dropped (`session/mod.rs:945`) | `message.fact_check`, `setMessageFactCheck` | S | Low |
| Sticker: add to favourites, show pack | Menu items (`ui/ChatActivity.java`, `ui/Components/StickersAlert.java`) | present `src/ui/session/content/message_menu.rs:98,306` | `addFavoriteSticker`, `getStickerSet` | – | Med |
| Save to GIFs | Menu item (`SaveToGIFs`) | present `src/ui/session/content/message_menu.rs:270` | `addSavedAnimation` | – | Low |
| Quote selected text | "Quote" in the selection menu (`ui/Cells/TextSelectionHelper.java`) | present `src/ui/session/content/message_menu.rs:212` | `inputTextQuote` | – | Med |
| Reply in another chat / reply privately | Menu item and reply panel option (`ReplyPrivately`, `ReplyToAnotherChat`) | absent, see section 2(b) | `inputMessageReplyToExternalMessage` | M | Med |
| Message statistics from the menu | iOS: "Statistics" in the message menu; Android reaches it from the statistics list and the share sheet (`ui/MessageStatisticActivity.java`) | absent, see section 2(a) | `getMessageStatistics`, `getMessagePublicForwards` | M | Low |
| View thread / comments | Comments button, "View N replies" (`ViewThread`) | partial: the comments bar opens the thread (`src/ui/session/content/message_row/comments.rs`, `chat_history.rs:4538`); no "view thread" menu entry for replies in groups (inferred from `message_menu.rs:36-124`) | `getMessageThread`, `getMessageThreadHistory` | S | Med |
| Stop poll | Menu item (`ui/ChatActivity.java`) | present `src/ui/session/content/message_menu.rs:325` | `stopPoll` | – | Low |
| Swipe to reply | Horizontal swipe on a bubble (`ui/ChatActivity.java`) | present `src/ui/session/content/message_row/mod.rs:710-770` | – | – | High |
| Double-tap quick reaction | Double tap sends the default reaction (`ui/ReactionsDoubleTapManageActivity.java`) | present `src/ui/session/content/message_row/mod.rs:657-669`, setting `src/ui/session/settings/appearance_page.rs:220` | `setDefaultReactionType` | – | Med |
| Message effects (pick on send, play on receive) | Effect picker in the send preview (`ui/MessageSendPreview.java`) | absent: always `effect_id: 0` (`src/ui/session/content/chat_action_bar/composer_actions.rs:76`); `updateAvailableMessageEffects` dropped (`session/mod.rs:997`) | `messageSendOptions.effect_id`, `getMessageEffect` | M | Med |
| Paid messages (price notice, Stars confirmation) | Price in the entry + confirmation (`PaidMessages*`) | absent: no send path sets `paid_message_star_count`; resend refuses with a toast (`src/ui/session/content/message_row/mod.rs:1157`) | `messageSendOptions.paid_message_star_count`, `userFullInfo.outgoing_paid_message_star_count` | M | Med |
| Per-chat wallpaper shown | Chat-specific background (`ui/ChatBackgroundDrawable.java`) | present `src/ui/session/content/background.rs:468` | `chat.background` | – | Med |
| Set per-chat wallpaper / theme | Theme and wallpaper sheet (`ui/Components/ChatThemeBottomSheet.java`) | absent | `setChatBackground`, `deleteChatBackground`, `setChatTheme` | M | Med |
| Text selection inside a message | Selection handles (`ui/Cells/TextSelectionHelper.java`) | present `src/ui/session/content/message_row/mod.rs:889` | – | – | Med |
| Drafts (text, reply, quote, per topic) | Saved on leaving the chat (`ui/Components/ChatActivityEnterView.java`) | present `src/ui/session/content/chat_action_bar/composer_actions.rs:16-84` | `setChatDraftMessage`, `updateChatDraftMessage` | – | High |
| Forum topic navigation in the chat | Tabs / side panel in the chat (`ui/Components/TopicsTabsView.java`) | partial: topics are a sidebar list (`src/ui/session/sidebar/topic_list.rs`) with a "View as Topics" toggle (`chat_history.rs:421`); no in-chat tabs | `getForumTopics`, `toggleChatViewAsTopics` | M | Med |
| Send button long-press: preview + options | Preview with silent/schedule/effects (`ui/MessageSendPreview.java`) | partial: menu with silent / schedule / when online (`src/ui/session/content/chat_action_bar/sending.rs:329-384`); no preview, no effects | `messageSendOptions` | S | Med |
| Scheduled messages list | Separate chat mode (`ui/ChatActivity.java`) | present `src/ui/session/content/compose/scheduled_dialog.rs:65-162` | `getChatScheduledMessages`, `editMessageSchedulingState` | – | Med |
| Auto-delete timer indicator in header | Timer on the avatar (`ui/Components/TimerDrawable.java`) | present `src/ui/session/content/chat_history/chat_bars.rs:1-4` | `updateChatMessageAutoDeleteTime` | – | Low |
| Header menu completeness | Mute, search, clear history, delete, report, wallpaper, call, video chat (`ui/ChatActivity.java`) | partial: info, call, video call, video chat, scheduled, boosts, topics, leave, secret-chat items (`src/ui/session/content/chat_history.ui:675-741`); no mute, clear history, delete, report or wallpaper there | `setChatNotificationSettings`, `deleteChatHistory`, `reportChat` | S | Med |
| Link preview above the entry with options | Preview panel (`ui/Components/ChatActivityEnterTopView.java`) | present `src/ui/session/content/chat_action_bar/link_preview.rs`, `chat_action_bar.blp:112-411` | `getLinkPreview`, `linkPreviewOptions` | – | Med |
| Quick replies by `/shortcut` in composer | Shortcut suggestions (`ui/Business/QuickRepliesController.java`) | absent in the composer (settings page exists: `src/ui/session/business/quick_replies.rs`) | `loadQuickReplyShortcuts`, `sendQuickReplyShortcutMessages` | S | Low |
| Greeting sticker in an empty chat | "Say hi" sticker (`ui/Components/ChatGreetingsView.java`) | absent (no `getGreetingStickers` in `src/`) | `getGreetingStickers` | S | Low |
| Bot description card in an empty bot chat | "What can this bot do?" with photo/animation (`ui/Cells/BotHelpCell.java`) | absent: `botInfo.description` is not rendered; only the short description appears in the info window (`src/ui/session/content/chat_info_window.rs:808`) | `userFullInfo.bot_info` | S | Med |
| AI summary / AI compose | Summary and compose sheets (`Summary*`, `ui/iv/RichAIComposeSheet.java`) | absent | `summarizeMessage`, `composeTextWithAi` | M | Low |

### Message types and their rendering

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Basic entities: bold, italic, underline, strike, code, URL, text URL, mention, hashtag, cashtag, bot command, e-mail, phone | Spans in the text layout (`messenger/MessageObject.java`) | present `src/utils/markup.rs:41-60` | `textEntityType*` | – | High |
| Bank card, media timestamp and date-time entities | Tappable (card info, seek to time, date) (`messenger/MessageObject.java`) | absent: fall through to plain text (`src/utils/markup.rs:59`) | `textEntityTypeBankCardNumber`, `textEntityTypeMediaTimestamp`, `textEntityTypeDateTime`, `getBankCardInfo` | S | Low |
| Code blocks with language, highlighting, copy | Highlighted block (`messenger/CodeHighlighting.java`) | present `src/ui/session/content/message_row/blocks.rs:200-266` | `textEntityTypePreCode` | – | Med |
| Text spoilers | Particle effect, tap to reveal (`ui/Components/spoilers/`) | present `src/utils/markup.rs:71`, `src/ui/session/content/message_row/label.rs:1272` | `textEntityTypeSpoiler` | – | Med |
| Custom emoji in text | Animated inline (`ui/Components/AnimatedEmojiSpan.java`) | present `src/utils/markup.rs:73` | `getCustomEmojiStickers` | – | High |
| Block quotes, collapsible quotes | Quote blocks with expand (`ui/Components/QuoteSpan.java`) | present `src/ui/session/content/message_row/blocks.rs:16-34` | `textEntityTypeBlockQuote`, `textEntityTypeExpandableBlockQuote` | – | Med |
| Link preview cards (small/large media, type-specific action) | Preview block (`ui/Cells/ChatMessageLinkPreview.java`) | present `src/ui/session/content/message_row/link_preview.rs:16-149` | `linkPreview`, `LinkPreviewType` | – | High |
| Photo | Photo bubble (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/photo.rs` | `messagePhoto` | – | High |
| Media spoiler (blurred photo/video until tapped) | Blur + particles (`ui/Components/spoilers/SpoilerEffect2.java`) | absent: nothing reads `has_spoiler` on received media (only the send path, `src/ui/session/content/send_media_window.rs:601`) | `messagePhoto.has_spoiler`, `messageVideo.has_spoiler` | S | Med |
| Caption above media | Caption drawn over the media (`ui/Cells/ChatMessageCell.java`) | absent on display: `show_caption_above_media` is only set when sending (`send_media_window.blp:82`) | `messagePhoto.show_caption_above_media` | S | Low |
| Video: inline muted autoplay, opens viewer | Inline player (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/video.rs:1-40` | `messageVideo` | – | High |
| Video streaming while downloading | Plays before the download completes (`messenger/FileStreamLoadOperation.java`) | absent: the full file is downloaded on demand (`src/ui/session/content/message_row/mod.rs:2064-2066`) | `downloadFile` with offset, `getFileDownloadedPrefixSize`, `readFilePart` | L | High |
| Video quality selection | Quality menu (`ui/ChooseQualityLayout.java`) | absent | `messageVideo.alternative_videos` | M | Low |
| Video cover and start timestamp | Custom cover, "open at 1:23" (`ui/PhotoViewer.java`, `SetCover`) | absent for message videos (cover is read only in link previews, `link_preview.rs:149`) | `messageVideo.cover`, `messageVideo.start_timestamp` | S | Low |
| GIF (animation) autoplay | Looping, muted (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/mod.rs:2067` | `messageAnimation` | – | High |
| Stickers: webp, tgs, webm | Static and animated (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/mod.rs:2096-2104` | `messageSticker` | – | High |
| Big animated emoji | Large emoji animation (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/mod.rs:2070-2086` | `messageAnimatedEmoji` | – | Med |
| Animated emoji tap interactions, fullscreen effects | Synced effect overlay (`ui/EmojiAnimationsOverlay.java`) | absent: `updateAnimatedEmojiMessageClicked` dropped (`session/mod.rs:951`) | `clickAnimatedEmojiMessage`, `updateAnimatedEmojiMessageClicked` | M | Low |
| Premium sticker effect | Full-screen effect animation (`ui/Components/Premium/PremiumStickersPreviewRecycler.java`) | partial: the sticker is shown; the premium effect is not played (inferred: no `premium_animation` use found) | `stickerFullTypeRegular.premium_animation` | M | Low |
| Voice note: waveform, seek, listened mark | Waveform seek bar (`ui/Components/SeekBarWaveform.java`) | present `src/ui/session/content/message_row/voice_note.rs:110-147` | `messageVoiceNote`, `openMessageContent` | – | High |
| Voice / audio playback speed | 0.5–2.5× (`ui/Components/AudioPlayerAlert.java`, `AudioSpeed*`) | absent: `RATE_SUPPORTED = false` (`src/model/audio_player.rs:33-40`) | – (client side) | M | Med |
| Voice / video note transcription | Transcribe button, text panel, rating (`ui/Components/TranscribeButton.java`) | present `src/ui/session/content/message_row/transcription.rs:354` | `recognizeSpeech`, `rateSpeechRecognition` | – | Med |
| Video note playback | Round autoplay, tap for sound (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/video_note.rs:112-116` | `messageVideoNote` | – | High |
| Music: inline player with seek | Audio cell (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/audio.rs:48-100` | `messageAudio` | – | Med |
| Document with download state | File cell (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/document/row.rs` | `messageDocument`, `updateFile` | – | High |
| Album mosaic layout | Grouped layout (`messenger/MessageObject.java` `GroupedMessages`) | present `src/ui/session/content/message_row/album.rs`, `src/utils/mosaic_layout.rs` | `message.media_album_id` | – | High |
| Location, live location with expiry | Map bubble (`ui/Cells/ChatMessageLocation.java`) | present `src/ui/session/content/message_row/location.rs:170-250` | `messageLocation`, `messageLiveLocation` | – | Med |
| Venue | Venue card (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/venue.rs` | `messageVenue` | – | Low |
| Contact with "add" | Contact card (`ui/Cells/ChatMessageContact.java`) | present `src/ui/session/content/message_row/contact.rs:226` | `messageContact`, `addContact` | – | Med |
| Poll: regular, quiz, multiple answers, voters list, retract, add option | Poll cell (`ui/Cells/ChatMessagePoll.java`, `ui/Components/PollVotesAlert.java`) | present `src/ui/session/content/message_row/poll.rs:141-347` | `setPollAnswer`, `getPollVoters`, `addPollOption` | – | High |
| Poll v2 display: media/link attachments, close-date countdown, results hidden until closed, vote restrictions | New poll layout (`ui/Cells/ChatMessagePoll.java`, `PollV2*`) | absent (inferred: `poll.rs` reads no `close_date`, `open_period`, description or media fields) | `poll.close_date`, `poll.vote_restriction_reason`, `pollOption` media | M | Med |
| To-do list: show, tick tasks | Checklist bubble (`ui/TodoItemMenu.java`) | present `src/ui/session/content/message_row/checklist.rs` | `messageChecklist`, `markChecklistTasksAsDone` | – | Med |
| Dice | Animated dice incl. slot machine (`ui/Cells/ChatMessageCell.java`) | partial: the slot machine falls back to the emoji (`src/ui/session/content/message_row/dice.rs:186-188`) | `messageDice` | S | Low |
| Game | Game card, opens in an in-app web view (`ui/WebviewActivity.java`) | partial: the game URL opens in the system browser (`src/ui/session/content/message_row/game.rs:173`); no score-sharing bridge | `getCallbackQueryAnswer` (`callbackQueryPayloadGame`) | M | Low |
| Invoice | Invoice card with pay button (`ui/PaymentFormActivity.java`) | present `src/ui/session/content/message_row/invoice.rs` | `getPaymentForm`, `sendPaymentForm` | – | Low |
| Paid media | Blurred with price, unlock (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/paid_media.rs:88` | `messagePaidMedia` | – | Low |
| Story in a message | Story card (`ui/Stories/MessageMediaStoryFull.java`) | present `src/ui/session/content/message_row/story.rs:99` | `messageStory`, `getStory` | – | Low |
| Giveaway / winners | Giveaway bubble (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/giveaway.rs:85` | `messageGiveaway`, `getGiveawayInfo` | – | Low |
| Gifts, upgraded gifts, Premium gift codes | Tappable gift card with View/Upgrade (`ui/Cells/ChatActionCell.java`, `ui/Stars/StarGiftSheet.java`) | partial: text service line only, not tappable (`src/ui/session/content/chat_history_row.rs:599-603`, `src/strings/message.rs:516`) | `messageGift`, `messageUpgradedGift`, `messagePremiumGiftCode`, `getReceivedGift` | M | Med |
| Service messages (all kinds) | Centered action rows (`ui/Cells/ChatActionCell.java`) | present: explicit arms for every service content (`src/ui/session/content/message_row/mod.rs:2157-2232`) | `message*` service contents | – | High |
| Expired self-destruct media | "Photo has expired" (`ui/Cells/ChatActionCell.java`) | present `src/ui/session/content/message_row/mod.rs:2157-2160` | `messageExpiredPhoto` etc. | – | Low |
| Forwarded-from header | "Forwarded from …", tappable (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/bubble.rs:914,1146` | `messageForwardInfo` | – | High |
| Reply header (message, quote, story, unknown origin chat) | Reply block (`ui/Components/ReplyMessageLine.java`) | present `src/ui/session/content/message_row/reply.rs:223-252` | `messageReplyToMessage`, `getRepliedMessage` | – | High |
| "via @bot" label | Shown in the header line (`ui/Cells/ChatMessageCell.java`) | absent: `via_bot_user_id` is not read anywhere outside `src/demo` | `message.via_bot_user_id` | S | Med |
| Channel post author signature | Signature next to the time (`ui/Cells/ChatMessageCell.java`) | absent: `author_signature` is read only for forward origins (`src/model/message_forward_info.rs:101`) | `message.author_signature` | S | Med |
| Admin title / member tag / boost badge next to sender | Label in group bubbles (`ui/Cells/ChatMessageCell.java`) | absent (inferred: `sender_boost_count` and `custom_title` unused in `src/ui/session/content`) | `message.sender_boost_count`, `chatMemberStatusAdministrator.custom_title` | S | Low |
| Edited mark, time | "edited" before the time (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/indicators.rs:528-535` | `message.edit_date` | – | Med |
| View and reply counters, pin icon | In the time line (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/indicators.rs:411-455` | `messageInteractionInfo` | – | Med |
| Sending / sent / read ticks, failed + resend | Status icons (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/indicators.rs:321-365`, `mod.rs:1141` | `updateMessageSendSucceeded`, `updateMessageSendFailed` | – | High |
| Self-destruct badge / countdown on media | Timer badge (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/indicators.rs:272`, `src/ui/session/secret_chat/countdown.rs:28` | `message.self_destruct_type`, `self_destruct_in` | – | Low |
| Reaction chips (incl. paid, Saved Messages tags) | Chips under the bubble (`ui/Components/Reactions/ReactionsLayoutInBubble.java`) | present `src/ui/session/content/message_row/reactions.rs:154-207` | `messageReaction`, `addPendingPaidMessageReaction` | – | High |
| Reaction animations | Effect on add (`ui/Components/Reactions/ReactionsEffectOverlay.java`) | absent | `getCustomEmojiReactionAnimations`, `getEmojiReaction` | M | Low |
| Inline keyboard: URL, login URL, switch inline, buy, user, copy text | Button rows (`ui/Cells/ChatMessageBotButtons.java`) | present `src/ui/session/content/message_row/bubble.rs:1637-1763` (details in the Bots table) | `getLoginUrlInfo`, `getLoginUrl` | – | High |
| Comments bar under channel posts | "N comments" with avatars (`ui/Cells/ChatMessageCell.java`) | present `src/ui/session/content/message_row/comments.rs` | `messageReplyInfo` | – | Med |
| Rich message (`messageRichMessage`) | Rich block renderer (`ui/iv/RichBlockCell.java`) | present `src/ui/session/content/message_row/text.rs:131` (rendering depth not compared with Android) | `messageRichMessage` | – | Low |
| Unsupported message | "Not supported" notice (`ui/Cells/ChatMessageUnsupportedCell.java`) | present `src/ui/session/content/message_row/mod.rs:2148-2150` | `messageUnsupported` | – | Low |

### Sending

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Reply | Reply panel above the entry (`ui/Components/ChatActivityEnterTopView.java`) | present `src/ui/session/content/chat_history.rs:430`, `chat_action_bar/sending.rs:120` | `inputMessageReplyToMessage` | – | High |
| Reply with quote | Quote of selected text (`ui/Components/MessagePreviewView.java`) | present `src/ui/session/content/message_menu.rs:212` (`chat-action-bar.reply-with-quote`) | `inputTextQuote` | – | Med |
| Forward with options | Recipient picker, composer panel, options sheet, share sheet (`ui/Components/MessagePreviewView.java`, `ui/Components/ShareAlert.java`) | partial: single-recipient picker with "Hide Sender Name" and "Remove Captions" (`src/ui/session/content/forward_window.rs`); no multi-recipient, comment, silent, schedule, change recipient, protected-content gating; see section 2(b) | `forwardMessages` | M | High |
| Edit text | Edit mode in the entry (`ui/Components/ChatActivityEnterView.java`) | present `src/ui/session/content/message_row/mod.rs:318`, `chat_history.rs:438` | `editMessageText` | – | High |
| Edit caption | Same edit mode | present `src/ui/session/content/chat_action_bar/mod.rs:802` | `editMessageCaption` | – | Med |
| Replace media on edit | "Replace photo/file" (`ui/ChatActivity.java`) | present `src/ui/session/content/send_media_window.rs:246,642` | `editMessageMedia` | – | Med |
| Delete by day range | Calendar selection → delete days (`ui/CalendarActivity.java`, `DeleteDays`) | absent | `deleteChatMessagesByDate` | S | Low |
| Per-chat auto-delete timer (groups, channels, secret chats) | Timer picker (`ui/Components/AutoDeletePopupWrapper.java`) | present `src/ui/session/profile/edit_chat.rs:402`, `src/ui/session/secret_chat/timer.rs:85` (private chats: see Profiles) | `setChatMessageAutoDeleteTime` | – | Med |
| Schedule at a date/time | Date picker (`ui/Components/AlertsCreator.java`) | present `src/ui/session/content/compose/schedule_dialog.rs:22-91` | `messageSchedulingStateSendAtDate` | – | Med |
| Send when online | Option in the schedule menu (`SendWhenOnline`) | present `src/ui/session/content/chat_action_bar/sending.rs:377` | `messageSchedulingStateSendWhenOnline` | – | Low |
| Reminders in Saved Messages | Same dialog labelled "Set a reminder" (`SetReminder`) | partial: the same schedule path works; the label stays "Schedule Message" (`src/ui/session/content/chat_action_bar/sending.rs:384`) | `messageSchedulingStateSendAtDate` | S | Low |
| Scheduled list: send now, reschedule, delete | Scheduled chat mode (`ui/ChatActivity.java`) | present `src/ui/session/content/compose/scheduled_dialog.rs:139-162` | `editMessageSchedulingState` | – | Med |
| Send without sound | Send-button menu (`SendWithoutSound`) | present `src/ui/session/content/chat_action_bar/sending.rs:373`, `send_media_window.blp:135` (not for forwards) | `messageSendOptions.disable_notification` | – | Med |
| Album send (grouped photos/videos/files) | Multi-select → album (`ui/Components/ChatAttachAlertPhotoLayout.java`) | present `src/ui/session/content/send_media_window.rs:704` | `sendMessageAlbum` | – | High |
| Send without grouping | Option in the send menu (`SendWithoutGrouping`) | absent (inferred: no such toggle in `send_media_window.blp:75-140`) | separate `sendMessage` calls | S | Low |
| Send as file / compressed | Option (`SendAsFile`, `SendWithoutCompression`) | present `src/ui/session/content/send_media_window.blp:75,130` | `inputMessageDocument` | – | High |
| Caption above media (send) | Toggle (`CaptionAbove`) | present `src/ui/session/content/send_media_window.blp:82` | `show_caption_above_media` | – | Low |
| Spoiler on media (send) | Toggle (`EnablePhotoSpoiler`) | present `src/ui/session/content/send_media_window.blp:87`, `send_media_window.rs:601` | `has_spoiler` | – | Low |
| View-once / self-destruct timer for photo/video | Timer button in the editor (`ui/PhotoViewer.java`) | absent: `self_destruct_type: None` (`src/ui/session/content/send_media_window.rs:847,870`) | `messageSelfDestructTypeImmediately`, `messageSelfDestructTypeTimer` | S | Med |
| Video sent with duration, size, thumbnail | Filled from the encoder (`messenger/SendMessagesHelper.java`) | partial: duration and dimensions sent as 0, no thumbnail (`src/ui/session/content/send_media_window.rs:804,859-864`) | `inputMessageVideo` | M | Med |
| Video/photo compression and quality choice | Quality slider, HD photo (`ui/PhotoViewer.java`) | absent (no transcoding; the file is sent as is) | `inputMessageVideo`, `inputMessagePhoto` | L | Low |
| Poll creation: question, options, anonymous, multiple, quiz + explanation, open period | `ui/PollCreateActivity.java` | present `src/ui/session/content/compose/poll_dialog.rs:143-192` | `inputMessagePoll` | – | Med |
| Poll v2 options: allow adding options, revoting, shuffle, hide results, limits, deadline, media/link | `ui/PollCreateActivity.java` (`PollV2*`) | absent: none of these rows in `poll_dialog.rs:143-192` | `inputMessagePoll` fields `allows_revoting`, `shuffle_options`, `hide_results_until_closes`, `members_only`, `country_codes`, `close_date`, `media` | M | Low |
| To-do list creation | Checklist form (`ui/PollCreateActivity.java` in todo mode) | present `src/ui/session/content/compose/checklist_dialog.rs:61-125` | `inputMessageChecklist` | – | Low |
| To-do list: add tasks later, edit | `ui/TodoItemMenu.java` | absent | `addChecklistTasks`, `editMessageChecklist` | S | Low |
| Static location | Map with pin (`ui/LocationActivity.java`) | present `src/ui/session/content/compose/location_dialog.rs` | `inputMessageLocation` | – | Med |
| Venue / nearby places | Places list (`ui/Components/ChatAttachAlertLocationLayout.java`) | absent | `inputMessageVenue` | M | Low |
| Live location | "Share live location for …" (`SendLiveLocation*`) | absent | `inputMessageLocation.live_period`, `editMessageLiveLocation`, `updateActiveLiveLocationMessages` | M | Med |
| Contact | Contact picker (`ui/Components/ChatAttachAlertContactsLayout.java`) | present `src/ui/session/content/chat_action_bar/sending.rs:618-640` | `inputMessageContact` | – | Low |
| Dice by emoji | Typing a dice emoji sends a dice (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_action_bar/sending.rs:219` | `inputMessageDice` | – | Low |
| Sticker / GIF / custom emoji send | From the panel (`ui/Components/EmojiView.java`) | present `src/ui/session/content/content_picker.rs:2264,2322` | `inputMessageSticker`, `inputMessageAnimation` | – | High |
| Paid media send | Price on photo/video (`PaidMedia*`) | absent | `inputMessagePaidMedia` | M | Low |
| Paste image/files, drag and drop | Keyboard image insert (`ui/Components/ChatActivityEnterView.java`) | present `src/ui/session/content/chat_action_bar/sending.rs:659,703` | `inputFileLocal` | – | High |
| Long text split, caption limit | Split by server limits (`messenger/SendMessagesHelper.java`) | present `src/ui/session/content/chat_action_bar/text_split.rs`, `sending.rs:237-277` | options `message_text_length_max`, `message_caption_length_max` | – | Med |
| Attach menu: photo/video, file, music | Tabs (`ui/Components/ChatAttachAlert.java`, `ChatAttachAlertDocumentLayout`, `ChatAttachAlertAudioLayout`) | present through the system file chooser (`src/ui/session/content/chat_action_bar/sending.rs:492`; audio → `send_media_window.rs:892`) | `inputMessagePhoto`, `inputMessageVideo`, `inputMessageDocument`, `inputMessageAudio` | – | High |
| Attach menu: bots / mini apps | Bot tabs (`ui/bots/ChatAttachAlertBotWebViewLayout.java`) | absent | `getAttachmentMenuBot`, `openWebApp`, `updateAttachmentMenuBots` | L | Med |
| Attach menu: quick replies | Tab (`ui/Business/ChatAttachAlertQuickRepliesLayout.java`) | absent | `sendQuickReplyShortcutMessages` | S | Low |
| Attach menu: rich message editor | Tab (`ui/iv/ChatAttachAlertRichLayout.java`, `ui/iv/RichEditor.java`) | absent | `inputMessageRichMessage` | L | Low |
| Attach menu: Gram / wallet transfer | Tab (`ui/Components/ChatAttachAlertGramLayout.java`) | absent (not in TDLib 1.8.66, inferred) | – | L | Low |
| Voice message send | Recorded voice (`ui/Components/ChatActivityEnterView.java`) | present `src/ui/session/content/chat_action_bar/recording.rs:195` | `inputMessageVoiceNote` | – | High |
| Video message (round) send | Recorded round video (`ui/Components/InstantCameraView2.java`) | absent: no `inputMessageVideoNote` in `src/` | `inputMessageVideoNote` | L | High |

### Media

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Voice recording: start, timer, level, waveform, cancel, send | Hold or lock to record (`ui/Components/ChatActivityEnterView.java`) | present, hands-free only, needs `gst-launch-1.0` (`src/ui/session/content/chat_action_bar/recording.rs:1-6`, `compose/voice_recorder.rs:1-10`) | `inputMessageVoiceNote` | – | High |
| Pause / resume recording | Pause button while locked (`ui/Components/ChatActivityEnterView.java`) | absent | – | M | Low |
| Listen before sending, trim | Recorded preview with trim handles (`ui/Components/RecordedAudioPlayerView.java`) | absent: stop sends at once (`recording.rs:1-6`) | – | M | Med |
| View-once voice message | "1" toggle (`VoiceOnce*`) | absent: `self_destruct_type: None` (`recording.rs:206`) | `inputMessageVoiceNote.self_destruct_type` | S | Low |
| Voice recorder settings | `ui/AudioRecorderSettingsActivity.java` | absent | – | S | Low |
| Video message recording | Round camera overlay, front/back, lock (`ui/Components/InstantCameraView2.java`) | absent | `inputMessageVideoNote` | L | High |
| Round video settings | `ui/RoundVideoSettingsActivity.java` | absent | – | S | Low |
| In-app camera (photo/video) | Camera in the attach sheet (`ui/Components/ChatAttachAlertPhotoLayout.java`) | absent | `inputMessagePhoto`, `inputMessageVideo` | L | Med |
| Gallery picker with multi-select and preview | Grid + preview (`ui/Components/ChatAttachAlertPhotoLayoutPreview.java`) | partial: system file chooser, then a preview grid with caption (`src/ui/session/content/send_media_window.rs:462`); no in-app gallery | – | M | Med |
| Web image / GIF search picker | `ui/PhotoPickerSearchActivity.java` (`SearchImages`, `SearchGifs`) | absent | `getInlineQueryResults` with `photo_search_bot_username` / `animation_search_bot_username` | S | Low |
| Photo editor: crop, rotate | `ui/Components/PhotoCropView.java` | absent | – | M | Med |
| Photo editor: filters, draw, text, stickers | `ui/Components/PhotoFilterView.java`, `ui/Components/Paint/` | absent | – | L | Low |
| Video editor: trim, mute, quality, cover | `ui/Components/VideoTimelineView.java`, `ui/PhotoViewer.java` | absent | `inputMessageVideo` (`cover`, `start_timestamp`) | L | Low |
| Viewer: zoom, pan, pinch, rotate | `ui/PhotoViewer.java` | present `src/ui/session/content/media_viewer.rs:146-152`, `media/zoom_picture.rs:2` | – | – | High |
| Viewer: move between the chat's media | Swipe (`ui/PhotoViewer.java`) | present `src/ui/session/content/media_viewer.rs:144-145,657-740` | `searchChatMessages` (`searchMessagesFilterPhotoAndVideo`) | – | High |
| Viewer: caption, sender, date | Overlay (`ui/Components/CaptionPhotoViewer.java`) | present `src/ui/session/content/media_viewer.rs:1-4` | – | – | Med |
| Viewer actions: save, copy image, open externally, show in chat | Menu (`ui/PhotoViewer.java`) | present `src/ui/session/content/media_viewer.blp:7-25` | – | – | High |
| Viewer actions: forward/share, delete, reply | Menu and bottom buttons (`ui/PhotoViewer.java`) | absent from the viewer menu (`media_viewer.blp:7-25`) | `forwardMessages`, `deleteMessages` | S | Med |
| Video controls: seek, volume, fullscreen | Player bar (`ui/Components/VideoPlayerSeekBar.java`) | present `src/ui/session/content/media_viewer.blp:262-331` | – | – | High |
| Video playback speed | Speed menu (`ui/ChooseSpeedLayout.java`) | absent (`src/ui/session/content/media_viewer.rs:6-8`) | – | M | Med |
| Picture-in-picture | PiP window (`ui/PhotoViewer.java`, `PipMinimize`) | absent | – | M | Low |
| Cast to TV | Chromecast (`ui/CastSync.java`) | absent (platform n/a) | – | L | Low |
| Audio player bar: prev/next, play, seek, close, continues across chats | Top bar (`ui/Components/FragmentContextView.java`) | present `src/ui/components/audio_player_bar.rs:1-3`, `src/model/audio_player.rs:223-243` | `searchChatMessages` (`searchMessagesFilterAudio`/`VoiceNote`) | – | Med |
| Full audio player: playlist list, shuffle, repeat | Player sheet (`ui/Components/AudioPlayerAlert.java`, `ShuffleList`, `RepeatSong`, `RepeatList`) | absent | – | M | Med |
| View-once media viewing | Countdown viewer (`ui/SecretMediaViewer.java`) | present (inferred: badge at `message_row/indicators.rs:272`, open reported at `media_viewer.rs:578`) | `openMessageContent` | – | Low |
| Sticker creation / editing | Sticker maker (`CreateSticker`, `NewStickerPack`) | absent | `uploadStickerFile`, `createNewStickerSet`, `addStickerToSet` | L | Low |
| Download manager (list, search, pause, remove) | Downloads tab in search (`ui/FilteredSearchView.java`) | present `src/ui/session/settings/downloads_page.rs:19-220` | `searchFileDownloads`, `toggleDownloadIsPaused`, `removeFileFromDownloads` | – | Med |

### Search

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Local and server chat search | Chats and contacts by name (`ui/Adapters/DialogsSearchAdapter.java`) | present `src/ui/session/sidebar/search/mod.rs:440`, `:516`, `:548` | `searchChats`, `searchChatsOnServer`, `searchContacts` | – | High |
| Global (public) chat search | "Global search" section (`ui/Adapters/DialogsSearchAdapter.java`) | present `src/ui/session/sidebar/search/mod.rs:581` | `searchPublicChats` | – | High |
| Message search across chats | "Messages" section (`ui/Adapters/DialogsSearchAdapter.java`) | present `src/ui/session/sidebar/search/mod.rs:700` | `searchMessages` | – | High |
| Chat-type filter for messages | All / Private / Groups / Channels (`ui/Adapters/DialogsSearchAdapter.java:96-99`) | absent (`chat_type_filter` is `None`, `src/ui/session/sidebar/search/mod.rs:705`) | `searchMessages.chat_type_filter` | S | Med |
| Date filter in global search | Date chips (`ui/Adapters/FiltersView.java:66`) | absent (`min_date`, `max_date` are 0, `search/mod.rs:706-707`) | `searchMessages.min_date/max_date` | S | Med |
| Person / chat filter in global search | "from" chip narrows to one chat (`ui/Adapters/FiltersView.java:64`) | absent | `searchChatMessages` | M | Med |
| Archive filter | `FILTER_TYPE_ARCHIVE` (`ui/Adapters/FiltersView.java:67`) | absent (`chat_list` is `None`) | `searchMessages.chat_list` | S | Low |
| Media / Links / Files / Music / Voice tabs | `ui/FilteredSearchView.java`, `ui/Adapters/FiltersView.java:76-80` | present `src/ui/session/sidebar/search/mod.rs:67-95` | `searchMessages.filter` | – | High |
| Channels tab | Own and recommended channels (`ui/Components/SearchViewPager.java:1570`) | absent | `getRecommendedChats` | M | Low |
| Apps tab | Mini-app catalogue (`ui/Components/SearchViewPager.java:1572`) | absent (mini apps not implemented) | `getGrossingWebAppBots`, `getTopChats` (`topChatCategoryWebAppBots`) | M | Low |
| Public posts tab | "Posts" with a daily limit and paid searches (`ui/Components/PostsSearchContainer.java`) | partial: free searches only, limit shown as a toast (`src/ui/session/sidebar/search/mod.rs:715-738`); no Stars payment, no limit counter | `searchPublicPosts`, `getPublicPostSearchLimits` | M | Low |
| Downloads tab | Recent downloads in search (`ui/Components/SearchDownloadsContainer.java`) | partial: downloads live in Settings (`src/ui/session/settings/downloads_page.rs`), not in search | `searchFileDownloads` | S | Low |
| Recent searches with clear | "Recent" + clear (`ui/Adapters/DialogsSearchAdapter.java`) | partial: list and clear-all (`src/ui/session/sidebar/search/mod.rs:167`, `:820`); no removal of one entry | `addRecentlyFoundChat`, `removeRecentlyFoundChat`, `clearRecentlyFoundChats` | S | Low |
| Frequent contacts row | "People" hints, long-press removes (`ui/Adapters/DialogsSearchAdapter.java:1966`) | partial: shown (`src/ui/session/sidebar/search/mod.rs:475`); cannot remove one | `getTopChats`, `removeTopChat` | S | Low |
| Hashtag completions | "Hashtags" with clear (`ui/Adapters/DialogsSearchAdapter.java:1946`) | partial: completions (`src/ui/session/sidebar/search/mod.rs:617`); no removal | `searchHashtags`, `removeRecentHashtag` | S | Low |
| Tap a hashtag in a message | Opens hashtag search with tabs This Chat / My Chats / Public Posts (`ui/Components/ChatSearchTabs.java`, `ui/Components/HashtagActivity.java`) | absent: a tap copies the tag to the clipboard (`src/ui/session/content/message_row/label.rs:891-893`) | `searchChatMessages`, `searchMessages`, `searchPublicMessagesByTag` | S | High |
| Stories found by hashtag | "N stories found" (`HashtagStoriesFound`) | absent | `searchPublicStoriesByTag` | M | Low |
| In-chat text search with next / previous | `ui/ChatActivity.java` search mode | present `src/ui/session/content/chat_history/search.rs:351-362`, `:755` | `searchChatMessages` | – | High |
| In-chat results as a list | List toggle (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history/search.rs:487` | – | – | Med |
| In-chat filter by sender | "from:" member picker (`SearchFrom`, `SearchMembers`) | present `src/ui/session/content/chat_history/search.rs:394-412`, `:940` | `searchChatMessages.sender_id`, `searchChatMembers` | – | Med |
| In-chat filter by message type | Not on Android (types live in shared media); our extra | present `src/ui/session/content/chat_history/search.rs:75-110` | `searchChatMessages.filter` | – | Low |
| Jump to date with calendar | Month grid with day previews (`ui/CalendarActivity.java`) | present inside search `src/ui/session/content/chat_history/search.rs:438`, `:1039`, `:1106` | `getChatMessageCalendar`, `getChatMessageByDate` | – | Med |
| Clear history for selected days | "Select Days" then "Clear History for these days" (`ui/CalendarActivity.java`) | absent | `deleteChatMessagesByDate` | S | Low |
| Search inside a forum topic | Search scoped to the topic (`ui/ChatActivity.java`) | present `src/ui/session/content/chat_history/search.rs:745-747` | `searchChatMessages.topic_id` | – | Med |
| Saved Messages tag search | Tag chips above results, tag names (`ui/Components/SearchTagsList.java`) | absent (`getSavedMessagesTags` never called; `updateSavedMessagesTags` dropped, `session/mod.rs:999`) | `getSavedMessagesTags`, `searchSavedMessages`, `setSavedMessagesTagLabel` | M | Med |
| Secret chat message search | Included in global and in-chat results (inferred for Android) | absent ("Secret chats … are not covered", `src/ui/session/content/chat_history/search.rs:1020`) | `searchSecretMessages` | S | Low |
| Search shortcut | Search icon in the header | present Ctrl+K and Ctrl+Shift+F (`src/application.rs:890`, `data/resources/ui/shortcuts.blp:33-40`) | – | – | Med |

### Profiles and management of groups and channels

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Profile header | Avatar, name, status or member count, verified/scam/premium badges (`ui/ProfileActivity.java`) | present `src/ui/session/content/chat_info_window.rs:296`, `src/ui/components/chat_title.rs:310`, `src/ui/session/profile/extras.rs:353` | `user`, `supergroup`, `userFullInfo` | – | High |
| Profile photo gallery | Swipe through all photos, video avatars play (`ui/Components/ProfileGalleryView.java`) | partial: photo list opens in the viewer (`src/ui/session/profile/photo_gallery.rs:71`, `:87`); video avatars shown as a static photo (inferred from `viewer_photo`, `photo_gallery.rs:33`) | `getUserProfilePhotos`, `searchChatMessages`+`searchMessagesFilterChatPhoto`, `chatPhoto.animation` | S | Med |
| Header action buttons | Message, mute, call, video, search, more (`ui/ProfileActivity.java`) | present `src/ui/session/content/chat_info_window.rs:395-465`, calls `src/ui/session/profile/extras.rs:191-197` | `setChatNotificationSettings`, `createCall` | – | High |
| Info rows | Phone, username, bio/about, birthday, link, each copyable (`ui/ProfileActivity.java` `phoneRow`, `usernameRow`, `bioRow`) | present `src/ui/session/content/chat_info_window.rs:780-899` | `userFullInfo`, `supergroupFullInfo` | – | High |
| Business hours and location in a profile | Opening hours with open/closed state, map row (`ui/Business/ProfileHoursCell.java`, `ProfileLocationCell.java`) | absent (business info is read only for own settings, `src/ui/session/business/mod.rs:73`) | `userFullInfo.business_info` | S | Med |
| Personal channel row | Channel shown in a user profile; chosen in own profile (`ui/ProfileActivity.java` `channelRow`) | absent | `userFullInfo.personal_chat_id`, `setPersonalChat`, `getSuitablePersonalChats` | S | Med |
| Note on a contact | Private note row (`ui/ProfileActivity.java` `noteRow`) | absent | `setUserNote` | S | Low |
| Profile music | Saved tracks on the profile (`ui/Components/ProfileMusicView.java`) | absent | `getUserProfileAudios`, `addProfileAudio`, `removeProfileAudio`, `setProfileAudioPosition` | M | Low |
| Groups in common | Tab `TAB_COMMON_GROUPS` (`ui/Components/SharedMediaLayout.java`) | present `src/ui/session/content/chat_info_window.rs:831`, `src/ui/session/profile/contacts.rs:173` | `getGroupsInCommon` | – | Med |
| Notifications row | Mute presets and per-chat settings (`ui/Components/ChatNotificationsPopupWrapper.java`, `ui/ProfileNotificationsActivity.java`) | present `src/ui/session/content/chat_info_window.rs:1019`, `:487` (mute only; custom sound and preview: see Settings) | `setChatNotificationSettings` | – | High |
| Shared media: media, files, links, music, voice, GIFs | Swipeable tabs 0-5 (`ui/Components/SharedMediaLayout.java`) | present as separate pages, shown only when the count is > 0 (`src/ui/session/content/chat_info_window.rs:1081`, `src/ui/session/profile/shared_media.rs:26-31`) | `searchChatMessages`, `getChatMessageCount` | – | High |
| Shared media: search, multi-select, date scrubber | Search within a tab, select to forward/delete, fast date scroll (`ui/Components/SharedMediaLayout.java`) | absent (list uses `gtk::NoSelection`, `src/ui/session/profile/shared_media.rs:363`; only "Show in Chat" `:221`) | `searchChatMessages`, `getChatSparseMessagePositions`, `getChatMessageCalendar` | M | Med |
| Shared media: polls tab | `TAB_POLL` (`ui/Components/SharedMediaLayout.java:216`) | absent | `searchMessagesFilterPoll` | S | Low |
| Stories on a profile | `TAB_STORIES`, `TAB_ARCHIVED_STORIES` | present `src/ui/session/profile/extras.rs:254`, `src/ui/session/stories/grid.rs:306`, `:312` | `getChatPostedToChatPageStories`, `getChatArchivedStories` | – | Med |
| Gifts on a profile | `TAB_GIFTS` (`ui/Gifts/ProfileGiftsContainer.java`) | partial: list (`src/ui/session/profile/extras.rs:272`); no collections | `getReceivedGifts`, `getGiftCollections` | M | Med |
| Similar channels | `TAB_RECOMMENDED_CHANNELS` | absent | `getChatSimilarChats`, `getChatSimilarChatCount`, `openChatSimilarChat` | S | Med |
| Bot previews tab | `TAB_BOT_PREVIEWS` | absent | `getBotMediaPreviews` | S | Low |
| Saved Messages tabs in own profile | `TAB_SAVED_DIALOGS`, `TAB_SAVED_MESSAGES` | partial: Saved Messages topics exist outside the profile (`src/ui/session/saved_messages/mod.rs`); no profile tab | `loadSavedMessagesTopics` | S | Low |
| Contact actions | Add, edit, delete contact, share my phone (`ui/ProfileActivity.java`, `ui/ContactAddActivity.java`) | present `src/ui/session/content/chat_info_window.rs:501-512`, `:593`, `:610`; editor `src/ui/session/profile/contacts.rs:40` | `addContact`, `removeContacts`, `sharePhoneNumber` | – | High |
| Share a contact/profile to a chat | `share_contact`, `share` menu items | absent in the profile menu | `sendMessage`+`inputMessageContact` | S | Med |
| Block / unblock | `block_contact` | present `src/ui/session/content/chat_info_window.rs:517-530`, `:666` | `setMessageSenderBlockList` | – | High |
| Report chat | Server-driven option tree with text step (`ui/ReportBottomSheet.java`) | present `src/ui/session/profile/report.rs:20-109` | `reportChat` | – | Med |
| Start secret chat from profile | `start_secret_chat` | present `src/ui/session/profile/extras.rs:214`, `:225` | `createNewSecretChat` | – | Med |
| Send a gift from profile | `gift_premium` | present `src/ui/session/profile/extras.rs:206` | `getAvailableGifts`, `sendGift` | – | Med |
| Bot profile actions | Add to group/channel with admin rights, privacy policy, open app, settings (`ui/ProfileActivity.java` `invite_to_group`, `bot_privacy`, `botAppRow`) | absent (only "About" text, `chat_info_window.rs:809`) | `addChatMember`, `setChatMemberStatus`, `botInfo.privacy_policy_url`, `getMainWebApp` | M | Med |
| Add a user to a group from their profile | `invite_to_group` | absent | `addChatMember` | S | Low |
| Profile QR code | Own/other profile and chat QR (`ui/QrShare/QrShareActivity.java`) | partial: QR only for invite links (`src/ui/session/profile/invite_links.rs:58`) | `getUserLink`, `usernames` | S | Med |
| Add shortcut to home screen | `add_shortcut` | absent (platform n/a) | – | – | Low |
| Auto-delete timer for a private chat | Timer popup in the chat/profile menu (`ui/Components/AutoDeletePopupWrapper.java`) | absent: only the group/channel edit page (`src/ui/session/profile/edit_chat.rs:439`) and secret chats (`src/ui/session/secret_chat/timer.rs:133`) | `setChatMessageAutoDeleteTime` | S | High |
| Leave / delete chat, clear history | Options incl. delete for both (`ui/Components/ClearHistoryAlert.java`) | present `src/ui/session/content/chat_info_window.rs:678-706`, `src/ui/session/sidebar/row/menu_actions.rs:490`, `:571` | `leaveChat`, `deleteChat`, `deleteChatHistory` | – | High |
| Statistics | "Statistics" for channels and groups, charts, post stats (`ui/StatisticActivity.java`) | absent, see section 2(a) | `getChatStatistics`, `getStatisticalGraph`, `getMessageStatistics` | L | High |
| Boosts | Level, boosters list, giveaways, link, level features (`ui/BoostsActivity.java`, `ui/ChannelBoostLayout.java`) | partial: status, own boost, link (`src/ui/session/premium/boosts.rs:115-309`); no boosters list, level features, manual slot reassign or giveaway creation, see 2(a) | `getChatBoostStatus`, `getChatBoosts`, `getChatBoostFeatures`, `boostChat` | M | Med |
| Monetisation | Ad revenue and Stars balance, graphs, withdrawal, transactions (`ui/ChannelMonetizationLayout.java`) | absent, see 2(a) | `getChatRevenueStatistics`, `getStarRevenueStatistics`, `getChatRevenueTransactions` | L | Med |
| Edit title, description, photo | `ui/ChatEditActivity.java` | present `src/ui/session/profile/edit_chat.rs:145`, `:147`, `:292`, `:306` | `setChatTitle`, `setChatDescription`, `setChatPhoto` | – | High |
| Video / emoji avatar, camera | `ui/Components/ImageUpdater.java`, `AvatarConstructorFragment.java` | absent: only `InputChatPhoto::Static` from a file (`src/ui/session/profile/mod.rs:403`) | `inputChatPhotoAnimation`, `inputChatPhotoSticker` | M | Low |
| Public/private type and link | Type choice, link check (`ui/ChatEditTypeActivity.java`) | partial: one public link field with validation (`src/ui/session/profile/edit_chat.rs:152-172`, `:383`); no collectible-username toggle/reorder, no list of own public chats at the limit | `setSupergroupUsername`, `toggleSupergroupUsernameIsActive`, `reorderSupergroupActiveUsernames`, `getCreatedPublicChats` | S | Med |
| Restrict saving content | Switch in the type screen (`RestrictSavingContent`) | absent | `toggleChatHasProtectedContent` | S | Med |
| Approve new members / join to send | Switches for public groups (`ui/ChatEditTypeActivity.java`) | absent | `toggleSupergroupJoinByRequest`, `toggleSupergroupJoinToSendMessages` | S | Med |
| Discussion group | Link, unlink, create (`ui/ChatLinkActivity.java`) | absent | `setChatDiscussionGroup`, `getSuitableDiscussionChats` | M | Med |
| Reactions configuration | All / some / none (`ui/ChatReactionsEditActivity.java`) | present incl. per-message limit (`src/ui/session/profile/reactions.rs:137-299`) | `setChatAvailableReactions` | – | Med |
| Slow mode | `ui/ChatUsersActivity.java` | present `src/ui/session/profile/edit_chat.rs:175`, `:398` | `setChatSlowModeDelay` | – | Med |
| History for new members | `ui/ChatEditActivity.java` | present `src/ui/session/profile/edit_chat.rs:178`, `:409` | `toggleSupergroupIsAllHistoryAvailable` | – | Low |
| Enable topics | Switch plus layout tabs/list (`ui/EnableTopicsActivity.java`) | partial: switch only (`edit_chat.rs:187`, `:418`); layout choice missing, `has_forum_tabs` passed through unchanged (`:186`) | `toggleSupergroupIsForum` | S | Low |
| Sign messages / show author profiles | Two switches (`ChannelSignMessages`, `ChannelSignMessagesWithProfile`) | partial: sign switch (`edit_chat.rs:197`, `:427`); "show profiles" not offered, value kept (`:196`) | `toggleSupergroupSignMessages` | S | Low |
| Auto-delete for group/channel | `ui/ChatEditActivity.java` | present `src/ui/session/profile/edit_chat.rs:206`, `:439` | `setChatMessageAutoDeleteTime` | – | Med |
| Auto-translation of a channel | `ChannelAutotranslation` | absent | `toggleSupergroupHasAutomaticTranslation` | S | Low |
| Chat appearance | Name/profile colour, emoji status, wallpaper, emoji pack, sticker pack (`ui/ChannelColorActivity.java`, `GroupColorActivity.java`, `GroupStickersActivity.java`) | absent for chats | `setChatAccentColor`, `setChatProfileAccentColor`, `setChatEmojiStatus`, `setChatBackground`, `setSupergroupStickerSet`, `setSupergroupCustomEmojiStickerSet` | M | Med |
| Post suggestions / channel direct messages setting | Enable and price (`ui/PostSuggestionsEditActivity.java`) | absent | `setChatDirectMessagesGroup` | S | Med |
| Channel direct messages chat, suggested posts | Topic list per user, offer/approve/decline (`ui/Stars/MessageSuggestionOfferSheet.java`) | absent (a direct-messages link opens the channel with a toast, `src/ui/session/link_handler.rs:1067-1074`) | `loadDirectMessagesChatTopics`, `getDirectMessagesChatTopicHistory`, `approveSuggestedPost`, `declineSuggestedPost`, `addOffer` | L | Med |
| Affiliate programs | `ui/bots/ChannelAffiliateProgramsFragment.java` | absent | `searchChatAffiliateProgram`, `connectAffiliateProgram`, `getConnectedAffiliatePrograms` | M | Low |
| Members list, search, add, remove | `ui/ChatUsersActivity.java` | present `src/ui/session/profile/members.rs:174`, `:224`, `:389`, `:683` | `searchChatMembers`, `getSupergroupMembers`, `addChatMembers`, `setChatMemberStatus` | – | High |
| Administrators, rights, custom title, dismiss | `ui/ChatRightsEditActivity.java` | present `src/ui/session/profile/members.rs:412`, `:537`, `src/ui/session/profile/admin_rights.rs:22-137` | `setChatMemberStatus` | – | High |
| Member tags | `ChannelMemberTags`, `EditAdminEditTags` | present `src/ui/session/profile/admin_rights.rs:103` | `setChatMemberTag` | – | Low |
| Transfer ownership | With 2FA password (`EditAdminTransferChangeOwner`) | absent | `canTransferOwnership`, `transferChatOwnership` | M | Low |
| Default permissions | Incl. per-media types (`ui/ChatUsersActivity.java`) | present `src/ui/session/profile/permissions.rs:54-82` | `setChatPermissions` | – | Med |
| Per-member restrictions with duration | `ui/ChatRightsEditActivity.java` | present `src/ui/session/profile/permissions.rs:98-174` | `setChatMemberStatus` | – | Med |
| Removed users list, unban | `ChannelBlacklist` | present `src/ui/session/profile/members.rs:180`, `:633` | `getSupergroupMembers` | – | Med |
| Restricted users list | Exceptions section in permissions | partial: "Restricted" chip on rows (`members.rs:274`); no separate restricted list (modes are Members/Administrators/Banned, `members.rs:177-180`) | `supergroupMembersFilterRestricted` | S | Low |
| Do not restrict boosters | `GroupNotRestrictBoosters` | absent | `setSupergroupUnrestrictBoostCount` | S | Low |
| Charge Stars for messages in a group | `GroupMessagesChargePrice` | absent | `setChatPaidMessageStarCount` | S | Low |
| Hide members | `ChannelHideMembers` | absent | `toggleSupergroupHasHiddenMembers` | S | Low |
| Aggressive anti-spam, false-positive report | `ChannelAntiSpamInfo2`, `ReportFalsePositive` (`ui/ChannelAdminLogActivity.java`) | absent | `toggleSupergroupHasAggressiveAntiSpamEnabled`, `reportSupergroupAntiSpamFalsePositive` | S | Low |
| Convert to supergroup / broadcast group | `ui/Components/GigagroupConvertAlert.java` | absent | `upgradeBasicGroupChatToSupergroupChat`, `toggleSupergroupIsBroadcastGroup` | S | Low |
| Invite links management | Primary link, create/edit (name, expiry, uses, approval), revoke, delete, QR (`ui/ManageLinksActivity.java`, `ui/LinkEditActivity.java`) | present `src/ui/session/profile/invite_links.rs:58`, `:225-237`, `:371-378`, `:654`, `:702` | `createChatInviteLink`, `editChatInviteLink`, `revokeChatInviteLink`, `replacePrimaryChatInviteLink` | – | High |
| Who joined by a link, other admins' links | `ui/Components/InviteLinkBottomSheet.java`, `LinksCreatedByOtherAdmins` | absent | `getChatInviteLinkMembers`, `getChatInviteLinkCounts` | S | Med |
| Subscription (paid) invite links | `RequireMonthlyFee` (`ui/LinkEditActivity.java`) | absent | `createChatSubscriptionInviteLink`, `editChatSubscriptionInviteLink` | S | Low |
| Join requests | List with search, approve/decline, bar in chat (`ui/MemberRequestsActivity.java`) | partial: list and approve/decline (`invite_links.rs:396-472`); no search, no approve-all, no in-chat bar | `getChatJoinRequests`, `processChatJoinRequest`, `processChatJoinRequests` | S | Med |
| Recent actions | Log with event-type and admin filters, search, expandable deleted messages (`ui/ChannelAdminLogActivity.java`) | partial: paged list of one-line descriptions (`src/ui/session/profile/event_log.rs:245`); query, filters and user list are always empty (`:275-281`) | `getChatEventLog`, `chatEventLogFilters` | M | Med |
| Create group | Pick members, name, photo (`ui/GroupCreateActivity.java`, `GroupCreateFinalActivity.java`) | present `src/ui/session/profile/create_chat.rs:35`, `:119`, `:145` | `createNewBasicGroupChat`, `createNewSupergroupChat` | – | High |
| Create channel | Name, then public/private link step, then subscribers (`ui/ChannelCreateActivity.java`) | partial: name, description, photo (`create_chat.rs:131`, `:162`); no type/link step in the flow (inferred from the single details page) | `createNewSupergroupChat`, `setSupergroupUsername` | S | Med |
| Edit own name, bio, username, birthday | `ui/ChangeNameActivity.java`, `ChangeUsernameActivity.java`, `UserInfoActivity.java` | present `src/ui/session/profile/own_profile.rs:69-76` | `setName`, `setBio`, `setUsername`, `setBirthdate` | – | High |
| Own profile photo | Set, delete, set as main, video/emoji avatar, public fallback photo | partial: set static (`own_profile.rs:199`, `is_public=false`), delete (`photo_gallery.rs:272`); no set-as-main, animation/sticker or fallback photo, no crop | `setProfilePhoto`, `inputChatPhotoPrevious`, `inputChatPhotoAnimation`, `inputChatPhotoSticker` | S | Med |
| Photo for a contact / suggest a photo | `ui/SuggestUserPhotoView.java` | absent | `setUserPersonalProfilePhoto`, `suggestUserProfilePhoto` | S | Low |
| Own name and profile colour | `ui/PeerColorActivity.java` | partial: colour ids only (`src/ui/session/profile/own_profile.rs:340`, `:356`, background emoji id passed as 0); no emoji pattern, no collectible colours | `setAccentColor`, `setProfileAccentColor`, `setUpgradedGiftColors` | S | Med |
| Emoji status | `ui/SelectAnimatedEmojiDialog.java` | present `src/ui/session/profile/extras.rs:313`, `src/ui/session/premium/emoji_status.rs` | `setEmojiStatus` | – | Med |
| Multiple usernames | Activate and reorder (`ui/ChangeUsernameActivity.java`) | absent | `toggleUsernameIsActive`, `reorderActiveUsernames` | S | Low |
| Create / edit topic with icon | `ui/TopicCreateFragment.java` | present `src/ui/session/forum/mod.rs:146`, `:212`, `:225` | `createForumTopic`, `editForumTopic`, `getForumTopicDefaultIcons` | – | Med |
| Topic close, pin, hide General, delete, mute | `ui/TopicsFragment.java` | present `src/ui/session/sidebar/topic_row.rs:75-99`, `:314-372`, `:435` | `toggleForumTopicIsClosed`, `toggleForumTopicIsPinned`, `toggleGeneralForumTopicIsHidden`, `deleteForumTopic`, `setForumTopicNotificationSettings` | – | Med |
| Topic extras | Topic link, unpin all in topic, notification exceptions (`ui/TopicsNotifySettingsFragments.java`) | absent | `getForumTopicLink`, `unpinAllForumTopicMessages` | S | Low |
| Communities | Create, edit, chat list, requests (`ui/community/**`) | absent (not in TDLib 1.8.66: only `community*` types, `updateCommunity`, `messageChatAddedToCommunity`; no functions) | – | – | Low |

### Stories

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Stories strip in chat list | Rings with unread segments (`ui/Stories/DialogStoriesCell.java`) | present `src/ui/session/stories/strip.rs`, `ring.rs`, `src/model/active_stories_list.rs:227` | `loadActiveStories`, `updateChatActiveStories` | – | High |
| Viewer navigation | Tap sides, hold to pause, swipe between users (`ui/Stories/StoryViewer.java`, `PeerStoriesView.java`) | present: click, long-press, swipe, arrow keys, space (`src/ui/session/stories/viewer.rs:415-528`) | `openStory`, `closeStory` | – | High |
| Photo and video playback, mute | `ui/Stories/PeerStoriesView.java` | present `src/ui/session/stories/viewer.rs:259-271`, `:1003` | `story.content` | – | High |
| Story areas | Tappable location, link, reaction, message, weather, gift areas (`ui/Stories/StoryMediaAreasView.java`) | absent ("Story areas … are not drawn", `viewer.rs:8`) | `storyArea`, `storyAreaType*` | M | Med |
| Text reply | `ui/Stories/PeerStoriesView.java` | present `src/ui/session/stories/viewer.rs:1156-1203` | `sendMessage`+`inputMessageReplyToStory` | – | High |
| Reply with media, sticker, voice | Full composer in the viewer | absent (text entry only, `viewer.rs:327`) | `sendMessage` | M | Low |
| Like | Heart button (`ui/Stories/StoriesLikeButton.java`) | present `src/ui/session/stories/viewer.rs:356`, `:1240` | `setStoryReaction` | – | High |
| Any-emoji reaction | Long-press reaction picker | absent (heart only, `viewer.rs:34`, `:1220`) | `getStoryAvailableReactions`, `setStoryReaction` | S | Med |
| Viewers list | Views and reactions, search, sort, contacts first (`ui/Stories/SelfStoryViewsPage.java`) | partial: paged list (`src/ui/session/stories/viewers.rs:121-149`); no search or sort options | `getStoryInteractions` | S | Med |
| Channel story interactions | Reposts/reactions list for channel stories | absent | `getChatStoryInteractions` | S | Low |
| Privacy when posting | Everyone / contacts / close friends / selected, with exclusions (`ui/Stories/recorder/StoryPrivacyBottomSheet.java`) | present `src/ui/session/stories/post.rs:241`, `:456`, `:649`; kinds `src/model/story.rs:30` | `storyPrivacySettings*` | – | High |
| Close friends list | Edit list | present `src/ui/session/settings/close_friends.rs` | `getCloseFriends`, `setCloseFriends` | – | Med |
| Change privacy of a posted story | `StoryPrivacyAlertEditTitle` | present `src/ui/session/stories/viewer.rs:1122`, `post.rs:681` | `setStoryPrivacySettings` | – | Med |
| Stealth mode | `ui/Stories/StealthModeAlert.java` | present `src/ui/session/stories/strip.rs:679`, `:785` | `activateStoryStealthMode` | – | Low |
| Hide a user's stories / hidden list | Move to the archive list and back | present `src/ui/session/stories/strip.rs:661-666`, `:719`, `:836` | `setChatActiveStoriesList` | – | Med |
| Own archive, profile stories | `TAB_ARCHIVED_STORIES`, keep on profile | present `src/ui/session/stories/mod.rs:181-195`, `viewer.rs:1321` | `getChatArchivedStories`, `toggleStoryIsPostedToChatPage` | – | Med |
| Pin stories on the profile | `StoriesPinned` | absent | `setChatPinnedStories` | S | Low |
| Story albums | `ui/ProfileStoriesCollectionTabs.java` | absent (an album link opens the profile with a toast, `src/ui/session/link_handler.rs:1055-1060`) | `getChatStoryAlbums`, `getStoryAlbumStories`, `createStoryAlbum`, `addStoryAlbumStories` | M | Low |
| Post from a file | Gallery pick (`ui/Stories/recorder/GallerySheet.java`) | partial: file chooser, caption, period, keep, protect (`src/ui/session/stories/post.rs:406-570`); no re-encoding to story requirements (per `docs/ROADMAP.md`, not re-verified), videos over 60 s refused (`post.rs:539`) | `canPostStory`, `postStory` | M | High |
| Camera capture, dual camera | `ui/Stories/recorder/StoryRecorder.java`, `DualCameraView.java` | absent | `postStory` | L | Med |
| Story editor | Crop, draw, text, stickers, timeline trim, collage, music (`ui/Stories/recorder/PaintView.java`, `TimelineView.java`, `CollageLayout.java`) | absent | `postStory` | L | Med |
| Widgets when posting | Location, reaction, link, weather, audio (`StoryWidgetLocation`, `StoryLinkSheet.java`, `Weather.java`) | absent (`areas` passed as `None`, `post.rs:561`) | `inputStoryArea*` | M | Low |
| Formatted caption | Entities and links in the caption | absent (caption `entities: Vec::new()`, `post.rs:556`) | `formattedText` | S | Low |
| Drafts | `ui/Stories/recorder/DraftsController.java` | absent | – (client side) | M | Low |
| Edit a story | Replace media, caption, areas | partial: caption only (`src/ui/session/stories/post.rs:604-618`) | `editStory`, `editStoryCover` | S | Low |
| Delete a story | – | present `src/ui/session/stories/viewer.rs:1139`, `:1357` | `deleteStory` | – | Med |
| Share a story to a chat | `StoryShared` | present `src/ui/session/stories/viewer.rs:1376` (`ForwardWindow::new_for_story`, `forward_window.rs:201-263`) | `sendMessage`+`inputMessageStory` | – | Med |
| Repost a story | `StoryRepostCommented` | absent (`from_story_full_id` is `None`, `post.rs:566`) | `postStory.from_story_full_id` | S | Low |
| Post as a channel or group | `StoryPrivacyPublishAs` (`ui/Stories/recorder/SelectPeerView.java`), boosts needed | absent (always posts to own chat, `post.rs:334`, `:559`) | `getChatsToPostStories`, `canPostStory`, `postStory` | S | Med |
| Story statistics | `StoryStatistics`, see 2(a) | absent | `getStoryStatistics`, `getStoryPublicForwards` | M | Low |
| Live stories | Watch, comments, RTMP (`ui/Stories/LivePlayer.java`, `LiveCommentsView.java`) | absent ("Live stories are not supported yet", `viewer.rs:1024`) | `startLiveStory`, `joinLiveStory`, `getLiveStoryRtmpUrl` | L | Low |
| Report a story | Viewer menu | absent | `reportStory` | S | Low |
| Save story to gallery, copy link | `StorySave` | absent (menu has edit, privacy, profile, share, open chat, delete only, `viewer.rs:1116-1139`) | `story.can_be_forwarded`; link built from the username (inferred) | S | Low |
| Story notification settings | Per-user exceptions (`StoryAutoExceptions`) | absent | `getStoryNotificationSettingsExceptions`, `chatNotificationSettings.mute_stories` | S | Low |
| Search stories by hashtag / location | `ui/Stories/PublicStoriesList.java` | absent | `searchPublicStoriesByTag`, `searchPublicStoriesByLocation` | M | Low |

### Calls

Media transport: the build ships `NullMediaEngine` / `NullGroupMediaEngine`, whose `start` returns `EngineError::NotBuilt` (`src/model/calls/engine.rs:327-343`, `:481-526`). No audio or video is captured, sent or played. A 1:1 call reaches "connected, no audio in this build"; a video chat cannot be joined and stays in `JoinState::Viewing` (`src/model/calls/manager.rs:702-737`).

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| 1:1 call signalling | Create, ring, accept, decline, hang up, states (`ui/VoIPFragment.java`) | present `src/model/calls/manager.rs:427-488`, window `src/ui/session/calls/call_window.blp:83-152`, incoming notification `src/ui/session/calls/mod.rs:277` | `createCall`, `acceptCall`, `discardCall`, `sendCallSignalingData`, `updateCall` | – | High |
| 1:1 call audio | Voice through tgcalls | absent: no media engine (`src/model/calls/engine.rs:343`) | `callStateReady.servers`, `sendCallSignalingData` | L | High |
| 1:1 video, camera switch, screen share | `ui/Components/voip/VoIPTextureView.java`, `PrivateVideoPreviewDialogNew.java` | absent: the camera button exists (`call_window.blp:103`) but there is no engine | `callProtocol`, tgcalls | L | High |
| Key emoji | Four emoji, expandable explanation (`ui/Components/voip/EmojiRationalLayout.java`) | present `src/ui/session/calls/call_window.rs:148`, `:282` | `callStateReady.emojis` | – | Med |
| Mute, output device | Mic, speaker/bluetooth routing (`ui/Components/voip/VoIPButtonsLayout.java`) | partial: controls exist (`call_window.blp:83-93`, `call_window.rs:254`); no effect without an engine | tgcalls | – | High |
| Call bar while in a chat | Return-to-call strip | present `src/ui/session/calls/call_bar.rs:172` | – | – | Med |
| Picture-in-picture | `ui/Components/voip/VoIPPiPView.java` | absent | – | M | Low |
| Call rating and feedback | Stars, problem tags, comment, send logs (`ui/VoIPFeedbackActivity.java`, `ui/Components/voip/RateCallLayout.java`) | present `src/ui/session/calls/rating.rs:21-44`, `src/model/calls/manager.rs:302`, `:636`, `:655` | `sendCallRating`, `sendCallDebugInformation`, `sendCallLog` | – | Low |
| Calls history | List, missed filter, call back (`ui/CallLogActivity.java`) | present `src/ui/session/calls/history.rs:114-331`, entry `src/ui/session/sidebar/mod.blp:41` | `searchCallMessages` | – | Med |
| Delete calls from history | `DeleteAllCalls`, `DeleteCallsForEveryone` | absent | `deleteMessages`, `deleteAllCallMessages` | S | Low |
| Start a new group call (conference) | Create call link, QR, add people (`ui/CallLogActivity.java` `GroupCallCreate2`, `ui/CreateGroupCallSheet.java`) | absent | `createGroupCall`, `inviteGroupCallParticipant` | M | Med |
| Join a conference call | By link or invitation (`ui/GroupCallSheet.java`) | partial: invitation dialog and join call exist (`src/ui/session/calls/mod.rs:201-238`, `src/model/calls/manager.rs:795`); no media engine; E2E goes through `encryptGroupCallData` (`engine.rs:573`) | `joinGroupCall`, `declineGroupCallInvitation`, `encryptGroupCallData`, `decryptGroupCallData` | L | Med |
| Upgrade a 1:1 call to a group call | `VoipConferenceAddPeople` | absent (outcome text only, `src/model/calls/text.rs:43`) | `createGroupCall`, `inviteGroupCallParticipant` | M | Low |
| Video chat bar in a group | Join strip with title and count (`ui/Components/FragmentContextView.java`, inferred file) | present `src/ui/session/calls/video_chat_bar.rs:212-239` | `updateGroupCall`, `getGroupCall` | – | High |
| Start / schedule a video chat | Title, start time, RTMP option (`ui/GroupCallActivity.java`, `ui/Components/JoinCallAlert.java`) | present `src/ui/session/calls/group_call_window.rs:899-940`, start now `:328` | `createVideoChat`, `startScheduledVideoChat` | – | Med |
| Join a video chat | Audio, speaking indicators | partial: window, title, counts, recent speakers; the join fails with `NotBuilt`, participant list unavailable (`manager.rs:702-737`, `group_call_window.rs:525`) | `joinVideoChat`, `loadGroupCallParticipants` | L | High |
| Join as (speak as channel) | `ui/Components/JoinCallAlert.java` | absent (`participant_id` plumbed, no picker) | `getVideoChatAvailableParticipants`, `setVideoChatDefaultParticipant` | S | Low |
| Participant controls | Mute for all / for me, volume, lower hand (`ui/GroupCallActivity.java`) | partial: implemented (`src/ui/session/calls/participant_row.rs:196-285`); unreachable in practice because the list needs a joined call | `toggleGroupCallParticipantIsMuted`, `setGroupCallParticipantVolumeLevel`, `toggleGroupCallParticipantIsHandRaised` | – | Med |
| Raise hand, own mute | Mute button states (`MUTE_BUTTON_STATE_*`) | partial: buttons (`group_call_window.blp:140-152`, `.rs:578-594`); need a joined call | same as above | – | Med |
| Title edit, end for all | `edit_item`, `VoipGroupEndChat` | present `src/ui/session/calls/group_call_window.rs:668-707` | `setVideoChatTitle`, `endGroupCall` | – | Low |
| Invite link, invite members | `share_invite_link_item`, `ui/Components/GroupVoipInviteAlert.java` | present `src/ui/session/calls/group_call_window.rs:640`, `:815-871` | `getVideoChatInviteLink`, `inviteVideoChatParticipants` | – | Med |
| Revoke call link | `GroupCallCreatedLinkRevoke` | absent | `revokeGroupCallInviteLink` | S | Low |
| Who can speak | `eveyone_can_speak_item`, `admin_can_speak_item` | absent | `toggleVideoChatMuteNewParticipants` | S | Low |
| Group video, camera | `ui/Components/voip/GroupCallRenderersContainer.java` | absent | `toggleGroupCallIsMyVideoEnabled`, `toggleGroupCallIsMyVideoPaused` | L | Med |
| Screen sharing | `screen_capture_item` | absent | `startGroupCallScreenSharing`, `endGroupCallScreenSharing` | L | Med |
| Recording | `start_record_item` (`ui/Components/GroupCallRecordAlert.java`) | partial: "being recorded" indicator only (`group_call_window.blp:22`) | `startGroupCallRecording`, `endGroupCallRecording` | S | Low |
| Noise suppression, audio route | `noise_item`, `sound_item` | absent | tgcalls | M | Low |
| Messages in a call | `comments_enable_item`, message input | absent | `sendGroupCallMessage`, `toggleGroupCallAreMessagesAllowed` | M | Low |
| Live captions | `live_captions_item` (`ui/Components/voip/LiveCaptionsView.java`) | absent (not in TDLib 1.8.66, inferred: on-device recognition) | – | L | Low |
| Start reminder for a scheduled chat | `MUTE_BUTTON_STATE_SET_REMINDER` | absent | `toggleVideoChatEnabledStartNotification` | S | Low |
| RTMP live stream | Server URL and key, watch stream (`ui/RtmpStreamActivity.java`) | partial: URL/key dialog (`group_call_window.rs:727-768`); no stream playback, no key reset | `getVideoChatRtmpUrl`, `replaceVideoChatRtmpUrl`, `getGroupCallStreams`, `getGroupCallStreamSegment` | L | Low |

### Bots, mini apps, inline mode, payments, Stars, gifts

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Mini app window (web view + JS bridge) | Bottom sheet/fullscreen web view with a 64-event `web_app_*` bridge (`ui/bots/BotWebViewSheet.java`, `ui/web/BotWebViewContainer.java`) | absent: every entry point ends in a toast or the system browser | `openWebApp`, `closeWebApp`, `getWebAppUrl`, `getWebAppLinkUrl`, `getMainWebApp`, `sendWebAppData`, `getWebAppPlaceholder`, `updateWebAppMessageSent` | L | High |
| Inline button `webApp` | Opens the mini app in-app (`ui/bots/BotWebViewAttachedSheet.java`) | partial: `src/ui/session/content/message_row/bubble.rs:1662` opens the raw URL in the system browser, with no init data, so the app is not authorised | `openWebApp` | L | High |
| Reply-keyboard button `webApp` | Opens a simple web app that can `sendData` (`ui/bots/BotKeyboardView.java`) | absent: toast "Mini apps are not supported yet" (`src/ui/session/content/chat_action_bar/bot_keyboard.rs:238`) | `getWebAppUrl`, `sendWebAppData` | L | Med |
| Bot menu button (web app) | Composer "Menu"/custom-text button opens the bot's web app (`ui/bots/ChatActivityBotWebViewButton.java`, `ui/bots/BotCommandsMenuView.java`) | partial: `src/ui/session/content/chat_action_bar/mod.rs:923` launches the menu URL in the system browser | `openWebApp`, `botMenuButton` | L | High |
| Bot commands menu | Menu button lists the commands; tap sends, long-tap inserts (`ui/bots/BotCommandsMenuContainer.java`) | present `src/ui/session/content/chat_action_bar/mod.rs:917` (popover inserts the command), `/` completion in `src/ui/components/command_popup.rs` | `botCommands` from full info | – | High |
| Attachment-menu bots | Bots in the attach sheet, add/remove with a disclaimer (`ui/bots/ChatAttachAlertBotWebViewLayout.java`, `ui/WebAppDisclaimerAlert.java`) | absent: `updateAttachmentMenuBots` is dropped; link kind → toast (`src/ui/session/link_handler.rs:975`) | `getAttachmentMenuBot`, `toggleBotIsAddedToAttachmentMenu`, `updateAttachmentMenuBots` | L | Med |
| Main mini app / "Open App" button in bot profile and chat list | "Open" button launches the main web app (`ui/ProfileActivity.java`, `ui/bots/BotWebViewSheet.java`) | absent | `getMainWebApp` | L | High |
| Mini-app permissions: biometry, location, device storage, downloads, sensors, home-screen shortcut | Per-bot settings and prompts (`ui/bots/BotBiometry.java`, `BotLocation.java`, `BotStorage.java`, `BotDownloads.java`, `BotSensors.java`) | absent (depends on the mini app window; biometry and sensors are platform n/a) | `checkWebAppFileDownload`, `canBotSendMessages`, `allowBotToSendMessages` | M | Low |
| Mini app sets the user's emoji status | Confirmation sheet (`ui/bots/SetupEmojiStatusSheet.java`) | absent | `toggleBotCanManageEmojiStatus`, `setEmojiStatus` | S | Low |
| Mini app "share message" / prepared inline message | Sheet to pick a chat for a prepared message (`ui/bots/BotShareSheet.java`) | absent | `getPreparedInlineMessage`, `sendInlineQueryResultMessage` | M | Low |
| Apps search tab, recent and popular apps | "Apps" section of global search (`ui/DialogsActivity.java`, strings `SearchAppsMine`, `SearchAppsPopular`) | absent | `getTopChats(topChatCategoryWebAppBots)`, `getGrossingWebAppBots`, `searchWebApp` | M | Med |
| In-app browser with tabs, history, bookmarks, search engine, settings | (`ui/web/WebBrowserSettings.java`, `HistoryFragment.java`, `BookmarksFragment.java`, `AddressBarList.java`) | absent: links go to the system browser (`src/ui/session/link_handler.rs:154`); acceptable on desktop (inferred) | none | L | Low |
| Inline keyboard: `url` | Opens the link, with a confirmation for external ones (`ui/ChatActivity.java`) | present `src/ui/session/content/message_row/bubble.rs:1637` via `Session::open_link` → `getExternalLinkInfo` | `getExternalLinkInfo` | – | High |
| Inline keyboard: `loginUrl` | "Log in with Telegram" confirmation with a write-access checkbox (`ui/ChatActivity.java`) | present `src/ui/session/content/message_row/bubble.rs:1648`, `:406` | `getLoginUrlInfo`, `getLoginUrl` | – | Med |
| Inline keyboard: `callback` | Sends the callback, shows a toast/alert/URL answer (`ui/ChatActivity.java`, `messenger/SendMessagesHelper.java`) | partial: `src/ui/session/content/message_row/bubble.rs:1667` — the answer text is shown only when `show_alert` is set (non-alert answers are dropped), no progress indicator, the answer URL skips the link handler | `getCallbackQueryAnswer` | S | High |
| Inline keyboard: `callbackWithPassword` | Asks for the 2FA password, then sends (`ui/ChatActivity.java`) | absent: toast (`src/ui/session/content/message_row/bubble.rs:1715`) | `getCallbackQueryAnswer` + `callbackQueryPayloadDataWithPassword` | S | Low |
| Inline keyboard: `callbackGame` / games | Opens the game in a web view with score sharing (`ui/WebviewActivity.java`) | partial: `src/ui/session/content/message_row/game.rs:175` opens the game URL in the system browser; no in-app view, no share-score bridge | `getCallbackQueryAnswer(callbackQueryPayloadGame)` | M | Low |
| Inline keyboard: `switchInline` | Inserts `@bot query` here, or picks a target chat (`ui/ChatActivity.java`) | partial: `src/ui/session/content/message_row/bubble.rs:1725` — current chat only; "choose another chat" falls back to this chat with a toast | `targetChatChosen`, `getInlineQueryResults` | S | Med |
| Inline keyboard: `buy` | Opens the invoice or its receipt (`ui/PaymentFormActivity.java`) | present `src/ui/session/content/message_row/bubble.rs:1754`, `src/ui/session/content/message_row/invoice.rs:149` | `getPaymentForm`, `getPaymentReceipt` | – | Med |
| Inline keyboard: `copyText`, `user` | Copies text / opens the profile | present `src/ui/session/content/message_row/bubble.rs:1701`, `:1763` | – | – | Med |
| Reply keyboard: text, request phone, request location, request poll | (`ui/bots/BotKeyboardView.java`, `ui/ChatActivity.java`) | present `src/ui/session/content/chat_action_bar/bot_keyboard.rs:204-234` | `sendMessage`, `sharePhoneNumber` | – | High |
| Reply keyboard: request users / request chat / request managed bot | Opens a filtered picker and shares the choice (`ui/DialogsActivity.java`, `ui/Components/ChatAttachAlert.java`) | absent: toast (`src/ui/session/content/chat_action_bar/bot_keyboard.rs:235`) | `shareUsersWithBot`, `shareChatWithBot`, `createBot` | M | Med |
| Inline mode: query and results (article, photo, GIF, sticker, video, audio, voice, document, contact, location, venue, game) | Results strip or grid above the composer (`ui/Adapters/MentionsAdapter.java`, `ui/Cells/ContextLinkCell.java`) | present `src/ui/session/content/chat_action_bar/inline_bots.rs:161`, paging `:235`, send `:301`; 12 result kinds in `src/ui/session/content/compose/inline_results.rs` | `getInlineQueryResults`, `sendInlineQueryResultMessage` | – | High |
| Inline mode: location-based bots | Asks permission and sends the location with the query (`ui/Adapters/MentionsAdapter.java`) | absent: `user_location` is always `None` (`src/ui/session/content/chat_action_bar/inline_bots.rs:192`) | `getInlineQueryResults.user_location` | S | Low |
| Inline mode: "switch to PM" button | Opens the bot with a start parameter | present `src/ui/session/content/chat_action_bar/inline_bots.rs:354` | `sendBotStartMessage` | – | Low |
| Inline mode: web-app button above results | Opens the mini app | absent: toast (`src/ui/session/content/chat_action_bar/inline_bots.rs:389`) | `getWebAppUrl` | L | Low |
| Inline mode: recent inline bots as `@` suggestions; silent/scheduled sending of a result | (`ui/Adapters/MentionsAdapter.java`) | absent: no `getRecentInlineBots`/`topChatCategoryInlineBots`; the result is sent with `options = None` (`src/ui/session/content/chat_action_bar/inline_bots.rs:321`) | `getRecentInlineBots`, `getTopChats`, `messageSendOptions` | S | Low |
| Bot start: `/start` deep link with parameter | Start button, parameter passed | present `src/ui/session/link_handler.rs:966` (`start_bot`, confirmation unless autostart) | `sendBotStartMessage` | – | High |
| "Start" / "Restart" bar in an empty or blocked bot chat | Bottom button replaces the composer (`ui/ChatActivity.java`) | absent: no Start panel kind (`src/ui/session/content/chat_action_bar/panel.rs:72-86` has Unblock but no Start); the user types `/start` | `sendBotStartMessage` | S | High |
| Bot profile: description ("What can this bot do?") with photo/animation, in the empty chat | (`ui/Cells/BotHelpCell.java`) | absent: only the short description is shown, as "bio" (`src/ui/session/content/chat_info_window.rs:808`); `botInfo.description` is not rendered | `userFullInfo.bot_info` | S | Med |
| Bot profile: media previews | Story-like previews in the bot profile (`ui/Stories/bots/`) | absent | `getBotMediaPreviews` | M | Low |
| Bot profile: privacy policy, bot settings/help commands, report | Menu items (`ui/ProfileActivity.java`, string `BotPrivacyPolicy`) | absent (no reference to `privacy_policy` in `src/`) | `botInfo.privacy_policy_url`, `botCommands` | S | Low |
| Add bot to a group | Chat picker, then admin-rights screen (`ui/ChatRightsEditActivity.java`, `ui/DialogsActivity.java`) | partial: only via the `startgroup` link (`src/ui/session/link_handler.rs:695`); requested admin rights are not applied (comment `:709`); no "Add to Group" row in the bot profile | `addChatMember`, `setChatMemberStatus` | S | Med |
| Add bot to a channel as admin | Rights screen (`ui/ChatRightsEditActivity.java`) | absent: toast (`src/ui/session/link_handler.rs:978`) | `setChatMemberStatus` | S | Low |
| Bot creation and managed bots | Create a bot from a manager bot's request (`ui/ChatActivity.java`, string `ManagedBotChatInfo`) | absent: toast (`src/ui/session/link_handler.rs:978`, `src/ui/session/content/chat_action_bar/bot_keyboard.rs:235`) | `checkBotUsername`, `createBot`, `getOwnedBots` | M | Low |
| Bot verification (verify a chat on behalf of a bot) | (`ui/bots/BotVerifySheet.java`) | absent | `setMessageSenderBotVerification` | S | Low |
| Bot-owner editing: name, about, photo, previews; profile widget | (`ui/ChatEditActivity.java`, `ui/BotProfileWidgetActivity.java`) | absent (the widget is not in TDLib 1.8.66, per `docs/ROADMAP.md` §5 — not re-verified) | `setBotName`, `setBotInfoDescription`, `setBotProfilePhoto` | M | Low |
| Bot forum mode (topics in a bot chat) | "New topic / continue chat" prompts (strings `BotForum*`) | absent (inferred — nothing bot-forum-specific in `src/`) | `createForumTopic` in a bot chat | M | Low |
| Guest / ephemeral bot messages | "Visible only to you" messages (strings `EphemeralMessage*`, `GuestBotFor`) | absent (no `sendEphemeralMessage` call; rendering not determined) | `sendEphemeralMessage` | M | Low |
| AI agent providers, models and effort for bots | (`ui/bots/AgentConnectSheet.java`, `AgentModelMenu.java`, `AgentEffortSlider.java`) | absent (no matching TDLib 1.8.66 method found — inferred) | – | – | Low |
| Affiliate programs | Join, list, and set up for a bot or channel (`ui/bots/AffiliateProgramFragment.java`, `ChannelAffiliateProgramsFragment.java`) | absent: toast (`src/ui/session/link_handler.rs:1118`) | `searchAffiliatePrograms`, `connectAffiliateProgram`, `getConnectedAffiliatePrograms`, `setChatAffiliateProgram` | M | Low |
| Sponsored messages: show, click, "About this ad", report, hide | (`ui/SponsoredMessageInfoView.java`, `ui/RevenueSharingAdsInfoBottomSheet.java`, `ui/ReportBottomSheet.java`) | present `src/ui/session/content/chat_history.rs:933`, `src/model/sponsored_message.rs:101`/`:115`, `src/ui/session/content/message_row/bubble.rs:425`/`:457` | `getChatSponsoredMessages`, `clickChatSponsoredMessage`, `reportChatSponsoredMessage` | – | Med |
| Sponsored search results and video ads | (`ui/SearchAdsInfoBottomSheet.java`) | absent | `getSearchSponsoredChats`, `getVideoMessageAdvertisements` | S | Low |
| Payment form: invoice, order info, shipping options, tips, total | (`ui/PaymentFormActivity.java`) | present `src/ui/session/payments/form.rs:225`, `:367`, `:439`, `:649` | `getPaymentForm`, `validateOrderInfo`, `sendPaymentForm` | – | Med |
| Payment: new card entry (Stripe / Smart Glocal tokenisation), native pay | (`ui/PaymentFormActivity.java`) | absent: "Card payments are not supported in this build" (`src/ui/session/payments/form.rs:563`); the provider page opens in the browser | `inputCredentialsNew` | M | Med |
| Payment: saved card with 2FA temporary password | (`ui/PaymentFormActivity.java`) | present `src/ui/session/payments/form.rs:705-757` | `getTemporaryPasswordState`, `createTemporaryPassword`, `inputCredentialsSaved` | – | Low |
| Payment receipt | (`ui/PaymentFormActivity.java`) | present `src/ui/session/payments/mod.rs:77`, `:208` | `getPaymentReceipt` | – | Low |
| Clear saved payment and shipping info | Privacy settings row (`ui/PrivacySettingsActivity.java`) | absent | `deleteSavedOrderInfo`, `deleteSavedCredentials` | S | Low |
| Stars: balance and transaction history | (`ui/Stars/StarsIntroActivity.java`) | partial: `src/ui/session/premium/stars.rs:35`, `:157` — rows have no detail sheet, no incoming/outgoing tabs | `getStarTransactions`, `updateOwnedStarCount` | S | Med |
| Stars: top-up | In-app purchase or Fragment (`ui/Stars/StarsIntroActivity.java`) | absent: packs are listed with a store notice only (`src/ui/session/premium/stars.rs:256`) (platform n/a for store purchases) | `getStarPaymentOptions` | – | Med |
| Stars: subscriptions (list, cancel, renew, rejoin) | (`ui/Stars/StarsIntroActivity.java`, strings `StarsSubscription*`) | partial: list only (`src/ui/session/premium/stars.rs:213`); no cancel/renew; joining a paid-subscription invite link is refused (`src/ui/session/link_handler.rs:584`) | `editStarSubscription`, `reuseStarSubscription`, `getStarSubscriptions` | S | Med |
| Stars: pay Star invoices; unlock paid media | (`ui/Stars/StarsController.java`) | present `src/ui/session/payments/form.rs:86`, `src/ui/session/content/message_row/paid_media.rs:101` | `sendPaymentForm` | – | Med |
| Stars: send paid media | Price on attached photo/video (`ui/Components/ChatAttachAlert.java`) | absent: no `inputMessagePaidMedia` | `inputMessagePaidMedia` | M | Low |
| Stars: paid reactions | Slider sheet, anonymity, top senders (`ui/Stars/StarsReactionsSheet.java`) | partial: `src/ui/session/content/message_row/reactions.rs:738` adds and commits at once; no amount sheet beyond that path, no sender choice, no undo window (inferred from `:710` comment) | `addPendingPaidMessageReaction`, `commitPendingPaidMessageReactions`, `removePendingPaidMessageReactions`, `setPaidMessageReactionType` | M | Med |
| Stars revenue for bots and channels, withdrawal, ads account | (`ui/Stars/BotStarsActivity.java`, `ui/ChannelMonetizationLayout.java`) | absent | `getStarRevenueStatistics`, `getStarWithdrawalUrl`, `getStarAdAccountUrl` | M | Low |
| Gifts: send a gift (pick, text, hide name, pay for upgrade) | (`ui/Gifts/GiftSheet.java`, `ui/Gifts/SendGiftSheet.java`) | present `src/ui/session/premium/gifts.rs:598`, `:693`; reachable from the profile (`src/ui/session/profile/extras.rs:208`) | `getAvailableGifts`, `sendGift` | – | Med |
| Gifts: received gifts on a profile, details, show/hide, convert to Stars | (`ui/Gifts/ProfileGiftsContainer.java`, `ui/Stars/StarGiftSheet.java`) | present `src/ui/session/premium/gifts.rs:105`, `:274`, `:478`, `:530` | `getReceivedGifts`, `toggleGiftIsSaved`, `sellGift` | – | Med |
| Gifts: upgrade to a collectible, transfer, wear as status, pin, withdraw | (`ui/Stars/StarGiftSheet.java`, `ui/Stars/StarGiftPreviewSheet.java`) | absent: collectible attributes are displayed only (`src/ui/session/premium/gifts.rs:395`) | `getGiftUpgradePreview`, `upgradeGift`, `transferGift`, `setPinnedGifts`, `getUpgradedGiftWithdrawalUrl`, `setEmojiStatus(emojiStatusTypeUpgradedGift)` | M | Med |
| Gifts: resale market, set price, buy resold | (`ui/Gifts/ResaleGiftsFragment.java`, `ui/Stars/SellGiftEnterPriceSheet.java`) | absent | `searchGiftsForResale`, `setGiftResalePrice`, `sendResoldGift` | M | Low |
| Gifts: collections, crafting, purchase offers, auctions | (`ui/Gifts/AuctionBidSheet.java`, `ui/Stars/CraftGiftSheet.java`, `ui/Stars/GiftOfferSheet.java`) | absent: links → toast (`src/ui/session/link_handler.rs:1103`) | `getGiftCollections`, `craftGift`, `sendGiftPurchaseOffer`, `processGiftPurchaseOffer`, `getGiftAuctionState`, `placeGiftAuctionBid` | L | Low |
| Gifts: gift settings (who can send, accepted types) | (`ui/PrivacyControlActivity.java`) | absent | `setGiftSettings` | S | Low |
| Gift messages in chat | Tappable gift bubble with View/Upgrade (`ui/Cells/ChatActionCell.java`) | partial: rendered as text service events (`src/ui/session/content/chat_history_row.rs:599-603`), not tappable | `getReceivedGift` | S | Med |
| Suggested-post offers (price in Stars/TON, time) | (`ui/Stars/MessageSuggestionOfferSheet.java`) | absent | `approveSuggestedPost`, `declineSuggestedPost`, `addOffer` | M | Low |
| TON balance, earnings withdrawal, in-app TON wallet | (`ui/TON/TONIntroActivity.java`, `ui/Wallet/WalletActivity.java`) | absent (wallet: not in TDLib 1.8.66; TON history exists as `getTonTransactions`) | `getTonTransactions`, `getGramRevenueStatistics`, `getGramWithdrawalUrl` | M | Low |
| Staked dice | (`ui/StakedDiceSheet.java`) | absent: no `inputMessageStakeDice`; `updateStakeDiceState` dropped | `getStakeDiceState`, `inputMessageStakeDice` | S | Low |

### Premium features

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Premium overview page | Feature carousel, tiers, subscribe (`ui/PremiumPreviewFragment.java`) | partial: `src/ui/session/premium/mod.rs:150` lists features, limits and offers as text; no per-feature preview pages; reachable from the main menu (`src/ui/session/sidebar/mod.rs:661`) | `getPremiumState`, `getPremiumFeatures`, `getPremiumLimit` | S | Med |
| Premium purchase | Store billing (`ui/PremiumPreviewFragment.java`) | absent (platform n/a: the schema offers only App Store / Google Play transactions; notice at `src/ui/session/premium/mod.rs:51`) | `assignStoreTransaction` | – | Med |
| "Limit reached" sheets | Sheet with the doubled limit and upsell (`ui/Components/Premium/LimitReachedBottomSheet.java`) | absent: raw TDLib error toasts (inferred; no limit dialog in `src/`) | `getPremiumLimit` | S | Med |
| Doubled limits themselves | Server-side | present (server-side; no client gating found) | – | – | Low |
| 4 GB uploads, faster downloads | Server-side, with upsell | present (server-side) (inferred) | – | – | Low |
| No ads | Hide sponsored messages | present "AdsHidden" path via report (`src/ui/session/content/message_row/bubble.rs:482`); no explicit toggle | `toggleHasSponsoredMessagesEnabled` | S | Low |
| Emoji status | Picker with durations, shown next to names (`ui/SelectAnimatedEmojiDialog.java`) | partial: `src/ui/session/premium/emoji_status.rs:89`, `:264`; shown in the chat title (`src/ui/components/chat_title.rs:252`); no search or categories, no collectible statuses, no "clear recent" | `setEmojiStatus`, `getRecentEmojiStatuses`, `getDefaultEmojiStatuses`, `getThemedEmojiStatuses`, `getUpgradedGiftEmojiStatuses`, `clearRecentEmojiStatuses` | S | Med |
| Custom emoji in messages, captions and reactions | Packs in the emoji panel; premium gating (`ui/Components/EmojiView.java`) | present `src/ui/session/content/content_picker.rs:369`, `:1301`, `:2243` | `getCustomEmojiStickers`, `textEntityTypeCustomEmoji` | – | High |
| Premium (unique) stickers with effects | Full-screen effect animation (`ui/Components/Premium/PremiumStickersPreviewRecycler.java`) | partial: the sticker itself is sent and shown; the premium effect animation is not played (inferred — no `premium_animation` use found) | `getPremiumStickers`, `stickerFullTypeRegular.premium_animation` | M | Low |
| Unique reactions (more reactions, custom emoji reactions) | (`ui/Components/Reactions/`) | present `src/ui/session/content/content_picker.rs:2243` | `addMessageReaction` | – | Med |
| Voice and video-note transcription | Button on the bubble, trial counter (`ui/Components/TranscribeButton.java`) | present `src/ui/session/content/message_row/transcription.rs:354` (trial handling `:84`) | `recognizeSpeech`, `rateSpeechRecognition`, `updateSpeechRecognitionTrial` | – | High |
| Translate one message | Sheet with a language choice (`ui/Components/TranslateAlert2.java`) | partial: `src/ui/session/content/message_menu_actions.rs:195` translates into the UI language only; no target-language picker | `translateMessageText`, `translateText` | S | High |
| Real-time translation of a whole chat | Top bar "Translate to …", per-chat toggle, auto-detect (`messenger/TranslateController.java`, `ui/Components/TranslateButton.java`) | absent: `updateChatIsTranslatable` dropped | `toggleChatIsTranslatable`, `translateMessageText` | M | High |
| "Do not translate" languages and translate settings | (`ui/RestrictedLanguagesSelectActivity.java`, `ui/LanguageSelectActivity.java`) | absent | client-side | S | Low |
| Saved Messages tags | Tag reactions in Saved, filter by tag, rename (`ui/Components/Reactions/`, strings `SavedTag*`) | absent: `updateSavedMessagesTags` dropped (`src/model/client_state_session/mod.rs:999`) | `getSavedMessagesTags`, `setSavedMessagesTagLabel`, `searchSavedMessages` | M | Med |
| Animated (video) profile photo; emoji profile photo | (`ui/Components/ImageUpdater.java`, `ui/PhotoViewer.java`) | absent: only `inputChatPhotoStatic` (`src/ui/session/profile/mod.rs:404`) | `setProfilePhoto` + `inputChatPhotoAnimation` / `inputChatPhotoSticker` | M | Low |
| Name colour and profile colour with background emoji | (`ui/PeerColorActivity.java`) | partial: `src/ui/session/profile/own_profile.rs:340`, `:356` pass background emoji id `0`; no emoji pattern picker, no collectible colours | `setAccentColor`, `setProfileAccentColor`, `setUpgradedGiftColors` | S | Med |
| Wallpaper for both sides of a chat | (`ui/ThemePreviewActivity.java`) | absent | `setChatBackground` | M | Low |
| Message privacy: restrict new chats, voice-message privacy | (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:459`; voice notes through the rule pages (`src/ui/session/settings/privacy_rule_page.rs:128`) | `setNewChatPrivacySettings`, `userPrivacySettingAllowPrivateVoiceAndVideoNoteMessages` | – | Med |
| Last seen / read time | "Read at …" in the message menu; hide read time (`ui/Components/MessagePrivateSeenView.java`) | present `src/ui/session/content/message_menu.rs:757`, `src/ui/session/settings/privacy_page.rs:441` | `getMessageReadDate`, `setReadDatePrivacySettings` | – | Med |
| Folder tags | Coloured folder tags in the chat list (`ui/FiltersSetupActivity.java`) | absent | `toggleChatFolderTags`, `chatFolder.color_id` | S | Low |
| Message effects | Effect picker on long-press of Send; effect animation (`ui/MessageSendPreview.java`) | absent: `effect_id: 0` (`src/ui/session/content/chat_action_bar/composer_actions.rs:76`); `updateAvailableMessageEffects` dropped | `getMessageEffect`, `messageSendOptions.effect_id` | M | Med |
| To-do lists (checklists) | Create, tick, let others add or tick (`ui/PollCreateActivity.java`, `ui/TodoItemMenu.java`) | partial: create (`src/ui/session/content/compose/checklist_dialog.rs:57`) and tick (`markChecklistTasksAsDone`); no adding tasks or editing | `inputMessageChecklist`, `markChecklistTasksAsDone`, `addChecklistTasks`, `editMessageChecklist` | S | Med |
| Stories perks: stealth mode | (`ui/Stories/StealthModeAlert.java`) | present `src/ui/session/stories/strip.rs:785` | `activateStoryStealthMode` | – | Low |
| Advanced chat management: auto-archive new chats | (`ui/ArchiveSettingsActivity.java`) | partial: can only be turned on from a suggestion banner (`src/ui/session/sidebar/banners.rs:252-254`); no settings row | `setArchiveChatListSettings` | – | Low |
| Premium app icons | (`ui/Components/Premium/PremiumAppIconsPreviewView.java`) | absent (platform n/a) | – | – | Low |
| Disable sharing in private chats | Feature id `SHARING_DISABLE` (`ui/PremiumPreviewFragment.java`) | absent | `toggleChatHasProtectedContent`, `processChatHasProtectedContentDisableRequest` | S | Low |
| AI editor / rich editor | Feature ids `AI_EDITOR`, `RICH_EDITOR` (`ui/iv/RichEditor.java`, `ui/iv/RichAIComposeSheet.java`) | absent | `composeTextWithAi`, `fixTextWithAi`, `inputMessageRichMessage` | L | Low |
| Gift Premium to a user (months tiers) | (`ui/Components/Premium/GiftPremiumBottomSheet.java`) | absent: toast (`src/ui/session/link_handler.rs:1094`) | `getPremiumGiftPaymentOptions` (payment is store-only; platform n/a) | – | Low |
| Premium gift codes: activate | (`ui/Components/Premium/boosts/GiftInfoBottomSheet.java`) | partial: via link only (`src/ui/session/link_handler.rs:1156`); the gift-code message in chat is a plain service text (`src/ui/session/content/chat_history_row.rs:600`), not tappable | `checkPremiumGiftCode`, `applyPremiumGiftCode` | S | Low |
| Giveaways: view and participation info | (`ui/Components/Premium/boosts/BoostDialogs.java`) | present `src/ui/session/content/message_row/giveaway.rs:87`, `src/ui/session/premium/boosts.rs:410` | `getGiveawayInfo` | – | Low |
| Giveaways: create (Premium or Stars), prepaid | (`ui/Components/Premium/boosts/BoostViaGiftsBottomSheet.java`) | absent (store payment; platform n/a for purchase) | `getPremiumGiveawayPaymentOptions`, `getStarGiveawayPaymentOptions`, `launchPrepaidGiveaway` | M | Low |
| Boost a chat, reassign a boost | (`ui/Components/Premium/boosts/ReassignBoostBottomSheet.java`, `ui/Components/Premium/LimitReachedBottomSheet.java`) | partial: `src/ui/session/premium/boosts.rs:259` boosts, slot chosen automatically (`:62`); no manual reassign picker, no level-features list | `getChatBoostStatus`, `getAvailableChatBoostSlots`, `boostChat`, `getChatBoostFeatures`, `getChatBoostLevelFeatures` | S | Med |
| Boosters list for admins | (`ui/BoostsActivity.java`, `ui/ChannelBoostLayout.java`) | absent | `getChatBoosts`, `getChatBoostLink` | M | Low |

### Business features

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Business settings hub | (`ui/Business/BusinessIntroActivity.java`) | present `src/ui/session/business/mod.rs:84`; reachable from the Premium page (`src/ui/session/premium/mod.rs:197`) and the `tg://settings/business` link | – | – | Low |
| Opening hours with time zone | (`ui/Business/OpeningHoursActivity.java`, `OpeningHoursDayActivity.java`, `TimezoneSelector.java`) | present `src/ui/session/business/hours.rs:186`, `:325` (intervals typed as text) | `setBusinessOpeningHours`, `getTimeZones` | – | Low |
| Location: address and map pin | Map picker (`ui/Business/LocationActivity.java`) | partial: `src/ui/session/business/mod.rs:215` — coordinates typed by hand, no map picker | `setBusinessLocation` | S | Low |
| Greeting message | Picks quick-reply messages, recipients, inactivity period (`ui/Business/GreetMessagesActivity.java`) | present `src/ui/session/business/messages.rs:195` | `setBusinessGreetingMessageSettings` | – | Low |
| Away message | Schedule always / outside hours / custom, offline-only (`ui/Business/AwayMessagesActivity.java`) | present `src/ui/session/business/messages.rs:319` | `setBusinessAwayMessageSettings` | – | Low |
| Recipients selection | Include/exclude categories and individually chosen chats (`ui/Business/BusinessRecipientsHelper.java`) | partial: `src/ui/session/business/messages.rs:71` — categories only; individually chosen chats are kept but cannot be edited (`:101-109`) | `businessRecipients` | S | Low |
| Quick replies: list, create, rename, delete | (`ui/Business/QuickRepliesActivity.java`) | partial: `src/ui/session/business/quick_replies.rs:72`, `:142`, `:220` — text messages only; no media or albums, no editing of a message, no reorder | `loadQuickReplyShortcuts`, `addQuickReplyShortcutMessage`, `addQuickReplyShortcutMessageAlbum`, `editQuickReplyMessage`, `reorderQuickReplyShortcuts` | M | Low |
| Quick replies: send from the composer (`/shortcut` suggestion, attach-menu tab) | (`ui/Business/ChatAttachAlertQuickRepliesLayout.java`, `ui/Adapters/MentionsAdapter.java`) | partial: only "Send to the Open Chat" inside settings (`src/ui/session/business/quick_replies.rs:340`); nothing in the composer (no quick-reply reference under `src/ui/session/content/`) | `sendQuickReplyShortcutMessages` | S | Med |
| Chatbot: connect, rights, recipients | (`ui/Business/ChatbotsActivity.java`) | partial: `src/ui/session/business/mod.rs:544` — bot found by exact username; a single "can reply" switch instead of the full rights list (`:567`) | `setBusinessConnectedBot`, `getBusinessConnectedBot`, `deleteBusinessConnectedBot`, `businessBotRights` | S | Low |
| Chatbot: per-chat bar (pause, resume, remove bot from this chat) | (`ui/Business/BusinessBotButton.java`) | absent: `updateChatBusinessBotManageBar` dropped (`src/model/client_state_session/mod.rs:957`) | `toggleBusinessConnectedBotChatIsPaused`, `removeBusinessConnectedBotFromChat` | S | Low |
| Chatbot: confirm a newly connected bot | Unconfirmed-session style prompt | present `src/ui/session/sidebar/banners.rs:158` | `confirmBusinessConnectedBot` | – | Low |
| Links to chat: create, edit text, name, delete, click count | (`ui/Business/BusinessLinksActivity.java`) | present `src/ui/session/business/mod.rs:368`, `:439` | `getBusinessChatLinks`, `createBusinessChatLink`, `editBusinessChatLink`, `deleteBusinessChatLink` | – | Low |
| Open a business chat link | Opens the chat with the draft | present `src/ui/session/link_handler.rs:1076` | `getBusinessChatLinkInfo` | – | Low |
| Intro / start page: title, message, sticker | (`ui/Business/BusinessIntroActivity.java`) | partial: `src/ui/session/business/mod.rs:300` — no sticker choice (`:325-328`) | `setBusinessStartPage`, `getGreetingStickers` | S | Low |
| Intro shown in an empty chat with a business | (`ui/Components/ChatGreetingsView.java`) | absent (no `business_info` use outside `src/ui/session/business/`) | `userFullInfo.business_info.start_page` | S | Med |
| Business rows in another user's profile: hours with open/closed state, location map | (`ui/Business/ProfileHoursCell.java`, `ProfileLocationCell.java`) | absent (same check) | `userFullInfo.business_info` | S | Med |
| Paid messages: price for incoming messages | (`ui/PrivacyControlActivity.java`, strings `PaidMessages*`) | present `src/ui/session/business/mod.rs:684`, `:745` | `setNewChatPrivacySettings`, option `paid_message_star_count_max` | – | Low |
| Paid messages: paying to send, price confirmation, resend | (`ui/Components/AlertsCreator.java`, `ui/ChatActivity.java`) | absent: resending needs "a payment in Stars, which is not supported yet" (`src/ui/session/content/message_row/mod.rs:1161`); no price confirmation in the send path (inferred) | `messageSendOptions.paid_message_star_count`, `resendMessages` | M | Med |
| Paid messages: exempt a user, refund, group price | (`ui/ProfileActivity.java`, `ui/ChatEditActivity.java`) | absent | `allowUnpaidMessagesFromUser`, `getPaidMessageRevenue`, `setChatPaidMessageStarCount`, `userPrivacySettingAllowUnpaidMessages` | S | Low |

### Contacts

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Contact list with search | `ui/ContactsActivity.java` | present `src/ui/session/contacts_window/mod.blp:16-108` | `getContacts`, `searchContacts` | – | High |
| Open a chat from a contact | Tap opens the chat (`ui/ContactsActivity.java`) | present `src/ui/session/contacts_window/mod.rs:134-145` (signal `contact-activated`) | `createPrivateChat` | – | High |
| Sort by name / last seen | Toggle in the header (`ui/ContactsActivity.java:343`) | partial: name only (`src/ui/session/contacts_window/mod.blp:80-84`) | `user.status` | S | Med |
| Add a contact by phone | `ui/NewContactBottomSheet.java` | present `src/ui/session/profile/contacts.rs:42-135` | `importContacts`, `addContact` | – | High |
| Edit a contact's name | `ui/ContactAddActivity.java` | present `src/ui/session/profile/contacts.rs:42`, `:114` | `addContact` | – | Med |
| Share my phone number | Checkbox when adding (`SharePhoneNumberWith`) | present `src/ui/session/profile/contacts.rs:67`, `src/ui/session/contacts_window/mod.rs:265` | `sharePhoneNumber` | – | Low |
| Delete a contact | `DeleteContact` | present `src/ui/session/contacts_window/mod.rs:301-309` | `removeContacts` | – | Med |
| Block from contacts | `BlockContact` | present `src/ui/session/contacts_window/mod.rs:280` | `setMessageSenderBlockList` | – | Low |
| Suggest a birthday to a contact | `ContactBirthday` (inferred from `ui/ContactAddActivity.java`) | absent | `suggestUserBirthdate` | S | Low |
| Phone book sync | "Sync Contacts", delete synced (`SyncContacts`) | absent (platform n/a: no system address book) | `changeImportedContacts`, `clearImportedContacts` | M | Low |
| Invite friends | SMS invites from the phone book (`ui/InviteContactsActivity.java`) | absent (platform n/a) | `getApplicationDownloadLink` | S | Low |
| My QR code | Share own QR (`ui/QrShare/QrShareActivity.java`) | absent (`getUserLink` never called) | `getUserLink` | S | Med |
| Scan a QR code | Camera scanner (`ui/CameraScanActivity.java`) | absent; `tg://` user-token and phone links pasted as text do resolve (`src/ui/session/link_handler.rs:930-944`) | `searchUserByToken` | M | Low |
| New group / secret chat / channel from contacts | Rows at the top (`ui/ContactsActivity.java:587`) | present through the main menu `src/ui/session/sidebar/mod.blp:12-24` | – | – | Low |
| Blocked users list | From privacy settings | present `src/ui/session/contacts_window/mod.rs:66`, `src/ui/session/profile/contacts.rs:202-266` | `getBlockedMessageSenders` | – | Med |
| Birthday shown on a contact | Profile row (`ui/ProfileActivity.java`) | present `src/ui/session/content/chat_info_window.rs:819-825` | `userFullInfo.birthdate` | – | Low |

### Settings: root and account

iOS cross-check: `SettingsUI/Sources/{Data and Storage, Privacy and Security, Notifications, Themes, Language Selection, Stickers, Search, Text Size, BubbleSettings}` and `TelegramUI/Components/Settings/*` list the same pages.

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Settings root with sections | Account, Chat settings, Privacy, Notifications, Data, Folders, Devices, Power saving, Language (`ui/SettingsActivity.java`) | present `src/ui/session/preferences_window.blp:12-170` (no Power saving, Stickers or Account rows; those live elsewhere) | – | – | High |
| Search in settings | Search over all settings rows and FAQ (`ui/SettingsActivity.java`, `ProfileActivity.SearchAdapter`) | absent | local | M | Med |
| Change phone number | Intro, new number, code (`ui/ActionIntroActivity.java`, `ui/LoginActivity.java`) | present `src/ui/session/settings/change_number.rs`, row `src/ui/session/settings/privacy_page.blp:56` | `sendPhoneNumberCode`, `checkPhoneNumberCode`, `resendPhoneNumberCode` | – | Med |
| Accounts list, add account | Accounts section with switch and add (`ui/SettingsActivity.java`) | present `src/ui/session/switcher.blp`, `src/ui/session/row.blp` | – | – | High |
| Ask a question | Opens the support chat (`ui/SettingsActivity.java`) | absent | `getSupportUser` | S | Low |
| Telegram FAQ | Opens the FAQ as Instant View (`ui/SettingsActivity.java`) | absent | `getWebPageInstantView` (URL) | S | Low |
| Telegram Features | Opens the tips channel (`ui/SettingsActivity.java`) | absent | `searchPublicChat` | S | Low |
| Privacy policy | Opens the policy URL (`ui/SettingsActivity.java`) | absent | – | S | Low |
| Premium entry | Row opens the premium screen (`ui/PremiumPreviewFragment.java`) | present `src/ui/session/sidebar/mod.rs:660` | `getPremiumState` | – | Med |
| Stars entry with balance | Row with balance (`ui/Stars/StarsIntroActivity.java`) | present `src/ui/session/sidebar/mod.rs:669` | `getStarTransactions` | – | Med |
| Business entry | Row opens business features (`ui/PremiumPreviewFragment.java`) | present `src/ui/session/sidebar/mod.rs:673` | – | – | Low |
| Send a gift entry | Row opens the recipient picker (`ui/Gifts/GiftRecipientSheet.java`) | partial: the gift flow exists (`src/ui/session/premium/gifts.rs:775`); no entry in the main menu or preferences | `getAvailableGifts`, `sendGift` | S | Low |
| Wallet and Gram earnings | Wallet row, earnings row (`ui/Wallet/WalletActivity.java`, `ui/TON/TONIntroActivity.java`) | absent (wallet not in TDLib 1.8.66) | `getGramRevenueStatistics` (earnings only) | L | Low |
| Debug menu | Send logs, clear logs, long-press debug menu (`ui/DebugSettingsActivity.java`) | partial: one switch "Enable Debug Options" `src/ui/session/preferences_window.blp:175` | `setLogVerbosityLevel` | S | Low |
| Version | Version footer (`ui/SettingsActivity.java`) | present `src/ui/session/preferences_window.blp:193` | – | – | Low |

### Settings: notifications and sounds

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Per-scope on/off | Private, groups, channels switches (`ui/NotificationsSettingsActivity.java`) | present `src/ui/session/settings/notifications_page.rs:150,385` | `setScopeNotificationSettings` | – | High |
| Per-scope message preview | Preview toggle per scope (`ui/NotificationsCustomSettingsActivity.java`) | present `src/ui/session/settings/notifications_page.rs:153` | `scopeNotificationSettings.show_preview` | – | High |
| Per-scope sound | Telegram tones, system tones, uploaded tones (`ui/NotificationsSoundActivity.java`) | partial: default / none / saved cloud sounds `src/ui/session/settings/notifications_page.rs:338-367`; no system tones; no code in `src/application.rs` plays the chosen sound (inferred: the choice only reaches the server) | `getSavedNotificationSounds`, `scopeNotificationSettings.sound_id` | S | Med |
| Upload or delete a custom sound | "Upload sound", delete (`ui/NotificationsSoundActivity.java`) | absent | `addSavedNotificationSound`, `removeSavedNotificationSound`, `updateSavedNotificationSounds` | S | Low |
| Exceptions list | Per scope, search, delete one or all (`ui/NotificationsCustomSettingsActivity.java`) | present `src/ui/session/settings/notification_exceptions_page.rs:95,135,176` (no search) | `getChatNotificationSettingsExceptions` | – | Med |
| Add an exception | Pick a chat and configure it (`ui/NotificationsCustomSettingsActivity.java`, `ui/ProfileNotificationsActivity.java`) | absent | `setChatNotificationSettings` | S | Med |
| Stories notifications | All / important only (auto), sender names, sound, exceptions (`ui/NotificationsCustomSettingsActivity.java`) | partial: on/off and "Show Sender's Name" `src/ui/session/settings/notifications_page.blp:46,51`; no "important only" mode, no story sound, no story exceptions | `scopeNotificationSettings.use_default_mute_stories`, `story_sound_id`, `getStoryNotificationSettingsExceptions` | S | Low |
| Reaction notifications | Messages and stories: nobody / contacts / everyone, preview, sound (`ui/NotificationsCustomSettingsActivity.java`) | present `src/ui/session/settings/notifications_page.blp:59-95`, `notifications_page.rs:421` (adds poll votes; no sound row) | `setReactionNotificationSettings` | – | Med |
| Per-chat mute for a period | 1h / 8h / 2d / custom / forever (`ui/Components/ChatNotificationsPopupWrapper.java`) | partial: 1h / 8h / 2d / forever `src/ui/session/sidebar/row_menu.blp:44-65`, toggle `src/ui/session/content/chat_info_window.rs:480`; no custom date | `setChatNotificationSettings` | S | High |
| Per-chat custom notifications | Custom sound, preview, per-chat reset (`ui/ProfileNotificationsActivity.java`) | absent (the exceptions page only shows "Custom sound or preview", `notification_exceptions_page.rs:42`) | `chatNotificationSettings.sound_id`, `show_preview` | S | Med |
| Per-chat popup, LED, vibration, importance, smart notifications | (`ui/ProfileNotificationsActivity.java`) | absent (platform n/a) | local | – | Low |
| Forum topic notifications | Per-topic mute and exceptions (`ui/TopicsNotifySettingsFragments.java`) | partial: topic mute `src/ui/session/sidebar/topic_row.rs:435`; no topic exceptions list or sound | `setForumTopicNotificationSettings` | S | Low |
| Call ringtone and vibration | (`ui/NotificationsSettingsActivity.java` callsRingtoneRow) | absent | local | S | Low |
| In-app sounds, vibrate, preview, in-chat sound | (`ui/NotificationsSettingsActivity.java` inapp*Row) | absent | local | S | Low |
| Event: contact joined Telegram | Toggle (`contactJoinedRow`) | absent | option `disable_contact_registered_notifications` | S | Low |
| Event: pinned messages | Toggle (`pinnedMessageRow`) | absent | `scopeNotificationSettings.disable_pinned_message_notifications` | S | Low |
| Badge counter | Show, include muted chats, count messages (`badgeNumber*Row`) | present `src/ui/session/settings/notifications_page.blp:101-109`, `src/application.rs:1179` | local | – | Med |
| Background service | Keep-alive service, background connection (`notificationsService*Row`) | present "Run in Background", "Start at Login" `src/ui/session/settings/notifications_page.blp:19,24` | local | – | High |
| Repeat notifications | Repeat interval (`repeatRow`) | absent | local | S | Low |
| Reset all notifications | Resets all custom settings (`resetNotificationsRow`) | absent | `resetAllNotificationSettings` | S | Low |

### Settings: privacy and security

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Phone number visibility | Everybody / contacts / nobody + exceptions (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:30` | `setUserPrivacySettingRules` (`userPrivacySettingShowPhoneNumber`) | – | High |
| Who can find me by number | Sub-option of phone number (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:34` | `userPrivacySettingAllowFindingByPhoneNumber` | – | Med |
| Last seen and online | Rules + exceptions (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:38` | `userPrivacySettingShowStatus` | – | High |
| Hide read time | Toggle inside last seen (`HideReadTime`) | present `src/ui/session/settings/privacy_page.blp:74` | `setReadDatePrivacySettings` | – | Med |
| Profile photo | Rules + exceptions (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:42` | `userPrivacySettingShowProfilePhoto` | – | Med |
| Public photo for restricted viewers | Set / update / remove a fallback photo (`SetPhotoForRest`) | absent (`setProfilePhoto` is always called with `is_public = false`, `own_profile.rs:199`) | `setProfilePhoto` (`is_public`) | S | Low |
| Bio | Rules (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:44` | `userPrivacySettingShowBio` | – | Low |
| Birthday | Rules (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:47` | `userPrivacySettingShowBirthdate` | – | Low |
| Gifts | Who sees gifts; accepted gift types; gift button in chats (`PrivacyGiftsType*`) | partial: visibility rule `src/ui/session/settings/privacy_page.rs:70`; no accepted types, no gift-button toggle | `userPrivacySettingAutosaveGifts`, `setGiftSettings` | S | Low |
| Saved music | Rules (`PrivacyMusic`) | present `src/ui/session/settings/privacy_page.rs:51` | `userPrivacySettingShowProfileAudio` | – | Low |
| Forwarded messages | Rules with preview (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:55` (no preview bubble) | `userPrivacySettingShowLinkInForwardedMessages` | – | Med |
| Calls | Who can call (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:57` | `userPrivacySettingAllowCalls` | – | Med |
| Peer-to-peer in calls | Separate rule (`PrivacyP2P`) | present `src/ui/session/settings/privacy_page.rs:60` | `userPrivacySettingAllowPeerToPeerCalls` | – | Low |
| Voice messages | Premium rule (`ui/PrivacyControlActivity.java`) | present `src/ui/session/settings/privacy_page.rs:64` | `userPrivacySettingAllowPrivateVoiceAndVideoNoteMessages` | – | Low |
| Messages | Everybody / contacts and Premium / charge Stars, price, fee exceptions (`PrivateMessages*`) | present `src/ui/session/settings/privacy_page.blp:80`, `privacy_page.rs:72`, price page `src/ui/session/business/mod.rs:189` | `setNewChatPrivacySettings`, `userPrivacySettingAllowUnpaidMessages` | – | Med |
| Groups and channels invites | Rules (`PrivacyInvites`) | present `src/ui/session/settings/privacy_page.rs:68` | `userPrivacySettingAllowChatInvites` | – | Med |
| Always / never exceptions | Add users or groups (`ui/PrivacyUsersActivity.java`) | present `src/ui/session/settings/privacy_rule_page.rs:231,286` | `userPrivacySettingRuleAllowUsers`, `…AllowChatMembers`, `…RestrictUsers` | – | Med |
| Blocked users | List, block, unblock (`ui/PrivacyUsersActivity.java`) | present `src/ui/session/settings/blocked_users_page.rs:91,147` | `getBlockedMessageSenders`, `setMessageSenderBlockList` | – | High |
| Passcode: set, change, off | PIN or password (`ui/PasscodeActivity.java`) | present `src/ui/session/settings/passcode_page.blp:14-39`, lock screen `lock_screen.rs` | local | – | Med |
| Passcode: auto-lock | Timeout (`AutoLock`) | present `src/ui/session/settings/passcode_page.blp:48` | local | – | Med |
| Passcode: biometric unlock | Fingerprint (`UnlockFingerprint`) | absent (platform n/a) | local | M | Low |
| Passcode: hide content in app switcher / screenshots | (`ScreenCaptureShowContent`) | absent (platform n/a) | local | – | Low |
| Two-step: set, change, turn off, hint | (`ui/TwoStepVerificationActivity.java`, `ui/TwoStepVerificationSetupActivity.java`) | present `src/ui/session/settings/two_step_page.blp:23-57` | `getPasswordState`, `setPassword` | – | High |
| Two-step: recovery email | Set, change, confirm by code | present `src/ui/session/settings/two_step_page.blp:63-96` | `setRecoveryEmailAddress`, `checkRecoveryEmailAddressCode` | – | Med |
| Two-step: forgot password | Email recovery, 7-day reset, cancel reset | present `src/ui/session/settings/two_step_page.blp:101-144` | `requestPasswordRecovery`, `recoverPassword`, `resetPassword`, `cancelPasswordReset` | – | Med |
| Passkeys | List, add, delete (`ui/PasskeysActivity.java`) | absent | `getLoginPasskeys`, `addLoginPasskey`, `removeLoginPasskey`, `getPasskeyParameters` | L | Low |
| Login email | Set or change (`emailLoginRow`) | present `src/ui/session/settings/two_step_page.blp:150-171`, `two_step_page.rs:631` (inside the two-step page) | `setLoginEmailAddress`, `checkLoginEmailAddressCode` | – | Low |
| Devices: list and details | Current and other sessions, IP, location, app (`ui/SessionsActivity.java`, `ui/SessionBottomSheet.java`) | present `src/ui/session/settings/active_sessions_page.rs:143,210` | `getActiveSessions` | – | High |
| Devices: terminate one / all others | (`ui/SessionsActivity.java`) | present `src/ui/session/settings/active_sessions_page.rs:303,321` | `terminateSession`, `terminateAllOtherSessions` | – | High |
| Devices: auto-terminate period | "If inactive for" | present `src/ui/session/settings/active_sessions_page.rs:105` | `setInactiveSessionTtl` | – | Low |
| Devices: accept calls / secret chats | Per-session toggles (`ui/SessionBottomSheet.java`) | present `src/ui/session/settings/active_sessions_page.rs:232,256` | `toggleSessionCanAcceptCalls`, `toggleSessionCanAcceptSecretChats` | – | Low |
| Devices: link desktop device | Camera scan of a QR code (`ui/CameraScanActivity.java`) | partial: pasting a `tg://login?token=` link `src/ui/session/settings/active_sessions_page.blp:58`, `active_sessions_page.rs:347`; no camera scanner | `confirmQrCodeAuthentication` | M | Med |
| Devices: login attempts | Unconfirmed sessions section (`LoginAttempts`) | present "Unconfirmed" label `active_sessions_page.rs:182`, confirm banner `src/ui/session/sidebar/banners.rs:152` | `updateUnconfirmedSession`, `confirmSession` | – | Med |
| Connected websites | List, disconnect one / all | present `src/ui/session/settings/connected_websites_page.rs:58,100` | `getConnectedWebsites`, `disconnectWebsite`, `disconnectAllWebsites` | – | Low |
| Clear payment and shipping info | (`paymentsClearRow`) | absent | `deleteSavedOrderInfo`, `deleteSavedCredentials` | S | Low |
| Bots biometry | Per-bot biometry access (`ui/bots/BotBiometrySettings.java`) | absent (platform n/a) | – | – | Low |
| Account self-destruct | "If away for" (`deleteAccountRow`) | present `src/ui/session/settings/privacy_page.blp:112`; also "Delete Account Now" `:128` | `setAccountTtl`, `deleteAccount` | – | Low |
| Default auto-delete timer | Off / 1 day / 1 week / 1 month / custom (`ui/AutoDeleteMessagesActivity.java`) | present `src/ui/session/settings/privacy_page.blp:86`, `privacy_page.rs:420` | `setDefaultMessageAutoDeleteTime` | – | Med |
| Contacts: suggest frequent contacts | Toggle (`contactsSuggestRow`) | absent | option `disable_top_chats` | S | Low |
| Secret chats: map preview provider | (`secretMapRow`) | absent | local | S | Low |
| Age verification | Flow from the sensitive content toggle (`AgeVerification*`) | absent (`updateAgeVerificationParameters` dropped) | `updateAgeVerificationParameters`, option `ignore_sensitive_content_restrictions` | M | Low |

### Settings: data and storage

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Storage usage by type | Chart and per-type sizes (`ui/CacheControlActivity.java`) | present `src/ui/session/settings/storage_usage_page.rs:260,275` (no chart) | `getStorageStatistics` | – | Med |
| Clear by type | Select types, clear (`ui/CacheControlActivity.java`) | present `src/ui/session/settings/storage_usage_page.rs:332,369` | `optimizeStorage` | – | Med |
| Clear by chat | Per-chat list and sheet (`ui/DialogCacheBottomSheet.java`) | present `src/ui/session/settings/storage_usage_page.rs:296,384` (whole chat, not per type within a chat) | `optimizeStorage` (`chat_ids`) | – | Low |
| Keep media | Separate periods for private, groups, channels, stories + per-chat exceptions (`ui/KeepMediaPopupView.java`, `ui/CacheChatsExceptionsFragment.java`) | partial: one global period `src/ui/session/settings/storage_usage_page.blp:30`; no per-type periods or exceptions | `optimizeStorage` (`ttl`), option `use_storage_optimizer` | S | Low |
| Maximum cache size | Slider (`MaxCacheSize`) | absent | `optimizeStorage` (`size`) | S | Low |
| Clear local database | (`ClearLocalDatabase`) | absent (no TDLib call for it) | – | – | Low |
| Network usage | Tabs all / mobile / Wi-Fi / roaming, sent and received per type, reset (`ui/DataUsage2Activity.java`) | partial: totals per type and reset `src/ui/session/settings/network_usage_page.rs:43,121`; no per-network tabs | `getNetworkStatistics`, `resetNetworkStatistics` | S | Low |
| Auto-download per network | Mobile / Wi-Fi / roaming (`ui/DataSettingsActivity.java`, `ui/DataAutoDownloadActivity.java`) | present `src/ui/session/settings/data_storage_page.blp:52`, model `src/model/auto_download.rs:74` (network kind from the metered flag; roaming is never detected, `auto_download.rs:82`) | local | – | Med |
| Auto-download per media and chat type, size limits | Photos / videos / files × contacts / private / groups / channels (`ui/DataAutoDownloadActivity.java`) | present `src/ui/session/settings/data_storage_page.blp:64-92`, `data_storage_page.rs:134` | local | – | Med |
| Auto-download presets | Low / medium / high / custom slider | absent | `getAutoDownloadSettingsPresets` | S | Low |
| Auto-download: stories, preload video / music | (`AutoDownloadStories`, `AutoDownloadPreload*`) | absent | local | S | Low |
| Reset auto-download | (`resetDownloadRow`) | present `src/ui/session/settings/data_storage_page.blp:108` | local | – | Low |
| Save to gallery | Per chat type, exceptions, size limit (`ui/SaveToGallerySettingsActivity.java`) | absent (platform n/a) | local | – | Low |
| Streaming | Stream videos and audio (`enableStreamRow`) | absent (no streaming, no setting) | local | S | Low |
| Autoplay GIFs / videos | Separate toggles (`ui/DataSettingsActivity.java`, `ui/LiteModeSettingsActivity.java`) | partial: only the master "Reduce Animations" and "Videos Playing at Once" `src/ui/session/settings/appearance_page.blp:94,119` | local | S | Med |
| Use less data for calls | Never / roaming / mobile / always (`useLessDataForCallsRow`) | absent | local | S | Low |
| Proxy list | Add, edit, delete, enable, disable (`ui/ProxyListActivity.java`) | present `src/ui/proxy_window.blp:13-47` (sidebar `src/ui/session/sidebar/mod.blp:273`, login `src/ui/login/phone_number.blp:23`; no row in preferences) | `addProxy`, `editProxy`, `removeProxy`, `enableProxy`, `disableProxy`, `getProxies` | – | High |
| Proxy types | SOCKS5, HTTP, MTProto (`ui/ProxySettingsActivity.java`) | present `src/ui/proxy_editor.blp:44-78` | `proxyTypeSocks5`, `proxyTypeHttp`, `proxyTypeMtproto` | – | High |
| Proxy status and ping | Checking / available / ping ms (`ui/ProxyListActivity.java`) | present `src/ui/proxy_row.rs:175`, `src/ui/proxy_editor.rs:332` | `testProxy`, `pingProxy` | – | Med |
| Proxy rotation | Auto-switch with timeout (`UseProxyRotation`) | present `src/ui/proxy_window.blp:38`, `src/model/proxy_manager.rs:143` | local | – | Med |
| Share proxy | Share link, QR code (`ShareQrCode`) | absent | `getInternalLink` (`internalLinkTypeProxy`) | S | Low |
| Delete all cloud drafts | (`clearDraftsRow`) | absent | `clearAllDraftMessages` | S | Low |
| Storage path | Internal / SD card (`storageNumRow`) | absent (platform n/a) | – | – | Low |

### Settings: appearance and chat settings

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Text size | Slider with preview (`ui/ThemeActivity.java` textSizeRow) | present `src/ui/session/settings/appearance_page.blp:29` (no preview) | local | – | High |
| Bubble corner radius | Slider (`bubbleRadiusRow`) | present `src/ui/session/settings/appearance_page.blp:40` | local | – | Low |
| Message style | Bubbles / plain (`messageStyleRow`) | absent | local | M | Low |
| Colour themes | Built-in theme list (`themeListRow`) | partial: light / dark / follow system only `src/ui/session/settings/appearance_page.blp:17,21`, menu switch `src/ui/session/sidebar/mod.rs:457` | local | M | Med |
| Accent colours | Per-theme accent list and picker (`themeAccentListRow`) | absent | local | M | Med |
| Custom themes | Create, edit colours, share, export, install by link (`ui/ThemePreviewActivity.java`, `ui/ThemeSetUrlActivity.java`) | absent | `internalLinkTypeTheme` (link only) | L | Low |
| Auto-night: system | (`nightSystemDefaultRow`) | present `src/ui/session/settings/appearance_page.blp:17` | local | – | Med |
| Auto-night: scheduled, sunset, brightness | (`nightScheduledRow`, `nightAutomaticRow`) | absent | local | S | Low |
| Wallpaper: pick from installed | Grid of backgrounds (`ui/WallpapersListActivity.java`) | present `src/ui/session/settings/backgrounds_page.rs:140,198` (text list; separate choice for light and dark) | `getInstalledBackgrounds`, `setDefaultBackground` | – | Med |
| Wallpaper: from a local image | "Select from gallery" | absent | `setDefaultBackground` (`inputBackgroundLocal`) | S | Med |
| Wallpaper: colour, gradient, pattern, blur, motion | Colour picker and pattern editor (`ui/WallpapersListActivity.java`, `ui/ThemePreviewActivity.java`) | absent | `backgroundTypeFill`, `backgroundTypePattern`, `backgroundTypeWallpaper` | M | Low |
| Wallpaper: search by colour | Web search (`SearchBackgrounds`) | absent | – | M | Low |
| Wallpaper: reset or delete | Reset all, delete selected | partial: "Use the Default Background" `src/ui/session/settings/backgrounds_page.rs:221`; no delete of installed ones | `deleteDefaultBackground`, `removeInstalledBackground`, `resetInstalledBackgrounds` | S | Low |
| In-app browser, search engine | (`browserRow`, `ui/web/WebBrowserSettings.java`) | absent | local | M | Low |
| Send by Enter | Toggle (`sendByEnterRow`) | present `src/ui/session/settings/appearance_page.blp:61` (as "Send with Ctrl+Enter") | local | – | Med |
| Next media on tap | (`nextMediaTapRow`) | absent | local | S | Low |
| Raise to listen / speak | (`raiseToListenRow`, `raiseToSpeakRow`) | absent (platform n/a) | – | – | Low |
| Pause music on record / on media | (`pauseOnRecordRow`, `pauseOnMediaRow`) | absent | local | S | Low |
| Microphone for voice messages | Built-in / Bluetooth (`bluetoothScoRow`) | absent | local | S | Low |
| Direct share, app icon | (`directShareRow`, `appIconSelectorRow`) | absent (platform n/a) | – | – | Low |
| Show sensitive content | Toggle (`sensitiveContentRow`) | present `src/ui/session/settings/appearance_page.blp:144`, `appearance_page.rs:251` | options `ignore_sensitive_content_restrictions`, `can_ignore_sensitive_content_restrictions` | – | Low |
| Distance units | Automatic / km / miles (`distanceRow`) | absent | local | S | Low |
| Contacts sort order | First / last name (`SortBy`) | absent | local | S | Low |
| Quick reaction | Pick from the reaction list (`ui/ReactionsDoubleTapManageActivity.java`) | partial: text entry for one emoji `src/ui/session/settings/appearance_page.blp:85`, `appearance_page.rs:315`; no picker, no custom emoji | `setDefaultReactionType` | S | Low |

### Settings: language

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Interface language | Official and custom packs, applied to the whole UI (`ui/LanguageSelectActivity.java`) | partial: lists server packs and stores the choice `src/ui/session/settings/language_page.rs:94,108`; UI strings are gettext (`po/`) and `updateLanguagePackStrings` is not handled, so the pack does not translate the interface (inferred) | `getLocalizationTargetInfo`, options `language_pack_id`, `localization_target` | M | Med |
| Language search | Search field | absent | local | S | Low |
| Show translate button | Toggle (`ShowTranslateButton`) | absent (the Translate menu item is always offered, `src/ui/session/content/message_menu_actions.rs:193`) | local | S | Low |
| Translate entire chats | Premium toggle and chat translate bar (`ShowTranslateChatButton`) | absent | `toggleChatIsTranslatable`, `translateMessageText` | M | Med |
| Do not translate | Language list (`ui/RestrictedLanguagesSelectActivity.java`) | absent | local | S | Low |

### Settings: chat folders

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Folder list, create | (`ui/FiltersSetupActivity.java`) | present `src/ui/session/settings/folders_page.blp:17-23`, `folders_page.rs:152` | `createChatFolder` | – | High |
| Chat type rules | Include contacts / non-contacts / groups / channels / bots; exclude muted / read / archived (`ui/FilterCreateActivity.java`) | present `src/ui/session/sidebar/chat_folder/edit_window.blp:113-193` | `chatFolder` | – | Med |
| Folder icon | Emoticon icon (`ui/FilterCreateActivity.java`) | present `src/ui/session/sidebar/chat_folder/edit_window.rs:231` | `chatFolderIcon` | – | Low |
| Animated emoji in folder name | Toggle (`FilterNameAnimations*`) | absent | `chatFolderName.animate_custom_emoji` | S | Low |
| Reorder folders on the settings page | Drag in the list (`FilterReorder`) | partial: reorder works in the sidebar bar (`src/ui/session/sidebar/chat_folder/row.rs:251`), not on the settings page | `reorderChatFolders` | S | Low |
| Tabs position | Top or left (`ui/FiltersSetupActivity.java`) | present "Vertical Folders" `src/ui/session/settings/appearance_page.blp:135` | local | – | Low |

### Settings: stickers and emoji

The sticker manager opens from the content picker, not from preferences.

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Installed sticker sets | List, reorder, archive, remove (`ui/StickersActivity.java`) | present `src/ui/session/content/content_picker/sticker_sets.rs:288-306,597,628` | `getInstalledStickerSets`, `reorderInstalledStickerSets`, `changeStickerSet` | – | Med |
| Trending sets | (`FeaturedStickers`) | present `src/ui/session/content/content_picker/sticker_sets.rs:475` | `getTrendingStickerSets` | – | Low |
| Archived sets | (`ui/ArchivedStickersActivity.java`) | present `src/ui/session/content/content_picker/sticker_sets.rs:513` | `getArchivedStickerSets` | – | Low |
| Emoji packs and masks management | Separate lists for emoji packs and masks | absent (the manager only passes `StickerType::Regular`, `sticker_sets.rs:448-598`) | `getInstalledStickerSets` (`stickerTypeCustomEmoji`, `stickerTypeMask`) | S | Low |
| Share or copy set link | (`StickersShare`, `StickersCopy`) | absent | `getInternalLink` (`internalLinkTypeStickerSet`) | S | Low |
| Sticker set viewer | Preview a set, add or remove (`ui/Components/StickersAlert.java`) | present `src/ui/session/link_handler.rs:984`, `src/ui/session/content/content_picker.rs:1898` | `searchStickerSet`, `changeStickerSet` | – | Med |
| Suggest stickers by emoji | All / installed / none (`SuggestStickers`) | partial: suggestions shown `src/ui/session/content/chat_action_bar/extras.rs:173`; no setting | `getStickers` | S | Low |
| Large emoji | Toggle (`LargeEmoji`) | present "Animated Emoji" `src/ui/session/settings/appearance_page.blp:70`, `appearance_page.rs:234` | option `disable_animated_emoji` | – | Low |
| Loop animated stickers | Toggle | present `src/ui/session/settings/appearance_page.blp:76` | local | – | Low |
| Dynamic pack order | Toggle (`DynamicPackOrder`) | absent | local | S | Low |
| Suggest animated emoji | Toggle (`SuggestAnimatedEmoji`) | absent | local | S | Low |

### Settings: power saving, speech, news

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Battery threshold | Slider "when below N %" (`ui/LiteModeSettingsActivity.java`) | present `src/ui/session/settings/appearance_page.blp:94,107` | local | – | Low |
| Animated stickers toggles | Keyboard / chat (`LiteOptionsStickers`) | partial: master "Reduce Animations" and loop toggle only | local | S | Low |
| Animated emoji toggles | Keyboard / reactions / chat (`LiteOptionsEmoji`) | partial: master switch and "Animated Emoji" only | local | S | Low |
| Chat effects toggles | Background, topics, spoilers, blur, scale, particles (`LiteOptionsChat`) | absent (no granular switches) | local | S | Low |
| Call animations, smooth transitions | (`LiteOptionsCalls`, `LiteSmoothTransitions`) | absent | local | S | Low |
| Speech-to-text settings | On-device models, live captions, dictation, cloud vs device (`ui/Dictation/SpeechSettingsActivity.java`) | absent (not in TDLib 1.8.66; on-device models) | – | L | Low |
| News feed settings | Interests, hidden channels, translate posts (`ui/NewsSettingsActivity.java`) | absent (not in TDLib 1.8.66) | – | – | Low |

Our settings pages matched to the official ones:

| Our page | Reached from | Official counterpart |
|---|---|---|
| `settings/notifications_page`, `notification_exceptions_page` | preferences "Notifications and Sounds" | `NotificationsSettingsActivity`, `NotificationsCustomSettingsActivity` |
| `settings/privacy_page`, `privacy_rule_page`, `blocked_users_page`, `close_friends.rs`, `change_number.rs` | preferences "Privacy and Security" | `PrivacySettingsActivity`, `PrivacyControlActivity`, `PrivacyUsersActivity` |
| `settings/active_sessions_page`, `connected_websites_page` | preferences "Devices", sidebar `sidebar.show-sessions` | `SessionsActivity`, `SessionBottomSheet` |
| `settings/two_step_page` | preferences "Two-Step Verification" | `TwoStepVerificationActivity`, `TwoStepVerificationSetupActivity`, login email |
| `settings/passcode_page`, `lock.rs`, `lock_screen` | preferences "Passcode Lock" | `PasscodeActivity` |
| `settings/data_storage_page`, `storage_usage_page`, `network_usage_page`, `downloads_page` | preferences "Data and Storage" | `DataSettingsActivity`, `CacheControlActivity`, `DataUsage2Activity`, `DataAutoDownloadActivity` |
| `settings/appearance_page`, `backgrounds_page`, `appearance_css.rs` | preferences "Appearance" | `ThemeActivity`, `WallpapersListActivity`, `LiteModeSettingsActivity`, `StickersActivity` (toggles) |
| `settings/language_page` | preferences "Language" | `LanguageSelectActivity` |
| `settings/folders_page`, `sidebar/chat_folder/*` | preferences "Chat Folders" | `FiltersSetupActivity`, `FilterCreateActivity`, `FilterChatlistActivity` |
| `ui/proxy_window`, `proxy_editor`, `proxy_row` | sidebar button, login screen | `ProxyListActivity`, `ProxySettingsActivity` |
| `profile/own_profile.rs` | main menu "Edit Profile" | `UserInfoActivity`, `PeerColorActivity` |

Ours only, with no official counterpart: "Start at Login", "Telegram Emoji", "Videos Playing at Once", "Delete Account Now", "Open Link from Clipboard".

Unwired settings: none found. Every row in the settings templates has a handler or a GSettings binding (`appearance_page.rs:109-251`, `notifications_page.rs:94-108,249,266`, `data_storage_page.rs:64-74`, `privacy_page.rs:188`). Two are wired with limited effect: the per-scope sound (no local playback found) and the language pack (does not translate the interface, inferred).

### Accounts

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Multiple accounts and switching | Up to 4 accounts (`messenger/UserConfig.java:27-28`) | present `src/ui/session/switcher.blp`, `src/ui/session/row.blp:34-42` (per-account unread) | one TDLib client per account | – | High |
| Account limit handling | 3, or 4 with Premium (`LimitReachedAccounts`) | absent (no cap found in `src/model/client_manager.rs`; inferred: unlimited) | – | S | Low |
| Phone login with country picker | `ui/LoginActivity.java` `VIEW_PHONE_INPUT` | present `src/ui/login/phone_number.blp`, `src/model/client_state_auth_phone_number.rs:67`, `:112` | `setAuthenticationPhoneNumber`, `getCountries` | – | High |
| Country guessed from the network | Pre-filled from SIM / IP | partial: taken from the system locale (`src/ui/components/phone_number_input.rs:19`); `getCountryCode` not used | `getCountryCode` | S | Low |
| Code via app, SMS, call, flash call, missed call, Fragment, word, phrase | Separate views per type (`ui/LoginActivity.java:242-274`) | partial: one code field labelled by type (`src/ui/login/code.rs:223-233`); no special input for missed-call digits or SMS word/phrase | `checkAuthenticationCode`, `authenticationCodeType*` | S | Med |
| Resend code / next delivery type | "Didn't get the code?" (`ui/LoginActivity.java`) | present `src/ui/login/code.rs:192`, `src/model/client_state_auth_code.rs:134` | `resendAuthenticationCode` | – | Med |
| Report a missing code | (inferred from `ui/LoginActivity.java`) | absent | `reportAuthenticationCodeMissing` | S | Low |
| Login email set-up and code | `VIEW_ADD_EMAIL`, `VIEW_CODE_EMAIL` | present `src/ui/login/email_address.blp`, `src/ui/login/email_code.blp`, `src/model/client_state_auth_email.rs:60-177` | `setAuthenticationEmailAddress`, `checkAuthenticationEmailCode`, `resetAuthenticationEmailAddress` | – | Med |
| Sign in with Google / Apple for the email step | `SignInWithGoogle` | absent (platform n/a) | `emailAddressAuthenticationGoogleId` | L | Low |
| Two-step password with hint | `VIEW_PASSWORD` | present `src/ui/login/password.blp:26-88`, `src/model/client_state_auth_password.rs:68` | `checkAuthenticationPassword` | – | High |
| Password recovery by email | `VIEW_RECOVER`, new password stages | present `src/ui/login/password.blp:107-218`, `src/model/client_state_auth_password.rs:86-101` | `requestAuthenticationPasswordRecovery`, `recoverAuthenticationPassword` | – | Med |
| Reset (delete) account when the password is lost | `VIEW_RESET_WAIT`, "Reset account" | present `src/ui/login/password.rs:235-258` | `deleteAccount` | – | Low |
| Registration with Terms of Service | `VIEW_REGISTER` | present `src/ui/login/registration.blp`, `src/model/client_state_auth_registration.rs:63` | `registerUser` | – | Med |
| QR login on this device | Show QR for another device to scan | present `src/ui/login/other_device.blp`, `src/model/client_state_auth_phone_number.rs:143` | `requestQrCodeAuthentication` | – | High |
| Passkey login | `ui/PasskeysActivity.java`, login button | absent | `getAuthenticationPasskeyParameters`, `checkAuthenticationPasskey` | L | Low |
| Premium-required login step | `VIEW_PAY` (`ui/LoginActivity.java:275`) | absent (`src/model/client_state_auth.rs:127` has no screen) | `authorizationStateWaitPremiumPurchase`, `checkAuthenticationPremiumPurchase` | M | Low |
| Proxy from the login screen | Proxy button on the intro | present `src/ui/login/phone_number.blp:25` | `addProxy` | – | Med |
| Test server | Debug menu backend switch | present `src/ui/session/switcher.blp:7-13` | `setTdlibParameters.use_test_dc` | – | Low |
| Log out | `ui/LogoutActivity.java` | present `src/ui/session/row.rs:200-223` | `logOut` | – | High |
| Log-out alternatives page | Add account, set passcode, clear cache, change number, contact support (`ui/LogoutActivity.java:267-282`) | absent (plain confirm dialog; each alternative exists elsewhere except contact support) | `getSupportUser` | S | Low |
| Updated Terms of Service prompt | Accept or delete account (`TosUpdateDecline`) | present `src/ui/session/server_prompts.rs:164-189`, `src/model/client_state_session/server_state.rs:162` | `updateTermsOfService`, `acceptTermsOfService` | – | Med |
| Service notifications and forced log-out | Server alerts | present `src/ui/session/server_prompts.rs:37-66` | `updateServiceNotification`, `destroy` | – | Med |
| Frozen account notice and appeal | Banner and sheet (`ui/AccountFrozenAlert.java`) | absent (`updateFreezeState` dropped, `session/mod.rs:980`) | `updateFreezeState` | S | Med |
| Website login approval | `ui/OAuthSheet.java` | absent (toast, `src/ui/session/link_handler.rs:1028`; `updateNewOauthRequest` dropped) | `getOauthLinkInfo`, `checkOauthRequestMatchCode`, `acceptOauthRequest`, `declineOauthRequest`, `updateNewOauthRequest` | M | Low |
| Wear OS pairing | `ui/WearAuthSheet.java` | absent (platform n/a) | – | – | Low |
| Intro slides | `ui/IntroActivity.java` | absent (login opens on "Welcome", `src/ui/login/phone_number.blp:31`) | – | S | Low |

### Notifications behaviour

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| New-message notification with sender, preview, avatar | `messenger/NotificationsController.java` | partial: built at `src/application.rs:995-1031`, but every `send_notification` call sits inside `if let Some(avatar) = chat.avatar()` with no `else` (`src/application.rs:1055-1113`), so a chat without a photo gets no desktop notification (read from code, not run) | `updateNotificationGroup`, `notificationTypeNewMessage` | S | High |
| Click opens the chat at the message | Content intent | present `src/application.rs:1050-1053` (`app.select-chat` with message and topic) | – | – | High |
| Withdraw when read elsewhere | Cancelled on read | present `src/application.rs:1115-1122` | `updateNotificationGroup.removed_notification_ids` | – | High |
| Tell the server a notification was dismissed | Delete intent | partial: on activation only (`src/application.rs:1117-1139`); a notification swept away in the shell stays active | `removeNotification`, `removeNotificationGroup` | M | Low |
| Reply from the notification | `RemoteInput` action (`messenger/NotificationsController.java:4834`, `:5240`) | absent (no buttons added to `gio::Notification`) | `sendMessage` | M | High |
| Mark as read from the notification | Action (`messenger/NotificationsController.java:5630`) | absent | `viewMessages` | S | High |
| Bot keyboard buttons in the notification | `messenger/NotificationsController.java:4822` | absent | `getCallbackQueryAnswer` | M | Low |
| Grouping per chat with a summary | `setGroup` (`messenger/NotificationsController.java:4669`) | partial: one desktop notification per TDLib notification, grouped only for withdrawal (`src/application.rs:977-988`) | options `notification_group_count_max`, `notification_group_size_max` | M | Med |
| Edited message updates its notification | Re-posted | absent (`updateNotification` not handled) | `updateNotification` | S | Low |
| Restore active notifications after restart | From stored state | absent (`updateActiveNotifications` not handled) | `updateActiveNotifications`, `updateHavePendingNotifications` | S | Low |
| Notification sound played | Channel sounds (`ui/NotificationsSoundActivity.java`) | partial: the sound id is stored in TDLib (`src/ui/session/settings/notifications_page.rs:201-217`); the app plays no sound itself (no audio call in `src/application.rs`) | `notification.is_silent`, `notificationSound` | M | Med |
| In-app sounds (sent / received in the open chat) | "In-Chat Sounds" (`messenger/NotificationsController.java:3402`) | absent | – | S | Low |
| In-app banner while another chat is open | "In-app notifications" | absent (desktop notification only) | – | M | Low |
| Unread badge | Launcher badge with muted / message-count options (`BadgeNumber*`) | partial: the count goes into the window title only (`src/application.rs:1181-1204`), both options present; no launcher badge | `updateUnreadMessageCount`, `updateUnreadChatCount` | M | Med |
| Incoming call notification | Full-screen call UI | present `src/application.rs:1035-1046`, withdrawn at `:1210` | `notificationTypeNewCall` | – | High |
| New secret chat notification | Shown as "Telegram" (`SecretChatName`) | absent (falls into `_ => None`, `src/application.rs:1047`) | `notificationTypeNewSecretChat` | S | Low |
| Forum topic in the title | Topic name in the header | present `src/application.rs:1011-1024` | `message.topic_id` | – | Low |
| Hide content when the app is locked | "New message" placeholder (`NotificationHiddenMessage`) | absent (no lock check in the notification path of `src/application.rs`) | – | S | Med |
| Global on/off | Per-type switches | present `src/application.rs:971` (`notifications-enabled`) plus scope settings | `setScopeNotificationSettings` | – | Med |
| Receive while the window is closed | Push / keep-alive service | present: background portal and autostart (`src/application.rs:114-135`, `:538-600`) | – | – | High |
| Popup notifications / bubbles / widgets | `ui/PopupNotificationActivity.java`, `BubbleMetadata` | absent (platform n/a) | – | – | Low |
| Mute shortcut | Not on Android; our extra | present Ctrl+Shift+M `src/ui/session/keyboard_nav.rs:68` | `setChatNotificationSettings` | – | Low |

### Secret chats

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Create | From profile or new-chat picker | present `src/ui/session/profile/extras.rs:225`, `src/ui/session/profile/create_chat.rs:49-63`, chat-row menu `src/ui/session/sidebar/row/menu_actions.rs:129` | `createNewSecretChat` | – | Med |
| Pending / cancelled states | Status in the chat | present `src/ui/session/secret_chat/state_bar.rs:40-41` | `updateSecretChat` | – | Med |
| Key visualisation | Image and hex (`ui/IdenticonActivity.java`) | present `src/ui/session/secret_chat/key_page.rs:38-98`, `identicon.rs`, entry `src/ui/session/profile/extras.rs:238` | `secretChat.key_hash` | – | Med |
| Self-destruct timer for the chat | Timer button in the header | present `src/ui/session/secret_chat/timer.rs:111-156`, placed at `src/ui/session/content/chat_history/chat_bars.rs:541` | `setChatMessageAutoDeleteTime` | – | High |
| Per-message countdown | Badge after viewing (`ui/SecretMediaViewer.java`) | present `src/ui/session/secret_chat/countdown.rs:167-206`, `src/ui/session/content/message_row/indicators.rs:270` | `message.self_destruct_type`, `openMessageContent` | – | Med |
| Per-media self-destruct on send | Timer in the photo/video send sheet | absent (`self_destruct_type: None`, `src/ui/session/content/send_media_window.rs:847`, `:870`) | `inputMessagePhoto.self_destruct_type` | S | Med |
| Screenshot notification | Sent when a screenshot is taken; service message shown | partial: incoming service message rendered (`src/ui/session/content/chat_history_row.rs:582`); none sent (the platform cannot detect screenshots, inferred) | `sendChatScreenshotTakenNotification`, `messageScreenshotTaken` | – | Low |
| No forwarding, no scheduling, no translation | Restricted actions | present `src/ui/session/content/chat_action_bar/sending.rs:426-429`, `src/ui/session/content/message_menu.rs:296-298` | `getMessageProperties` | – | Med |
| Link previews in secret chats | Opt-in setting (`ui/PrivacySettingsActivity.java` `secretWebpageRow`) | absent: previews are simply off in secret chats (`src/ui/session/content/chat_action_bar/link_preview.rs:79-83`) | `getLinkPreview` | S | Low |
| Close / delete | Cancel and delete for both | present `src/ui/session/secret_chat/mod.rs:99-138`, `src/ui/session/sidebar/row/menu_actions.rs:476-480` | `closeSecretChat`, `deleteChat` | – | Med |

### Sharing in/out, deep links, instant view

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Share-in from the OS: files, text, links | Share intent opens a chat picker, then sends (`ui/LaunchActivity.java`, `ui/DialogsActivity.java`) | absent: the `.desktop` file declares only `x-scheme-handler/tg`; `open_uri` ignores non-Telegram URIs (`src/application.rs:832-836`) | `sendMessage` | M | Med |
| Drag-and-drop and paste of files/images into a chat | (desktop equivalent of share-in) | present `src/ui/session/content/chat_action_bar/sending.rs:659`, `:703` | `sendMessage`, `sendMessageAlbum` | – | High |
| `tg:` / `t.me` handed over by the desktop or command line | (`ui/LaunchActivity.java` `handleIntent`) | present `src/application.rs:279`, `:832`; before login `:154` | `getInternalLinkType` | – | High |
| Open a link from the clipboard | – | present `src/ui/session/link_handler.rs:68` | – | – | Low |
| External link confirmation and login-widget links | "Open this link?" (`messenger/browser/Browser.java`, `ui/Components/AlertsCreator.java`) | present `src/ui/session/link_handler.rs:106-145`, `:203` (skipped in secret chats) | `getExternalLinkInfo`, `getExternalLink` | – | High |
| Copy message link | (`ui/ChatActivity.java`) | present `src/ui/session/content/message_menu.rs:68`, `src/ui/session/content/message_row/mod.rs:1254` | `getMessageLink` | – | Med |
| Own profile link and QR code; scan QR | (`ui/QrShare/QrShareActivity.java`, `ui/CameraScanActivity.java`) | absent for own profile (no `getUserLink`); QR exists only for invite links (`src/ui/session/profile/invite_links.rs:28`) and login; scanning is platform n/a | `getUserLink`, `searchUserByToken` | S | Low |
| Share a story to a chat / repost | (`ui/Components/ShareAlert.java`, `ui/Stories/StoryViewer.java`) | partial: sharing to a chat works (`src/ui/session/stories/viewer.rs:1376`); reposting as an own story is missing | `inputMessageStory` | S | Low |
| Chat import from other apps; export | Import via share intent (`ui/Components/ImportingAlert.java`) | absent (import is mobile-only in practice; export is not in Android either) | `getMessageFileType`, `importMessages` | M | Low |
| Web login `OAuth` requests | (`ui/OAuthSheet.java`) | absent: toast (`src/ui/session/link_handler.rs:1028`); `updateNewOauthRequest` dropped | `getOauthLinkInfo`, `checkOauthRequestMatchCode`, `acceptOauthRequest`, `declineOauthRequest` | M | Low |
| Telegram Passport | (`ui/PassportActivity.java`) | absent: toast (`src/ui/session/link_handler.rs:1025`) | `getPassportAuthorizationForm` and 10 more | L | Low |
| External actions from other apps (account picker, passport) | (`ui/ExternalActionActivity.java`) | absent (platform n/a) | – | – | Low |
| Instant View: open from link preview and `t.me/iv` | (`ui/ArticleViewer.java`) | present `src/ui/session/content/message_row/link_preview.rs:408`, `src/ui/session/link_handler.rs:1033`, `src/ui/session/instant_view/mod.rs:42` | `getWebPageInstantView` | – | Med |
| Instant View: all 32 `pageBlock*` kinds | (`ui/ArticleViewer.java`) | partial: each variant has an arm (`src/ui/session/instant_view/mod.rs`), but `pageBlockEmbedded` is a placeholder with "Open in Browser" (`:819-860`), `EmbeddedPost` and `Map` are link stubs (`:874`, `:1018`) | `pageBlock*` | M | Low |
| Instant View: anchors, details, related articles, RTL, view count, serif font, copy link, open original | (`ui/ArticleViewer.java`) | present `src/ui/session/instant_view/mod.rs:175-177`, `:296`, `:324`, `:424` | – | – | Low |
| Instant View: search in page, font-size control, text selection with quote/share, share to chat, bookmarks/history | (`ui/ArticleViewer.java:4799-4889`, `ui/web/WebActionBar.java`) | absent: the page menu has only Open Original / Copy Link / Serif Font (`src/ui/session/instant_view/mod.rs:175-177`) | – | S | Low |
| Link `internalLinkTypePublicChat` | Open chat or profile, draft text | present `src/ui/session/link_handler.rs:910` | `searchPublicChat` | – | High |
| Link `internalLinkTypeMessage` | Open the message, thread, or media timestamp | present `src/ui/session/link_handler.rs:921` (`open_message_link`; comment-thread and timestamp handling not determined) | `getMessageLinkInfo` | – | High |
| Link `internalLinkTypeMessageDraft` (`tg://share`) | Chat picker, then draft | present `src/ui/session/link_handler.rs:922` | `setChatDraftMessage` | – | Med |
| Link `internalLinkTypeUserPhoneNumber` | Open the user by phone | present `:929` | `searchUserByPhoneNumber` | – | Med |
| Link `internalLinkTypeUserToken` | Open the user by contact token | present `:943` | `searchUserByToken` | – | Low |
| Link `internalLinkTypeSavedMessages` | Open Saved Messages | present `:951` | – | – | Low |
| Link `internalLinkTypeMyProfilePage` | Own profile, section | partial: `:952` opens the profile; `section` ignored | – | S | Low |
| Link `internalLinkTypeChatSelection` | Chat list | present `:953` | – | – | Low |
| Link `internalLinkTypeSearch` | Search | present `:954` | – | – | Low |
| Link `internalLinkTypeContactsPage` | Contacts, section | partial: `:955` opens contacts; `section` ignored | – | S | Low |
| Link `internalLinkTypeNewPrivateChat` | New chat | present `:955` (contacts window) | – | – | Low |
| Link `internalLinkTypeChatInvite` | Join preview and join | partial: `:962`, `:538` — paid-subscription links refused (`:584`); join with verification refused (`:605`) | `checkChatInviteLink`, `joinChatByInviteLink` | S | High |
| Link `internalLinkTypeChatFolderInvite` | Add folder | present `:963`, `:644` (per-chat selection not determined) | `checkChatFolderInviteLink`, `addChatFolderByInviteLink` | – | Med |
| Link `internalLinkTypeBotStart` | Start bot | present `:966` | `sendBotStartMessage` | – | High |
| Link `internalLinkTypeBotStartInGroup` | Pick group, admin rights | partial: `:967`, `:695` — admin rights not applied | `addChatMember`, `setChatMemberStatus` | S | Med |
| Link `internalLinkTypeBotAddToChannel` | Pick channel, rights | absent: toast `:978` | `setChatMemberStatus` | S | Low |
| Link `internalLinkTypeRequestManagedBot` | Create a managed bot | absent: toast `:978` | `createBot` | M | Low |
| Link `internalLinkTypeGame` | Share the game to a chat | partial: `:968` opens the bot chat plus a "not supported" toast | `inputMessageGame` | S | Low |
| Link `internalLinkTypeWebApp` | Open the mini app | absent: toast `:975` | `getWebAppLinkUrl` | L | High |
| Link `internalLinkTypeMainWebApp` | Open the main mini app | absent: toast `:975` | `getMainWebApp` | L | High |
| Link `internalLinkTypeAttachmentMenuBot` | Add or open an attach-menu bot | absent: toast `:975` | `getAttachmentMenuBot` | L | Med |
| Link `internalLinkTypeStickerSet` (stickers and emoji) | Pack preview, install | present `:983` (`expect_custom_emoji` not used) | `searchStickerSet`, `changeStickerSet` | – | High |
| Link `internalLinkTypeBackground` | Wallpaper preview | absent: toast `:991` | `searchBackground`, `setDefaultBackground` | M | Low |
| Link `internalLinkTypeTheme` | Theme preview | absent: toast `:995` | – | M | Low |
| Link `internalLinkTypeTextCompositionStyle` | Add AI text style | absent: toast `:996` | `addTextCompositionStyle` | M | Low |
| Link `internalLinkTypeLanguagePack` | Apply language | absent: toast `:1000` | `getLanguagePackInfo`, `setOption language_pack_id` | S | Low |
| Link `internalLinkTypeSettings` | Open the settings section | partial: `:1005`, `:1211-1308` — sections without their own page (`AskQuestion`, `Features`, `InAppBrowser`, `MyGrams`, `PowerSaving`, `QrCode`, `Search`) open the settings root | – | S | Low |
| Link `internalLinkTypeProxy` | Proxy sheet | present `:1008` | `addProxy` | – | Med |
| Link `internalLinkTypePhoneNumberConfirmation` | Confirm ownership by code | present `:1009`, `:805` | `sendPhoneNumberCode`, `checkPhoneNumberCode` | – | Low |
| Link `internalLinkTypeAuthenticationCode` | Fill in the login code | present `:1010` (shown with a warning when logged in; pre-login path in `src/application.rs:154`) | `checkAuthenticationCode` | – | Med |
| Link `internalLinkTypeQrCodeAuthentication` | Confirm another device | present `:1024`, `:851` | `confirmQrCodeAuthentication` | – | Med |
| Link `internalLinkTypePassportDataRequest` | Passport form | absent: toast `:1025` | `getPassportAuthorizationForm` | L | Low |
| Link `internalLinkTypeOauth` | Web login sheet | absent: toast `:1028` | `getOauthLinkInfo`, `acceptOauthRequest` | M | Low |
| Link `internalLinkTypeInstantView` | Reader | present `:1033` | `getWebPageInstantView` | – | Med |
| Link `internalLinkTypeUnknownDeepLink` | Server text / update prompt | present `:1034`, `:870` | `getDeepLinkInfo` | – | Low |
| Link `internalLinkTypeVideoChat` | Open/join the video chat | partial: `:1037` — `invite_hash` (join as speaker) not passed (`:1040`); no call media (calls slice) | `joinVideoChat` | S | Med |
| Link `internalLinkTypeGroupCall` | Join a conference call | present `:1045` (media: calls slice) | `joinGroupCall` | – | Low |
| Link `internalLinkTypeCallsPage` | Calls list | present `:1048` (`section` ignored) | – | – | Low |
| Link `internalLinkTypeStory` | Open the story | present `:1049` | `getStory` | – | Med |
| Link `internalLinkTypeNewStory` | Story composer | present `:1054` (`content_type` ignored) | – | – | Low |
| Link `internalLinkTypeStoryAlbum` | Open the album | absent: opens the profile plus toast `:1055-1060` | `getStoryAlbumStories` | M | Low |
| Link `internalLinkTypeLiveStory` | Join the live story | absent: toast `:1062` | `joinLiveStory` | L | Low |
| Link `internalLinkTypeNewGroupChat` / `NewChannelChat` | Creation screens | present `:1065-1066` | – | – | Low |
| Link `internalLinkTypeDirectMessagesChat` | Channel direct messages | absent: opens the channel plus toast `:1067-1074` | `getDirectMessagesChatTopic` etc. | L | Low |
| Link `internalLinkTypeBusinessChat` | Chat with draft | present `:1076` | `getBusinessChatLinkInfo` | – | Low |
| Link `internalLinkTypeInvoice` | Payment form | present `:1091` | `getPaymentForm(inputInvoiceName)` | – | Med |
| Link `internalLinkTypePremiumFeaturesPage` | Premium page | present `:1092` (`referrer` ignored) | – | – | Low |
| Link `internalLinkTypePremiumGiftCode` | Gift-code sheet | present `:1093`, `:1156` | `checkPremiumGiftCode`, `applyPremiumGiftCode` | – | Low |
| Link `internalLinkTypePremiumGiftPurchase` | Gift Premium flow | absent: toast `:1094` | `getPremiumGiftPaymentOptions` | – | Low |
| Link `internalLinkTypeRestorePurchases` | Restore store purchases | absent: explanatory toast `:1098` (platform n/a) | – | – | Low |
| Link `internalLinkTypeStarPurchase` | Top-up sheet for the amount | partial: `:1102` opens the Stars page; `star_count`/`purpose` ignored; no purchase | `getStarPaymentOptions` | – | Low |
| Link `internalLinkTypeGiftAuction` / `GiftCollection` / `UpgradedGift` | Auction, collection, collectible page | absent: toast `:1103` | `getGiftAuctionState`, `getGiftCollections`, `getUpgradedGift` | M | Med |
| Link `internalLinkTypeChatBoost` | Boost sheet | present `:1106` | `getChatBoostLinkInfo` | – | Low |
| Link `internalLinkTypeChatAffiliateProgram` | Affiliate bot with referrer | absent: toast `:1118` | `searchChatAffiliateProgram` | M | Low |

### Accessibility and keyboard

| Feature | Official behaviour (Android file) | Ours | TDLib | Effort | Vis |
|---|---|---|---|---|---|
| Screen-reader labels | 208 `AccDescr*` / `AccAction*` strings (`res/values/strings.xml`) | partial: 20 explicit accessibility annotations in all of `src/` and `data/resources`, 73 tooltips on template buttons; message rows, media and most custom-drawn widgets have none | – | L | Med |
| Reduce motion | "Animations" lite mode (`ui/LiteModeSettingsActivity.java`) | present: follows the system switch (`src/ui/activity.rs:173`, `src/ui/session/sidebar/row/swipe.rs:378`) plus `power-saving` settings | – | – | Low |
| High contrast | n/a on Android | partial: honoured in two widgets (`src/ui/components/circular_progress_bar.rs:74`, `src/ui/session/content/background.rs:522`) | – | M | Low |
| Formatting shortcuts | Ctrl+B/I/U/E/K/X/S/M/P in the input (`ui/Components/ChatActivityEnterView.java:8421-8444`) | present `data/resources/ui/shortcuts.blp:94-138` | – | – | Med |
| Send with Enter / Ctrl+Enter | "Send by Enter" (`ui/Components/ChatActivityEnterView.java:8877-8892`) | present (gsettings `send-with-ctrl-enter`, `src/ui/components/message_entry.rs:313`) | – | – | Med |
| Shortcuts help window | none on Android | present `data/resources/ui/shortcuts.blp`, `src/ui/window.rs:48` (Ctrl+?) | – | – | Low |
| Chat navigation by keyboard | none on Android | present: Alt+Up/Down, Ctrl+1…9, Ctrl+K, Escape (`src/application.rs:885-900`, `src/ui/session/keyboard_nav.rs:34-68`) | – | – | Med |
| Edit last message with Up | none on Android | present `src/ui/components/message_entry.rs:302` | – | – | Low |
| Keyboard control of mention / command popups | Touch list | present `src/ui/components/message_entry.rs:988-991`, `:1064-1067` | – | – | Low |
| Keyboard selection and actions on messages | none on Android | absent (no key handling for message focus, reply, delete found in `src/ui/session/content/chat_history.rs`) | – | M | Low |
| Right-to-left layout | Supported throughout | absent as an explicit feature (no direction handling found; GTK mirrors standard widgets) (inferred) | – | M | Low |

## 2. Specs for the two known complaints

### 2(a) Channel, group, post and story statistics

Android paths are relative to `TMessagesProj/src/main/java/org/telegram/`; iOS paths to `submodules/`; TDLib names are from `vendor/tdlib-rs/tl/api.tl` (1.8.66).

**Our state today.** None of this exists except a boosts summary page.

- No call of `getChatStatistics`, `getMessageStatistics`, `getStoryStatistics`, `getStatisticalGraph`, `getMessagePublicForwards`, `getStoryPublicForwards`, `getChatBoosts`, `getChatRevenueStatistics`, `getChatRevenueTransactions`, `getStarRevenueStatistics` or any `*WithdrawalUrl` in `src/`.
- No read of `can_get_statistics`, `can_get_revenue_statistics`, `can_get_star_revenue_statistics` in `src/`.
- No chart widget.
- `src/ui/session/premium/boosts.rs:105-260` is a boosts page built on `getChatBoostStatus` (`:126`). It shows level, progress bar, boost count, gift-code boosts, premium subscribers, own boosts, prepaid giveaway count, boost link and a Boost button (`getAvailableChatBoostSlots` `:262`, `boostChat` `:309`). It has no boosters list.
- That page is reached from the profile "Boosts" row (`src/ui/session/profile/extras.rs:288-297`), boost links (`src/ui/session/link_handler.rs:1113`) and `src/ui/session/mod.rs:267`.
- `getStarTransactions` is called only for the own account (`src/ui/session/premium/stars.rs:152-163`, `owner_id` = self).

#### 2(a).1 Entry points and permissions

| Entry | Condition in code | Opens | TDLib condition |
|---|---|---|---|
| Profile ⋮ menu "Statistics" (`ui/ProfileActivity.java:12881-12882`, handler `:2876-2878`) | `chatInfo.can_view_stats \|\| can_view_revenue \|\| can_view_stars_revenue \|\| canPostStories(dialog)`, and `topicId == 0` | `StatisticActivity.create(chat, false)` | `supergroupFullInfo.can_get_statistics \|\| can_get_revenue_statistics \|\| can_get_star_revenue_statistics`; `canPostStory` for the last term |
| Edit screen row "Statistics and Boosts" (`ui/ChatEditActivity.java:1303-1310`) | `ChatObject.isBoostSupported(chat)`: channel or megagroup, not a monoforum (`messenger/ChatObject.java:2095`) | same | supergroup that is not a direct messages group (inferred mapping) |
| Profile "Balance" row (`ui/ProfileActivity.java:11694-11704`, `:4634-4638`) | `can_view_stars_revenue` with a Stars balance > 0 or any transactions, or `can_view_revenue` with a TON balance > 0 | `StatisticActivity` with `start_from_monetization` | `can_get_star_revenue_statistics` / `can_get_revenue_statistics` plus the balance |
| Recent-post row inside statistics (`ui/StatisticActivity.java:848-852`) | always; long press offers "Message Statistic" / "View Message" (`:884-895`) | `MessageStatisticActivity` | `messageProperties.can_get_statistics` |
| Share sheet shares counter (`ui/Components/ShareAlert.java:1393-1404`, `:1473-1478`) | first message has `forwards > 0`, user has admin rights, message is not forwarded | `MessageStatisticActivity` | `messageProperties.can_get_statistics` |
| Message long-press menu | Android: a handler exists (`ui/ChatActivity.java:36301-36302`, `OPTION_STATISTICS`) but no code adds the item in this checkout. iOS: shown when `canViewStats` and `forwards >= 1 \|\| views >= 100` (`TelegramUI/Sources/ChatInterfaceStateContextMenus.swift:2031`) | post statistics | `messageProperties.can_get_statistics` |
| Story viewer ⋮ "View Statistics" (`ui/Stories/PeerStoriesView.java:1372-1373`) | `chatFull.can_view_stats` | `MessageStatisticActivity` (story mode) | `story.can_get_statistics` |
| Group ⋮ "Boost group" for admins (`ui/ChatActivity.java:4058-4062`) | `ChatObject.hasAdminRights` | `BoostsActivity` | – |

`StatisticActivity.create` falls back to the standalone `BoostsActivity` when full info is missing or `!can_view_stats && !can_view_stars_revenue` (`ui/StatisticActivity.java:127-136`).

#### 2(a).2 Tabs

Bottom tab bar (`ui/StatisticActivity.java:613-624`, pager `:708-748`), shown only when boosts are supported and the screen is not `only_boosts`:

| Tab | Shown when | Content |
|---|---|---|
| Statistics | `chatFull.can_view_stats` | 2(a).3–2(a).6 |
| Boosts | always (the pager adds it if `isBoostSupported`) | `ChannelBoostLayout`, 2(a).8 |
| Monetization | `can_view_revenue \|\| can_view_stars_revenue` | `ChannelMonetizationLayout`, 2(a).9. TON part only for broadcast channels with `can_view_revenue` (`:705`) |

- The start tab follows `start_from_boosts` / `start_from_monetization` (`:750-754`).
- A loading placeholder (animation, "LoadingStats", "LoadingStatsDescription") appears after 500 ms (`:793-820`, `:935-939`).
- iOS has the same three sections (`StatisticsUI/Sources/ChannelStatsController.swift:1239-1242`).

#### 2(a).3 Overview block

- Header "StatisticOverview" with the period `period.start_date – period.end_date` (`ui/StatisticActivity.java:1304-1309`).
- Cells sit in a 2-column grid: bold primary value, small coloured delta beside it, grey title below (`:3045-3082`).
- Delta maths (`:2864-2879`): `dif = current - previous`; `pct = previous == 0 ? 0 : |dif / previous * 100|`.
- Delta text is `"+dif (pct%)"`, with one decimal when `pct` is not whole, and empty when `dif == 0 || pct == 0`.
- Colour is green when `dif >= 0`, else red (`:3092`).
- TDLib gives `statisticalValue{value, previous_value, growth_rate_percentage}`; Android recomputes the percentage itself.

Channel (`chatStatisticsChannel`), grid order (`:3085-3153`):

| # | Title key | TDLib field | Notes |
|---|---|---|---|
| 0 | FollowersChartTitle | `member_count` | delta with % |
| 1 | EnabledNotifications | `enabled_notifications_percentage` | `%d%%` or `%.2f%%`, no delta (`:2951-2957`) |
| 2 | ViewsPerPost | `mean_message_view_count` | delta with % |
| 3 | ViewsPerStory | `mean_story_view_count` | cell hidden when `value == 0 && dif == 0` (`:2877`) |
| 4 | SharesPerPost | `mean_message_share_count` | delta with % |
| 5 | SharesPerStory | `mean_story_share_count` | hidden when zero |
| 6 | ReactionsPerPost | `mean_message_reaction_count` | hidden when zero |
| 7 | ReactionsPerStory | `mean_story_reaction_count` | hidden when zero |

Supergroup (`chatStatisticsSupergroup`), fixed 2×2 (`:3166-3186`):

| # | Title key | TDLib field | Delta |
|---|---|---|---|
| 0 | MembersOverviewTitle | `member_count` | `+dif (pct%)` |
| 1 | MessagesOverview | `message_count` | `+dif` only (`:3026-3030`) |
| 2 | ViewingMembers | `viewer_count` | `+dif` only |
| 3 | PostingMembers | `sender_count` | `+dif` only |

#### 2(a).4 Graphs

Request: `getChatStatistics(chat_id, is_dark)`. Android calls `stats.getBroadcastStats` / `stats.getMegagroupStats` (`:273-286`).

Each field is a `StatisticalGraph`:

- `statisticalGraphData{json_data, zoom_token}` renders immediately.
- `statisticalGraphAsync{token}` shows a spinner and loads through `getStatisticalGraph(chat_id, token, x = 0)` (`ChartViewData.load`, `:2367-2412`; started for every async graph once the screen appears, `:457-461`).
- `statisticalGraphError{error_message}`: when the initial field is an error the cell is dropped (`createViewData` returns null, `:1002-1004`). When an async load returns an error, `isError` is set and the text is centred in the cell (`:2390-2394`, `:2111-2120`).
- A graph with fewer than 2 x-points is "empty" and its cell is hidden (`:1015-1017`).

Type codes (`:1051-1056`): 0 line, 1 double line (two independent y-scales), 2 stacked bar, 3 bar (zooms to line), 4 stacked area in percent (zooms to pie), 5 bar-linear.

Channel, display order (`Adapter.update`, `:1473-1551`); type from `getItemViewType` (`:1107-1115`):

| # | Title key | TDLib field | Type | Zoom |
|---|---|---|---|---|
| 1 | GrowthChartTitle | `member_count_graph` | line | token |
| 2 | FollowersChartTitle | `join_graph` | line | token |
| 3 | NotificationsChartTitle | `mute_graph` | line | token |
| 4 | TopHoursChartTitle | `view_count_by_hour_graph` | line, hour axis (`useHourFormat`, `:306-308`), no date header | token if present |
| 5 | ViewsBySourceChartTitle | `view_count_by_source_graph` | stacked bar | token |
| 6 | NewFollowersBySourceChartTitle | `join_by_source_graph` | stacked bar | token |
| 7 | LanguagesChartTitle | `language_graph` | stacked area %, `isLanguages` | local: pie of ±4 days |
| 8 | ViewsAndSharesChartTitle | `message_interaction_graph` | double line | token |
| 9 | IVInteractionsChartTitle | `instant_view_interaction_graph` | double line; shown unless loading or error (`:1528`) | token |
| 10 | ReactionsByEmotionChartTitle | `message_reaction_graph` | stacked bar | token |
| 11 | StoryInteractionsChartTitle | `story_interaction_graph` | double line | token |
| 12 | StoryReactionsByEmotionChartTitle | `story_reaction_graph` | stacked bar | token |

Supergroup, display order (`:1377-1431`):

| # | Title key | TDLib field | Type | Zoom |
|---|---|---|---|---|
| 1 | GrowthChartTitle | `member_count_graph` | line | token |
| 2 | GroupMembersChartTitle | `join_graph` | line | token |
| 3 | NewMembersBySourceChartTitle | `join_by_source_graph` | stacked bar | token |
| 4 | MembersLanguageChartTitle | `language_graph` | stacked area %, `isLanguages` | local pie |
| 5 | MessagesChartTitle | `message_content_graph` | stacked bar | token |
| 6 | ActionsChartTitle | `action_graph` | data parsed as double-line (`:379`), cell view is plain line (`:1108`) | token |
| 7 | TopHoursChartTitle | `day_graph` | line, hour axis | token if present |
| 8 | TopDaysOfWeekChartTitle | `week_graph` | stacked area %, week format (`useWeekFormat`, `:386-388`) | local pie |

The MTProto-to-TDLib field mapping (`growth_graph` → `member_count_graph`, `followers_graph`/`members_graph` → `join_graph`, `top_hours_graph` → `view_count_by_hour_graph`/`day_graph`, `weekdays_graph` → `week_graph`, and so on) is inferred from field order and the comments in `api.tl:10086-10131`.

Zoom (`ChartCell.onZoomed`, `:1643-1713`):

- Tapping the tooltip zooms when it shows a chevron (`zoomEnabled = zoomToken != null || type == 4`, `:2149`; `canGoZoom` only when the selected sum > 0, `Charts/view_data/LegendSignatureView.java:221-226`).
- Type 4 zooms locally: `new StackLinearChartData(chartData, x)` takes the selected day ±4 and draws a pie (`Charts/data/StackLinearChartData.java`, second constructor). It is created already zoomed on the last x (`:1018-1022`).
- Other types call `getStatisticalGraph(chat_id, token = zoom_token, x = selected x in ms)`. The result is parsed with the same graph type and cached under `zoomToken + "_" + x` (`:1663-1669`). The tooltip shows a spinner while loading. A `statisticalGraphError` becomes a toast (`:1692-1694`).
- The zoomed chart replaces the parent with a 400 ms transition. The header shows the single date and a "ZoomOut" button (`Charts/view_data/ChartHeaderView.java:80-86`). The zoomed range selector is set to the selected day (`Charts/BaseChartView.java:1529-1542`). Zoomed tooltips show hours (`:1799-1825`).
- Series missing from the zoomed data get their legend chip faded and disabled (`:1892-1913`).

JSON in `json_data` as parsed by `Charts/data/ChartData.java:48-112`:

- `columns`: array of arrays. The first element is the id. The `"x"` column holds timestamps in ms; other columns are integer series.
- `names`: `{id: label}`.
- `colors`: `{id: "KEY#RRGGBB"}`. The optional prefix maps to theme key `statisticChartLine_<key lower-case>`; the dark variant is an 85 % blend with white.
- Optional `xTickFormatter`, `yTickFormatter`, `xTooltipFormatter`, `yTooltipFormatter`. Android only checks whether they contain `TON` or the Stars currency code (`:115-120`).
- `timeStep = x[1] - x[0]`, default one day. Axis labels are `HH:mm` when the step is under a day, `MMM d` otherwise, and `%02d:00` when the step is 1 (hour-of-day charts) (`:147-161`).
- Languages charts drop series with under 1 % of the total that are zero on more than half the points (`Charts/data/StackLinearChartData.java`, first constructor).

#### 2(a).5 Lists under the graphs

Channel, "RecentPostsCapitalize" (`:1555-1568`):

- Source is `recent_interactions: vector<chatStatisticsInteractionInfo>` with `object_type` (`chatStatisticsObjectTypeMessage.message_id` / `chatStatisticsObjectTypeStory.story_id`), `view_count`, `forward_count`, `reaction_count`.
- Posts and stories are merged and sorted by date, newest first (`:266-271`).
- Messages are fetched lazily in pages while scrolling, with a loading row at the end (`:581-583`, `:840-844`, `:1561-1563`). With TDLib that is `getMessage` / `getStory` per id (inferred).
- Row (`ui/Cells/StatisticPostInfoCell.java:238-246`): thumbnail, text, "N views", date, share count, reaction count.
- Tap opens post or story statistics; long press on a post offers "Message Statistic" / "View Message"; a story thumbnail opens the story viewer (`:1297-1298`).

Supergroup, each list under a header with the period (`:1433-1467`):

| Header key | TDLib | Row subtitle |
|---|---|---|
| TopMembers | `top_senders` (`user_id`, `sent_message_count`, `average_character_count`) | "N messages, N characters per message" (`:3223-3239`). First 10 shown with a "show more" row, unless fewer than 2 remain (`:394-406`, `:862-873`) |
| TopAdmins | `top_administrators` (`deleted_message_count`, `banned_user_count`, `restricted_user_count`) | "N deletions, N bans, N restrictions" (`:3241-3263`) |
| TopInviters | `top_inviters` (`added_member_count`) | "N invitations" (`:3265-3275`) |

Tap opens the profile. Long press offers "StatisticOpenProfile", "StatisticSearchUserHistory" and, per the following code, promote-to-admin (`:3293-3330`).

#### 2(a).6 Chart interactions (`ui/Charts/**`)

- **Range selector.** A mini-chart strip under the graph with a draggable window. Default window is the last 30 % (`Charts/ChartPickerDelegate.java:35-38`). Minimum width is `max(0.1, 5/n)`, or the full width when there are fewer than 5 points (`Charts/BaseChartView.java:1243-1256`). The y-range re-animates to the visible window on release (`:1041-1045`).
- **Selection tooltip.** Touching the chart selects the nearest x. The tooltip shows the date (`E, MMM dd`; `d MMM yyyy` forms in the header; ` HH:mm` when zoomed; hour only for hour charts; week interval for weekday charts) and one row per enabled series with a coloured value (`Charts/view_data/LegendSignatureView.java:53-57`, `:163-215`). Percent charts add a percentage column (`showPercentage`).
- **Legend chips.** One chip per series when there is more than one (`ui/StatisticActivity.java:2158-2163`). Tap toggles the series; the last enabled one cannot be turned off and shakes (`:2264-2276`). Long press solos the series (`:2289-2313`).
- **Y axis.** Line, double-line and bar-linear charts scale to min..max of the visible range (`useMinHeight = true`, `Charts/LinearChartView.java:17`). Bar and stacked charts start at 0 with up to 6 grid lines and `step = ceil(max/5)`; the max is rounded when over 100 (`Charts/view_data/ChartHorizontalLinesData.java:40-60`). Double-line draws two scales, the second series scaled by `max/seriesMax` (`Charts/data/DoubleLinearChartData.java`). Stacked percent is a fixed 0..100 (`Charts/StackLinearChartView.java:511`).
- **Header.** Title on the left, the visible date range on the right (`d MMM yyyy`, `Charts/view_data/ChartHeaderView.java:38`, `:104-110`); hidden for hour charts (`ui/StatisticActivity.java:2129`).
- **Revenue charts.** With `yRate` set, a second label in USD is drawn beside each grid value and the tooltip doubles its rows (`Charts/BaseChartView.java:1215-1219`).
- **Zoom by pinch.** Not present in the lines read; zoom is by tooltip tap only (`ui/StatisticActivity.java:1855`).
- **iOS.** Same chart kinds, named `.lines`, `.twoAxisStep`, `.bars`, `.pie`, `.hourlyStep`, `.currency`, `.stars` (`StatisticsUI/Sources/ChannelStatsController.swift:1346-1401`, `:1602-1614`). Same graph order as Android for channels and groups (`StatisticsUI/Sources/GroupStatsController.swift:488-528`).

#### 2(a).7 Post and story statistics (`ui/MessageStatisticActivity.java`)

- Title "PostStatistics" / "StoryStatistics" (`:570-586`); menu item "ViewChannelStats" (`:602`).
- Requests: `getMessageStatistics(chat_id, message_id, is_dark)` → `messageStatistics{message_interaction_graph, message_reaction_graph}`; `getStoryStatistics(chat_id, story_id, is_dark)` → `storyStatistics{story_interaction_graph, story_reaction_graph}` (`:708-741`).
- Overview, 4 cells (`:1106-1136`): Views; Public Shares (total of the forwards list); Reactions; Private Shares = `max(0, forwards - publicShares)`. The values come from the message or story interaction info, not from the statistics call.
- Graph 1, "ViewsAndSharesChartTitle": double line (`:744`). When it has ≤ 5 x-points, Android immediately requests the zoomed graph `getStatisticalGraph(chat_id, zoom_token, x = last x)` and shows that instead (`:746-780`).
- Graph 2, "ReactionsByEmotionChartTitle": stacked bar (`:745`).
- "PublicShares" list: `getMessagePublicForwards(chat_id, message_id, offset, limit)` or `getStoryPublicForwards(story_poster_chat_id, story_id, offset, limit)` → `publicForwards{total_count, forwards, next_offset}`. Page size 100; the next page loads on scroll (`:238`, `:400-407`, `:614-675`).
- Items are `publicForwardMessage` (row: chat, date, views; tap opens the message) or `publicForwardStory` (row: "N views"; tap opens the story) (`:962-971`).
- iOS adds a poll votes graph on this screen (`StatisticsUI/Sources/MessageStatsController.swift:253-254`). No such graph exists in `messageStatistics` in 1.8.66.

#### 2(a).8 Boosts tab (`ui/ChannelBoostLayout.java`, standalone `ui/BoostsActivity.java`)

| Block | Android | TDLib 1.8.66 |
|---|---|---|
| Level bar | `LimitPreviewView` with level and progress (`ChannelBoostLayout.java:119`) | `chatBoostStatus.level`, `boost_count`, `current_level_boost_count`, `next_level_boost_count`: possible |
| Overview 2×2 (`:244-255`) | Level; "≈N" premium subscribers with `%.1f%%`; existing boosts; boosts to next level = `max(0, next_level_boosts - boosts)` | `level`, `premium_member_count`, `premium_member_percentage`, `boost_count`, `next_level_boost_count`: possible |
| Prepaid giveaways (`:410-416`) | one row per prepaid giveaway; tap opens the giveaway setup sheet | `chatBoostStatus.prepaid_giveaways` listable; `launchPrepaidGiveaway` exists; new purchases use store payment functions (not usable on desktop, inferred) |
| Boosters, tabs "Boosts N" / "Gifts N" (`:295-302`) | Gifts tab only when gift purchase is enabled and `0 < gifts != boosts` | `getChatBoosts(chat_id, only_gift_codes, offset, limit)` → `foundChatBoosts{total_count, boosts, next_offset}`: possible |
| Booster row (`:256-262`, `:346-371`) | user, "boost expires on DATE", count badge, gift/giveaway/unclaimed marks; tap opens the profile or gift-code info | `chatBoost{count, source, start_date, expiration_date}`; `chatBoostSourcePremium/GiftCode/Giveaway{user_id, gift_code, star_count, giveaway_message_id, is_unclaimed}` |
| Paging | first page 5, then 20, "show more" row (`:484-485`, `:523-574`) | `offset` / `next_offset` |
| Empty state | "NoBoostersHint" / "NoBoostersGroupHint" (`:208`) | – |
| Link (`:452-453`) | "LinkForBoosting" with copy/share | `chatBoostStatus.boost_url`: possible |
| "Get boosts via gifts" (`:180`, `:454-457`) | opens the giveaway/gift purchase sheet, for admins when purchase is enabled | creating a giveaway needs store payments: not practical in 1.8.66 on desktop (inferred) |

The standalone `BoostsActivity` has the same list plus header buttons "Boost", "Giveaway", "Features" (`ui/BoostsActivity.java:733-735`). iOS has the same blocks (`StatisticsUI/Sources/ChannelStatsController.swift:1462-1569`).

#### 2(a).9 Monetization tab (`ui/ChannelMonetizationLayout.java`)

Android loads both parts with `payments.getStarsRevenueStats` (`ton = true` for ad revenue, `:840-843`; Stars `:787`). The 1.8.66 equivalents are `getChatRevenueStatistics(chat_id, is_dark)` and `getStarRevenueStatistics(owner_id, is_dark)`.

| Block (order `:986-1030`) | Shown when | Android | TDLib 1.8.66 |
|---|---|---|---|
| Intro text with "learn more" sheet | TON available | `MonetizationInfo` (`:229`) | – |
| Graph "MonetizationGraphImpressions" | TON, non-empty | type 5 bar-linear, hour axis (`:856`, `:989`) | `chatRevenueStatistics.revenue_by_hour_graph` |
| Graph "MonetizationGraphRevenue" | TON, non-empty | stacked bar, second axis in USD with `rate = 1e9/100/usd_rate` (`:857-860`, `:993`) | `chatRevenueStatistics.revenue_graph`, `usd_rate` |
| Graph "MonetizationGraphStarsRevenue" | Stars, non-empty | stacked bar, golden series, USD rate (`:802-805`, `:998`) | `starRevenueStatistics.revenue_by_day_graph`, `usd_rate` |
| Overview, 3 rows: Available, Last withdrawal, Total, each in TON and/or Stars with a USD equivalent (`:969-971`, `:884-917`) | any proceeds | `available_balance`, `current_balance`, `overall_revenue` | `chatRevenueAmount{available_amount, balance_amount, total_amount, withdrawal_enabled}`; `starRevenueStatus{available_amount, current_amount, total_amount, withdrawal_enabled, next_withdrawal_in}` |
| TON balance + "MonetizationWithdraw" | creator and TON | button visible when `available > 0 && withdrawal_enabled` (`:898`); password flow (`:594-700`) | `getChatRevenueWithdrawalUrl(chat_id, password)` → `httpUrl`; also gated by option `can_withdraw_chat_revenue` (`api.tl:15512`) |
| Switch "MonetizationSwitchOff" (disable ads) | creator and TON | locked below boost level `channelRestrictSponsoredLevelMin`; `channels.restrictSponsoredMessages` (`:1014-1016`, `:1066-1068`) | `toggleSupergroupCanHaveSponsoredMessages(supergroup_id, can_have_sponsored_messages)`; level from `chatBoostFeatures.min_sponsored_message_disable_boost_level`; state in `supergroupFullInfo.can_have_sponsored_messages` |
| Stars balance: amount field, withdraw button with cooldown timer and minimum, "Stars ads" button | creator and Stars | `getStarsRevenueWithdrawalUrl` (`:594-602`), minimum `starsRevenueWithdrawalMin` (`:437`), `getStarsRevenueAdsAccountUrl` (`:475`) | `getStarWithdrawalUrl(owner_id, star_count, password)`, `getStarAdAccountUrl(owner_id)`, `starRevenueStatus.next_withdrawal_in` |
| Affiliate programs row | broadcast channel and config flag (`:1024-1027`) | `ChannelAffiliateProgramsFragment` | `searchChatAffiliateProgram` etc. (out of scope) |
| Transactions, tabs "TON" / "Stars" (`:1806-1807`) | any transactions | `getStarsTransactions` with `ton` true/false; page 5 then 20 (`:1952-1987`) | Stars: `getStarTransactions(owner_id = chat, subscription_id, direction, offset, limit)`. TON ad revenue: `getChatRevenueTransactions(chat_id, offset, limit)` → `chatRevenueTransactions{gram_amount, transactions, next_offset}` (inferred mapping) |
| Transaction row and detail sheet | – | withdraw (pending / failed "not completed" / date), proceeds, refund (`:1335-1352`, `:1468-1484`) | `chatRevenueTransactionTypeFragmentWithdrawal{withdrawal_date, state}`, `…SponsoredMessageEarnings{start_date, end_date}`, `…SuggestedPostEarnings{user_id}`, `…FragmentRefund{refund_date}` |

Bot revenue has its own screen, `ui/Stars/BotStarsActivity.java` (`TYPE_STARS` / `TYPE_TON`, `:97-98`), opened from profile balance rows (`ui/ProfileActivity.java:4630-4633`). It has the same overview, withdraw and transaction blocks, and its graphs are "BotStarsChartRevenue" (stacked bar, `:1008`), "BotMonetizationGraphImpressions" and "BotMonetizationGraphRevenue" (`:819`, `:832`). TDLib: `getStarRevenueStatistics(owner_id = bot)`, `getChatRevenueStatistics` for bots with `botInfo.can_get_revenue_statistics`.

#### 2(a).10 Where it attaches in our code

| Piece | Attach point |
|---|---|
| "Statistics" row for supergroups and channels | `src/ui/session/content/chat_info_window.rs:910` (`fill_management`, next to "Recent Actions" at `:1009`), gated by `SupergroupFullInfo.can_get_statistics` (type held in `src/model/full_info.rs:18`); pushed as a page on the same navigation view, like `event_log_page` (`src/ui/session/profile/event_log.rs:245`) |
| Statistics pages | new module beside `src/ui/session/profile/event_log.rs`, using `profile::prefs_page` |
| Boosts tab | extend `src/ui/session/premium/boosts.rs:105-260` with the boosters list (`getChatBoosts`) and Boosts/Gifts tabs |
| Message "Statistics" | add an item in `src/ui/session/content/message_menu.rs:725-760`, where `getMessageProperties` is already awaited; check `properties.can_get_statistics` |
| Story "View Statistics" | `src/ui/session/stories/viewer.rs:1088-1139` menu section, gated by `story.can_get_statistics` |
| Stars transactions of a chat | reuse the list in `src/ui/session/premium/stars.rs:152-163` with `owner_id = MessageSender::Chat` |
| Chart widget | none exists; custom `snapshot` widgets are already used elsewhere (`src/ui/components/circular_progress_bar.rs`, `src/ui/session/stories/segments.rs`) |

#### 2(a).11 Build breakdown

| Component | Size |
|---|---|
| Parser for `json_data` (columns, names, colors, formatters, time step, languages filter) with unit tests | S |
| Chart base: axes, grid values, date labels, selection tooltip, legend chips (toggle, solo), light/dark colours | L |
| Chart kinds: line, double line, stacked bar, stacked percent area, pie (zoomed percent), bar-linear | L |
| Range selector strip with draggable window and animated y-range | M |
| Async loader (`statisticalGraphAsync` → `getStatisticalGraph`), error and empty states | S |
| Zoom: `zoom_token` + `x`, cache by token and x, local pie zoom, zoom-out header | M |
| Overview grid with delta formatting and colours | S |
| Channel page: 12 graphs + recent posts and stories list with lazy message load | M |
| Supergroup page: 8 graphs + top members, admins, inviters lists with actions | M |
| Post and story statistics page with paged public shares | M |
| Boosts tab completion: boosters and gifts lists, paging | S |
| Monetization: ad revenue + Stars revenue graphs, overview, transactions | M |
| Withdrawals (password prompt → URL), sponsored-messages switch, Stars ad account link | M |
| Entry points: profile row, message menu, story menu, balance row | S |

### 2(b) Forward, reply and link-preview options

Sources read:

- Android: `ui/Components/MessagePreviewView.java`, `messenger/MessagePreviewParams.java`, `ui/ChatActivity.java`, `ui/DialogsActivity.java`, `ui/Components/ShareAlert.java`, `ui/Components/ChatActivityEnterView.java`, `messenger/SendMessagesHelper.java`, `res/values/strings.xml`.
- iOS: `TelegramUI/Components/PeerSelectionController/Sources/PeerSelectionControllerNode.swift`, `TelegramUI/Components/ShareScreen/Sources/ShareScreenSendCoordinator.swift`, `ChatSendMessageActionUI`.
- Ours: `src/ui/session/content/forward_window.rs` (+`.blp`), `src/ui/session/content/chat_action_bar/**`, `src/ui/session/content/message_row/mod.rs`, `src/ui/session/content/chat_history.rs`, `src/ui/session/sidebar/row/mod.rs`.

`ui/Components/ForwardingPreviewView.java` does not exist in this Android checkout; its role is taken by `MessagePreviewView.java` (tabs Reply / Forward / Link).

What we have today, in short: the "Hide Sender Name" and "Remove Captions" checkboxes exist in the picker. Missing are the forwarding panel above the composer, several recipients with a comment, silent and scheduled forwards, change of recipient, protected-content gating, and reply in another chat.

#### 2(b).1 Android flow

Path A, "Forward" from the message menu (`OPTION_FORWARD`) or the selection bar (`ChatActivity.openForward`, `ui/ChatActivity.java:13042`):

1. If the chat or a selected message is protected (`isPeerNoForwards() || hasSelectedNoforwardsMessage()`), nothing opens. A hint is shown (`ForwardsRestrictedInfoUser/Channel/Group/Bot`).
2. Otherwise `DialogsActivity` opens in `DIALOGS_TYPE_FORWARD` (title `ForwardTo` = "Forward to...").
   - Arguments: `hasPoll` (1 poll, 2 public poll, 3 to-do), `hasInvoice`, `messagesCount`, `canSelectTopics`.
   - Tapping a forum, bot forum or managed monoforum opens topic selection.
   - Long-press selects several chats. With a selection, a comment field appears (`ShareComment`, a full `ChatActivityEnterView` with emoji and stickers) and a send button.
   - The send button has its own long-press menu (`ui/DialogsActivity.java:12139`): `SendWithoutSound`, `ScheduleMessage` (or `SetReminder` when only Saved Messages is chosen).
3. `ChatActivity.didSelectDialogs` (`ui/ChatActivity.java:36535`) sends immediately if any of these holds: more than one recipient, the recipient is Saved Messages, a comment was typed, or a schedule date / silent was chosen.
   - The comment goes first as a separate text message, then the forwards with names shown and captions kept (`sendMessage(fmessages, did, false, false, notify, scheduleDate, …)`).
   - An undo/"forwarded" bulletin follows.
   - Paid-message prices are confirmed for all recipients first (`ensurePaidMessagesMultiConfirmationTopicKeys`).
4. Otherwise (one recipient, no comment) the target chat opens with the forwarding panel above the composer (`showFieldPanelForForward`).
   - The user may type a message to go with it.
   - Tap on the panel opens the options sheet (`openForwardingPreview(TAB_FORWARD)`, `ui/ChatActivity.java:8340`).
   - The panel's close button asks `CancelForwardPrivate`/`CancelForwardChat` with buttons `CancelForwarding` and `ShowForwardingOptions` (`openAnotherForward`, `:12386`).
5. Options sheet (`MessagePreviewView`):
   - Live preview of the messages as the recipient will see them.
   - Title `PreviewForwardMessagesCount` (plural); subtitle `ForwardPreviewSendersNameVisible/Hidden[Group|Channel]`.
   - Tapping a message in the preview toggles whether it is included; at least one stays selected (`MessagePreviewView.java:708-715`).
   - Menu items are in 2(b).2.
6. Send button in the composer: text (if any) is sent, then `forwardMessages(messagesToForward, hideForwardSendersName, hideCaption, notify, scheduleDate, payStars)` (`ui/ChatActivity.java:16500`). Long-press on send with an empty composer and pending forwards shows the same send menu (2(b).4).

Path B, share button next to channel posts and in the media viewer (`ShareAlert`, `ui/ChatActivity.java:41514`):

- Bottom sheet with a chat grid (recent first, search, `ShareSendTo`), multi-select, and a topic step for forums (`SelectTopic`).
- Comment field (`ShareComment`), `CopyLink`, a `RepostToStory` cell, and a "Start at %s" checkbox for videos (`VideoShareAddTimestamp`).
- Long-press on send (`ShareAlert.java:2225-2345`): radio pair `ShowSendersName` / `HideSendersName` (only when messages are being shared), then `SendWithoutSound`, `SendMessage`.
- No hide-caption and no schedule here: `sendMessage(sendingMessageObjects, key, !showSendersName, false, withSound, 0, …)` (`ShareAlert.java:2482`).
- The comment is sent first, per recipient. Slow mode is checked per recipient.
- Polls, to-dos and invoices are refused for channels without rights and for secret chats (`PublicPollCantForward`, `PollCantForwardSecretChat`, `TodoCantForwardSecretChat`, `InvoiceCantForwardSecretChat`).

Wire mapping (`messenger/SendMessagesHelper.java:2722-2757`):

- `req.drop_author = forwardFromMyName`
- `req.drop_media_captions = hideCaption`
- `req.silent = !notify || per-chat "silent_" setting`
- `req.schedule_date`, `req.top_msg_id` (topic), `req.video_timestamp`
- `req.allow_paid_stars = ids × payStars`
- One request per recipient carries all ids, so albums stay grouped.

iOS has the same option set: hide/show sender names, hide/show captions, change recipient, send silently, schedule. It has the same "hide caption forces hide names" coupling (`unhideNamesOnCaptionChange`, `PeerSelectionControllerNode.swift:530-590`). The share screen hides names only when asked (`ShareScreenSendCoordinator.swift:95`). Nothing was found on iOS that Android lacks for this area.

#### 2(b).2 Forward options

| Option | Android UI (file, string key) | Conditions / edge cases | TDLib parameters | Ours |
|---|---|---|---|---|
| Hide / show sender name(s) | Toggle in the Forward tab, `MessagePreviewView.java:1020`; `HideSendersName`/`ShowSendersName`, plural `HideSenderNames`/`ShowSenderNames` when `multipleUsers`; also a radio pair in `ShareAlert.java:2259-2282` | Non-Premium cannot hide the name on a rich "article" message (`TYPE_ARTICLE`, bulletin `ForwardHideSenderNamePremium`, `:1009-1077`; iOS: `hasRichMessages && !isPremium`). Dice keeps the sender (`MessagePreviewParams.java:487-497`). Widget messages always keep the author (`SendMessagesHelper.java:2401-2403`). Turning names back on also turns captions back on | `forwardMessages.send_copy = true`; single message: `inputMessageForwarded.copy_options = messageCopyOptions(send_copy = true, …)`. Allowed only if `messageProperties.can_be_copied` (`can_be_copied_to_secret_chat` for secret targets) | present: checkbox "Hide Sender Name" `src/ui/session/content/forward_window.blp:41`, `forward_window.rs:255,311-338`. Limits: chosen before the recipient, no preview, no `can_be_copied` check, singular label only |
| Hide / show caption | Toggle `HideCaption`/`ShowCaption`, `MessagePreviewView.java:1029-1037` | Shown only if some message has a caption (`hasCaption`, `MessagePreviewParams.java:393-395`). Hiding the caption forces hiding the sender name; un-hiding restores names only if they were forced (`returnSendersNames`, `:1091-1109`). Not offered in `ShareAlert` | `forwardMessages.remove_caption = true` (ignored unless `send_copy`); single: `messageCopyOptions(send_copy = true, replace_caption = true, new_caption = null)` | present: "Remove Captions" `forward_window.blp:46`, coupling `forward_window.rs:76-85`. Shown even when no message has a caption |
| Change recipient | `ChangeRecipient`, `MessagePreviewView.java:1042`; reopens `DialogsActivity` keeping the selection (`ChatActivity.java:11859`) | Same poll / to-do / invoice checks as path A | none (client state) | absent: no pending-forward state; the picker sends at once (`forward_window.rs:137-138`) |
| Do not forward (cancel) | `DoNotForward` in the sheet; panel close → `CancelForwarding` / `ShowForwardingOptions` alert | Count and source chat named in the alert | none | absent (no panel) |
| Apply changes | `ApplyChanges` closes the sheet | – | none | absent |
| Exclude individual messages in the preview | Tap a message, `MessagePreviewView.java:708-715`; title `PreviewForwardMessagesCount` | At least one stays | shorter `message_ids` | absent |
| Text sent together with the forward | Composer text with the panel; comment field in the picker and `ShareAlert` (`ShareComment`) | The comment goes first, as a separate message, to every recipient | `sendMessage(chat_id, topic_id, null, options, null, inputMessageText)` then `forwardMessages` | absent |
| Several recipients | Long-press multi-select in `DialogsActivity`; grid multi-select in `ShareAlert` | Immediate send, names shown and captions kept in the `DialogsActivity` path; `ShareAlert` keeps its name toggle | one `forwardMessages` per `(chat_id, topic_id)` | absent: `NoSelection`, single click activates (`forward_window.blp:62-68`) |
| Forum topic as target | Topic step (`canSelectTopics`, `DialogsActivity.java:8035-8054`; `SelectTopic` in `ShareAlert`) | Bot forums and managed monoforum (channel direct messages) too | `topic_id = messageTopicForum(forum_topic_id)` (other `MessageTopic` variants for direct-messages topics) | partial: forums in topics view work (`forward_window.rs:133,224-241`); direct-messages topics missing |
| Send without sound | Send long-press: picker `DialogsActivity.java:12180`, `ShareAlert.java:2320`, composer (2(b).4) | Hidden in Saved Messages and during slow-mode wait in the composer | `messageSendOptions.disable_notification = true` | absent for forwards: `options = None` (`forward_window.rs:275,285`) |
| Schedule / reminder | Picker long-press `ScheduleMessage` / `SetReminder` (`DialogsActivity.java:12191`); composer long-press with pending forwards | Not in `ShareAlert`. `canScheduleMessage` rules in 2(b).4 | `messageSendOptions.scheduling_state = messageSchedulingStateSendAtDate(send_date, repeat_period)` | absent for forwards |
| Protected content | `openForward` refuses with a hint (`ForwardsRestrictedInfo*`) | Chat-level and per-message | `messageProperties.can_be_forwarded`, `chat.has_protected_content` | absent: "Forward" is enabled for every message (`src/ui/session/content/message_row/mod.rs:1362`); the server error is shown as a toast (`forward_window.rs:293-296`) |
| Polls, to-dos, invoices | Alerts in `ShareAlert.java:1925-1966`, `SendMessagesHelper.canSendMessageToChat` | A public poll cannot go to a channel; none of the three to secret chats; chat permission for polls | `messageProperties.can_be_forwarded`, target `chat.permissions` | absent (server error toast only) |
| Paid messages to recipient | Price confirmation for all recipients; star price on the send button (`DialogsActivity.java:10491-10500`) | Price × (messages + comment) | `messageSendOptions.paid_message_star_count`; `canSendMessageToUser` | absent for forwards |
| Video start timestamp | `ShareAlert` checkbox `VideoShareAddTimestamp` | Only when sharing from a playing video | `inputMessageForwarded.replace_video_start_timestamp`, `new_video_start_timestamp` (single message only) | absent (fields fixed to `false`/`0`, `forward_window.rs:335-336`) |
| Repost to story | `ShareAlert` cell `RepostToStory` | Channel posts | `messageProperties.can_be_shared_in_story`; `postStory` with a message area (inferred) | absent |
| Recipient list and search | `DialogsActivity` with folders, archive, global search; `ShareAlert` recent + search | – | `getChats`, `searchChats`, `searchChatsOnServer`, `getTopChats(topChatCategoryForwardChats)` | partial: main chat list only, local title filter (`forward_window.rs:87-101,193`); no archive, contacts, server search, frequent recipients |
| Forward by drag and drop | Not in Android | – | `forwardMessages` | present (ours only): a selection dropped on a sidebar chat uses `send_copy = false` (`chat_history.rs:2607-2625`, `sidebar/row/mod.rs:286-325`); a dragged single media uses `send_copy = true` (`message_row/mod.rs:1614-1619`) |

#### 2(b).3 Reply and link options

Reply tab (`MessagePreviewView.java:838-1005`), opened by tapping the reply panel. In secret chats, in quick-replies mode, and for view-once voice/round and star-gift messages, the tap only scrolls to the replied message (`ChatActivity.java:8329-8337`).

| Option | Android UI (string key) | Conditions | TDLib parameters | Ours |
|---|---|---|---|---|
| Select specific quote / quote selected part | `SelectSpecificQuote`, `QuoteSelectedPart`; text selection inside the preview; subtitle `MessageOptionsReplySubtitle` | Only if the message has text and the chat is not secret; length limit `config.quoteLengthMax`, error `QuoteMaxError` | `inputMessageReplyToMessage.quote = inputTextQuote(text, position)` | present: quote from a text selection or from the action `chat-action-bar.reply-with-quote` (`src/ui/session/content/chat_action_bar/mod.rs:288-297,1131-1199`); no dedicated sheet, no length-limit check found |
| Clear quote | `ClearQuote` | When a quote is set | `quote = null` | no separate control found (cancelling the reply clears it) |
| Quote outdated after the original was edited | Title `PreviewQuoteUpdate`, `DoNotQuote` | `replyingQuote.outdated` | re-send with a new `inputTextQuote`; `resendMessages.quote` | absent |
| Reply in another chat | `ReplyToAnotherChat` / `QuoteToAnotherChat` → `DialogsActivity` with `quote = true`; the composer text and reply move to the chosen chat (`ChatActivity.java:36632-36656`) | Hidden for monoforum, protected content, secret/view-once (`:967`) | `inputMessageReplyToExternalMessage(chat_id, message_id, quote, checklist_task_id, poll_option_id)`; allowed if `messageProperties.can_be_replied_in_another_chat` | absent: no use of `InputMessageReplyToExternalMessage` in `src/` |
| Do not reply | `DoNotReply` | – | `reply_to = null` | present as the reply panel's cancel (inferred from composer state, not a menu item) |

Link tab (`MessagePreviewView.java:1112-1164`), opened by tapping the link-preview panel; subtitle `MessageOptionsLinkSubtitle`.

| Option | Android UI (string key) | Conditions | TDLib `linkPreviewOptions` | Ours |
|---|---|---|---|---|
| Move preview above / below text | `LinkAbove` ("Move Up") / `LinkBelow` ("Move Down") | – | `show_above_text` | present: "Show Above Text" `src/ui/session/content/chat_action_bar.blp:393`, `link_preview.rs:57` |
| Shrink / enlarge photo or video | `LinkMediaSmaller`/`LinkMediaLarger`, `LinkVideoSmaller`/`LinkVideoLarger` | Greyed when the preview has no media; hidden if single link and no media | `force_small_media` / `force_large_media` (need an explicit `url`) | present: Automatic / Small / Large (`chat_action_bar.blp:400-412`, `link_preview.rs:55-56`) |
| Choose which link is previewed | Tap a link in the preview text (`MessagePreviewView.java:1616-1647`) | Only with several links; not in secret chats | `url` | absent: always the first typed link (`link_preview.rs:43-58`) |
| Do not preview | `DoNotLinkPreview`; also the panel's close button | – | `is_disabled = true` | present: `chat-action-bar.dismiss-link-preview` (`chat_action_bar.blp:119`, `link_preview.rs:45-50`) |
| Live preview of the result | Chat-style preview in the sheet | – | `getLinkPreview(text, link_preview_options)` | partial: a panel above the entry, no rendering of the final bubble |

#### 2(b).4 Send-button long-press menu (Android, `ui/Components/ChatActivityEnterView.java:7708-8117`)

Not shown in the scheduled-messages screen or in quick-replies mode.

| Item (string key) | Shown when | TDLib | Ours |
|---|---|---|---|
| `ScheduleMessage` | `ChatActivity.canScheduleMessage()` (`ui/ChatActivity.java:37574`): not secret, not monoforum, not a forum without a chosen topic, not a paid-messages chat, not a comment thread, not quick replies | `scheduling_state = messageSchedulingStateSendAtDate(send_date, repeat_period)` | present: `chat_action_bar.blp:457`, `sending.rs:384-400`; disabled only for secret chats (`sending.rs:427-430`) |
| `SetReminder` (replaces the above) | Chat with self | same | absent: the label is always "Schedule Message" |
| `SendWhenOnline` | Scheduling allowed, private chat with another user (`!self && dialog_id > 0`); visibility also follows the peer's status (`:8112-8117`, exact rule not read) | `scheduling_state = messageSchedulingStateSendWhenOnline` | present: `chat_action_bar.blp:463`, enabled for regular users other than self (`sending.rs:412-423`) |
| `SendWithoutSound` | Not self, not waiting on slow mode | `disable_notification = true` | present: `chat_action_bar.blp:453`, `sending.rs:101-105,373`; text messages and the media window only (`send_media_window.blp:136`) |
| `PostSuggestionsSendWithOffer` | Channel direct messages (monoforum) | `messageSendOptions.suggested_post_info = inputSuggestedPostInfo(price, send_date)` | absent |
| Message effect picker (above the menu, `MessageSendPreview`) | Private chats (`dialog_id >= 0`) with something to send | `effect_id` (also valid for `forwardMessages` with one message to a private chat) | absent: `effect_id: 0` (`composer_actions.rs:76`) |
| Same menu with an empty composer and pending forwards | `messagePreviewParams.forwardMessages` not empty (`:7713`) | options applied to `forwardMessages` | absent |

iOS adds "Move caption up/down" and "Edit price" (paid media) to this sheet (`ChatSendMessageActionUI`, strings `Chat_SendMessageMenu_MoveCaptionUp`, `Attachment_Paid_EditPrice`).

#### 2(b).5 Proposed design for our client

New state, per target chat, owned by `ChatActionBar`:

```
struct PendingForward {
    from_chat_id: i64,
    message_ids: Vec<i64>,      // strictly increasing; a subset may be deselected
    hide_sender: bool,          // send_copy
    remove_caption: bool,       // implies hide_sender
    has_captions: bool,         // show the caption toggle only if true
    multiple_senders: bool,     // plural label
    can_copy: bool,             // all messageProperties.can_be_copied
}
```

| # | What | Where it attaches | TDLib | Effort |
|---|---|---|---|---|
| 1 | Gate "Forward" (menu, selection bar, drag) on `can_be_forwarded` and `chat.has_protected_content`; explain when refused | `message_row/mod.rs:1362`, `chat_history.rs:3210`, `message_menu.rs:42` | `getMessageProperties` (already called elsewhere) | S |
| 2 | Picker becomes multi-select with a comment entry and a send button; recipients from main + archive lists, Saved Messages first, server search, frequent recipients | `forward_window.rs`, `forward_window.blp` | `searchChats`, `searchChatsOnServer`, `getTopChats(topChatCategoryForwardChats, …)` | M |
| 3 | Send menu in the picker: without sound, schedule (reminder label for Saved Messages) | `forward_window.rs`, reuse `compose/schedule_dialog.rs` | `messageSendOptions.disable_notification`, `.scheduling_state` | S |
| 4 | Single recipient without comment: open the chat with a forwarding panel above the entry (new `ChatActionBarState::Forwarding` or a parallel field, so reply/edit states are untouched); typed text is sent first | `chat_action_bar/state.rs`, `chat_action_bar/mod.rs`, `chat_action_bar/sending.rs`, `chat_action_bar.blp` | `sendMessage` then `forwardMessages` | M |
| 5 | Options popover/sheet on the panel: hide/show names (plural-aware), hide/show captions (only if `has_captions`), change recipient, do not forward; optional per-message deselect | new widget next to `chat_action_bar/link_preview.rs` | – | S (M with a rendered preview through `messageSendOptions.only_preview = true`, inferred usable for previews) |
| 6 | Composer send menu applies to pending forwards (silent, schedule, when online) | `chat_action_bar/sending.rs:357-400` | same options passed to `forwardMessages` | S |
| 7 | Reply in another chat | reply panel menu → picker → target composer | `inputMessageReplyToExternalMessage`, `messageProperties.can_be_replied_in_another_chat` | M |
| 8 | Choose the previewed link among several; "Set a Reminder" label in Saved Messages; hide the silent option in Saved Messages | `chat_action_bar/link_preview.rs`, `chat_action_bar.blp:446-466` | `linkPreviewOptions.url` | S |
| 9 | Message effects on send | send menu | `messageSendOptions.effect_id`, `getMessageEffect`, `updateAvailableMessageEffects` | M |

Exact calls per combination (`opts` = `messageSendOptions` with `disable_notification` and/or `scheduling_state` set, else null):

- **N recipients with comment:** for each `(chat_id, topic_id)`, call `sendMessage(chat_id, topic_id, null, opts, null, inputMessageText(text, null, false))`, then `forwardMessages(chat_id, topic_id, from_chat_id, message_ids, opts, send_copy, remove_caption)`.
- **Hide names:** `send_copy = true, remove_caption = false`.
- **Hide captions:** `send_copy = true, remove_caption = true`.
- **Plain forward:** both false.
- **One message with a changed video start time:** `sendMessage(…, inputMessageForwarded(from_chat_id, message_id, false, true, seconds, messageCopyOptions(send_copy, replace_caption = remove_caption, new_caption = null, new_show_caption_above_media = false)))`. This is the existing single-message path (`forward_window.rs:271-277`); otherwise `forwardMessages` is enough for one message too.
- **Silent:** `opts.disable_notification = true`.
- **Scheduled:** `opts.scheduling_state = messageSchedulingStateSendAtDate(send_date, 0)`; when online: `messageSchedulingStateSendWhenOnline`. Not allowed for secret chats, paid-message chats, or channel direct messages (api.tl comment on `scheduling_state`).
- **Into a forum topic:** `topic_id = messageTopicForum(forum_topic_id)`.
- **Albums:** pass all ids of the album in one `forwardMessages` call in increasing order (at most 100 ids per call). `sendMessageAlbum` is not needed for forwarding.
- **Paid recipients:** `opts.paid_message_star_count` = agreed price per message.

Expected field not found in api.tl: `messageProperties` has no single `has_protected_content`; it has `has_protected_content_by_current_user` and `has_protected_content_by_other_user`, and the chat-level flag is `chat.has_protected_content`.

Share-in from other applications: only the `tg:` scheme handler is registered (`MimeType=x-scheme-handler/tg` in `data/*.desktop.in.in`), and files can be dropped on a chat (`chat_history.rs:110`). There is no "share to Strizh" entry for other apps.

## 3. Prioritised backlog: top 40 gaps

Order: visibility (High, then Med), then effort (S, M, L). "Attach" is where the work starts in our code.

| # | Gap | What to build | Attach | TDLib | Vis | Effort |
|---|---|---|---|---|---|---|
| 1 | No notification for chats without a photo | Send the notification outside the avatar branch; set the icon only when there is one | `src/application.rs:1055` | – | High | S |
| 2 | Chat header has no subtitle | Last seen for users, member count and "N online" for groups, subscriber count for channels; typing replaces it | `src/ui/session/content/chat_history.ui` (header bar), `src/model/chat.rs`, `session/mod.rs:964` | `updateUserStatus`, `updateChatOnlineMemberCount`, full info member counts | High | S |
| 3 | No "Start" / "Restart" panel and no description card in bot chats | New panel kind for a bot never started or blocked; description card in the empty chat | `src/ui/session/content/chat_action_bar/panel.rs:73`, `src/ui/session/content/chat_history.rs` | `sendBotStartMessage`, `userFullInfo.bot_info` | High | S |
| 4 | Hashtag tap copies the tag | Open search with scopes this chat / all chats / public posts | `src/ui/session/content/message_row/label.rs:891`, `chat_history/search.rs`, `sidebar/search/mod.rs` | `searchChatMessages`, `searchMessages`, `searchPublicMessagesByTag` | High | S |
| 5 | Forward ignores protected content and has no silent or scheduled send | Gate "Forward" on message properties; send menu in the picker (without sound, schedule, reminder) | `message_row/mod.rs:1362`, `forward_window.rs:275,285`, `compose/schedule_dialog.rs` | `messageProperties.can_be_forwarded`, `messageSendOptions` | High | S |
| 6 | No auto-delete timer for private chats | Timer entry in the chat/profile menu, reusing the secret-chat timer dialog | `src/ui/session/content/chat_info_window.rs:492`, `src/ui/session/secret_chat/timer.rs` | `setChatMessageAutoDeleteTime` | High | S |
| 7 | Callback button answers are dropped unless they are alerts | Show non-alert answers as a toast, show progress, route answer URLs through the link handler | `src/ui/session/content/message_row/bubble.rs:1667-1699` | `getCallbackQueryAnswer` | High | S |
| 8 | Notifications have no actions | "Mark as Read" button (S); inline "Reply" where the desktop supports it (M) | `src/application.rs:1050` | `viewMessages`, `sendMessage` | High | S–M |
| 9 | Translate has no language choice | Target-language picker in the translate action | `src/ui/session/content/message_menu_actions.rs:195` | `translateMessageText`, `translateText` | High | S |
| 10 | Forwarding flow lacks most options | Multi-recipient picker with comment; forwarding panel above the composer; options sheet (names, captions, change recipient, cancel); composer send menu applied to pending forwards. Spec in 2(b).5 | `forward_window.rs`, `chat_action_bar/state.rs`, `chat_action_bar/sending.rs` | `forwardMessages`, `sendMessage`, `messageSendOptions` | High | M |
| 11 | No whole-chat translation | Translate bar with language menu and per-chat toggle | `src/ui/session/content/chat_history/chat_bars.rs`, `session/mod.rs:963`, `src/model/chat.rs` | `chat.is_translatable`, `toggleChatIsTranslatable`, `translateMessageText` | High | M |
| 12 | No statistics | Chart widget, channel and group pages, post and story statistics, boosters list, revenue. Spec in 2(a).11 | new module beside `src/ui/session/profile/event_log.rs`; entry `chat_info_window.rs:910` | `getChatStatistics`, `getStatisticalGraph`, `getMessageStatistics`, `getChatBoosts`, revenue calls | High | L |
| 13 | Mini apps do not open | WebKitGTK window with the `web_app_*` bridge, wired to inline button, keyboard button, bot menu button, inline-results button, three link kinds, attach menu | new `src/ui/session/web_app/`; entries `bubble.rs:1662`, `bot_keyboard.rs:238`, `chat_action_bar/mod.rs:923`, `inline_bots.rs:389`, `link_handler.rs:975` | `openWebApp`, `closeWebApp`, `getWebAppUrl`, `getWebAppLinkUrl`, `getMainWebApp`, `sendWebAppData` | High | L |
| 14 | Video messages cannot be recorded | Round camera recorder beside the voice recorder | `src/ui/session/content/compose/` (next to `voice_recorder.rs`), `chat_action_bar/recording.rs` | `inputMessageVideoNote` | High | L |
| 15 | Video does not stream | Play while downloading | `src/ui/session/content/message_row/video.rs`, `media_viewer.rs:1019-1077`, `src/ui/playback.rs` | `downloadFile` (offset), `getFileDownloadedPrefixSize`, `readFilePart` | High | L |
| 16 | 1:1 calls have no audio or video | Media engine behind the existing `MediaEngine` seam | `src/model/calls/engine.rs:343`, `CallManager::set_engine_factories` | `sendCallSignalingData`, `callStateReady` | High | L |
| 17 | Video chats cannot be joined | Group media engine; then participants, screen sharing, video | `src/model/calls/engine.rs:493`, `src/model/calls/manager.rs:707` | `joinVideoChat`, `joinGroupCall` | High | L |
| 18 | "via @bot" and channel author signature not shown | Add both to the bubble header / time line | `src/ui/session/content/message_row/bubble.rs`, `indicators.rs` | `message.via_bot_user_id`, `message.author_signature` | Med | S |
| 19 | Received media ignores spoiler and caption-above flags | Blur with reveal on tap; caption above media | `src/ui/session/content/message_row/photo.rs`, `video.rs`, `album.rs` | `has_spoiler`, `show_caption_above_media` | Med | S |
| 20 | No slow-mode countdown | Timer on the send button | `src/ui/session/content/chat_action_bar/panel.rs`, `mod.rs` | `supergroupFullInfo.slow_mode_delay_expires_in` | Med | S |
| 21 | No view-once or timer on outgoing photo, video, voice | Timer control in the send window and the recorder | `src/ui/session/content/send_media_window.rs:847,870`, `chat_action_bar/recording.rs:206` | `messageSelfDestructTypeImmediately`, `messageSelfDestructTypeTimer` | Med | S |
| 22 | No GIF search, no emoji suggestions by keyword | Search field on the GIF tab; `:name` suggestions | `src/ui/session/content/content_picker.rs:1497`, `src/ui/components/message_entry.rs` | `getInlineQueryResults`, `searchEmojis`, `getKeywordEmojis` | Med | S |
| 23 | No join-requests bar, no floating date with jump to date | Bar for admins; date pill opening the existing calendar | `src/ui/session/content/chat_history/chat_bars.rs`, `chat_history_row.rs:199`, `chat_history/search.rs:1106` | `updateChatPendingJoinRequests`, `getChatMessageByDate` | Med | S |
| 24 | Global search has no filters | Chat type, date, one chat, archive | `src/ui/session/sidebar/search/mod.rs:700-707` | `searchMessages` arguments | Med | S |
| 25 | Group/channel type switches missing | Restrict saving content, approve new members, join to send | `src/ui/session/profile/edit_chat.rs:393` | `toggleChatHasProtectedContent`, `toggleSupergroupJoinByRequest`, `toggleSupergroupJoinToSendMessages` | Med | S |
| 26 | Invite links do not show who joined | Joined-members list, other admins' links | `src/ui/session/profile/invite_links.rs:272` | `getChatInviteLinkMembers`, `getChatInviteLinkCounts` | Med | S |
| 27 | Per-chat notifications are mute-only; chosen sound is not played | Custom sound, preview, mute until a date, "add exception"; play the sound locally | `src/ui/session/content/chat_info_window.rs:480`, `settings/notification_exceptions_page.rs`, `src/application.rs` | `setChatNotificationSettings`, `getSavedNotificationSound` | Med | S |
| 28 | Topic list lacks search, mark as read, pinned order | Three additions to the topic list and its menu | `src/ui/session/sidebar/topic_list.rs`, `topic_row_menu.blp` | `getForumTopics.query`, `viewMessages`, `setPinnedForumTopics` | Med | S |
| 29 | No own QR code or profile link; contacts sort by name only | QR page in own profile; "last seen" sort | `src/ui/session/profile/own_profile.rs`, `src/ui/session/contacts_window/mod.blp:80` | `getUserLink`, `user.status` | Med | S |
| 30 | Frozen-account and birthdays banners missing | Two more banner kinds | `session/mod.rs:980,982`, `src/ui/session/sidebar/banners.rs` | `updateFreezeState`, `updateContactCloseBirthdays` | Med | S |
| 31 | Profiles miss similar channels, personal channel, business hours and location; no business intro in an empty chat | Rows in the info window; intro card | `src/ui/session/content/chat_info_window.rs:780`, `chat_history.rs` | `getChatSimilarChats`, `userFullInfo.personal_chat_id`, `userFullInfo.business_info` | Med | S |
| 32 | Media viewer and chat header menus are short | Viewer: forward, delete, reply. Header: mute, clear history, delete, report | `src/ui/session/content/media_viewer.blp:7-25`, `chat_history.ui:675-741` | `forwardMessages`, `deleteMessages`, `deleteChatHistory`, `reportChat` | Med | S |
| 33 | Stories: heart-only reaction, own-account posting only, no repost | Reaction picker, "post as" channel, repost | `src/ui/session/stories/viewer.rs:356`, `post.rs:334,558` | `getStoryAvailableReactions`, `getChatsToPostStories`, `postStory.from_story_full_id` | Med | S |
| 34 | Archive settings and small privacy/data rows missing | Archive settings page; clear payment info; suggest frequent contacts; delete cloud drafts; reset notifications; contact-joined and pinned-message toggles | `src/ui/session/settings/privacy_page.rs`, `data_storage_page.rs`, `notifications_page.rs` | `setArchiveChatListSettings`, `deleteSavedOrderInfo`, `deleteSavedCredentials`, `clearAllDraftMessages`, `resetAllNotificationSettings` | Med | S |
| 35 | No reply in another chat | Reply panel option → chat picker → target composer | `src/ui/session/content/chat_action_bar/`, `forward_window.rs` | `inputMessageReplyToExternalMessage` | Med | M |
| 36 | No Saved Messages tags | Tag list, filter in search, rename | `src/ui/session/saved_messages/mod.rs`, `chat_history/search.rs`, `session/mod.rs:999` | `getSavedMessagesTags`, `searchSavedMessages`, `setSavedMessagesTagLabel` | Med | M |
| 37 | Paid messages cannot be sent or resent | Price notice, Stars confirmation, resend with payment | `src/ui/session/content/chat_action_bar/sending.rs`, `message_row/mod.rs:1157` | `messageSendOptions.paid_message_star_count`, `resendMessages` | Med | M |
| 38 | Chat list has no multi-select and no pinned reorder | Selection mode with bulk actions; drag to reorder pins | `src/ui/session/sidebar/selection.rs`, `row/menu_actions.rs`, `chat_list.rs` | `readChatList`, `setPinnedChats` | Med | M |
| 39 | Admin tools: no discussion group, recent actions unfiltered | Discussion group page; event-log filters and search | `src/ui/session/profile/edit_chat.rs`, `event_log.rs:275` | `setChatDiscussionGroup`, `getSuitableDiscussionChats`, `chatEventLogFilters` | Med | M |
| 40 | No playback speed, no full audio player | Speed for voice, music, video; playlist with shuffle and repeat (needs a direct GStreamer dependency) | `src/model/audio_player.rs:33-40`, `src/ui/components/audio_player_bar.rs`, `media_viewer.rs` | – | Med | M |

Next in line, not ranked: message effects; request-users / request-chat keyboard buttons and `switchInline` to a chosen chat; chat appearance for groups and channels and per-chat wallpaper; share-in from the desktop ("Open with", command line); Stars and gifts follow-ups (transaction detail, cancel or renew a subscription, tappable gift messages, upgrade, transfer); boosters list; accent colours and themes; settings search; folder tags; channel direct messages and suggested posts; story areas; live location; conference call creation.

## 4. Could not determine

Method limits:

- Nothing was run. Every status comes from reading code; a `present` row means a reachable UI path exists in code, not that it works against a server.
- `ui/ChatActivity.java` (49,740 lines) and `ui/PhotoViewer.java` (24,305 lines) were not read end to end. Outside section 2, the one-line Android behaviours are summaries taken from the named screens, their menu ids and `strings.xml` keys.
- iOS was compared by module name, and by code only for section 2.

Statistics (2(a)):

- Whether Android shows the message-menu "Statistics" item in some other build: in this checkout `OPTION_STATISTICS` has a handler but no code path that adds it.
- The exact `ChartPickerDelegate` gesture set (edge handles versus window drag, tap-to-centre) and whether any pinch gesture exists elsewhere.
- The header of the standalone `BoostsActivity` beyond its three buttons, the full top-member long-press menu, and `BotStarsActivity` block by block.
- Whether `getChatRevenueTransactions` in 1.8.66 returns exactly what Android's TON tab shows.
- iOS `GraphCore` internals; server-side thresholds for `can_get_statistics`.

Forwarding, reply, sending (2(b)):

- The exact `canSchedule` conditions in the picker's send menu (`ui/DialogsActivity.java:12143-12153`) and the status rule that hides "Send When Online" (`ChatActivityEnterView.java:8112-8117`).
- Which TDLib option carries the quote length limit.
- Whether `messageSendOptions.only_preview` gives a usable forward preview.
- Whether our reply panel offers a separate "clear quote" control, and whether sticker, voice and inline-result sends honour the silent and schedule options.
- The TDLib mapping for "Repost to story" from a message.

Chat list, search, accounts, notifications:

- Whether pinning past the server limit shows a clear message (`pinned_chat_count_max` is stored, the error path was not traced).
- Whether TDLib delivers reaction, story, pinned-message and scheduled-message-sent notifications through `updateNotificationGroup` on a non-push client.
- Whether the missed-call and SMS word/phrase code types work in our single code field.
- Whether the missing-avatar notification gap is masked in practice; it was established from code only.
- Whether `chatFolderName.animate_custom_emoji` survives a folder edit.
- Whether notifications are shown for all logged-in accounts or only the active one.
- Android secret-chat search in global results (storage code is outside the checkout).

Chat screen, messages, media:

- Whether the scroll-to-bottom button shows the unread counter.
- Whether a scheduled message's content can be edited from the scheduled list.
- Whether items can be removed or reordered in the send-media preview grid.
- View-once voice note playback; premium sticker effects and reaction animations (judged by missing TDLib calls).
- Rendering depth of `messageRichMessage` compared with Android's `ui/iv/RichBlockCell.java`; rendering of ephemeral/guest bot messages.
- Whether an amount picker precedes the paid-reaction call at `src/ui/session/content/message_row/reactions.rs:738`.

Profiles, stories, calls, secret chats:

- Whether the profile shows all active usernames or only the first; whether video avatars animate.
- Whether the 60-second limit and missing re-encoding make typical story videos fail on the server.
- Whether `ChatAvailableReactions` handling covers the paid-reaction switch of channels.
- The scope of `setChatMemberTag` in `admin_rights.rs:103` (own tag or any member).
- Which secret-chat layer features (albums, video notes, GIF) behave correctly through the generic send path.

Bots, premium, links, settings:

- Whether `open_message_link` in `src/ui/session/link_handler.rs` honours comment-thread links, media timestamps and `for_album`.
- Whether TDLib 1.8.66 can serve `BotProfileWidgetActivity` and the `ui/bots/Agent*` screens; no matching method was found by name.
- Whether the chosen notification sound is ever played locally (no reference found in `src/application.rs`; the audio path was not traced end to end).
- Whether `privacy_rule_page` exposes the "Premium users" and "bots / mini apps" exceptions that the model supports (`src/model/privacy_rules.rs:58-60,155-159`).
- Whether the default auto-delete row offers a custom period.
- Whether the story notification switch uses the "important only" mode (`use_default_mute_stories`).
- Whether the passcode screen distinguishes PIN from password; the hash is iterated SHA-256 stored in GSettings (`src/model/passcode.rs:5-8`), not in a system keyring.

