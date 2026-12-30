# Telegram emoji pictures

`telegram-emoji.pack` holds the pictures the application draws standard
(Unicode) emoji with when "Telegram Emoji" is on in the preferences, so that
they look as they do in the official Telegram applications.

## Where they come from

The pictures are cut, unchanged in content, from the emoji sprite sheets of
Telegram Desktop (`Telegram/Resources/emoji/emoji_1.webp` … `emoji_8.webp` in
<https://github.com/telegramdesktop/tdesktop>), by
`build-aux/import-telegram-emoji.py`. The order of the cells is computed the
way Telegram Desktop's own generator does it
(`codegen/emoji/data.cpp` in <https://github.com/desktop-app/codegen>, from
`emoji.txt` in <https://github.com/desktop-app/lib_ui>); the result is
`src/utils/telegram_emoji/table.rs`, whose header names the commits used.

Each 72×72 cell is stored as a WebP file of its own (quality 90, lossless
alpha). The sheets are themselves lossy WebP, so this is a second lossy
encoding; `--quality 100` stores the cells losslessly at twice the size.

## Licence

Telegram Desktop is published under the GNU GPL v3 with an OpenSSL exception,
and these files are in its repository without a separate notice. The artwork
itself, however, is Apple's emoji design ("Apple Color Emoji"), which Telegram
ships in its applications; neither Telegram's licence text nor this project
can grant rights to Apple's artwork. Whoever redistributes a build should
decide for themselves whether they may include this file: the application
works without it (remove the `emoji/telegram-emoji.pack` line from
`data/resources/resources.gresource.xml`) and then draws every emoji with the
system font, as it does when the preference is off.

## Format

`SZEP`, `u32` version (1), `u32` cell side in pixels, `u32` count, then
count + 1 `u32` offsets from the start of the file, then the cells, each a
complete WebP file. All integers are little-endian. The file is not compressed
in the resource bundle: the bundle is mapped into memory and a cell is read in
place when it is first drawn.
