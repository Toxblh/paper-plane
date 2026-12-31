//! Which emoji the user uses most, and the skin tone chosen for each: what
//! the picker shows first, as Telegram for Android keeps it (`Emoji.java`:
//! `emojiUseHistory`, `recentEmoji`, `emojiColor`).
//!
//! The history is a use count per emoji. "Recently used" is the 48 with the
//! highest counts; a new emoji starts at one and, when the history is full,
//! takes the place of the last of them. Before anything was used the history
//! holds Telegram's default set once. A custom emoji is in it as `animated_`
//! and its identifier, among the standard ones. Like Android's, the history
//! is one for all accounts, kept in the application settings.

use std::cell::RefCell;

use gtk::prelude::*;
use unicode_segmentation::UnicodeSegmentation;

use super::emoji_data;

/// `Emoji.MAX_RECENT_EMOJI_COUNT`.
pub(crate) const MAX_RECENT: usize = 48;
/// What a custom emoji's entry starts with, followed by its identifier.
const CUSTOM_PREFIX: &str = "animated_";

const HISTORY_KEY: &str = "emoji-use-history";
const FILLED_KEY: &str = "emoji-history-filled";
const TONES_KEY: &str = "emoji-skin-tones";

/// One entry of "recently used".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Recent {
    Emoji(String),
    Custom(i64),
}

impl Recent {
    fn parse(code: &str) -> Option<Self> {
        match code.strip_prefix(CUSTOM_PREFIX) {
            Some(id) => id.parse().ok().map(Self::Custom),
            None => Some(Self::Emoji(code.to_owned())),
        }
    }
}

/// The use counts, most recently used first.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct History {
    counts: Vec<(String, u32)>,
}

impl History {
    /// Telegram's default set: the first is the most used.
    fn defaults() -> Self {
        let count = emoji_data::DEFAULT_RECENT.len() as u32;
        Self {
            counts: emoji_data::DEFAULT_RECENT
                .iter()
                .enumerate()
                .map(|(index, emoji)| ((*emoji).to_owned(), count - index as u32))
                .collect(),
        }
    }

    /// From its stored form, `code=count` entries.
    fn parse<'a>(entries: impl Iterator<Item = &'a str>) -> Self {
        let mut counts: Vec<(String, u32)> = Vec::new();
        for entry in entries {
            // Not at the first "=": the keycap of "=" does not exist, but no
            // emoji ends with a digit either.
            let Some((code, count)) = entry.rsplit_once('=') else {
                continue;
            };
            let Ok(count) = count.parse::<u32>() else {
                continue;
            };
            if !code.is_empty() && count > 0 && !counts.iter().any(|(known, _)| known == code) {
                counts.push((code.to_owned(), count));
            }
        }
        Self { counts }
    }

    fn entries(&self) -> Vec<String> {
        self.counts
            .iter()
            .map(|(code, count)| format!("{code}={count}"))
            .collect()
    }

    /// The codes by use count, at most [`MAX_RECENT`] (`Emoji.sortEmoji`).
    /// Among equals the one used last comes first.
    fn sorted(&self) -> Vec<&str> {
        let mut sorted: Vec<&(String, u32)> = self.counts.iter().collect();
        sorted.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        sorted.truncate(MAX_RECENT);
        sorted.into_iter().map(|(code, _)| code.as_str()).collect()
    }

    /// Counts one use of `code` (`Emoji.addRecentEmoji`): a new emoji in a
    /// full history takes the place of the last of "recently used".
    fn add(&mut self, code: &str) {
        let count = match self.counts.iter().position(|(known, _)| known == code) {
            Some(position) => self.counts.remove(position).1,
            None => {
                if self.counts.len() >= MAX_RECENT
                    && let Some(last) = self.sorted().last().map(|last| (*last).to_owned())
                {
                    self.counts.retain(|(known, _)| *known != last);
                }
                0
            }
        };
        self.counts
            .insert(0, (code.to_owned(), count.saturating_add(1)));
    }
}

