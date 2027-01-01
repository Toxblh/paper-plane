# Contributed performance patches for GTK and Pango

Origin of `gtk/0001`–`0004` and `pango/0001`: contributed performance
patches, written and measured outside this repository against GTK 4.22.3 /
4.22.5 and Pango 1.57.1. They are copied here unchanged, except for the one
file named `*.gtk-4.24.patch`, which is our rebase (see below).
`gtk/0005`–`0017` are ours, written against GTK 4.24.2 from what a scroll
frame costs on the phone ([docs/perf-scroll-frame.md](../../docs/perf-scroll-frame.md)).
None of them is upstream.

Nothing here touches system libraries. Where they are used:

| Build | GTK | Patches applied |
| --- | --- | --- |
| Devel Flatpak (`build-aux/io.github.toxblh.Strizh.Devel.json`) | 4.22.4, built as a module | `gtk/0001`–`0004` (after `../gtk-reversed-list.patch`); GTK is built without Vulkan there, so `0001` and `0003` change no compiled code |
| Phone (`build-aux/dev/build-phone.sh gtk`, opt-in `PP_PATCHED_GTK=1`) | the distro's version, rebuilt from its source package into the app prefix | `gtk/0001`, `0002`, `0004`–`0017` by default (`PP_GTK_PATCHES`); `pango/0001` with `PP_PATCHED_PANGO=1` |

## gtk/

- `0001-vulkan-cache-present-mode.patch`: the Vulkan present modes are queried
  once per surface instead of on every swapchain recreation (on Wayland that
  query is a round trip to the compositor).
- `0002-gpu-no-readback-of-instance-color.patch`: the generated shader ops
  wrote a colour into the instance buffer and then multiplied its alpha by the
  opacity in place, which reads back from mapped GPU memory. It is now computed
  in a local array and stored once. Same arithmetic. This is the one that
  matters for every frame: each glyph, colour, rounded colour, border and
  shadow is such an instance. Measured by its author on an Intel GPU with the
  Vulkan renderer: `gsk_gpu_colorize_op` 780 → 54 perf samples, the whole
  `gsk_renderer_render` 2380 → 1196, in a 15 s text scroll. The gain depends on
  the kind of memory the driver hands out; see below.
- `0002-gpu-no-readback-of-instance-color.gtk-4.24.patch`: **our rebase** of
  the same change for GTK 4.24, where the generated line reads
  `pass->opacity` instead of `opacity` and the original no longer applies.
  Checked by generating the C source of every shader with the stock and the
  patched generator from the 4.24.2 tarball: the only difference is the
  intended one (the in-place `*=` became four stores). Not reviewed by the
  author of the original.
- `0003-vulkan-reuse-swapchain-on-resize.patch` (needs `0001`): while a window
  is being resized, Vulkan swapchain images are allocated rounded up and
  reused. For interactive resizing on a desktop; its author lists known limits
  (a possible protocol error in rare orders of events). The phone build leaves
  it out: there a resize is the on-screen keyboard opening.
- `0004-label-cheap-minimum-wrap-width.patch`: the minimum width of a
  `GtkLabel` that wraps with `PANGO_WRAP_WORD` is read off the unwrapped layout
  instead of laying the text out at width 0. Measuring 50 new labels:
  10.9–13.0 → 6.3–7.5 ms. Labels with `WORD_CHAR` keep the old path, and that
  is what the message text of this app uses, so for the chat history it
  changes little.
- `0005-css-recompute-change-flags-in-validation.patch`: a CSS node whose
  style was first computed outside validation (every widget made during
  layout: list rows) keeps a change mask that was computed without the
  ancestors and is too wide, so it is recomputed at every state change of an
  ancestor, which a touch causes twice. Inside validation the mask is now
  computed again. Rig, per tap in a chat of 114 rows: the lift 0.8 → 0.3 ms,
  140 → 7 nodes recomputed ([docs/perf-style-validation.md](../../docs/perf-style-validation.md)).
  Phone, scrolling: no change, as predicted (nothing changes state).
