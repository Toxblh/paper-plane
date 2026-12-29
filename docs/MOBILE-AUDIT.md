# Mobile audit (Phosh phone sizes), demo mode

Visual pass over every demo screen at phone size, 2026-12-29. Nothing in the
UI was changed for it; this file lists what to fix.

## How it was measured

| Folder in `docs/screens/mobile/` | Window | Stands for |
| --- | --- | --- |
| `360x673/` (92 files) | 360×673 logical px | PinePhone Pro, scale 2, Phosh bars taken off. The narrowest target. Every screen. |
| `360x400/` (26 files) | 360×400 | the same phone with the on-screen keyboard up. Chat, composer, pickers, every dialog with a text entry. |
| `432x889/` (23 files) | 432×889 | OnePlus 6T, scale 2.5. Main screens only. |

- Build: Devel, `PAPER_PLANE_DEMO=1`, driven with `build-aux/dev-drive.sh`
  (`resize`, `measure`, `long-press` are new, see `docs/dev-automation.md`).
- The pass ran on macOS, made to look like a Linux phone: text at 96 dpi and
  no window buttons in header bars. Without the 96 dpi setting every label is
  25 % smaller and the `sp` breakpoints move (560sp is 420 px at 72 dpi), which
  hides most of the defects below.
- Numbers are from `auto-measure`: border-box sizes in logical px.
- Not covered: real touch input, the real on-screen keyboard (the window was
  only made 400 px high), popover placement by the compositor, login screens,
  call windows, the media viewer, the map window, forum topics (the demo
  account has none), landscape.

**Minimum window size.** The main window goes down to **360×200** (its own
`width-request`, `src/ui/window.blp:5`), so defect #1 of the brief does not
exist for the main window. Three secondary windows refuse 360 px:

| Window | Minimum | Forced by |
| --- | --- | --- |
| Send Files (`PaplSendMediaWindow`) | **448** wide | the row of three check buttons |
| Chat folder editor (`PaplSidebarChatFolderEditWindow`) | **373** wide, **552** high | header `GtkCenterBox` (375), page content |
| Message menu sheet | 384 wide (the sheet is clipped, the window stays 360) | reaction bar |

## Defects

Severity: **B** blocker (cannot be done or reached by touch), **M** major
(clipped, overflowing, too small to hit), **m** minor.

### Blockers

1. **B. Opening a chat from anywhere but the chat list leaves the phone on the
   chat list.** Tap a contact in Contacts, "Message" in a profile opened from a
   list, a notification, a `t.me` link, "Open chat" in a story: the window
   closes and the list is shown, the chat is not even highlighted.
   `Session::select_chat` only sets the sidebar selection; the reveal
   (`show_chat_content`) is called from the row's own tap handler alone
   (`src/ui/session/sidebar/chat_list.rs:252`).
   Shot: `360x673/87-contact-tap-stays-on-list.png`.
   Where: `src/ui/session/mod.rs:516` (`select_chat`), callers at
   `mod.rs:172,187,560,681,703`, `client_manager_view.rs:160,312`,
   `link_handler.rs:166`, `stories/strip.rs:682`, `stories/viewer.rs:1373`,
   `content/message_row/contact.rs:181`, `content/message_menu_people.rs:277`.
   Fix: call `self.imp().split_view.set_show_content(true)` inside
   `Session::select_chat` (both the sync and the async branch) and in
   `select_chat_with_return` / `select_chat_and_reveal` /
   `select_chat_open_topic`; keep `begin_chats_search` as the one place that
   goes back.

2. **B. Send Files window is 448 px wide; Send is off-screen at 360 and cut at
   432.** The window cannot shrink below 448, so on a 360 px screen the right
   88 px (the "Hide with Spoiler" check, the emoji button, the Send split
   button) are outside the screen. There is also no Cancel or back button and
   the header bar shows only the file name, so with no window buttons under
   Phosh the window cannot be dismissed from inside the app.
   Shots: `360x673/85-send-media-window.png` (448 wide),
   `360x400/85-…`, `432x889/85-…`.
   Where: `src/ui/session/content/send_media_window.blp:4` (`Adw.Window`),
   `:58-78` (a horizontal `Box`, spacing 12, three `CheckButton`s),
   `:19` (bare `HeaderBar {}`).
   Fix: make it an `Adw.Dialog` (bottom sheet on a phone, gets a close button
   for free); put the three options in an `Adw.WrapBox` or, better, an
   `AdwPreferencesGroup` of `AdwSwitchRow`s behind the split button's menu at
   narrow widths (`Adw.Breakpoint` `max-width: 450sp`); wrap the preview in an
   `Adw.Clamp`.

