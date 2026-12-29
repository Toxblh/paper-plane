# Visual regression and acceptance tour, demo mode

Tour of 2026-12-29 over the Devel build in demo mode (`PAPER_PLANE_DEMO=1
PAPER_PLANE_ALWAYS_ACTIVE=1`), driven with `build-aux/dev-drive.sh`. Nothing
in the UI code was changed; the fixtures (`src/demo/`), the bridge
(`src/automation.rs`) and the driver were extended, see
`docs/dev-automation.md`.

| Set | Folder under `docs/screens/` | Files |
| --- | --- | --- |
| Desktop 900×600 | `demo/` | 163 |
| Desktop, dark (`ADW_DEBUG_COLOR_SCHEME=prefer-dark`) | `demo-dark/` | 21 |
| Desktop, high contrast (`ADW_DEBUG_HIGH_CONTRAST=1`) | `demo-hc/` | 3 |
| Phone 360×673, every screen | `mobile/360x673/` | 176 |
| Phone with the keyboard up, 360×400 | `mobile/360x400/` | 50 |
| Phone 432×889, main screens | `mobile/432x889/` | 29 |
| Phone 360×673, dark | `mobile/360x673-dark/` | 20 |
| Phone 360×673, high contrast | `mobile/360x673-hc/` | 3 |

Every image was looked at (as contact sheets). `measure` ran after every
phone-size screenshot, and the app log was cut per screenshot. Phone sizes
are emulated on macOS (96 dpi text, no window buttons); there was no touch
input, no on-screen keyboard and no compositor. File names beginning with
`i0` are from the interaction checks. Shots taken after 16:30 local time are
dark where the scheme was not forced: the app followed the system switching
to dark.

Two things in the pictures are not defects: the diagonal stripes and dots in
header bars are the seasonal decoration (24 December to 5 January,
`src/ui/components/snow.rs`), and GIFs and videos are blank because GTK has no
media backend on this Mac (see N18).

## (a) Audit defects 1–24 (`docs/MOBILE-AUDIT.md`)

Counts: **16 fixed (one of them unchanged by design), 4 partly fixed, 2 not
fixed, 1 regressed, 1 could not be judged.**

