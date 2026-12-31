# Visual metrics: official clients vs ours

Audit date: 2026-12-30. Read-only audit; no source was changed.

## Sources and conventions

- **Official** = Telegram for Android (DrKLO/Telegram). Paths are relative to
  `TMessagesProj/src/main/java/org/telegram/`; the number after a colon is the
  line in the checkout that was read. Abbreviations: `DC` =
  `ui/Cells/DialogCell.java`, `CMC` = `ui/Cells/ChatMessageCell.java`, `TH` =
  `ui/ActionBar/Theme.java`, `SC` = `messenger/SharedConfig.java`, `CAEV` =
  `ui/Components/ChatActivityEnterView.java`, `RL` =
  `ui/Components/Reactions/ReactionsLayoutInBubble.java`.
  Values are dp/sp; 1 dp = 1 logical px of ours.
- **Ours** = `data/resources/style.css` (selector quoted), Blueprint templates
  and Rust constants (file quoted). "measured" = read off demo-mode captures
  at 432×889 logical px, dark theme, text at 96 dpi; ±1 px.
- Our default font is the libadwaita body font at 11 pt = **14.7 px**;
  `.caption` 9 pt = 12 px; `.small-body` 10 pt = 13.3 px; 8 pt = 10.7 px;
  `smaller` = 0.83 em ≈ 12.2 px.
- "n/r" = the official constant was not read in this pass (not a claim that
  the values match). "inferred" = derived, not an explicit constant.
- Screen widths used for formulas: 432 and 360.

## 1. Metrics sheet

### 1.1 Chat list row

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Row height, default ("two-line") mode | 70 dp + 1 px divider (`heightDefault`, DC:177; `getCollapsedHeight`) | 70 px pitch measured at 432 and 360 wide (cell `margin: 1px 3px`, row `padding: 8px …`, 52 px avatar); the preview is one line (`row.blp` `min-lines: 1; nat-lines: 1`) | −1 (no divider) |
| Row height, "three-line" mode | 76 dp (`heightThreeLines`, DC:178) | setting `chat-list-three-lines` (Preferences → Appearance): sender on its own line, text under it; `min-height` keeps 77 px whatever the preview | ≈ |
| Row height, forum | 91 dp default (`computeHeight`): topics at 39, message at 62 | 93 px measured (title, topic chips, message) | +1 |
| Avatar diameter | 52 dp default (DC:2546), 56 dp three-line (DC:2523) | 52 / 56 px (`row/updates.rs` `AVATAR_SIZE`) | 0 |
| Avatar left inset / top inset | 11 dp (`avatarStart`, DC:175) / 9 dp default, 11 dp three-line (DC:2528, 2505) | 11 px / 9 px measured (10 three-line) | 0 |
| Text column start | 72 + 4 = 76 dp default, 72 + 6 = 78 dp three-line (`messagePaddingStart`, DC:176, 2542, 2519) | 76.5 px measured | 0 |
| Title font | 17 dp (index 0) or 16 dp (index 1) (DC:1315-1321), medium weight | 16 px, weight 500 (`.chat-row-title label`) | 0 |
| Title baseline | top 14 dp + ascent ≈ 28.8 dp default | 28.6–29.0 px measured | 0 |
| Preview font | 16 dp or 15 dp (DC:1317-1323); sender-name line 14 dp (TH:7617) | 15 px (`.chat-row-preview`), sender line 14 px | 0 |
| Preview baseline | top 39 dp + ascent ≈ 52.9 dp default | ≈ 53 px measured | 0 |
| Sender in the preview | default: "Name: " in `chats_nameMessage` colour on the message line; three-line: on its own line | the same (`update_subtitle_prefix_label`), `@accent_color` | colour is the accent, not a separate theme key |
| Time font / baseline | 12 dp (TH:7618) / top 16 dp + ascent ≈ 27.1 dp | 12 px (`.chat-row-time`) / 26.5 px measured; right inset 16 px (official 15) | −0.6 |
| Unread badge | `BADGE_SIZE` 20.67 dp high, text padding 6.33 dp, min text width 8 dp (DC:1292-1297), text 13 dp bold, top 38 dp default (`countTop`), right margin 15.67 dp | `.chat-row-badge`: 21 px high, padding 0 6, min-width 9, 13 px bold; measured 38.0–59.0 px from the row top, right inset 15 px | +0.3 high |
| Mention / reaction badges | circles of `BADGE_SIZE`, left of the count in the order reaction, mention, count; 4.33 dp apart (`BADGE_GAP` − text padding) | the same class: 21 × 21 px, 4 px apart, one centre line with the count (measured centre 48.5 px for all three) | 0 |
| Mute icon | 6 dp after the title (DC:2409) | 12 px icon (`.chat-muted { -gtk-icon-size: 12px }`) inside the title | n/r for the official icon size |
| Verified / premium / scam icons | 6 dp after the title (DC:2429) | 14 px (`.chat-badge`) | n/r |
| Pin icon | right inset 14 dp (DC:2567), top 39 dp default (DC:2532) | 16 px icon in the badge line (`.chat-row-pin`), shown when there is no badge, right inset 15 px | ≈ |
| Divider | 1 px line starting at 72 dp (`messagePaddingStart`, DC:4909-4910) | none; rows are rounded hover cells (`border-radius: 6px`) | no divider |
| Preview thumbnail | 18–19 dp (`thumbSize`, DC:1327, 1336), 2 dp gap | 18 px, radius 2 px, on the message line after the sender | 0 |

