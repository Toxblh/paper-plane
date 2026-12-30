//! Standard (Unicode) emoji drawn with Telegram's own pictures instead of the
//! system emoji font, as the official clients do.
//!
//! The pictures live in one resource, `emoji/telegram-emoji.pack`: an offset
//! table followed by one small WebP file per emoji (see
//! `build-aux/import-telegram-emoji.py`, which also generates [`table`]). The
//! resource bundle is mapped, not read, so the pack costs no memory until an
//! emoji is shown, and showing one decodes its 72×72 pixels and nothing else.
//!
//! A picture is decoded the first time something draws it, on a worker
//! thread; until it lands the caller draws a placeholder ([`snapshot`] does
//! both). Requests made while a batch is decoding form the next batch, so a
//! screenful of new emoji costs the main thread a few wake-ups, not one per
//! emoji. Decoded textures are shared by every widget and kept in a bounded
//! LRU pool; one that a widget still shows outlives its eviction.
//!
//! A sequence the pack does not have ([`lookup`] returns `None`) is left to
//! the font.

mod table;
mod text;

pub(crate) use text::EmojiText;

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;

use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::pango;
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use unicode_segmentation::UnicodeSegmentation;

use super::texture_cache::LruBytes;

const PACK_RESOURCE: &str = "/io/github/toxblh/strizh/emoji/telegram-emoji.pack";
const PACK_MAGIC: &[u8; 4] = b"SZEP";
const PACK_HEADER: usize = 16;
/// The variation selector that asks for the emoji presentation. Telegram's
/// table is keyed without it: a sequence means the same picture with it,
/// without it, or with it in another place.
const EMOJI_SELECTOR: char = '\u{fe0f}';

/// Budget of the decoded pool: about 400 pictures of 72×72 RGBA, more than a
/// picker page and a chat screen show together.
const CACHE_BUDGET: usize = 8 * 1024 * 1024;
/// Pictures decoded per worker job. Small enough that the first ones of a
/// screenful appear before the last are decoded.
const BATCH: usize = 48;

/// One picture of the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Cell16(u16);

fn find(key: &str) -> Option<u16> {
    table::CELLS
        .binary_search_by(|(candidate, _)| (*candidate).cmp(key))
        .ok()
        .map(|index| table::CELLS[index].1)
}

/// The picture for one grapheme cluster, `None` when Telegram has none (the
/// font draws it then).
pub(crate) fn lookup(grapheme: &str) -> Option<Cell16> {
    let cell = if grapheme.contains(EMOJI_SELECTOR) {
        let bare: String = grapheme.chars().filter(|&c| c != EMOJI_SELECTOR).collect();
        find(&bare)?
    } else {
        find(grapheme)?
    };
    // ™, © and ® are text unless the selector follows.
    if table::POSTFIX_REQUIRED.contains(&cell) && !grapheme.ends_with(EMOJI_SELECTOR) {
        return None;
    }
    Some(Cell16(cell))
}

// Asked by nothing yet outside the tests: callers want the picture itself.
#[allow(dead_code)]
pub(crate) fn is_supported(grapheme: &str) -> bool {
    lookup(grapheme).is_some()
}

/// Whether `text` may hold an emoji that has a picture. A look at its bytes
/// that is never wrong about "no" (the tests go through the whole table):
/// every sequence with a picture has a character outside the basic plane
/// (lead byte 0xF0), or one of U+203C..U+2BFF or the four of U+3030..U+3299,
/// or needs the selector U+FE0F (©, ® and the keycaps).
///
/// Dashes, ellipses, typographic quotes (U+2010..U+203B), currency signs
/// (U+2080..U+20BF) and CJK text, which share the three-byte lead bytes, are
/// told apart here, so that such a text is not cut into grapheme clusters
/// and looked up for nothing.
fn may_have_pictures(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(index, byte)| {
        let (second, third) = (bytes.get(index + 1), bytes.get(index + 2));
        match byte {
            0xF0.. => true,
            0xE2 => match second {
                Some(0x80) => third == Some(&0xBC),
                Some(0x82) => false,
                _ => true,
            },
            0xE3 => matches!(
                (second, third),
                (Some(0x80), Some(0xB0 | 0xBD)) | (Some(0x8A), Some(0x97 | 0x99))
            ),
            0xEF => second == Some(&0xB8) && third == Some(&0x8F),
            _ => false,
        }
    })
}

