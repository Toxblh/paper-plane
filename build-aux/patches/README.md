# Contributed performance patches for GTK and Pango

Origin of `gtk/0001`–`0004` and `pango/0001`: contributed performance
patches, written and measured outside this repository against GTK 4.22.3 /
4.22.5 and Pango 1.57.1. They are copied here unchanged, except for the one
file named `*.gtk-4.24.patch`, which is our rebase (see below).
`gtk/0005`–`0007` are ours, written against GTK 4.24.2 from what a scroll
frame costs on the phone ([docs/perf-scroll-frame.md](../../docs/perf-scroll-frame.md)).
None of them is upstream.

Nothing here touches system libraries. Where they are used:

| Build | GTK | Patches applied |
| --- | --- | --- |
| Devel Flatpak (`build-aux/io.github.toxblh.Strizh.Devel.json`) | 4.22.4, built as a module | `gtk/0001`–`0004` (after `../gtk-reversed-list.patch`); GTK is built without Vulkan there, so `0001` and `0003` change no compiled code |
| Phone (`build-aux/dev/build-phone.sh gtk`, opt-in `PP_PATCHED_GTK=1`) | the distro's version, rebuilt from its source package into the app prefix | `gtk/0001`, `0002`, `0004`–`0007` by default (`PP_GTK_PATCHES`); `pango/0001` with `PP_PATCHED_PANGO=1` |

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

`0005`–`0007` each read the environment once: `PP_GTK_PATCHES_OFF` with the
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

Tried and not kept:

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
for p in <repo>/build-aux/patches/gtk/000[1-7]-*.patch; do   # skip *.gtk-4.24.patch on 4.22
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

`0005`–`0007` apply to GTK 4.24.2, in this order after the others. They were
not tried on 4.22 and are not in the Flatpak manifest.

A patch that does not apply must not be edited to fit without checking what
the generated or compiled code becomes; the phone build stops in that case.