### 1.1a Emoji panel and suggestion strips

`EV` = `ui/Components/EmojiView.java`, `EM` = `messenger/Emoji.java`.

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Emoji grid columns | `width / 45 dp`: 9 at 432, 8 at 360 (EV) | the same (`emoji_row::columns_for_width`), measured 9 and 8 | 0 |
| Grid side padding / cell | 5 dp / square, the columns share the width (EV) | 5 px / square; pitch 46.9 px at 432, 43.75 px at 360 | 0 |
| Standard emoji picture | 34 dp (`bigImgSize`, EM), drawn from 64 px sprites, so enlarged on any screen over 1.9× | at most 72 device px, never enlarged: 34 px at 1×, 36 px at 2×, 28.8 px at 2.5×, 24 px at 3× (`telegram_emoji::crisp_side`) | −5.2 at 2.5×, −10 at 3× |
| Custom emoji in a cell | cell less 3 dp on each side (EV) | 39 px in a 45 px cell | 0 |
| Recently used | first, no heading, at most 48 by use count, Telegram's default set until something is used (EM `MAX_RECENT_EMOJI_COUNT`, `DEFAULT_RECENT`, `sortEmoji`) | the same (`utils/emoji_history.rs`); also counts emoji typed or pasted into a sent message | superset |
| Sections | 8, in `EmojiData.dataColored` order, heading 15 dp | the same table (`utils/emoji_data.rs`, generated), heading 15 px | 0 |
| Skin tone | long press, remembered per emoji (`emojiColor`) | long press or right click, remembered per emoji (`emoji-skin-tones`) | 0 |
| Sticker suggestion cell | 76 × 78 dp cell, 66 dp sticker (`StickerCell`), a grid in `MentionsContainerView` | one row of 76 px cells with 66 px stickers, scrolled sideways | one row by design |

### 1.2 Folder tabs and header bars

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Folder tabs | n/r (`FilterTabsView`) | icon 22 px over a 12 px caption (`chat_folder/icon.blp` `pixel-size: 22`, row `padding: 6px`), tab pitch ≈ 68 px, bar ≈ 62 px high measured; badge on the icon | official tabs are text-only with an underline (not verified here) |
| Action bar height | 56 dp portrait, 48 dp landscape, 46 + 12 dp in the newer bar style (`ActionBar.getCurrentActionBarHeight`, `ui/ActionBar/ActionBar.java`:2115-2119; which branch applies when: inferred) | ≈ 46 px measured (list and chat header) | −10 |
| Action bar title | 20 sp portrait / 18 sp landscape / 17 sp newer style (`ActionBar.java`:1622-1634) | 14.7 px bold | −5.3 |
| Chat header title / subtitle | 18 sp / 14 sp (`ui/Components/ChatAvatarContainer.java`:285, 310) | 14.7 px bold / 12 px (`caption`) | −3.3 / −2 |
| Chat header avatar | 42 dp (radius 21, `ChatAvatarContainer.java`:268) | 28 px (`chat_history.ui`:56) | −14 |
| Header buttons | 48 dp square items (inferred from the bar and submenu sizes) | 44×34 px (`auto-measure`: back, search, ⋮) | −14 high |

