# Menu parity audit: Strizh vs the official Android and iOS clients

Scope: every menu surface of a chat client — which items exist, when they are shown, in which order — compared between the Android source, the iOS source and this repository. Read-only audit; nothing was built or run.

## How to read this

- **Android source** = `TMessagesProj/src/main/java/org/telegram/...` (paths below are relative to that directory; `ui/` and `messenger/`). English strings come from `res/values/strings.xml`. The checked-out Android tree is newer than the public store build in places (it contains `TLGen_*` types, monoforum / "community" / on-chain gift code); rows that exist only because of that are marked *(new)*.
- **iOS source** = `submodules/...` (paths relative to the repository root). English strings come from `Telegram/Telegram-iOS/en.lproj/Localizable.strings`.
- **Ours** = `src/ui/session/...` in this repository.
- Tie-breaker: where Android and iOS differ, the **Android** behaviour is the target.
- "Ours" column: **present** (same item, same condition as far as read), **absent**, **differs: …** (exists but label / condition / place / order is different), **n/a** (cannot apply to a desktop GTK client).
- TDLib method names were checked against `docs/TDLIB-COVERAGE.md` and against calls already present in `src/`; the one name that could not be checked is marked `(?)`.
- Effort (S/M/L) is an estimate, not a measurement.
- *(inferred)* marks anything not read directly from source in this pass.
- Line numbers are those of the checked-out trees and are given as `~N` because they move between releases; the method / identifier is the stable reference.

Role vocabulary: *owner* = `chat.creator` / `chatMemberStatusCreator`; *admin(X)* = administrator with right X; *member*; *subscriber* (channel member without rights); *restricted*; *left* (not in chat).

---

## Status on branch `menus-parity`

The "Ours" cells below were rewritten for the rows this branch changed; **matches** means the item, its condition and its place follow Android as read from the source. Rows not touched keep the audit's wording.

- Decision functions, one per menu, with unit tests: `content/message_menu_items.rs` (message menu, selection bar, delete dialog), `chat_menu_items.rs` (chat header, chat list row, forum topic, profile buttons), `content/chat_action_bar/panel.rs` (composer panel, attach menu, send menu).
- Left out because the target screen does not exist yet: Customize (per-chat notifications), Translate (whole chat), Set Wallpaper, Statistics (channel and post), Direct Messages, fee items, Share (bot / channel link sheet), Voice Chat / Live Stream and Add Story as profile buttons, Music in the attach menu, "Delete from cache".
- Not done: selection mode of the chat list (4.1) and of topics (6.15), edited-time row (2.5), sponsored and service message menus.
- Kept although Android has no such entry: Start Video Chat, Scheduled Messages, Show Pinned Panel, Encryption Key and Close Secret Chat in the header menu; in the chat list menu, and only on the pointer layout, Open in Separate Window, Call, Video Call, Start Secret Chat; View Stories.

---

## 1. Chat header "⋮" menu

Android: `ui/ChatActivity.java`, `createView()` (~4340–4636), the `headerItem` sub-items, in source order. Visibility is refined later in `checkActionBarMenu()` (~20485), `updateBotButtons()` (~21195), `updateTranslateItemVisibility()` (~12037), the top-panel update (~31350) and `updateTitleIcons()` (~21270).
The menu exists only when `(chatMode == 0 && (threadMessageId == 0 || isTopic)) || chatMode == MODE_SUGGESTIONS`, and not for the Replies user or report mode. Scheduled / pinned / saved-topic sub-screens have no ⋮.

iOS: the chat navigation bar has no ⋮ menu; its right item is the avatar, which opens the profile *(inferred: no such menu was found in the chat controller files read)*. The same actions live in the profile "More" menu (`PeerInfoScreenPerformButtonAction.swift`, `case .more`), so the iOS column names that place.

Ours: built per chat in `content/chat_history/header_menu.rs` from `chat_menu_items::header_groups`.

| # | Item (Android string) | Shown when | Order & grouping | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 1.1 | View as Chats | Saved Messages only (`currentUser.self && chatMode != MODE_SAVED`), and only if `SavedMessagesController.hasDialogs()` | first; coloured gap after | yes (`savedChatsItem`) | chat list of Saved Messages (not in a menu) | **matches**: "View as Chats", first with a gap; shown for Saved Messages whether or not it has topics yet (the dialog says when there are none) | `loadSavedMessagesTopics` | S |
| 1.2 | Mute / Unmute | every chat except Saved Messages | first; opens a swipe-back sub-menu; coloured gap after. When muted, a tap unmutes at once | yes (`muteItem`, `ChatNotificationsPopupWrapper`) | profile button "Mute" + its sub-menu | **matches**: first with a gap; opens the choices, a muted chat is unmuted at once; hidden for Saved Messages and for someone outside the chat | `setChatNotificationSettings` | S |
| 1.2a | └ Disable sound / Enable sound | inside Mute | sub-menu item 1 | yes (`SoundOff`/`SoundOn`) | "Disable Sound"/"Enable Sound" | **matches** | `setChatNotificationSettings` (sound) | S |
| 1.2b | └ Mute for 1 hour (`MuteFor1h`) | inside Mute | 2 | yes | "Mute for…" presets | **matches** | same | S |
| 1.2c | └ Mute for… (custom picker) | inside Mute | 3 | yes (`MuteForPopup`) | yes | **matches** in place; the picker is a list of periods (30 min … 1 week), not a wheel | same | M |
| 1.2d | └ Customize | inside Mute | 4 | yes (`NotificationsCustomize` → `ProfileNotificationsActivity`) | yes | pending: no per-chat notification screen to open, so the item is left out | same | M |
| 1.2e | └ Mute forever / Unmute | inside Mute | last, red when muting | yes (`MuteNotifications`/`UnmuteNotifications`) | yes | **matches** (not red) | same | S |
| 1.3 | Direct Messages *(new)* | channel with a linked monoforum and `ChatObject.canManageMonoForum` | after the mute gap | yes (`open_direct`) | — | absent | `getDirectMessagesChatTopic` family | L |
| 1.4 | Call | private chat with a user, `userFull.phone_calls_available`; hidden while the call icon is shown in the bar (`showAudioCallAsIcon`) | — | yes | profile button "Call" | **matches**: `userFullInfo.can_be_called` (the bar has no call icon, so the item is never hidden for it) | `createCall`; `userFullInfo.can_be_called` | S |
| 1.5 | Video Call | as Call and `userFull.video_calls_available` | after Call | yes | profile button "Video" | **matches**: `supports_video_calls` | `createCall(is_video)` | S |
| 1.6 | Search | whenever the search field exists (not secret) and search is not shown as a bar icon | — | yes | profile button "Search" | **matches**: in the menu; the header-bar button stays as well | `searchChatMessages` | — |
| 1.7 | Boost Channel / Boost Group | `ChatObject.isBoostSupported(chat)` and (I am Premium, or the chat is boosted, or I am an admin) | — | yes (`boost_group`) | "Boost Channel"/"Boost Group" in More | **matches**: "Boost Channel" / "Boost Group" for Premium accounts and for owners and admins (the "already boosted" case is not known here) | `getChatBoostStatus`, `boostChat` | S |
| 1.8 | Translate | chat is translatable and the translate bar was hidden (`isTranslateDialogHidden && isDialogTranslatable`) | — | yes (`translateItem`) | "Translate" in More | pending: no chat-wide translation | `toggleChatIsTranslatable`, `translateMessageText` | M |
| 1.9 | Report | group / supergroup / channel where I am neither owner nor admin (`!currentChat.creator && !ChatObject.hasAdminRights`) | — | yes (`report`) | "Report" in More | **matches**: groups and channels, for everyone but owners and admins | `reportChat` | S |
| 1.10 | Add to contacts / Share my contact | private chat, not the Verify / Replies service users; label and visibility follow the server "peer settings" (not a contact → Add; can share phone → Share) | — | yes (`addContactItem`) | "Add to Contacts" in More | **matches**: follows `chat.action_bar` and `is_contact` | `addContact`, `sharePhoneNumber` | S |
| 1.11 | Set self-destruct timer | secret chat in state "ready" (`checkActionBarMenu`) | — | yes (`timeItem2`) | avatar/timer in the bar | **matches** ("Set self-destruct timer") | `setChatMessageAutoDeleteTime` | — |
| 1.12 | View as topics | forum supergroup, not inside a topic (`currentChat.forum`) | — | yes (`viewAsTopics`) | — | **matches** ("View as topics") | `toggleChatViewAsTopics` | — |
| 1.13 | Set Wallpaper | whenever the chat theme can change (`themeDelegate.isThemeChangeAvailable`) — private chats, groups, channels | — | yes (`change_colors`) | "Change Wallpaper" in More | absent | `setChatBackground`, `setChatTheme` | M |
| 1.14 | Add to Home screen | Saved Messages (in this header); for other chats it is in the profile ⋮ | — | yes | — | n/a | — | — |
| 1.15 | Clear history ("Clear All History" for a bot forum) | not in a topic, not a monoforum; then `chatInfo.can_delete_channel` or not a channel-type chat or a **private** supergroup. So: private, bot, basic group, private supergroup — yes; public supergroup / channel — only with delete rights | before leave/delete | yes (`clearHistoryItem`) | "Clear Messages" in More | **matches**: not for channels and public supergroups; label always "Clear history" ("Clear All History" variant not done) | `deleteChatHistory` | S |
| 1.16 | Leave Group / Leave channel | supergroup / channel, **not owner**, currently a member (`!currentChat.creator && !ChatObject.isNotInChat`) | last | yes (`delete_chat`, `LeaveMegaMenu` / `LeaveChannelMenu`) | "Leave Group"/"Leave Channel" in More | **matches**: "Leave Group" / "Leave channel", not for the owner, not for someone outside | `leaveChat` | S |
| 1.17 | Delete and leave group | basic group, any role | last | yes (`DeleteAndExit`) | "Leave Group" / "Delete Group" | **matches** | `leaveChat`, `deleteChatHistory` | S |
| 1.18 | Settings | bot that declares a `/settings` command (`updateBotButtons`) | bot block | yes (`bot_settings`) | "Settings" in More | **matches**: bots listing `/settings` | `sendMessage` (`/settings`) | S |
| 1.19 | Help | bot that declares a `/help` command | after Settings | yes (`bot_help`) | "Help" in More | **matches**: bots listing `/help` | `sendMessage` (`/help`) | S |
| 1.20 | Report (bot) | bot, not the support user | red | yes (`ReportBot`) | "Report" | **matches** (red, not for support accounts) | `reportChat` | S |
| 1.21 | Delete and Block | bot | red, last | yes (`DeleteAndBlock`) | profile button "Stop" | **matches** (red) | `setMessageSenderBlockList`, `deleteChatHistory` | S |
| 1.22 | Delete Chat | private chat with a normal user | last | yes (`DeleteChatUser`) | — (chat list) | **matches** | `deleteChatHistory`, `deleteChat` | S |
| 1.23 | Remove Fee / Charge Fee *(new)* | monoforum I manage, inside a topic, paid messages on | own block with a gap and a hint text | yes | — | absent | `allowUnpaidMessagesFromUser` | L |
| 1.24 | All Topics | inside a forum topic when no topic list is below it in the navigation stack | — | yes (`open_forum`) | — | absent as a menu item *(our back action returns to the topic list)* | — | S |
| 1.25 | Close topic | inside a topic, `ChatObject.canManageTopic` and the topic is open | last | yes (`closeTopicItem`) | — | absent in header (topic row menu has it) | `toggleForumTopicIsClosed` | S |
| 1.26 | Copy / Share / Rename / Delete (business link editor) | `MODE_EDIT_BUSINESS_LINK` only | Delete red | yes | — | absent | business link methods | M |
| 1.o1 | *(ours only)* View Info | always | first | — (tap the title) | — | extra item | — | — |
| 1.o2 | *(ours only)* Start Video Chat | group / supergroup / channel where I can manage video chats | 4th | not here — profile ⋮ "Start Voice chat" | profile button | differs: place | `createVideoChat` | — |
| 1.o3 | *(ours only)* Scheduled Messages | chat has scheduled messages | 5th | not here — a button in the composer | composer button | differs: duplicated (we also have the composer button) | `getChatScheduledMessages` | — |
| 1.o4 | *(ours only)* Show Pinned Panel | pinned bar was hidden | 9th | not here — tap on the pinned strip | — | extra item | — | — |
| 1.o5 | *(ours only)* Encryption Key | secret chat, ready | second section | not here — profile row | profile row | differs: place | — | — |
| 1.o6 | *(ours only)* Close Secret Chat / Delete Secret Chat | secret chat | second section | Android has only "Delete Chat" | — | extra items | `closeSecretChat`, `deleteChat` | — |

