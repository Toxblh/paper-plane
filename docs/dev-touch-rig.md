# Touch test rig

`build-aux/dev/touch-rig.sh` runs the phone build of Strizh where a real
finger can be simulated: in the Lima VM, under a headless wlroots compositor
(sway), with a multitouch touchscreen created through `uinput`. The events go
kernel → libinput → sway → `wl_touch` → GTK, the same path as on the phone, so
drag scrolling, kinetic flicks, long presses, swipes and gesture conflicts
behave as they do there. None of that can be seen with a mouse on macOS or
with the automation bridge alone (it replays signals, not touch sequences).

What it is not: the phone's shell (sway, not Phosh: no on-screen keyboard, no
top bar) and the phone's GPU (software rendering, see "Frame times").

## Parts

| Where | What |
| --- | --- |
| Mac | `build-aux/dev/touch-rig.sh`, the only thing you call |
| VM `phosh-super` (Fedora) | `seatd`, one `sway` per rig (`WLR_BACKENDS=headless,libinput`), one `uinput` touchscreen per rig (`touchd.py`, python-evdev), `grim` |
| container `pp-rig-<name>` (ALT Sisyphus, image `localhost/pp-rig`, a snapshot of the build container `pp-build`) | a session D-Bus, the app in demo mode, `gdbus` for the automation bridge |