### 1.3 Message bubbles

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Max bubble width, private chat | `min(parentWidth, displaySize.y) − dp(80)` (CMC:7565) → 352 at 432, 280 at 360 | `min(480, lane)` (`message_row/bubble.rs` `MAX_WIDTH = 480`); lane = width − 2·6 → 420 at 432, 348 at 360 | +68 |
| Max bubble width, group with avatars | `… − dp(80 + 42)` (CMC:7565) → 310 at 432 | 432 − 6 − 32 − 8 − 6 = 380 measured | +70 |
| Bubble width around text | text width + 31 dp (CMC:7881) | text + 2·12 px (`messagebubble > box { padding: 12px }`) | −7 |
| Corner radius | 17 dp default (`bubbleRadius`, SC:335, user-adjustable) | 12 px (`messagebubble { border-radius: 12px }`) | −5 |
| Grouped corners | corner next to the neighbour of the same sender shrinks to `min(5, bubbleRadius)` (CMC:12731, media bubbles) | none; all four corners 12 px | missing |
| Tail | drawn on the last bubble of a group (text inset 18 dp vs 12 dp without, CMC:5535) | none | missing |
| Text inset left | 11 dp from the bubble edge (CMC:14637) | 12 px | +1 |
| Message text size | 16 sp default (`fontSize`, SC:333, 626; TH:7757) | 14.7 px | −1.3 |
| Sender name, reply name/text, forward header | `(2·fontSize + 10) / 3` = 14 dp (TH:7760-7769) | sender ≈ 12 px bold measured; reply header ≈ 12–13 px | −1 … −2 |
| Admin tag | 13 dp (TH:7770) | n/r ours | — |
| Time / status | 12 dp (TH:8120); baseline 5 dp above the bubble bottom, 4 dp when grouped (CMC:22954) | 10.7 px (`messageindicators { font-size: 8pt }`), icons 14 px, colour 55 % | −1.3 |
| Reply header | starts 12 dp below the bubble top (CMC:18581), 6 dp under a forward header (CMC:18579) | `messagebubble messagereply { margin: 0 0 4px }`, `border-spacing: 6px`, 2 px bar (separator) | n/r for bar width |
| Spacing, same sender / new sender | n/r | 4 px / 12 px (`listview.chat-history > row { padding: 2px 0 }`, `.group-start { margin-top: 8px }`) | — |
| Side margin of the list | bubble starts at ≈ 6 dp incl. tail space (inferred from avatar x = 6 dp, CMC:13118) | 6 px (`listview.chat-history > row { margin: 0 6px }`) | 0 |
| Avatar beside incoming group messages | 42 dp at x = 6 dp, bottom-aligned (CMC:13118; radius 21, CMC:1949) | 32 px, 8 px gap (`message_row/mod.rs` `AVATAR_SIZE = 32`, `SPACING = 8`) | −10 |
| Date separator | text `max(16, fontSize) − 2` = 14 dp (TH:8126) in a pill, cell height = text + 14 dp (`ui/Cells/ChatActionCell.java`:916) | `.event-row.day-divider`: plain 55 % text, `smaller`, margin 12 0 8; becomes a pill (padding 3 8, bold, black 35 %) only under `.custom-wallpaper` | no pill on the default background |
| Service message | same pill, 14 dp | `.event-row`: black 20 %, `smaller` bold, radius full, padding 3 6 | −1.8 px text |
| Unread separator | n/r | `.event-row.unread-divider`: accent text, no bar, margin 8 0 | — |