Order on Android for the common cases:
- **Private user**: Mute ▸ | Call, Video Call, [Search], [Translate], Add to contacts, Set Wallpaper, Clear history, Delete Chat.
- **Bot**: Mute ▸ | [Search], [Translate], Add to contacts, Set Wallpaper, Clear history, Settings, Help, Report (red), Delete and Block (red).
- **Basic group**: Mute ▸ | [Search], [Boost], [Translate], Report (non-admin), Set Wallpaper, Clear history, Delete and leave group.
- **Supergroup / forum**: Mute ▸ | [Search], Boost Group, [Translate], Report (non-admin), View as topics (forum), Set Wallpaper, Clear history (private or with rights), Leave Group (non-owner).
- **Channel**: Mute ▸ | [Direct Messages], [Search], Boost Channel, [Translate], Report (non-admin), Set Wallpaper, [Clear history: only with delete rights], Leave channel (non-owner).
- **Channel owner**: Mute ▸ | [Direct Messages], [Search], Boost Channel, [Translate], Set Wallpaper, [Clear history]. No Report, no Leave.
- **Secret chat**: Mute ▸ | Call, Video Call, Add to contacts, Set self-destruct timer, Set Wallpaper, Clear history, Delete Chat. No Search.
- **Saved Messages**: View as Chats | [Search], Set Wallpaper, Add to Home screen, Clear history, Delete Chat.

Ours today, any chat: View Info, Call, Video Call, Start Video Chat, Scheduled Messages, Boosts, View as Topics, View Saved Topics, Show Pinned Panel, Leave Chat | Encryption Key, Set Self-Destruct Timer, Close Secret Chat, Delete Secret Chat.

---

## 2. Message menu, multi-select toolbar, reactions strip

Android: `ui/ChatActivity.java` — `createMenu()` (~32765) decides popup vs selection; `fillMessageMenu()` (~47701–48377) fills the items; `getMessageType()` (~20525) classifies the message (`-1` sending/editing, `0` failed, `1` service/no actions, `20` failed text, `2+` normal by media kind); `processSelectedOption()` (~35391) runs them. Option ids are `OPTION_*` (~1257).
A **tap** on a bubble opens the popup; a **long press** on a normal message enters selection mode (there is no "Select" item). The popup is used on long press only for sending / failed / service messages (`single || type < 2 || type == 20`).

iOS: `submodules/TelegramUI/Sources/ChatInterfaceStateContextMenus.swift`, `contextMenuForChatPresentationInterfaceState`. Long press opens the menu; "Select" is its last item.

Ours: `content/message_menu.rs` (`PRIMARY`, `EXTRA`, `SECONDARY`), enabled by `MessageRow::update_actions()` / `menu_action_enabled()` in `content/message_row/mod.rs`; asynchronous rows use `getMessageProperties`.

Shared flags on Android (all in `fillMessageMenu`):
- `allowChatActions` = may I write here: false for scheduled mode, sponsored, thread head, not in chat, channel without `ChatObject.canPost`, `!ChatObject.canSendMessages`.
- `allowPin` = `ChatObject.canPinMessages(chat)` for chats (`messenger/ChatObject.java`: `canUserDoAction(ACTION_PIN)` — honours default member permissions — or channel admin with `edit_messages`); for private chats `userInfo.can_pin_message`; never in secret chats, scheduled mode, comment threads, Saved-topic mode; message must be sent, not a service message.
- `allowEdit` = `message.canEditMessage(chat)`, no pending voice, not a story / poll; an album is editable only if fewer than two captions.
- `noforwards` = protected chat (`isPeerNoForwards()`) or `message.noforwards`.

### 2.1 Popup items (normal sent message, non-secret chat), in Android order