| # | Verdict | Evidence |
| --- | --- | --- |
| 1 Chat opened from Contacts stays on the list | **fixed** | Tap on a contact at 360 px shows the content page with that chat. `mobile/360x673/87-contact-tap-opens-chat.png` |
| 2 Send Files 448 px wide, no way out | **fixed** | `PaplSendMediaDialog` is a 360 px sheet with a close button, the options wrap. `mobile/360x673/85-send-media-window.png`, `85b-send-media-album10.png` |
| 3 Secondary windows with no exit | **fixed** | Forward and Contacts are dialogs with a close button. `mobile/360x673/86-forward-window.png`, `26-contacts.png`. Map window not opened. |
| 4 Message menu sheet 384 px wide | **fixed** | Sheet is 360 wide, the chevron is inside; reactions are 39×44. `mobile/360x673/129-message-menu-sheet.png` |
| 5 Story viewer header 377 px | **fixed** | Nothing past the edge; the time label ellipsizes ("12 hour…"). Buttons stay 34×34. `mobile/360x673/75-story-viewer.png` |
| 6 Folder editor 373×552, unreadable header | **fixed at 673** | 360×673 sheet, Cancel / title / Save, switcher bar at the bottom. `mobile/360x673/65-prefs-folder-edit.png`. Not re-checked at 400 high (the tour was stuck behind the Change Number dialog, see N9). Log still has "PaplSidebarChatFolderEditWindow does not have a minimum size". |
| 7 Two-pane layout clipped between 561 and 659 px | **fixed** | Breakpoint is `max-width: 680px` (`src/ui/session/mod.blp:86`); no overflow at 560, 600, 640, 660, 700 px wide. |
| 8 Chat search leaves 60 px of chat at 400 high | **partly** | About 150 px of chat are left and the pinned bar is gone, but the entry is now about 60 px wide and shows two letters of the query, and the split view asks for 363–377 px (N4). `mobile/360x400/19-chat-search.png`, `mobile/360x673/19-chat-search.png` |
| 9 Menus only a right click opens | **partly** | Long press exists on the topic row (replayed: menu opens, `mobile/360x673/119-forum-topic-menu-popover.png`), the story cell (`stories/strip.rs:384`) and the account row (`session/row.rs:100`). The folder bar background (`sidebar/chat_folder/bar.blp`) still has none. |
| 10 Stories strip hidden in compact | **fixed** | `mobile/360x673/01-main-window.png` |
| 11 Touch targets under 44 px | **partly** | Composer buttons are no longer reported; header buttons are 44×34, menu reactions 39×44. Still 34×34: scheduled list Send Now / Reschedule / Delete (`21-scheduled.png`), join requests Decline / Approve (`40b-group-join-requests.png`), the new jump buttons, story viewer and media viewer buttons; tabs are 34 high (calls, pickers, search filters). |
| 12 Shared media grid 366 px wide | **regressed** | No overflow any more, but the cells are now about 25 px: four thumbnails in a 100 px strip, at 360 and at 432. `mobile/360x673/33-shared-media.png`, `mobile/432x889/33-shared-media.png`. `src/ui/session/profile/media_cell.rs:156` (`measure`), grid at `profile/shared_media.rs:366-370`. |
| 13 Tab strips scroll sideways with no hint | **not fixed** | Global search 511 px in 355 (427 at 432), shared media 424 in 360. `mobile/360x673/23-global-search.png`, `33-shared-media.png` |
| 14 Two back arrows in the comment thread | **fixed** | `mobile/360x673/20-comment-thread.png` |
| 15 Pinned bar spends 130 px on buttons | **not judged** | The pinned bar never appears in this build (N1). |
| 16 "Keep Media" value cut | **fixed** | "Forever" in full. `mobile/360x673/59-prefs-storage.png` |
| 17 Group description is one line | **fixed** | `mobile/360x673/43-group-edit.png` |
| 18 Sticker picker 3 columns | **fixed** | 4 columns fill the width. `mobile/360x673/82-picker-stickers.png` |
| 19 Picker leaves a 72 px strip at 432 | **fixed** | `mobile/432x889/77-picker-emoji.png` |
| 20 Hover-only message actions | **unchanged, by design** | Both are in the long-press menu. Counted as fixed. |
| 21 Desktop wording | **partly** | "Notifications" and "locks this app on this device" are fixed; "Send with Ctrl+Enter" stays (now with "On a hardware keyboard…"). `mobile/360x673/51-prefs-notifications.png`, `57-prefs-passcode.png`, `62-prefs-appearance.png` |
| 22 Long message menu at 400 shows 6 of 9 items, no hint | **not fixed** | `mobile/360x400/22-message-menu.png` |
| 23 Bot-menu button on the pinned list and thread | **fixed** | `mobile/360x673/18-pinned-list.png`, `20-comment-thread.png` |
| 24 Search close icon broken | **fixed** | `mobile/360x673/19-chat-search.png` |

## (b) New defects

Severity: **B** blocker, **M** major, **m** minor. Counts: **0 B, 9 M, 17 m.**

### Major

**N1. The pinned-message bar never appears.** The group has one pinned
message (the pinned list opens and shows it, `mobile/360x673/18-pinned-list.png`;
the demo answers `searchChatMessages` with `searchMessagesFilterPinned` with
one message, test `the_group_has_one_pinned_message_for_the_bar`), and pinning
one more by the menu marks it with a pin, but there is no bar under the header
at any size. `demo/04-chat-group.png`, `mobile/360x673/i07-pinned-bar.png`.
Where: `src/ui/session/content/chat_history.rs:3566` (`fetch_pinned_message`),
`:3615` (`update_pinned_bar`), reset at `:1102`. Not debugged further: check
whether the reply is dropped by `is_current_chat(generation, …)` (the
generation moves more than once while a chat opens) or the bar is hidden again
by `:3465`.