### 1.4 Media in bubbles

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Photo/video width, landscape or square | `min(parentWidth, displaySize.y) − dp(64)` (CMC:9821) → 368 at 432 | fills the bubble: 420 at 432 (`mediapicture { margin: -11px }` inside 12 px padding) | +52 |
| Photo/video width, portrait | `0.7 · min(parentWidth, displaySize.y)` (CMC:9824) → 302 at 432 | bubble width, height capped at 350 px (`media_picture.rs` `MAX_HEIGHT = 350`), min 150×100 | wider, shorter cap |
| Photo height cap | width + 100 dp (CMC:9828) | 350 px | — |
| Album | layout on an 800-unit canvas, max height 814 units, min cell height 120 dp (`messenger/MessageObject.java`:1371, 1423, 1524); fills the photo width | `mosaicbox`, cell basis 140 px, spacing 2 px (`content/mod.rs` `ALBUM_CELL_SIZE`, `ALBUM_CELL_SPACING`); measured 324 px wide inside a 420 px bubble | album narrower than its bubble (see §2) |
| Media corner radius | bubble radius, grouped side `min(5, r)` (CMC:12731) | 11 px (`messagebubble.media mediapicture { border-radius: 11px }`), square where a header or caption adjoins | −6 |
| Time pill over media | 12 dp text | black 40 %, radius full, padding 2 6, 10.7 px | −1.3 px text |
| Caption padding | same text inset as a text bubble (inferred) | 12 px sides, 6 px under the media (`.with-label mediapicture { margin-bottom: 6px }`) | — |
| Sticker | max side `0.5 · min(parentWidth, displaySize.y)` (CMC:9672) → 216 at 432, 180 at 360 | 176 px (`sticker.rs` `STICKER_SIZE`) | −40 at 432 |
| Large emoji (1 / 2 / 3 in a message) | 46 / 38 / 30 dp when drawn as text (TH:7754-7756) | one emoji ≈ 48 px measured; animated emoji 112 px (`sticker.rs` `EMOJI_SIZE`) | n/r for 2–3 |
| Round video | `0.6 · min(display)` (`messenger/AndroidUtilities.java`:2932) → 259 at 432 | `.video-note` (size from `video_note.rs`, not read) | n/r |

### 1.5 Link preview, reactions, buttons, polls, audio

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Link preview block | n/r | `.link-preview`: margin-top 6, padding 6 8 6 10, radius 6, 3 px accent bar, tint 10 % | — |
| Reaction chip height | 26 dp (`CMC.getReactionHeight`, CMC:25525; RL:363) | padding 2 6 → ≈ 26 px on desktop; `.narrow .reaction-chip { min-height: 28px; margin-top: 6px; margin-bottom: 6px }` → 28 px chip in a 40 px slot | +2; +12 slot |
| Reaction chip width | 8 + 20 (emoji) + 4 + counter + 8 dp (RL:382-393) | padding 6 + emoji + count + 6, min-width 32 (narrow) | ≈ |
| Reaction chip radius | height / 2 = 13 dp (RL:1020) | 13 px | 0 |
| Reaction counter font | 12 dp (RL:95) | 0.95 em ≈ 13.9 px | +1.9 |
| Reaction chip gap | 4 dp horizontal, 4 dp between rows (RL:404, 410) | 8 px (`reactions.rs` `CHIP_GAP`); row pitch 53 px measured at 432 | +4; rows +23 |
| Inline keyboard button | text 15 dp (TH:8107); height n/r | padding 8 12, radius 8, weight 500, min-height 28 (narrow), 14.7 px | — |
| Poll | n/r | option rows ≈ 42 px pitch measured, no radio/percent until voted | — |
| Voice / audio row | time 12 dp (TH:8103), file name 15 dp (TH:8100) | play button ≈ 34 px measured, duration 12 px, transcribe button 44×44 (narrow) | — |
| Contact card name | 15 dp (TH:8108) | bold 14.7 px, avatar ≈ 40 px measured | — |

### 1.6 Composer and floating buttons

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Composer row height | 44 dp (`DEFAULT_HEIGHT`, CAEV:11253) | 44 px buttons + 6 px margins = 56 px (`.composer-row { margin: 6px 12px }`) | bar +12 |
| Text size | 18 sp (CAEV:8813) | 14.7 px | −3.3 |
| Entry shape | n/r | min-height 36, radius 12, padding 0 12 (`.chat-composer .message-entry > overlay > entry`) | — |
| Emoji button | 44×44 dp, inside the field at the **left**, 2 dp margin (CAEV:4418) | 44×44 px (narrow), inside the field at the **right** | side differs |
| Attach button | 44×44 dp, inside the field at the **right** (CAEV:4534) | 44×44 px round chip **outside** the field at the left | side differs |
| Send / mic | 44×44 dp at the right (CAEV:4995) | 44×44 px round accent chip at the right | 0 |
| Jump to bottom | n/r | 34×34 px (`auto-measure`), `button.scroll-to-bottom { margin: 9px }` | under the 44 px minimum |
| Mention / reaction jump buttons | n/r | ≈ 34 px with an 18 px counter on top (measured) | — |

