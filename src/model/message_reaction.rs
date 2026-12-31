use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;

use glib::Properties;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Properties, Default)]
    #[properties(wrapper_type = super::MessageReaction)]
    pub(crate) struct MessageReaction {
        // Not a GObject property: a boxed TDLib enum only needed in Rust to
        // (un)set the reaction. Kept as a plain field.
        pub(super) reaction_type: RefCell<Option<model::BoxedReactionType>>,
        /// The text to display in the chip: the emoji itself for emoji
        /// reactions, a star for paid reactions, or a fallback glyph for
        /// (as-yet-unresolved) custom-emoji reactions.
        #[property(get, set)]
        pub(super) label: RefCell<String>,
        #[property(get, set)]
        pub(super) total_count: Cell<i32>,
        #[property(get, set)]
        pub(super) is_chosen: Cell<bool>,
        /// Set on a reaction the local user just added optimistically, so the chip
        /// built for it plays its emoji animation once. Consumed (cleared) on first
        /// read by the chip. Not a GObject property — purely a one-shot render hint.
        pub(super) should_animate: Cell<bool>,
        /// The most recent reactors (`messageReaction.recent_sender_ids`), newest
        /// first. Only filled by TDLib where the chat exposes who reacted (private
        /// chats and small groups); the chip shows their avatars instead of a count.
        pub(super) recent_senders: RefCell<Vec<tdlib::enums::MessageSender>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageReaction {
        const NAME: &'static str = "MessageReaction";
        type Type = super::MessageReaction;
    }

    impl ObjectImpl for MessageReaction {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageReaction(ObjectSubclass<imp::MessageReaction>);
}

impl From<&tdlib::types::MessageReaction> for MessageReaction {
    fn from(reaction: &tdlib::types::MessageReaction) -> Self {
        let obj: Self = glib::Object::builder()
            .property("label", reaction_label(&reaction.r#type))
            .property("total-count", reaction.total_count)
            .property("is-chosen", reaction.is_chosen)
            .build();
        obj.imp()
            .reaction_type
            .replace(Some(model::BoxedReactionType(reaction.r#type.clone())));
        obj.imp()
            .recent_senders
            .replace(reaction.recent_sender_ids.clone());
        obj
    }
}

impl MessageReaction {
    /// Builds a reaction not (yet) present on the server — used for optimistic local
    /// insertion. `should_animate` marks a just-added reaction whose chip should play
    /// its emoji animation once.
    pub(crate) fn new(
        reaction_type: tdlib::enums::ReactionType,
        total_count: i32,
        is_chosen: bool,
        should_animate: bool,
    ) -> Self {
        let obj: Self = glib::Object::builder()
            .property("label", reaction_label(&reaction_type))
            .property("total-count", total_count)
            .property("is-chosen", is_chosen)
            .build();
        obj.imp()
            .reaction_type
            .replace(Some(model::BoxedReactionType(reaction_type)));
        obj.imp().should_animate.set(should_animate);
        obj
    }

    /// Whether this reaction's chip still has its add animation to play.
    pub(crate) fn should_animate(&self) -> bool {
        self.imp().should_animate.get()
    }

    /// Returns whether this reaction's chip should play its add animation, clearing
    /// the flag so it fires only once.
    pub(crate) fn take_should_animate(&self) -> bool {
        self.imp().should_animate.replace(false)
    }

    /// The recent reactors to draw as avatars on the chip, capped to
    /// [`MAX_CHIP_AVATARS`]. Empty when the chip should show its count instead
    /// (see [`chip_avatar_count`]).
    pub(crate) fn chip_senders(&self) -> Vec<tdlib::enums::MessageSender> {
        let senders = self.imp().recent_senders.borrow();
        let shown = chip_avatar_count(self.total_count(), senders.len());
        senders.iter().take(shown).cloned().collect()
    }

    pub(crate) fn reaction_type_(&self) -> tdlib::enums::ReactionType {
        self.imp()
            .reaction_type
            .borrow()
            .as_ref()
            .unwrap()
            .0
            .clone()
    }
}

/// A stable identity for a reaction type, for matching/deduplicating reactions.
pub(crate) fn reaction_type_key(reaction_type: &tdlib::enums::ReactionType) -> String {
    match reaction_type {
        tdlib::enums::ReactionType::Emoji(data) => format!("e:{}", data.emoji),
        tdlib::enums::ReactionType::CustomEmoji(data) => format!("c:{}", data.custom_emoji_id),
        tdlib::enums::ReactionType::Paid => "paid".to_owned(),
    }
}

/// At most this many reactor avatars are drawn on a chip.
const MAX_CHIP_AVATARS: usize = 3;

/// How many reactor avatars a chip shows in place of its count. The official
/// clients draw avatars only while every reactor fits (up to three) and the
/// server sent them all; otherwise the chip falls back to the number.
fn chip_avatar_count(total_count: i32, recent_senders: usize) -> usize {
    if total_count <= 0 || total_count as usize > MAX_CHIP_AVATARS {
        return 0;
    }
    if recent_senders < total_count as usize {
        return 0;
    }
    total_count as usize
}

thread_local! {
    /// Custom-emoji stickers already resolved through `getCustomEmojiStickers`,
    /// keyed by `(client id, custom emoji id)`. Reaction custom emoji are a small
    /// and heavily repeated set, so each id costs one round-trip per run.
    static CUSTOM_EMOJI_STICKERS: RefCell<HashMap<(i32, i64), tdlib::types::Sticker>> =
        RefCell::new(HashMap::new());
}

/// The already-resolved sticker of a custom emoji, if any.
pub(crate) fn cached_custom_emoji_sticker(
    client_id: i32,
    custom_emoji_id: i64,
) -> Option<tdlib::types::Sticker> {
    CUSTOM_EMOJI_STICKERS.with(|cache| cache.borrow().get(&(client_id, custom_emoji_id)).cloned())
}

/// Resolves a custom emoji id to its sticker (`getCustomEmojiStickers`), using
/// and filling the per-client cache.
pub(crate) async fn resolve_custom_emoji_sticker(
    client_id: i32,
    custom_emoji_id: i64,
) -> Option<tdlib::types::Sticker> {
    if let Some(sticker) = cached_custom_emoji_sticker(client_id, custom_emoji_id) {
        return Some(sticker);
    }
    match tdlib::functions::get_custom_emoji_stickers(vec![custom_emoji_id], client_id).await {
        Ok(tdlib::enums::Stickers::Stickers(result)) => {
            let sticker = result.stickers.into_iter().next()?;
            CUSTOM_EMOJI_STICKERS.with(|cache| {
                cache
                    .borrow_mut()
                    .insert((client_id, custom_emoji_id), sticker.clone())
            });
            Some(sticker)
        }
        Err(e) => {
            log::debug!(
                "Failed to resolve custom emoji {custom_emoji_id}: {}",
                e.message
            );
            None
        }
    }
}

/// Resolves several custom emoji at once: one `getCustomEmojiStickers` for the
/// ids that are not known yet, none when all are. For text with custom emoji,
/// which is bound again on every scroll past it.
pub(crate) async fn resolve_custom_emoji_stickers(
    client_id: i32,
    custom_emoji_ids: &[i64],
) -> Vec<(i64, tdlib::types::Sticker)> {
    let mut resolved = Vec::with_capacity(custom_emoji_ids.len());
    let mut unknown = Vec::new();
    for &id in custom_emoji_ids {
        match cached_custom_emoji_sticker(client_id, id) {
            Some(sticker) => resolved.push((id, sticker)),
            None => unknown.push(id),
        }
    }
    if unknown.is_empty() {
        return resolved;
    }
    match tdlib::functions::get_custom_emoji_stickers(unknown, client_id).await {
        Ok(tdlib::enums::Stickers::Stickers(result)) => {
            for sticker in result.stickers {
                let tdlib::enums::StickerFullType::CustomEmoji(full_type) = &sticker.full_type
                else {
                    continue;
                };
                let id = full_type.custom_emoji_id;
                CUSTOM_EMOJI_STICKERS
                    .with(|cache| cache.borrow_mut().insert((client_id, id), sticker.clone()));
                resolved.push((id, sticker));
            }
        }
        Err(e) => log::debug!("Failed to resolve custom emoji: {}", e.message),
    }
    resolved
}

/// Returns the textual label of a reaction: the emoji itself for standard
/// reactions, a star for paid ones. A custom emoji is drawn as a sticker by the
/// chip (see [`resolve_custom_emoji_sticker`]); its label is only the textual
/// fallback (accessibility, tooltips) and is a neutral glyph because the
/// sticker's own emoji is not known before it is resolved.
fn reaction_label(reaction_type: &tdlib::enums::ReactionType) -> String {
    match reaction_type {
        tdlib::enums::ReactionType::Emoji(data) => data.emoji.clone(),
        tdlib::enums::ReactionType::Paid => "⭐".to_string(),
        tdlib::enums::ReactionType::CustomEmoji(_) => "🙂".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_only_when_every_reactor_fits() {
        assert_eq!(chip_avatar_count(1, 1), 1);
        assert_eq!(chip_avatar_count(3, 3), 3);
        // More reactors than avatars: show the number.
        assert_eq!(chip_avatar_count(4, 3), 0);
        // The server did not send every reactor (channels, big groups).
        assert_eq!(chip_avatar_count(2, 0), 0);
        assert_eq!(chip_avatar_count(2, 1), 0);
        assert_eq!(chip_avatar_count(0, 0), 0);
    }

    #[test]
    fn reaction_keys_are_distinct_per_kind() {
        let emoji = tdlib::enums::ReactionType::Emoji(tdlib::types::ReactionTypeEmoji {
            emoji: "👍".into(),
        });
        let custom =
            tdlib::enums::ReactionType::CustomEmoji(tdlib::types::ReactionTypeCustomEmoji {
                custom_emoji_id: 42,
            });
        assert_eq!(reaction_type_key(&emoji), "e:👍");
        assert_eq!(reaction_type_key(&custom), "c:42");
        assert_eq!(reaction_type_key(&tdlib::enums::ReactionType::Paid), "paid");
    }
}
