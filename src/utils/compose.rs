//! Pure helpers of the composer: formatting runs ⇄ TDLib entities, reply
//! quotes, URL / dice / inline-bot detection, album grouping and scheduling
//! dates. Nothing here touches GTK, so everything is unit-tested.

use tdlib::enums::TextEntityType;
use tdlib::types::FormattedText;
use tdlib::types::InputTextQuote;
use tdlib::types::TextEntity;

// ---------------------------------------------------------------------------
// UTF-16 offsets
// ---------------------------------------------------------------------------

/// Length of `text` in UTF-16 code units, the unit of TDLib entity offsets.
pub(crate) fn utf16_len(text: &str) -> i32 {
    text.chars().map(|c| c.len_utf16() as i32).sum()
}

/// Character index of the UTF-16 offset `units` (saturating at the end).
pub(crate) fn char_index_of_utf16(text: &str, units: i32) -> usize {
    let mut seen = 0i32;
    for (index, ch) in text.chars().enumerate() {
        if seen >= units {
            return index;
        }
        seen += ch.len_utf16() as i32;
    }
    text.chars().count()
}

// ---------------------------------------------------------------------------
// Formatting runs
// ---------------------------------------------------------------------------

/// A formatting the composer can apply to a selection.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum TextFormat {
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Spoiler,
    Code,
    /// A code block with an optional language.
    Pre(String),
    Quote,
    Link(String),
}

const TAG_PREFIX: &str = "papl-fmt-";

impl TextFormat {
    /// Name of the `GtkTextTag` carrying this format in the entry's buffer.
    pub(crate) fn tag_name(&self) -> String {
        match self {
            Self::Bold => format!("{TAG_PREFIX}bold"),
            Self::Italic => format!("{TAG_PREFIX}italic"),
            Self::Underline => format!("{TAG_PREFIX}underline"),
            Self::Strikethrough => format!("{TAG_PREFIX}strike"),
            Self::Spoiler => format!("{TAG_PREFIX}spoiler"),
            Self::Code => format!("{TAG_PREFIX}code"),
            Self::Pre(language) => format!("{TAG_PREFIX}pre:{language}"),
            Self::Quote => format!("{TAG_PREFIX}quote"),
            Self::Link(url) => format!("{TAG_PREFIX}link:{url}"),
        }
    }

    pub(crate) fn from_tag_name(name: &str) -> Option<Self> {
        let name = name.strip_prefix(TAG_PREFIX)?;
        Some(match name {
            "bold" => Self::Bold,
            "italic" => Self::Italic,
            "underline" => Self::Underline,
            "strike" => Self::Strikethrough,
            "spoiler" => Self::Spoiler,
            "code" => Self::Code,
            "quote" => Self::Quote,
            other => {
                if let Some(language) = other.strip_prefix("pre:") {
                    Self::Pre(language.to_owned())
                } else {
                    Self::Link(other.strip_prefix("link:")?.to_owned())
                }
            }
        })
    }

    pub(crate) fn entity_type(&self) -> TextEntityType {
        match self {
            Self::Bold => TextEntityType::Bold,
            Self::Italic => TextEntityType::Italic,
            Self::Underline => TextEntityType::Underline,
            Self::Strikethrough => TextEntityType::Strikethrough,
            Self::Spoiler => TextEntityType::Spoiler,
            Self::Code => TextEntityType::Code,
            Self::Pre(language) if language.is_empty() => TextEntityType::Pre,
            Self::Pre(language) => {
                TextEntityType::PreCode(tdlib::types::TextEntityTypePreCode {
                    language: language.clone(),
                })
            }
            Self::Quote => TextEntityType::BlockQuote,
            Self::Link(url) => {
                TextEntityType::TextUrl(tdlib::types::TextEntityTypeTextUrl { url: url.clone() })
            }
        }
    }

