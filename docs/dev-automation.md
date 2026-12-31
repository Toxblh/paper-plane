# Development automation bridge

Strizh's **Devel** builds ship a small in-app automation bridge that lets a
developer (or an AI assistant) drive the running client headlessly and inspect
what it renders — an *act → screenshot → inspect* loop, without a mouse or a
visible display.

It is **compiled into every build but only activated on the `Devel` profile**
(`config::PROFILE == "Devel"`); release builds register nothing.

## How it works

- `src/automation.rs` registers a set of `GAction`s on the `GApplication`.
  Because GTK automatically exports an application's action group on the session
  bus (`org.gtk.Actions`), these actions are invokable over D-Bus at the object
  path derived from the app id — `/io/github/toxblh/Strizh/Devel`.
- Actions that produce output write it to the app cache dir under
  `automation/`, which on the host is
  `~/.var/app/io.github.toxblh.Strizh.Devel/cache/automation/`:
  - `screenshot.png` — the current window, rendered via `GskRenderer`
    (works headless — no compositor screenshot tool needed).
  - `chats.txt` — `<id>\t<title>` per loaded chat.
  - `message.txt` — a message's full `getMessage` result, `Debug`-formatted
    (the same data as the "Copy Debug Entry" context-menu action).
- `build-aux/dev-drive.sh` is the host-side wrapper around `gdbus` + reading
  those artifacts.

## Running headless

```sh
# 1. Build & install the Devel flatpak.
flatpak-builder --user --install --force-clean _build_flatpak \
    build-aux/io.github.toxblh.Strizh.Devel.json

# 2. Launch it on a headless Broadway display.
build-aux/dev-drive.sh run-headless

# 3. Log in on Telegram's test data center (no real account needed).
build-aux/dev-drive.sh new-test-client
build-aux/dev-drive.sh screenshot           # verify we're at the phone screen
build-aux/dev-drive.sh phone 9996612345     # test-DC number: 99966 + DC digit + 4 digits
build-aux/dev-drive.sh code 11111           # test-DC code: the DC digit repeated 5x
# build-aux/dev-drive.sh password ...        # only if the account has 2FA

# 4. Drive & observe.
build-aux/dev-drive.sh list-chats
build-aux/dev-drive.sh open 123456789
build-aux/dev-drive.sh send 123456789 "hello from automation"
build-aux/dev-drive.sh screenshot /tmp/after-send.png
build-aux/dev-drive.sh react 123456789 987654321 👍
build-aux/dev-drive.sh describe 987654321 123456789
```

## Action reference

| Action | Parameter | Effect |
| --- | --- | --- |
| `auto-screenshot` | — | render window → `screenshot.png` |
| `auto-list-chats` | — | loaded chats → `chats.txt` |
| `auto-describe-message` | `(xx)` chat, message | full message object → `message.txt` |
| `auto-new-test-client` | — | begin a test-DC login |
| `auto-submit-phone` | `s` | submit phone number |
| `auto-submit-code` | `s` | submit login code |
| `auto-submit-password` | `s` | submit 2FA password |
| `auto-open-chat` | `x` chat | open a chat |
| `auto-send-text` | `(xs)` chat, text | send a text message |
| `auto-react` | `(xxs)` chat, message, emoji | add a reaction |
| `auto-show-proxies` | — | open the active client's proxy window |
| `auto-session-action` | `s` name | activate a parameterless action on the session view |
| `auto-action` | `(ss)` name, parameter | activate any widget action; outcome → `action.txt` |
| `auto-click` | `s` target | activate a widget found by label, title, tooltip or id; outcome → `click.txt` |
| `auto-type` | `s` text | replace the text of the focused (or first) text field; outcome → `type.txt` |
| `auto-dump-ui` | — | visible widget tree of the topmost dialog → `ui.txt` |
| `auto-back` | — | pop one page of the topmost navigation view |
| `auto-scroll-top` | `d` pixels | scroll the content of the topmost dialog |
| `auto-scroll-by` | `d` pixels | scroll the open chat (negative = older) |
| `auto-close-dialogs` | — | close every popover, `AdwDialog` and secondary window |
| `auto-user-info` | `x` chat | open a chat's profile window |
| `auto-message-menu` | `x` message | open the context menu of an on-screen message |
| `auto-screenshot-popover` | — | render the open popover → `popover.png` |
| `auto-resize` | `(ii)` width, height | give every window this logical size, now and later → `resize.txt` |
| `auto-measure` | — | what does not fit a phone on the topmost surface → `measure.txt` |
| `auto-long-press` | `s` target | replay a touch long press on a widget → `longpress.txt`; a message is pressed in the middle of its bubble |
| `auto-double-click` | `s` message | replay a double click on a message of the open chat → `doubleclick.txt` |
| `auto-secondary-click` | `s` message | replay a right click on a message → `secondaryclick.txt` (message rows have no button-3 gesture of their own, so this reports what it found) |
| `auto-bench` | `(dd)` px/s, seconds | frame statistics of the main window while the open chat scrolls at that speed (negative = older first, turns at the ends); `0` only counts frames; also the main thread's work per frame (`work_ms`) and CPU time → `bench.txt` |
| `auto-bench-seen` | `(ddd)` px/s, seconds, span px | the same, turning round every span: back and forth over content already shown; the first pass is not counted → `bench.txt` |
| `auto-bench-list` | `(dd)` px/s, seconds | the same while the chat list on screen scrolls → `bench.txt` |
| `auto-window` | `s` verb | `close`, `hide`, `minimize` or `present` the main window → `window.txt` |

