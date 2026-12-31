use gtk::glib;

use super::emoji_row::EmojiItem;

/// The sections of the emoji page after "recently used": the title, the
/// rail icon, and the emoji of `utils::emoji_data::SECTIONS` at the same
/// index (Telegram's own order, `EmojiData.dataColored`).
pub(super) const EMOJI_SECTIONS: [(&str, &str); 8] = [
    ("Smileys & People", "emoji-people-symbolic"),
    ("Animals & Nature", "emoji-nature-symbolic"),
    ("Food & Drink", "emoji-food-symbolic"),
    ("Activities", "emoji-activities-symbolic"),
    ("Travel & Places", "emoji-travel-symbolic"),
    ("Objects", "emoji-objects-symbolic"),
    ("Symbols", "emoji-symbols-symbolic"),
    ("Flags", "emoji-flags-symbolic"),
];

/// The name of the rows before the first heading: "recently used" has none
/// (Android `EmojiView`: the recent emoji come first, without a title).
pub(super) const RECENT_SECTION: &str = "Recently-Used";

pub(super) const CUSTOM_EMOJI_COLUMNS: i32 = 8;
/// As the standard emoji's cell (`emoji_row::CELL_MIN_WIDTH`): the page is
/// one grid.
pub(super) const CUSTOM_EMOJI_CELL_SIZE: i32 = 45;
/// The cell but for 3 px on each side, as Android draws a custom emoji.
pub(super) const CUSTOM_EMOJI_SIZE: i32 = 39;

#[derive(Debug, Clone)]
pub(super) enum EmojiRow {
    Header {
        title: String,
        name: String,
    },
    /// A line of "recently used": standard and custom emoji mixed.
    Recent(Vec<EmojiItem>),
    Emoji(Vec<String>),
    CustomEmoji(Vec<tdlib::types::Sticker>),
}

pub(super) fn custom_emoji_section_name(set_id: i64) -> String {
    format!("custom-emoji-{set_id}")
}

/// A heading and its emoji, `columns` to a row: the list makes a widget for
/// each row on screen only, so a section of some hundreds costs nothing.
pub(super) fn push_emoji_section<S: AsRef<str>>(
    rows: &mut Vec<glib::BoxedAnyObject>,
    title: &str,
    name: &str,
    emojis: &[S],
    columns: usize,
) {
    rows.push(glib::BoxedAnyObject::new(EmojiRow::Header {
        title: title.to_owned(),
        name: name.to_owned(),
    }));
    for chunk in emojis.chunks(columns.max(1)) {
        rows.push(glib::BoxedAnyObject::new(EmojiRow::Emoji(
            chunk
                .iter()
                .map(|emoji| emoji.as_ref().to_owned())
                .collect(),
        )));
    }
}

/// The rows of "recently used".
pub(super) fn recent_rows(items: &[EmojiItem], columns: usize) -> Vec<glib::BoxedAnyObject> {
    items
        .chunks(columns.max(1))
        .map(|chunk| glib::BoxedAnyObject::new(EmojiRow::Recent(chunk.to_vec())))
        .collect()
}
