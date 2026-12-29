# gtk-rlottie-rs

gtk Widget that renders lottie animations and telegram stickers using rlottie

use `cargo run --example hello` to run example

to use this library you need [rlottie](https://github.com/melix99/rlottie)

rlottie as flatpak module:

```json
{
    "name": "rlottie",
    "buildsystem": "meson",
    "config-opts": ["-Dwerror=false"],
    "sources": [
        {
            "type": "git",
            "url": "https://github.com/melix99/rlottie",
            "branch": "fix-build"
        }
    ]
}
```

rlottie for fedora

```sh
sudo dnf install rlottie-devel
```

Animations for examples are taken from the [Unigram repo](https://github.com/UnigramDev/Unigram/tree/develop/Unigram/Unigram/Assets/Animations)

## Vendored copy

This directory is a vendored copy of
[Yach0/gtk-rlottie-rs](https://github.com/Yach0/gtk-rlottie-rs) at tag `v0.11.0`
(commit `2f1c30b2ae862498ff35e86f8ae630e82e56f4a2`), a continuation of
[paper-plane-developers/gtk-rlottie-rs](https://github.com/paper-plane-developers/gtk-rlottie-rs),
originally written by YuraIz, with later work by Marcus Behrendt and Yacha.
The upstream repository carries no licence file at that tag, so none is
included here.

The upstream `examples/` directory is not vendored: it no longer compiles against
gtk4-rs 0.11.

Local changes, all in `src/lib.rs`:

- the tick callback is installed only while the animation is playing, mapped
  and its toplevel window is not suspended, and removed otherwise;
- a one-shot animation ends on its last frame even when the frame clock skips
  past it, and `play()` on a finished one-shot starts it over;
- optional frame-rate cap: the `max-fps` property and `set_default_max_fps()`;
- the frame cache budget is adjustable with `set_frame_cache_budget()`, and its
  LRU bookkeeping no longer scans the whole cache on every lookup;
- frames are rasterized at the allocated size from the start, re-requested when
  the size or scale factor changes, and dropped instead of queued when the
  renderer is slower than playback.