- `0006-gpu-cache-glyphs-without-ink.patch`: a glyph without ink (a space)
  never got an entry in the glyph cache, so every space of every text node
  went through `gsk_reload_font` on every frame, which copies a fontconfig
  pattern whenever two fonts take turns (5.2 % of the main thread's CPU in
  the picture channel). Such glyphs now get an entry without an image. The
  same patch drops a font reference that the cache entry leaked. Phone
  (headless, see the doc), work per frame, mean: picture channel 8.12 →
  7.49 ms with `0007`; chat list 8.28 → 6.49 ms; text chat no change.
  Predicted for the picture channel: −0.45 ms.
- `0007-memory-rgb-to-rgbx-fast-path.patch`: a texture of 3 bytes a pixel
  (what a decoded JPEG is) was converted for upload one pixel at a time
  through floats (`gdk_memory_convert_generic`, 7.2 % of the CPU in the
  picture channel, all of it in the frames that show a new photo). The
  byte-copying functions that already exist are now used for RGB → RGBX too.
  Phone, picture channel: mean −0.4 ms, p95 about 30 → 26 ms. Predicted:
  −0.6 ms mean.
- `0008-gpu-cache-marked-nodes-as-images.patch`: a debug node with the
  message `pp-cache` says that its child only moves from frame to frame. The
  renderer draws the child into an image the first time and draws the image
  after that, for as long as the very same child node comes. The app marks
  the rows of the chat history that have not changed for 120 ms
  (`row_cache` in `src/ui/session/content/chat_history/history_list.rs`,
  off with `PAPER_PLANE_ROW_CACHE=0`), and puts them on the device pixel
  grid, where the image has the same pixels as the row. Without the patch
  the mark does nothing. All images together are at most 4 phone screens
  (40 MiB; `PP_GTK_NODE_CACHE_PIXELS`), the ones not drawn for the longest
  go first. Phone (headless), scrolling at finger speed over rows already
  shown, work per frame p50 / p95, frames over 4 ms: picture channel
  4.35 / 6.86 ms, 408 of 593 → 3.39 / 5.13 ms, 157 of 589; text chat
  5.18 / 7.31 ms, 585 of 589 → 3.92 / 6.29 ms, 265 of 588. Predicted from
  the profile: −1.9 ms in the picture channel, −1.5 ms in the text chat.
  The price: the frame that first shows a marked row draws it twice as
  dearly (3 frames over 16.7 ms in the picture channel where there were
  none), which is why rows are not marked during a fling. Since then the
  patch makes at most one new image a frame (the other marked nodes are
  drawn as they are until their turn), and the app marks only rows under
  400 000 device pixels (`PAPER_PLANE_ROW_CACHE_PIXELS`): the image of a
  row with a photo took 25–35 ms of the frame that first showed it. With
  both, scrolling at finger speed has no frame over 16.7 ms in either chat
  (longest 12–13 ms); the picture channel is back at p50 4.4 ms, the text
  chat keeps its gain. An image belongs to a node and to its place between
  the device pixels in quarters (the fractions of its place times the
  scale): a node that comes at another quarter gets a second image, and
  one that is on no quarter is drawn as it is, never resampled. So a cell
  of a list at scale 2.5 without `0015`, on a whole pixel in one frame and
  half a pixel off in the next, has two images. The app
  also marks the bar under the history and the parts of a row that is too
  large as a whole (`mark_parts` in `src/utils/render_node.rs`).
- `0009-vulkan-keep-freed-device-memory.patch`: device memory that GSK
  frees is kept (48 MiB per memory type, `PP_GTK_VK_POOL_MB`) and handed
  out again for a request of the same size, sizes rounded up to four steps
  per power of two. Allocating and freeing an image of a megabyte or more
  is a system call of milliseconds to tens of them with freedreno, and GSK
  does it in the frame that first shows a picture or draws something
  offscreen: those calls were the leaves of most stacks of frames over
  24 ms. Phone (headless), picture channel, one run each: fling frames over
  16.7 ms 74 → 59, p95 27.4 → 24.7 ms; finger-speed scroll p95 7.1 → 5.3 ms.
  No prediction was made for this one.
- `0010-gpu-keep-pipelines.patch`: compiled shader programs (GL) and
  pipelines (Vulkan) are kept for as long as the renderer's cache lives;
  GSK collects them like any other cache entry after 15 s without use and
  compiles them again in the frame that needs one. What it gives is in
  `docs/perf-actions.md`. Both halves compile; the Vulkan one is the one
  the phone runs.
