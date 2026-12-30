<h1 align="center">
  <img src="data/icons/io.github.toxblh.Strizh.svg" alt="Strizh" width="192" height="192"/>
  <br>
  Strizh
</h1>

<p align="center"><strong>Fast Telegram client for Linux phones and desktops</strong></p>

Strizh («Стриж», a swift) is an unofficial Telegram client written in Rust with
GTK 4, libadwaita and TDLib. It is a fork of
[Paper Plane](https://github.com/paper-plane-developers/paper-plane) that aims
at feature parity with the official mobile clients and at working well on
Linux phones under Phosh: the layout adapts down to 360 px, everything is
reachable by touch, and the app does no work while nobody looks at it.

It is not affiliated with Telegram.

## Status

Under active development. The feature checklist is in
[`docs/ROADMAP.md`](docs/ROADMAP.md); what TDLib offers and what is used is in
[`docs/TDLIB-COVERAGE.md`](docs/TDLIB-COVERAGE.md).

## Building

Meson drives the build (Blueprint templates, resources, generated config, then
Cargo):

```sh
meson setup _build -Dprofile=development
meson compile -C _build
meson test -C _build --print-errorlogs
```

Requirements: Rust (see `rust-toolchain.toml`), GTK ≥ 4.16, libadwaita ≥ 1.6,
libshumate, TDLib 1.8.66, rlottie, blueprint-compiler. The Flatpak manifest
`build-aux/io.github.toxblh.Strizh.Devel.json` builds all of them.

Telegram API credentials are meson options (`-Dtg_api_id`, `-Dtg_api_hash`);
the defaults belong to this project. Forks should register their own at
<https://my.telegram.org>.

## Development

- `AGENTS.md` — code conventions.
- `docs/dev-automation.md` — demo mode (a made-up account, no network) and the
  D-Bus bridge for driving the running app.
- `docs/dev-touch-rig.md` — a real-touch test rig.
- `docs/PERF-AUDIT.md`, `PAPER_PLANE_FRAME_STATS=1`, `PAPER_PLANE_STALL_STATS=1`
  — performance work and the built-in counters.
- `build-aux/patches/` — optional GTK and Pango performance patches.

## License

GPL-3.0-or-later, as Paper Plane. Thanks to the Paper Plane authors and
contributors, on whose work this is built.