**N2. Older history stops loading at the top of a long chat.** In the
2000-message chat, after a message is sent while scrolled up (the window
reloads to the newest 33 items), scrolling to the top loads one page (53 items,
"#1953") and then nothing: 90 further scroll requests at `value = 0` load
nothing, with `is_loading_messages: false`. Scrolling 300 px down and up again
loads the next page. The same stall was seen once without sending (386 items,
"#1620", 140 requests). Loading is started only from the adjustment's
`value-changed` (`src/ui/session/content/chat_history.rs:627`); at `value = 0`
there is no further change. Fix: when a page of older messages has been added,
run the same edge check again (and once from an idle callback), so a view
resting at the top keeps loading. `mobile/360x673/i08-long-chat-top.png`.

**N3. Media viewer video controls are 474 px wide at 360.** The footer is
allocated −57..417: the elapsed time and the mute button are cut, the
fullscreen button is off-screen. `mobile/360x673/135-media-viewer-video.png`.
Where: `src/ui/session/content/media_viewer.blp:269` (`seek_scale`
`width-request: 260`) inside `video_controls` (`:234`). Fix: drop the width
request (the scale already has `hexpand`), give the box `hexpand` with the
footer's margins, and move mute and fullscreen to the top row under 400 px.

**N4. The main window needs more than 360 px in three states.** libadwaita
warns "AdwNavigationSplitView exceeds AdwBreakpointBin width: requested N px,
360 px available": 363 at start-up, 372 while a connection state is shown,
363–377 with the chat search open. The content is clipped on the right by
that amount. `mobile/360x673/140-connection-waiting.png`, `19-chat-search.png`.
Where: sidebar header `src/ui/session/sidebar/mod.blp:137-157` (the connection
page of `header_title_stack`: spinner + label, the stack is not homogeneous),
chat search row `src/ui/session/content/chat_history.ui:171-200`. Fix:
`width-chars: 1`/`hexpand` on `connection_label` so that the title can shrink,
and let the search row's counter and arrows wrap or hide under 400 px.

**N5. On a phone a forum opens its combined chat first; the topic list is
only behind Back.** Tapping the forum row reveals the content page (all
topics mixed); the topics page of the sidebar is seen only after going back.
`mobile/360x673/117-forum-topics.png`, `117b-forum-topic-list.png`.
Where: `src/ui/session/sidebar/chat_list.rs:261` (`session.show_chat_content()`
for every chat). Fix: on the collapsed layout do not reveal the content for a
forum; show the topics page and reveal on a topic tap.

**N6. Payment form: the product photo is as large as the dialog and the
sheet is 369 px wide at 360.** `demo/123-payment-form.png`,
`mobile/360x673/123-payment-form.png` (title, price and Pay are below the
fold). Where: `src/ui/session/payments/form.rs:32` (`product_group`). Fix: a
thumbnail of at most 96 px beside the title, or `height-request` ≤ 160 with
`content-fit: cover`; `can-shrink` on the picture.

**N7. Connection state is reduced to "…" on the desktop.** With the 220 px
sidebar the title shows a spinner and three dots for Connecting, Updating and
Waiting for network; on the phone it reads "Connectin…", "Updating…",
"Waiting fo…". `demo/140-connection-connecting.png`,
`mobile/360x673/140-connection-waiting.png`. Where:
`src/ui/session/sidebar/mod.blp:152` (`connection_label`, `ellipsize: end`
between four header buttons). Fix: show the state in a banner row under the
header or hide the search and proxy buttons while it is shown.