- `0011-gpu-frame-times.patch`: a measuring tool, off unless
  `PP_GTK_FRAME_TIMES=N` is set. Every N drawn frames it prints one line
  to stderr: the mean of each stage of drawing in microseconds, as time
  that passed and as time the thread was on a CPU (where the two differ
  the thread waited: for the GPU, the compositor or a lock), and the
  operations, render passes and passes that load their target per frame.
  The stages: `snapshot` (widgets to render nodes), `get-frame`, `begin`
  (the next swapchain image), `cleanup`, `record` (render nodes to GSK
  operations), `sort`, `commands` (Vulkan commands), `queue-submit`, `end`
  (present). `docs/perf-draw-floor.md` is made with it.
- `0012-gpu-draw-near-rectangular-regions-in-one-go.patch`: GSK walks the
  node tree once for every rectangle of the region it draws, and draws
  what lies under two of them twice. A list that scrolls beside its
  scrollbar is a region of three bands of nearly the same width, and with
  rows left out of the snapshot it is a band for every row. When the
  rectangles fill their extents but for a fifth, the extents are drawn as
  one rectangle; that pass then also starts from a clear and not from the
  old content of the image (`loads` 1 → 0 per frame). Phone (headless),
  scrolling at finger speed, operations per frame and work per frame p50
  without → with: text chat 160 → 40, 5.33 → 3.67 ms; picture channel
  115 → 86, 4.55 → 4.54 ms; chat list 154 → 110, 6.82 → 6.42 ms.
  Predicted for the text chat from the list of operations of one frame:
  65 → 50 operations, −0.3 ms (against the build before the rows were
  left out of the snapshot, which had 65 and 4.13 ms).

- `0013-im-wayland-cursor-rect-of-focused-only.patch`: every text widget
  that was ever focused keeps a Wayland input context, and each context
  worked out where its cursor is on the surface after every layout: a walk
  from the widget to the window in every frame of a scroll, for cursors
  the compositor is told nothing about. Now only the focused context does
  it, and one that gets the focus (or whose window gets it) works it out
  then. In the profile of the text chat at finger speed the walks were
  3.6 % of the thread, 0.15 ms a frame. Measured on one build, with and
  without (`PP_GTK_PATCHES_OFF=0013`): work per frame mean 3.77 → 3.64 ms,
  p50 3.38 → 3.30 ms. Typing with the on-screen keyboard was not tried on
  this build.
- `0014-css-style-count.patch`: a measuring tool, off unless
  `PP_GTK_STYLE_COUNT=N` is set. Every N style validations that computed
  something it prints one line to stderr: the styles computed inside
  validation and outside it (a widget measured before its first
  validation), the nodes validation visited, and the names of the nodes
  computed most with the changes that led to it.
- `0015-list-cells-on-device-pixels.patch`: a list places its cells on
  whole logical pixels. At scale 2.5 a scroll then moves the content by 2
  and 3 device pixels in turn and a cell is on a whole device pixel in one
  frame and half a pixel off in the next. Where the scale has a fraction
  the cells now follow the scroll value rounded to the device grid: a step
  is one device pixel and a cell keeps its place between the pixels, so
  one image of it (`0008`) fits every frame. Whole scales are as before.
  Predicted for the chat list at 1500 px/s: render passes 3.5 → 1.4 a
  frame, work p50 4.75 → 3.6 ms. Measured on one build, with and without:
  operations 37 → 25 and passes 2.1 → 1.4 a frame, record 0.51 → 0.36 ms,
  work p50 4.26 → 4.31 ms: the drawing got cheaper, the frame did not get
  shorter within what two runs can tell apart. At the edge of the list a
  strip of under one logical pixel can show the background for a frame:
  the cells are moved back by the fraction and the next cell is made when
  the whole-pixel position reaches it.
