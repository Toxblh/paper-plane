# Caches

What the application keeps so that it does not download, decode, rasterise or
compose the same thing twice; where it is kept, under which key, with which
limit, whether widgets share it and whether it survives a restart.

The rule: a result that was produced once is asked of a cache first. A lookup
in a bind or draw path is a memory hit; everything that touches a file or
decodes runs on a worker thread.

"Shared" means that two widgets (rows, pages, pickers, windows) showing the
same thing hold one decoded copy. All in-memory pools are per process and
main-thread only. A texture that a widget still shows outlives its eviction.

## Settings

Preferences → Data and Storage → Storage Usage.

| Setting | GSettings key | Choices | Default |
| --- | --- | --- | --- |
| Keep Media | `keep-media-days` | 3 days, 1 week, 1 month, Forever | Forever (0) |
| Maximum Cache Size | `max-cache-size-mib` | 1, 5, 16, 32 GB, Unlimited | Unlimited (0) |
| Memory Cache | `memory-cache-mib` | Automatic, 128, 256, 512 MiB, 1 GiB, Unlimited | Automatic (0; -1 is unlimited) |

The first two rule Telegram's downloaded files and the derived results on
disk. With both at their defaults nothing on disk is ever removed.

"Clear Prepared Pictures" empties the memory pools and the derived cache on
disk. "Clear Selected" and the per-chat buttons remove downloaded media of
the chosen kinds. Neither touches the database or anything that cannot be
downloaded or made again; both ask first.

## Downloaded files (TDLib's file store)

| What | Where | Key | Limit, eviction | Persistent |
| --- | --- | --- | --- | --- |
| Every downloaded file | `<data dir>/<account>/` (TDLib `files_directory` is left empty); the file, chat and message databases are on | TDLib file id | The two settings; nothing by default | Yes |

- `src/model/storage_policy.rs` turns the two settings into the options of
  TDLib's storage optimizer, for every account when its session starts and
  again when a setting changes.
- TDLib's optimizer is off unless asked for. Once on, it applies all of its
  limits about once a day, each with its own default (TDLib sources, master):
  not used for 23 hours, 100 MiB in total, 40 000 files. So every limit is
  set explicitly: `storage_max_time_from_last_access`,
  `storage_max_files_size` (KiB) and `storage_max_file_count` get the user's
  choice or the largest value TDLib accepts, and `use_storage_optimizer` is
  on only if a period or a size was chosen. There is no setting for a number
  of files, so that limit is always "none".
- Files younger than an hour are kept (`storage_immunity_delay`, TDLib's
  default). Stickers, profile photos, thumbnails, wallpapers and ringtones
  are never removed by the background run.
- Sizes on the page: `getStorageStatisticsFast` at once, then
  `getStorageStatistics` by type and chat. Clearing is
  `optimizeStorage(0, 0, 0, 0, types, chats)`.
- Downloads: `src/model/client_state_session/downloads.rs`.
  `download_file_with_updates` joins callers of the same file id;
  `download_file` / `download_held_file` leave the joining to TDLib.
  `hold_download` counts interest per file and cancels a pending download
  300 ms after the last row lets go.
- Automatic download is decided by the application
  (`src/model/auto_download.rs`, GSettings `auto-download-policy`).

## Decoded pictures in memory

One budget, divided among pools (`src/utils/cache_core.rs` for the
arithmetic, `src/utils/mem_cache.rs` for the pools as a whole). Each pool is
an LRU by bytes, so a burst of one kind never evicts another.

Automatic is a twelfth of `MemTotal`, at least 192 MiB and at most 1 GiB
(512 MiB where the memory is unknown), and no pool gets less than it had
before there was a setting. The emoji set comes on top. A fixed size is kept
to, emoji included. Unlimited evicts nothing. Whatever the setting, the
system's low-memory warning halves the pools, then empties them.