/// The emoji of `text` that have a picture: `(start, end, picture)` in bytes.
pub(crate) fn find_in_text(text: &str) -> Vec<(usize, usize, Cell16)> {
    // All this costs a text without emoji, which most are.
    if !may_have_pictures(text) {
        return Vec::new();
    }
    text.grapheme_indices(true)
        .filter(|(_, grapheme)| grapheme.len() >= 3)
        .filter_map(|(start, grapheme)| {
            lookup(grapheme).map(|cell| (start, start + grapheme.len(), cell))
        })
        .collect()
}

/// Whether emoji are drawn with Telegram's pictures: the user wants them (the
/// "telegram-emoji" setting) and the build has them. A text shown before the
/// setting changed keeps its look until it is set again.
pub(crate) fn enabled() -> bool {
    thread_local! {
        static ENABLED: Cell<Option<bool>> = const { Cell::new(None) };
    }
    ENABLED.with(|enabled| {
        enabled.get().unwrap_or_else(|| {
            // A build may leave the pack out (data/resources/emoji/README.md).
            let shipped =
                gio::resources_get_info(PACK_RESOURCE, gio::ResourceLookupFlags::NONE).is_ok();
            let settings = super::PaperPlaneSettings::default();
            // Read once and follow changes: this is asked for every message.
            settings.connect_changed(Some("telegram-emoji"), move |settings, key| {
                let value = shipped && settings.boolean(key);
                ENABLED.with(|enabled| enabled.set(Some(value)));
            });
            let value = shipped && settings.boolean("telegram-emoji");
            enabled.set(Some(value));
            // The handler lives as long as its settings object: for good.
            std::mem::forget(settings);
            value
        })
    })
}

/// The byte range of picture `cell` in `pack`, `None` for a pack that is not
/// what the table was generated with.
fn cell_range(pack: &[u8], cell: u16) -> Option<std::ops::Range<usize>> {
    let u32_at = |offset: usize| {
        pack.get(offset..offset + 4)
            .map(|bytes| u32::from_le_bytes(bytes.try_into().unwrap()) as usize)
    };
    if pack.get(..4)? != PACK_MAGIC || u32_at(4)? != 1 || u32_at(12)? != table::COUNT as usize {
        return None;
    }
    let entry = PACK_HEADER + 4 * cell as usize;
    let (start, end) = (u32_at(entry)?, u32_at(entry + 4)?);
    (start < end && end <= pack.len()).then_some(start..end)
}

fn decode(pack: &[u8], cell: u16) -> Option<gdk::Texture> {
    let data = pack.get(cell_range(pack, cell)?)?;
    let image = image::load_from_memory_with_format(data, image::ImageFormat::WebP)
        .ok()?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Some(
        gdk::MemoryTexture::new(
            width as i32,
            height as i32,
            gdk::MemoryFormat::R8g8b8a8,
            &glib::Bytes::from_owned(image.into_raw()),
            width as usize * 4,
        )
        .upcast(),
    )
}

#[derive(Default)]
struct Loader {
    /// The mapped pack; `Some(None)` when the resource is missing.
    pack: Option<Option<glib::Bytes>>,
    cache: Option<LruBytes<u16, gdk::Texture>>,
    /// Every decoded picture something may still hold, evicted ones included,
    /// so that a picture on screen is never decoded twice.
    alive: HashMap<u16, glib::WeakRef<gdk::Texture>>,
    /// Pictures asked for and not decoded yet, with who to redraw then.
    waiting: HashMap<u16, Vec<glib::WeakRef<gtk::Widget>>>,
    queue: Vec<u16>,
    /// Pictures that failed to decode: not asked for again.
    broken: Vec<u16>,
    worker_running: bool,
}

thread_local! {
    static LOADER: RefCell<Loader> = RefCell::default();
}

fn texture_cost(texture: &gdk::Texture) -> usize {
    texture.width().max(0) as usize * texture.height().max(0) as usize * 4
}

impl Loader {
    fn cached(&mut self, cell: u16) -> Option<gdk::Texture> {
        let cache = self
            .cache
            .get_or_insert_with(|| LruBytes::new(CACHE_BUDGET));
        if let Some(texture) = cache.get(&cell) {
            return Some(texture);
        }
        let texture = self.alive.get(&cell)?.upgrade();
        match &texture {
            // Back in use: worth keeping again.
            Some(texture) => {
                cache.insert(cell, texture.clone(), texture_cost(texture));
            }
            None => {
                self.alive.remove(&cell);
            }
        }
        texture
    }