3. **B. Secondary windows without any in-app way out.** Under Phosh a window
   has no close button, and these have no Cancel/back either: the only exit is
   the shell's app overview.
   - Forward To… (`src/ui/session/content/forward_window.blp:4`): header is a
     search entry only. Shot `360x673/86-forward-window.png`.
   - Contacts (`src/ui/session/contacts_window/mod.blp:13`). Shot
     `360x673/26-contacts.png`.
   - Send Files, see 2.
   Fix: turn both into `Adw.Dialog` (as the profile, preferences, calls and
   scheduled lists already are; those behave well), or at least add a
   `[start]` Cancel/back button to the header bar. Same class, not opened in
   this pass: `components/map_window.blp:4`, `calls/call_window.blp:4`,
   `calls/group_call_window.blp:4`.

### Major

4. **M. Message menu sheet is 384 px wide in a 360 px window.** The sheet is
   allocated 0..384, so the right 24 px are clipped: the "more reactions"
   chevron sits half outside, the separator runs off the edge.
   Shots: `360x673/22-message-menu.png`, `360x400/22-message-menu.png`
   (fine at 432).
   Where: reaction bar built in
   `src/ui/session/content/message_menu_reactions.rs:48` (7 items + chevron,
   spacing 2); item size `data/resources/style.css:948-952` (38×38 + padding),
   sheet margins `style.css:2055-2078`; the sheet itself
   `src/ui/session/content/message_menu.rs:522-532`.
   Fix: let the bar shrink: make the items `hexpand` with `min-width: 0` in the
   sheet variant, or show 6 reactions when the sheet is narrower than 384, or
   put the bar in a horizontally scrolling `GtkScrolledWindow`
   (`hscrollbar-policy: external`).

5. **M. Story viewer header is 377 px wide at 360.** The close button is cut
   by the window edge (x 348..377).
   Shots: `360x673/75-story-viewer.png`, `360x400/75-story-viewer.png`.
   Where: header row built in `src/ui/session/stories/viewer.rs:228-276`
   (avatar, titles with the privacy badge, pause, menu, close).
   Fix: `hexpand` + `ellipsize` on the title box (set `min-width: 0` /
   `width-chars`), hide the badge label under 400 px (icon only), or move
   Pause into the story menu.

6. **M. Chat folder editor: 373 px wide, 552 px high, unreadable header.**
   The window stays 373 wide at 360 and 552 high at 400 (with the keyboard up
   the lower 150 px, the chat list being searched, are off-screen). The three
   view-switcher buttons in the header show "+ …", "— …", "≑ …" (at 432:
   "In…", "Ex…", "Li…").
   Shots: `360x673/65-prefs-folder-edit.png`, `360x400/65-…`, `432x889/65-…`.
   Where: `src/ui/session/sidebar/chat_folder/edit_window.blp:4` (`Adw.Window`,
   default 520×680), `:26` (`title-widget: Adw.ViewSwitcher`).
   Fix: `Adw.Dialog`; move the switcher to an `Adw.ViewSwitcherBar` at the
   bottom revealed by an `Adw.Breakpoint` (`max-width: 550sp`), title in the
   header; put the page in one `ScrolledWindow` so the height can shrink.

7. **M. Between the collapse breakpoint and 660 px the two-pane layout is
   clipped.** The split view collapses at `max-width: 560sp`
   (`src/ui/session/mod.blp:80-85`), but uncollapsed its minimum width is
   660 px (measured: `AdwNavigationSplitView split_view` min-width 660,
   allocated 0..660 in a narrower window). Any width from 561 to 659 px shows
   the chat cut at the right edge: a PinePhone Pro at scale 1.25 (576 px), a
   OnePlus 6T at scale 1.75 (617 px), half-tiled windows on a tablet. Because
   the unit is `sp`, a text scaling factor below 1 moves the breakpoint further
   down (at 0.75 it is 420 px, and a 432 px phone gets the clipped two-pane
   view; this is what the first run of this audit showed before the dpi was
   corrected).
   Fix: raise the breakpoint to the real minimum and use pixels:
   `condition ("max-width: 680px")`, repeating the `content_picker_split`
   setter; or lower the content page minimum so that 260 + content ≤ 560.

