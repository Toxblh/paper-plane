//! Length limits of outgoing text: splitting a long message into several
//! (`message_text_length_max`) and measuring captions
//! (`message_caption_length_max`). Lengths are counted in UTF-16 code units,
//! the unit of entity offsets; that is never less than the number of
//! characters the server counts, so a part that fits here fits there.

use tdlib::enums::TextEntityType;
use tdlib::types::FormattedText;
use tdlib::types::TextEntity;

/// TDLib's defaults, used until the options arrive.
pub(crate) const DEFAULT_TEXT_LENGTH_MAX: usize = 4096;
pub(crate) const DEFAULT_CAPTION_LENGTH_MAX: usize = 1024;

/// How close to the limit the remaining-characters counter appears.
pub(crate) const COUNTER_THRESHOLD: i64 = 100;

/// Length of `text` in UTF-16 code units.
pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Characters left before `limit`; negative when over it.
pub(crate) fn remaining(text: &str, limit: usize) -> i64 {
    limit as i64 - utf16_len(text) as i64
}

/// The counter text to show for `text`, if it is close to or over `limit`.
pub(crate) fn counter_label(text: &str, limit: usize) -> Option<String> {
    let left = remaining(text, limit);
    (left <= COUNTER_THRESHOLD).then(|| left.to_string())
}

/// Characters that must stay glued to the character before them.
fn is_joiner(ch: char) -> bool {
    matches!(ch, '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{20E3}')
        || ('\u{1F3FB}'..='\u{1F3FF}').contains(&ch)
        || ('\u{0300}'..='\u{036F}').contains(&ch)
}