### 1.7 Context menu, settings, profile, touch targets

| Element | Official | Ours | Delta |
| --- | --- | --- | --- |
| Menu item height | 48 dp (`itemHeight`, `ui/ActionBar/ActionBarMenuSubItem.java`:61) | 48 px pitch measured (sheet: `min-height: 32px; padding: 8px 10px`); desktop popover `padding: 6px 8px` | 0 on phone |
| Menu item font | 16 dp (`ActionBarMenuSubItem.java`:110) | 14.7 px | −1.3 |
| Menu icon | 24 dp icon, text starts 43 dp after the 18 dp side padding (`ActionBarMenuSubItem.java`:97, 254; icon size inferred) | 16 px icon, 12 px gap (`.message-menu-item > box { border-spacing: 12px }`) | −8 |
| Menu side padding / popup padding | 18 dp / 8 dp (`ActionBarMenuSubItem.java`:97; `ui/ActionBar/ActionBarPopupWindow.java`:166) | 10 px / 12 px sheet margin | — |
| Menu radius | n/r | card 12 px, item 8 px | — |
| Reaction bar in the menu | n/r | 44 px high items, 39 px wide (`auto-measure`: 39×44) | width under 44 |
| Settings row | 50 dp, text 16 sp (`ui/Cells/TextSettingsCell.java`:83, 124; `TextCheckCell.java`:57, 106) | 55 px pitch measured (`AdwActionRow`), 14.7 px | +5; −1.3 px text |
| Settings row with subtitle | title 16 sp, value 13 sp (`ui/Cells/TextDetailCell.java`:80, 118) | 14.7 px / 12 px | −1.3 / −1 |
| Section header | 40 dp, 14 sp (`ui/Cells/HeaderCell.java`:45, 95) | bold 14.7 px, ≈ 44 px band measured | ≈ |
| Profile avatar / title | n/r (`ProfileActivity`) | 112 px / ≈ 26 px heavy (measured) | — |
| Touch-target minimum | 48 dp menu rows and bar items, 44 dp composer buttons (constants above) | 44×44 is the project's own bar (`docs/dev-automation.md`); under it today: header buttons 44×34, viewer controls 34×34, viewer arrows 40×40, jump-to-bottom 34×34, menu reactions 39×44, `GtkSwitch` 46×26, preferences view switcher 100×40 | see §2.10 |

## 2. Inconsistencies inside our own app

Captures are the audit's 432×889 demo-mode screenshots, named by screen.

### 2.1 Media does not line up with its bubble
- Album mosaic is 324 px wide in a 420 px bubble, leaving a 96 px empty band
  at the right; a single video or photo in the same chat fills the bubble; the
  caption under the album is wider than the album.
  Captures: `05-albums`, `05b-albums`.
- Rule: media and album use the same width rule; the bubble shrinks to the
  media (official: the bubble is as wide as the photo, text wraps to it).

### 2.2 Three different horizontal insets on one screen
- Bubbles start 6 px from the edge (`listview.chat-history > row`), the pinned
  bar and the composer 12 px (`.composer-row { margin: 6px 12px }`,
  `.pinned-messages-panel`), chat-list rows 16 px, preference groups 12 px.
  Captures: `04-group`, `03-private`, `02-chatlist-all`, `12-settings`.
- Rule: one content inset per screen kind (official: 6 dp for the message
  lane, the composer spans the full width).

### 2.3 Corner radii: eleven values for containers
- 12 (bubble, composer entry, pinned bar, menu card, mention popup, stories
  row, gift cell), 11 (media), 13 (reaction chip), 14 (viewer caption/status),
  10 (comments bar, view-in-chat bar, map, swipe actions), 8 (inline keyboard,
  rich photo, menu item, GIF/emoji picker items, audio cover), 6 (link preview,
  code block, quote, chat-list row, pinned thumbnail, document thumbnail), 3
  (mini thumbnail), 0 (shared-media and story grid cells), full (pills).
  Source: `data/resources/style.css`.
