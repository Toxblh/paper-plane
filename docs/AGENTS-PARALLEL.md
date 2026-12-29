# Rules for parallel work in this tree

Several agents edit this working tree at the same time. Read `AGENTS.md` (code
conventions) and `docs/ROADMAP.md` (the feature plan, section 5 lists what the
official clients do beyond TDLib) first.

## Ground rules

- **No git commands that change state**: no commit, stash, checkout, reset,
  restore, clean, add. Read-only git (`diff`, `status`, `log`, `show`) is fine.
- **Stay inside your file ownership** (given in your task). New files are yours.
  When you must touch a shared file, make the smallest additive edit, re-read
  the region right before editing, and never reformat or reorder it.
  Shared files: `src/ui/meson.build` (blueprint list), `data/resources/style.css`,
  `data/resources/resources.gresource.xml`, `src/ui/**/mod.rs` registries,
  `src/model/mod.rs`, `src/ui/session/content/message_row/mod.rs`,
  `src/model/client_state_session/mod.rs`, `src/automation.rs`, `po/POTFILES.in`.
- Do not run the app, do not start `meson`, do not touch `_build/` or `_inst/`.
- Do not add dependencies to `Cargo.toml` without a strong reason; if you do,
  say so in the report. No network access is needed beyond `cargo` fetching.
- No AI attribution anywhere. User-visible strings in English through gettext
  (`gettext("…")`, `_("…")` in Blueprint).

## How to check your work

- Compile: `build-aux/dev/check.sh check 2>&1 | tail -40` (about 1–3 min; it
  shares one cargo lock with the other agents, so it may wait). Errors in files
  you do not own belong to another agent's in-progress work: ignore them, wait
  a few minutes and re-run. Your own files must compile with no warnings.
- Blueprint: `blueprint-compiler compile path/to/file.blp > /dev/null`.
- Every new `.blp` must be added to the `files(...)` list in `src/ui/meson.build`
  (same relative path style as its neighbours); every new `.rs` module must be
  declared in the parent `mod.rs` and, for widgets, registered the same way
  sibling widgets are (look for `ensure_type` / `static_type` calls nearby).
- Unit tests for pure logic (parsers, layout math, formatters) next to the code;
  run with `build-aux/dev/check.sh test <filter>`.
- There is no server to test against. Correctness comes from reading the TDLib
  schema (`vendor/tdlib-rs/tl/api.tl`, 1.8.66 — the doc comments there are the
  specification) and the reference clients:
  - Android: `~/git/Telegram-romashka/TMessagesProj/src/main/java/org/telegram/`
    (never read its `build/` directories);
  - iOS: `/tmp/tgref/ios/submodules/` (sparse checkout; add paths with
    `git -C /tmp/tgref/ios sparse-checkout add <path>` if a module is missing);
  - look reference (cards, spacing, CSS): `/tmp/tgref/shiza/data/style.css`,
    `/tmp/tgref/shiza/data/ui/`.

## Code conventions that bite

- GTK 4.16 / libadwaita 1.6 are the minimum; anything newer needs the matching
  cargo feature that is already enabled (`v1_7` for adw, `gnome_48` for gtk).
- Per-row work in list rows starts on `map` and stops on `unmap` (see `AGENTS.md`).
- Never hold a `RefCell` borrow across a signal emission or an `.await`.
- Replace `_ =>` fallbacks over TDLib enums with explicit arms where you add
  handling, so the next TDLib upgrade shows what is new.

## Report

End with: files created, shared files touched (with the exact lines added),
what is done, what is partial and why, what you could not verify without a
server, and the result of the last `check.sh check`.