- `0016-list-keep-size-while-rows-stay.patch`: a list sets the position
  of its anchor at every change of the scroll value, and setting it asked
  for a new size of the list every time: the whole window was measured
  and every widget from the window down to the list allocated again in
  every frame of a scroll (in the profile of the chat list at finger
  speed: 22 % of the thread in layout, 11 % of it the list itself, and
  6 % in measuring the window). The size of a list comes from its rows,
  so when setting the position gave no row a widget and took none away
  the list is only allocated anew. Predicted: −0.5 ms a frame at
  600 px/s, −0.35 ms at 1500 px/s. Measured on one build, with and
  without, two runs each: work per frame mean 3.90 / 3.89 → 3.26 /
  3.16 ms at 600 px/s (p50 3.38 → 2.68), 4.20 / 4.32 → 3.85 / 3.65 ms at
  1500 px/s (p50 4.08 → 3.57). A first version that compared the
  tracker's position and range gave nothing (3.77 → 3.69 ms at 600 px/s,
  inside the spread of the runs): a grid
  view's range changes with the scroll position in nearly every frame.
- `0017-widget-live-transform.patch`: a widget that is allocated with
  another transform and nothing else makes its parent draw again, and so
  every ancestor up to the window: a frame of a scroll went through the
  snapshot of some fifteen widgets to put the same nodes together, and
  `gtk_widget_queue_allocate` alone asks for the same. A child with the
  data `pp-live-transform` (the history's canvas sets it; the patch sets
  it on the slider of every `GtkRange`) is drawn by its parent through a
  transform node whose transform can be replaced: its bounds are fixed
  when the parent draws (a pixel more than the parent's padding box when
  the parent clips, else the parent's border box with the child where it
  is), and it takes no part in the search for opaque areas, so nothing
  above it depends on where the child is. A move then replaces the
  transform, invalidates the child's area on the surface and leaves every
  render node. A widget with the data `pp-quiet-allocate` (the history's
  list; the trough of a range) is not drawn again just because its layout
  was asked for. Predicted: snapshot −0.4 ms in a frame that only scrolls.
  Measured, same build with and without: text chat at finger speed
  snapshot 0.72 → 0.46 ms, p50 2.40 → 2.09 ms; picture channel snapshot
  0.51 → 0.11 ms, p50 2.63 → 2.14 ms. `PP_GTK_LIVE_COUNT=N` prints after
  every N moves how they ended. Two versions failed first: bounds equal to
  the parent's clip made the snapshot drop the clip (rows were drawn over
  the header), and an invalidated area one pixel larger than the list
  drew the bars next to it again in every frame (three passes for one).
- `0018-gpu-slow-frames.patch`: for finding what a slow frame did, not a
  change of behaviour. `PP_GTK_FRAME_SLOW=US` (with `PP_GTK_FRAME_TIMES`
  of `0011` on) prints a line for every frame whose drawing took longer:
  `pp-frame-slow t=… draw_us=… <time passed per stage> on_cpu_us=… ops=…
  passes=… loads=… images=… image_px=…`, `t` being the monotonic time the
  frame began at and `images` the images `0008` made in it. The tables of
  the eighth round in `docs/perf-scroll-frame.md` are made of these lines.
- `0019-gpu-images-between-frames.patch`: `0008` makes the image of a
  marked node in the frame that first shows it, which draws the node twice
  over (1 to 3 ms more on the phone), so the history did not mark rows in
  a fling at all. A renderer with this patch has the data `pp-bake` on
  itself, and `gsk_renderer_render_texture` of a debug node named
  `pp-bake` makes no texture (it returns `NULL`): the marked nodes below
  its child get their images in a frame of their own that shows nothing
  and that nobody waits for. The child is a debug node named `pp-row`,
  which frames draw too: from it the renderer knows the colour state, the
  scale and where between the device pixels rows lie; on the way down to
  the marked nodes only containers, clips, debug nodes and translations
  are followed. Nothing is made when all frames of the renderer are busy;
  the frame that shows the node makes the image then. Predicted for a
  fling through a text chat: operations 68 → 38 a frame, p50 4.1 → 3.0 ms,
  frames over 4 ms 420 → 120 of 850. Measured: operations 35, p50 3.2 ms,
  frames over 4 ms 312 (what kept them over 4 ms was the layout after a
  row is bound, see `0020`); in the picture channel 245 → 113. A first
  version took the place between the pixels from the last marked node a
  frame had drawn: the parts of a large row lie elsewhere, and a photo
  came out shifted by a fraction of a pixel (19 % of the colour values of
  a screenshot differed, by up to 152); with `pp-row` it is 0.1–0.4 %, by
  at most 2.