#[derive(Default)]
struct State {
    history: Option<History>,
    /// `(emoji, tone)` pairs.
    tones: Option<Vec<(String, String)>>,
    /// Emoji picked from the picker since the last message was sent: they
    /// were counted when picked and are not counted again with the message.
    picked: Vec<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn settings() -> super::PaperPlaneSettings {
    super::PaperPlaneSettings::default()
}

fn with_history<R>(f: impl FnOnce(&mut History) -> R) -> R {
    STATE.with_borrow_mut(|state| {
        let history = state.history.get_or_insert_with(|| {
            let settings = settings();
            let stored = settings.strv(HISTORY_KEY);
            let history = History::parse(stored.iter().map(|entry| entry.as_str()));
            if !history.counts.is_empty() || settings.boolean(FILLED_KEY) {
                return history;
            }
            // Once: a history the user cleared stays empty.
            let mut history = History::defaults();
            // What the picker remembered before it kept use counts, the
            // most recent first.
            for emoji in settings.strv("recent-emojis").iter().rev() {
                history.add(&bare(emoji));
            }
            let _ = settings.set_boolean(FILLED_KEY, true);
            store(&settings, &history);
            history
        });
        f(history)
    })
}

fn store(settings: &super::PaperPlaneSettings, history: &History) {
    let entries = history.entries();
    let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
    let _ = settings.set_strv(HISTORY_KEY, entries);
}

/// "Recently used", most used first.
pub(crate) fn recent() -> Vec<Recent> {
    with_history(|history| {
        history
            .sorted()
            .into_iter()
            .filter_map(Recent::parse)
            .collect()
    })
}

fn count(code: &str) {
    with_history(|history| {
        history.add(code);
        store(&settings(), history);
    });
}

/// An emoji was picked (from the picker or a suggestion).
pub(crate) fn note_picked(emoji: &str) {
    let code = bare(emoji);
    if code.is_empty() {
        return;
    }
    count(&code);
    STATE.with_borrow_mut(|state| state.picked.push(code));
}

/// A custom emoji was picked.
pub(crate) fn note_picked_custom(custom_emoji_id: i64) {
    let code = format!("{CUSTOM_PREFIX}{custom_emoji_id}");
    count(&code);
    STATE.with_borrow_mut(|state| state.picked.push(code));
}

/// A message was sent with this text and these custom emoji: what was typed
/// or pasted into it counts as used too, once per message, as does what came
/// from the picker when it was picked.
pub(crate) fn note_sent(text: &str, custom_emoji_ids: &[i64]) {
    let picked = STATE.with_borrow_mut(|state| std::mem::take(&mut state.picked));
    let mut used: Vec<String> = Vec::new();
    for id in custom_emoji_ids {
        used.push(format!("{CUSTOM_PREFIX}{id}"));
    }
    // Only what Telegram has a picture for is an emoji here (`isValidEmoji`).
    for (start, end, _) in super::telegram_emoji::find_in_text(text) {
        used.push(bare(&text[start..end]));
    }
    let mut counted: Vec<&str> = Vec::new();
    for code in &used {
        if picked.contains(code) || counted.contains(&code.as_str()) {
            continue;
        }
        counted.push(code);
    }
    if counted.is_empty() {
        return;
    }
    with_history(|history| {
        for code in counted {
            history.add(code);
        }
        store(&settings(), history);
    });
}

/// [`note_sent`] for a message's text: a custom emoji stands in it as a
/// standard one, which is then not counted as used itself.
pub(crate) fn note_sent_formatted(text: &tdlib::types::FormattedText) {
    let mut custom: Vec<i64> = Vec::new();
    let mut hidden: Vec<(usize, usize)> = Vec::new();
    for entity in &text.entities {
        if let tdlib::enums::TextEntityType::CustomEmoji(data) = &entity.r#type {
            custom.push(data.custom_emoji_id);
            let start = entity.offset.max(0) as usize;
            hidden.push((start, start + entity.length.max(0) as usize));
        }
    }
    // The entities count in UTF-16 code units.
    let mut plain = String::with_capacity(text.text.len());
    let mut unit = 0;
    for c in text.text.chars() {
        let inside = hidden
            .iter()
            .any(|&(start, end)| unit >= start && unit < end);
        plain.push(if inside { ' ' } else { c });
        unit += c.len_utf16();
    }
    note_sent(&plain, &custom);
}

/// The form an emoji has in the history and in Telegram's tables: without
/// the selector U+FE0F.
pub(crate) fn bare(emoji: &str) -> String {
    emoji.chars().filter(|&c| c != '\u{fe0f}').collect()
}

/// The form an emoji is put into a text in: with the selector after the
/// characters that are text without it (`Emoji.fixEmoji`).
pub(crate) fn with_selectors(emoji: &str) -> String {
    let mut out = String::with_capacity(emoji.len() + 3);
    let mut chars = emoji.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        // A keycap is complete as it is.
        if c == '\u{20e3}' {
            out.extend(chars);
            break;
        }
        if emoji_data::NEEDS_SELECTOR.binary_search(&c).is_ok() && chars.peek() != Some(&'\u{fe0f}')
        {
            out.push('\u{fe0f}');
        }
    }
    out
}