    fn pack(&mut self) -> Option<glib::Bytes> {
        self.pack
            .get_or_insert_with(|| {
                gio::resources_lookup_data(PACK_RESOURCE, gio::ResourceLookupFlags::NONE)
                    .inspect_err(|e| log::warn!("No Telegram emoji pack: {e}"))
                    .ok()
            })
            .clone()
    }
}

/// The decoded picture, or `None` after queueing its decode; `widget` is
/// redrawn when it lands.
pub(crate) fn texture(cell: Cell16, widget: &impl IsA<gtk::Widget>) -> Option<gdk::Texture> {
    let start_worker = LOADER.with_borrow_mut(|loader| {
        if let Some(texture) = loader.cached(cell.0) {
            return Err(Some(texture));
        }
        if loader.broken.contains(&cell.0) {
            return Err(None);
        }
        let waiters = loader.waiting.entry(cell.0).or_insert_with(|| {
            loader.queue.push(cell.0);
            Vec::new()
        });
        let widget = widget.upcast_ref::<gtk::Widget>();
        // A widget asks again on every frame it draws while it waits.
        if !waiters
            .iter()
            .any(|waiter| waiter.upgrade().as_ref() == Some(widget))
        {
            waiters.push(widget.downgrade());
        }
        Ok(!std::mem::replace(&mut loader.worker_running, true))
    });
    match start_worker {
        Err(texture) => texture,
        Ok(start) => {
            if start {
                super::spawn(decode_queue());
            }
            None
        }
    }
}

/// Decodes what was asked for, a batch at a time, until nothing is waiting.
async fn decode_queue() {
    loop {
        let job = LOADER.with_borrow_mut(|loader| {
            if loader.queue.is_empty() {
                loader.worker_running = false;
                return None;
            }
            let count = loader.queue.len().min(BATCH);
            let cells: Vec<u16> = loader.queue.drain(..count).collect();
            Some((loader.pack(), cells))
        });
        let Some((pack, cells)) = job else {
            return;
        };
        let decoded = match pack {
            Some(pack) => gio::spawn_blocking(move || {
                cells
                    .into_iter()
                    .map(|cell| (cell, decode(&pack, cell)))
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_default(),
            None => cells.into_iter().map(|cell| (cell, None)).collect(),
        };

        let mut redraw: Vec<gtk::Widget> = Vec::new();
        LOADER.with_borrow_mut(|loader| {
            for (cell, texture) in decoded {
                match texture {
                    Some(texture) => {
                        loader.alive.insert(cell, texture.downgrade());
                        let cost = texture_cost(&texture);
                        loader
                            .cache
                            .get_or_insert_with(|| LruBytes::new(CACHE_BUDGET))
                            .insert(cell, texture, cost);
                    }
                    None => loader.broken.push(cell),
                }
                for waiter in loader.waiting.remove(&cell).unwrap_or_default() {
                    if let Some(widget) = waiter.upgrade()
                        && !redraw.contains(&widget)
                    {
                        redraw.push(widget);
                    }
                }
            }
        });
        // One redraw per widget and batch, however many of its emoji landed.
        for widget in redraw {
            widget.queue_draw();
        }
    }
}

/// Draws `cell` into `bounds` for `widget`: the picture, or until it is
/// decoded a faint dot in the text colour (as Telegram's clients do).
pub(crate) fn snapshot(
    snapshot: &gtk::Snapshot,
    cell: Cell16,
    bounds: &graphene::Rect,
    widget: &impl IsA<gtk::Widget>,
) {
    if let Some(texture) = texture(cell, widget) {
        // Trilinear: the 72 px picture is drawn at 20 to 40 px on a 1× screen.
        snapshot.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, bounds);
        return;
    }
    let color = widget.as_ref().color();
    let color = gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.08);
    let side = bounds.width().min(bounds.height()) * 0.8;
    let dot = graphene::Rect::new(
        bounds.x() + (bounds.width() - side) / 2.0,
        bounds.y() + (bounds.height() - side) / 2.0,
        side,
        side,
    );
    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(dot, side / 2.0));
    snapshot.append_color(&color, &dot);
    snapshot.pop();
}

/// Side of the square an emoji takes in text of the font of `context`, in
/// Pango units: as tall as a line, which is about 1.3 em, the size the
/// official clients draw emoji at in text.
pub(crate) fn square_side(context: &pango::Context) -> i32 {
    let metrics = context.metrics(None, None);
    metrics.ascent() + metrics.descent()
}