**N8. A hidden window still wakes about 720 times a second.** In the first
30 s after start with the window hidden (`set_visible(false)`): 2.1 % CPU and
712–759 context switches/s, with or without snow, with or without a chat
open; the visible window without snow is at 0.2 % and 50/s. See (e). Not
attributed: `sample` shows every thread blocked. macOS only so far; repeat on
Linux before acting.

**N9. Poll results are greyed out.** With results shown, an option without
listable voters is `set_sensitive(false)`, so in anonymous polls and quizzes
the option text and percentages are light grey on white.
`mobile/360x673/07-chat-media-bottom.png`, `107-after-jump-reaction.png`.
Where: `src/ui/session/content/message_row/poll.rs:335`. Fix: keep the button
sensitive and only leave out the click handler (or `can-target: false`).

### Minor

| # | Defect | Shot | Where | Fix |
| --- | --- | --- | --- | --- |
| N10 | Jump-to-mention and jump-to-reaction buttons stay over the pinned-list page and cover message text in the chat ("the 1[♥]") | `mobile/360x673/18-pinned-list.png`, `04-chat-group.png` | `src/ui/session/content/chat_history/jump_buttons.rs:92-131` | hide the container while `pinned_view` is shown; add `margin-end` so that incoming bubbles end before the buttons at narrow widths |
| N11 | "Change Number" opens as a dialog over the preferences dialog (two sheets, two close buttons); Back does not leave it | `mobile/360x673/160-prefs-change-number.png` | `src/ui/session/settings/change_number.rs:226-277` | push it as a page of the preferences navigation view |
| N12 | Boosts opens as a second sheet over the profile; from a channel an empty header row stays above it | `mobile/360x673/42-group-boosts.png`, `79-channel-boosts.png` | `src/ui/session/premium/boosts.rs:100` | page in the profile's navigation view |
| N13 | The proxy dialog is titled "Preferences" | `mobile/360x673/171-proxies.png` | `src/ui/proxy_window.blp:4` (`Adw.PreferencesDialog` without `title`) | `title: _("Proxy");` on the dialog |
| N14 | Dialog titles cut at 360: "Schedule Mes…", "Send…" (location), "Close Friends · 2 c…" | `mobile/360x673/139-schedule-dialog.png`, `142-location-dialog.png`, `161-prefs-close-friends.png` | `content/compose/location_dialog.rs:40` (button "Send This Location"), `settings/close_friends.rs:120-135` | shorter button labels ("Send"), counter in the group title instead of the header |
| N15 | The "more reactions" chevron has no tooltip or accessible name | `mobile/360x673/129-message-menu-sheet.png` | `src/ui/session/content/message_menu_reactions.rs:188` | `tooltip-text` + accessible label |
| N16 | "Translate" uses a flag icon | same | `src/ui/session/content/message_menu.rs:294` | a language icon |
| N17 | "Rate transcription" thumbs overlap the message time; the Premium toast is cut ("Transcribing voice messages re…") | `mobile/360x673/110-voice-transcribed.png` | `src/ui/session/content/message_row/transcription.rs:180`, `:89` | put the rating row above the time row; shorter toast text |
| N18 | A GIF or video whose file is local shows an empty bubble when playback is not available, instead of its thumbnail | `mobile/360x673/112-chat-gifs.png`, `135-media-viewer-video.png` | `src/ui/session/content/message_row/video.rs`, `src/ui/components/gif_cell.rs` | keep the thumbnail until the media stream reports `prepared`; here GTK has no media module at all, so check on Linux whether a failed stream does the same |
| N19 | A voice note that already has a transcription shows it only after "Transcribe" is pressed | `mobile/360x673/108-chat-code-voice.png` vs `110-voice-transcribed.png` | `message_row/transcription.rs` | probably intended; if not, show the ready text collapsed |
| N20 | "Unread messages" and the date pill get an opaque dark box over a light custom background in the dark scheme | `mobile/360x673-dark/101-chat-unknown-action-bar.png` | divider style in `data/resources/style.css` | use the service-message pill style over custom backgrounds |
| N21 | A custom background fades to white (light) or black (dark) under the header and above the composer | `demo/121-chat-wallpaper.png`, `demo-dark/101-chat-unknown-action-bar.png` | `src/ui/session/content/background.rs` and the header/composer fade | fade to transparent, not to the window colour |
| N22 | Composer entry is about 160 px wide in a private chat with scheduled messages; a link wraps to four lines | `mobile/360x673/138-link-preview-typing.png` | `src/ui/session/content/chat_action_bar.blp` | move "Scheduled Messages" into the attach menu on the collapsed layout |
| N23 | Topic names ellipsize early in the topic list ("Trail mainte…") while the row has room | `mobile/360x673/117b-forum-topic-list.png` | `src/ui/session/sidebar/topic_row.rs` | let the name expand, time fixed |
| N24 | Story viewer starts 30–70 px below the top with a black strip above the progress bars | `mobile/432x889/75-story-viewer.png` | `src/ui/session/stories/viewer.rs:228` | `valign: fill` for the page on the collapsed layout |
| N25 | "Couldn't reload history to the newest message: The chat history is already loading messages" when sending while scrolled up (the message still appears) | log | `src/ui/session/content/chat_history.rs:3852` | wait for the running load instead of failing |
| N26 | Profile "Stories" says "No Stories" for a user with an active story | `mobile/360x673/150-profile-stories.png` | probably a fixture gap (`getChatPostedToChatPageStories`), not checked in the UI | — |