    /// The format that keeps `entity_type` editable in the entry; `None` for
    /// entities the entry tracks by other means (mentions, custom emoji) or
    /// that TDLib re-detects from the text on send (URLs, hashtags, …).
    pub(crate) fn from_entity_type(entity_type: &TextEntityType) -> Option<Self> {
        Some(match entity_type {
            TextEntityType::Bold => Self::Bold,
            TextEntityType::Italic => Self::Italic,
            TextEntityType::Underline => Self::Underline,
            TextEntityType::Strikethrough => Self::Strikethrough,
            TextEntityType::Spoiler => Self::Spoiler,
            TextEntityType::Code => Self::Code,
            TextEntityType::Pre => Self::Pre(String::new()),
            TextEntityType::PreCode(data) => Self::Pre(data.language.clone()),
            TextEntityType::BlockQuote | TextEntityType::ExpandableBlockQuote => Self::Quote,
            TextEntityType::TextUrl(data) => Self::Link(data.url.clone()),
            TextEntityType::Mention
            | TextEntityType::Hashtag
            | TextEntityType::Cashtag
            | TextEntityType::BotCommand
            | TextEntityType::Url
            | TextEntityType::EmailAddress
            | TextEntityType::PhoneNumber
            | TextEntityType::BankCardNumber
            | TextEntityType::MentionName(_)
            | TextEntityType::CustomEmoji(_)
            | TextEntityType::MediaTimestamp(_)
            | TextEntityType::DateTime(_) => return None,
        })
    }
}

/// A format applied to the characters `start..end` (character indices).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormatRun {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) format: TextFormat,
}

impl FormatRun {
    pub(crate) fn new(start: usize, end: usize, format: TextFormat) -> Self {
        Self { start, end, format }
    }
}

/// Converts formatting runs over `text` to TDLib entities with UTF-16
/// offsets. Touching or overlapping runs of the same format become one
/// entity; empty and out-of-range runs are dropped. The result is ordered by
/// offset, longer entities first.
pub(crate) fn entities_from_runs(text: &str, runs: &[FormatRun]) -> Vec<TextEntity> {
    // utf16_at[i] = UTF-16 offset of character i; one extra slot for the end.
    let mut utf16_at = Vec::with_capacity(text.len() + 1);
    let mut units = 0i32;
    for ch in text.chars() {
        utf16_at.push(units);
        units += ch.len_utf16() as i32;
    }
    utf16_at.push(units);
    let char_count = utf16_at.len() - 1;

    let mut sorted: Vec<&FormatRun> = runs.iter().collect();
    sorted.sort_by_key(|run| run.start);

    let mut merged: Vec<FormatRun> = Vec::new();
    for run in sorted {
        let start = run.start.min(char_count);
        let end = run.end.min(char_count);
        if start >= end {
            continue;
        }
        match merged
            .iter_mut()
            .find(|other| other.format == run.format && other.end >= start)
        {
            Some(other) => other.end = other.end.max(end),
            None => merged.push(FormatRun::new(start, end, run.format.clone())),
        }
    }

    let mut entities: Vec<TextEntity> = merged
        .into_iter()
        .map(|run| TextEntity {
            offset: utf16_at[run.start],
            length: utf16_at[run.end] - utf16_at[run.start],
            r#type: run.format.entity_type(),
        })
        .collect();
    entities.sort_by_key(|entity| (entity.offset, -entity.length));
    entities
}

