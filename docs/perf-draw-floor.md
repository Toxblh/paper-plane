# What drawing a frame costs on the phone, and its floor

OnePlus 6T (Adreno 630, freedreno/turnip), GTK 4.24.2 with our patches,
`GskVulkanRenderer`, a surface of 432×888 at scale 2.5 (1080×2220 device
pixels), headless compositor on the phone. The same benches on the phone's
real screen gave the same numbers within a run's noise.

All times are of the main thread, per frame. "Work" is from the frame
clock's `update` to the end of `paint`; "draw" is the snapshot and the
renderer inside it.

## How it was measured

- `build-aux/patches/gtk/0011` prints where the draw phase went, by stage,
  as time that passed and as time on a CPU (`PP_GTK_FRAME_TIMES=N`).
- `build-aux/dev/draw-floor/floor.c` is a window with one widget that
  draws a scene anew in every frame: `floor SCENE N SECONDS`. Built in the
  phone build container (`gcc -O2 floor.c $(pkg-config --cflags --libs
  gtk4) -lm`), run on the phone in a headless phoc with
  `LD_LIBRARY_PATH` on the patched GTK.
- `GSK_DEBUG=verbose` lists the operations of every frame; that is where
  the counts of operations and render passes come from.

## The floor

| Scene | Work p50, ms | Draw mean, ms | Operations | What it adds |
| --- | --- | --- | --- | --- |
| 4×4 pixels change (`dot`) | 0.74 | 0.89 | 2 | the fixed cost |
| one colour over the screen (`colour 1`) | 0.85 | 0.74 | 2 | nothing |
| four colours, three of them translucent (`colour 4`) | 0.77 | 0.73 | 6 | nothing |
| one picture over the screen, moving (`tex 1`) | 0.81 | 0.93 | 7 | 0.2 ms for the first |
| four of them (`tex 4`) | 0.84 | 0.99 | 7 | 0.02 ms each (three are hidden behind the last) |
| 10 row pictures, scrolled (`rows 10`) | 1.13 | 1.15 | 16 | |
| 20 (`rows 20`) | 1.56 | 1.66 | 26 | |
| 40 (`rows 40`) | 1.89 | 2.16 | 46 | 0.035 ms a row picture |
| 10 row pictures, each in a rounded clip (`rowsclip 10`) | 1.41 | 1.39 | 26 | 0.025 ms a rounded clip |
| a screen of text in 10 rows (`text 10`) | 3.01 | 3.10 | 8 | 2.2 ms: about 1.5 µs a glyph |
| a screen of text in 20 rows (`text 20`) | 3.15 | 3.15 | 8 | |
| 20 bubbles with text (`bubbles 20`) | 3.95 | 3.98 | 54 | |

The fixed cost by stage, in ms (the `colour 1` scene): snapshot 0.07,
get-frame 0.04, begin (next swapchain image) 0.08, cleanup 0.04, record
0.04, commands 0.06, queue-submit 0.15, end (present) 0.23.

- An empty window costs 0.7–0.9 ms a frame here, not 3: the hardware and
  the driver leave 3 ms of a 4 ms frame.
- No stage waits. Time that passed and time on a CPU are the same within
  0.05 ms in every stage but `end`, which waits 0.05–0.13 ms in some runs.
  The present mode is mailbox with four images; neither
  `vkAcquireNextImageKHR` nor `vkQueueSubmit` blocks.
- A layer over the whole screen costs the CPU nothing. Whatever it costs
  the GPU does not come back to the thread.
- What costs is the number of operations (about 0.025 ms each: 0.01 to
  make it from the render node and 0.015 to record its Vulkan commands)
  and the number of glyphs (0.6 µs each in the snapshot, 0.8 µs in the
  renderer). A screen of text drawn glyph by glyph is 2.2 ms; the same
  screen as twenty row pictures is 0.6 ms.
- One render pass, cleared, in every scene.

So a frame of scrolling can be: 0.8 ms fixed, 0.035 ms for each row that
is a picture, and nothing for the wallpaper: 1.5 ms of drawing for twenty
rows. What the app's frame has above that is listed below.

## The app's frame against the floor

Scrolling at finger speed over rows already shown, the build before this
round, draw phase by stage in ms (mean of 300 frames):

| | Draw | snapshot | record | commands | the rest | Operations | Passes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Floor, 20 row pictures | 1.66 | 0.23 | 0.22 | 0.54 | 0.67 | 26 | 1 |
| Text chat, 42 rows mapped, row images | 3.23 | 1.02 | 0.45 | 0.85 | 0.91 | 65 | 1.1 |
| Picture channel, 5 rows mapped | 3.96 | 0.53 | 1.51 | 1.21 | 0.71 | 107 | 1.1 |
| Chat list | 5.40 | 1.27 | 1.70 | 1.55 | 0.88 | 130 | 7.3 |

What was above the floor, from the list of operations of one frame and a
profile:

- The region that is drawn was three rectangles, one on top of the other
  (the list beside a scrollbar that is a few pixels wider where its slider
  is), and GSK walks the tree once for each: the wallpaper three times,
  rows that cross from one into the next twice. The pass loaded the old
  content of the image, which a tiler copies in before it draws.
- The bar under the history was drawn again in every frame, node by
  node: 14 operations (shadows, rounded boxes, glyphs).
- All mapped rows were snapshotted and placed, though two of three are a
  screen away.
- The list asked GTK where it is in the window once a frame: a walk up
  the tree with a matrix at each step, 0.4 ms.
- A row with a photo is too large for an image, so its caption, name and
  footer were drawn glyph by glyph: 305 glyphs in 10 runs in the frame
  looked at.