/// How much larger than in running text the emoji of a message are drawn when
/// it is nothing but `count` emoji, as the official clients enlarge them.
/// (The pictures are 72 px: more than this would blur on a phone screen.)
pub(crate) fn lone_emoji_scale(count: usize) -> Option<f64> {
    match count {
        1 => Some(2.4),
        2 => Some(2.0),
        3 => Some(1.7),
        _ => None,
    }
}

/// Reserves a square for every emoji of `emoji` (byte ranges of the text
/// `attrs` is for) in place of its glyph, `scale` times the size of a line: the characters stay in the text, so
/// selection and copy still give the emoji, and [`snapshot_layout`] draws the
/// pictures into the squares.
pub(crate) fn reserve(
    attrs: &pango::AttrList,
    context: &pango::Context,
    text: &str,
    emoji: &[(usize, usize, Cell16)],
    scale: f64,
) {
    if emoji.is_empty() {
        return;
    }
    let metrics = context.metrics(None, None);
    let side = ((metrics.ascent() + metrics.descent()) as f64 * scale) as i32;
    // Standing on the descent line of the font, whatever the scale.
    let rect = pango::Rectangle::new(0, metrics.descent() - side, side, side);
    let nothing = pango::Rectangle::new(0, 0, 0, 0);
    for &(start, end, _) in emoji {
        // A shape applies to every character of its range, and an emoji is
        // often several (a selector, a skin tone, a joiner sequence): the
        // first one gets the square, the others take no room.
        let first = text[start..end].chars().next().map_or(0, char::len_utf8);
        let mut shape = pango::AttrShape::new(&rect, &rect);
        shape.set_start_index(start as u32);
        shape.set_end_index((start + first) as u32);
        attrs.insert(shape);
        if start + first < end {
            let mut rest = pango::AttrShape::new(&nothing, &nothing);
            rest.set_start_index((start + first) as u32);
            rest.set_end_index(end as u32);
            attrs.insert(rest);
        }
    }
}

/// Draws the pictures of `emoji` over the squares [`reserve`] made in
/// `layout`, whose origin is at `origin` in the coordinates of `widget`.
pub(crate) fn snapshot_layout(
    snapshot: &gtk::Snapshot,
    layout: &pango::Layout,
    origin: (f32, f32),
    emoji: &[(usize, usize, Cell16)],
    widget: &impl IsA<gtk::Widget>,
) {
    if emoji.is_empty() {
        return;
    }
    // An ellipsized or line-limited layout does not show all of its text.
    let shown_lines = layout.line_count();
    let ellipsized = layout.is_ellipsized();
    for &(start, _, cell) in emoji {
        if ellipsized && !index_is_shown(layout, start as i32, shown_lines) {
            continue;
        }
        let pos = layout.index_to_pos(start as i32);
        // Negative in right-to-left text.
        let x = pos.x().min(pos.x() + pos.width());
        let side = (pos.height() as f32 / pango::SCALE as f32).round();
        if side <= 0.0 || pos.width() == 0 {
            continue;
        }
        let bounds = graphene::Rect::new(
            origin.0 + (x as f32 / pango::SCALE as f32).round(),
            origin.1 + (pos.y() as f32 / pango::SCALE as f32).round(),
            side,
            side,
        );
        self::snapshot(snapshot, cell, &bounds, widget);
    }
}

