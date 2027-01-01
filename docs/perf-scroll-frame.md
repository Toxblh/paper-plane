# What a scroll frame costs on the phone

Measured 2026-12-30/31 on a OnePlus 6T (SDM845, freedreno/turnip Vulkan,
GTK 4.24.2, scale 2.5), demo mode. The goal was main-thread work per frame
at p95 ≤ 5 ms. It is not reached; this is what was found on the way, what
was taken away, and what is left.

## How it was measured

The phone was locked the whole time, and a locked Phosh draws no frames of
an app. Nothing was unlocked. Instead the demo instance ran in a second,
headless compositor on the phone, with the screen's geometry:

```sh
# on the phone; phoc.ini: [output:HEADLESS-1] mode = 1080x2222, scale = 2.5
WLR_BACKENDS=headless WLR_RENDER_DRM_DEVICE=/dev/dri/renderD128 WAYLAND_DISPLAY= \
    phoc -C phoc.ini -E "PAPER_PLANE_ALWAYS_ACTIVE=1 $PREFIX/bin/strizh-run --demo"
build-aux/dev-drive.sh open -1000000000102     # or 12
build-aux/dev-drive.sh bench -1500 15          # chat history, px/s, seconds
build-aux/dev-drive.sh bench-list 1500 10      # chat list (select "All chats" first)
```

So: the phone's CPU, the phone's GPU and driver (`GskVulkanRenderer`,
surface 432×888 at 2.5), but a headless output without vsync from a panel,
and a scroll driven by the bench action, not by a finger. `work_ms` in the
bench output is the time from the frame clock's before-paint to its
after-paint (update, layout, paint, and the renderer's submit), per frame.
Every number is from the second pass over a chat (the first one warms the
caches), two to four runs each; runs differ by about ±0.1 ms in the mean.

The real and the demo instance share one application id, so this cannot run
next to a user's instance.

Stacks: `perf record -F 2999 -e cpu-clock:u --call-graph fp -t <pid>`
(user space only: `perf_event_paranoid` is 2, so time in the kernel is not
in the buckets), driver symbols from the distro's debuginfo package.

## Buckets

Picture channel (demo chat "Picture News"), −1500 px/s over content not seen
before, 8.7 ms of main-thread CPU per frame under perf. About 470 render
nodes a frame, 90–130 of them text with 2500–4000 glyphs, about 50 textures.

| Bucket | Share | ms per frame |
| --- | --- | --- |
| GSK renderer, building the frame (node processing) | 25.4 % | 2.2 |
| – glyph nodes | 14.7 % | 1.3 |
| – of that, font reload for glyphs without ink | 5.2 % | 0.45 |
| – texture-scale nodes drawn through an offscreen | 3.7 % | 0.3 |
| GSK renderer, Vulkan submit | 25.5 % | 2.2 |
| – draw calls in the driver (bind pipeline 6.0 %, draw 4.3 %) | 11.8 % | 1.0 |
| – texture upload (RGB → RGBX through floats 7.2 %) | 7.5 % | 0.65 |
| – render pass begin, end, clear | 4.7 % | 0.4 |
| Snapshot (widgets → render nodes) | 5.9 % | 0.5 |
| Update: the history list realising and placing rows | 16.7 % | 1.45 |
| – of that, label measure (HarfBuzz 4.9 %) | 8.7 % | 0.75 |
| Layout | 6.3 % | 0.55 |
| CSS validation | 2.2 % | 0.2 |
| Outside the frame (sources, timers, TDLib replies) | ~10 % | 0.9 |

The frames longer than 10 ms (152 of 784 in 15 s) are another mix: row
realisation 26 %, label measure 19.8 %, texture upload 15.8 %, static style
computation 10.9 %, object and template construction 9.7 %. That is what
p95 is made of: a frame in which rows with photos appear.

Text chat (demo chat 12): history list 27.4 %, label measure 12.8 %
(HarfBuzz 8.6 %), allocation 11.4 %, GSK renderer 21.4 %, CSS validation
6.1 %, static style computation 5.7 %, snapshot 5.9 %.

## Levers: predicted and measured

Work per frame in the picture channel, mean, phone headless.

| Lever | Predicted | Measured | Where |
| --- | --- | --- | --- |
| Glyphs without ink get a cache entry | −0.45 ms | about −0.6 ms (with the next: 8.12 → 7.49); chat list −1.7 ms | GTK patch `0006` |
| RGB → RGBX upload without floats | −0.6 ms | −0.4 ms mean, p95 about 30 → 26 ms | GTK patch `0007` |
| Plain texture nodes where the texture already has the size of its box | −0.5…0.7 ms | −0.4 ms on the system's GTK (8.55 → 8.12), −0.6 ms on the patched one | app, `append_texture_fitted` |
| Bind a Vulkan pipeline once | −0.35 ms | 0 | not kept |
| Change flags recomputed in validation | 0 in a scroll | 0 | GTK patch `0005` (per touch, see [perf-style-validation.md](perf-style-validation.md)) |

Why the pipeline lever failed: the prediction counted every bind as
avoidable. GSK already merges neighbouring ops of one pipeline into one
draw, so the binds that are left are between different pipelines.

The texture lever: a `GskTextureScaleNode` at a fractional scale is drawn
by GTK 4.24 into an offscreen of its own first and then sampled, on every
frame. The emoji, the pattern tile and the wallpaper used such nodes for a
texture that is already made at the size of its box, where a plain texture
node is the same picture. `PAPER_PLANE_SCALED_TEXTURES=1` gives the old
nodes back. This was concluded from the GTK source and the measured gain;
the picture was not compared by eye on a screen.

## Result

Work per frame, phone headless, ms:

| Scenario | | mean | p50 | p95 |
| --- | --- | --- | --- | --- |
| Picture channel, −1500 px/s | before (system GTK, old nodes) | 8.55 | 5.37 | ~30 |
| | system GTK, new nodes | 8.1 | 4.6 | ~31 |
| | after (patched GTK, new nodes) | 7.4 | 4.4 | ~26 |
| Text chat, −1500 px/s | before | 9.72 | 7.24 | 20.0 |
| | after | 9.83 | 7.23 | 20.2 |
| Chat list, 1500 px/s | before | 8.28 | 8.05 | 10.6 |
| | after | 6.49 | 6.28 | 8.75 |

The "after" rows were taken again with the build that
`PP_PATCHED_GTK=1 build-aux/dev/build-phone.sh gtk` and `deploy` put on the
phone (`lib/patched` in the process's maps), alternating with
`PP_SYSTEM_GTK=1`: the same within the run-to-run spread. During that
second series the locked phone suspended about twice a minute, and a run
that a suspend fell into has one frame of about 460 ms; such a run's mean
is not used, its p50 and p95 are as in the others.

The bench scrolls over content that was never shown, at a speed a finger
reaches only in a fling, so every frame realises rows. In the real session
the journal's frame statistics for ordinary chat scrolling were p50 4.0 ms,
p95 8.1 ms before any of this.

## What is left

- Realising a message row: construction from the template, the first style
  computation of its nodes, three Pango layouts per label (natural width,
  minimum width, height for the width given). In the text chat this is over
  half of the frame. The message label already bounds the minimum width with
  `width-chars`, so the "layout at width 0" cost of `WORD_CHAR` labels is
  not what is left there. Making rows ahead of the frame that shows them,
  in idle time, is the shape that would move p95; it was not tried.
- Uploading a photo is still a copy on the main thread in the frame that
  first shows it (now without the float conversion). Decoding to four bytes
  a pixel in the app would give the same without a patched GTK, at the price
  of a third more memory in the decoded cache.
- The driver's cost per draw call (pipeline bind and draw, about 1 ms a
  frame) is proportional to the number of pipeline changes: fewer kinds of
  node in a row is the only lever found.

## Second round: the frame at finger speed, and a 4 ms budget

The new measure is a frame of at most 4 ms (a 240 Hz display), counted as
frames over it. The bench got a second mode, `bench-seen SPEED SECONDS SPAN`:
back and forth over content that was shown before, at 600 px/s over 2400 px
here, because that is what a finger does most; `bench` stays the fling over
content never shown. Both print `work_over_4ms` with the part of the frame
that took most of it, and the journal's frame statistics have the same
counter per page kind (`over4=N (before-draw:… draw:…)`). These runs held a
wake lock, so no frame has a suspend in it; the numbers are a little higher
than in the first round for the same build.

What a frame is made of at finger speed (perf, phone headless): the
renderer. Picture channel: GSK 67 % of the main thread (2.8 of 4.1 ms),
snapshot 11 %, layout 5 %. Text chat: GSK 47 %, snapshot 11 %, layout 11 %,
the history list 7 %. No row is made in such a frame: the list keeps rows
for six screens and has four realised ahead. So the frame scales with what
is on screen (rows, glyphs, pictures), not with the chat, and the only
thing that makes it cheaper is not drawing a row again that has only moved.

| Lever | Predicted | Measured |
| --- | --- | --- |
| A row that only moves is one image (GTK patch `0008` and the mark in the history list) | renderer share minus what a few quads cost: −1.9 ms picture channel, −1.5 ms text chat | p50 −1.0 ms and −1.3 ms; p95 −1.7 ms and −1.0 ms |
| Freed GPU memory is kept (GTK patch `0009`) | none made | picture channel fling: frames over 16.7 ms 74 → 59 |
| Row images made by the app in idle time (`render_texture`) | the same as the first | picture channel −1.3 ms p50, text chat worse: the call waits for the GPU (6 ms a text row, 30–40 ms a photo row). Not kept |

Why the first lever gave less than predicted: the frame that first shows a
marked row draws it into its image and then draws the image, and the rows
are remade by GTK whenever they are mapped again (GTK drops the render
nodes of a widget that is unmapped), so every row that comes back within a
screen of the viewport is drawn into an image once more.

Work per frame, phone headless, before (GTK with `0001`–`0007`) and after
(`0008`, `0009` and the row marks), one run each:

| Scenario | | p50 | p95 | max | over 16.7 ms | over 4 ms |
| --- | --- | --- | --- | --- | --- | --- |
| Picture channel, finger speed | before | 4.35 | 6.86 | 14.9 | 0 of 593 | 408 |
| | after | 3.39 | 5.13 | 34.8 | 3 of 589 | 157 |
| Picture channel, fling | before | 4.39 | 25.0 | 66 | 70 of 807 | 540 |
| | after | 4.45 | 21.8 | 68 | 57 of 810 | 561 |
| Text chat, finger speed | before | 5.18 | 7.31 | 22.9 | 9 of 589 | 585 |
| | after | 3.92 | 6.29 | 21.8 | 8 of 588 | 265 |
| Text chat, fling | before | 7.20 | 20.6 | 28 | 139 of 821 | 751 |
| | after | 7.36 | 19.7 | 26.5 | 139 of 826 | 734 |
| Chat list, 1500 px/s | before | 6.4 | 9.5 | 61 | 8 of 460 | 458 |
| | after | 6.8 | 9.9 | 49 | 8 of 462 | 455 |

No scenario fits 4 ms on this phone. What stops each:

- Finger speed: the frame without any row work is 3.4–3.9 ms here, of which
  the renderer's fixed part (render pass, submit, the rows not yet marked,
  the bars and the wallpaper) and the snapshot are most. The frames over
  16.7 ms are rows coming back into the mapped screen: GTK lays them out
  and draws them anew.