8. **M. Chat search leaves about 60 px of chat when the keyboard is up.**
   Search entry row, filter row, result list and the pinned-message bar are
   stacked: 250 px of a 400 px window, the composer takes another 50.
   Shot: `360x400/19-chat-search.png` (and `360x673/19-chat-search.png`).
   Where: `src/ui/session/content/chat_history.ui:158` (`search_bar`), `:192`
   (`search_results_view`), `:211` (`pinned_message_bar`).
   Fix: hide the pinned bar while search is open; put the three filters behind
   one `MenuButton` at narrow width (`Adw.Breakpoint`); give the result list a
   `max-content-height` that depends on the window height, or show results as
   a page instead of a strip.

9. **M. Menus that only a right click opens.** No `GtkGestureLongPress` next
   to the secondary-button gesture:
   - forum topic row (close, reopen, pin, mute, edit, delete, hide General):
     `src/ui/session/sidebar/topic_row.rs:137`;
   - story strip cell (hide, stealth, open chat): `src/ui/session/stories/strip.rs:368`;
   - chat-folder bar background menu: `src/ui/session/sidebar/chat_folder/bar.blp:16`;
   - account row menu: `src/ui/session/row.rs:88` (the switcher has a long
     press at `switcher.blp:35`; check that it opens the same menu).
   Chat rows, folder rows, messages, reactions, stickers and the send button
   do have a long press (`sidebar/row.blp:14`, `chat_folder/row.blp:15`,
   `message_row/base.blp:4`, `message_row/reactions.rs:240`,
   `content_picker.rs:696,932`, `chat_action_bar/sending.rs:345`).
   Fix: add `GestureLongPress { touch-only: true; }` calling the same
   `show_menu` on each.

10. **M. Stories strip is hidden on the collapsed layout.**
    `src/ui/session/stories/strip.rs:566`:
    `set_visible(has_items && !self.compact())`. On a phone there is no strip,
    so "My Story" and stories of chats that are not at the top of the list have
    no entry point but the avatar ring of a chat row.
    Shots: `360x673/01-main-window.png`, `432x889/01-main-window.png`.
    Fix: show the strip in compact too (it is 90 px high), or collapse it into
    the header as overlapping avatars that expand on tap.