- `0020-widget-settle-between-frames.patch`: a list row that is given its
  content between two frames asked for a new size, and the next frame
  validated its styles (1.1 ms on the phone) and measured and laid out
  every widget from the window down (1.7 ms), for a row that is not shown
  yet: four frames in ten of a fling. A widget with the data
  `pp-resize-stop` keeps requests for a new size or layout (its own and
  those from below) to itself; the action `pp.settle`, which no widget
  has, validates the styles of the widget and of everything below it at
  once (`gtk_widget_activate_action` returns true for it, false on a GTK
  without the patch). The history sets the data on a row, binds it, settles
  it, measures and allocates it, and takes the data off. Predicted: frames
  over 4 ms in a text fling 313 → 60. Measured: by the renderer's own clock
  (layout and drawing) 129 → 20; by the bench (everything between the
  start of a frame and its end) 313 → 283, p95 7.9 → 5.5 ms, mean 4.0 →
  3.4 ms: the time before the drawing fell from 3.5 to 1.7 ms, and the
  frames were still over 4 ms by their drawing.
  Since the ninth round the bake also uploads the textures of the texture
  nodes below the row, marked or not, so a photo of any size is on the GPU
  before the frame that shows it (frames of 26–36 ms in a picture fling:
  2–3 → 0–1), and the chat list bakes the cells it draws ahead the same
  way (first pass over the list: frames over 16.7 ms 5 → 0, longest 65 →
  6–8 ms).
- `0021-widget-draw-stop.patch`: two things asked the history's canvas to
  draw again in 57 % of the frames of a fling. A kept row that is unmapped
  when it is recycled queues a draw, which went up to the canvas: a widget
  with the data `pp-draw-stop` keeps `gtk_widget_queue_draw` to itself.
  And `gtk_widget_allocate` of a row that is not mapped, with a new
  transform, queued a draw of its parent: now only for a mapped child.
  Predicted: canvas draws in a 15 s text fling 475 → about 130 (15 % of
  the frames); measured 475 → 121–125, frames over 4 ms 230–265 → 39–66.
  A widget with the data `pp-draw-trace` and `PP_GTK_DRAW_TRACE=N` print
  who asked for its draws (`pp-draw-trace Type=count …` every N).
- `0022-css-focus-chain-change.patch`: a focus move takes `:focus-within`
  off every widget from the old focus up to the window and puts it on
  every widget down to the new one; a state change of the window reaches
  every CSS node below it. Widgets that hold both the old and the new
  focus now keep the flags, and the flags of the focus chain have a change
  bit of their own, so only styles that a `:focus-within` or
  `:focus-visible` selector can reach are looked up again. Predicted: the
  frame of leaving a chat 28–38 → 12–15 ms. Measured: 33–39 → 30–36 ms.
  The prediction was wrong: the tree-wide style pass of leaving a chat
  comes from the page's place among its siblings (the navigation view
  shows and hides a page), not from the focus. What it does give: styles
  computed when the search opens 892 → 376, nodes visited when it closes
  9050 → 4722, its slowest frame 25–37 → 23 ms.

- `0019` again (tenth round): what the bake has seen (colour state, scale,
  origin) is kept per renderer, not in one global, and a bake is made only
  while two renderer frames are idle, so one stays free for the next
  presentation. Predicted: the 11–17 ms frames that wait for a renderer
  frame go under 5 ms. Not shown by the measurement (see the tenth round
  in `docs/perf-scroll-frame.md`).
- `0023-css-changes-stop-where-nothing-can-tell.patch`: from the
  navigation work, `docs/perf-navigation.md`. On the phone, worst frame:
  back 28–40 → 15–21 ms, search close 24–26 → 9–13, open of a built chat
  26–36 → 19–24. `PP_GTK_STYLE_CHECK=1|2` compares every validation with
  the old walk.
- `0024-list-keep-released-rows.patch`: from the navigation work. On the
  phone, worst frame of a search letter after the first 68–70 → 28–31 ms.
  `PP_GTK_ROW_POOL=N` sets the pool's size.