/// The five skin tones, light to dark.
pub(crate) const TONES: [&str; 5] = [
    "\u{1f3fb}",
    "\u{1f3fc}",
    "\u{1f3fd}",
    "\u{1f3fe}",
    "\u{1f3ff}",
];

/// Whether `emoji` (a base of the picker's sections) takes a skin tone.
pub(crate) fn takes_tone(emoji: &str) -> bool {
    emoji_data::TONED.binary_search(&emoji).is_ok()
}

/// `emoji` in skin tone `tone` (`EmojiView.addColorToCode`): the tone goes
/// to the end, or before a trailing joiner and its one sign (the gender of
/// "🏃‍♀").
pub(crate) fn with_tone(emoji: &str, tone: &str) -> String {
    // "Facing right" is a joiner and an arrow after everything else: the
    // tone goes into what is before them.
    const RIGHT: &str = "\u{200d}\u{27a1}";
    if let Some(rest) = emoji.strip_suffix(RIGHT)
        && !rest.is_empty()
    {
        return with_tone(rest, tone) + RIGHT;
    }
    let chars: Vec<char> = emoji.chars().collect();
    let len = chars.len();
    let bmp = |c: char| (c as u32) <= 0xffff;
    // Android looks at UTF-16 units: the joiner two units from the end (one
    // sign of the basic plane after it), or three (a sign outside it, or one
    // inside it and its selector).
    let split = if len > 2 && chars[len - 2] == '\u{200d}' {
        len - 2
    } else if len > 3 && chars[len - 3] == '\u{200d}' && bmp(chars[len - 2]) && bmp(chars[len - 1])
    {
        len - 3
    } else {
        len
    };
    let mut out: String = chars[..split].iter().collect();
    out.push_str(tone);
    out.extend(&chars[split..]);
    out
}

fn with_tones<R>(f: impl FnOnce(&mut Vec<(String, String)>) -> R) -> R {
    STATE.with_borrow_mut(|state| {
        let tones = state.tones.get_or_insert_with(|| {
            settings()
                .strv(TONES_KEY)
                .iter()
                .filter_map(|entry| {
                    let (emoji, tone) = entry.as_str().rsplit_once('=')?;
                    Some((emoji.to_owned(), tone.to_owned()))
                })
                .collect()
        });
        f(tones)
    })
}

/// The skin tone last chosen for `emoji` (`Emoji.emojiColor`).
pub(crate) fn tone(emoji: &str) -> Option<String> {
    with_tones(|tones| {
        tones
            .iter()
            .find(|(known, _)| known == emoji)
            .map(|(_, tone)| tone.clone())
    })
}

/// Remembers `tone` for `emoji`; `None` goes back to the plain yellow one.
pub(crate) fn set_tone(emoji: &str, tone: Option<&str>) {
    with_tones(|tones| {
        tones.retain(|(known, _)| known != emoji);
        if let Some(tone) = tone {
            tones.push((emoji.to_owned(), tone.to_owned()));
        }
        let entries: Vec<String> = tones
            .iter()
            .map(|(emoji, tone)| format!("{emoji}={tone}"))
            .collect();
        let entries: Vec<&str> = entries.iter().map(String::as_str).collect();
        let _ = settings().set_strv(TONES_KEY, entries);
    });
}

/// `emoji` as the picker shows and inserts it: in the tone chosen for it.
pub(crate) fn toned(emoji: &str) -> String {
    match tone(emoji).filter(|_| takes_tone(emoji)) {
        Some(tone) => with_tone(emoji, &tone),
        None => emoji.to_owned(),
    }
}

