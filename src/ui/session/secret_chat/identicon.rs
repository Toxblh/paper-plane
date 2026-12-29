//! The encryption key visualisation of a secret chat, as the official
//! clients draw it.
//!
//! Ported from Telegram for Android (`IdenticonDrawable.java` for the
//! picture, `IdenticonActivity.java` for the hex text and the emoji line).
//! The key hash is 36 bytes: every two bits (read from the least significant
//! bit of each byte upwards) select one of four colours of a 12×12 picture
//! filled left to right, top to bottom. The first 32 bytes are also printed
//! as hex, and bytes 16..36 pick five emoji from a fixed table.

use std::cell::RefCell;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// The four colours of the key picture (RGB), indexed by a cell value.
pub(crate) const KEY_COLORS: [u32; 4] = [0xffffff, 0xd5e6f3, 0x2d5775, 0x2f99c9];

/// The cells of a key picture: `side` × `side` colour indices (0..=3) in row
/// order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct KeyGrid {
    pub(crate) side: usize,
    pub(crate) cells: Vec<u8>,
}

/// Two bits of `data` starting at `bit_offset` (`getBits` of the reference).
fn bits(data: &[u8], bit_offset: usize) -> u8 {
    (data[bit_offset / 8] >> (bit_offset % 8)) & 0x3
}

/// The key picture of a key hash.
///
/// A modern 36-byte hash (anything longer than the legacy 16 bytes, as in
/// the reference) gives the 12×12 picture; a legacy 16-byte hash gives the
/// 8×8 one. Returns `None` for a hash too short for its picture (in
/// particular the empty hash of a chat that is not ready yet).
pub(crate) fn key_grid(key_hash: &[u8]) -> Option<KeyGrid> {
    let side = if key_hash.len() == 16 { 8 } else { 12 };
    if key_hash.len() * 4 < side * side {
        return None;
    }
    let cells = (0..side * side)
        .map(|cell| bits(key_hash, cell * 2))
        .collect();
    Some(KeyGrid { side, cells })
}

