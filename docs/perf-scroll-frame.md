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