/// Splits `text` into parts of at most `max_units` UTF-16 code units each.
///
/// The cut is made, in order of preference, at the last line break, the last
/// sentence end or the last whitespace in the second half of the window (the
/// rule the official clients use), else exactly at the limit, never inside a
/// surrogate pair, an emoji sequence or a custom emoji. The whitespace at a
/// cut is dropped. Entities are clipped to their part, so one that crosses a
/// cut continues in the next part; offsets are re-based.
pub(crate) fn split_formatted_text(text: &FormattedText, max_units: usize) -> Vec<FormattedText> {
    let max_units = max_units.max(2);
    let chars: Vec<char> = text.text.chars().collect();
    // units[i] = UTF-16 offset of character i, plus one slot for the end.
    let mut units = Vec::with_capacity(chars.len() + 1);
    let mut total = 0usize;
    for ch in &chars {
        units.push(total);
        total += ch.len_utf16();
    }
    units.push(total);

    if total <= max_units {
        return vec![text.clone()];
    }

    // UTF-16 ranges that may not be cut: custom emoji.
    let atomic: Vec<(usize, usize)> = text
        .entities
        .iter()
        .filter(|entity| matches!(entity.r#type, TextEntityType::CustomEmoji(_)))
        .map(|entity| {
            let start = entity.offset.max(0) as usize;
            (start, start + entity.length.max(0) as usize)
        })
        .collect();

    let mut parts = Vec::new();
    let mut start = 0usize;
    while start < chars.len() {
        if !parts.is_empty() {
            while start < chars.len() && chars[start].is_whitespace() {
                start += 1;
            }
            if start == chars.len() {
                break;
            }
        }

        let end = if total - units[start] <= max_units {
            chars.len()
        } else {
            // The last character index the window can reach.
            let mut hard = start;
            while hard < chars.len() && units[hard + 1] - units[start] <= max_units {
                hard += 1;
            }
            let half = start + (hard - start) / 2;
            match soft_break(&chars, half, hard) {
                Some(index) => index,
                None => {
                    let cut = hard_cut(&chars, &units, &atomic, start, hard);
                    // Nothing sensible fits: cut at the limit after all.
                    if cut <= start {
                        hard.max(start + 1)
                    } else {
                        cut
                    }
                }
            }
        };

        let mut trimmed_end = end;
        while trimmed_end > start && chars[trimmed_end - 1].is_whitespace() {
            trimmed_end -= 1;
        }
        if trimmed_end > start {
            parts.push(slice(text, &chars, &units, start, trimmed_end));
        }
        start = end;
    }
    parts
}

/// Moves the cut at `hard` back until it splits neither an emoji sequence
/// nor a custom emoji.
fn hard_cut(
    chars: &[char],
    units: &[usize],
    atomic: &[(usize, usize)],
    start: usize,
    hard: usize,
) -> usize {
    let mut cut = hard;
    loop {
        let before = cut;
        while cut > start + 1 && cut < chars.len() && is_joiner(chars[cut]) {
            cut -= 1;
        }
        if cut > start + 1 && chars[cut - 1] == '\u{200D}' {
            cut -= 1;
        }
        if let Some(&(atom_start, _)) = atomic
            .iter()
            .find(|(from, to)| *from < units[cut] && units[cut] < *to)
        {
            let index = units.partition_point(|unit| *unit < atom_start);
            if index > start {
                cut = index;
            }
        }
        if cut == before {
            return cut;
        }
    }
}

/// The best cut in `(half, hard]`: after the last line break, else after the
/// last sentence end, else at the last whitespace. Returns the index the next
/// part starts at.
fn soft_break(chars: &[char], half: usize, hard: usize) -> Option<usize> {
    let window = || (half + 1..=hard).rev();
    if let Some(index) = window().find(|&i| chars[i - 1] == '\n') {
        return Some(index);
    }
    if let Some(index) = window().find(|&i| {
        i < chars.len()
            && chars[i].is_whitespace()
            && matches!(chars[i - 1], '.' | '!' | '?' | '…' | '。')
    }) {
        return Some(index);
    }
    window().find(|&i| i < chars.len() && chars[i].is_whitespace())
}

fn slice(
    text: &FormattedText,
    chars: &[char],
    units: &[usize],
    start: usize,
    end: usize,
) -> FormattedText {
    let (from, to) = (units[start] as i32, units[end] as i32);
    let entities = text
        .entities
        .iter()
        .filter_map(|entity| {
            let entity_start = entity.offset.max(from);
            let entity_end = (entity.offset + entity.length).min(to);
            (entity_end > entity_start).then(|| TextEntity {
                offset: entity_start - from,
                length: entity_end - entity_start,
                r#type: entity.r#type.clone(),
            })
        })
        .collect();
    FormattedText {
        text: chars[start..end].iter().collect(),
        entities,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> FormattedText {
        FormattedText {
            text: text.to_owned(),
            entities: Vec::new(),
        }
    }

    fn entity(offset: i32, length: i32, r#type: TextEntityType) -> TextEntity {
        TextEntity {
            offset,
            length,
            r#type,
        }
    }

    fn texts(parts: &[FormattedText]) -> Vec<&str> {
        parts.iter().map(|part| part.text.as_str()).collect()
    }

    #[test]
    fn short_text_is_one_part_untouched() {
        let text = FormattedText {
            text: " hello ".to_owned(),
            entities: vec![entity(1, 5, TextEntityType::Bold)],
        };
        assert_eq!(split_formatted_text(&text, 10), vec![text]);
    }

    #[test]
    fn prefers_line_break_then_sentence_then_space() {
        assert_eq!(
            texts(&split_formatted_text(&plain("aaaa bbbb\ncccc dddd"), 12)),
            ["aaaa bbbb", "cccc dddd"]
        );
        assert_eq!(
            texts(&split_formatted_text(&plain("aaa bbb. ccc ddd eee"), 14)),
            ["aaa bbb.", "ccc ddd eee"]
        );
        assert_eq!(
            texts(&split_formatted_text(&plain("aaaa bbbb cccc dddd"), 12)),
            ["aaaa bbbb", "cccc dddd"]
        );
    }

    #[test]
    fn a_break_in_the_first_half_is_not_used() {
        // The only space is too early: a hard cut wastes less.
        assert_eq!(
            texts(&split_formatted_text(&plain("a bbbbbbbbbbbbbb"), 10)),
            ["a bbbbbbbb", "bbbbbb"]
        );
    }

    #[test]
    fn hard_cut_without_whitespace() {
        let parts = split_formatted_text(&plain("abcdefghij"), 4);
        assert_eq!(texts(&parts), ["abcd", "efgh", "ij"]);
    }

    #[test]
    fn every_part_fits_and_nothing_but_whitespace_is_lost() {
        let source = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. \
                      Sed do eiusmod tempor 👍👍👍 incididunt ut labore.\n\nUt enim ad minim."
            .repeat(7);
        let parts = split_formatted_text(&plain(&source), 50);
        assert!(parts.len() > 7);
        assert!(parts.iter().all(|part| utf16_len(&part.text) <= 50));
        let strip = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>();
        let joined: String = parts.iter().map(|part| strip(&part.text)).collect();
        assert_eq!(joined, strip(&source));
    }

    #[test]
    fn limit_is_in_utf16_units_and_pairs_stay_whole() {
        // Each thumb is two units: only two fit into five.
        let parts = split_formatted_text(&plain("👍👍👍👍👍"), 5);
        assert_eq!(texts(&parts), ["👍👍", "👍👍", "👍"]);
    }

    #[test]
    fn emoji_sequences_are_not_cut() {
        // Family: man ZWJ woman ZWJ girl = 8 units; "ab" + it does not fit 8.
        let family = "👨\u{200D}👩\u{200D}👧";
        let parts = split_formatted_text(&plain(&format!("ab{family}")), 8);
        assert_eq!(texts(&parts), ["ab", family]);
    }

    #[test]
    fn entity_crossing_the_cut_continues_in_the_next_part() {
        // "aaaa bbbb cccc" with bold over "bbbb cccc" (offset 5, length 9).
        let text = FormattedText {
            text: "aaaa bbbb cccc".to_owned(),
            entities: vec![entity(5, 9, TextEntityType::Bold)],
        };
        let parts = split_formatted_text(&text, 10);
        assert_eq!(texts(&parts), ["aaaa bbbb", "cccc"]);
        assert_eq!(parts[0].entities, [entity(5, 4, TextEntityType::Bold)]);
        assert_eq!(parts[1].entities, [entity(0, 4, TextEntityType::Bold)]);
    }

    #[test]
    fn entity_offsets_are_utf16_and_rebased() {
        // "👍👍 xx yy": italic over "yy" at UTF-16 offset 8.
        let text = FormattedText {
            text: "👍👍 xx yy".to_owned(),
            entities: vec![
                entity(0, 2, TextEntityType::Bold),
                entity(8, 2, TextEntityType::Italic),
            ],
        };
        let parts = split_formatted_text(&text, 7);
        assert_eq!(texts(&parts), ["👍👍 xx", "yy"]);
        assert_eq!(parts[0].entities, [entity(0, 2, TextEntityType::Bold)]);
        assert_eq!(parts[1].entities, [entity(0, 2, TextEntityType::Italic)]);
    }

    #[test]
    fn entity_only_over_dropped_whitespace_disappears() {
        let text = FormattedText {
            text: "aaaa bbbb".to_owned(),
            entities: vec![entity(4, 1, TextEntityType::Underline)],
        };
        let parts = split_formatted_text(&text, 5);
        assert_eq!(texts(&parts), ["aaaa", "bbbb"]);
        assert!(parts.iter().all(|part| part.entities.is_empty()));
    }

    #[test]
    fn custom_emoji_is_not_cut() {
        // "ab" + a custom emoji over a flag (two characters, four units);
        // the limit falls between the two.
        let text = FormattedText {
            text: "ab🇷🇺d".to_owned(),
            entities: vec![entity(
                2,
                4,
                TextEntityType::CustomEmoji(tdlib::types::TextEntityTypeCustomEmoji {
                    custom_emoji_id: 7,
                }),
            )],
        };
        let parts = split_formatted_text(&text, 4);
        assert_eq!(texts(&parts), ["ab", "🇷🇺", "d"]);
        assert_eq!(parts[1].entities[0].offset, 0);
        assert_eq!(parts[1].entities[0].length, 4);
        assert!(parts[2].entities.is_empty());
    }

    #[test]
    fn counter_appears_near_the_limit() {
        assert_eq!(counter_label("abc", 1024), None);
        assert_eq!(counter_label(&"a".repeat(1000), 1024).as_deref(), Some("24"));
        assert_eq!(counter_label(&"a".repeat(1030), 1024).as_deref(), Some("-6"));
        assert_eq!(remaining("👍", 2), 0);
    }
}