/// Whether the character at byte `index` survived the ellipsis. The ellipsis
/// is a run that covers the text it replaced, and `index_to_pos` answers with
/// its place for all of that text.
fn index_is_shown(layout: &pango::Layout, index: i32, lines: i32) -> bool {
    // PANGO_ANALYSIS_FLAG_IS_ELLIPSIS
    const IS_ELLIPSIS: u8 = 1 << 1;
    (0..lines)
        .filter_map(|line| layout.line_readonly(line))
        .flat_map(|line| line.runs())
        .find(|run| {
            let item = run.item();
            item.offset() <= index && index < item.offset() + item.length()
        })
        .is_some_and(|run| run.item().analysis().flags() & IS_ELLIPSIS == 0)
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct TelegramEmoji {
        pub(super) cell: Cell<Option<Cell16>>,
        pub(super) size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TelegramEmoji {
        const NAME: &'static str = "PaplTelegramEmoji";
        type Type = super::TelegramEmoji;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TelegramEmoji {}

    impl WidgetImpl for TelegramEmoji {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let size = self.size.get();
            (size, size, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let Some(cell) = self.cell.get() else {
                return;
            };
            let obj = self.obj();
            // Centred square: a parent may give the cell more room than asked.
            let (width, height) = (obj.width() as f32, obj.height() as f32);
            let side = width.min(height);
            let bounds =
                graphene::Rect::new((width - side) / 2.0, (height - side) / 2.0, side, side);
            super::snapshot(snapshot, cell, &bounds, &*obj);
        }
    }
}

glib::wrapper! {
    /// One Telegram emoji picture of a fixed logical size: a leaf widget for
    /// places that show an emoji on its own (picker cells, reaction chips).
    /// It decodes nothing until it is drawn.
    pub(crate) struct TelegramEmoji(ObjectSubclass<imp::TelegramEmoji>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// A widget showing one emoji at about `size` logical pixels: Telegram's
/// picture when it has one and the user wants them, the font otherwise.
pub(crate) fn widget(emoji: &str, size: i32) -> gtk::Widget {
    match lookup(emoji).filter(|_| enabled()) {
        Some(cell) => {
            let picture = TelegramEmoji::new(cell, size);
            picture.set_halign(gtk::Align::Center);
            picture.set_valign(gtk::Align::Center);
            picture.upcast()
        }
        None => gtk::Label::new(Some(emoji)).upcast(),
    }
}

impl TelegramEmoji {
    pub(crate) fn new(cell: Cell16, size: i32) -> Self {
        let obj: Self = glib::Object::new();
        obj.imp().size.set(size);
        obj.imp().cell.set(Some(cell));
        obj
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(emoji: &str) -> u16 {
        lookup(emoji)
            .unwrap_or_else(|| panic!("{emoji:?} has no picture"))
            .0
    }

    #[test]
    fn table_is_sorted_and_within_the_pack() {
        assert!(table::CELLS.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(table::CELLS.iter().all(|&(_, cell)| cell < table::COUNT));
        // Every picture is reachable.
        let mut seen = vec![false; table::COUNT as usize];
        for &(_, cell) in table::CELLS {
            seen[cell as usize] = true;
        }
        assert!(seen.iter().all(|&seen| seen));
    }

    #[test]
    fn first_cells_follow_telegram_order() {
        assert_eq!(cell("😀"), 0);
        assert_eq!(cell("😃"), 1);
    }

    #[test]
    fn variation_selector_is_optional() {
        assert_eq!(cell("❤️"), cell("❤"));
        assert_eq!(cell("☺️"), cell("☺"));
        // In the middle of a sequence too.
        assert_eq!(cell("🏳️‍🌈"), cell("🏳‍🌈"));
        assert_eq!(cell("👩‍❤️‍💋‍👨"), cell("👩‍❤‍💋‍👨"));
        // The text presentation selector asks for the font.
        assert_eq!(lookup("❤\u{fe0e}"), None);
    }

    #[test]
    fn signs_that_are_text_without_the_selector() {
        for sign in ["©", "®", "™"] {
            assert_eq!(lookup(sign), None, "{sign}");
            assert!(is_supported(&format!("{sign}\u{fe0f}")), "{sign}");
        }
    }

    #[test]
    fn skin_tones_have_their_own_pictures() {
        let base = cell("👍");
        let tones: Vec<u16> = ["👍🏻", "👍🏼", "👍🏽", "👍🏾", "👍🏿"]
            .into_iter()
            .map(cell)
            .collect();
        // The five tones follow their base in the sheets.
        assert_eq!(tones, (base + 1..=base + 5).collect::<Vec<_>>());
        assert_ne!(cell("🏃🏾‍♀️"), cell("🏃‍♀️"));
        assert_eq!(cell("🏃🏾‍♀️"), cell("🏃🏾‍♀"));
        // Two people, two tones.
        assert_ne!(cell("🫱🏻‍🫲🏿"), cell("🤝🏻"));
        assert_ne!(cell("👩🏻‍🤝‍👨🏿"), cell("👫🏻"));
    }

    #[test]
    fn zwj_sequences() {
        assert_ne!(cell("👨‍👩‍👧‍👦"), cell("👨"));
        assert_ne!(cell("🐻‍❄️"), cell("🐻"));
        assert_ne!(cell("🧑‍💻"), cell("🧑"));
    }

    #[test]
    fn flags() {
        assert_ne!(cell("🇷🇺"), cell("🇺🇸"));
        assert_ne!(cell("🇯🇵"), cell("🇩🇪"));
        // Clipperton Island is drawn as France (FlagAliases of the generator).
        assert_eq!(cell("🇨🇵"), cell("🇫🇷"));
        // A lone regional indicator is not a flag.
        assert_eq!(lookup("🇷"), None);
    }

    #[test]
    fn keycaps() {
        assert_eq!(cell("1️⃣"), cell("1\u{20e3}"));
        assert_ne!(cell("1️⃣"), cell("2️⃣"));
        assert!(is_supported("#️⃣"));
        assert!(is_supported("*️⃣"));
        assert_eq!(lookup("1"), None);
        assert_eq!(lookup("#"), None);
    }

    #[test]
    fn unknown_sequences_are_left_to_the_font() {
        assert_eq!(lookup(""), None);
        assert_eq!(lookup("a"), None);
        assert_eq!(lookup("я"), None);
        assert_eq!(lookup("中"), None);
        // Two emoji are not one.
        assert_eq!(lookup("😀😀"), None);
        // A joiner sequence Telegram has no picture for.
        assert_eq!(lookup("😀\u{200d}🚀"), None);
        // A tone on an emoji that takes none.
        assert_eq!(lookup("🚀🏽"), None);
    }

    #[test]
    fn emoji_are_found_in_text() {
        assert!(find_in_text("").is_empty());
        // Texts the byte test lets through without a closer look.
        for plain in ["", "Hello, мир! 123 #tag", "Да — нет… «так» ‘и’ “так” — 5 за 100 ₽", "日本語、「テキスト」。"] {
            assert!(!may_have_pictures(plain), "{plain}");
        }
        // It must not hide a single picture of the table.
        for (sequence, cell) in table::CELLS {
            let text = if table::POSTFIX_REQUIRED.contains(cell) {
                format!("{sequence}{EMOJI_SELECTOR}")
            } else {
                (*sequence).to_owned()
            };
            assert!(lookup(&text).is_some(), "{text}");
            assert!(may_have_pictures(&text), "{text}");
        }
        assert!(find_in_text("Hello, мир! 123 #tag").is_empty());
        assert!(find_in_text("日本語のテキスト").is_empty());

        let text = "Да 👍🏽, это 🇷🇺 и 1️⃣!";
        let found = find_in_text(text);
        let graphemes: Vec<&str> = found.iter().map(|&(s, e, _)| &text[s..e]).collect();
        assert_eq!(graphemes, ["👍🏽", "🇷🇺", "1️⃣"]);
        assert_eq!(found[0].2, lookup("👍🏽").unwrap());

        // Adjacent emoji are separate pictures.
        assert_eq!(find_in_text("😀😃👨‍👩‍👧‍👦").len(), 3);
        // © without the selector stays text, with it is a picture.
        assert!(find_in_text("© 2026").is_empty());
        assert_eq!(find_in_text("©️ 2026").len(), 1);
    }

    #[test]
    fn pack_offsets_are_checked() {
        let mut pack = Vec::new();
        pack.extend_from_slice(PACK_MAGIC);
        for value in [1u32, 72, table::COUNT as u32] {
            pack.extend_from_slice(&value.to_le_bytes());
        }
        let first = (PACK_HEADER + 4 * (table::COUNT as usize + 1)) as u32;
        // Cell 0 is five bytes, every other one is empty.
        pack.extend_from_slice(&first.to_le_bytes());
        for _ in 0..table::COUNT {
            pack.extend_from_slice(&(first + 5).to_le_bytes());
        }
        pack.extend_from_slice(b"12345");
        let first = first as usize;
        assert_eq!(cell_range(&pack, 0), Some(first..first + 5));
        assert_eq!(cell_range(&pack, 1), None);
        assert_eq!(cell_range(&pack[..pack.len() - 1], 0), None);
        assert_eq!(cell_range(b"nope", 0), None);
    }

    /// The pack in the tree is the one the table was generated with, and its
    /// pictures decode.
    #[test]
    fn shipped_pack_matches_the_table() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/data/resources/emoji/telegram-emoji.pack"
        );
        let pack = std::fs::read(path).unwrap();
        for cell in [0, 1, table::COUNT / 2, table::COUNT - 1] {
            let range = cell_range(&pack, cell).unwrap();
            let image = image::load_from_memory_with_format(&pack[range], image::ImageFormat::WebP)
                .unwrap();
            assert_eq!((image.width(), image.height()), (72, 72), "cell {cell}");
        }
        assert_eq!(cell_range(&pack, table::COUNT), None);
    }
}