| # | Item | Shown when | Order & grouping | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 2.1 | Reactions strip (above the menu) | `isReactionsAvailable`: not secret, not scheduled / quick replies, `message.isReactionsAvailable()`, chat reactions not "none" (or paid reactions on), and in groups `ChatObject.canUserDoAction(ACTION_SEND_REACTIONS)` (`createMenu`, ~33086–33121). In Saved Messages the strip is the **tags** strip (`TYPE_TAGS`) with a Premium hint | above the list | yes (`ReactionsContainerLayout`) | yes | **matches**: above the rows and outside their scroller in the phone sheet; top, then recent, then popular reactions of `getMessageAvailableReactions` | `getMessageAvailableReactions`, `addMessageReaction` | — |
| 2.2 | Reacted users list ("N Reactions", tabs per reaction) | groups (not channels, not private): message has reactions, `reactions.can_see_list` | first row, opens a sub-page with Back | yes (`ReactedUsersListView`) | yes | **matches**: "N Reactions" first row, opens the list | `getMessageAddedReactions` | S |
| 2.3 | Seen by ("N Seen", avatars) | my message in a basic group / supergroup of at most `chatReadMarkSizeThreshold` members, not older than `chatReadMarkExpirePeriod`, read, sent | first row when there is no reactions row | yes (`MessageSeenView`) | yes | **matches**: "N Seen" in the first block | `getMessageViewers` | S |
| 2.4 | Read time ("read today at …" / "show when read") | my message in a private chat with a real user, within `pmReadDateExpirePeriod`, partner did not hide read time | first row | yes (`MessagePrivateSeenView.TYPE_SEEN`) | yes | **matches** in the first block; "show when read" upsell not done | `getMessageReadDate` | S |
| 2.5 | Edited time ("edited today at …") | any edited message | info row | yes (`TYPE_EDIT`) | yes | pending (no edited-time row) | — (`message.edit_date`) | S |
| 2.6 | Open Profile | screen reader on, incoming message | first | yes | — | n/a | — | — |
| 2.7 | Increase Speed | non-Premium, file ≥ 150 MB being downloaded | first | yes | yes | absent | — | S |
| 2.8 | Send Now | scheduled-messages screen | first | yes (`OPTION_SEND_NOW`) | yes | differs: a button in the scheduled dialog, not a message menu | `editMessageSchedulingState` | — |
| 2.9 | Call Back / Call Again | call service message (missed or busy incoming → "Call Back") | — | yes | (tap) | absent | `createCall` | S |
| 2.10 | Rate Call | call message, `VoIPHelper.canRateCall` | after 2.9 | yes | yes ("Rate This Call") | absent | `sendCallRating` | M |
| 2.11 | Reply | `allowChatActions`; **also** in a channel I cannot post in, when the message is forwardable (reply goes to another chat); never inside the pinned list or for a welcome message | first of the main block | yes (`OPTION_REPLY`) | yes | **matches**: `can_be_replied`, or `can_be_replied_in_another_chat` for a channel post (then a chat is picked and the reply quotes the post) | `sendMessage` with `inputMessageReplyToExternalMessage` | M |
| 2.12 | Copy | text / caption / dice / emoji present and not protected content | after Reply | yes (`OPTION_COPY`) | yes | **matches**: "Copy", after Reply | — | S |
| 2.13 | View N Replies / View Thread | supergroup, not already in a thread, message has replies (or the group is a linked discussion group) and `canViewThread()` | after Copy | yes (`OPTION_VIEW_REPLIES_OR_THREAD`) | yes | **matches**: "View N Replies" / "View Thread" by `can_get_message_thread` in supergroups | `getMessageThread` | S |
| 2.14 | Copy Link | supergroup or channel, not scheduled, not sponsored | after thread | yes (`OPTION_COPY_LINK`) | yes (same, via `chatMessageCopyLinkKind`) | **matches**: `can_get_link`; not in scheduled mode | `getMessageLink` | — |
| 2.15 | View in Topic | forum shown as one chat (not inside a topic), message belongs to a topic | — | yes (`OPTION_VIEW_IN_TOPIC`) | — | **matches**: message of another topic in the unified forum view | `getForumTopic` | S |
| 2.16 | Save to gallery | photo / video (not protected, not a blurred or view-once medium) | media block | yes | "Save Image" / "Save Video" | differs: "Save As…" (file dialog) | `downloadFile` | — |
| 2.17 | Save to downloads / Save to music | document / audio, not protected, not view-once | media block | yes | "Save to Files" | differs: "Save As…" | `downloadFile` | — |
| 2.18 | Share (file to another app) | video / audio / document, not protected | after Save | yes (`OPTION_SHARE`) | — | n/a ("Show in Folder" is our equivalent) | — | — |
| 2.19 | Save to GIFs | GIF document (also a GIF in a link preview) | media block | yes | "Save GIF" | **matches**: hidden for protected content | `addSavedAnimation` | — |
| 2.20 | View Stats (poll) | open poll, `results.can_view_stats`, not forwarded | poll block | yes (`OPTION_VIEW_STATISTICS`) | "View Statistics" | absent | `getPollVoters` | M |
| 2.21 | Retract Vote | open poll I voted in, `message.canUnvote()` | poll block | yes | yes | differs: a button inside the poll bubble, not in the menu | `setPollAnswer` | S |
| 2.22 | Stop Poll / Stop Quiz | open poll, not forwarded, mine (groups / private) or channel admin with `edit_messages` | poll block | yes | yes | present (`can_be_edited`); one label for quizzes | `stopPoll` | S |
| 2.23 | Edit (checklist) / Add Tasks | checklist I may edit / append to | poll block | yes (`EditToDo`, `AddTasks`) | "Add a Task" | absent | `editMessageChecklist`, `addChecklistTasks` | M |
| 2.24 | Apply localization file / Apply theme file | `.xml` language file / theme file | — | yes | — | n/a | — | — |
| 2.25 | Add to Stickers / Add to Masks | sticker message with a set | sticker block | yes | "View Sticker Set" | differs: label "Show Sticker Pack" | `getStickerSet`, `changeStickerSet` | S |
| 2.26 | Add to Favorites / Delete from Favorites | sticker; adding needs `canAddStickerToFavorites()` | after 2.25 | yes | yes | **matches** ("Delete from Favorites") | `addFavoriteSticker`, `removeFavoriteSticker` | — |
| 2.27 | Add Contact | contact message whose user is not me and not in my contacts | contact block | yes (`OPTION_ADD_CONTACT`) | — | absent | `addContact` | S |
| 2.28 | Copy (phone number) / Call | contact message with a phone number | contact block | yes | — | absent | — | S |
| 2.29 | Forward | not protected, not scheduled / quick reply, not sponsored, not a call, live location, gift, wallpaper or expired story | after the media block | yes (`canForward`) | yes | **matches**: `can_be_forwarded`, Android position | `forwardMessages`; `messageProperties.can_be_forwarded` | S |
| 2.30 | Pin / Unpin | `allowPin` / `allowUnpin` (see flags). Members may pin where default permissions allow; private chats may pin | after Forward | yes | yes | **matches**: `can_be_pinned` | `pinChatMessage`, `unpinChatMessage`; `messageProperties.can_be_pinned` | S |
| 2.31 | Stop Sharing Location | my live location that is still running | — | yes | yes | absent | `editMessageLiveLocation` | S |
| 2.32 | Translate | message has translatable text (not an animated emoji or dice) or is a poll; `createMenu` then keeps the row only when context translation is enabled and the detected language is not one of mine (`isContextTranslateEnabled`, `waitForLangDetection`) *(the second half is partly inferred)* | after Pin | yes (`OPTION_TRANSLATE`) | yes | differs: hidden for text in the interface script (no language detector); Android position | `translateMessageText` | S |
| 2.33 | Speak | text message | — | — | yes | absent (iOS only; not a target) | — | — |
| 2.34 | Edit | `allowEdit` | after Translate | yes | yes | **matches**: `can_be_edited`, Android position | `editMessageText`, `editMessageCaption` | S |
| 2.35 | Add Offer *(new)* | monoforum, single message without an offer | — | yes | "Suggest a Post" family | absent | suggested-post methods | L |
| 2.36 | Reschedule | scheduled screen, `canEditMessageScheduleTime` | — | yes | yes | differs: button in the scheduled dialog | `editMessageSchedulingState` | — |
| 2.37 | Add Fact Check / Edit Fact Check | channel post, account may edit fact checks | — | yes | yes | absent | `setMessageFactCheck` | M |
| 2.38 | Report ("Block user" inside the Replies chat) | incoming sent message in a group / channel, or from a bot; not scheduled | before Delete | yes (`OPTION_REPORT_CHAT`) | yes | **matches** | `reportChat` | — |
| 2.39 | Delete ("Remove" in a Saved-topic view) | `message.canDeleteMessage(...)`; not the head message of a thread | last, opens a dialog with "Also delete for X" / admin options (delete all from user, ban, report spam) | yes (`OPTION_DELETE`) | yes, red | **matches**: one "Delete"; the dialog offers "Also delete for …" / "Delete for all members" / "Unsend my messages" by `can_be_deleted_for_all_users` | `deleteMessages`; `messageProperties.can_be_deleted_*` | S |
| 2.40 | Select | — | iOS: after a separator, last | no (long press selects) | yes | **matches**: last, after a separator ("Select Text" and "Show in Folder" are pointer-layout extras and absent from the phone sheet) | — | S |
| 2.41 | Save for notifications | voice / audio suitable as a notification sound | info block | yes | yes | absent | `addSavedNotificationSound` | S |
| 2.42 | Rate transcription (👍/👎) | Premium, voice message with a transcription | info block | yes | yes | absent | `rateSpeechRecognition` | S |
| 2.43 | "Forwards from this … are restricted" hint | protected chat / message | footer text | yes (`showNoForwards`) | — | absent | — | S |
| 2.44 | Send Gift to … / Send Another Gift | gift service message in a private chat | service block | yes (`OPTION_GIFT`) | yes | absent | gift methods | M |
| 2.o1 | *(ours only)* Select Text | text present, not in selection mode | 5th | — | — | extra (needed: labels are not selectable by default) | — | — |
| 2.o2 | *(ours only)* Quote | part of the text is selected and I can reply | extras | Android: "Quote" lives in the text-selection toolbar | text-selection menu | differs: place | `inputTextQuote` | — |
| 2.o3 | *(ours only)* Copy Image | photo, not protected | extras | — | — (iOS copies the image with "Copy") | extra | — | — |
| 2.o4 | *(ours only)* Show in Folder | file already downloaded | extras | — | — | extra (desktop) | — | — |
| 2.o5 | *(ours only)* Open | location / venue rows | primary | — (tap) | — | extra | — | — |
| 2.o6 | *(ours only)* Copy Debug Entry | debug options on | after a separator | — | — | extra (development) | `getMessage` | — |

### 2.2 Other message states (Android)

