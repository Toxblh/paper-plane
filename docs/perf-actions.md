# What the actions other than scrolling cost per frame

Opening a chat, going back, the emoji panel, the message menu, typing,
sending, an incoming message, the profile, the settings, the picture viewer.
The target is the one of [perf-scroll-frame.md](perf-scroll-frame.md): the
whole frame within 4 ms, counted as the number of frames over it and the
worst one.

**Every number here is from a Mac** (demo mode, a 432×889 window, GL
renderer), not from the phone. The Mac is some ten times faster per core, so
the aim there was 1 ms of our own work per frame, and what is given is CPU
time of the main-loop turn, the least and the median of several repeats: the
machine was loaded by other builds and wall time was noise. The GTK was
4.24.2 with `build-aux/patches/gtk` 0002 (4.24), 0004–0007 applied, as on the
phone; with the stock GTK each menu or panel also recomputed the style of
some 700 nodes of the history rows (what 0005 removes), which hid everything
else.

## How it is measured

- `PAPER_PLANE_FRAME_LOG=<ms>` (`src/utils/frame_log.rs`): one line for every
  main-loop turn longer than that, with its CPU time, the phases of the frame
  in it (update, layout, paint, after), named spans of our code and counters.
  `0` logs every turn. With a GTK that exports `pp_gtk_css_counters` (a
  measuring build only) it adds the style nodes visited / computed.
- `PAPER_PLANE_DEMO_ECHO=<ms>`: in demo mode the other side of a private chat
  answers a sent message after that long, for the "incoming message" frame.
- `content.dev-open-media` (Devel builds, int64 message id) opens the viewer
  on a message, for `dev-drive.sh action`.

## Table (warm: the action repeated; CPU ms of the worst turn, min–median)

| Action | turns > 4 ms before | worst before | turns > 4 ms after | worst after | what it was |
| --- | --- | --- | --- | --- | --- |
| message menu open (15 s after the last one) | 3 | 22–228 (69–72 median) | 1 | 10.8–13 | shader programs compiled again: `gtk/0010` |
| message menu open (at once again) | 1 | 4.0–4.8 | 0 | 2.2–2.6 | sheet and rows built and styled anew: kept |
| message menu close | 0 | 2.4 | 0 | 1.9 | |
| settings open | 4 | 8.8–9.0 | 1 | 5.5 | dialog built and styled four times: kept |
| settings close | 2 | 4.3–5.2 | not counted | | styles computed 153 → 50 |
| picture viewer open | 15 | 4.7–6.2 | 0 | 2.7–2.9 | labels rasterised at a new scale in each frame |
| picture viewer close | 0 | 0.8 | 0 | 0.9 | |
| emoji panel, first open | 3 | 8.8–12 outside the frame | 2 | 2.0 outside, 12.7 first frame | page built in a quiet moment; rows still made at first layout |
| emoji panel open / tabs / close (warm) | 0–1 | 0–4.3 | 0 | 2.5–3 | |
| type a character, a second line | 0 | 1.6–1.7 | 0 | same | nothing to do |
| send | 0 | 2.8–3.0 | 0 | same | nothing to do |
| incoming message at the bottom | 1 | 5.1–6.2 | 0–1 | 3.3–6.9 | not changed: paint of the new row in the first frame after an idle |
| open a text chat | 1 | 3.3–4.1 | | not changed | rows |
| open a group / a channel of pictures | 5 / 3 | 11–14 | | not changed | rows: layout 5–10 ms in each of 3–5 frames |
| back | 1 | 2.9–6.1 | | not changed | |
| profile open | 3 | 8.4–9.6 | | not changed | 733 styles computed, 8.7 ms of building |

In one pass over all the actions in a row (each some 25 s after its last
use, a chat just opened before the menu) the same build with every switch
below off and on gave: picture viewer 2 turns over 4 ms, worst 9.6–50 → 1,
4.9–5.1 (its first frame: 3.5 ms of layout); settings 5 turns, 61 ms of CPU
→ 1 turn, 33 ms, but that one turn stays at 21 ms, 15 of them paint (the
text of the whole dialog drawn again after GSK dropped its glyphs: the same
15 s collection, not covered by `gtk/0010`); menu 4 turns, worst 96 → 3
turns, worst 11, and those three are message rows of the chat opened a
second before, still being made (the menu's own part is the 133 styles
below).

## What was changed, with the bound first

**Message menu** (`message_menu.rs`, `message_menu_reactions.rs`). Bucket of
an open: 982 styles computed in three turns, a sheet (dialog, scroller, box)
made each time, every row removed and added. Bound: keep the sheet with its
content in it and change only the rows that differ → about 190 styles left
(the dialog entering the window). Measured: 344 → 133 computed, CPU of an
open 78 → 40 ms in total, worst turn 4.0–4.8 → 2.2–2.6 ms. Reactions keep
their buttons when the answer names the same reactions; a click before the
answer for this message has come is ignored. The content of the menu was
compared by a dump for 22 messages in four chats with the keeping on and off:
equal.

