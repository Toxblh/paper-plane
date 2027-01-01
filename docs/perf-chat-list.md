# The chat list on its own canvas

Round of 2027-01-01, branch `perf-list`. All numbers here are from a Mac
(stock Homebrew GTK 4.24.2 and libadwaita 1.9.1, none of the patches of
`build-aux/patches`, GL renderer, 120 Hz), demo mode with
`PAPER_PLANE_DEMO_STORM=600`, window 432x889, the Devel action
`sidebar.bench "PX_PER_FRAME:FRAMES"` (`src/ui/session/sidebar/perf.rs`).
CPU ms of the main thread. Paint on the Mac has no image cache and is not
what the phone pays; the counts of operations inside frames are what carries
over. Nothing here was run on the phone.

## Buckets before (GtkGridView, `PAPER_PLANE_SIDEBAR_OFF=canvas`)

First pass at 1500 px/s (12.5 px per frame, 800 frames), pointer away:

| bucket, inside frames                   | count | per frame |
|-----------------------------------------|-------|-----------|
| rows bound                              | 74-75 | 0.09      |
| rows measured                           | 180   | 0.23      |
| rows allocated                          | 155   | 0.19      |
| rows snapshot                           | 230   | 0.29      |
| layout phase                            |       | p50 0.18 ms, p95 0.64-0.69 |
| frames over 4 ms                        | 11-18 |           |

A bind is 430-500 us, a measure 90-110 us, a first snapshot 75-85 us: a row
that enters costs 0.6-1.0 ms and GridView pays it in the frame that shows
it, plus the restyle of the recycled row. With the pointer resting over the
list the layout phase was 1.0 ms at p50: hover moves from row to row every
frame and each move restyles (what patch 0005 removes on the phone).

## Bound

A scroll frame has to move what is on screen: O(1), one transform. A row
that enters has to be bound, measured and drawn once, which is 0.6-1.0 ms on
the Mac whoever does it; at 1500 px/s that is 21 rows a second, at a fling of
6000 px/s 85 rows a second, so 2-9 % of the time between frames. None of it
has to be inside a frame. Predicted for the frame: 0 binds, 0 urgent cells,
list work under 0.05 ms, layout phase at the cost of the window's own walk.

## Shape

`canvas_list.rs`: the list is one canvas that a frame moves by a transform.
Cells (`child` > the pooled `Row`) stay children of the canvas for good and
never change parent or order. Entries mirror the model with the identity of
the items, heights are kept per entry, the view is anchored on its first
visible entry. Between frames, with the deadline of the next frame
(`perf::frame_due`), cells are bound, measured, placed and drawn into a
scratch snapshot ahead of the scroll: a third of a page plus 0.3 s of the
current speed. A chat that moves keeps its cell and its height (`cell.move`);
a row on screen that changes while frames run is brought up to date between
frames (`row.deferred`, `cell.refresh`). Hover is frozen while the view
moves. At most 72 cells exist (`CEILING`), 28 are made ahead (`WARM`), at
most 20 spares keep their chat (`SPARES_BOUND`); `PAPER_PLANE_SIDEBAR_CHECK=1`
compares the entries with the model and the cells with the entries after
every change and counts `check.bad`.