- `0025-gpu-node-cache-running-total.patch`: the image cache of `0008`
  summed the pixels of every entry at every eviction; it keeps a running
  total. Nothing measurable at the cache's present size.

- `0026-gpu-sliding-page-image.patch`: a debug node named `pp-cache-near`
  is a whole page in a transition. It gets one image, made where it is
  first seen, and that image is drawn at any other place on its own
  device pixels; such images do not count against the limit of `0008`
  and go a second after they were last drawn, when a new one is made.
  The app names the two pages of the session so while they slide
  (`PaplSlidePage`). Frames over 4 ms when a chat is left 7–15 → 2–6. Two
  earlier forms of this patch did nothing and were dropped, see the
  eleventh round in `docs/perf-scroll-frame.md`.
- `0027-gpu-offscreen-count.patch`: `PP_GTK_OFFSCREEN_TRACE=N` prints
  which node types were drawn into images of their own,
  `PP_GTK_OFFSCREEN_DUMP=N` who asked for N small ones and the node.
- `0028-gpu-keep-small-mask-images.patch`: a symbolic icon is its paths
  used as the mask of its colour, and the paths were drawn into an image
  of their own every time the icon was drawn: a render pass an icon in
  every frame that draws it. A mask node of at most 64×64 logical pixels
  is kept as an image like a node of `0008`, found by the node and its
  place between the device pixels; the node lives as long as its widget
  is not drawn again, so a new colour, state or size is a new node and a
  new image. The key is the node, not the icon: two widgets with the same
  icon have an image each. The frame that first draws an icon pays two
  passes for it, the ones after none. On the phone, render passes a frame
  (page image of `0026` off, so that the pages are drawn): back 20–21 →
  12–13, search close 21–23 → 13–15, a cell's menu opening 8–10 → 5.

`0005`–`0010`, `0012`, `0013`, `0015`, `0016`, `0017` `0019`–`0026` and `0028` each read the environment once: `PP_GTK_PATCHES_OFF` with the
patch's number in it (`PP_GTK_PATCHES_OFF="0006 0007"`) gives the old code
path, for A/B on one build. One exception: the leaked font reference that
`0006` drops stays dropped, and without the leak GTK reloads fonts more
often, so "`0006` off" is slower than the system's GTK. Compare with the
system's GTK (`PP_SYSTEM_GTK=1`) instead.

GTK's own test suite (all of it, 9296 tests on a headless Weston with a
software Vulkan and GL, GTK 4.24.2 as the distro builds it): the build with
`0001`, `0002`, `0004` and the build with `0005`–`0007` on top give the same
result for every single test, the 274 of the `css` suite and the renderer
comparisons on Vulkan, GL and Cairo among them. (104 tests fail in both:
they need hardware the container lacks.)
For `0008` and `0009` the suite was run on a build with all nine, once as
it is and once with `PP_GTK_PATCHES_OFF=0008,0009`: the same result for
every one of the 9296 tests (8729 pass; four fewer than in the earlier
run, in both). The suite has no node with the mark of `0008`, so for that
patch this only says that it leaves everything else alone; the image
itself was compared on the phone: a screenshot of a chat with the rows
drawn from their images and one with the same rows drawn as they are
differ in 0.4 % of the colour values, by at most 3 of 255.
With one image a frame added to `0008` the suite was run the same way
again: the same result for every test, with the two patches on and off.
With `0010` and `0011` added: the same result for every test with
`PP_GTK_PATCHES_OFF=0010` and without (`0011` does nothing unless asked).
With the place between the pixels added to `0008`, and `0012`: the same
result for every test with `PP_GTK_PATCHES_OFF=0008,0012` and without.
What `0012` does to a picture was not compared pixel by pixel: it draws
more of the same frame, nothing else.
With `0008` keyed by the place between the pixels, and `0013`–`0016`:
the same result for every one of the 9296 tests with
`PP_GTK_PATCHES_OFF=0008,0012,0013,0015,0016` and without (8729 pass). The
suite runs at scale 1, where `0015` does nothing, and has no on-screen
keyboard for `0013`: for those two it only says that the rest is left
alone. What `0015` and `0016` do to the chat list was looked at on the
phone (screenshots after a scroll, see `docs/perf-scroll-frame.md`).
With `0019` (textures), `0021`: the same result for every test with
`PP_GTK_PATCHES_OFF=0019,0020,0021` and without (8729 pass, 108 fail, 0
changed). With `0022`: the same for every test with
`PP_GTK_PATCHES_OFF=0022` and without (8729 pass, 108 fail, 0 changed);
the change tests print the new bits as the state change they are a part
of.
With the reworked `0019` and `0025`, with `0023`, with `0024`, each on
and off (`PP_GTK_PATCHES_OFF=0019,0025`, `=0023`, `=0024`): 0 of the 9296
tests changed, three times.
With `0026` on and off (`PP_GTK_PATCHES_OFF=0026`): 0 of the 9296 tests
changed (the suite has no node named `pp-cache-near`; what it does was
compared on the phone).
With `0018`–`0020`: the same result for every one of the 9296 tests with
`PP_GTK_PATCHES_OFF=0019,0020` and without (8729 pass). A first run had
four tests crash that pass without the patches (`empty-debug`, GL and
Vulkan): a debug node without a message, which `0019` compared as a
string; fixed, and the run repeated. The suite has no node named
`pp-bake` or `pp-row` and no widget with `pp-resize-stop`, so for what the
patches do it says nothing; that was compared on the phone (screenshots
with and without, see the eighth round in `docs/perf-scroll-frame.md`).

