# Contributed performance patches for GTK and Pango

Origin: contributed performance patches, written and measured outside this
repository against GTK 4.22.3 / 4.22.5 and Pango 1.57.1. They are copied here
unchanged, except for the one file named `*.gtk-4.24.patch`, which is our
rebase (see below). None of them is upstream.

Nothing here touches system libraries. Where they are used:

| Build | GTK | Patches applied |
| --- | --- | --- |
| Devel Flatpak (`build-aux/io.github.toxblh.Strizh.Devel.json`) | 4.22.4, built as a module | `gtk/0001`–`0004` (after `../gtk-reversed-list.patch`); GTK is built without Vulkan there, so `0001` and `0003` change no compiled code |
| Phone (`build-aux/dev/build-phone.sh gtk`, opt-in `PP_PATCHED_GTK=1`) | the distro's version, rebuilt from its source package into the app prefix | `gtk/0001`, `0002`, `0004` by default (`PP_GTK_PATCHES`); `pango/0001` with `PP_PATCHED_PANGO=1` |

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
for p in <repo>/build-aux/patches/gtk/000[1-4]-*.patch; do   # skip *.gtk-4.24.patch on 4.22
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

A patch that does not apply must not be edited to fit without checking what
the generated or compiled code becomes; the phone build stops in that case.