The CSS names are the grid view's (`gridview.navigation-sidebar > child >
widget`), so `style.css` is untouched.

`folder_pager.rs`: the pages of the two folders next to the one on screen
are mapped out of sight in a quiet moment and not drawn, and their lists
draw their cells ahead; the frame that shows such a page only moves it.

## Prediction and measurement

Scroll, first pass at 1500 px/s, then second pass, then 6000 px/s:

| pass          | list    | mean | p50  | p95  | >4 ms | layout p50 / p95 | binds | urgent | measures | allocs |
|---------------|---------|------|------|------|-------|------------------|-------|--------|----------|--------|
| first         | grid    | 1.82 | 1.58 | 2.85 | 11-18 | 0.18 / 0.66      | 74    | -      | 180      | 155    |
| first         | canvas  | 1.58 | 1.42 | 2.28 | 7-9   | 0.06 / 0.30      | 0     | 0      | 146      | 73     |
| second        | grid    | 1.62 | 1.53 |      | 1-2   | 0.23 / 0.79      | 87    | -      |          |        |
| second        | canvas  | 1.52 | 1.45 |      | 0     | 0.07 / 0.27      | 0     | 0      | 6        | 3      |
| 6000 px/s     | grid    | 1.60 |      |      |       | 0.21 / 0.88      | 32    | -      |          |        |
| 6000 px/s     | canvas  | 1.35 |      |      | 0     | 0.08 / 0.35      | 0     | 0      |          |        |

The list's own work in a frame of the second pass: `list.allocate` 0.014 ms,
`canvas.relayout` 0.003 ms, `canvas.snapshot` 0.005 ms. Predicted 0 binds
and under 0.05 ms: met. At 18000 px/s (150 px per frame) still 0 binds and 0
urgent cells in frames, against 433 binds in frames for the grid. The frames
over 4 ms that remain in the first pass are paint only (first use of shaders
and textures in the first frames), the same with the grid.

The measures that remain in frames of the first pass (146) are GTK asking
again after the row asked for a resize when it was bound: the answer is
cached and the whole costs 0.015 ms a frame, but the request reaches the
window, so about one frame in ten walks the window's layout (+0.15 ms).
Not removed.

Pointer resting over the list while it scrolls: grid layout p50 1.0 ms,
canvas 0.06 ms (hover frozen while the view moves, `hover-freeze`).

Chats reordering while the list scrolls (`PAPER_PLANE_DEMO_STORM_LIVE=
9:400:25`, 400 frames): grid 43-82 frames over 4 ms, layout p50 0.45-0.60,
p95 1.15-1.36, 29-31 binds in frames; canvas 16-17 frames over 4 ms (paint of
the first frames), layout p50 0.18-0.19, p95 0.71-0.83, 0 binds in frames,
4352 cell moves, 332 model changes at 0.066 ms each. A move gives every cell
of the band its new place (0.12 ms per change for about 25 cells): O(band),
not O(1).

Folder switch, the frame that first shows a folder made ahead (times of a
loaded machine, about 2.5 times the quiet ones; compare the counts):

| list                         | layout ms      | row measures | row allocs | row snapshots |
|------------------------------|----------------|--------------|------------|---------------|
| canvas, `rest-pages` off     | 9.0 / 13.4 / 11.8 | 28        | 14         | 14            |
| canvas                       | 1.3 / 0.2 / 0.3   | 0         | 0          | 0             |

The work moved to a frame in which nothing moves, 0.35 s after the switch
before (28 measures, 14 allocations, restyle of the page: 7-9 ms on the
loaded machine). Going back to a folder already shown: 14 row snapshots and
1.9-4.2 ms of layout before, none after.

Start-up: the first frame is 817-1297 ms of CPU with either list (shaders,
fonts); the list's part of it is ten cells made in that frame, 111 ms, of
which 92 ms is the first text measure. Time to the first chat row: grid 2346
and 1601 ms, canvas 2235 and 1358 ms (two runs each, interleaved).

Memory: resident size after start 333-351 MB with either list, no difference
above the noise of 8 MB.

## Failures and corrections

- The first baselines were taken at 900x600 because the resize right after
  start did not take; discarded, the runner now retries and reports.
- The canvas list first showed 3-4 ms of layout per frame. Cause: the
  pointer over the window, hover restyle on every frame. Fixed by freezing
  hover while the view moves; the switch `pointer` takes the pointer away
  from both lists for a fair A/B.
- `css_changed` is not in gtk4-rs 0.11's `WidgetImpl`; the padding is read
  again at every allocation instead.
- A cell drawn ahead is not pixel-identical to one drawn by a frame when its
  preview has an emoji: 213 pixels at 432x889 (one glyph), 2221 at 2.5x (the
  line), a sub-pixel shift; everything else is identical in one-line and
  three-line mode at 432x889, 360x673 and 2.5x. `draw-ahead` off gives
  identical pixels. Cause not found: the scratch snapshot gives another text
  node than the frame does. Open.
- The first version of the resting pages left 7 of 14 rows to be drawn by
  the frame that showed the page (rows that loaded a picture after they were
  mapped); a second quiet pass now draws the resting pages again.

## Not done, and why

- One self-drawn row in place of the widgets of a cell: the bound says no
  for scrolling, since no part of a cell's style, layout or first snapshot is
  left in a frame. It would shorten the 0.6-1.0 ms of making a cell ready
  (the bind is 430-500 us of it), which is idle time, and the first frame of
  start-up.
- Opening the archive: the frame binds 11-12 cells (13-16 ms on the loaded
  machine); the grid binds them before the frame instead, so the wait is the
  same. Needs the archive page made ahead like a folder.
- Opening search: 55-79 ms of layout and 124-170 ms of paint in one frame
  with either list; not in the list. Not looked into.
- Two to four frames after a folder switch starts, a layout of 4-7 ms
  (loaded machine) with nothing of the list in it, with either list. Cause
  not found.
- The stories strip was not measured on its own.

## Switches (`PAPER_PLANE_SIDEBAR_OFF`, comma separated)

`canvas` (the grid view as before), `prepare`, `draw-ahead`, `lead`,
`defer-mapped`, `keep-bound`, `hover-freeze`, `rest-pages`, `pointer`.
`PAPER_PLANE_SIDEBAR_BENCH=0:FRAMES` records the frames from start-up;
`sidebar.dev-list` (`state`, `activate:N`, `focus:N`, `key:NAME`, `menu:N`,
`scroll:PX`) looks at the list and drives it.

## Verified by hand through `sidebar.dev-list` and screenshots

Activation opens the chat and back returns to the list at its place; Up,
Down, Home, End, Page Down move the focus and scroll; Return opens; the
selection follows in the wide layout; the row menu opens with its eight
items. Not verified with real input: touch (tap, long press, row swipe, tap
during a fling), drag, a screen reader, Tab order.

## To check on the phone

`bench-list` at 1500 px/s, first and second pass, default against
`PAPER_PLANE_SIDEBAR_OFF=canvas`: operations inside frames, `cell.urgent`
must be 0; live reordering; a folder switch with and without `rest-pages`,
and the cost of the quiet frame that maps a resting page; idle frames with
resting pages (nothing should tick there); whether patch 0008 bakes the
image of a cell drawn ahead; the emoji line at scale 2.5; touch as listed
above.