## (c) Log warnings

No panic and no `Demo mode: bad reply` in any run. Counts are over all tour
runs (about 470 screenshots).

| Count | Message | Screens | Source |
| --- | --- | --- | --- |
| 24 | `Gtk-WARNING: PaplAvatar … adjusted size horizontal min 15 natural 15 must not decrease below min 22 natural 22` | channel, sponsored message, comment thread (the "4 comments" avatars) | `src/ui/session/content/message_row/comments.rs:138` |
| 22 + 13 + 1 | `Gtk-WARNING: Trying to measure GtkLabel … for height of 0, but it needs at least 24` (19 on the desktop, 14 once) | every chat with a poll (group, quiz chat), poll and location dialogs, payment form | poll option rows, `message_row/poll.rs` |
| 11 | `Adwaita-WARNING: AdwNavigationSplitView … exceeds AdwBreakpointBin width: requested 363/372/377 px, 360 px available` | start-up at 360, connection states, chat search | N4 |
| 3 | `Adwaita-WARNING: AdwBottomSheet … exceeds AdwBreakpointBin width: requested 369 px` | payment form, attach menu at 360 | N6 |
| 7 | `Adwaita-WARNING: PaplSidebarChatFolderEditWindow … does not have a minimum size` | folder editor | `sidebar/chat_folder/edit_window.blp` |
| 3 | `Gdk-CRITICAL: gdk_surface_thaw_updates: assertion 'surface->update_freeze_count > 0' failed` | checklist dialog, all sizes | GDK macOS; check on Linux |
| 18 + 18 | `Adwaita-WARNING: The resource style-dark.css / style-hc.css is deprecated` | every start | `data/resources/` |
| 20 | `Gtk-WARNING: Use GtkSettings:gtk-interface-color-scheme instead` | every start | where `gtk-application-prefer-dark-theme` is set |
| 10 | `WARN … video_note: Failed to download a video note: 404 Not available in demo mode` | media chat | demo |
| 6 | `WARN paper_plane::sticker: slow sticker preview load … decode=420–470 ms` | sticker picker | first decode of the demo TGS files |
| 3 | `WARN content_picker: failed to save sticker set cache: No such file or directory` | sticker picker | cache directory is not created first |
| 5 | `ERROR demo: dropped a bad update after setPollAnswer: unknown constructor updatePoll` | poll vote | fixture bug, fixed during the tour (`updateMessageContent` now) |
| 1 | `WARN chat_history: Couldn't reload history to the newest message` | N25 | |