| # | State | Items, in order | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|
| 2.50 | Sending / uploading (`type == -1`) | Copy (if text), **Cancel sending** | yes | "Cancel Sending" | **matches**: Copy (if text), Cancel Sending | `deleteMessages` on the pending message | S |
| 2.51 | Failed (`type == 0`) | **Retry**, Delete | yes | "Resend", Copy, Edit, Delete | **matches**: Retry, Copy, Delete | `resendMessages` | S |
| 2.52 | Failed text (`type == 20`) | Retry, Copy, Delete | yes | same as 2.51 | **matches**: Retry, Copy, Delete | `resendMessages` | S |
| 2.53 | Service message (`type == 1`) | Reply, View N Replies, View in Topic, Pin/Unpin, Translate, Edit, Report, [gift: Copy, Send Gift], Delete. "Delete" is not offered for the "topic created" message | yes | mostly Delete only | not determined (which rows our service messages show was not read) | — | S |
| 2.54 | Auto-delete timer service message | the popup is the auto-delete picker itself (`AutoDeletePopupWrapper`), for private chats or admins with delete rights | yes | — | absent | `setChatMessageAutoDeleteTime` | M |
| 2.55 | Secret chat message | Reply, Copy, [Save / Share], [Add to Stickers], [contact items], Delete. No Forward, Pin, Edit, Translate, Report, reactions | yes | yes | **matches**: Reply, Copy, Delete, Select (no Forward, Pin, Edit, Translate, Report) | — | S |
| 2.56 | Sponsored message | Hide (non-Premium, not reportable) **or** About These Ads, Report Ad, Remove Ads; sponsor info block with Copy | yes | "About This Ad", "Report Ad", "Remove Ad", "Hide" | differs: "About This Ad" and "Report or Hide" are buttons on the bubble (`message_row/bubble.rs`), no menu | `reportChatSponsoredMessage`, `clickChatSponsoredMessage` | S |
| 2.57 | Protected content (`noforwards`) | no Copy, Save, Share, Forward, Save to GIFs; footer hint 2.43 | yes | yes | **matches**: `can_be_saved` hides Copy, Save As…, Copy Image, Save to GIFs; Forward by `can_be_forwarded` | `messageProperties` | S |
| 2.58 | Pinned-messages screen | iOS removes Reply and Select (`isPinnedMessages`); Android offers Unpin | yes | yes | not determined (our pinned list was not read) | — | S |
| 2.59 | Sensitive (hidden) media not yet revealed | Save, Share, Forward, Reply are removed | yes (`isHiddenSensitive`) | — | not determined | — | S |

### 2.3 Multi-select toolbar

Android: `createActionMode()` (~11030) for the top bar, visibility in `addToSelectedMessages()` (~20786–20990); plus a bottom bar with **Reply** and **Forward** buttons (`actionsButtonsLayout`).
iOS: `ChatMessageSelectionInputPanelNode.swift` — bottom bar: Delete, Report, Share, Forward (+ Tag in Saved Messages).
Ours: `selection_bar` in `content/chat_history.ui`: Forward, Copy, Delete, counter, Close; each enabled only by `count > 0`.

| # | Item | Shown when | Order | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 2.60 | Save to downloads / music | all selected are music **or** all are documents, none protected | 1 | yes (`save_to`) | — | absent | `downloadFile` | M |
| 2.61 | Edit | exactly one message (or one album) that is editable | 2 | yes (`edit`) | — | **matches**: one own editable message | `editMessageText` | S |
| 2.62 | Edit Message Tag | Saved Messages, Premium | 3 | yes (`tag_message`) | Tag button | absent | `addMessageReaction` (tag) | M |
| 2.63 | Add to Favorites | all selected are stickers | 4 | yes (`star`) | — | absent | `addFavoriteSticker` | S |
| 2.64 | Copy | at least one copyable, none protected | 5 | yes | — | **matches**: hidden when a selected message is protected | — | S |
| 2.65 | Forward | not Saved Messages; disabled with a tooltip when any message is protected | 6 (also bottom bar) | yes | yes | **matches**: every selected message must be forwardable | `forwardMessages` | S |
| 2.66 | Share | exactly one message, not protected | 7 | yes | yes | n/a | — | — |
| 2.67 | Delete | every selected message is deletable (`cantDeleteMessagesCount == 0`) | 8 | yes | yes | **matches**: every selected message must be deletable | `deleteMessages` | S |
| 2.68 | Reply (bottom bar) | one message (or one album), I can write, not scheduled | bottom left | yes | — | **matches**: one message, in the bar | — | S |
| 2.69 | Report | iOS: every selected message is reportable | — | — | yes | absent (Android has none either) | — | — |

---

## 3. Profile / chat-info screen

Android: `ui/ProfileActivity.java`, `createActionBarMenu()` (~12722) for the ⋮ menu and for which action buttons are available; `ui/Components/ProfileActionsView.java`, `applyVisibleActions()` (~662) for the order of the buttons row.
iOS: `submodules/TelegramUI/Components/PeerInfo/PeerInfoData/Sources/PeerInfoData.swift`, `peerInfoHeaderButtons()` (~2721); the More menu in `PeerInfoScreen/Sources/PeerInfoScreenPerformButtonAction.swift`.
Ours: `content/chat_info_window.rs` — `action_buttons()` (Message, Mute/Unmute, Search, More), `more_menu()`, the management links (~925–1015); `profile/extras.rs` for the extra rows (Call, Video Call, Send a Gift, Start Secret Chat, Encryption Key, Stories, Gifts, Boosts).

### 3.1 Action buttons row

Android order per profile kind (a button appears only if its action is available):

| Kind | Android buttons, in order | iOS buttons, in order | Ours |
|---|---|---|---|
| User | Message, Mute/Unmute, Call, Video, Gift (only when Video is unavailable) | [Message if not opened from the chat], Call, Video, Mute, [Search if opened from the chat], More | **matches**: Message, Mute/Unmute, Call, Video (by `can_be_called` / `supports_video_calls`), More; Gift is a page row; Search moved into More |
| Bot | Message, Mute/Unmute, Share, **Stop** | Message, Mute, Search, Stop (if not blocked), More | **matches** but Share: Message, Mute/Unmute, Stop / Restart, More |
| Group / forum, member | Message, Mute/Unmute, Voice Chat (or Live Stream), Add Story, Leave | Voice Chat, Mute, Search, [Leave], More | **matches** but Voice Chat, Add Story: member — Message, Mute/Unmute, Leave (not the owner of a supergroup), More; outside a supergroup — Join, Report, More |
| Group / forum, not a member | **Join**, Mute/Unmute, **Report** | Mute, Search, More | **matches** but Voice Chat, Add Story: member — Message, Mute/Unmute, Leave (not the owner of a supergroup), More; outside a supergroup — Join, Report, More |
| Channel, subscriber / admin | Voice Chat or Live Stream, Mute/Unmute, Discuss, Gift (if no Discuss and no Add Story), Share (if no Add Story), Add Story, Leave (if no Add Story) | [Live Stream], [Message: channel direct messages], Mute, Discuss, Search, [Leave], More | **matches** but Voice Chat, Gift, Share, Add Story: subscriber/admin — Mute/Unmute, Discuss (linked group), Leave (not the owner), More; outside — Join, Report, More |
| Channel, not subscribed | **Join**, Mute/Unmute, Share, **Report** | Mute, Discuss, Search, More | **matches** but Voice Chat, Gift, Share, Add Story: subscriber/admin — Mute/Unmute, Discuss (linked group), Leave (not the owner), More; outside — Join, Report, More |
| Forum topic | Message, Mute/Unmute | Mute, Search | not determined (no topic info page was found) |

| # | Button | Shown when | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|
| 3.1 | Message | user, bot, group, forum, topic; **not** for a channel (`KEY_MESSAGE` set only when there is no Discuss action and the chat is not a broadcast channel) | yes | only when the profile was not opened from the chat | differs: always, including channels | — | S |
| 3.2 | Mute / Unmute | everyone but me | yes (tap toggles / opens the mute sheet) | yes, opens a sub-menu | present (toggle forever / off only) | `setChatNotificationSettings` | S |
| 3.3 | Call | `userInfo.phone_calls_available` | yes | yes | differs: a row lower in the page (`profile/extras.rs`), not a button | `createCall` | S |
| 3.4 | Video | `userInfo.video_calls_available` | yes | yes | differs: a row, not a button | `createCall` | S |
| 3.5 | Gift | user: not deleted, not bot, not blocked, gifts purchasable; channel: `chatInfo.stargifts_available` | yes (conditional slot) | in More ("Send a Gift") | differs: row "Send a Gift" for users; channels: not determined | gift methods | S |
| 3.6 | Share | bot; public channel | yes | in More (bot "Share") | absent | `getUserLink` / chat username | S |
| 3.7 | Stop (bot) | bot profile | yes (`KEY_STOP`) | yes, when not blocked | absent as a button ("Block User" is in More) | `setMessageSenderBlockList` | S |
| 3.8 | Join | not a member of the group / channel | yes | — | absent | `joinChat` | S |
| 3.9 | Report | shown as a button when not a member | yes | in More | differs: in More for everyone who is not the owner | `reportChat` | S |
| 3.10 | Leave | member; channel: only when Add Story is unavailable | yes | yes when `canLeave` | differs: in More | `leaveChat` | S |
| 3.11 | Voice Chat / Live Stream | a video chat is running, or `ChatObject.canManageCalls(chat)` and none is running (group → Voice Chat, channel / gigagroup → Live Stream) | yes | yes | absent here ("Start Video Chat" is in the chat header menu) | `createVideoChat`, `joinVideoChat` | S |
| 3.12 | Discuss | channel with a linked discussion group (`chatInfo.linked_chat_id != 0`) | yes | yes | absent | `supergroupFullInfo.linked_chat_id` | S |
| 3.13 | Add Story | `StoriesController.canPostStories(chat)` (admin with story rights and enough boosts) | yes | — | absent | `canPostStory` | M |
| 3.14 | Search | — | not a button (⋮ "Search members"; chat search is in the chat header) | yes when opened from the chat | differs: always a button | — | — |
| 3.15 | More | — | the bar ⋮ | yes when there is anything to show | present as a button | — | — |

### 3.2 Profile "⋮" menu (Android), in source order