**Settings** (`session/mod.rs`, `preferences_window.rs`). The dialog is kept
by the session and shown again; closing it pops the subpages and scrolls to
the top. Styles computed by an open 1647 → 472, by a close 153 → 50; turns
over 4 ms 4 → 1. The one left (5.5 ms) is the dialog being put into the
window: a persistent sheet inside the window would remove it and was not
done (it changes how the dialog looks and closes).

**Built in quiet moments** (`session/mod.rs`, `schedule_prebuild`). 400 ms
without a frame after the session appears, the emoji page of the panel and
then the settings dialog are built, one per quiet moment (5.7 and 6.0 ms).
The first open of the panel does 2 ms outside the frame instead of 9–12. Its
first frame still makes the rows (12.7 ms, 518 styles): making them ahead
means realising a hidden list, not done.

**Picture viewer** (`media_viewer.rs`, `media/zoom_picture.rs`). The reveal
scaled the whole viewer from 96 % to 100 %. Text under a scale that changes
in every frame gets a new font and new glyphs in every frame
(`gsk_gpu_cached_glyph_lookup` → `gsk_reload_font`: 4.4 of 11 ms of the
renderer in a profile). Now only the picture is scaled, by the canvas; the
header fades in in place. Predicted about 1.5 ms of paint per frame,
measured 15 turns over 4 ms → 0, worst 6.2 → 2.9 ms, CPU of an open 80 → 35
ms. The look differs by the header not moving its 4 % (at most 8 px, while
it is nearly transparent).

**Shader programs kept** (`build-aux/patches/gtk/0010-gpu-keep-pipelines.patch`).
GSK collects every cache entry unused for 15 s, compiled programs (GL) and
pipelines (Vulkan) among them, and compiles them again in the frame that
next needs them: the first frame of a menu, a dialog or the viewer opened a
while after the last one. With the patch they live as long as the cache.
Menu opened 17 s after the last: worst frame 22–228 ms → 10.8–13 ms. The
8 ms that stay are there for any first frame after an idle (typing too) and
do not go away with `GSK_CACHE_TIMEOUT=-1`: a cold core, not a cache.
**The Vulkan half is not compiled or run** (no Vulkan on the Mac), and the
patch is not in the list of `build-phone.sh`: to be tried on the phone.

## Switches for A/B on one build

| Variable | Effect |
| --- | --- |
| `PAPER_PLANE_KEEP_OFF=<names>` or `all` | `menu`, `menu-rows`, `reactions`, `preferences`, `picker`: that thing is built anew each time, as before (`src/ui/kept.rs`). Hits and misses are counted as `keep.<name>.hit` / `.miss` in the frame log |
| `PAPER_PLANE_VIEWER_SCALE_ALL=1` | the viewer's reveal scales the header too, as before |
| `PP_GTK_PATCHES_OFF=0010` | programs are collected after 15 s, as before |

Memory: one menu sheet with at most the rows of one menu, one settings
dialog, one emoji page; each exists once per session and is dropped with it.

## Not done, and why

- **Opening a chat**: what is over 4 ms is the making and layout of message
  rows (layout 5–10 ms in each of 3–5 frames, styles of `MessageBubble`,
  `MessageLabel`, `MessageRow` computed for rows not yet mapped). The rest of
  the open (navigation, header, action bar) is under 1 ms. Rows belong to the
  history work.
- **Profile**: keeping the dialog as the settings are kept needs every page
  of it to follow its chat while hidden; not checked, so not done. Bound: 733
  styles and 8.7 ms of building per open.
- **First show of the settings**: built ahead, but the first presentation
  still styles it four times (7 turns over 3 ms).
- **A sheet that never leaves the window** for the menu: would remove the
  last 133 styles of an open.
- Formatting was not checked with the nightly rustfmt the repository uses.

## To check on the phone

- menu open and close with `PAPER_PLANE_KEEP_OFF=all` and without: frames
  over 4 ms, worst;
- the same menu 20 s after the last one, GTK with and without `gtk/0010`
  (Vulkan): the paint of the first frame;
- settings opened twice, and after visiting a subpage; emoji panel first
  open; the picture viewer with and without `PAPER_PLANE_VIEWER_SCALE_ALL=1`;
- a hitch 0.4–2 s after start from the building ahead;
- the kept sheet with touch: swipe to close, then another message; rotation
  or a width change across 560 px, where the menu moves between sheet and
  popover.