- Fling: every frame realises rows (create or rebind, style, Pango layout)
  inside the frame, with a budget of 4 ms that one row can exceed several
  times; in the picture channel the frame that first shows a photo also
  uploads it. Both are still inside the frame. The shape that would take
  them out: realise in idle time with a cap, and upload from a worker; not
  done.
- Chat list: all of it is drawing (`GtkGridView` rows, not marked: the same
  lever applies and was not tried).

Not measured in this round: folder switch, opening a chat, going back, the
picker panel, the message menu, typing, an incoming message. The counter
for them is in the journal's frame statistics now.

## Third round: rows between frames

Same measuring as before (phone hardware, headless compositor, D-Bus-driven
scroll); "before" is the build of the second round measured again on the
same day. Each lever has a switch and was measured against it on one build.

| Lever | Bucket before | Predicted | Measured |
| --- | --- | --- | --- |
| Rows realised between frames (`PAPER_PLANE_HISTORY_IDLE=0` puts them back in the frame) | Text fling: 373 of 827 frames over 4 ms before drawing started, 118 over 16.7 ms; realising is 24 % of the thread, 2.4 ms a frame | Text fling p50 7.2 → 5 ms, p95 20 → 10 ms; the frames over 4 ms before drawing nearly gone | Text fling p50 7.34 → 6.20, p95 20.7 → 11.0, over 16.7 ms 118 → 20, over 4 ms before drawing 373 → 44. Picture fling p95 23.8 → 13.3, max 77 → 34, over 16.7 ms 65 → 25. Frames more than 20 ms apart, text fling: 54 → 33 of 680. The p50 moved less than predicted: placing the new rows (map, first allocation) stays in the frame |
| A row image only for rows under 400 000 device pixels, one new image a frame (`0008`; `PAPER_PLANE_ROW_CACHE_PIXELS`) | Picture channel at finger speed: 1–3 frames of 25–41 ms a run, each the first frame of a row with a photo | Those frames gone; the picture channel back to its frame without images (p50 about 4.4 ms) | Picture finger max 41.5 → 12.0 ms, over 16.7 ms 1 → 0; p50 3.16 → 4.42 ms, over 4 ms 159 → 437 of 588. Text finger max 19.6 → 13.2, over 16.7 ms 10 → 0 (with the lever above; 3 without it) |
| Photos decoded to four bytes a pixel on the worker (`PAPER_PLANE_UPLOAD_FORMAT=0` keeps three) | From a profile of the first round: 6.6 % of the picture fling in GDK's conversion inside the upload | −6 % of the picture fling, the 20 ms frames of a photo's first draw gone | Nothing with the patched GTK: `gtk/0007` had already made that conversion a plain loop (0.68 % of the thread), and now it is a copy (0.74 %). The prediction was read off a profile older than `0007`. With `0007` off the app's change does the same as the patch: picture fling over 16.7 ms 45 → 23, p95 17.7 → 14.3, max 44.5 → 31.8. It stays for GTK without our patches |

What the row image costs was the wrong way round for photos: an image of a
row with a photo is 0.5–1.5 megapixels, making it takes 25–35 ms of the
frame that first shows the row, and GTK drops a row's render nodes when the
row is unmapped, so there is no node to make an image of before the row is
on screen. A key of message, width and state instead of the node would let
an image outlive the unmapping, but the renderer can only be given a node,
and the first image would still be made in a frame. So rows with photos are
drawn as they are; `PAPER_PLANE_ROW_CACHE_PIXELS=1e9` gives the old
behaviour.

The decoded pictures in memory are now 4 bytes a pixel where an opaque one
was 3; the byte budget of the pool is the same, so it holds an eighth fewer
pictures (8 bytes a pixel with the renderer's copy, 7 before).

Work per frame after this round, one run (`gaps` are frames that came more
than 20 ms after the one before):

| Scenario | p50 | p95 | max | over 16.7 ms | over 4 ms (before drawing / drawing) | gaps |
| --- | --- | --- | --- | --- | --- | --- |
| Picture channel, fling | 4.46 | 13.1 | 39.6 | 19 of 839 | 570 (38 / 532) | 51 |
| Picture channel, finger speed | 4.52 | 5.96 | 11.7 | 0 of 588 | 487 (1 / 486) | 1 |
| Text chat, fling | 6.17 | 11.3 | 27.5 | 20 of 851 | 718 (45 / 673) | 43 |
| Text chat, finger speed | 3.94 | 6.80 | 12.4 | 0 of 590 | 272 (12 / 260) | 1 |
| Chat list, 1500 px/s | 6.67 | 9.47 | 55.0 | 7 of 462 | 456 (0 / 456) | 6 |

What a frame of a fling still scales with: the rows that enter the mapped
screen in it (map, first allocation, first snapshot, glyphs and pictures
sent to the GPU), and drawing all rows on screen. Realising scales with the
rows passed, as before, but outside the frame, up to 10 ms between two
frames and ending 1.5 ms before the next is due; a row that is begun is
finished, so one row can make the next frame late. At 6000 px/s in the text
chat the rows cannot be made in the time between frames: work per frame is
p50 3.9 ms with 3 of 675 over 16.7 ms (9.2 ms and 34 with rows in the
frame), but 128 frames wait for rows the viewport needs and 56 frames come
more than 20 ms late (43 with rows in the frame).

Not done in this round: realising one row in steps that can stop in
between, a placeholder of the estimated height when a fling outruns the
rows, rebinding pooled rows by difference, Pango layouts and heights kept
by text and width across reuse, style sharing between equal rows, the chat
list's rows.

## Fourth round

The draw phase against its floor is in `docs/perf-draw-floor.md`.

## Fifth round

Round 4 on the real screen left 54–97 operations and 0.5–1.2 ms of
snapshot a frame in the history, and the chat list at 6.4 ms with seven
render passes. This round: the chat list, the largest text rows, and what
the frame does before drawing.

### What was found

- One frame of the text chat at finger speed (`GSK_DEBUG=verbose`): one
  pass, 25 draws (17 textures, 3 gradients, 2 rounded colours, a border, a
  shadow, a colour, one run of glyphs), and in every fifth frame a second
  pass that makes the image of a row. The picture channel had 32 draws
  and 1206 glyphs in one run: a long text over the size cap whose lines
  are single nodes, so `mark_parts` found nothing to mark.
- The chat list is a `GtkGridView`. Its frame before this round: 114
  operations and seven passes (a scaled texture, a clipped pass and a
  mask for every avatar with a picture). Its layout was the whole window:
  `gtk_list_item_tracker_set_position` asks for a new size of the list at
  every change of the scroll value, so the window is measured and every
  widget down to the list allocated in every frame (22 % of the thread,
  the list itself 11 %; measuring the window 6 %).
- Every text widget that was ever focused works out where its cursor is
  on the surface after every layout (`gtkimcontextwayland.c`), a walk up
  the widget tree: 3.6 % of the thread in the text chat, 0.15 ms a frame.
- Styles (`PP_GTK_STYLE_COUNT`, `gtk/0014`): the text chat at finger
  speed, first pass over its rows, computes 5.5 styles a frame and
  validation visits 190 nodes a frame; in the profile (rows seen before)
  styles are 9.6 % of the thread, 0.41 ms a frame,
  almost all of it the computing (47 µs a style: the selector tree of
  libadwaita and the app's sheet). Half are computed when a row is
  measured after it was bound (its classes change, and with them every
  descendant whose rules name a class of an ancestor), half in validation
  after the row is mapped. A row that becomes child-visible also sends
  every later sibling and its subtree through validation
  (`gtk_css_node_set_visible`): that is the 190 nodes. Not changed in
  this round.
- The snapshot stage of the text chat (0.75 ms in the profile): the
  widgets between the window and the list, drawn again because the list
  under them changed, 0.28 ms; the scrolled window's own (undershoot,
  scrollbar) 0.16; the list's container 0.09; rows drawn for the first
  time or turned into images 0.14; the wallpaper widget 0.08. No row is
  snapshotted because it moved. Not changed in this round.

### Levers: predicted and measured

Headless, one build with the switch on and off unless said otherwise.

| Lever (switch) | Predicted | Measured |
| --- | --- | --- |
| Lines of a long text marked in groups that fit the size cap (`PAPER_PLANE_ROW_CACHE_PARTS=0`) | picture channel at finger speed: 1206 glyphs → under 100, −0.6 ms | 49 glyphs in the frame looked at; against the round-4 build 3.68 → 2.95 ms p50, over 4 ms 226 → 44 of 590, record 1.20 → 0.46 ms |
| A chat-list cell as one image, marked when it first comes on screen (`PAPER_PLANE_BAR_CACHE=0`), with `gtk/0008` keeping an image for each place between the pixels | 114 → 25 operations, 7 → 1.4 passes, 6.5 → 3.5 ms at 1500 px/s | marked after 150 ms of rest: 6.51 → 5.83 ms, 114 → 81 operations, 7 → 5.4 passes (a fling shows a cell before it has rested). Marked at once: 4.75 ms, 56 operations, 3.5 passes |
| The avatar's picture as a texture in a rounded clip (`PAPER_PLANE_AVATAR_PLAIN=0`) | no pass for an avatar | in the 4.75 above; not measured apart |
| List cells on the device pixel grid (`gtk/0015`) | passes 3.5 → 1.4, 4.75 → 3.6 ms | operations 37 → 25, passes 2.1 → 1.4, record 0.51 → 0.36 ms; work p50 4.26 → 4.31 ms. The frame did not get shorter |
| The list keeps its size while no row gets or loses a widget (`gtk/0016`) | −0.5 ms at 600 px/s, −0.35 ms at 1500 px/s | mean 3.90 → 3.21 ms at 600 px/s, 4.26 → 3.75 ms at 1500 px/s (two runs each) |
| Only the focused input context follows its cursor (`gtk/0013`) | −0.15 ms | text chat at finger speed mean 3.77 → 3.64 ms, p50 3.38 → 3.30 |

Failed or short of the prediction: `0015` (cheaper drawing, same frame
time: the frame of a fling is the cell that comes in, its binding, first
snapshot and image, not the cells already there); the first `0016`, which
compared the tracker's position and range (3.77 → 3.69 ms at 600 px/s over
three runs each, inside their spread); the chat list
as a whole, predicted at 3.5 ms from the images alone and there only with
`0016`.