| # | Item | Shown when | Order & grouping | Android | iOS (More) | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 3.20 | Auto-Delete ▸ (sub-menu: off, 1 day, 1 week, 1 month, custom, and a link to the global setting) | user (not secret, not the Verify service user); group / channel when `ChatObject.canChangeChatInfo` and not a topic | first, coloured gap after | yes (`createAutoDeleteItem`) | "Enable Auto-Delete" / "Adjust Auto-Delete" ▸ | differs: only inside the Edit page of groups / channels ("Auto-Delete Messages"); **absent for private chats** | `setChatMessageAutoDeleteTime` | S |
| 3.21 | Add to Home screen | users, bots, groups, channels | — | yes | — | n/a | — | — |
| 3.22 | Share (bot) | bot | — | yes (`BotShare`) | yes | absent | — | S |
| 3.23 | Add to contacts | user who is not a contact, not a bot | — | yes (`AddContact`) | — (a row) | **matches** | `addContact` | — |
| 3.24 | Share contact | the user's phone number is known | — | yes (`ShareContact`) | "Share Contact" | absent (ours has "Share My Phone Number", a different action) | `sendMessage` (`inputMessageContact`) | S |
| 3.25 | Privacy Policy | bot with a `/privacy` command or a policy URL | — | yes (`bot_privacy`) | yes | absent | — | S |
| 3.26 | Report (bot) | bot | red | yes | yes | **matches** | `reportChat` | — |
| 3.27 | Delete and Block / Restart bot | bot: not blocked → red "Delete and Block"; blocked → "Restart bot" | red | yes | button "Stop" | differs: "Block User" / "Unblock User" | `setMessageSenderBlockList`, `sendBotStartMessage` | S |
| 3.28 | Block user / Unblock | user | — | yes | "Block User", red | present (in the destructive section) | `setMessageSenderBlockList` | — |
| 3.29 | Edit Contact | contact | — | yes | (Edit button) | present | `addContact` | — |
| 3.30 | Delete Contact | contact | — | yes | (inside Edit) | present | `removeContacts` | — |
| 3.31 | Send a Gift | user: not deleted, not bot, not secret, not blocked, not a service account, purchases allowed; channel: `stargifts_available` | — | yes (`gift_premium`) | yes | differs: a page row for users | gift methods | — |
| 3.32 | Send Money *(new)* | wallet enabled | — | yes | yes | absent | — | L |
| 3.33 | Start Secret Chat | user as in 3.31 and not blocked either way | — | yes | yes | differs: a page row | `createNewSecretChat` | — |
| 3.34 | Disable Sharing / Enable Sharing | private chat with `userInfo` loaded (per-chat protected content) | — | yes (`enable_no_forwards`) | yes | absent | `toggleChatHasProtectedContent` | M |
| 3.35 | Edit (pencil in the bar) | owner / admin of a channel; supergroup with `canChangeChatInfo`; basic group with `canChangeChatInfo`; a bot I own; a topic I can manage | bar icon, not in the list | yes (`editItemVisible`) | "Edit" bar button | differs: "Edit" is the first item of More, only with `can_change_info` (a channel admin without that right gets none, Android still opens the edit screen) | — | S |
| 3.36 | Start Voice chat / Start Live stream | `ChatObject.canManageCalls(chat)` and no call running | first of the chat block | yes (`call_item`) | button | absent here (chat header has "Start Video Chat") | `createVideoChat` | S |
| 3.37 | Statistics | `chatInfo.can_view_stats` or revenue visible or I can post stories; not a topic | — | yes | "View Statistics" | **absent** | `getChatStatistics`, `getChatRevenueStatistics` | L |
| 3.38 | Archived Stories | I can post or edit the chat's stories | — | yes (`channel_stories`) | yes | absent | `getChatArchivedStories` | M |
| 3.39 | Search members | supergroup / basic group, members visible (`!participants_hidden` or admin), member | — | yes | — | differs: search field inside the Members page | `searchChatMembers` | — |
| 3.40 | Delete topic | topic profile, `ChatObject.canDeleteTopic` | — | yes | — | absent here (topic row menu has it) | `deleteForumTopic` | — |
| 3.41 | Share (channel) | public channel | — | yes | — | absent | — | S |
| 3.42 | View discussion | channel with a linked group | — | yes | "View Discussion" | absent | — | S |
| 3.43 | Leave Group / Leave Channel | member, not in a topic. **Owner**: shown after a coloured gap, together with 3.44 | last | yes (`leave_group`) | yes, red, after a separator | **matches** | `leaveChat` | S |
| 3.44 | Delete Group / Delete Channel | owner only | last, red bold | yes (`delete_group`) | "Delete Group" (group) | present | `deleteChat` | — |
| 3.45 | Delete and leave group | basic group | last | yes | yes | differs: "Leave Group" | `leaveChat` | S |
| 3.46 | Set as main / Save to gallery / Delete (avatar) | while the avatar is expanded (`isPulledDown`); Save hidden for protected chats | avatar block | yes | avatar context menu | not determined (`profile/photo_gallery.rs` was not read) | `setProfilePhoto`, `deleteProfilePhoto` | S |
| 3.47 | Report (user) | any other non-bot user | red, after the avatar block | yes | "Report" | present | `reportChat` | — |
| 3.48 | Own profile: Edit Info, Set new photo, Change profile color, Change Username, Copy link to profile, Log out | my own profile (`UserObject.isUserSelf`) | — | yes | Settings screen | differs: only "Edit Profile" | several | M |
| 3.49 | Translate / Clear Messages / Change Wallpaper / Boost | — | — | these are in the **chat header** on Android | in More on iOS | see section 1 | — | — |

### 3.3 Management screens reachable from the profile

Android: `ui/ChatEditActivity.java` (cell creation ~870–1320, visibility in `updateFields()` ~2320–2640). Ours: `profile/edit_chat.rs` plus the link rows of `content/chat_info_window.rs`.

| # | Screen / row (Android string) | Shown when (Android) | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|
| 3.60 | Edit: photo, name, description | `ChatObject.canChangeChatInfo` | yes | yes | present (`profile/edit_chat.rs`) | `setChatTitle`, `setChatPhoto`, `setChatDescription` | — |
| 3.61 | Location | supergroup with `info.can_set_location` | yes | yes | absent | `setChatLocation` | M |
| 3.62 | Channel Type / Group Type (public / private, link, restrict saving content, join requests) | owner with `info.can_set_username` | yes | yes | differs: type + public link only; "restrict saving content" and "approve new members" not found | `setSupergroupUsername`, `toggleChatHasProtectedContent`, `toggleSupergroupJoinByRequest` | M |
| 3.63 | Collectible Links | non-owner admin of a channel that has collectible usernames | yes | — | absent | — | S |
| 3.64 | Discussion / Linked Channel | channel: admin(`change_info`); group: admin(`pin`) | yes | yes | **absent** | `setChatDiscussionGroup`, `getSuitableDiscussionChats` | M |
| 3.65 | Direct Messages (post suggestions) *(new)* | channel, admin(`change_info`) | yes | yes | absent | `setChatDirectMessagesGroup` | M |
| 3.66 | Appearance (name / profile colour, emoji status, wallpaper) | channel: `canChangeChatInfo`; supergroup: admin | yes | yes | absent | `setChatAccentColor`, `setChatProfileAccentColor`, `setChatEmojiStatus`, `setChatBackground` | L |
| 3.67 | Auto-Translate Messages | channel; needs a boost level | yes | yes | absent | `toggleSupergroupHasAutomaticTranslation` | S |
| 3.68 | Chat history for new members | group, `ChatObject.canBlockUsers`, and (supergroup or owner) | yes | yes | present | `toggleSupergroupIsAllHistoryAvailable` | — |
| 3.69 | Topics | group, **owner only**; refused when the group is a linked discussion group | yes | yes | present (role condition not read) | `toggleSupergroupIsForum` | — |
| 3.70 | Sign Messages | channel | commented out in this Android tree (`signCell`) | yes | present | `toggleSupergroupSignMessages` | — |
| 3.71 | Reactions | `canChangeChatInfo` | yes | yes | present (`profile/reactions.rs`: all / some / none, per-message limit) | `setChatAvailableReactions` | — |
| 3.72 | Permissions (incl. slow mode on Android *(inferred)*) | not a channel, not a gigagroup | yes | yes | present (`profile/permissions.rs`); Slow Mode is on our Edit page instead | `setChatPermissions`, `setChatSlowModeDelay` | S |
| 3.73 | Invite Links | visibility from `updateFields()` (admin with invite right) | yes | yes | present (`profile/invite_links.rs`: primary, additional, revoked, QR, edit, revoke, delete all revoked) | `getChatInviteLinks` family | — |
| 3.74 | Member Requests | groups; shown only when `info.requests_pending > 0` | yes | yes | differs: "Join Requests" lives inside Invite Links, always listed | `getChatJoinRequests`, `processChatJoinRequest` | S |
| 3.75 | Administrators | always in the edit screen | yes | yes | present (`profile/members.rs`, `profile/admin_rights.rs`: rights, custom title, dismiss) | `setChatMemberStatus` | — |
| 3.76 | Transfer ownership | owner, inside an admin's rights screen | yes (`ChatRightsEditActivity`) *(inferred)* | yes | absent (listed as not done in `docs/TDLIB-COVERAGE.md`) | `canTransferOwnership`, `transferChatOwnership` | M |
| 3.77 | Members / Subscribers | always | yes | yes | present | `getSupergroupMembers` | — |
| 3.78 | Removed Users | channel, or owner / admin who may change info (`blockCell`) | yes | yes | present for admin(`restrict_members`), supergroups and channels | `getSupergroupMembers` (banned) | — |
| 3.79 | Affiliate Programs | channel admins | yes | yes | absent | affiliate methods | L |
| 3.80 | Recent Actions | supergroup, channel or gigagroup | yes | yes | present (`profile/event_log.rs`), no filters or search *(inferred from the strings)* | `getChatEventLog` | S |
| 3.81 | Statistics and Boosts | `ChatObject.isBoostSupported` | yes | yes | differs: only a "Boosts" row; statistics absent | `getChatStatistics`, `getChatBoostStatus` | L |
| 3.82 | Group Stickers / emoji pack | supergroup with enough members / boosts | yes | yes | absent | `setSupergroupStickerSet`, `setSupergroupCustomEmojiStickerSet` | M |
| 3.83 | Delete Channel / Delete and Leave Group | owner | yes, red | yes | present | `deleteChat` | — |
| 3.84 | Bot owner screen (Edit Intro, Commands, Settings, public links, balance) | a bot I own | yes | yes | absent | bot info methods | L |