/// The inverse of [`entities_from_runs`], for loading a draft or a message
/// being edited into the entry.
pub(crate) fn runs_from_entities(text: &str, entities: &[TextEntity]) -> Vec<FormatRun> {
    entities
        .iter()
        .filter_map(|entity| {
            let format = TextFormat::from_entity_type(&entity.r#type)?;
            let start = char_index_of_utf16(text, entity.offset);
            let end = char_index_of_utf16(text, entity.offset + entity.length);
            (start < end).then(|| FormatRun::new(start, end, format))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Reply quotes
// ---------------------------------------------------------------------------

/// Only these entities may (and must) be kept in a quote (`inputTextQuote`).
fn is_quote_entity(entity_type: &TextEntityType) -> bool {
    matches!(
        entity_type,
        TextEntityType::Bold
            | TextEntityType::Italic
            | TextEntityType::Underline
            | TextEntityType::Strikethrough
            | TextEntityType::Spoiler
            | TextEntityType::CustomEmoji(_)
    )
}

/// Builds the quote for `selected`, a fragment the user selected in a message
/// whose text (or caption) is `message`. `char_hint` is where the selection
/// started in the displayed text; the occurrence of the fragment nearest to
/// it wins, so a repeated word quotes the instance that was selected.
///
/// Returns `None` when the fragment is empty or not literally part of the
/// message (for example it spans replaced glyphs); the caller then replies
/// without a quote.
pub(crate) fn quote_from_selection(
    message: &FormattedText,
    selected: &str,
    char_hint: usize,
) -> Option<InputTextQuote> {
    let selected = selected.trim_matches(|c: char| c == '\n' || c == '\r');
    if selected.trim().is_empty() {
        return None;
    }

    let (byte_start, _) = message
        .text
        .match_indices(selected)
        .min_by_key(|(byte, _)| message.text[..*byte].chars().count().abs_diff(char_hint))?;

    let position = utf16_len(&message.text[..byte_start]);
    let length = utf16_len(selected);
    let end = position + length;

    let entities = message
        .entities
        .iter()
        .filter(|entity| is_quote_entity(&entity.r#type))
        .filter_map(|entity| {
            let start = entity.offset.max(position);
            let stop = (entity.offset + entity.length).min(end);
            (start < stop).then(|| TextEntity {
                offset: start - position,
                length: stop - start,
                r#type: entity.r#type.clone(),
            })
        })
        .collect();

    Some(InputTextQuote {
        text: FormattedText {
            text: selected.to_owned(),
            entities,
        },
        position,
    })
}

// ---------------------------------------------------------------------------
// Text probes
// ---------------------------------------------------------------------------

/// The first thing in `text` that looks like a link, used to decide whether
/// a link preview is worth requesting and to remember a dismissed preview.
pub(crate) fn first_url(text: &str) -> Option<&str> {
    for token in text.split_whitespace() {
        let token = token.trim_matches(|c: char| matches!(c, '(' | ')' | '<' | '>' | '"' | '\''));
        let token = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let lower = token.to_ascii_lowercase();
        let rest = lower
            .strip_prefix("https://")
            .or_else(|| lower.strip_prefix("http://"));
        let host = match rest {
            Some(rest) => rest,
            None if !lower.contains('@') => lower.as_str(),
            None => continue,
        };
        let host = host.split(['/', '?', '#']).next().unwrap_or_default();
        let Some((name, tld)) = host.rsplit_once('.') else {
            continue;
        };
        let tld = tld.split(':').next().unwrap_or_default();
        let name_ok = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '.' | '_'))
            && !name.starts_with('.')
            && !name.ends_with('.');
        let tld_ok = tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic());
        // Without a scheme, demand a path, "www." or a common TLD so "e.g" or
        // "file.rs" do not ask the server for a preview on every keystroke.
        let confident = rest.is_some()
            || lower.starts_with("www.")
            || lower.contains('/')
            || matches!(
                tld,
                "com" | "org" | "net" | "me" | "io" | "ru" | "dev" | "app" | "tv" | "info"
            );
        if name_ok && tld_ok && confident {
            return Some(token);
        }
    }
    None
}

/// Emoji that are sent as an animated dice when they make up the whole
/// message (the default value of the `dice_emojis` option).
const DICE_EMOJIS: [&str; 6] = ["🎲", "🎯", "🏀", "⚽", "🎰", "🎳"];

/// The dice emoji `text` consists of, if it is exactly one dice emoji.
pub(crate) fn dice_emoji(text: &str) -> Option<&'static str> {
    let trimmed = text.trim();
    // A variation selector may follow the emoji (⚽ is commonly typed as ⚽️).
    let bare = trimmed.strip_suffix('\u{fe0f}').unwrap_or(trimmed);
    DICE_EMOJIS.into_iter().find(|emoji| *emoji == bare)
}

/// Splits `@botusername query` typed at the very start of a message into the
/// username and the query. The space after the username is required, so a
/// plain mention being typed never starts an inline query.
pub(crate) fn inline_bot_query(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('@')?;
    let (username, query) = rest.split_once(' ')?;
    let valid = (3..=32).contains(&username.len())
        && username
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && username.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
    // A query is one line; a newline means ordinary text follows a mention.
    (valid && !query.contains('\n')).then_some((username, query))
}

// ---------------------------------------------------------------------------
// Attachments
// ---------------------------------------------------------------------------

/// How a picked file goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Photo,
    Video,
    Animation,
    Audio,
    Document,
}

/// Classifies a file by its extension. With `as_file` everything is a
/// document (the "send without compression" choice).
pub(crate) fn media_kind_for_path(path: &str, as_file: bool) -> MediaKind {
    if as_file {
        return MediaKind::Document;
    }
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match extension.as_str() {
        "jpg" | "jpeg" | "png" | "webp" => MediaKind::Photo,
        "mp4" | "m4v" | "mov" | "mkv" | "webm" | "avi" | "3gp" => MediaKind::Video,
        "gif" => MediaKind::Animation,
        "mp3" | "m4a" | "flac" | "ogg" | "oga" | "opus" | "wav" | "aac" => MediaKind::Audio,
        _ => MediaKind::Document,
    }
}

/// The most messages one album holds (`sendMessageAlbum`: 2-10 messages).
pub(crate) const ALBUM_MAX: usize = 10;

/// Which album a kind may share: photos and videos mix, documents only with
/// documents, audio only with audio, animations never.
fn album_class(kind: MediaKind) -> Option<u8> {
    match kind {
        MediaKind::Photo | MediaKind::Video => Some(0),
        MediaKind::Document => Some(1),
        MediaKind::Audio => Some(2),
        MediaKind::Animation => None,
    }
}

/// Splits the files (given by kind, in sending order) into sends: each inner
/// vector lists the indices of one album, or a single index for a lone
/// message. Order is preserved; only neighbours of a compatible kind group.
pub(crate) fn album_groups(kinds: &[MediaKind]) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut current_class = None;
    for (index, kind) in kinds.iter().enumerate() {
        let class = album_class(*kind);
        match groups.last_mut() {
            Some(group)
                if class.is_some() && class == current_class && group.len() < ALBUM_MAX =>
            {
                group.push(index)
            }
            _ => groups.push(vec![index]),
        }
        current_class = class;
    }
    groups
}