11. **M. Touch targets under 44 px.** Sizes are border boxes.
    - Composer: attach, scheduled, bot menu, record/send **36×36**
      (`data/resources/style.css:1104-1106`), emoji button **28×28**
      (`style.css:1219-1221`). Shots `360x673/02-chat-private.png`.
      Fix: `min-width/min-height: 44px` for `.composer-chip` and the emoji
      button under an `Adw.Breakpoint`-driven `compact` style class (the bar
      already has `compact`).
    - Reaction pills under messages **42–58×24**, their flow-box cells 30 high
      (`src/ui/session/content/message_row/reactions.rs`). Fix: 32 px visual height with 6 px
      vertical margin inside the cell so the cell is 44.
    - Every header-bar button is **34×34** (libadwaita default): chat header
      back / avatar / search / menu, sidebar avatar / proxy shield / search /
      menu (34×36), pinned bar "All Pinned" / "Unpin" / "Hide" (three in a row,
      `chat_history.ui:283-306`), search bar prev/next/close/date/list,
      scheduled list "Send Now / Reschedule / Delete", calls list "Video Call /
      Call" (36×34, `src/ui/session/calls/history.rs:225-226`), join requests
      "Decline / Approve" (`src/ui/session/profile/invite_links.rs:446-447`),
      story viewer pause / menu / close / like.
      Fix for the app's own bars (pinned, search, composer, rows): `min-width:
      44px; min-height: 44px` in the compact style; for header bars this is
      the platform default and is acceptable where buttons are not adjacent.
      The adjacent pairs (Decline next to Approve, Video Call next to Call,
      Reschedule next to Delete) need the 44 px most.
    - Search filter tabs **70–82×34** (`sidebar/search/mod.blp:24`), shared
      media tabs 55–68×34, picker tabs **51–80×28**
      (`content_picker.blp`, `AdwToggleGroup`), sticker rail 34×40.
    - Popover menu items (chat row menu 273×368, attach menu 192×252):
      `GtkModelButton` **32** high. Fix: present these as `Adw.Dialog` bottom
      sheets on touch as the message menu already does, or add
      `popover.menu modelbutton { min-height: 44px; }` in compact.
    - Check buttons: checklist tasks 26×26, forward options 348×28
      (`forward_window.blp` `forward_options`), send-media options 28 high,
      folder editor chat checks.
    - "Copy code" in code blocks, "Transcribe" on voice/video notes 30×30,
      message avatars 32×32, inline "Send Message" / "Pay" / "Learn More"
      buttons 35 high, switches 46×26 (the whole row is the target, fine).

12. **M. Shared media grid is 366 px wide at 360.** `GtkGridView` with
    `min_columns(3)` and 116 px cells + spacing has a minimum of 366: the third
    column is cut by 6 px and the sheet scrolls sideways (424 in 366).
    Shot: `360x673/33-shared-media.png` (fine at 432).
    Where: `src/ui/session/profile/shared_media.rs:366-370`.
    Fix: size cells from the allocated width (cell = (width − 2·gap) / 3) or
    lower the cell minimum to 100 px.

13. **M. Filter tab strips scroll sideways with no hint.**
    Global search: content 511 px in 355, "Music" and "Voice" are not visible
    (`360x673/23-global-search.png`); `hscrollbar-policy: external`,
    `src/ui/session/sidebar/search/mod.blp:19-24`. Shared media: 424 in 360,
    "GIFs" hidden (`360x673/33-shared-media.png`, `34-shared-links.png`).
    Fix: fade the trailing edge (`undershoot` style) or use an
    `AdwInlineViewSwitcher`/dropdown at narrow width; at least show half a tab
    cut so the strip reads as scrollable.

14. **M. Comment thread header has two back arrows side by side.** The split
    view's back (to the chat list) and the thread's back (to the channel) are
    both 34×34, 6 px apart, same icon.
    Shots: `360x673/20-comment-thread.png`, `360x400/20-comment-thread.png`.
    Where: `src/ui/session/content/chat_history.ui:22` (`back_button`) next to
    the header's `AdwBackButton`.
    Fix: in compact, show only the thread back while a return target exists and
    let it fall through to the list afterwards (hide the split view's back
    with `show-back-button: false` on the header while `back_button` is
    visible).

### Minor

15. **m. Pinned-message bar spends 130 px on three buttons**; the text is cut
    to "Meeting point: main entra…". `chat_history.ui:211-306`. Fix: in
    compact keep "All Pinned Messages", move Unpin/Hide into its long-press or
    a menu button. Shot `360x673/04-chat-group.png`.
16. **m. "Keep Media" value is cut to "Fo…"** (Forever).
    `src/ui/session/settings/storage_usage_page.blp:27-31`; the comment there
    already knows. Fix: drop the subtitle in compact or move it to the group
    description. Shot `360x673/59-prefs-storage.png`.
17. **m. Group "Description" in the edit page is a one-line entry**, cut at
    "Day hikes every other weekend. Bring". Shot `360x673/43-group-edit.png`.
    Fix: multi-line text row (as the profile shows it).
18. **m. Sticker picker shows 3 columns at 360 px and leaves 90 px empty on
    the right** (`src/ui/components/sticker_picker_row.rs:21`,
    `DEFAULT_COLUMNS = 4`, cells do not stretch). Shot
    `360x673/82-picker-stickers.png`. Fix: columns = floor(width / 84), cells
    stretched to fill.
19. **m. At 432 px the content picker covers 360 px and a 72 px strip of the
    chat stays visible at the left.** `src/ui/session/mod.blp:40-46`
    (`max-sidebar-width`). Shot `432x889/77-picker-emoji.png`. Fix: when
    collapsed give the overlay sidebar the full width.
20. **m. Hover-only message actions** (reply / react pill,
    `src/ui/session/content/message_row/mod.rs:537`) never show on touch. Both
    are in the long-press menu, so nothing is lost; just do not rely on them.
21. **m. Desktop wording on a phone**: "Desktop Notifications", "Send with
    Ctrl+Enter", passcode text "locks the window of this app on this computer".
    Shots `360x673/51-…`, `62-…`, `57-…`.
22. **m. Long message menu on a 400 px window** shows 6 of 9 items; the rest
    scroll, with no hint. `360x400/22-message-menu.png`.
23. **m. Pinned list page and thread view keep the bot-menu button in the
    composer** (`360x673/18-pinned-list.png`, `20-comment-thread.png`): one
    more 36 px button taking entry width.
24. **m. Search bar close button renders as a faint broken icon** at the far
    right of the chat search row (`360x673/19-chat-search.png`). May be a
    missing icon in the macOS theme; check on the phone.

## Flows that cannot be done by touch only

| Flow | Why | Defect |
| --- | --- | --- |
| Open a chat from Contacts, from a profile opened out of a list, from a notification or link | chat page is not revealed on the collapsed layout | 1 |
| Send a photo or file | Send is off-screen at 360 px; no cancel | 2 |
| Leave Forward To…, Contacts, Send Files without acting | no back/cancel, no window buttons under Phosh | 3 |
| Forum topic actions | right click only | 9 |
| Story strip cell menu, folder bar menu | right click only | 9 |
| Post or open "My Story" | strip hidden in compact | 10 |
| Send with Ctrl+Enter, selection shortcuts, `win.show-shortcuts` | keyboard only; all have touch equivalents except the shortcuts window, which is not needed |  |

Checked and working by touch: chat row menu (long press, popover 273×368),
message menu (long press, bottom sheet), reactions, back from chat to list
(header back button, `navigation.pop`), back inside profile and preferences
sub-pages, closing every `AdwDialog` with its close button (the swipe-down
was not tried: no touch input here).

## Composer and the keyboard-height window

At 360×400 the header (46 px), the composer (50 px) and about 300 px of
history are all visible; the composer stays at the bottom edge and nothing
overlaps it (`360x400/02-chat-private.png`, `04-chat-group.png` with the
pinned bar: 250 px of history). The emoji/sticker picker becomes a full page
with its search entry reachable (`360x400/77-…`, `82-…`). Dialogs with entries
(new group, new channel, edit profile, two-step, passcode, members search)
scroll, and their first entry is on screen at 400 px (whether the focused
row is scrolled into view was not tried). The exceptions are the chat search
(defect 8), the folder editor (6) and Send Files (2). Whether the window
really shrinks when squeekboard appears depends on the compositor; this pass
only resized the window.

## Works well

- The main window reaches 360×200; the split view collapses to list → chat
  with a back button, and the chat list rows (68 px) are comfortable.
- Chat history at 360: every message type fits its bubble (text, link
  preview, album, photo, video, GIF, round video, voice, audio, document,
  contact, location, venue, poll, quiz, checklist, invoice, game, giveaway,
  story, paid media, dice, sticker, service events); no bubble is wider than
  the window.
- Profile, preferences and all their sub-pages, edit profile, premium, stars,
  gifts, send gift, business, boosts, calls, scheduled, saved topics, new
  group/channel, instant view: all are `AdwDialog`s that become full-height
  bottom sheets with a close button and in-sheet back navigation; rows are
  56 px, text wraps.
- Message menu is already a bottom sheet on touch; chat rows, messages,
  reactions, stickers and the send button have long-press gestures.
- Emoji/sticker/GIF picker turns into a page with a back button on the
  collapsed layout; emoji cells are 44 px.
- Preferences has its view switcher (Settings / Features / About) at the bottom.
- At 432×889 everything above fits with room to spare; the only overflow left
  is Send Files (448).

## Reproduce

```sh
PAPER_PLANE_DEMO=1 build-aux/dev-run-mac.sh start && source /tmp/pp-dev/env
build-aux/dev-drive.sh resize 360 673
build-aux/dev-drive.sh open 2 && build-aux/dev-drive.sh measure
build-aux/dev-drive.sh long-press message:1063256064
build-aux/dev-drive.sh screenshot /tmp/menu.png
```