---

## 4. Chat list

Android: `ui/DialogsActivity.java`. Long press on a row enters **selection mode** (`createActionMode()` ~6680, visibility in `updateCounters()` ~9930–10160). Press-and-hold on the **avatar** opens a preview with a small menu (`showChatPreview()` ~8540–8830). Swipe performs one user-configurable action (`messenger/SharedConfig.getChatSwipeAction`, values in `ui/Components/SwipeGestureSettingsView.java`).
iOS: `submodules/ChatListUI/Sources/ChatContextMenus.swift` (`chatContextMenuItems`) for long press; `submodules/ChatListUI/Sources/Node/ChatListItem.swift` (`revealOptions`, `leftRevealOptions`) for swipes.
Ours: `sidebar/row_menu.blp` + `sidebar/row/menu_actions.rs` (`prepare_menu`) for the menu; `sidebar/row/swipe.rs` (`actions_for`) for swipes. There is no multi-select of chats.

### 4.1 Row long-press

| # | Item | Shown when | Order & grouping | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 4.1 | Multi-select of chats | long press, then tap more rows | action bar with a counter | yes | "Edit" mode of the list | **absent** (pending: selection mode of the chat list) | — | L |
| 4.2 | Pin to top / Unpin from top | every selected chat can be pinned or unpinned (not a promo chat) | icon; inside ⋮ ("Pin"/"Unpin") when folder tabs are visible | yes (`pinItem` / `pin2Item`) | "Pin" / "Unpin" | **matches** ("Pin" / "Unpin") | `toggleChatIsPinned` | — |
| 4.3 | Mute / Unmute | any | icon; mutes / unmutes all selected | yes (`muteItem`) | "Mute" / "Unmute" | **matches** as the single-chat case: "Mute" opens the periods, "Unmute" for a muted chat; hidden for Saved Messages | `setChatNotificationSettings` | S |
| 4.4 | Archive / Unarchive | not Saved Messages, not the 777000 service chat, not a promo chat | icon when folder tabs are visible, otherwise in ⋮ | yes (`archiveItem` / `archive2Item`) | yes | **matches**: also from a folder; not for Saved Messages and the service chat | `addChatToList` | — |
| 4.5 | Delete | every selected chat is deletable; label does not change with the chat type (the dialog explains leave / delete) | icon, red in the preview menu | yes (`deleteItem`) | "Delete", red | **matches**: one "Delete"; the question asked is "Delete Chat?", "Leave Group?" or "Leave Channel?" | `deleteChatHistory`, `leaveChat`, `deleteChat` | S |
| 4.6 | Add to folder | folders exist and the chat is not in the current one | ⋮ (preview menu: a folder sub-list) | yes (`addToFolderItem`) | "Add to Folder" ▸ | **matches** | `addChatToList`, `editChatFolder` | — |
| 4.7 | Remove from folder | a non-default folder tab is open | ⋮ | yes | yes | **matches** | `editChatFolder` | — |
| 4.8 | Mark as read / Mark as unread | "read" if any selected chat is unread; otherwise "unread", unless a forum is among the selection (`forumCount == 0`) | ⋮ | yes (`readItem`) | yes | **matches** | `toggleChatIsMarkedAsUnread`, `viewMessages` | — |
| 4.9 | Clear history / Delete from cache | all selected are of one kind: private, basic group, **private** supergroup → "Clear history"; channel or **public** supergroup → "Delete from cache" | ⋮ | yes (`clearItem`) | — (in the profile) | **matches** for "Clear History" (not for channels and public supergroups); "Delete from cache" pending | `deleteChatHistory` | S |
| 4.10 | Block user | every selected chat is a user, not me, not a service or support account | ⋮, last | yes (`blockItem`) | — | **matches**: not for support and service accounts | `setMessageSenderBlockList` | — |
| 4.11 | Add to Contacts | iOS only: a non-contact user | first | — | yes | absent (not a target) | `addContact` | — |
| 4.12 | Join Channel / Join Group | iOS only: search results | — | — | yes | absent | `joinChat` | — |
| 4.o1 | *(ours only)* Open in Separate Window | always | own section | — | — | extra (desktop) | — | — |
| 4.o2 | *(ours only)* View Stories | the chat has active stories | — | — (avatar tap) | — | extra | — | — |
| 4.o3 | *(ours only)* Call, Video Call, Start Secret Chat | callable user | own section | — | — | extra | `createCall`, `createNewSecretChat` | — |

Android preview-menu order (press-and-hold on the avatar): [folder list], Add to folder, Mark as read / unread, Pin / Unpin, Mute / Unmute, Delete (red).
iOS order: Add to Folder ▸ / Remove from Folder, separator, Mark as Read / Unread, Archive / Unarchive, Pin / Unpin, Mute / Unmute, Delete (red).
Ours: Archive / Unarchive, Pin / Unpin, Mark as Unread / Read | Mute ▸, Unmute | Add to Folder ▸, Remove from Folder | Open in Separate Window, View Stories | Call, Video Call, Start Secret Chat | Block / Unblock, Clear History, Delete Chat, Leave Group, Leave Channel.

### 4.2 Swipe

| # | Item | Rule | Android | iOS | Ours | Effort |
|---|---|---|---|---|---|---|
| 4.20 | Swipe on a chat row | Android: **one** action for a left swipe, chosen in Settings → Chat Settings → "Chat list swipe gesture": Pin, Read, Archive, Mute, Delete, Change Folder. Default: Change Folder when folders exist, otherwise Archive (`SharedConfig.getChatSwipeAction`). No right-swipe actions | one configurable action | left edge: Read / Unread, Pin / Unpin; right edge: Mute / Unmute, Delete, Archive / Unarchive | differs from Android, **equals iOS**: left Read / Unread + Pin / Unpin; right Mute / Unmute, Delete (or Leave), Archive / Unarchive. No setting | M (add the setting) |
| 4.21 | Swipe on the Archive row | Android: pull-down reveals / hides the archive; iOS: Hide / Pin | pull to hide | "Hide" / "Pin" | not determined | S |

### 4.3 Archive row and folder tabs

| # | Item | Shown when | Order | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 4.30 | Mark all as read (archive) | archive has unread chats | 1 | yes (long press on "Archived Chats", ~8436) | "Mark All as Read" | **absent** (no menu on the archive entry was found) | `readChatList` | S |
| 4.31 | Hide above the list / Pin in the list | always | 2 | yes | yes | absent | — (local setting) | S |
| 4.32 | Reorder | more than one folder | 1 | yes (`FilterReorder`, ~3731) | "Reorder Tabs" | absent in the tab menu | `reorderChatFolders` | S |
| 4.33 | Edit folder / Edit folders (on "All Chats") | always | 2 | yes | "Edit Folder" / "Edit Folders" | present ("Edit Folder") | `editChatFolder` | — |
| 4.34 | Mute All / Unmute All | folder with chats | 3 | yes | — | absent | `setChatNotificationSettings` per chat | S |
| 4.35 | Mark all as read | folder has unread chats | 4 | yes (`MarkAllAsRead`) | "Read All" | differs: always shown ("Mark All as Read") | `readChatList` | S |
| 4.36 | Show Unread / Show All Chats | unread-only filter available | 5 | yes | — | absent | — | S |
| 4.37 | Share | shareable folder (`hasShare`) | 6 | yes | "Share" | absent in the tab menu (`sidebar/chat_folder/invite_links.rs` exists inside the editor) | `createChatFolderInviteLink` | S |
| 4.38 | Add Chats | iOS only | — | — | yes | absent | `editChatFolder` | — |
| 4.39 | Delete | not the default tab | last, red | yes (`FilterDeleteItem`) | "Remove", red | present ("Remove", own section) | `deleteChatFolder` | — |

---

## 5. Composer