/// The hex text of the key: the first 32 bytes as four lines of eight
/// two-digit groups, with a wider gap in the middle of each line. `None`
/// for hashes shorter than 32 bytes (the reference prints nothing for the
/// legacy 16-byte hash).
pub(crate) fn key_hex_text(key_hash: &[u8]) -> Option<String> {
    if key_hash.len() <= 16 || key_hash.len() < 32 {
        return None;
    }
    let mut text = String::new();
    for (index, byte) in key_hash.iter().take(32).enumerate() {
        if index != 0 {
            if index % 8 == 0 {
                text.push('\n');
            } else if index % 4 == 0 {
                text.push(' ');
            }
        }
        text.push_str(&format!("{byte:02x} "));
    }
    // The reference leaves a trailing space on every line; it is invisible
    // in a centred label but would shift the text, so it is dropped here.
    Some(
        text.lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// The five key emoji: each from four big-endian bytes (top bit cleared)
/// starting at byte 16, modulo the table length. `None` for hashes shorter
/// than 36 bytes.
pub(crate) fn key_emojis(key_hash: &[u8]) -> Option<[&'static str; 5]> {
    if key_hash.len() < 36 {
        return None;
    }
    let mut emojis = [""; 5];
    for (index, emoji) in emojis.iter_mut().enumerate() {
        let at = 16 + index * 4;
        let number = (u32::from(key_hash[at] & 0x7f) << 24)
            | (u32::from(key_hash[at + 1]) << 16)
            | (u32::from(key_hash[at + 2]) << 8)
            | u32::from(key_hash[at + 3]);
        *emoji = KEY_EMOJIS[number as usize % KEY_EMOJIS.len()];
    }
    Some(emojis)
}

/// `EmojiData.emojiSecret` of the reference, in its order.
#[rustfmt::skip]
pub(crate) const KEY_EMOJIS: [&str; 333] = [
    "😉", "😍", "😛", "😭", "😱", "😡", "😎", "😴", "😵", "😈", "😬", "😇",
    "😏", "👮", "👷", "💂", "👶", "👨", "👩", "👴", "👵", "😻", "😽", "🙀",
    "👺", "🙈", "🙉", "🙊", "💀", "👽", "💩", "🔥", "💥", "💤", "👂", "👀",
    "👃", "👅", "👄", "👍", "👎", "👌", "👊", "✌", "✋", "👐", "👆", "👇",
    "👉", "👈", "🙏", "👏", "💪", "🚶", "🏃", "💃", "👫", "👪", "👬", "👭",
    "💅", "🎩", "👑", "👒", "👟", "👞", "👠", "👕", "👗", "👖", "👙", "👜",
    "👓", "🎀", "💄", "💛", "💙", "💜", "💚", "💍", "💎", "🐶", "🐺", "🐱",
    "🐭", "🐹", "🐰", "🐸", "🐯", "🐨", "🐻", "🐷", "🐮", "🐗", "🐴", "🐑",
    "🐘", "🐼", "🐧", "🐥", "🐔", "🐍", "🐢", "🐛", "🐝", "🐜", "🐞", "🐌",
    "🐙", "🐚", "🐟", "🐬", "🐋", "🐐", "🐊", "🐫", "🍀", "🌹", "🌻", "🍁",
    "🌾", "🍄", "🌵", "🌴", "🌳", "🌞", "🌚", "🌙", "🌎", "🌋", "⚡", "☔",
    "❄", "⛄", "🌀", "🌈", "🌊", "🎓", "🎆", "🎃", "👻", "🎅", "🎄", "🎁",
    "🎈", "🔮", "🎥", "📷", "💿", "💻", "☎", "📡", "📺", "📻", "🔉", "🔔",
    "⏳", "⏰", "⌚", "🔒", "🔑", "🔎", "💡", "🔦", "🔌", "🔋", "🚿", "🚽",
    "🔧", "🔨", "🚪", "🚬", "💣", "🔫", "🔪", "💊", "💉", "💰", "💵", "💳",
    "✉", "📫", "📦", "📅", "📁", "✂", "📌", "📎", "✒", "✏", "📐", "📚",
    "🔬", "🔭", "🎨", "🎬", "🎤", "🎧", "🎵", "🎹", "🎻", "🎺", "🎸", "👾",
    "🎮", "🃏", "🎲", "🎯", "🏈", "🏀", "⚽", "⚾", "🎾", "🎱", "🏉", "🎳",
    "🏁", "🏇", "🏆", "🏊", "🏄", "☕", "🍼", "🍺", "🍷", "🍴", "🍕", "🍔",
    "🍟", "🍗", "🍱", "🍚", "🍜", "🍡", "🍳", "🍞", "🍩", "🍦", "🎂", "🍰",
    "🍪", "🍫", "🍭", "🍯", "🍎", "🍏", "🍊", "🍋", "🍒", "🍇", "🍉", "🍓",
    "🍑", "🍌", "🍐", "🍍", "🍆", "🍅", "🌽", "🏡", "🏥", "🏦", "⛪", "🏰",
    "⛺", "🏭", "🗻", "🗽", "🎠", "🎡", "⛲", "🎢", "🚢", "🚤", "⚓", "🚀",
    "✈", "🚁", "🚂", "🚋", "🚎", "🚌", "🚙", "🚗", "🚕", "🚛", "🚨", "🚔",
    "🚒", "🚑", "🚲", "🚠", "🚜", "🚦", "⚠", "🚧", "⛽", "🎰", "🗿", "🎪",
    "🎭", "🇯🇵", "🇰🇷", "🇩🇪", "🇨🇳", "🇺🇸", "🇫🇷", "🇪🇸", "🇮🇹", "🇷🇺", "🇬🇧", "1⃣",
    "2⃣", "3⃣", "4⃣", "5⃣", "6⃣", "7⃣", "8⃣", "9⃣", "0⃣", "🔟", "❗", "❓",
    "♥", "♦", "💯", "🔗", "🔱", "🔴", "🔵", "🔶", "🔷",
];

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct KeyPicture {
        pub(super) grid: RefCell<Option<KeyGrid>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for KeyPicture {
        const NAME: &'static str = "PaplSecretChatKeyPicture";
        type Type = super::KeyPicture;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("keypicture");
            klass.set_accessible_role(gtk::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for KeyPicture {}

    impl WidgetImpl for KeyPicture {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (96, super::KeyPicture::NATURAL_SIZE, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let grid = self.grid.borrow();
            let Some(grid) = grid.as_ref() else {
                return;
            };
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            // Whole-pixel cells, centred, like the reference.
            let cell = (width.min(height) / grid.side as f32).floor();
            if cell < 1.0 {
                return;
            }
            let x_offset = ((width - cell * grid.side as f32) / 2.0).max(0.0);
            let y_offset = ((height - cell * grid.side as f32) / 2.0).max(0.0);
            for (index, value) in grid.cells.iter().enumerate() {
                let rgb = KEY_COLORS[usize::from(*value) % KEY_COLORS.len()];
                let color = gdk::RGBA::new(
                    ((rgb >> 16) & 0xff) as f32 / 255.0,
                    ((rgb >> 8) & 0xff) as f32 / 255.0,
                    (rgb & 0xff) as f32 / 255.0,
                    1.0,
                );
                let (ix, iy) = (index % grid.side, index / grid.side);
                snapshot.append_color(
                    &color,
                    &graphene::Rect::new(
                        x_offset + ix as f32 * cell,
                        y_offset + iy as f32 * cell,
                        cell,
                        cell,
                    ),
                );
            }
        }
    }
}

glib::wrapper! {
    /// Draws the key picture of a secret chat.
    pub(crate) struct KeyPicture(ObjectSubclass<imp::KeyPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for KeyPicture {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl KeyPicture {
    const NATURAL_SIZE: i32 = 240;

    pub(crate) fn new(key_hash: &[u8]) -> Self {
        let obj = Self::default();
        obj.set_key_hash(key_hash);
        obj
    }

    pub(crate) fn set_key_hash(&self, key_hash: &[u8]) {
        self.imp().grid.replace(key_grid(key_hash));
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_read_from_the_low_end_of_each_byte() {
        // 0b11_10_01_00: cells 0, 1, 2, 3 in reading order.
        let mut hash = vec![0u8; 36];
        hash[0] = 0b1110_0100;
        hash[1] = 0b0001_1011;
        let grid = key_grid(&hash).unwrap();
        assert_eq!(grid.side, 12);
        assert_eq!(grid.cells.len(), 144);
        assert_eq!(&grid.cells[..8], [0, 1, 2, 3, 3, 2, 1, 0]);
        assert!(grid.cells[8..].iter().all(|cell| *cell == 0));
    }

    #[test]
    fn rows_fill_left_to_right_top_to_bottom() {
        // Byte 3 holds cells 12..16: the first four cells of the second row.
        let mut hash = vec![0u8; 36];
        hash[3] = 0b0000_0011;
        hash[35] = 0b1100_0000;
        let grid = key_grid(&hash).unwrap();
        assert_eq!(grid.cells[12], 3);
        assert_eq!(grid.cells[13], 0);
        // The very last cell comes from the top two bits of the last byte.
        assert_eq!(grid.cells[143], 3);
        assert_eq!(grid.cells.iter().filter(|cell| **cell != 0).count(), 2);
    }

    #[test]
    fn high_bytes_do_not_sign_extend() {
        // The reference shifts signed Java bytes; masking with 0x3 hides the
        // sign, so 0xff must give four cells of colour 3.
        let mut hash = vec![0u8; 36];
        hash[0] = 0xff;
        let grid = key_grid(&hash).unwrap();
        assert_eq!(&grid.cells[..5], [3, 3, 3, 3, 0]);
    }

    #[test]
    fn legacy_hash_is_eight_by_eight() {
        let hash = [0b0101_0101u8; 16];
        let grid = key_grid(&hash).unwrap();
        assert_eq!(grid.side, 8);
        assert_eq!(grid.cells.len(), 64);
        assert!(grid.cells.iter().all(|cell| *cell == 1));
    }

    #[test]
    fn short_hashes_have_no_picture() {
        assert_eq!(key_grid(&[]), None);
        assert_eq!(key_grid(&[0; 20]), None);
        assert_eq!(key_grid(&[0; 35]), None);
        assert!(key_grid(&[0; 36]).is_some());
    }

    #[test]
    fn hex_text_layout() {
        let hash: Vec<u8> = (0u8..36).collect();
        assert_eq!(
            key_hex_text(&hash).unwrap(),
            "00 01 02 03  04 05 06 07\n\
             08 09 0a 0b  0c 0d 0e 0f\n\
             10 11 12 13  14 15 16 17\n\
             18 19 1a 1b  1c 1d 1e 1f"
        );
        assert_eq!(key_hex_text(&[0; 16]), None);
        assert_eq!(key_hex_text(&[]), None);
    }

    #[test]
    fn emoji_line() {
        assert_eq!(KEY_EMOJIS.len(), 333);

        let mut hash = vec![0u8; 36];
        // Group 0: number 0 -> first emoji.
        // Group 1: number 1.
        hash[23] = 1;
        // Group 2: the top bit of the first byte is cleared: 0x80000000 -> 0.
        hash[24] = 0x80;
        // Group 3: 0x00000100 = 256.
        hash[30] = 1;
        // Group 4: 333 wraps to 0, 334 -> 1.
        hash[34] = 0x01;
        hash[35] = 0x4e;
        let emojis = key_emojis(&hash).unwrap();
        assert_eq!(emojis[0], KEY_EMOJIS[0]);
        assert_eq!(emojis[1], KEY_EMOJIS[1]);
        assert_eq!(emojis[2], KEY_EMOJIS[0]);
        assert_eq!(emojis[3], KEY_EMOJIS[256]);
        assert_eq!(emojis[4], KEY_EMOJIS[1]);

        assert_eq!(key_emojis(&[0; 35]), None);
    }
}