Tried and not kept:

- Row images made by the app (`gsk_renderer_render_texture` of a row in idle
  time, drawn as a texture): the call waits for the GPU, 6 ms for a row of
  text and 30–40 ms for a row with a photo, with the main thread asleep,
  and every image went to the compositor's format and back. `0008` replaced
  it.
- Binding a Vulkan pipeline only when it differs from the last one bound
  (`vkCmdBindPipeline` is 6 % of the CPU in the driver). Predicted −0.35 ms,
  measured 0: GSK already merges neighbours of one pipeline into one draw, so
  what is left alternates.
- `0002` on the phone's Vulkan driver: no difference with and without (7.49
  and 7.46 ms). It stays in the list; the memory is not write-combined there.
- `pango/0001` for scrolling: no gain (a little worse), as its description
  says: a layout whose width never changes gains nothing.

Which GPU memory `0002` saves a read from (from the GTK 4.22 / 4.24 sources):
with the GL renderer the instance buffer is a persistently mapped buffer
(`glBufferStorage` + `glMapBufferRange`, `gsk/gpu/gskglbuffer.c`) when the
driver has `GL_EXT_buffer_storage` / `GL_ARB_buffer_storage`, and plain
`malloc` memory uploaded with `glBufferSubData` otherwise (then the patch
changes nothing). With the Vulkan renderer GSK asks for host-visible memory
and only prefers a host-cached type (`gsk/gpu/gskvulkanbuffer.c`). Whether the
mapping of a given phone GPU is write-combined has to be measured there.

## pango/

- `0001-layout-keep-shaping-across-width-changes.patch`: a `PangoLayout` whose
  width alone changes keeps its `pango_shape_item()` results. Made for
  interactive resizing (`hb_shape_full` calls 14147 → 1043 in a resize test).
  A layout whose width never changes pays nothing and gains nothing.

## Checking that they apply

```sh
tar xf gtk-<version>.tar.xz && cd gtk-<version>
for p in <repo>/build-aux/patches/gtk/000[1-9]-*.patch; do   # skip *.gtk-4.24.patch on 4.22
    git apply --check -p1 "$p" && git apply -p1 "$p"
done
```

Checked against the release tarballs (sha256 compared with the `.sha256sum`
next to them on download.gnome.org):

| Source | `0001` | `0002` | `0003` | `0004` | Pango `0001` |
| --- | --- | --- | --- | --- | --- |
| GTK 4.22.4 | applies | applies | applies | applies | |
| GTK 4.24.2 | applies | **does not apply**; the `.gtk-4.24` rebase does | applies | applies | |
| Pango 1.57.1 | | | | | applies |
| Pango 1.58.3 | | | | | applies |

`0005`–`0017` apply to GTK 4.24.2, in this order after the others. They were
not tried on 4.22 and are not in the Flatpak manifest.

A patch that does not apply must not be edited to fit without checking what
the generated or compiled code becomes; the phone build stops in that case.