Everything of a rig is in `~/pp-build/rig/<name>/` in the VM (`/rig` in its
container): `app.log`, `sway.log`, `home/` (the demo account's data and cache),
`prefix/` (its private copy of the build).

## Two agents at once

Each `RIG_NAME` is a complete separate rig: its own compositor, touchscreen
(sway takes only its own on its seat), container, D-Bus and copy of the build.
Pick a name once and keep it:

```sh
export RIG_NAME=sidebar        # lower-case letters and digits
```

The only shared thing is the build (one source copy and one build directory in
the VM). `touch-rig.sh build` takes the lock directory `/tmp/pp-dev/rig.lock`
on the Mac for the time of the sync + build and waits while another agent
holds it; nothing else needs a lock. `run` copies the finished build into the
rig, so a later build by somebody else does not disturb a running app. A build
includes whatever every agent has in the working tree at that moment: if it
fails in a file that is not yours, wait and build again.

Do not use `build-phone.sh deploy`/`all` for this: they install on the phone.

## A session

```sh
R=build-aux/dev/touch-rig.sh
export RIG_NAME=myname

$R image                 # once (and after packages were added to pp-build): the runtime image
$R up                    # 432x889 logical (OnePlus 6T); "$R up 360 673" for the PinePhone Pro
$R build                 # sync + build the working tree (minutes; incremental)
$R run                   # start the demo account from that build
$R shot /tmp/a.png       # what the screen shows (compositor screenshot, 2x)

$R tap 200 460                         # open the first chat
$R swipe 216 300 216 600 300 0 300     # slow drag down by 300 px, finger rests 300 ms, then lifts
$R swipe 216 300 216 500 120           # flick: 200 px in 120 ms, lifted while moving -> kinetic
$R swipe 216 400 216 700 300 400       # hold 400 ms, then drag
$R long-press 216 500 700              # opens a message menu
$R double-tap 216 500
$R swipe 300 500 120 500 200           # horizontal: swipe to reply / folder swipe
$R path 150 60 400 200 400 200 700     # L-shaped: right, then down, 150 ms per segment
$R down 216 300; $R move 216 400 200; $R shot /tmp/mid.png; $R lift   # look while the finger is down

$R drive inspect-history | grep vadj   # scroll position of the open chat
$R drive open 12                       # any dev-drive.sh command (docs/dev-automation.md)
$R drive ui
$R logs 60
$R size 360 673          # switch to the PinePhone Pro size (the window follows)
$R stop                  # stop the app;  "$R down-rig" stops the whole rig
```

Coordinates are logical pixels, (0,0) is the top left corner of the screen;
the app window fills the screen. A screenshot is at scale 2, so halve what you
measure in it.

`$R run NAME=VALUE ...` passes environment variables to the app, for example
`$R run PAPER_PLANE_SCROLL_LOG=/rig/scroll.log` (see below) or `GTK_DEBUG=...`.
`$R cat scroll.log` prints a file of the rig directory; `$R sh 'COMMAND'` runs
a command in the container with the app's environment.

## Touch commands

| Command | Finger |
| --- | --- |
| `tap X Y` | down, 60 ms, up |
| `double-tap X Y` | two taps 90 ms apart |
| `long-press X Y [MS]` | down, MS (default 700), up, no motion |
| `swipe X1 Y1 X2 Y2 MS [BEFORE [AFTER]]` | down at 1, rest BEFORE ms, move to 2 in MS ms, rest AFTER ms, up. Without AFTER the finger leaves while moving: GTK starts kinetic scrolling |
| `path MS X Y X Y ...` | down at the first point, MS ms to each next point, up |
| `down X Y`, `move X Y [MS]`, `lift` | one step each, to take screenshots or read state in between |

A mouse for a while, to check what hovering does and that a touch takes it
away again: `mouse-move X Y` plugs in an absolute pointer (on first use) and
puts it at X Y, `mouse-click` presses and releases its left button there,
`mouse-off` unplugs it, which leaves the seat touch only as before. Without
these commands the seat never has a pointer.

Motion is sent every 8 ms. One finger (slot 0); the device has five slots, so
a second finger is a small addition to `touchd.py` inside the script.

GTK's thresholds, to choose distances and times: a drag starts after 8 px, a
long press fires after 500 ms without leaving that distance, a double tap
needs both taps within 400 ms.

## Per-frame scroll log

`PAPER_PLANE_SCROLL_LOG=/rig/scroll.log` makes the open chat history write one
line per drawn frame (after the paint, so the row positions are the ones on
screen; nothing is written while nothing is drawn):

```
t_us value lower upper page n_items anchor_id anchor_y frame_gap_us prev_dy list_value
  rows realised realise_us urgent urgent_us trimmed allocated allocate_us
  update_us layout_us paint_us total_us scroll_us tick_us remeasure_us
  spares spare_us top_id top_dy
```

(one line in the file; the columns from `rows` to `spare_us` are the windowed
list's work in that frame and the frame clock's phases, see "The history
list" below.)

`value`, `lower`, `upper` and `page` are the scrolled window's adjustment, the
one the finger and the fling drive. A page of history that lands above the
reader moves `lower` (it goes negative) and leaves `value` alone; `n_items`
changes in the same frame. `list_value` is the zero-based value the list view
itself works with. `anchor_id`/`anchor_y` are the id of one message that is on
screen and the y of its top in the viewport, `prev_dy` is how far the previous
frame's anchor moved in this frame: `anchor_y + value` of one message must
stay put (within a pixel) whatever lands or is trimmed. `frame_gap_us` is the
time since the previous frame, which shows the frames that row creation made
long. `top_id`/`top_dy` are the same for the topmost message row on screen:
that is the row the reader's eye is on when something above the screen
changes its height, and the one that shows a jump the middle of the screen
does not. Read the file with `$R cat scroll.log`.

Three kinds of frame move a row without the value and are right: the chat
bottom is kept while the view is stuck to it (rows above move up when a row
grows), a new width, and a frame where `lower`, `upper` and `value` all move
by the same amount (the windowed list took a new origin, see below).

`inspect-history` on the bridge prints the list's own zero-based adjustment,
so its `value` jumps when a page lands although nothing moved on screen. Its
`on screen:` line is the rows in the viewport as `id@y+height` (`-` for a row
that is not a message), the same for both list widgets, to compare two states
or two builds.

`$R run PAPER_PLANE_HISTORY_LEGACY=1 ...` runs the same binary the old way
(the list view shares the scrolled window's adjustment, older pages of two
viewports up to 50 messages, loaded two screens ahead), for a before/after
on the same input.

## The history list

The chat history is drawn by the windowed list
(`src/ui/session/content/chat_history/history_list.rs`, geometry and its
tests in `geometry.rs`; the module documentation says how it works).
`PAPER_PLANE_HISTORY=listview` runs the same binary with the `GtkListView`
it replaced, for a before/after on the same input; that path stays for one
release.

| Variable | Default | Meaning |
| --- | --- | --- |
| `PAPER_PLANE_HISTORY` | `windowed` | `listview` for the old list |
| `PAPER_PLANE_HISTORY_IDLE` | on | rows are realised after a frame is drawn, in the time until the next is due less 1.5 ms (10 ms at most); `0`: inside the frame, with the budget below |
| `PAPER_PLANE_HISTORY_BUDGET_US` | 4000 | with `PAPER_PLANE_HISTORY_IDLE=0`: row realisation per frame, µs (the rows the viewport itself needs are not counted) |
| `PAPER_PLANE_HISTORY_CULL` | on | `0`: rows a screen away are snapshotted and placed in every frame, as before |
| `PAPER_PLANE_ROW_CACHE_PARTS` | on | `0`: a row too large for one image is drawn as it is, its parts are not marked |
| `PAPER_PLANE_BAR_CACHE` | on | `0`: the bar under the history and the cells of the chat list are drawn node by node in every frame |
| `PAPER_PLANE_AVATAR_PLAIN` | on | `0`: the pictures of the chat list's avatars are drawn by libadwaita (a scaled texture in a clipped widget: render passes of their own) |
| `PAPER_PLANE_HISTORY_CANVAS` | on | `0`: the history's rows are children of the list and each is moved in every frame; on, they are children of one canvas that a scroll frame moves as a whole |
| `PAPER_PLANE_HISTORY_PREPARE` | on | `0`: a row that comes near the view is mapped and first drawn in a frame, and marked after it has rested; on, between two frames and at once (with the canvas only) |
| `PP_GTK_PATCHES_OFF=0017` | on | with it: the canvas and scroll bar sliders are moved as any widget, and every ancestor is drawn again in every frame of a scroll |
| `PP_GTK_LIVE_COUNT` | off | `N`: after every N moves of such widgets, a line `pp-live moved=… no-node=… widget-drawn=… parent-drawn=… not-found=… left-bounds=…` on stderr |
| `PAPER_PLANE_HISTORY_POOL_OTHER` | on | `0`: the spacer row is dropped when it leaves the window and made anew (each changes the canvas' children: 20–26 ms of style validation on the phone) |
| `PAPER_PLANE_HISTORY_KEEP` | on | `0`: a row that leaves the band the canvas draws is unmapped, and drawn and imaged anew when the view comes back |
| `PAPER_PLANE_HISTORY_BAKE` | on | `0`: the image of a marked row is made in the frame that first shows it, and rows are not marked in a fling (needs GTK patch 0019) |
| `PAPER_PLANE_HISTORY_SETTLE` | on | `0`: the frame after a row was bound validates its styles and lays out from the window down (needs GTK patch 0020) |
| `PAPER_PLANE_HISTORY_BAND` | on | `0`: one row a turn is made ready between frames, and a frame maps rows a screen ahead itself |
| `PP_GTK_PATCHES_OFF=0019,0020` | on | with it: no images between frames, no settling of a row |
| `PAPER_PLANE_HISTORY_DRAW_STOP` | on | `0`: a kept row that is unmapped asks the canvas to draw again (needs GTK patch 0021) |
| `PP_GTK_PATCHES_OFF=0021,0022` | on | with it: a row allocated while unmapped redraws its parent; a focus move restyles the window |
| `PAPER_PLANE_HISTORY_EXTEND` | on | `0`: a scroll to a row just past the realised window starts a new window (every row on screen bound again), as a send did |
| `PAPER_PLANE_HISTORY_OPEN_FILL` | on | `0`: a new window binds every row of the screen in its first frame |
| `PP_GTK_PATCHES_OFF=0023` | on | with it: a style change marks and visits everything below and after the node. `PP_GTK_STYLE_CHECK=1` (`2`: every node) prints `pp-style-check nodes= differ= pending=` per validation, comparing with the old walk |
| `PP_GTK_PATCHES_OFF=0024` | on | with it: a list destroys the rows it lets go. `PP_GTK_ROW_POOL=N`: size of the pool (48) |
| `PP_GTK_PATCHES_OFF=0025` | on | with it: the image cache sums all entries at every eviction |
| `PAPER_PLANE_SLIDE_IMAGE` | on | `0`: the two pages of the session are drawn whole in every frame of a transition (needs GTK patch 0026; `PP_GTK_PATCHES_OFF=0026` does the same) |
| `PAPER_PLANE_SEARCH_FILL_STEP` | 3 | places the search results get in one turn between frames; `0`: 24 at once and the rest two frames later |
| `PP_GTK_OFFSCREEN_TRACE` | off | `N`: every N nodes drawn into an image of their own, a line `pp-offscreen Type=count/size … marked: image= made= drawn=` (GTK patch 0027); `PP_GTK_OFFSCREEN_DUMP=N`: who asked and the node, for N small ones |
| `PAPER_PLANE_HISTORY_POOL_TTL` | 10 | seconds the rows of a left chat are kept for the next one; `0`: for good (not the default: a reopened chat then gave a GTK critical and a 100 ms frame) |
| `PAPER_PLANE_HISTORY_WARM` | on | 72 message rows are made between frames after start, before any chat is open; `0`: none |
| `PP_GTK_PATCHES_OFF=0028` | on | small mask nodes (symbolic icons) are drawn into an image at every draw, as before GTK patch 0028 |
| `PAPER_PLANE_SIDEBAR_OFF=bake-ahead` | on | with it: a chat list cell drawn ahead gets its image in the frame that first shows it |
| `PP_GTK_DRAW_TRACE` | off | `N` (with `PAPER_PLANE_HISTORY_FRAME_LOG`): every N draws of the history canvas a line `pp-draw-trace Type=count …`, who asked (GTK patch 0021) |
| `PAPER_PLANE_HISTORY_FRAME_LOG` | off | `1`: lines `pp-hist t=… layout_us=… placed=… shown=… hidden=… canvas_draws=… canvas_us=… row_draws=kept/lost/new/same row_us=…` for frames in which the history did more than move, `pp-children t=… new\|unparent-other\|unparent-full\|rest\|wake`, and from a bench `pp-work t=… us=… update_us=… layout_us=…` for frames over 4 ms; `pp-model … changed\|seed` for what the model did and `pp-row … pooled= create_us= bind_us= measure_us= content=` for every row made ready |
| `PP_GTK_FRAME_SLOW` | off | `US` (with `PP_GTK_FRAME_TIMES`): a line `pp-frame-slow …` with the stages of every frame drawn for longer (GTK patch 0018) |
| `PAPER_PLANE_HISTORY_AHEAD` | 4 | screens of rows kept realised on each side of the viewport |
| `PAPER_PLANE_HISTORY_SPARES` | on | `0`: no hidden resting rows and no rows made ahead while the view rests (to measure what they give) |
| `PAPER_PLANE_HISTORY_COST_LOG` | | a file with one line per realised row: `kind pooled|new create_us bind_us measure_us` |

Things to know when a scroll log or a bug looks odd:

- The scrolled window's `value` is in content coordinates that stay put
  while rows come and go: `lower` goes negative as older rows are realised
  and nothing on screen moves. One second after the view came to rest with
  no finger down, the origin is moved so that `value` is 0 again. This is
  for GTK's kinetic scrolling (4.24): past an edge it clamps a position
  relative to where the fling began with the absolute bounds, which is only
  right when 0 is inside the range. With the chat bottom at a negative
  value, a drag past the bottom threw the view up by most of the range. A
  fling that goes on for longer than the rows behind it are kept and then
  hits the end of the history before any rest can still meet this.
- Rows within one screen of the viewport are mapped although not seen:
  a mapped row loads its media, so a photo, a cover or a link preview has
  its final height before it scrolls in. When a row above or over the top
  edge does change height later, the top visible row stays where it is;
  a row that fills the screen keeps its top.
- A programmatic scroll (a sent message, the jump buttons, a jump to a
  message) stops a running fling first; otherwise the fling's next tick
  would take the view back.

The demo chat "Lena Latecomer" (`open 15`, `src/demo/late.rs`, 700 messages)
is for this: 0.3–1.8 s after a page was served, some of its messages change
as they do on a real account. A link preview with a photo arrives, a photo
changes between wide and tall, an album gets another member, reactions are
added, a short text is edited into a long one. Scroll it in both directions
with the scroll log on: `top_dy` must stay within a pixel outside the three
kinds of frame above.

## Per-touch frame log

`PAPER_PLANE_TOUCH_LOG=/rig/touch.log` writes one line for every frame that
follows input in the main window:

```
t_ms update_us layout_us paint_us begin update end other
```

`update_us` is the frame clock's update phase, which is the tick callbacks
and GTK's style validation; `layout_us` and `paint_us` are the two phases
after it. The last four are how many touch-begin, touch-update, touch-end and
other input events came since the previous line, so a line with `begin` > 0
is the frame of a touch-down and one with `end` > 0 that of a lift. This is
the number to watch for "what does one touch cost": see
[perf-style-validation.md](perf-style-validation.md).

## A slower CPU

The phone's cores are several times slower than the VM's. To see what a
change does when time is short, cap the rig container's CPU with cgroup v2
after the app has started (in the VM; 1000 of every 5000 µs is a fifth of
one core, `max 100000` takes the cap away):

```sh
f=/sys/fs/cgroup$(podman inspect pp-rig-$RIG_NAME -f '{{.State.CgroupPath}}')/cpu.max
echo "1000 5000" > $f
```

The cap is a duty cycle, not a slower clock: work shorter than the 1 ms
slice runs at full speed and is then sometimes hit by a 4 ms pause. So
medians of short work do not move; compare means and the long tail, and the
stall profiler's totals.

## Frame times

The VM has no GPU. The app draws with `GSK_RENDERER=cairo` (set `RIG_GSK=ngl`
before `run` for llvmpipe) into a 864x1778 buffer, which costs far more per
frame than the phone's GPU does and nothing like it in proportion. Use frame
times from the rig to compare two builds on the rig, not as phone numbers.

## Troubleshooting

- `touchscreen seen by sway: NO` after `up`: `down-rig`, then `up` again (the
  compositor must start after the device exists).
- `the app exited` on `run`: the log is printed; a build that another agent
  left half-installed gives a missing resource — `build` again.
- A tap does nothing: take a `shot`; a dialog or popover may be on top
  (`$R drive close-dialogs`).
- After the VM restarts: `up` again (seatd, sway and the touchscreen are not
  services).
- `up` with another rig already running: seatd gives a seat to one compositor
  at a time, so `up` starts one more seatd for this rig when sway is refused
  the seat, and `down-rig` stops it again.