- Rule: three steps — container (bubble radius), inner block (bubble − 6),
  thumbnail (4) — plus full pills.

### 2.4 Seven looks for "dark pill over a picture"
- `messageindicators` on media: black 40 %, padding 2 6; `.osd-indicator`:
  same; `selfdestructbadge`: 45 %, 1 6; `.media-count-badge`: 65 %, 2 10;
  `.link-preview-badge`: 55 %, 1 7; `.paid-media-price`: 60 %, 4 12;
  `.dice-info`: 40 %, 2 8; `.hover-action-button`: 28 %; `.event-row`: 20 %,
  3 6; wallpaper day divider: 35 %, 3 8.
  Captures: `13-gifs` (GIF tag vs time pill), `21-secret` (timer badge vs time
  pill vs "Photo has expired").
- Rule: one overlay pill (one alpha, one padding, one font size).

### 2.5 Date divider vs service messages
- On the default patterned background the date is plain dim text while
  "… pinned …" and "Photo has expired" are pills; the date becomes a pill only
  with `.custom-wallpaper`. Unread divider is plain accent text.
  Captures: `16-voice`, `20-channel`, `21-secret`, `04-group`.
- Rule: date, service and unread lines share the pill.

### 2.6 Avatar sizes
- 48 (chat list), 28 (chat header), 32 (beside messages), 36 (menu people
  list), 22 (comments bar), ≈ 40 (contact card), 112 (profile).
  Captures: `02-chatlist-all`, `04-group`, `03-private`, `10-profile-group`.
- Rule: official set is 52–56 (list), 42 (header), 42 (beside messages).