| Pool | Holds | Key | Share | Least under Automatic |
| --- | --- | --- | --- | --- |
| `media` (TC) | Message photos, album cells, photo blocks, link preview / game / invoice / story card thumbnails, video, GIF and video note stills, document thumbnails, audio covers, shared media and story grid cells, profile gallery, story and Instant View pictures, inline results | client, file id, pixel box (`(0, 0)` whole, `(n, 0)` fitted in n) | 40 % | 32 / 64 / 128 MiB by RAM |
| `lottie` | Animated sticker frames (`vendor/gtk-rlottie`), looped animations only | path hash, frame, size | 15 % | 32 MiB up to 4 GiB, else 96 MiB |
| `stickers` | Static stickers, sticker / GIF previews of the pickers | client, file id, size | 9 % | 16 MiB, never under 256 previews |
| `viewer` | Full-size photos the media viewer showed | client, file id | 8 % | the last one |
| `avatars` (TC) | Avatars everywhere, notification icons | client, file id, pixel box | 8 % | 16 MiB |
| `wallpaper` | Composed chat backgrounds | picture, size, scale | 8 % | 40 MiB, never under 2 |
| `custom-emoji` | Custom emoji of message text, topic icons | client, file id, size | 5 % | 8 MiB, never under 256 |
| `wallpaper-source` | Decoded pattern and wallpaper files | client, file id, how decoded | 5 % | 24 MiB, never under 2 |
| `minithumbnails` (TC) | Inline blurred placeholders of every kind of media | hash of the inline data | 2 % | 2 MiB |
| `emoji` | Telegram emoji pictures at their 72 px (never reduced) | cell of the pack | the whole set (96 MiB cap; 20 KiB per picture shown) from a 256 MiB budget, else an eighth | 8 MiB |

TC is `src/utils/texture_cache.rs`. All pools are shared. None is persistent:
their sources are files on the device (or the resource bundle, for emoji).

- Requests for a key that is being decoded join that decode (TC, sticker
  previews, background sources: `cache_core::Joiner`).
- A preview decoded for the sticker pool serves the custom emoji pool and
  the other way round: one texture, two references.
- The media viewer shows the chat's texture of a photo until the full size
  is decoded, and reads video stills under the chat's key.
- Small fixed caches outside the budget: story rings (64), recoloured
  symbolic icons (128), message indicator icons.
- Not kept: frames of video stickers and GIFs (a GStreamer pipeline each, 2
  to 6 at once), frames of one-shot animated stickers.

## Derived results on disk

`<cache dir>/strizh/derived/v<format>/` (`src/utils/derived_cache.rs`,
`cache_core::DiskStore`): one file per entry, named by a hash of its key with
the key inside, written to a temporary file and renamed, read and written on
workers only. A change of format changes the directory; old ones are deleted
at start. Rotation at start and after a change of the two storage settings:
entries not read for the "Keep Media" period go, then the least recently read
down to "Maximum Cache Size" (reading sets the file's modification time).

| What | Key | Why it pays |
| --- | --- | --- |
| Rasterised vector patterns (`.tgv`) | path and length of the file | Rasterising costs more than reading the pixels back |
| Blurred wallpapers | path and length of the file | Decode, shrink and blur of a large picture against a read of 0.3 MiB |

Not on disk: plain wallpapers and photos (the pixels are tens of times
larger than the file: 11 MiB for a 2560×1440 wallpaper that decodes in
17 ms on the development machine), emoji pictures (decoded from the mapped
pack in a fraction of a millisecond), scaled thumbnails.
Composed backgrounds would need a read-back from the GPU on the main thread
to be saved. First frames of animated stickers are not kept yet.

## Metadata

| What | Where | Key | Limit | Persistent |
| --- | --- | --- | --- | --- |
| Sticker sets of the picker | `content_picker/cache.rs` → `<data dir>/<account>/sticker-sets-v1.json` | set id, checked against a signature of the set | None | Yes; atomic, versioned |
| Custom emoji stickers (text, reactions, statuses, topic icons, verification marks) | `src/model/message_reaction.rs` | client, custom emoji id | Unbounded | No |
| Emoji reactions | `client_state_session` (`emoji_reactions`) | emoji | Unbounded | No |
| Auto-download policy | `src/model/auto_download.rs` | | One value | GSettings |

Not cached: parsed markup and syntax highlighting (redone per bind), Pango
layouts (kept by their widget only).

## Map tiles

Every map widget (`src/ui/components/map.rs`) uses libshumate's default
OpenStreetMap source and whatever cache libshumate has by default. Nothing is
configured here.

## Counters

Every pool counts lookups it answered and lookups that led to work:
`cache.<pool>.hit` / `cache.<pool>.miss` in the `timers` line of the stall
statistics. A miss is counted once per decode, however many rows waited.
Lookups of composed backgrounds happen per frame and are not counted; each
composition is a miss. Timers: `minithumbnail.decode`,
`background.source.decode`, `cache.disk.read`, `cache.disk.write`,
`image.decode.on-main-thread`.

`PAPER_PLANE_CACHE_STATS=1` (or a number of seconds) writes
`cache-stats: pool=hits/misses/MiB …` to stderr whenever it changed.
`PAPER_PLANE_RAM_MIB` and `PAPER_PLANE_MEMORY_CACHE_MIB` stand in for the
machine's memory and for the setting, to try a phone's budgets on a desktop.
