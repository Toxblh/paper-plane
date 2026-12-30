# Touch test rig

`build-aux/dev/touch-rig.sh` runs the phone build of Paper Plane where a real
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
```

`value`, `lower`, `upper` and `page` are the scrolled window's adjustment, the
one the finger and the fling drive. A page of history that lands above the
reader moves `lower` (it goes negative) and leaves `value` alone; `n_items`
changes in the same frame. `list_value` is the zero-based value the list view
itself works with. `anchor_id`/`anchor_y` are the id of one message that is on
screen and the y of its top in the viewport, `prev_dy` is how far the previous
frame's anchor moved in this frame: `anchor_y + value` of one message must
stay put (within a pixel) whatever lands or is trimmed. `frame_gap_us` is the
time since the previous frame, which shows the frames that row creation made
long. Read the file with `$R cat scroll.log`.

`inspect-history` on the bridge prints the list's own zero-based adjustment,
so its `value` jumps when a page lands although nothing moved on screen.

`$R run PAPER_PLANE_HISTORY_LEGACY=1 ...` runs the same binary the old way
(the list view shares the scrolled window's adjustment, older pages of two
viewports up to 50 messages, loaded two screens ahead), for a before/after
on the same input.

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