// ---------------------------------------------------------------------------
// Scheduling
// ---------------------------------------------------------------------------

/// Scheduled messages can be at most a year ahead.
pub(crate) const SCHEDULE_MAX_AHEAD: i64 = 365 * 24 * 60 * 60;
/// A date this close to now would be sent immediately by the server.
pub(crate) const SCHEDULE_MIN_AHEAD: i64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScheduleError {
    InPast,
    TooFar,
}

/// Checks a chosen send date (Unix time) against `now`.
pub(crate) fn validate_schedule_date(date: i64, now: i64) -> Result<i32, ScheduleError> {
    if date < now + SCHEDULE_MIN_AHEAD {
        Err(ScheduleError::InPast)
    } else if date > now + SCHEDULE_MAX_AHEAD {
        Err(ScheduleError::TooFar)
    } else {
        i32::try_from(date).map_err(|_| ScheduleError::TooFar)
    }
}

/// The date the picker opens on: the next five-minute mark that is at least
/// five minutes away.
pub(crate) fn default_schedule_date(now: i64) -> i64 {
    const STEP: i64 = 5 * 60;
    (now + STEP).div_euclid(STEP) * STEP + if (now + STEP) % STEP == 0 { 0 } else { STEP }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(offset: i32, length: i32, r#type: TextEntityType) -> TextEntity {
        TextEntity {
            offset,
            length,
            r#type,
        }
    }

    #[test]
    fn utf16_helpers_count_surrogate_pairs() {
        assert_eq!(utf16_len("a👍b"), 4);
        assert_eq!(char_index_of_utf16("a👍b", 3), 2);
        assert_eq!(char_index_of_utf16("abc", 99), 3);
    }

    #[test]
    fn runs_become_utf16_entities() {
        // "hi 👍 bold": the emoji is one char but two UTF-16 units.
        let text = "hi 👍 bold";
        let entities = entities_from_runs(text, &[FormatRun::new(5, 9, TextFormat::Bold)]);
        assert_eq!(entities, vec![entity(6, 4, TextEntityType::Bold)]);
    }

    #[test]
    fn touching_runs_of_one_format_merge() {
        let runs = [
            FormatRun::new(0, 2, TextFormat::Italic),
            FormatRun::new(2, 5, TextFormat::Italic),
            FormatRun::new(1, 3, TextFormat::Bold),
        ];
        let entities = entities_from_runs("abcdef", &runs);
        assert_eq!(
            entities,
            vec![
                entity(0, 5, TextEntityType::Italic),
                entity(1, 2, TextEntityType::Bold),
            ]
        );
    }

    #[test]
    fn separate_runs_of_one_format_stay_separate() {
        let runs = [
            FormatRun::new(0, 1, TextFormat::Code),
            FormatRun::new(3, 4, TextFormat::Code),
        ];
        let entities = entities_from_runs("abcd", &runs);
        assert_eq!(
            entities,
            vec![
                entity(0, 1, TextEntityType::Code),
                entity(3, 1, TextEntityType::Code),
            ]
        );
    }

    #[test]
    fn empty_and_out_of_range_runs_are_dropped() {
        let runs = [
            FormatRun::new(2, 2, TextFormat::Bold),
            FormatRun::new(10, 12, TextFormat::Bold),
            FormatRun::new(1, 99, TextFormat::Spoiler),
        ];
        let entities = entities_from_runs("abc", &runs);
        assert_eq!(entities, vec![entity(1, 2, TextEntityType::Spoiler)]);
    }

    #[test]
    fn longer_entity_sorts_first_at_equal_offset() {
        let runs = [
            FormatRun::new(0, 2, TextFormat::Bold),
            FormatRun::new(0, 4, TextFormat::Quote),
        ];
        let entities = entities_from_runs("abcd", &runs);
        assert_eq!(entities[0].r#type, TextEntityType::BlockQuote);
        assert_eq!(entities[1].r#type, TextEntityType::Bold);
    }

    #[test]
    fn links_and_code_blocks_keep_their_payload() {
        let runs = [
            FormatRun::new(0, 4, TextFormat::Link(String::from("https://e.org/"))),
            FormatRun::new(5, 9, TextFormat::Pre(String::from("rust"))),
            FormatRun::new(10, 11, TextFormat::Pre(String::new())),
        ];
        let entities = entities_from_runs("link code x", &runs);
        assert_eq!(
            entities[0].r#type,
            TextEntityType::TextUrl(tdlib::types::TextEntityTypeTextUrl {
                url: String::from("https://e.org/")
            })
        );
        assert_eq!(
            entities[1].r#type,
            TextEntityType::PreCode(tdlib::types::TextEntityTypePreCode {
                language: String::from("rust")
            })
        );
        assert_eq!(entities[2].r#type, TextEntityType::Pre);
    }

    #[test]
    fn entities_round_trip_through_runs() {
        let text = "a👍 bold link";
        let entities = vec![
            entity(4, 4, TextEntityType::Bold),
            entity(
                9,
                4,
                TextEntityType::TextUrl(tdlib::types::TextEntityTypeTextUrl {
                    url: String::from("https://e.org/"),
                }),
            ),
        ];
        let runs = runs_from_entities(text, &entities);
        assert_eq!(runs[0], FormatRun::new(3, 7, TextFormat::Bold));
        assert_eq!(entities_from_runs(text, &runs), entities);
    }

    #[test]
    fn untracked_entities_produce_no_runs() {
        let entities = vec![
            entity(0, 3, TextEntityType::Url),
            entity(0, 3, TextEntityType::Hashtag),
        ];
        assert!(runs_from_entities("abc", &entities).is_empty());
    }

    #[test]
    fn tag_names_round_trip() {
        for format in [
            TextFormat::Bold,
            TextFormat::Italic,
            TextFormat::Underline,
            TextFormat::Strikethrough,
            TextFormat::Spoiler,
            TextFormat::Code,
            TextFormat::Pre(String::new()),
            TextFormat::Pre(String::from("c++")),
            TextFormat::Quote,
            TextFormat::Link(String::from("https://example.org/a:b")),
        ] {
            assert_eq!(TextFormat::from_tag_name(&format.tag_name()), Some(format));
        }
        assert_eq!(TextFormat::from_tag_name("papl-mention"), None);
    }

    #[test]
    fn quote_position_is_utf16() {
        let message = FormattedText {
            text: String::from("👍 hello world"),
            entities: vec![],
        };
        let quote = quote_from_selection(&message, "world", 9).unwrap();
        assert_eq!(quote.position, 9);
        assert_eq!(quote.text.text, "world");
    }

    #[test]
    fn quote_picks_the_occurrence_nearest_to_the_selection() {
        let message = FormattedText {
            text: String::from("spam eggs spam"),
            entities: vec![],
        };
        assert_eq!(quote_from_selection(&message, "spam", 0).unwrap().position, 0);
        assert_eq!(quote_from_selection(&message, "spam", 10).unwrap().position, 10);
    }

    #[test]
    fn quote_keeps_only_allowed_entities_clipped_to_the_fragment() {
        let message = FormattedText {
            text: String::from("one two three"),
            entities: vec![
                entity(2, 7, TextEntityType::Bold),
                entity(4, 3, TextEntityType::Code),
                entity(0, 3, TextEntityType::Italic),
            ],
        };
        // "two three" starts at 4; bold covers 2..9 → 0..5 inside the quote.
        let quote = quote_from_selection(&message, "two three", 4).unwrap();
        assert_eq!(quote.position, 4);
        assert_eq!(quote.text.entities, vec![entity(0, 5, TextEntityType::Bold)]);
    }

    #[test]
    fn quote_of_foreign_or_blank_text_is_none() {
        let message = FormattedText {
            text: String::from("hello"),
            entities: vec![],
        };
        assert!(quote_from_selection(&message, "bye", 0).is_none());
        assert!(quote_from_selection(&message, "  ", 0).is_none());
        assert!(quote_from_selection(&message, "", 0).is_none());
    }

    #[test]
    fn first_url_finds_links_and_skips_lookalikes() {
        assert_eq!(first_url("see https://t.me/durov."), Some("https://t.me/durov"));
        assert_eq!(first_url("go to example.com now"), Some("example.com"));
        assert_eq!(first_url("(www.gnome.org)"), Some("www.gnome.org"));
        assert_eq!(first_url("docs.rs/gtk4 is nice"), Some("docs.rs/gtk4"));
        assert_eq!(first_url("mail me at a@b.com"), None);
        assert_eq!(first_url("edit main.rs e.g. now"), None);
        assert_eq!(first_url("no links here"), None);
        assert_eq!(first_url("v1.2"), None);
    }

    #[test]
    fn dice_emoji_must_be_the_whole_message() {
        assert_eq!(dice_emoji("🎲"), Some("🎲"));
        assert_eq!(dice_emoji(" 🎯\n"), Some("🎯"));
        assert_eq!(dice_emoji("⚽\u{fe0f}"), Some("⚽"));
        assert_eq!(dice_emoji("🎲🎲"), None);
        assert_eq!(dice_emoji("roll 🎲"), None);
        assert_eq!(dice_emoji("👍"), None);
        assert_eq!(dice_emoji(""), None);
    }

    #[test]
    fn inline_bot_query_needs_username_and_space() {
        assert_eq!(inline_bot_query("@gif cats"), Some(("gif", "cats")));
        assert_eq!(inline_bot_query("@gif "), Some(("gif", "")));
        assert_eq!(inline_bot_query("@pic a b"), Some(("pic", "a b")));
        assert_eq!(inline_bot_query("@gif"), None);
        assert_eq!(inline_bot_query("hey @gif cats"), None);
        assert_eq!(inline_bot_query("@ab x"), None);
        assert_eq!(inline_bot_query("@1bot x"), None);
        assert_eq!(inline_bot_query("@bad-name x"), None);
        assert_eq!(inline_bot_query("@ivan hi\nthere"), None);
    }

    #[test]
    fn media_kinds_by_extension() {
        assert_eq!(media_kind_for_path("/a/B.JPG", false), MediaKind::Photo);
        assert_eq!(media_kind_for_path("/a/clip.mp4", false), MediaKind::Video);
        assert_eq!(media_kind_for_path("/a/fun.gif", false), MediaKind::Animation);
        assert_eq!(media_kind_for_path("/a/song.flac", false), MediaKind::Audio);
        assert_eq!(media_kind_for_path("/a/notes.pdf", false), MediaKind::Document);
        assert_eq!(media_kind_for_path("/a/noext", false), MediaKind::Document);
        assert_eq!(media_kind_for_path("/a/clip.mp4", true), MediaKind::Document);
    }

    #[test]
    fn photos_and_videos_share_an_album() {
        use MediaKind::*;
        assert_eq!(album_groups(&[Photo, Video, Photo]), vec![vec![0, 1, 2]]);
    }

    #[test]
    fn documents_and_audio_group_only_with_their_own_kind() {
        use MediaKind::*;
        assert_eq!(
            album_groups(&[Photo, Document, Document, Audio, Audio, Photo]),
            vec![vec![0], vec![1, 2], vec![3, 4], vec![5]]
        );
    }

    #[test]
    fn animations_always_go_alone() {
        use MediaKind::*;
        assert_eq!(
            album_groups(&[Animation, Animation, Photo, Animation, Photo]),
            vec![vec![0], vec![1], vec![2], vec![3], vec![4]]
        );
    }

    #[test]
    fn albums_split_at_ten() {
        let kinds = [MediaKind::Photo; 23];
        let groups = album_groups(&kinds);
        assert_eq!(
            groups.iter().map(Vec::len).collect::<Vec<_>>(),
            vec![10, 10, 3]
        );
        assert_eq!(groups[1][0], 10);
        assert!(album_groups(&[]).is_empty());
    }

    #[test]
    fn schedule_date_bounds() {
        let now = 1_800_000_000;
        assert_eq!(validate_schedule_date(now, now), Err(ScheduleError::InPast));
        assert_eq!(
            validate_schedule_date(now + 9, now),
            Err(ScheduleError::InPast)
        );
        assert_eq!(validate_schedule_date(now + 10, now), Ok(1_800_000_010));
        assert_eq!(
            validate_schedule_date(now + SCHEDULE_MAX_AHEAD, now),
            Ok((now + SCHEDULE_MAX_AHEAD) as i32)
        );
        assert_eq!(
            validate_schedule_date(now + SCHEDULE_MAX_AHEAD + 1, now),
            Err(ScheduleError::TooFar)
        );
    }

    #[test]
    fn default_schedule_date_is_a_five_minute_mark_at_least_five_minutes_away() {
        // 12:00:00 → 12:05:00; 12:00:01 → 12:10:00; 12:04:59 → 12:10:00.
        let noon = 1_800_000_000 - 1_800_000_000 % 300;
        assert_eq!(default_schedule_date(noon), noon + 300);
        assert_eq!(default_schedule_date(noon + 1), noon + 600);
        assert_eq!(default_schedule_date(noon + 299), noon + 600);
    }
}