Android: `ui/Components/ChatAttachAlert.java` (button order in the adapter's `notifyDataSetChanged()` ~8607–8640); `ui/Components/ChatActivityEnterView.java` (send-button long press ~8020–8110; bot menu button ~17809); `ui/Components/EditTextCaption.java` (text-selection actions).
iOS: `submodules/TelegramUI/Sources/ChatControllerOpenAttachmentMenu.swift` (`availableButtons`), `ChatSendMessageActionUI`.
Ours: `content/chat_action_bar.blp` (`attach_menu`, `send_options_menu`, `link_preview_menu`), `content/chat_action_bar/sending.rs`, `bot_keyboard.rs`.

| # | Item | Shown when | Order & grouping | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 5.1 | Gallery | media allowed | 1 | yes (`ChatGallery`) | "Gallery" | **matches** | `sendMessage`, `sendMessageAlbum` | — |
| 5.2 | File | — | 2 | yes (`ChatDocument`) | "File" | **matches** | `inputMessageDocument` | — |
| 5.3 | Money *(new)* | wallet enabled, private user | 3 | yes | yes | absent | — | L |
| 5.4 | Location | plain text allowed (`plainTextEnabled`) | 4 | yes | yes (4th) | **matches**: 3rd, before Poll | `inputMessageLocation`, `inputMessageVenue` | S |
| 5.5 | Poll | `pollsEnabled`: groups and channels with the right, bots; not private chats with users | 5 | yes | yes | **matches**: hidden in private chats with people; entries the chat forbids are hidden, not greyed | `inputMessagePoll` | S |
| 5.6 | Contact | plain text allowed | 6 | yes (`AttachContact`) | yes | **matches** | `inputMessageContact` | — |
| 5.7 | Music | — | 7 | yes (`AttachMusic`) | "Audio" | absent (File covers it) | `inputMessageAudio` | S |
| 5.8 | Checklist | `todoEnabled` (Premium) | 8 | yes (`Todo`) | yes | **matches** in place; Premium condition not checked | `inputMessageChecklist` | — |
| 5.9 | Replies (quick replies) | private chat with a user, not paid, shortcuts exist | 9 | yes (`AttachQuickReplies`) | "Reply" | absent | `sendQuickReplyShortcutMessages` | M |
| 5.10 | Attach-menu bots | bots with `show_in_attach_menu` that fit the chat type; not secret, not scheduled | after the fixed buttons | yes | yes | absent ("Mini apps are not supported yet", `bot_keyboard.rs`) | `getAttachmentMenuBot`, `openWebApp` | L |
| 5.11 | Restricted media kinds | group permissions switch off individual buttons (`photosEnabled`, `videosEnabled`, `plainTextEnabled`, `pollsEnabled`) | — | yes | yes | **matches**: hidden per permission | `chat.permissions` | S |
| 5.20 | Rewrite with AI *(new)* | AI editor available | 1, gap after | yes | — | absent | — | — |
| 5.21 | Schedule message / **Set a reminder** (Saved Messages) | `ChatActivity.canScheduleMessage()` (not secret) | 2 | yes | yes | **matches**: first; "Set a Reminder" in Saved Messages | `messageSchedulingStateSendAtDate` | S |
| 5.22 | Send When Online | private chat with a user (not me) whose status is not hidden / recently / online / empty, not a bot | 3 | yes (~8056, ~8113) | yes | **matches**: only for a person who is offline with a known last-seen time | `messageSchedulingStateSendWhenOnline` | S |
| 5.23 | Send with Offer *(new)* | monoforum | 4 | yes | yes | absent | — | L |
| 5.24 | Send without sound | not Saved Messages, not while slow mode is counting | last | yes | first | **matches**: last; not in Saved Messages | `messageSendOptions.disable_notification` | S |
| 5.25 | Message effect picker | private chats | above the send menu | yes (`MessageSendPreview`) | yes | absent | `messageSendOptions.effect_id` | M |
| 5.30 | Bot menu button ("Menu" or the web-app title) | bot with commands or a menu web app | left of the field | yes (`BotsMenuTitle`) | yes | present for commands; web-app menu button answers "Mini apps are not supported yet" | `getMenuButton`, `openWebApp` | L |
| 5.31 | Bot keyboard toggle | reply keyboard present | right of the field | yes | yes | present ("Bot Keyboard") | — | — |
| 5.32 | Send as… | supergroup / channel with several identities | left of the field | yes | yes | present ("Send Message As…") | `getChatAvailableMessageSenders` | — |
| 5.33 | Scheduled messages button | chat has scheduled messages, field empty | right of the field | yes | yes | present | `getChatScheduledMessages` | — |
| 5.40 | Text selection: Bold, Italic, Mono, Strikethrough, Underline, Spoiler, Create Link, Regular (also Quote, Code *(inferred)*) | text selected in the field | system selection toolbar | yes (`EditTextCaption`) | yes ("Format" ▸) | **matches** in order: Bold, Italic, Monospace, Strikethrough, Underline, Spoiler, Quote, Add Link…, Clear Formatting (in the text view's context menu under "Formatting") | `formattedText` entities | M |
| 5.41 | Link preview options: Show Above Text, Automatic / Small / Large media, remove | a link preview is shown | on the preview bar | yes (via the reply/preview options sheet) *(inferred)* | yes | present (`link_preview_menu`) | `linkPreviewOptions` | — |
| 5.50 | Bottom bar instead of the field: Join, Mute / Unmute (channel subscriber), Unblock, Delete Chat (left / deleted), Start (bot), "This topic is closed", Discuss | by membership / role | replaces the field | yes | yes | **matches**: also "Start" for a bot nothing was written to and "Restart bot" for a stopped one | `joinChat`, `sendBotStartMessage` | S |

---

## 6. Forum topics

Android: `ui/TopicsFragment.java` — header ⋮ (~836–841, visibility ~2143 and ~2616–2619), row menu on avatar press (~1975–2055), selection mode (~2384–2396, visibility ~2277–2340). Rights helpers in `messenger/ChatObject.java`: `canManageTopics` = admin right "manage topics"; `canManageTopic` = that right **or** the topic is mine; `canDeleteTopic` = right to delete messages, or my own topic with almost no messages; the General topic (id 1) can never be deleted.
iOS: `ChatContextMenus.swift` (~630–1000) and `ChatListItem.swift` (`forumThreadRevealOptions`, `forumGeneralRevealOptions`).
Ours: `sidebar/topic_row_menu.blp` + `sidebar/topic_row.rs` (~274–288), list menu in `sidebar/mod.blp` ("New Topic", "View as Messages"), rights in `forum/mod.rs::can_manage_topic` (owner, admin(`can_manage_topics`), or my topic).

| # | Item | Shown when | Order & grouping | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|---|
| 6.1 | View as messages | always | list ⋮ 1 | yes (`toggle_id`) | yes | present | `toggleChatViewAsTopics` | — |
| 6.2 | Add Member | `ChatObject.canAddUsers` | list ⋮ 2 | yes | — | absent in this menu (chat info has "Add Members") | `addChatMember` | S |
| 6.3 | Boost Group | boost supported and (Premium, boosted or admin) | list ⋮ 3 | yes | — | absent | `boostChat` | S |
| 6.4 | Create topic | I may create topics (`canShowCreateTopic`) | list ⋮ 4 (also the floating button) | yes | yes | present ("New Topic"); permission check not determined | `createForumTopic` | — |
| 6.5 | Report | not owner, not admin | list ⋮ 5 | yes | — | absent | `reportChat` | S |
| 6.6 | Leave Group | member, not owner | list ⋮ 6 | yes | — | absent in this menu | `leaveChat` | S |
| 6.7 | Pin / Unpin | `ChatObject.canManageTopics(chat)` — the **admin right**, not topic authorship; selection mode: exactly one topic | row menu 1 | yes | yes (`canManageTopics`) | **matches**: `can_manage_topics` only | `toggleForumTopicIsPinned` | S |
| 6.8 | Mute / Unmute | always | row menu 2 | yes | yes, with the mute sub-menu | **matches** | `setForumTopicNotificationSettings` | S |
| 6.9 | Close topic / Reopen topic | `canManageTopic` (right or own topic) | row menu 3 | yes (`CloseTopic` / `RestartTopic`) | "Close" / "Reopen" | **matches**: `can_manage_topics` or the topic's author | `toggleForumTopicIsClosed` | — |
| 6.10 | Delete topic | `canDeleteTopic`; never for General | row menu last, red | yes | yes, red | **matches**: `can_delete_messages` or the topic's author; never General | `deleteForumTopic` | S |
| 6.11 | Mark as read | topic has unread messages | selection ⋮ | yes (`readItem`) | yes | **matches** | `viewMessages` / `readAllForumTopicMentions` | S |
| 6.12 | Hide / Show (General topic) | General topic, **`canManageTopic`**, single selection | selection bar | yes (`hideItem` / `showItem`) | swipe "Hide" / "Pin" when `canHide` | **matches** for hiding (`can_manage_topics` or author); "Show General Topic" exists but a hidden General is not listed, so it cannot be reached | `toggleGeneralForumTopicIsHidden` | S |
| 6.13 | Edit topic | iOS: owner, admin with the right, or my topic; Android: pencil in the topic profile, same right | — | profile pencil | "Edit" | **matches** | `editForumTopic` | — |
| 6.14 | Reorder (pinned topics) | iOS, pinned topics | — | drag in the list *(inferred)* | yes | absent | `setPinnedForumTopics` | M |
| 6.15 | Select (multi-select of topics) | Android: long press; iOS: "Select" | — | yes | yes | absent | — | M |
| 6.16 | Topic swipe | iOS: Mute / Unmute, Delete, Close / Start | — | not determined | yes | not determined (`sidebar/topic_row.rs` swipe was not read) | — | S |

Inside an open topic the Android header ⋮ adds "All Topics" (1.24) and "Close topic" (1.25).

---

## 7. Stories and avatar menus (brief)

Android: `ui/Stories/PeerStoriesView.java` (viewer ⋮), `ui/DialogsActivity.java::onUserLongPressed` (story ring long press). Ours: `stories/viewer.rs` (~1108–1140), `stories/strip.rs` (~650–685).

| # | Item | Shown when | Android | iOS | Ours | TDLib | Effort |
|---|---|---|---|---|---|---|---|
| 7.1 | Viewer, my story: Who can see | I may change privacy | yes | yes | present | `setStoryPrivacySettings` | — |
| 7.2 | Edit Story / Edit Cover | editable | yes | yes | differs: "Edit Caption" only | `editStory`, `editStoryCover` | M |
| 7.3 | Save to Profile / Archive Story (channels: Save to Posts / Remove from Posts) | mine | yes | yes | present (toggle "posted to chat page") | `toggleStoryIsPostedToChatPage` | — |
| 7.4 | Save to gallery | allowed | yes | yes | not found in the viewer menu | `downloadFile` | S |
| 7.5 | Copy Link / Share | public story, forwardable | yes | yes | differs: "Share…" only, no Copy Link | — (link built from the public username and the story id) *(inferred)* | S |
| 7.6 | View Statistics | channel story with stats | yes | yes | absent | `getStoryStatistics` | M |
| 7.7 | Delete | deletable | yes, red | yes | present ("Delete Story") | `deleteStory` | — |
| 7.8 | Viewer, other's story: Mute / notify about stories, Hide Stories / Unhide Stories, Hide My View (stealth), Translate, Report | per item | yes | yes | differs: "Open Chat" only in the viewer; hide / unhide and stealth are in the strip menu; Report and Translate absent | `setChatActiveStoriesList`, `activateStoryStealthMode`, `reportStory` | M |
| 7.9 | Story ring long press: Send Message, Open Profile / Open Channel / Open Group, mute story notifications, Hide Stories / Unhide, View Anonymously | others' rings | yes | yes | differs: Open Chat, Hide Stories / Unhide Stories; no notification toggle, no "View Anonymously" on the ring ("Stealth Mode" is on my own ring) | as 7.8 | S |
| 7.10 | My ring: Add Story, Archived Stories, Saved Stories | mine | yes | yes | differs: "Post a Story", "My Stories", "Stealth Mode", "Hidden Stories" | `canPostStory` | S |
| 7.11 | Viewers list of my story | mine | yes | yes | not determined | `getStoryInteractions` `(?)` | — |

---

## Prioritised gaps

### A. Missing items (most user-visible first)

1. **Mute ▸ in the chat header ⋮** (1.2, 1.2a–e) — the first item of every Android chat menu, with sound toggle, "Mute for…", Customize. S–M.
2. **Clear history / Delete Chat / Report / Add to contacts in the chat header ⋮** (1.15, 1.22, 1.9, 1.10) — they exist elsewhere in ours, but not where both official clients put them (Android header; iOS profile More). S each.
3. **Bot header items: Settings, Help, Report, Delete and Block; bottom bar Start / Restart** (1.18–1.21, 5.50). S.
4. **Statistics** for channels and supergroups (3.37, 3.81) — also a channel-owner complaint target. L.
5. **Discussion / Linked Channel** screen and the "Discuss" / "View discussion" entries (3.64, 3.12, 3.42). M.
6. **Profile action buttons per kind**: Call, Video, Gift, Share, Stop, Join, Report, Leave, Voice Chat / Live Stream, Discuss, Add Story (3.3–3.13). Ours shows the same four buttons for every chat. M.
7. **Auto-Delete ▸ in the profile menu, including private chats** (3.20). S.
8. **Multi-select in the chat list** (4.1) with the Pin / Mute / Archive / Delete bar. L.
9. **Message menu: View N Replies / View Thread, View in Topic** (2.13, 2.15). S.
10. **Message states: Cancel sending** for a message still sending (2.50); trimmed menu for failed messages (2.51). S.
11. **Composer text formatting menu** (Bold … Spoiler, Create Link) (5.40). M.
12. **Set Wallpaper** per chat (1.13) and **Translate** whole chat (1.8). M.
13. **Reply to a channel post from a channel where I cannot write** (reply in another chat) (2.11). M.
14. **Archive entry menu**: Mark all as read, Hide above the list (4.30, 4.31); **folder tab**: Reorder, Mute All, Share, Show Unread (4.32, 4.34, 4.36, 4.37). S each.
15. **Topics**: Mark as read, topic multi-select, list ⋮ items Add Member / Boost Group / Report / Leave Group (6.11, 6.15, 6.2–6.6). S–M.
16. Message menu small items: edited-time row (2.5), poll "View Stats" (2.20), contact message Add Contact / Copy / Call (2.27, 2.28), call message Call Back / Rate Call (2.9, 2.10), Stop Sharing Location (2.31), Save for notifications (2.41), protected-content hint (2.43), checklist Edit / Add Tasks (2.23), fact check (2.37).
17. Multi-select toolbar: Reply, Edit, Save, Add to Favorites, Tag (2.60–2.63, 2.68).
18. Management screens absent: Location, Appearance, Auto-Translate, Group Stickers, Transfer ownership, Direct Messages, Affiliate Programs, bot owner screen (3.61, 3.66, 3.67, 3.82, 3.76, 3.65, 3.79, 3.84).
19. Profile ⋮: Share contact, Disable / Enable Sharing, Privacy Policy (bot), Archived Stories, Share (bot / channel) (3.24, 3.34, 3.25, 3.38, 3.22, 3.41).
20. Composer: quick replies, attach-menu bots / mini apps, message effects, Music (5.9, 5.10, 5.25, 5.7).

### B. Wrong condition, label or order (most user-visible first)

1. **Forward is always offered** — also for protected content, secret chats, calls, live locations (2.29, 2.55, 2.57). Use `messageProperties.can_be_forwarded`.
2. **Pin / Unpin rights** (2.30): members with the default "pin messages" permission and both sides of a private chat cannot pin in ours; every basic-group member can. Use `messageProperties.can_be_pinned`.
3. **Message menu order** (2.11–2.40): Android is Reply, Copy, [thread], Copy Link, [media], Forward, Pin, Translate, Edit, Report, Delete. Ours is Reply, Forward, Select, Copy Text, Select Text, Copy Link, Pin, Edit, …, Translate, …, Report, Delete. "Select" belongs at the end after a separator (iOS) or nowhere (Android).
4. **Delete** is two items ("Delete for Everyone", "Delete for Me") instead of one "Delete" with the choice in the dialog (2.39).
5. **Leave in the chat header** (1.16, 1.17): shown to the owner of a supergroup / channel (Android hides it); label "Leave Chat" instead of "Leave Group" / "Leave channel" / "Delete and leave group".
6. **Boosts** (1.7): shown for every channel unconditionally and never for supergroups; label should be "Boost Channel" / "Boost Group".
7. **Chat header contents** (1.o1–1.o6): Start Video Chat, Scheduled Messages, Encryption Key are in the ⋮ on ours; Android has them in the profile ⋮, the composer and the profile page.
8. **Call / Video Call** (1.4, 1.5, 3.3, 3.4): enabled by user type only; should follow `can_be_called` / `supports_video_calls`, and Video must be separate from Call.
9. **Clear History in the chat list** (4.9): offered for public supergroups; Android offers "Delete from cache" there and for channels.
10. **Chat list Delete labels** (4.5): three labels versus one "Delete".
11. **Chat list Mute** (4.3): sub-menu with 1 h / 8 h / 2 d / Forever; Android row action is a plain toggle and the timed choices live in the chat header sub-menu (1.2) with a different set.
12. **Swipe** (4.20): ours follows iOS (two actions per side); Android is one configurable action, default Archive / Change Folder.
13. **Topic rights** (6.7, 6.10, 6.12): Pin offered to the topic author without the admin right; Delete does not check the delete-messages right and does not exclude General; "Hide General Topic" is offered to every member although it needs the manage right.
14. **Profile "Message" button** shown for channels (3.1); **Edit** hidden from channel admins without `can_change_info` (3.35); **Leave** shown to people who already left (3.43).
15. **Send options** (5.21–5.24): order is reversed against Android (Schedule, Send When Online, Send without sound); "Send When Online" ignores the partner's last-seen state; no "Set a reminder" in Saved Messages.
16. **Attach menu order** (5.4–5.8): Android is Gallery, File, Location, Poll, Contact, Music, Checklist; ours is Photo or Video, File, Poll, Location, Contact, Checklist.
17. **Reactions / Seen rows** (2.2, 2.3): they are ordinary rows in the middle of the menu; both official clients put them first. "Reactions" is also offered in private chats.
18. **Translate** per message (2.32): no language check, so it is offered for text already in the user's language.
19. **Saved Messages** (1.1): "View Saved Topics" should be "View as Chats", first, and only when topics exist.
20. **Join Requests** (3.74) hidden inside Invite Links; Android shows "Member Requests" in the edit screen when requests are pending. **Slow Mode** (3.72) is on our Edit page, in Permissions on Android *(inferred)*.

## Not determined in this pass

- Whether iOS has any chat-level menu outside the profile (title long-press, etc.); stated as *(inferred)* above.
- Android `ChatUsersActivity` / `ChatRightsEditActivity` row-by-row contents (member long-press menu: Promote, Restrict, Remove; rights list; slow mode place). Our `profile/members.rs` offers Open Profile, Promote to Admin / Edit Admin Rights, Restrict / Edit Restrictions, Remove from Group / Ban and Remove, Unban — not compared item by item.
- Android pin dialog options ("Pin for me and …", "Notify all members") and delete dialog options versus ours.
- Which rows our menu shows for service messages, in the pinned-messages list, and in scheduled mode.
- Reactions strip in Saved Messages (tags) and paid (star) reactions in ours.
- Our attach menu under restricted group permissions; Premium gating of Checklist; whether Poll is hidden in private chats.
- Our avatar / profile photo viewer menu (`profile/photo_gallery.rs`) versus Android's "Set as main / Save to gallery / Delete".
- Android topic-row swipe and pinned-topic reordering; our topic-row swipe.
- iOS attach button order beyond the list in `availableButtons`, and iOS message-effect / send sheet order.
- Story viewers list and story reactions menus.
- The TDLib name marked `(?)` (`getStoryInteractions`).