### Where it stands

`real-bench.sh --headless PP_GTK_FRAME_TIMES=300`, round 4 → now:

| Scenario | p50 | p95 | max | over 16.7 ms | over 4 ms (before drawing / drawing) | draw mean | operations | passes |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| Picture channel, fling | 4.07 → 3.97 | 12.5 → 13.1 | 38 → 38 | 17 → 21 of 837 | 438 → 410 (47 / 363) | 3.94 → 3.98 | 83 → 84 | 1.04 |
| Picture channel, finger speed | 3.68 → 2.81 | 5.58 → 5.23 | 13.7 → 11.0 | 0 → 0 | 226 → 56 of 589 (2 / 54) | 3.31 → 2.43 | 66 → 67 | 1.06 |
| Text chat, fling | 5.99 → 5.76 | 11.3 → 11.3 | 30 → 31 | 20 → 22 of 846 | 664 → 654 (64 / 590) | 3.80 → 3.81 | 69 → 69 | 1.00 |
| Text chat, finger speed | 3.52 → 3.29 | 6.51 → 6.11 | 11.4 → 11.7 | 0 → 0 | 159 → 126 of 591 (12 / 114) | 2.88 → 2.78 | 39 → 39 | 1.10 |
| Chat list, 1500 px/s | 6.51 → 3.64 | 9.62 → 8.32 | 52 → 54 | 7 → 7 of 462 | 455 → 200 (1 / 199) | 5.23 → 4.34 | 114 → 47 | 7 → 3.0 |

The chat list over rows it has shown before (the table's run is the
first pass over them): 3.2 ms mean, 2.7 ms p50 at 600 px/s with 22
operations and 1.2 passes; 3.75 ms, 3.6 ms p50 at 1500 px/s. Its target
of 1.5 ms of drawing in one pass is not met: drawing is 2.5 ms at
600 px/s, of which the snapshot is 0.86 ms (the widgets from the window
down to the list, and each new cell), and a cell that comes in is bound,
snapshotted and drawn into its image inside the frame. `GtkGridView`
makes a cell when it becomes visible; cells made between frames need the
list the history has.

The flings did not move: nothing in this round is about a row's first
frame. The frames over 16.7 ms and the part before drawing were not
looked at.

### Checked by eye and by numbers

Screenshots at 2.5×, the same view drawn from images and drawn live
(`PP_GTK_PATCHES_OFF=0008`, for the chat list also
`PAPER_PLANE_AVATAR_PLAIN=0`), compared value by value:

| View | Values that differ | Largest difference (of 255) |
| --- | --- | --- |
| Text chat after a scroll: rows and the action bar from images | 0.5–0.9 % | 3 on the build of round 4; 13 on this one, in one pixel column at the right edge of the bubbles |
| Picture channel after a scroll: photo rows by parts, captions | 0.5–0.6 % | 19, in one pixel column at the left edge of an album cell |
| Chat list at rest: cells from images, avatars as textures | 0.7 % | 8 |

The crops are the same to the eye. The chat list after a scroll could
not be compared by numbers (two runs do not stop at the same place); the
picture is right to the eye. The single columns are an edge that falls
between two device pixels and is rounded one way in the image and the
other way live.

Taps: `inspect-history` now starts with `taps: rows hit=… missed=…
parked=…`, picking the middle of every row on screen. Right after a
scroll and at rest: 14 hit, 0 missed, with 13–27 rows parked off screen.

## Sixth round: how far towards the floor

The question was how close to 1 ms a frame of a steady scroll can get.
Measured this time in a second copy of the build next to a running
instance (own binary name, data directory and session bus, headless
phoc), so the numbers of "before" are from the same hour: the phone was
some 10 % slower than in round 5.

### The bound, corrected

A profile of the text chat at finger speed (2999 Hz, 12 s, 720 frames)
put the 3.3 ms of round 5 into buckets that differ from the stage
counters in two places:

| Bucket | ms a frame | Note |
| --- | --- | --- |
| Render: record, commands, submit, present | 1.5 | 0.85 of it is what an empty window pays |
| Snapshot | 0.83 | every ancestor of the list 0.55 (GTK drops the cached nodes of all ancestors of a widget whose transform changed), the list 0.10, rows that come in 0.16 |
| Layout | 0.59 | 0.50 in the list: it went through all realised rows, some 100, in every frame |
| Update (the scroll itself, tick callbacks) | 0.18 | |
| Styles | 0.05 | not 0.41: that was the first pass over new content. In a steady scroll 700 styles are computed in 540 frames |

So styles are not a bucket of a steady scroll, and GTK does not send
later siblings through validation when a row becomes child-visible
(`gtk_css_node_set_visible` is only reached from show and hide): no patch
there. With "one transform changed" as the whole frame the sum is
0.85 (empty window) + 0.25 (six to ten draws) + 0.1 (snapshot) + 0.05
(layout) + 0.1 (update) ≈ 1.4 ms, not 1.1: the floor alone is 0.75–0.9.
Without a GTK that keeps the ancestors' nodes over a scroll, 2.2–2.4 ms
was the prediction for this round.

### Levers: predicted and measured

| Lever | Predicted | Measured (text chat, finger speed, p50) |
| --- | --- | --- |
| The rows are children of one canvas; a frame gives the canvas another place (`PAPER_PLANE_HISTORY_CANVAS=0`). Rows are placed once in content coordinates, on device pixels | layout 0.59 → 0.15, list snapshot 0.26 → 0.1: 3.2 → 2.8 | 3.21 → 2.27, but p95 6.2 → 8.3: the rows were gone through again every quarter of a page, and three or four rows were mapped in one frame |
| A frame looks at the two edges of the mapped rows only: at most one row mapped and one unmapped on each side | p95 back under 6 | p50 2.39, p95 5.7 |
| Rows that come or go at the edge of the window leave the places of the others; a row that asks for a layout gets a pass over the mapped rows only | full passes from 27 % of the frames to a few | 435 → 21 in 1600 frames; the time did not move by more than the noise |
| A row that comes near is mapped, laid out, drawn and marked between two frames, a quarter of a page before a frame would find it (`PAPER_PLANE_HISTORY_PREPARE=0`) | snapshot −0.2 ms, the canvas' picture made once a row instead of three times | snapshot 0.90 → 0.75 ms; the canvas' picture is still made in 41 % of the frames (57 % before) |
| Read receipts: the rows in view in one pass, not a search through all rows for each row | −0.25 ms of main thread a frame, outside the frame's own time | gone from the profile (6.2 % of the thread before) |

The first version of each of the first three levers failed its own
prediction in one number (p95, then the count of full passes, then
"prepared" rows that a frame had already found); the table has them in
the order they were found.

### Where it stands

Same build, canvas on and off, headless at 2.5×, `PP_GTK_FRAME_TIMES=300`:

| Scenario | p50 / p95 / max off | p50 / p95 / max on | > 16.7 ms | > 4 ms (before draw / draw) |
| --- | --- | --- | --- | --- |
| Picture channel, fling | 4.03 / 13.30 / 32.5 | 3.86 / 10.97 / 34.9 | 22 → 18 of 830 | 432 (45/387) → 383 (30/353) |
| Picture channel, finger | 2.83 / 4.12 / 14.0 | 2.64 / 3.92 / 9.8 | 0 | 35 → 28 |
| Text chat, fling | 5.90 / 10.88 / 29.8 | 3.87 / 9.03 / 27.7 | 20 → 22 of 850 | 676 (59/617) → 412 (63/349) |
| Text chat, finger | 3.21 / 5.68 / 15.2 | 2.38 / 6.20 / 9.2 | 0 | 107 (12/95) → 84 (16/68) |
| Chat list, 1500 px/s | 3.73 / 7.48 / 66 | 3.71 / 8.04 / 66 | 8 → 7 of 465 | 204 → 206 |

Distance to the floor, p50 in ms (now / bound of this design / empty
window):