Not seen: template child mismatch, CSS parser errors, negative sizes.

## (d) Interaction checks (360×673, through the bridge)

| Check | Result |
| --- | --- |
| Type and send a text | pass; the bubble appears at the bottom |
| 5000 characters (4999 with spaces) | pass; split into 4094 + 904 |
| Reply (menu → Reply → send) | pass; `reply_to` set. `mobile/360x673/i02-reply-composer.png` |
| Edit | pass; text and `edit_date` change, "edited" shown. `i01-edit-composer.png` |
| Delete for me | pass after the confirmation. `i03-delete-confirm.png` |
| Double click sets the default reaction | pass (2 of 3 tries; the miss followed a send by 0.8 s) |
| Forward | pass; the message arrives in the picked chat (needed a fixture for `inputMessageForwarded`). `i04-forward-dialog.png` |
| Pin | the message is pinned (pin mark, `is_pinned`), no confirmation is asked in the group, but no pinned bar appears: N1. The menu of a message in a private chat has no "Pin" although the demo answers `can_be_pinned: true`; not investigated. |
| Open a chat from Contacts at 360 | pass, content page revealed |
| Back from every preferences sub-page (7 pages) by the header button | pass |
| Back and close in profile sub-pages | pass (used throughout the tour) |
| 2000-message chat: scroll up | pages load, the window stays at 300–400 items (trim works), no jump seen in the item under the top edge between requests; **stalls at the top in the cases of N2** |
| … "scroll to bottom" button | pass; returns to the newest message, window reloads |
| … send while scrolled up | the message is sent and the view goes to the bottom; log warning N25; afterwards N2 |
| Switch folders | pass (Hiking: 4 chats, People: 7) |
| Global search "ridge", open a result | pass |
| Long press: message (sheet), chat row (popover), topic row (popover) | pass |
| Poll vote, "Show who voted" | pass. `mobile/360x673/105-poll-voters.png` |
| Close the window | the process exits: demo mode turns "Run in Background" off (`src/application.rs:545`), so the background mode cannot be checked here |
| Emoji and mention suggestion strips | not shown after `type ":smi"` / `"@da"`; the bridge sets the buffer text without key events, so this says nothing about the feature |

Bridge notes: a long press beside a short bubble opens nothing, so the replay
now presses the middle of the bubble. A message sent with `dev-drive.sh send`
into the group got no menu once; one sent through the composer did.

## (e) Performance sanity (macOS only)

Machine: Apple M5 Pro, 15 cores, macOS 27.0.1, on AC power, Devel build
(`opt-level=1`, debug assertions), demo mode. These numbers say nothing about
a phone.

Method. CPU and context switches: `top -l 2 -s 30 -pid PID -stats pid,cpu,csw`;
CPU is the second sample (the mean over the 30 s), context switches are the
difference of the two `csw` values divided by 30. Each line is a fresh start,
chat opened, 1.5 s wait, then the 30 s. RSS: `ps -o rss=`. Frames:
`dev-drive.sh bench` (intervals between `after-paint` of the window's frame
clock). Start-up: `startup.txt` (in-process clock from the bridge set-up).

| State (first 30 s after start, 900×600) | CPU | Context switches/s | RSS |
| --- | --- | --- | --- |
| Text chat, snow on (the default until 5 January) | 7.4–7.5 % | 512–526 | 263 MB |
| Text chat, `PAPER_PLANE_SNOW=0` | 0.2 % | 49–51 | 288 MB |
| GIF chat, snow on | 12.4–12.6 % | 1028–1038 | 350 MB |
| GIF chat, `PAPER_PLANE_SNOW=0` | 5.4 % | 924 | 365 MB |
| Window hidden, text chat, snow on | 2.1 % | 712–720 | 288 MB |
| Window hidden, text chat, `PAPER_PLANE_SNOW=0` | 2.1 % | 717 | 288 MB |
| Window hidden, no chat | 2.2 % | 759 | 231 MB |