/// The emoji of `text`, one per grapheme cluster that Telegram has a
/// picture for.
#[allow(dead_code)]
pub(crate) fn emoji_of(text: &str) -> Vec<&str> {
    text.graphemes(true)
        .filter(|grapheme| super::telegram_emoji::lookup(grapheme).is_some())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(history: &History) -> Vec<&str> {
        history.sorted()
    }

    #[test]
    fn defaults_are_in_telegrams_order() {
        let history = History::defaults();
        assert_eq!(codes(&history), emoji_data::DEFAULT_RECENT);
        assert_eq!(history.counts[0], ("😂".to_owned(), 34));
        assert_eq!(history.counts.last().unwrap().1, 1);
    }

    #[test]
    fn a_new_emoji_starts_at_the_end_and_climbs() {
        let mut history = History::defaults();
        history.add("🚀");
        // One use: after everything used more, before the default with one.
        let sorted = codes(&history);
        assert_eq!(sorted.len(), 35);
        assert_eq!(sorted[33], "🚀");
        assert_eq!(sorted[34], "😕");
        for _ in 0..40 {
            history.add("🚀");
        }
        assert_eq!(codes(&history)[0], "🚀");
    }

    #[test]
    fn a_full_history_drops_its_last_for_a_new_emoji() {
        let mut history = History::default();
        for index in 0..MAX_RECENT {
            let code = format!("e{index}");
            history.add(&code);
            // The earlier, the more used.
            for _ in 0..(MAX_RECENT - index) {
                history.add(&code);
            }
        }
        assert_eq!(codes(&history).len(), MAX_RECENT);
        let last = codes(&history)[MAX_RECENT - 1].to_owned();
        assert_eq!(last, format!("e{}", MAX_RECENT - 1));
        history.add("new");
        let sorted = codes(&history);
        assert_eq!(sorted.len(), MAX_RECENT);
        assert_eq!(sorted[MAX_RECENT - 1], "new");
        assert!(!sorted.contains(&last.as_str()));
        // A known one only gains a use.
        history.add("e0");
        assert_eq!(codes(&history).len(), MAX_RECENT);
    }

    #[test]
    fn the_stored_form_round_trips() {
        let mut history = History::defaults();
        history.add("animated_5368324170671202286");
        history.add("👍🏽");
        history.add("1\u{20e3}");
        let entries = history.entries();
        let parsed = History::parse(entries.iter().map(String::as_str));
        assert_eq!(parsed, history);
        // Broken entries are skipped, the rest is kept.
        let parsed = History::parse(["😀=3", "", "=4", "😃", "😄=x", "😀=9", "😁=0"].into_iter());
        assert_eq!(parsed.counts, [("😀".to_owned(), 3)]);
    }

    #[test]
    fn custom_emoji_are_told_apart() {
        assert_eq!(Recent::parse("animated_42"), Some(Recent::Custom(42)));
        assert_eq!(Recent::parse("animated_x"), None);
        assert_eq!(Recent::parse("😀"), Some(Recent::Emoji("😀".to_owned())));
    }

    #[test]
    fn tones_go_where_android_puts_them() {
        let tone = TONES[2];
        assert_eq!(with_tone("👍", tone), "👍🏽");
        // Before the joiner and the gender sign.
        assert_eq!(with_tone("🏃\u{200d}♀", tone), "🏃🏽\u{200d}♀");
        assert_eq!(with_tone("👩\u{200d}🦰", tone), "👩🏽\u{200d}🦰");
        // Facing right: the arrow stays last.
        assert_eq!(
            with_tone("🏃\u{200d}♀\u{200d}\u{27a1}", tone),
            "🏃🏽\u{200d}♀\u{200d}\u{27a1}"
        );
        assert!(takes_tone("👍"));
        assert!(!takes_tone("😀"));
        // Every toned form of the list has a picture.
        for emoji in emoji_data::TONED {
            for tone in TONES {
                let toned = with_tone(emoji, tone);
                assert!(
                    crate::utils::telegram_emoji::lookup(&toned).is_some(),
                    "{emoji} -> {toned:?}"
                );
            }
        }
    }

    #[test]
    fn selectors_are_added_on_insert() {
        assert_eq!(with_selectors("❤"), "❤\u{fe0f}");
        assert_eq!(with_selectors("❤\u{fe0f}"), "❤\u{fe0f}");
        assert_eq!(with_selectors("😀"), "😀");
        assert_eq!(with_selectors("1\u{20e3}"), "1\u{20e3}");
        assert_eq!(bare("❤\u{fe0f}"), "❤");
    }

    #[test]
    fn the_sections_are_telegrams() {
        assert_eq!(emoji_data::SECTIONS[0][0], "😀");
        assert_eq!(emoji_data::SECTIONS.len(), 8);
        // Sorted, as the binary searches need.
        assert!(emoji_data::TONED.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(
            emoji_data::NEEDS_SELECTOR
                .windows(2)
                .all(|pair| pair[0] < pair[1])
        );
        // Nothing twice in a section.
        for section in emoji_data::SECTIONS {
            let mut seen = std::collections::HashSet::new();
            assert!(section.iter().all(|emoji| seen.insert(*emoji)));
        }
    }
}