- The chat list draws its avatars through render passes of their own
  (seven a frame: a scaled picture, a mask, a cut-out border) and its
  text glyph by glyph (450 glyphs).

## Levers: predicted and measured

One run each, the switch against the default on one build; work per frame
p50 and frames over 4 ms, scrolling at finger speed.

| Lever (switch) | Predicted | Measured |
| --- | --- | --- |
| The region drawn in one go when it nearly fills its extents (`gtk/0012`, `PP_GTK_PATCHES_OFF=0012`) | text chat 65 → 50 operations, −0.3 ms | against the build before this round: 65 → 40 operations (with the two below), 4.13 → 3.67 ms, loads 1 → 0. With `0012` off on the new build 160 operations and 5.33 ms: rows left out of the snapshot make the region a band a row, so the two go together. Chat list 154 → 110 operations, 6.82 → 6.42 ms |
| The bar under the history as an image once it has not changed for 0.7 s (`PAPER_PLANE_BAR_CACHE=0`) | −15 operations, −0.3 ms | 52 → 40 operations, 3.79 → 3.67 ms, over 4 ms 239 → 196 of 590. A third of the prediction: an operation next to others of its kind costs less than the mean |
| Rows a screen away that have their image are not snapshotted (`PAPER_PLANE_HISTORY_CULL=0`) and are placed once, out of sight | snapshot −0.4 ms, layout −0.4 ms | snapshot 1.00 → 0.79 ms; work p50 3.57 → 3.67 with the snapshot alone, 3.67 → 3.52 with the placing: within the noise of single runs. Not shown to help |
| The list's place in the window asked four times a second, not every frame | −0.4 ms before drawing | not measured apart from the others |
| The parts of a row that is too large marked on their own (`PAPER_PLANE_ROW_CACHE_PARTS=0`) | picture channel 86 → 45 operations, −1.1 ms | 85 → 66 operations, 4.24 → 3.68 ms, over 4 ms 378 → 226 of 588; record 1.41 → 1.20, commands 1.02 → 0.84. Half of the prediction: the photo's own nodes and the parts that are one node stay |

Not done, with what each would give by the floor's numbers:

- The wallpaper as a subsurface the compositor keeps
  (`GtkGraphicsOffload`): nothing for the thread; a layer over the screen
  costs it 0.02 ms. It would save the GPU a full-screen copy a frame,
  which no frame waits for.
- The whole history as tiles: the rows are images already (0.035 ms
  each); tiles would take 20 operations to 3, about 0.4 ms, and need the
  tiles redrawn when a row changes.
- Partial present: GDK does it already (the region of each swapchain
  image is kept and only the damage is drawn and presented).
- A clear in place of a load: `0012` gives it when the region is one
  rectangle.
- The snapshot: 0.8 ms in the text chat against 0.23 for the same number
  of pictures. A fifth of it is the wallpaper widget and the widgets
  between the window and the list, drawn again because the list under
  them changed; the rest is a snapshot object, a walk over the row's
  nodes and a transform node for each visible row.

## Where it stands

Work per frame, one run (`real-bench.sh --headless`), before this round →
after:

| Scenario | p50 | p95 | max | over 16.7 ms | over 4 ms | draw mean | operations |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Picture channel, fling | 4.38 → 4.07 | 12.6 → 12.5 | 37 → 38 | 24 → 17 of 831 | 575 → 438 | 4.21 → 3.94 | 113 → 83 |
| Picture channel, finger speed | 4.52 → 3.68 | 6.12 → 5.58 | 12.6 → 13.7 | 0 → 0 | 485 → 226 of 588 | 3.96 → 3.31 | 107 → 66 |
| Text chat, fling | 6.15 → 5.99 | 11.5 → 11.3 | 27 → 30 | 21 → 20 of 847 | 705 → 664 | 4.01 → 3.80 | 101 → 69 |
| Text chat, finger speed | 4.13 → 3.52 | 6.92 → 6.51 | 9.9 → 11.4 | 0 → 0 | 342 → 159 of 586 | 3.23 → 2.88 | 65 → 39 |
| Chat list, 1500 px/s | 6.73 → 6.51 | 9.58 → 9.62 | 56 → 52 | 8 → 7 of 461 | 451 → 455 | 5.40 → 5.23 | 130 → 114 |

No scenario is under 4 ms in every frame. At finger speed the median
frame is, and what is left of it in the text chat is: 0.9 ms fixed,
0.85 ms snapshot, 0.36 ms record and 0.63 ms commands for 39 operations,
and 0.6 ms before drawing (placing the rows, the scroll handlers). A
fling adds the rows that come into the mapped screen: their first
placing, snapshot and glyphs.

The chat list is drawing alone (0 frames over 4 ms before it): 114
operations and seven render passes a frame. By the floor, a cell that is
one image is 0.035 ms: fifteen cells and the fixed cost are 1.4 ms. What
it takes: no node that needs a pass of its own (avatars decoded at the
size they are shown at and drawn as plain textures in a rounded clip, no
scale and no mask node), and each cell's content inside a debug node with
the message `pp-cache` (`utils::render_node::RestingImage` does that for
a widget), kept as the very same node while the cell does not change, and
placed on whole device pixels: `gtk/0008` draws a marked node as it is
when it comes between the pixels at another place than its image was made
at, which is every second cell at scale 2.5 unless the row height is even
and the scroll value a multiple of 0.4.

A message row as one widget that draws itself would take the snapshot
(0.85 ms) and the placing (0.4 ms) near the floor's 0.23 ms; it does not
change the renderer's share, which images already took.

What was done about the chat list and the rest after this is the fifth
round in `docs/perf-scroll-frame.md`.