| Scenario | Now | Bound | Floor | What the difference is |
| --- | --- | --- | --- | --- |
| Text chat, finger | 2.4 | 1.4 | 0.85 | snapshot 0.72 (ancestors 0.25, the canvas' picture 0.3 in four frames of ten), 36 draw operations 0.82, layout and update 0.45 |
| Picture channel, finger | 2.6 | 1.5 | 0.85 | 55 operations: photo rows are drawn by parts, 1.1 ms of record and commands |
| Text chat, fling | 3.9 | 2.0 | 0.85 | rows are not imaged above 1000 px/s: 69 operations, 1.9 ms of record and commands |
| Picture channel, fling | 3.9 | 2.5 | 0.85 | the same, and the first frame of a photo |
| Chat list | 3.7 | 2.0 | 0.85 | untouched this round: three passes a frame, cells made inside frames |

### Not done, and what it would take

- The ancestors' nodes (0.25 ms, and 0.55 before the canvas took the
  list's share): `gtk_widget_allocate` with nothing but a new transform
  calls `gtk_widget_queue_draw` on the parent, which drops the render
  node of every ancestor up to the window. Keeping them needs a transform
  node that can be changed in place, damage computed for it, and picking
  that still sees the new place: three patches in GTK's core.
- Rows as strips (25 draws → about 10, −0.25 ms predicted). The canvas
  now has the shape for it: its picture lives over many frames. Not
  built: a strip's image is made in the frame that first shows it, from
  the rows' content, which is several rows' first drawing in one frame.
- Header, pinned bar and date pill as images, the scroll bar's fade.
- The fixed part. Per stage of this run: queue submit 0.17, end/present
  0.21, begin 0.11, get-frame 0.08, cleanup 0.06; around the frame GDK
  spends 0.06 on the Wayland queue and nothing measurable on input or
  opaque regions. None of it is recomputed state of the app's.
- Flings: the frames over 16.7 ms and why a row is not imaged were not
  looked at. A fling's p50 fell by 2 ms with the layout, its tail did not
  move.

### Checked

Screenshots at 2.5× of the text chat and the picture channel, at rest
and after a scroll, canvas on against off: 0.1–0.6 % of the values
differ, by 3 of 255 at most. Taps (`inspect-history`, first line, which
now also counts layouts, full placements and pictures of the canvas): 14
rows hit, 0 missed.

## Seventh round: the ancestors stay

The largest part of the snapshot that round 6 left was GTK going through
every widget from the window down to the list in every frame. This round
took that out in GTK (`build-aux/patches/gtk/0017`, see the README
there), and found on the way why the canvas' picture is made so often.
Everything else on the list of this round is under "Not done".

### What made every ancestor draw again

Two things, not one. A widget allocated with another transform calls
`gtk_widget_queue_draw` on its parent; and `gtk_widget_queue_allocate`
calls it on the widget itself, before any layout has said that something
changed. The history's list asks for a layout at every change of the
scroll value, and so does the trough of the scroll bar for its slider.
With only the first one handled, no frame took the short way (counted:
0 of 600 moves; "the parent is to be drawn anyway" 340–511 times).

### Levers: predicted and measured

| Lever | Predicted | Measured |
| --- | --- | --- |
| The canvas and the scroll bar's slider are drawn through a transform node that takes another transform in place; the list and the trough ask for a layout without asking for a picture (`PP_GTK_PATCHES_OFF=0017`) | snapshot −0.4 ms in a frame that only scrolls: text chat at finger speed 2.4 → 2.0 | snapshot 0.72 → 0.46 ms, p50 2.40 → 2.09. Picture channel: snapshot 0.51 → 0.11 ms, p50 2.63 → 2.14. 75–85 % of the moves are done in place |
| First version: the node's bounds were the list's clip | | the snapshot drops a clip that its content lies inside of: rows were drawn over the header. Found by the screenshots, not by the numbers |
| Second version: the invalidated area a pixel larger than the list | | the bars next to the list were drawn again in every frame: 3.1 passes and 48 operations for 1.1 and 32 |

The text chat keeps 0.46 ms of snapshot because the canvas makes its
picture in 41 % of the frames of that bench, and each time costs 0.35 ms
(47 mapped rows, and the rows that changed). Counted by reason: of 717
rows drawn inside frames, 316 had new content and no mark, 141 lost their
mark to new content, 257 kept it. The bench goes back and forth over
2400 px, so every row leaves the mapped band and comes back some seven
times, and a row that is unmapped loses its render nodes: it is drawn and
made into an image anew at every return. A scroll in one direction maps a
row once. Not fixed: see below.

### Where it stands

Same build and GTK, `0017` off and on, headless at 2.5×:

| Scenario | p50 / p95 / max off | p50 / p95 / max on | > 16.7 ms | > 4 ms (before draw / draw) |
| --- | --- | --- | --- | --- |
| Picture channel, fling | 3.70 / 10.00 / 36.1 | 3.13 / 10.33 / 32.2 | 12 → 13 of 840 | 342 (30/312) → 230 (37/193) |
| Picture channel, finger | 2.63 / 3.81 / 10.9 | 2.14 / 3.22 / 20.1 | 0 → 1 of 594 | 25 → 17 |
| Text chat, fling | 3.88 / 8.82 / 27.0 | 3.70 / 9.11 / 27.1 | 21 → 26 of 850 | 399 (60/339) → 393 (64/329) |
| Text chat, finger | 2.40 / 5.90 / 9.0 | 2.09 / 6.26 / 12.1 | 0 | 87 (18/69) → 83 (15/68) |
| Chat list, 1500 px/s | 3.74 / 7.69 / 62 | 3.73 / 7.71 / 64 | 7 of 460 | 204 → 200 |

The tails did not get better, and two got worse by what one run differs
from the next (p95 of the text chat at finger speed 6.26 against 5.90,
one frame of 20 ms in the picture channel). They are not explained.

Distance to the floor, p50 in ms:

| Scenario | Round 5 | Now | Bound | Floor |
| --- | --- | --- | --- | --- |
| Text chat, finger | 3.2 | 2.1 | 1.4 | 0.85 |
| Picture channel, finger | 2.8 | 2.1 | 1.5 | 0.85 |
| Text chat, fling | 5.9 | 3.7 | 2.0 | 0.85 |
| Picture channel, fling | 4.0 | 3.1 | 2.5 | 0.85 |
| Chat list | 3.7 | 3.7 | 2.0 | 0.85 |

### Checked

- GTK's test suite, 9296 tests, on the tree with `0001`–`0017`: the same
  result for every test with `PP_GTK_PATCHES_OFF=0017` and without, and
  the same as the tree of round 5 (8729 pass, 108 fail, 459 skipped in
  all three). Scroll bars and scales in the suite go through the patch.
- Screenshots (a full render of the widget tree) of the text chat and
  the picture channel, at rest and after a scroll, `0017` on against
  off: 0.1–0.4 % of the values differ, by 2 of 255 at most.
- What the compositor shows after six seconds of scrolling with the
  moves done in place (a screenshot of the headless output): header,
  rows, bar and scroll bar as they should be, by eye. It could not be
  compared by numbers with the render of the tree: the two differ in
  15 % of the values with the patch and without.
- Taps: 14 rows hit, 0 missed.
- Not checked: the real screen and a finger; a chat shorter than the
  view; the scroll bar dragged with a pointer; other lists of the app
  (their sliders now move in place too).

### Not done

- The bake of a row's image between frames inside GSK, the lead scaled
  with the speed, rows imaged in a fling, the chat list on the canvas
  shape: not started. The flings and the chat list are where they were,
  apart from what the ancestors cost them.
- The frames over 16.7 ms: not profiled.
- Rows keeping their nodes and images while unmapped (the 41 % above):
  the plain way is to leave realised rows mapped, which makes every
  animated row four screens away draw the canvas in every frame; not
  tried.
- Strips, photo rows as one image, header, pinned bar and date pill as
  images, the scroll bar's fade.
- Opening a chat and an incoming message.

## Eighth round: the frames over 4 ms

The measure of this round is the number of frames over 4 ms and over
16.7 ms, not the median. Each such frame of a fling and of the finger
bench was taken apart first: `PP_GTK_FRAME_SLOW` (GTK patch `0018`)
prints the stages of a slow frame, `PAPER_PLANE_HISTORY_FRAME_LOG` what
the history did in it, and `perf` with the monotonic clock was cut into
the samples of exactly those frames.

### Causes, before

Phone, headless, side by side with the user's instance, frames of about
850 (flings, 1500 px/s) and 590 (finger, 600 px/s back and forth).

| scenario | cause | frames | ms each |
|---|---|---|---|
| text fling | the spacer row dropped and made anew when a page of messages lands: every change of the canvas' children sends the style validation through all rows (2100 nodes visited, 7 computed) | 21–28 | 24–28 |
| text fling | rows drawn as they are (not imaged in a fling), 68 operations | 261 | 5.0 |
| text fling | image of a row made in the frame | 27 | 5.9 (up to 10.5) |
| text fling, after the two above | frame after a row was bound between frames: styles validated (1.1 ms), everything from the window down measured and laid out (1.7 ms) | 260 | 4.3–5.0 |
| picture fling | image made in the frame | 21–35 | 6.5–7.9 |
| picture fling | rows drawn as they are | 59 | 5.6–6.7 |
| picture fling | a long row mapped, laid out (text shaped) and drawn inside a frame | 4–7 | 10–25 |
| picture fling | record 9–13 ms and commands 15–21 ms with 40–57 operations, no image made, all of it on the CPU | 2–5 | 13–36 |
| text finger | a row that comes back redrawn (unmapping had thrown its nodes away) and mapped in the frame | 73 | 5.2 |
| text finger | image made in the frame | 29–35 | 4.6–5.9 |

### Levers: predicted and measured

| lever | predicted | measured |
|---|---|---|
| The spacer row goes to the pool like the others (`PAPER_PLANE_HISTORY_POOL_OTHER`) | text fling: the 21–24 frames of 26 ms gone | 24 → 1, then 28 → 0 in the table below |
| Rows that leave the drawn band stay mapped (`_KEEP`): only rows at rest (nothing new drawn for 120 ms, so no animation); a kept row whose place changes is unmapped | text finger: redrawn-on-return frames 70 → under 10, frames over 4 ms 87 → 40 | 73 → 1; with the next lever 91 → 27 |
| Images between frames in GSK (`0019`, `_BAKE`), rows marked at any speed | text fling: operations 68 → 38, p50 4.1 → 3.0 ms, over 4 ms 420 → 120; picture fling 245 → 150 | operations 35, p50 3.2 ms, **over 4 ms 312**; picture fling 113. The count in the text fling did not come: the next cause kept the frames over 4 ms |
| A row is settled where it is bound (`0020`, `_SETTLE`) | text fling over 4 ms 313 → 60, p50 3.3 → 2.6 ms | by GTK's clock (layout + drawing) 129 → 20; **by the bench 283**, p95 7.9 → 5.5 ms, mean 4.0 → 3.4. Time before the drawing 3.5 → 1.7 ms; the frames stayed over 4 ms by their drawing |
| A frame maps only rows 96 px from the view, the rest is for the time between frames, which is now asked for whenever a row waits (`_BAND`) | picture fling: the frames with a row laid out inside them gone | rows mapped in a frame: 0 in the last run; over 16.7 ms 5–7 → 2–3 |
| Rows made ready in batches of half a screen (`_BAND`) | the canvas puts its picture together in 15 % of the frames of a fling, not 70 %; text fling over 4 ms 283 → 80, p50 2.3 ms | **57 % of the frames**, over 4 ms 230–265, p50 2.6–2.9 ms. What still makes the canvas draw in the other frames was not found |

### Where it stands

One build, the levers of this round off (`PAPER_PLANE_HISTORY_KEEP=0
_BAKE=0 _POOL_OTHER=0 _SETTLE=0 _BAND=0 PP_GTK_PATCHES_OFF=0019,0020`, the
chat list as a `GtkGridView`) and on. Work per frame in ms.

| scenario | p50 | p95 | over 16.7 ms | over 4 ms | now / bound / floor (p50) |
|---|---|---|---|---|---|
| text fling | 4.25 → 2.57 | 9.21 → 5.29 | 28 → 0 | 448 → 230 of 846 | 2.6 / 2.0 / 0.85 |
| picture fling | 3.26 → 2.03 | 9.00 → 4.87 | 7 → 3 | 243 → 75 of 858 | 2.0 / 2.5 / 0.85 |
| text finger | 2.06 → 2.02 | 4.54 → 3.01 | 0 → 0 (longest 13.7 → 7.2) | 33 → 7 of 594 | 2.0 / 1.4 / 0.85 |
| picture finger | 2.22 → 2.38 | 3.10 → 3.06 | 1 → 1 | 16 → 4 of 595 | 2.0–2.4 / 1.5 / 0.85 |
| chat list, first pass | 3.94 → 2.09 | 7.88 → 5.26 | 7 → 5 | 226 → 57 of 463 | 2.1 / 2.0 / 0.85 |
| chat list, second pass | 3.82 → 1.90 | 6.07 → 3.10 | 0 → 0 | 212 → 9 of 472 | 1.9 / 2.0 / 0.85 |

The chat list rows are the canvas list of `docs/perf-chat-list.md`
against `PAPER_PLANE_SIDEBAR_OFF=canvas`, measured here on the phone for
the first time: operations 25.1 → 22.5 and passes 1.44 → 1.16 a frame,
snapshot 1.19 → 0.30 ms. At rest the list draws no frame (0 in 5 s; about
a second of frames after a scroll ends, then none).

The bound of the picture fling (2.5 ms) was too careful: it is at 2.0.
Frame intervals over 20 ms in a fling (work between frames that runs
into the next one) are where they were, 45–56 of 850 with and without:
this round moved work out of frames and did not make it less.

### Causes, after

| scenario | cause | frames | ms each |
|---|---|---|---|
| text fling | the canvas puts its picture together (snapshot 0.7–1.7 ms, every ancestor with it): 480 of 846 frames, about half of them over 4 ms by the bench's clock | 230–265 | 4.2–5.5 |
| text fling | all rows placed anew (layout 1.4–1.9 ms) | 6–12 | 4.6–5.0 |
| picture fling | record 9–12 ms or commands 15–21 ms on the CPU with 40 operations: most likely a photo's pixels on their way to the GPU in the frame that first draws it (a photo over 400 000 device pixels is not part of any image made ahead) | 2–4 | 12–36 |
| picture fling | waiting for a free frame of the renderer, 35 ms on the CPU, once in a run | 1 | 39 |
| picture fling | a row redrawn in the frame | 7–15 | 4.8–8 |
| text finger | canvas picture | 7 | 4.2 |

### Checked

- `check.sh test` (982 pass) and `check.sh clippy`.
- GTK's suite with `0018`–`0020`: see `build-aux/patches/README.md`.
- Screenshots at scale 2.5, text chat and picture channel, at four
  places (opened, scrolled 1853 px up, back, and after six more moves),
  this round's levers on and off: 0.1–0.7 % of the values differ, by at
  most 2, apart from the text cursor of the entry and one 30 px patch
  (differences up to 12) that blink with time. Rows made ready between
  frames against rows mapped in frames (`PAPER_PLANE_HISTORY_PREPARE=0`):
  at most 3, with emoji in the texts; the shift of a line with an emoji
  that the chat list shows on the Mac does not show here.
- Taps after every bench, kept rows among them: 14 hit and 0 missed in
  the text chat, 1 and 0 in the picture channel. A click on a chat list
  cell opens the chat.
- Not checked: the real screen and a finger; kept rows with an animation
  that starts while they are out of view (they stay mapped until they
  leave the window); live reordering of the chat list and touch on it.

### Not done

- What draws the canvas in 57 % of the frames of a fling.
- A photo's upload ahead of the frame that shows it.
- Strips, photo rows as one image, header, pinned bar and date pill as
  images, the scroll bar's fade: no frame over 4 ms pointed at them.
- Opening a chat and an incoming message from rows made ahead.

## Ninth round: what was left over 4 ms, and the actions

Same measure as the eighth round: frames over 4 ms and over 16.7 ms, on
the phone, headless, beside the user's instance.

### Causes, before and after

| scenario | cause | before | after |
|---|---|---|---|
| text fling | the canvas draws again in frames that only move. Counted by origin (`PP_GTK_DRAW_TRACE`): nearly all of it `queue_draw` on the canvas itself, from (a) a kept row that is unmapped when it is recycled and (b) `gtk_widget_allocate` of a row that is not mapped yet (the settle at bind, then its real place), which draws the parent | 475 draws in 845 frames (57 %), 230–265 frames of 4.2–5.5 ms | 121–125 draws (14 %), 39–66 frames over 4 ms |
| picture fling | a photo's pixels go to the GPU in the frame that first draws it | 2–3 frames of 26–36 ms | 0–1 (longest 12–24 ms) |
| chat list, first pass | in the first 0.6 s: glyphs new to the atlas rasterised (77 % of the samples under `FT_Load_Glyph`) and a cell's image made, both in the frame | 5 frames over 16.7 ms, longest 64–66 ms | 0, longest 6–8 ms |
| text fling | all rows placed anew | 6–12 frames of 4.6–5.0 ms | 6–8 of 4.5–6 ms (not touched) |
| picture fling, finger | record 7–11 ms with 46–49 operations and two passes, no history work: most likely glyphs new to the atlas | 2–4 frames up to 12.6 ms | same (not touched) |
| any | waiting for a free frame of the renderer or for the GPU after work between frames | 1 frame of 39 ms, once a 95 ms frame in a picture finger run | not reproduced in the later runs (longest 12.7 ms); cause not found |

### Levers: predicted and measured

| lever | predicted | measured |
|---|---|---|
| A kept row keeps its draw requests to itself (`0021`, `PAPER_PLANE_HISTORY_DRAW_STOP`) | canvas draws in a 15 s text fling 475 → about 350 | 475 → 386 |
| A row allocated while unmapped does not draw its parent (`0021`) | canvas draws → about 130 (15 % of the frames), text fling over 4 ms 230 → 60 | 121–125 draws; over 4 ms 39–66 |
| The bake between frames uploads the textures below the row, and rows too large for an image are baked for their photos (`0019`) | picture fling: frames over 16.7 ms 3 → 0 | 0 in three runs, 1 (24 ms) in the last |
| Chat list cells drawn ahead are baked between frames (`bake-ahead`) | first pass: frames over 16.7 ms 5 → 0–1 | 0 and 0 (control with the lever off in the same build: 5, longest 65.5 ms); over 4 ms 61 → 12–21 |
| The focus chain has a change bit of its own and common ancestors keep their flags (`0022`) | leaving a chat 28–38 → 12–15 ms | **33–39 → 30–36 ms.** Wrong cause: the style pass over 2790 nodes when a chat is left comes from the page's place among its siblings, not the focus. Search open: styles computed 892 → 376; search close: nodes visited 9050 → 4722, slowest frame 25–37 → 23 ms |

### Where it stands

Work per frame in ms, eighth round → now.

| scenario | p50 | p95 | over 16.7 ms | over 4 ms | now / bound / floor (p50) |
|---|---|---|---|---|---|
| text fling | 2.57 → 2.29 | 5.29 → 4.29 | 0 → 0 (longest 9.8) | 230 → 59 of 840 | 2.3 / 2.0 / 0.85 |
| picture fling | 2.03 → 1.99 | 4.87 → 4.34 | 3 → 0–1 | 75 → 66 of 857 | 2.0 / 2.0 / 0.85 |
| text finger | 2.02 → 2.01 | 3.01 → 3.47 | 0 → 0 (longest 7.2) | 7 → 7–13 of 589 | 2.0 / 1.4 / 0.85 |
| picture finger | 2.38 → 2.07 | 3.06 → 2.64 | 1 → 0 (longest 12.7) | 4 → 3–5 of 592 | 2.1 / 1.5 / 0.85 |
| chat list, first pass | 2.09 → 1.93 | 5.26 → 3.21 | 5 → 0 (longest 8.1) | 57 → 12 of 470 | 1.9 / 2.0 / 0.85 |
| chat list, second pass | 1.90 → 1.98 | 3.10 → 3.03 | 0 → 0 | 9 → 3 of 477 | 2.0 / 2.0 / 0.85 |

### Actions

`dev-drive.sh watch-frames` prints a line `pp-act` for every frame of
the window over 4 ms from then on; each action below was done twice in
one run, twice over (`0022` off and on), demo account. "Before draw" is
the part of the worst frame before the drawing (styles and layout).

| action | frames over 4 ms | over 16.7 ms | worst frame, ms (before draw) | what it is |
|---|---|---|---|---|
| start to first frame | | | 778–802 ms to the first frame; its drawing 54 ms (snapshot 38) | not taken apart |
| open a chat, first time | 7–9 | 2 | 188–263 (151–225) | rows made in the frame: 2250 styles computed in the frame and 3000 outside it, 80 validations |
| open a chat, later | 9–11 | 1–3 | 23–54 (15–44) | the same, 1200–1400 and 1900–2000 styles; 40 % of the samples in `realise_with`, 14 % drawing |
| open another chat | 14–27 | 1–3 | 42–93 (31–79) | the same |
| back | 7–16 | 2–4 | 30–39 (24–33) | two frames, at the start and the end of the slide. 64 % style: the navigation view shows or hides a page, its siblings change place, 2790 nodes are visited and about 100 computed (the list's cells and the two resting folder pages among them); 15 % drawing; 8 % unmapping the history |
| send a message | 7–10 | 2 | 45–115 (38–61) | not taken apart |
| profile open | 8–11 | 2 | 29–47 (25–47) | not taken apart |
| profile close | 2–6 | 1–2 | 54–55 (14–51) | not taken apart |
| search open, first time | 5 | 2 | 62–66 (49–52) | the page built: 890 styles computed in the frame (376 with `0022`) |
| search open, later | 4 | 1–2 | 19–20 (15–17) | 258 styles |
| search, first letter | 4 | 1 | 57 first time, 29–30 later | the results' `GtkListView` binds its rows in one frame: 500 styles computed in it and 610 outside |
| search close | 14–17 | 1–2 | 25–37 → 23 (17–30) | as back |
| typing in an open chat | 40 | 0 | 4.4 each | 40 frames in a row: the history canvas and the entry drawn again each frame (`snapshot_rich` 16 %) |
| picker panel, archive, folder switch | | | | not measured: the drive has no way to the panel's button and the demo account has no archive; a pointer drag does not move the folder pager |

None of these is fixed in this round except through `0022`. By size: the
rows of a chat made ahead (the open frame then shows them), the style
pass of a page change, the search results' rows, the 4.4 ms frames of
typing.

### Pointer input on the headless compositor

phoc has `zwlr_virtual_pointer_manager_v1`; a 100-line client sends
presses through it, so GTK's own event path is used (`dev-drive.sh click
where:LABEL` gives the place of a widget). There is no virtual touch in
phoc, and the list's long press, the row swipe and libadwaita's swipe
tracker take touch only.

| check | result |
|---|---|
| tap on a chat cell | the chat opens |
| long press on a cell | touch only: not reachable. The secondary button at the same place opens the cell's menu (same handler) |
| tap during a scroll of the list (the bench's scroll, not a kinetic one) | the chat under the pointer opens |
| swipe between folders | touch only: a pointer drag does nothing, as on a desktop |
| tap on a kept history row after scrolling 4000 px away and back | the poll option under the pointer is voted for |

### Checked

- `check.sh test` (982 pass) and `check.sh clippy`.
- GTK's suite: `0019` with textures, `0020`, `0021` on and off, then
  `0022` on and off: 8729 pass, 108 fail, 0 changed, both times.
- Screenshots at scale 2.5 with this round's levers on and off
  (`PAPER_PLANE_HISTORY_DRAW_STOP=0 PP_GTK_PATCHES_OFF=0021,0022
  PAPER_PLANE_SIDEBAR_OFF=bake-ahead`): the chat list three times (at
  start, after a search, after two chats), the search page empty and with
  a letter, a text chat and a group at three places each: 0.05–0.42 % of
  the values differ, by at most 2.
- Taps after the benches: 14 hit, 0 missed in the text chat, 1 and 0 in
  the picture channel.
- Not checked: the real screen and a finger; per cell, that every cell
  drawn ahead has its image (only through the first pass's frames); live
  reordering of the chat list; the resting folder pages in a swipe; the
  shift of a line with an emoji in the chat list.

### Not done

- Rows of a chat made ahead, so that opening shows prepared rows.
- The style pass of a page change (2790 nodes visited for about 100
  changed). A way: ask, where a node's place among its siblings changes,
  whether any selector names that node with a place or a sibling in a
  part that is not its last; if none does, its descendants need not be
  told. Or take the resting folder pages out of the style tree while
  nothing swipes.
- Glyphs new to the atlas in a frame (7–11 ms), the start-up frame, the
  search results' rows, the frames of typing.
- Live reordering, resting pages and the emoji line shift in the chat
  list.

## Tenth round: the actions inside a chat

Same measure, same place (phone, headless, beside the user's instance).
The phone was rebooted by other work five times during this round; the
runs cut by that were repeated and only whole runs are used below.

### Counted before coding

`PAPER_PLANE_HISTORY_FRAME_LOG=1` now also prints what the model did
(`pp-model … changed at= removed= added=` and `pp-model … seed at=
window=a..b of n`) and every row made ready (`pp-row … pooled= create_us=
bind_us= measure_us= height= content=`).

| action | what the frames were made of |
|---|---|
| send | the message is appended after the window's end, `scroll_to_end` finds the last row not realised and starts a new window: all ten rows on screen are dropped and bound again (69 ms), and once more when the message gets its final id (22 ms) |
| open another chat | the model first holds one message (a window of one row), then 16–23 arrive and a second window is started at the end: 7–10 rows bound in that frame, layout 76 ms |
| open a chat, first time | as above, and 87 rows created, and the wallpaper composed (83 ms) |
| open the chat that was open before | no row is bound; the frame is the page's styles and the first drawing of the rows (12–14 ms) |
| typing | **the ninth round's "40 frames of 4.4 ms" was not typing**: the demo chat used has an animated row (a dice), which draws the canvas every frame with or without a keystroke (`canvas_draws=140 row_draws=0/0/140/0`). Typing a letter gives 2 frames (14.8 and 11.3 ms) |
| a row | pooled and bound again 1–4 ms; the new row of a sent message 7.8–10.6 ms bind and 2.6–3.2 ms measure; a dice 20–23 ms bind; a contact 9–15 ms measure; some text rows 16–21 ms measure; a row made with no pooled widget 17–27 ms; `set_chat` 8.3 ms |
| twice, in open and back | a frame with 92 ms in the renderer's commands on the CPU: `gsk_vulkan_pipeline_get` into the driver, a pipeline compiled at its first use |
| back, open | frames with 8.5–13.3 ms waiting for a frame of the renderer and 2–3.7 ms of work: every renderer frame busy with a bake made between frames |

### Levers: predicted and measured

| lever | predicted | measured |
|---|---|---|
| A position a few rows past the window's end extends the window, the rows on screen stay (`PAPER_PLANE_HISTORY_EXTEND`) | send 58–80 → 10–14 ms | **42–71 → 6–25 ms**, frames over 16.7 ms 2 → 0–1. Missed where the new row's own bind (8–10 ms) and measure land in the frame |
| A new window shows one row in its first frame, the rest comes between frames; frames bind nothing for up to 0.6 s (`PAPER_PLANE_HISTORY_OPEN_FILL`) | open another chat 37–90 → under 20 ms, open later 45–49 → under 20 | another chat 32–86 → 9–20; later 45–49 → 9–12; first time 221–264 → 155–173. Frames over 4 ms: not fewer (7–12 per open) |
| The bake keeps one renderer frame free; what the bake has seen is kept per renderer, not globally (`0019`) | frames of 11–17 ms that wait for a renderer frame → under 5 ms | **not shown**: back is 15–21 ms with `0019,0025` off and on; open later 22–24 off, 9–12 on in one run each. The wait was not counted again |
| The image cache keeps a running total in place of a scan of all entries at every eviction (`0025`) | no frame changes; the scan was under 0.1 ms at the cache's size | nothing measurable, kept for the scan's growth with the cache |
| A style change stops where no style can tell (`0023`, from the navigation work) | Mac: nodes visited back 9.4k–13.9k → 0.5k–1k | phone, worst frame: back 28–40 → 15–21 ms (before drawing 20–31 → 4–15); search close 24–26 → 9–13; open a built chat 26–36 → 19–24; search open later 29–31 → 19–22; frames over 16.7 ms in back 2–3 → 0–1 |
| A list keeps released rows (`0024`, from the navigation work) | Mac: rows made per letter 31–96 → 0 | phone, worst frame: a letter after the first 68–70 → 28–31 ms, the next letter 41–43 → 24–27; the first letter ever 84 → 78 (rows are made once) |

### Actions, ninth round → now

Worst frame in ms, three rounds in one run, everything on.

| action | ninth round | now | over 16.7 ms | over 4 ms | what the worst frame still does |
|---|---|---|---|---|---|
| open a chat, first time | 188–263 | 155–173 | 2 | 11 | creates the rows' widgets (87), composes the wallpaper (83 ms) |
| open a chat, later | 23–54 | 9–12 | 0 | 7–9 | `set_chat` 8 ms, one row |
| open the chat that was open | 26–32 | 19–24 | 2 | 11–14 | 4 ms before drawing, then the first drawing of the rows; a second frame of the same size |
| open another chat | 42–93 | 9–20 | 0–2 | 12 | one row bound; a dice or contact row when it is the one |
| send a message | 45–115 | 6–25 | 0–1 | 2–6 | the new row's bind and measure |
| back | 30–39 | 15–21 (38 once, the first) | 0–1 | 7–15 | drawing the list page again |
| search open, first / later | 62–66 / 19–20 | 50 / 19–22 | 2 / 1 | 4–7 | the page built / 15 ms of styles |
| search, first letter / later | 57 / 29–30 | 78 / 28–31 | 3 / 2–3 | 3–4 | the results' rows bound in one frame; the first is worse than in the ninth round (57) and is so with `0023`, `0024` off as well |
| search close | 23–37 | 9–13 | 0 | 11–16 | |
| typing a letter | 2 frames, 11–15 | not changed | | | |
| incoming message while reading | | not measured | | | the demo account sends none by itself; it takes the append path of a send |

The count of frames over 4 ms per action did not go down anywhere. The
target "no frame over 4 ms in an open" is not met: what the levers do is
take the row work out of the frames, and what is left is the page's
styles, `set_chat`, and drawing rows for the first time.

### Not done, with estimates

- Rows settled in a pool with css names of their own, first screens of
  the chats in the list prepared and baked in idle, heights kept by
  (message, width, version): not started. From the counts: takes the one
  bound row (1–4 ms, 20 for a dice) and the first drawing (12–14 ms) out
  of an open; leaves `set_chat` and the page styles (8 + 4 ms).
- The new row of a send prepared before it is placed: 8–13 ms of the
  6–25.
- Wallpaper composed once and kept (83 ms of the first open); row
  widgets created at start-up in idle (the rest of it).
- Pipelines compiled at start-up in idle (the 92 ms frames).
- The animated row: 4.0–4.4 ms per frame for as long as it is on screen.
- Fling leftovers (rows placed anew, glyphs new to the atlas): not
  touched.
- `PaplMessageGiveaway` "Allocation height too small": not seen in this
  round's sessions (0 criticals in 5 runs that open the three demo
  chats); demo chat 5 was not opened. Warnings "Allocating size to
  PaplHistoryListItem / PaplHistoryCanvas / PaplSidebarCanvas without
  calling gtk_widget_measure()" appear 5–9 times a session, with `0023`,
  `0024` on and off: open.

From the second opinion, taken: the cache's running total (`0025`), the
seen state per renderer and one renderer frame kept free (`0019`). Not
taken, open: images of a chat's last viewport kept for the open
transition (same thing as the prepared first screens above; the cheap
test is a bake of the current rows at `set_chat`, which the counts say
saves 12–14 ms of an open); rows as display lists (no count supports it
yet: a pooled text row binds in 1–4 ms, of which styles are the smaller
part); the composer composited apart and the bubble prepared while
typing (the send's remaining 8–13 ms); glyph keys recorded and replayed
(7–11 ms frames, 2–4 per finger run); submit and present off the main
thread (would move about 0.9 ms of the 2.0 ms p50; a large change to
GSK, not estimated further); main-thread occupancy and missed refreshes
as the measure: the tables here give frames over 16.7 ms, which is the
missed refreshes at 60 Hz.

### Checked

- `check.sh test` (982 pass) and `check.sh clippy`.
- GTK's suite, 9296 tests: reworked `0019` and the cache total on and
  off, `0023` on and off, `0024` on and off: 0 changed each time (108 not
  passing in both).
- `PP_GTK_STYLE_CHECK=1` on the phone through: tap on a chat cell, send,
  type, tap on a poll option, scroll, profile open and close, back, menu
  of a cell and its closing, another chat, search open, two letters,
  close, a built chat, back. About 1100 validations checked; the only nodes
  that differ are `revealer.top-bar` (one property, 2–6 nodes a
  validation), which differ in the old code too.
- Screenshots with `PAPER_PLANE_HISTORY_EXTEND=0
  PAPER_PLANE_HISTORY_OPEN_FILL=0` and without, three chats at three
  places and after two sends: values differ by at most 2, except a 7 px
  column at the right edge after the sends (the scroll bar fading, at
  most 6). Taps 9 hit, 0 missed both ways. Taken before `0023`–`0025`
  were in the build; not repeated with them.
- Scroll scenarios on the new build: picture fling 64–66 frames over 4 ms,
  text fling 59–68, over 16.7 ms 0–1; chat list first pass 0 over 16.7.
  Text finger gave 4–42 frames over 4 ms in identical runs, so nothing
  is read from it.
- Not checked: the real screen and a finger; `0023`–`0025` in the scroll
  scenarios; an incoming message.

## Eleventh round: the frames over 4 ms of the actions, by cause

Phone, headless, beside the user's instance. The phone was rebooted by
other work once more during the round (about 12:04); no run used below
was cut by it.

### What each frame over 4 ms does

`PP_GTK_FRAME_SLOW=4000` gives the stages of every frame drawn for over
4 ms, `watch-frames` the time before drawing; second round of each action
in a run (the first has the pipelines compiled: a fresh cache directory
gave frames of 1.1 and 1.3 s, GSK keeps its pipeline cache between runs
and the second run has none of them). Counts are frames of one action.

| action | frames | what they are |
|---|---|---|
| back | 7–13 | **slide frames**, 6–12 of them: nothing before drawing, snapshot 0.3 ms, record 1.5–2.0 ms, commands 2.2–2.7 ms, 176–260 operations in 20–25 render passes (a frame of a scrolling list: 35–50 operations, one or two passes, 1.5 ms). Both pages are drawn whole in every frame. Plus the first and the last frame: 11–16 ms before drawing (unmapping the chat page 18 % of the samples, styles 24 %) and a snapshot of 4–8 ms (the list page drawn again) |
| open the chat that was open | 10–14 | first frame: snapshot 13–15 ms (the chat page's rows drawn anew, the list's cells unmapped: 10 % of the samples); 6–9 slide frames as above; last frame 16 ms before drawing |
| open a chat, another chat | 9–19 | 3–5 frames with rows drawn for the first time (snapshot 1.9–3.9 ms, 2–3 rows each, they come between frames), 2–6 frames of 4–9 ms before drawing (a row bound in the frame, page styles), the rest slide frames of a page that changes |
| profile open | 18–20 | one frame of 35–45 ms before drawing (the dialog built: its layout 55 % of the samples, styles 27 %), one of 17–20, then 12–13 slide frames (the sheet moves over the page, the page is drawn whole under it) |
| profile close | 13–14 | 13 slide frames, then one of 54–58 ms (the dialog and its closures dropped, the bottom panel) |
| search open | 4–6 | page styles and layout 15–22 ms, snapshot 3–10 ms |
| search, a letter | 3–5 | rows made in the call that adds the items: first 24 places (one frame of 57–78 ms at the first letter), and two frames later the rest of the results, for which the list makes rows up to what it reckons fills the view by its lowest row: the 94 ms frame |
| search close | 11–15 | slide frames of the sidebar's own navigation view |
| send, incoming, typing | 2–7 | the new row bound and measured in the frame (9–16 ms before drawing), its first drawing; typing: the entry and composer, 6–11 ms |

Which nodes the passes are was counted with `PP_GTK_OFFSCREEN_TRACE`
(`0027`): of 20 nodes drawn into images of their own, 13–16 are symbolic
icons (GtkSvg draws the paths and uses them as a mask: a pass an icon,
every time it is drawn), the rest the shadow and dimming of the
transition.

### Levers: predicted and measured

| lever | predicted | measured |
|---|---|---|
| A marked node between the device pixels is shown by its nearest image (first `0026`, dropped) | slide frames 20–25 passes → 2–5, 5–6 ms → 2.5–3 | **nothing.** Not counted first: the counter added afterwards shows no marked node is ever between the pixels in a slide |
| The node GtkIconPaintable names is kept as an image (second `0026`, dropped) | passes 20–25 → 4–8, frames over 4 ms in back 7–13 → 1–3 | **nothing.** GTK makes those debug nodes only with its snapshot debug flag |
| The two pages of a transition are each one node named `pp-cache-near`, drawn from one image at any place (`0026`, `PaplSlidePage`, `PAPER_PLANE_SLIDE_IMAGE`). Counted first: time of a frame against its operations, 2.0 ms at 50 and 5.5 ms at 220, gives 1.3 ms at 15 | slide frames of back 4.9–6.4 → 1.3–2 ms; frames over 4 ms in back 7–13 → 2–3 | back: frames over 4 ms **7–15 → 2–6** (2 in 8 of 12), slide frames over 4 ms 6–12 → 0–1. The worst frame is not better, 14–38 → 21–33 ms: the first frame now also makes the image (2.4 Mpx), and the first and the last are over 16.7 ms nearly every time (1–2 → 2). Open of the chat that was open: 10–14 → 7–8. Open of a chat that is being filled: not changed (the page changes in every frame and is then drawn as it is) |
| Search results get their places three a frame, between frames (`PAPER_PLANE_SEARCH_FILL_STEP`) | first letter 78–94 → under 20 ms, in more frames | first letter worst 94 / 32 / 34 → 19 / 28 / 14 ms, over 16.7 ms 3 / 3 / 2 → 3 / 1 / 0; second letter 24–30 → 9–12 ms, over 16.7 ms 2–4 → 0. Frames over 4 ms: more (4 → 6–9, 5–6 → 11–12), each a few rows |
| A row or cell that asked for a resize is measured when it is placed | no warnings, no criticals | "Allocating size … without calling gtk_widget_measure()" 11 → 0 a session, the giveaway's "Allocation height too small" 3 → 0 |

### Actions, tenth round → now

Worst frame in ms and frames over 4 ms, three rounds, the same build with
this round's levers off and on.

| action | over 4 ms | over 16.7 ms | worst frame |
|---|---|---|---|
| open a chat, first time | 12 → 12 | 3 → 3 | 161 → 174 |
| open a chat, later | 11–13 → 9–11 | 0–1 → 1 | 15–17 → 19–20 |
| open the chat that was open | 10–14 → 7–8 | 2 → 2–3 | 22–24 → 22–26 |
| open another chat | 15–19 → 14–19 | 0 → 0–2 | 13–14 → 16–19 |
| back | 7–15 → 2–6 | 0–2 → 1–2 | 14–38 → 21–33 |
| send (group) | 3–4 → 3–4 | 0–1 → 1 | 17–23 → 17–20 |
| send (private chat) | 2–3 → 1–3 | 0 → 0 | 8–17 → 9–10 |
| incoming message at the bottom | 7 → 3–5 | 0–1 → 0–1 | 15–24 → 15–22 |
| typing a letter | 2–3 → 2–4 | 0 → 0 | 7–11 → 6–10 |
| profile open | 18–19 → 18–20 | 2–3 → 2 | 34–45 → 35–42 |
| profile close | 13–14 → 13–14 | 1 → 1 | 53–58 → 54–58 |
| search open | 5–6 → 6–10 | 1–2 → 2–3 | 23–69 → 22–29 |
| search, first letter | 4 → 6–9 | 2–3 → 0–3 | 32–94 → 14–28 |
| search, second letter | 5–6 → 11–12 | 2–4 → 0 | 24–30 → 9–12 |
| search close | 14–15 → 13–15 | 0 → 0 | 11–13 → 12–13 |

The incoming message (`PAPER_PLANE_DEMO_ECHO`) is the first measurement
of it; nothing was done for it. Scroll scenarios with `0023`–`0027` in
the build: picture fling p50 2.01, p95 4.69, 77 frames over 4 ms, none
over 16.7; picture finger 7; text fling 70, finger 14; chat list 17 and
5; taps 14 hit, 0 missed and 1, 0.

### Not done, by size

- The first and last frame of a transition (11–22 ms before drawing:
  unmapping and mapping a page's tree, styles; and with the page image,
  making it in the first frame). The image could be made before the
  transition, between frames (a press gives the lead).
- Slide frames where the page image is not used: the sidebar's own
  navigation view (search close, 11–15 frames), a sheet over a page
  (profile, 12–13 each way), a chat page that is filled while it slides.
  The first two are the same lever on other pages; not done.
- Profile built at every open (35–45 ms) and dropped at every close
  (54–58 ms): keep and rebind.
- Icons: a render pass each, every time one is drawn, in any frame that
  draws them; GSK could keep the mask image of a small node.
- Open: the row pool made in idle after start, first screens prepared,
  the wallpaper kept, `set_chat` split; the new row of a send prepared
  ahead. Not started.
- Pipelines: nothing to do for the cache (GSK writes it), the 92 ms
  frames of the tenth round did not appear in the second round of any
  run here.

### Checked

- `check.sh test` (982 pass) and `check.sh clippy`.
- GTK's suite, 9296 tests, `0026` on and off: 0 changed.
- Screenshots with `0023`–`0026` and this round's two levers on and off:
  three chats at three places, after sends, the chat list four times
  (start, after a chat, after search, after the profile), search empty
  and with a letter, the profile: values differ by at most 2, except the
  muted-bell icon of one cell in the first two list pictures (at most 8,
  340 values). Nine more starts, one lever off in each: that icon differs
  in one of eight from the first, and not in the one with everything
  off, so it is a difference between runs. Taps 9 hit, 0 missed both
  ways. What a frame in the middle of a slide shows was not compared (a
  page is up to half a device pixel from its place there).
- Not checked: the real screen and a finger; a transition interrupted by
  a swipe back.

## Twelfth round, the last: icons, rows before the first chat

Phone, headless, beside the user's instance; the phone was not rebooted
during the round. The round was cut short: what was started for chat open
was finished or taken out, nothing new was begun.

### Counted before coding

- Icons. A symbolic icon is a mask node (GtkSvg's paths as the mask of a
  colour); `gsk_gpu_node_processor_add_mask_node` draws the mask into an
  image of its own at every draw. With the page image of `0026` off, so
  that pages are drawn: 20–21 render passes a frame when a chat is left,
  8–10 when a cell's menu opens, 21–23 when the search is closed.
- Open. A chat opened more than 10 s after the last one was left makes
  every row anew: 71 rows, 71 new, 500 ms of binding (row creation 71 ×
  4.5 ms, the text widget 181 ms); another chat 59 new of 77, 380 ms. The
  first open of a run: 94 new rows, 580 ms of binding, 150 ms of
  measuring, spread over the frames of the fill.
- Wallpaper: composed for the chat area (18–23 ms, outside frames) after
  the first opens, although a picture of the window's size exists.

### Levers: predicted and measured

| lever | predicted | measured |
|---|---|---|
| The image of a small mask node is kept (`0028`): at most 64×64 logical pixels, found by the node and its place between the device pixels, like a node of `0008`; made in the frame that first draws it | passes of a frame that draws a page 20 → 5–7 (13–16 of 20 were counted as icons) | back **20–21 → 12–13**, search close 21–23 → 13–15, a cell's menu 8–10 → 5, header of a chat that opens 4.8 and 13.4 → 3.5 and 10.7 (two rounds). Less than predicted: a mask node is now drawn into an image once (the trace shows each once), what is left are gradients of 64×64 (avatars without a picture), opacity nodes and containers, not broken down further. The frame that first draws an icon pays two passes for it: most passes in one frame of back 25–28 → 30–36. Frames over 4 ms: profile open 17–22 → 12–16, profile close 12–13 → 6–8 (the page is drawn under the sheet in every frame); back, search close, open: not changed, with the page image those frames do not draw the icons |
| 72 message rows made between frames after start, before a chat is opened (`PAPER_PLANE_HISTORY_WARM`): made, bound to the last message of the first chat, settled, measured, unbound, put with the spare rows | first open: new rows 94 → about 20, binding 580 → 150 ms; its worst frame 150 → under 100 | new rows **94 → 22**, binding 587 → 129 ms, measuring 156 → 97 ms; 72 rows take 211–225 ms of idle turns of about 3 ms. The worst frame of the first open 163 → 136 and 160 → 154 ms (one run each): that frame is the page's own first layout, not rows |
| The spare rows are kept for good, not 10 s (`PAPER_PLANE_HISTORY_POOL_TTL=0`) | open after a pause: new rows 71 → 0, binding 500 → 0 ms | new rows 71 → 0 and 59 → 0, binding 498 → 0 and 379 → 58 ms. **Not made the default**: in the run without the demo's echo, the private chat opened again in the second and third round gave "Allocation height too small. Tried to allocate 0x56, but GtkBox needs at least 0x108" and a frame of 100 ms (40–58 with the rows dropped), both times; not with the echo, not with the 10 s. A row is placed at the height of what it showed before; not found where. The switch stays |
| The wallpaper of the window's size is used for a chat area it covers | no composition after an open, 20 ms outside frames | no composition; but the pattern lies elsewhere than in the picture made for the area (values differ by up to 10 over the whole wallpaper in the first opens of a chat) for 20 ms outside frames. **Taken out** |

Of what the round was to do for chat open: (a) rows made in idle after
start: built; kept for good: switch only. (b) wallpaper kept: taken out.
(c) `set_chat` split, (d) first screens prepared, (e) first and last
frame of a transition: not started. Send, incoming, typing: not started.

### Actions and scroll, final build

Frames over 4 ms, over 16.7 ms and the worst frame in ms, three rounds,
one run each: this round's levers off (`PP_GTK_PATCHES_OFF=0028
PAPER_PLANE_HISTORY_WARM=0`) → the final build, with
`PAPER_PLANE_DEMO_ECHO=4000`.

| action | over 4 ms | over 16.7 ms | worst frame |
|---|---|---|---|
| open a chat, first time | 12 → 11 | 3 → 2 | 163 → 136 |
| open a chat, later | 8–10 → 10 | 1–2 → 1 | 20 → 20–21 |
| open the chat that was open | 8–9 → 8–9 | 1–2 → 2–3 | 22–27 → 22–24 |
| open another chat | 12–28 → 16–20 | 1–2 → 1 | 18–21 → 17–20 |
| open a private chat | 9–12 → 9–11 | 1–2 → 1–2 | 18–20 → 18–20 |
| back | 2–5 → 2–6 | 1–2 → 1–2 | 17–27 → 20–36 |
| send (group) | 3–5 → 4 | 0–1 → 1 | 16–25 → 19–24 |
| send (private chat) | 1–3 → 3–6 | 0 → 0–1 | 8–12 → 7–17 |
| incoming message at the bottom | 3–6 → 5–7 | 0–1 → 0–1 | 17–26 → 15–23 |
| typing a letter | 2–3 → 2–4 | 0 → 0 | 6–11 → 7–12 |
| profile open | 17–22 → 12–16 | 2 → 2 | 32–42 → 29–38 |
| profile close | 12–13 → 6–8 | 1 → 1 | 50–54 → 46–58 |
| search open | 4–10 → 5–11 | 1–3 → 1–2 | 24–29 → 24–25 |
| search, first letter | 8–9 → 8–9 | 1–3 → 1–2 | 20–28 → 17–20 |
| search, second letter | 10–12 → 11–13 | 0 → 0 | 9–13 → 8–12 |
| search close | 14 → 13–14 | 0 → 0 | 12–13 → 11 |

Only the profile rows moved beyond the spread between runs. No action is
free of frames over 4 ms, and every transition still has one or two over
16.7 ms (its first and last frame).

Scroll, final build, one run: picture fling p50 1.98, p95 4.67 ms, 79
frames over 4 ms of 865, none over 16.7; picture finger 6 of 590 (one of
21 ms); text fling p50 2.23, p95 4.48, 75 of 847, none over 16.7; text
finger 9 of 588; chat list 17 and 4 of 473. Taps 14 hit, 0 missed and 1,
0.

Without the demo's echo (a run made by mistake): sending to the private
chat and opening it again have a frame of 40–63 ms in the second and third
round, with this round's levers off as well. Not looked into; it may be
the demo's message that never gets an answer.

### Open levers

What was not built, with what it would bring, for whoever picks this up.

- **Rows kept for good** (`PAPER_PLANE_HISTORY_POOL_TTL=0`, built, off):
  an open after a pause loses 380–500 ms of row making before and during
  the transition. Needs the stale height found first (a row reused after
  the pool outlived several chats; reproduce with the per-action script
  without the echo).
- **First screens prepared**: the rows of the chats at the top of the list
  bound and drawn into images in idle, the page shown from them. The first
  frame of an open (103–132 ms before drawing the first time, 5–17 ms
  later) and the 8–20 frames over 4 ms of the fill would go; an open
  would be the slide only, 2–3 frames over 4 ms. Large: it needs a second
  list or rows that can be bound while not in one.
- **The first and last frame of a transition** (one or two over 16.7 ms
  in every transition: 11–25 ms before drawing for unmapping and mapping
  a page and its styles, and the 2.4 Mpx page image made in the first).
  Making the image between frames when the press comes: 20–36 → about 15
  ms. Mapping the page ahead: not estimated.
- **The page image for the other slides**: the sidebar's own navigation
  view (search close, 13–14 frames over 4 ms → 2–3) and a sheet over a
  page (profile, 12–16 and 6–8 → 2–4). The same lever as `PaplSlidePage`.
- **Profile kept** and rebound: 29–38 ms at open and 46–58 ms at close,
  both → under 10.
- **The row of a send prepared while typing**: the frame of 19–24 ms
  (11–15 before drawing: the row bound and measured) → under 8; the same
  row would serve an incoming message (15–23 ms).
- **Search results on a canvas** like the chat list, not a list view:
  8–13 frames over 4 ms a letter → 1–2, and the first letter's 17–20 ms.
- **Glyphs replayed**: record and commands are 0.26 + 0.55 ms of a 1.6 ms
  scroll frame; keeping the recorded operations of a row that only moved
  would take 0.4–0.5 ms off every frame, and with it most of the 75–79
  fling frames over 4 ms that are not row work (56–73 of them).
- **Rows as display lists**: a row drawn without its widget tree; the
  rows made and bound in a fling (19 of 75 frames over 4 ms in text, 6 of
  79 in pictures) and all of the pool work above would go. The largest
  change of the list.
- **Submit off the main thread**: queue-submit and end of frame are 0.15
  + 0.19 ms of every frame, and the waits in them are what make single
  frames of 10–12 ms in a fling; 0.3 ms a frame, the tail shorter.
- **The passes left in a frame that draws a page** (12–13): gradients of
  avatars without a picture, opacity nodes. The same keeping as `0028`
  would fit the gradients; about 1 ms of a 4–5 ms frame.
- **Typing**: the composer bar's picture and the entry are drawn again at
  every letter, 2–4 frames over 4 ms of 7–12 ms. Not counted further.

### Checked

- `check.sh test` (982 pass) and `check.sh clippy`.
- GTK's suite, 9296 tests, `0028` on and off: 0 changed.
- Screenshots at scale 2.5 with this round's levers on and off, in the
  light scheme and in the dark one with a red accent: the chat list five
  times, two chats at three places and with a letter typed (the send
  button takes the accent), after a send, search empty and with a letter,
  the profile, a chat opened again; 40 pairs, values differ by at most 3.
  Not reached: a pointer over an icon, a pressed or disabled one; a cell's
  menu is a surface of its own and is not in the window's picture, it was
  counted only.
- A session of the per-action script with the echo: no criticals, with
  the levers on and off.
- Not checked: the real screen and a finger.