`auto-click` with `message:ID` opens that message in the media viewer.
`auto-message-menu` goes the way a click does (`MessageMenu::rebind`, then
`present_for` on the message's `MessageBase`): parenting the shared menu to
the row itself crashes when the row is finalised.

`startup.txt` is written once per run: milliseconds from the bridge set-up
to the first frame of the main window and to the first mapped chat row.

A screenshot is taken in the `after-paint` of the next frame. Between
`queue_draw` and that frame a widget has no render node, and the header snow
redraws 25 times a second, so a capture at any other moment is empty when the
frame clock is slow (macOS drops it to about 5 Hz while the window is not on
an active display).

## Reaching any screen

Four generic actions cover navigation, so a new screen needs no bridge action
of its own.

**`auto-action`** runs a widget action by its full name. The parameter is the
action target in GVariant text form, or an empty string for none:

```sh
build-aux/dev-drive.sh action session.show-preferences
build-aux/dev-drive.sh action-s preferences.open-page privacy      # 'privacy'
build-aux/dev-drive.sh action-x session.show-gifts 2               # int64 2
build-aux/dev-drive.sh action-xx session.open-story 2 1            # (int64 2, int64 1)
build-aux/dev-drive.sh action chat-history.view-info
build-aux/dev-drive.sh action session.open-story "(int64 2, int32 1)"   # any other signature
```

The action is looked up from the topmost popover or dialog first, then in the
top window, then in the main window; the first visible widget that knows the
name runs it. Actions whose owner is not on screen (a row action of a list
that is not shown) cannot be reached this way. `action.txt` says which widget
ran it, or that none did, and the driver exits non-zero in that case. A
disabled action still reports `ok` and does nothing (GTK does not tell the two
apart): `session.show-saved-topics`, for one, is enabled only while the Saved
Messages chat is open.

**`auto-click`** activates what a person would click. The target is matched,
ignoring case, against each visible widget's Blueprint id, label text, row
title, page title and tooltip — an exact match first, otherwise "contains".
Append `#N` for the N-th match. The match need not be the clickable widget
itself: the nearest enclosing button, list row, grid item, switch or check
button is activated. Only the topmost surface is searched (an open popover,
else the topmost `AdwDialog`, else the top window), which is what makes
sub-pages reachable:

```sh
build-aux/dev-drive.sh action session.show-preferences
build-aux/dev-drive.sh click "Privacy and Security"
build-aux/dev-drive.sh click "Blocked Users"
build-aux/dev-drive.sh screenshot docs/screens/demo/blocked.png
build-aux/dev-drive.sh back            # one page up
build-aux/dev-drive.sh close-dialogs   # back to the bare main window
```

When nothing matches, `click.txt` lists every string that was visible. A widget
that reacts to a raw click only (no button, row or action behind it) gets
"pressed" and "released" replayed on its click gestures, which is how the
sticker picker opens: `build-aux/dev-drive.sh click emoji_button`. Handlers
that read the pointer position or the event itself see none.

**`auto-dump-ui`** (`dev-drive.sh ui`) prints the same strings as an indented
tree with widget types. It is the quick way to find a click target and to
check what a screen shows without opening the screenshot.

**`auto-close-dialogs`** returns to the main window, so screens can be visited
one after another in a single run.

`auto-screenshot` renders the top window: a secondary window (profile,
contacts, preferences) when one is open, otherwise the main window with any
`AdwDialog` on it. Popovers live on their own surface and are not part of that
picture; `auto-screenshot-popover` (`dev-drive.sh popover-shot`) captures the
open one.

## Phone-size checks

Three actions turn the bridge into a phone test bench (Phosh on a PinePhone
Pro gives the app about 360×673 logical pixels, 360×400 with the on-screen
keyboard up; a OnePlus 6T about 432×889).

```sh
build-aux/dev-drive.sh resize 360 673     # prints what each window got and its minimum size
build-aux/dev-drive.sh open 2
build-aux/dev-drive.sh measure            # findings for the topmost popover, dialog or window
build-aux/dev-drive.sh long-press message:1063256064   # the touch way to the message menu
build-aux/dev-drive.sh long-press "Weekend Hikers"     # ... and to a chat row's menu
build-aux/dev-drive.sh resize 0 0         # new windows keep their own size again
```

**`auto-resize`** sets the size of every open window and of each window
opened later, as a phone shell that maximises everything does. A window whose
minimum size is larger keeps that size: `resize.txt` then starts with
`error: other size` and lists, under the window, the chain of widgets with the
largest minimum width down to the one that forces it. While a size is set the
bridge also makes the rest of the picture match a Linux phone: text is laid
out at 96 dpi (macOS defaults to 72, which shrinks every label and moves the
`sp` breakpoints from 560 px to 420 px), and header bars outside dialogs draw
no window buttons (a phone shell has none; macOS would keep room for its own).

**`auto-measure`** walks the topmost surface and writes one line per finding,
equal lines counted (`(xN)`):

| Line | Meaning |
| --- | --- |
| `[past-edge] x A..B of W` | allocated outside the surface; only the outermost such widget is listed |
| `[min-width] N > W` | the innermost widget whose minimum width is above the surface width |
| `[scrolls-sideways] content N in M` | a scrolled window whose content is wider than it |
| `[small-target] WxH` | a button, switch, row or click-gesture widget under 44×44 (border box) |
| `[ellipsized]` | a label that is cut with an ellipsis |
| `[popover-larger-than-window]` | the open popover does not fit the window |

Each line ends with the widget (type, id, text) and `in` its nearest named or
application-defined ancestors. Overlay scrollbars show up as a `GtkGizmo`
a few pixels past the edge; that one is harmless.

**`auto-long-press`** finds the widget as `auto-click` does (`message:ID` for a
message of the open chat) and emits `pressed` on the first `GtkGestureLongPress`
on it, inside it or on an ancestor. When there is none, `longpress.txt` names
the widgets nearby that react to the secondary button only, which is the list
of menus a phone user cannot open.

`auto-open-chat` reveals the chat page as a tap on the chat row does, so on
the collapsed layout the chat is shown, not the list. `navigation.pop`
(`dev-drive.sh action navigation.pop`) goes back to the list.

The findings of the last full pass are in `docs/MOBILE-AUDIT.md`, the
screenshots in `docs/screens/mobile/`.

## Demo mode

`PAPER_PLANE_DEMO=1` replaces TDLib with an in-process account made of
fixtures (`src/demo/`), so every screen has content without a login or a
network. On macOS:

```sh
PAPER_PLANE_DEMO=1 build-aux/dev-run-mac.sh start
source /tmp/pp-dev/env
build-aux/dev-drive.sh list-chats
build-aux/dev-drive.sh open 5                    # the chat with every media type
build-aux/dev-drive.sh screenshot /tmp/media.png
build-aux/dev-run-mac.sh stop
```

The fixture world: ten users (Alice Freeman, Boris Ivanov, Chen Wei, Daria
Sokolova, Emma Larsen, Farid Karimov, Grace Okafor, a bot, a blocked account
and the own one), a group (`-1000000000100`), a channel (`-1000000000101`)
with a comment thread, a basic group (`-200`), Saved Messages with three
topics, two chat folders, stories, a sticker set, calls, scheduled messages.
Chat ids of private chats are the user ids 2–7.

What a request gets, in order: a fixture handler; `ok` for functions that
only acknowledge; an empty list for a fixed set of read-only functions; error
404 "Not available in demo mode" for the rest. Sent messages, edits,
deletions, reactions, poll votes, pins, drafts and read state are applied to
the world and announced with the updates TDLib would send. Every reply is
checked against `vendor/tdlib-rs/tl/api.tl` before it is delivered; a fixture
that does not fit is logged as `Demo mode: bad reply to …` and answered as
error 500 instead of crashing the app.

More of the world, added for the visual tour (`src/demo/extras.rs`):

| Chat | Id | Shows |
| --- | --- | --- |
| Mystery Caller | `11` | unknown user: action bar (Block / Add to Contacts), pattern + gradient background, 2 unread |
| Boris Ivanov | `3` | wallpaper image as the chat background |
| Weekend Hikers | `-1000000000100` | non-anonymous poll with voters, 3 unread mentions and 2 unread reactions (jump buttons with counters), send-as (own account, the group, the channel) |
| Demo News | `-1000000000101` | sponsored message |
| Farid Karimov | `8` | `pre` blocks with a language (Rust, Python) and without, three voice notes: transcription ready, pending, none |
| Grace Okafor | `9` | six GIFs, two TGS stickers, a video |
| Hugo Archive | `12` | 2000 text messages |
| Lena Latecomer | `15` | 700 messages, some of which change height shortly after they were loaded: late link previews, photos and albums that change, reactions, edits (`src/demo/late.rs`; for the history list's position keeping) |
| Emma Emoji 🌸 | `16` | 300 messages of standard emoji in text (skin tones, joiner sequences, flags, keycaps, one sequence without a Telegram picture), in reply headers, the pinned bar, the chat title and as reactions (`src/demo/emoji.rs`; for the cost and look of Telegram's emoji pictures) |
| Emma Larsen (secret) | `-1999999992999` | ready secret chat, auto-delete 1 day, a self-destructing photo and an expired one |
| Trail Builders | `-1000000000103` | forum supergroup: General, a pinned topic with unread, one more, a closed one |
| Climbing Club | `-1000000000104` | supergroup as a plain member (no pin right, others' messages cannot be deleted) |
| Trail Diary | `-1000000000105` | channel as its owner |
| Hut Wardens | `-1000000000106` | channel as an admin who posts, edits and deletes |
| Quiz Bot | `17` | a bot nothing was written to yet: the "Start" bar instead of the composer |
| Chen Wei | `4` | ends with a message that failed to send and one still being sent |

`getMessageProperties` is answered from the account's standing in the chat
(`src/demo/roles.rs`), so the menus differ by role as they do on a real
account: Weekend Hikers is a group as an admin, Demo News a channel as a
subscriber, Book Club a basic group as a member.

Also answered: the payment form of the invoice, `createCall` (a call that
keeps ringing), poll voters, close friends, the default auto-delete time, the
recovery e-mail address, `recognizeSpeech`.

`build-aux/dev-drive.sh demo-media [DIR]` makes the files that cannot be
drawn in Rust (GIF and video clips with `ffmpeg`, two `.tgs`, a `.tgv`
pattern) in the demo media directory; without them those messages show their
thumbnails and stay "not downloaded".

Environment variables read by the fixtures:

| Variable | Effect |
| --- | --- |
| `PAPER_PLANE_DEMO_CONNECTION=connecting\|updating\|waiting\|proxy` | stop the start-up `updateConnectionState` sequence at that state (default: Connecting, Updating, Ready) |
| `PAPER_PLANE_DEMO_PROMPTS=session,suggest,notify` (or `all`) | send `updateUnconfirmedSession`, `updateSuggestedActions` (check password, archive and mute) and one `updateServiceNotification` at start-up |

Not in the world: saved-messages tags (the client ignores
`updateSavedMessagesTags`), posting a story (the flow starts with the system
file chooser), a forward header on forwarded messages.

Reference screenshots made this way are in `docs/screens/demo/` (plus
`demo-dark/`, `demo-hc/`); the findings of the last tour are in
`docs/VISUAL-REPORT.md`.

## Test data center

Telegram's test DC accepts synthetic phone numbers of the form `99966X YYYY`
where `X` is the DC id (1–3) and `YYYY` is arbitrary; the login code is the DC
digit repeated five times (e.g. DC 1 → `11111`). This lets the login flow run
fully unattended against isolated infrastructure, never touching a real account.