### 2.7 Counter badges: one definition
- Done: `.unread-count, .unread-label, .chat-row-badge` in `style.css` is the
  one pill (accent, 21 px high, padding 0 6, min-width 9, 13 px bold,
  tabular digits); the chat-list reaction and mention badges are the same
  class as 21 px circles, `.muted` dims it. The counter on the corner of an
  icon (folder tabs, the header's back button) is its compact form: 16 px
  high, 11 px text.
- Official: `DialogCell.BADGE_SIZE` 20.67 dp, text 13 dp bold. (The 23 dp
  of earlier notes is not in the current source.)

### 2.8 Small-text sizes in mixed units
- Message time 8 pt (10.7 px), link-preview badge 8 pt, chat-list time 9 pt,
  preview 10 pt, service text `smaller`, reaction count 0.95 em, jump glyph
  1.2 em, reaction choice 1.4 em, hover action 14 px, picker emoji 26 px.
  `.italic { font-size: 0.8em }` changes the size, not the style.
  Source: `data/resources/style.css`.
- Rule: a four-step scale in one unit (official: 12 / 14 / 16 / 17–18 dp).

### 2.9 Reaction rows float away from the text
- In narrow mode every chip gets 6 px top and bottom margin on top of the
  8 px gap and `.message-reactions { margin-top: 4px }`: two rows are 53 px
  apart, and the views/time line sits a further row below.
  Captures: `05-albums`, `20-channel`, `15-emoji`.
- Rule: 26 px chips, 4 px gaps (official), the touch slack taken from the gap
  rather than added to it.

### 2.10 Touch targets differ by screen
- Composer and picker: 44×44. Chat-list and chat headers: 44×34. Media viewer:
  34×34 buttons, 40×40 arrows. Jump-to-bottom: 34×34. Menu reaction bar:
  39×44. Preferences switcher: 100×40. Dialog close pill: 44×34.
  Source: `auto-measure` output on `02-chatlist-all`, `03-private`,
  `06-viewer`, `17-menu`, `12-settings`, `10-profile-group`.
- Rule: 44×44 everywhere a finger lands.

### 2.11 Header bars
- Main list: centred bold "Chats". Chat: centred title with a 28 px avatar
  pushed to the far left beside the back arrow. Dialogs: a grey "×" pill at
  the left, centred title (Preferences) or no title (profile); Shared Media
  shows "×" and "<" side by side.
  Captures: `02-chatlist-all`, `03-private`, `12-settings`,
  `10-profile-group`, `19-shared-media`.
- Rule: back arrow, then avatar, then left-aligned title/subtitle; one way
  back per page.

### 2.12 Bottom bars
- A chat with a composer has a 56 px row; a channel has a floating "Unmute"
  pill drawn over the last message (it hides the reaction row and the ad
  links under it).
  Captures: `05b-albums`, `20-channel`.
- Rule: the channel bar reserves its height like the composer does.

### 2.13 Grid gaps
- Shared-media grid: 138 px cells with 6 px gaps and 3 px edge inset, square
  corners; album mosaic: 2 px gaps; story grid: 1 px padding + 2 px.
  Captures: `19-shared-media`, `05b-albums`.
- Rule: one media-grid gap (official media grid: 3 columns,
  `SharedConfig.mediaColumnsCount`, SC:365; gap n/r).

### 2.14 Icon sizes
- 12 (muted), 14 (status ticks, verified), 16 (menu icons, forum chip), 20
  (profile badge), 22 (folder icon), 24 (map marker, file icon).
  Source: `style.css`, `chat_folder/icon.blp`, `shared_media.rs`.
- Rule: 16 inline with text, 24 for standalone actions.

## 3. Prioritised fix list

| # | Where | Change to |
| --- | --- | --- |
| 1 | `message_row/album.rs`, `media/mosaic_box.rs`, `message_row/media_picture.rs` | one media width rule: landscape/square `lane − 64`, portrait `0.7 · lane`, album the same width; bubble shrinks to the media |
| 2 | `message_row/bubble.rs` `MAX_WIDTH` | `min(480, lane − 80)` in private chats, `lane − 122` with avatars |
| 3 | `messagebubble { border-radius }`, `messagebubble.media mediapicture`, `mosaicbox` | 17 px / 16 px; neighbour-side corner 5 px for grouped bubbles (needs a class per group position) |
| 4 | default text sizes: message text, composer entry, menu items, settings rows | 16 px message and menu text, 18 px composer text (official 16/18 sp) |
| 5 | `messageindicators, .osd-indicator { font-size }` | 12 px |
| 6 | `message_row/mod.rs` `AVATAR_SIZE`; `chat_history.ui` header avatar; `sidebar/avatar.blp` | 42 / 42 / 52 (or 56 with the two-line preview kept) |
| 7 | `.narrow .reaction-chip`, `reactions.rs` `CHIP_GAP` | height 26–28, no vertical margins, gap 4; counter 12 px |
| 8 | `.event-row.day-divider`, `.event-row.unread-divider` | always the pill of `.event-row`; text 14 px |
| 9 | `.narrow headerbar button…` | `min-height: 44px` (bar height 56) |
| 10 | `button.scroll-to-bottom`, `.image-viewer .viewer-control`, `.image-viewer .viewer-arrow` | `min-width/min-height: 44px` in `.narrow` |
| 11 | `chatlist child .unread-count`, `.unread-mention-count`, `.unread-label` | one rule: min-height 23, min-width 23, radius full, 13 px bold, padding 0 6 |
| 12 | overlay pills (§2.4) | one class: black 40 %, padding 2 6, 12 px |
| 13 | `.chat-composer .composer-row`, `.pinned-messages-panel`, `listview.chat-history > row` | one side inset (6 px lane, or 8 px everywhere) |
| 14 | chat title / chat-list title | chat header title 18 px, subtitle 14 px; list title 16–17 px medium, preview 15–16 px |
| 15 | radii (§2.3) | inner blocks (`.link-preview`, `.code-block`, `.quote-block`, `.comments-bar`, `.view-in-chat-bar`, `.inline-keyboard-button`) to one value (bubble − 6) |
| 16 | channel bottom bar (`mute_button` container) | reserve its height instead of overlaying the list |
| 17 | `sticker.rs` `STICKER_SIZE` | `0.5 · lane`, capped at 216 |
| 18 | shared-media grid (`profile/shared_media.rs`, `media_cell.rs`) | 2 px gaps, no edge inset |
| 19 | `.message-menu-item image` | 24 px icons in the sheet, 16 px label gap |
| 20 | `.italic`, font units | make `.italic` italic; express small sizes in px on one scale (12 / 14 / 16 / 18) |