Some time after start (13 s in one run, more than 30 s in another) macOS
drops the frame clock of this window to about 5 Hz, because the window is not
on an active display. In that state: no chat 2.2 % and 108/s, text chat 2.7 %
and 117/s, GIF chat 2.9 % and 145/s, hidden 0.2 % and 45/s. The GIFs did not
play in any run (no GTK media backend), so the GIF lines measure the chat with
its TGS stickers and placeholders, not video decoding.

- Time to first paint: 154–419 ms to the first frame, 245–619 ms to the first
  chat row (several starts). Wall clock from `dev-run-mac.sh start` to the first
  answered bridge call: 5.1 s, which includes the start script and polling.
- RSS: 230–245 MB after start; 264–288 MB with a text chat; 350–365 MB with
  the GIF chat; 305 MB after scrolling the 2000-message chat for 16 s; 414 MB
  after opening each of the 16 chats once (that session was at 321 MB before
  the sweep).
- Auto-scroll of the 2000-message chat, 900×600, `PAPER_PLANE_SNOW=0`, 120 Hz
  frame clock:

| Speed | Frames in 8 s | Interval mean / p50 / p95 / p99 / max, ms | Over 20 ms | Over 34 ms |
| --- | --- | --- | --- | --- |
| 3000 px/s | 796 (99 fps) | 10.1 / 8.3 / 16.8 / 25.0 / 25.8 | 19 | 0 |
| 30000 px/s (9 turns at the ends) | 551 (69 fps) | 14.6 / 16.7 / 25.0 / 33.1 / 33.4 | 50 | 0 |

  Every frame had a layout pass. The window stayed at 379–394 items.
- Idle frames with snow: 23–24 frame-clock cycles a second with no layout
  pass, as the 40 ms timer intends. `bench 0` counts cycles, and its count
  without snow (100–120/s at 0.2 % CPU) shows that it is not a count of
  repaints; only the CPU and context-switch columns are used above.

Reading: the snow costs about 7 % of one core on this machine and ten times
the wake-ups of the idle app. The hidden-window figure (N8) is the one to
look at on Linux.

## (f) Not reachable in demo mode

- Posting a story: the flow starts with the system file chooser.
- Saved-messages tags: the client ignores `updateSavedMessagesTags`
  (`src/model/client_state_session/mod.rs:999`), there is no UI to show.
- Emoji and mention suggestion strips: need key events (see (d)).
- Playing GIFs and video, video in the media viewer: no GTK media backend in
  this macOS environment.
- Background mode, start at login: off in demo mode.
- Password recovery beyond the "Send a Recovery Code by Email" row
  (`mobile/360x673/56b-prefs-two-step-recovery.png`): the code entry page was
  not opened.
- Login screens, QR login, real calls (the call window stays at "Ringing…"),
  group calls, the map window, notifications, drag and drop, the system share
  and file dialogs.
- Media viewer at 360×400 and 432×889, the folder editor at 360×400: not
  retaken after the bridge fixes.
- A forward header ("Forwarded from") on messages forwarded in demo mode: a
  fixture gap.

## Crashes

One crash signature, twice (15:28, 15:29), caused by the bridge and fixed
there: `auto-message-menu` parented the shared `PaplMessageMenu` to the
`MessageRow`; when the row was finalised with the menu still a child, the next
`MessageMenu::rebind` crashed in `gtk_widget_show`
(`gtk_widget_queue_compute_expand`, EXC_BAD_ACCESS). The app's own path parents
the menu to `MessageBase`, whose `dispose` unparents it; the long press at 360
did not crash in any run. The app did not crash on its own during the tour.
