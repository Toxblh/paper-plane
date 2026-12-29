//! Search-result snippets: the part of a message around the first match, with
//! the matched words emphasised (Pango markup).

/// Characters shown before the first match, so the match stays visible in a
/// single ellipsized line.
const LEAD_CHARS: usize = 24;
/// Upper bound of the snippet; the label ellipsizes the rest anyway.
const MAX_CHARS: usize = 160;

fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// The words of a search query that are worth highlighting.
fn query_words(query: &str) -> Vec<Vec<char>> {
    query
        .split_whitespace()
        .map(|word| word.chars().map(lower).collect::<Vec<char>>())
        .filter(|word| !word.is_empty())
        .collect()
}

/// Sorted, non-overlapping `[start, end)` character ranges of `text` matching
/// any of `words` (case-insensitive).
fn match_ranges(text: &[char], words: &[Vec<char>]) -> Vec<(usize, usize)> {
    let folded: Vec<char> = text.iter().copied().map(lower).collect();
    let mut ranges = Vec::new();
    let mut position = 0;
    while position < folded.len() {
        let hit = words
            .iter()
            .filter(|word| folded[position..].starts_with(word))
            .map(Vec::len)
            .max();
        match hit {
            Some(len) => {
                ranges.push((position, position + len));
                position += len;
            }
            None => position += 1,
        }
    }
    ranges
}

fn push_escaped(out: &mut String, chars: &[char]) {
    for c in chars {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&apos;"),
            '"' => out.push_str("&quot;"),
            c => out.push(*c),
        }
    }
}

/// One line of Pango markup for `text` with the words of `query` in bold. The
/// snippet starts shortly before the first match (prefixed with an ellipsis
/// when text was cut) and line breaks become spaces.
pub(super) fn snippet_markup(text: &str, query: &str) -> String {
    let chars: Vec<char> = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let ranges = match_ranges(&chars, &query_words(query));

    let first = ranges.first().map(|range| range.0).unwrap_or(0);
    let mut start = first.saturating_sub(LEAD_CHARS);
    // Do not start in the middle of a word when a boundary is close.
    if start > 0
        && let Some(space) = chars[start..first].iter().position(|c| *c == ' ')
    {
        start += space + 1;
    }
    let end = chars.len().min(start + MAX_CHARS);

    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let mut position = start;
    for (range_start, range_end) in ranges {
        if range_start >= end {
            break;
        }
        let range_end = range_end.min(end);
        push_escaped(&mut out, &chars[position..range_start]);
        out.push_str("<b>");
        push_escaped(&mut out, &chars[range_start..range_end]);
        out.push_str("</b>");
        position = range_end;
    }
    push_escaped(&mut out, &chars[position..end]);
    if end < chars.len() {
        out.push('…');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::snippet_markup;

    #[test]
    fn match_is_emphasised_case_insensitively() {
        assert_eq!(
            snippet_markup("Hello World", "world"),
            "Hello <b>World</b>"
        );
        assert_eq!(
            snippet_markup("Привет, мир", "МИР"),
            "Привет, <b>мир</b>"
        );
    }

    #[test]
    fn every_query_word_is_emphasised() {
        assert_eq!(
            snippet_markup("one two three two", "two one"),
            "<b>one</b> <b>two</b> three <b>two</b>"
        );
    }

    #[test]
    fn markup_characters_are_escaped() {
        assert_eq!(
            snippet_markup("a <b> & \"c\"", "c"),
            "a &lt;b&gt; &amp; &quot;<b>c</b>&quot;"
        );
    }

    #[test]
    fn text_without_a_match_is_kept_from_the_start() {
        assert_eq!(snippet_markup("line one\nline two", "zzz"), "line one line two");
        assert_eq!(snippet_markup("plain", ""), "plain");
    }

    #[test]
    fn long_lead_is_cut_at_a_word_boundary() {
        let text = format!("{} needle tail", "word ".repeat(20).trim_end());
        let snippet = snippet_markup(&text, "needle");
        assert!(snippet.starts_with('…'), "{snippet}");
        assert!(snippet.contains("<b>needle</b> tail"), "{snippet}");
        // The cut lands on a word boundary: the first shown word is whole.
        assert!(snippet.starts_with("…word "), "{snippet}");
    }

    #[test]
    fn long_text_is_truncated_with_an_ellipsis() {
        let snippet = snippet_markup(&"x".repeat(500), "y");
        assert_eq!(snippet.chars().count(), 161);
        assert!(snippet.ends_with('…'));
    }
}
