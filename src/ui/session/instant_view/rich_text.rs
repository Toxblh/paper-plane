//! `RichText` → Pango markup, as a pure function.
//!
//! Every `RichText` variant of the schema has its own arm. Links become `<a>`
//! with an `href` the reader page interprets: ordinary URLs as they are,
//! same-page targets with the [`ANCHOR_SCHEME`] / [`REFERENCE_SCHEME`]
//! prefixes. Pango does not allow nested links, so a link inside a link keeps
//! only its text.

use tdlib::enums::RichText;

/// `href` prefix of a link to an anchor of the same page.
pub(crate) const ANCHOR_SCHEME: &str = "papl-anchor:";
/// `href` prefix of a link whose target has a cached Instant View
/// (`richTextUrl.is_cached`): the reader opens it as another page.
pub(crate) const INSTANT_VIEW_SCHEME: &str = "papl-instant-view:";
/// `href` prefix of a link to a reference (footnote) of the same page.
pub(crate) const REFERENCE_SCHEME: &str = "papl-reference:";

/// Escapes text for Pango markup (element content and attribute values).
pub(crate) fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            // Pango rejects most control characters.
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => escaped.push(c),
        }
    }
    escaped
}

/// Converts a rich text to Pango markup.
pub(crate) fn to_markup(text: &RichText) -> String {
    let mut markup = String::new();
    write_markup(text, false, &mut markup);
    markup
}

/// The text without any formatting (for titles, tooltips, clipboard).
pub(crate) fn to_plain(text: &RichText) -> String {
    let mut plain = String::new();
    write_plain(text, &mut plain);
    plain
}

/// Names of the anchors and references defined inside the text, so the page
/// can scroll to the block that holds them.
pub(crate) fn anchors(text: &RichText) -> Vec<String> {
    let mut names = Vec::new();
    collect_anchors(text, &mut names);
    names
}

/// Whether the text renders to nothing.
pub(crate) fn is_empty(text: &RichText) -> bool {
    to_plain(text).trim().is_empty()
}

fn wrap(open: &str, close: &str, inner: &RichText, in_link: bool, out: &mut String) {
    out.push_str(open);
    write_markup(inner, in_link, out);
    out.push_str(close);
}

fn link(href: &str, inner: &RichText, in_link: bool, out: &mut String) {
    if in_link || href.is_empty() {
        write_markup(inner, in_link, out);
        return;
    }
    out.push_str("<a href=\"");
    out.push_str(&escape(href));
    out.push_str("\">");
    write_markup(inner, true, out);
    out.push_str("</a>");
}

fn write_markup(text: &RichText, in_link: bool, out: &mut String) {
    match text {
        RichText::Plain(data) => out.push_str(&escape(&data.text)),
        RichText::Bold(data) => wrap("<b>", "</b>", &data.text, in_link, out),
        RichText::Italic(data) => wrap("<i>", "</i>", &data.text, in_link, out),
        RichText::Underline(data) => wrap("<u>", "</u>", &data.text, in_link, out),
        RichText::Strikethrough(data) => wrap("<s>", "</s>", &data.text, in_link, out),
        // Pango labels cannot hide text until clicked; a spoiler is shown
        // dimmed on a grey background instead.
        RichText::Spoiler(data) => wrap(
            "<span bgcolor=\"#808080\" bgalpha=\"30%\" alpha=\"60%\">",
            "</span>",
            &data.text,
            in_link,
            out,
        ),
        RichText::Subscript(data) => wrap("<sub>", "</sub>", &data.text, in_link, out),
        RichText::Superscript(data) => wrap("<sup>", "</sup>", &data.text, in_link, out),
        RichText::Marked(data) => wrap(
            "<span bgcolor=\"#f5c211\" bgalpha=\"40%\">",
            "</span>",
            &data.text,
            in_link,
            out,
        ),
        RichText::DateTime(data) => write_markup(&data.text, in_link, out),
        RichText::Mention(data) => {
            let href = if data.username.is_empty() {
                String::new()
            } else {
                format!("https://t.me/{}", data.username.trim_start_matches('@'))
            };
            link(&href, &data.text, in_link, out)
        }
        RichText::Hashtag(data) => write_markup(&data.text, in_link, out),
        RichText::Cashtag(data) => write_markup(&data.text, in_link, out),
        RichText::BankCardNumber(data) => wrap("<tt>", "</tt>", &data.text, in_link, out),
        RichText::BotCommand(data) => write_markup(&data.text, in_link, out),
        RichText::Fixed(data) => wrap("<tt>", "</tt>", &data.text, in_link, out),
        RichText::MentionName(data) => link(
            &format!("tg://user?id={}", data.user_id),
            &data.text,
            in_link,
            out,
        ),
        RichText::Url(data) if data.is_cached && !data.url.is_empty() => link(
            &format!("{INSTANT_VIEW_SCHEME}{}", data.url),
            &data.text,
            in_link,
            out,
        ),
        RichText::Url(data) => link(&data.url, &data.text, in_link, out),
        RichText::EmailAddress(data) => link(
            &format!("mailto:{}", data.email_address),
            &data.text,
            in_link,
            out,
        ),
        RichText::PhoneNumber(data) => link(
            &format!("tel:{}", data.phone_number),
            &data.text,
            in_link,
            out,
        ),
        // No inline images in a Pango label: the emoji's text stands in.
        RichText::CustomEmoji(data) => out.push_str(&escape(&data.alternative_text)),
        // Inline icons (small images inside a line) cannot be embedded.
        RichText::Icon(_) => {}
        RichText::MathematicalExpression(data) => {
            out.push_str("<tt>");
            out.push_str(&escape(&data.expression));
            out.push_str("</tt>");
        }
        RichText::Diff(data) => {
            wrap("<s>", "</s>", &data.old_text, in_link, out);
            out.push(' ');
            wrap("<u>", "</u>", &data.text, in_link, out);
        }
        RichText::Reference(data) => write_markup(&data.text, in_link, out),
        RichText::ReferenceLink(data) => link(
            &format!("{REFERENCE_SCHEME}{}", data.reference_name),
            &data.text,
            in_link,
            out,
        ),
        RichText::Anchor(_) => {}
        RichText::AnchorLink(data) => link(
            &format!("{ANCHOR_SCHEME}{}", data.anchor_name),
            &data.text,
            in_link,
            out,
        ),
        RichText::RichTexts(data) => {
            for text in &data.texts {
                write_markup(text, in_link, out);
            }
        }
    }
}

fn write_plain(text: &RichText, out: &mut String) {
    match text {
        RichText::Plain(data) => out.push_str(&data.text),
        RichText::Bold(data) => write_plain(&data.text, out),
        RichText::Italic(data) => write_plain(&data.text, out),
        RichText::Underline(data) => write_plain(&data.text, out),
        RichText::Strikethrough(data) => write_plain(&data.text, out),
        RichText::Spoiler(data) => write_plain(&data.text, out),
        RichText::Subscript(data) => write_plain(&data.text, out),
        RichText::Superscript(data) => write_plain(&data.text, out),
        RichText::Marked(data) => write_plain(&data.text, out),
        RichText::DateTime(data) => write_plain(&data.text, out),
        RichText::Mention(data) => write_plain(&data.text, out),
        RichText::Hashtag(data) => write_plain(&data.text, out),
        RichText::Cashtag(data) => write_plain(&data.text, out),
        RichText::BankCardNumber(data) => write_plain(&data.text, out),
        RichText::BotCommand(data) => write_plain(&data.text, out),
        RichText::Fixed(data) => write_plain(&data.text, out),
        RichText::MentionName(data) => write_plain(&data.text, out),
        RichText::Url(data) => write_plain(&data.text, out),
        RichText::EmailAddress(data) => write_plain(&data.text, out),
        RichText::PhoneNumber(data) => write_plain(&data.text, out),
        RichText::CustomEmoji(data) => out.push_str(&data.alternative_text),
        RichText::Icon(_) => {}
        RichText::MathematicalExpression(data) => out.push_str(&data.expression),
        RichText::Diff(data) => write_plain(&data.text, out),
        RichText::Reference(data) => write_plain(&data.text, out),
        RichText::ReferenceLink(data) => write_plain(&data.text, out),
        RichText::Anchor(_) => {}
        RichText::AnchorLink(data) => write_plain(&data.text, out),
        RichText::RichTexts(data) => {
            for text in &data.texts {
                write_plain(text, out);
            }
        }
    }
}

fn collect_anchors(text: &RichText, names: &mut Vec<String>) {
    match text {
        RichText::Plain(_)
        | RichText::CustomEmoji(_)
        | RichText::Icon(_)
        | RichText::MathematicalExpression(_) => {}
        RichText::Anchor(data) => names.push(data.name.clone()),
        RichText::Reference(data) => {
            names.push(data.name.clone());
            collect_anchors(&data.text, names);
        }
        RichText::Bold(data) => collect_anchors(&data.text, names),
        RichText::Italic(data) => collect_anchors(&data.text, names),
        RichText::Underline(data) => collect_anchors(&data.text, names),
        RichText::Strikethrough(data) => collect_anchors(&data.text, names),
        RichText::Spoiler(data) => collect_anchors(&data.text, names),
        RichText::Subscript(data) => collect_anchors(&data.text, names),
        RichText::Superscript(data) => collect_anchors(&data.text, names),
        RichText::Marked(data) => collect_anchors(&data.text, names),
        RichText::DateTime(data) => collect_anchors(&data.text, names),
        RichText::Mention(data) => collect_anchors(&data.text, names),
        RichText::Hashtag(data) => collect_anchors(&data.text, names),
        RichText::Cashtag(data) => collect_anchors(&data.text, names),
        RichText::BankCardNumber(data) => collect_anchors(&data.text, names),
        RichText::BotCommand(data) => collect_anchors(&data.text, names),
        RichText::Fixed(data) => collect_anchors(&data.text, names),
        RichText::MentionName(data) => collect_anchors(&data.text, names),
        RichText::Url(data) => collect_anchors(&data.text, names),
        RichText::EmailAddress(data) => collect_anchors(&data.text, names),
        RichText::PhoneNumber(data) => collect_anchors(&data.text, names),
        RichText::Diff(data) => {
            collect_anchors(&data.text, names);
            collect_anchors(&data.old_text, names);
        }
        RichText::ReferenceLink(data) => collect_anchors(&data.text, names),
        RichText::AnchorLink(data) => collect_anchors(&data.text, names),
        RichText::RichTexts(data) => {
            for text in &data.texts {
                collect_anchors(text, names);
            }
        }
    }
}

/// The label of an ordered list item: `value` in the numbering `kind`
/// ("1", "a", "A", "i", "I" as documented for `pageBlockListItem.type`).
pub(crate) fn list_item_number(value: i32, kind: &str) -> String {
    match kind {
        "a" => alphabetic(value, false),
        "A" => alphabetic(value, true),
        "i" => roman(value).to_lowercase(),
        "I" => roman(value),
        _ => value.to_string(),
    }
}

fn alphabetic(value: i32, upper: bool) -> String {
    if value <= 0 {
        return value.to_string();
    }
    let base = if upper { b'A' } else { b'a' };
    let mut letters = Vec::new();
    let mut rest = value;
    while rest > 0 {
        rest -= 1;
        letters.push(base + (rest % 26) as u8);
        rest /= 26;
    }
    letters.reverse();
    String::from_utf8(letters).unwrap_or_default()
}

fn roman(value: i32) -> String {
    if !(1..4000).contains(&value) {
        return value.to_string();
    }
    const NUMERALS: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut rest = value;
    let mut result = String::new();
    for (amount, numeral) in NUMERALS {
        while rest >= amount {
            result.push_str(numeral);
            rest -= amount;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use tdlib::types;

    use super::*;

    fn plain(text: &str) -> RichText {
        RichText::Plain(types::RichTextPlain { text: text.into() })
    }

    fn many(texts: Vec<RichText>) -> RichText {
        RichText::RichTexts(types::RichTexts { texts })
    }

    fn url(text: RichText, url: &str) -> RichText {
        RichText::Url(Box::new(types::RichTextUrl {
            text,
            url: url.into(),
            is_cached: false,
        }))
    }

    #[test]
    fn plain_text_is_escaped() {
        assert_eq!(
            to_markup(&plain("a < b & \"c\" > 'd'")),
            "a &lt; b &amp; &quot;c&quot; &gt; &apos;d&apos;"
        );
        assert_eq!(to_markup(&plain("a\u{0}b\nc")), "ab\nc");
    }

    #[test]
    fn inline_styles() {
        let bold = RichText::Bold(Box::new(types::RichTextBold { text: plain("b") }));
        let italic = RichText::Italic(Box::new(types::RichTextItalic { text: plain("i") }));
        let underline =
            RichText::Underline(Box::new(types::RichTextUnderline { text: plain("u") }));
        let strike =
            RichText::Strikethrough(Box::new(types::RichTextStrikethrough { text: plain("s") }));
        let fixed = RichText::Fixed(Box::new(types::RichTextFixed { text: plain("f") }));
        let sub = RichText::Subscript(Box::new(types::RichTextSubscript { text: plain("2") }));
        let sup = RichText::Superscript(Box::new(types::RichTextSuperscript { text: plain("3") }));
        assert_eq!(
            to_markup(&many(vec![
                bold, italic, underline, strike, fixed, sub, sup
            ])),
            "<b>b</b><i>i</i><u>u</u><s>s</s><tt>f</tt><sub>2</sub><sup>3</sup>"
        );
    }

    #[test]
    fn marked_text_gets_a_background() {
        let marked = RichText::Marked(Box::new(types::RichTextMarked { text: plain("m") }));
        let markup = to_markup(&marked);
        assert!(markup.starts_with("<span bgcolor="));
        assert!(markup.ends_with(">m</span>"));
    }

    #[test]
    fn nested_styles_nest() {
        let inner = RichText::Italic(Box::new(types::RichTextItalic { text: plain("x&y") }));
        let outer = RichText::Bold(Box::new(types::RichTextBold { text: inner }));
        assert_eq!(to_markup(&outer), "<b><i>x&amp;y</i></b>");
        assert_eq!(to_plain(&outer), "x&y");
    }

    #[test]
    fn links_escape_their_target() {
        assert_eq!(
            to_markup(&url(plain("site"), "https://example.com/?a=1&b=\"2\"")),
            "<a href=\"https://example.com/?a=1&amp;b=&quot;2&quot;\">site</a>"
        );
    }

    #[test]
    fn cached_links_open_in_the_reader() {
        let cached = RichText::Url(Box::new(types::RichTextUrl {
            text: plain("next"),
            url: "https://example.com/2".into(),
            is_cached: true,
        }));
        assert_eq!(
            to_markup(&cached),
            "<a href=\"papl-instant-view:https://example.com/2\">next</a>"
        );
    }

    #[test]
    fn email_and_phone_links() {
        let email = RichText::EmailAddress(Box::new(types::RichTextEmailAddress {
            text: plain("mail"),
            email_address: "a@example.com".into(),
        }));
        let phone = RichText::PhoneNumber(Box::new(types::RichTextPhoneNumber {
            text: plain("call"),
            phone_number: "+123".into(),
        }));
        assert_eq!(
            to_markup(&email),
            "<a href=\"mailto:a@example.com\">mail</a>"
        );
        assert_eq!(to_markup(&phone), "<a href=\"tel:+123\">call</a>");
    }

    #[test]
    fn a_link_inside_a_link_keeps_only_its_text() {
        let inner = url(plain("inner"), "https://inner.example");
        let outer = url(many(vec![plain("outer "), inner]), "https://outer.example");
        assert_eq!(
            to_markup(&outer),
            "<a href=\"https://outer.example\">outer inner</a>"
        );
    }

    #[test]
    fn an_empty_target_is_not_a_link() {
        assert_eq!(to_markup(&url(plain("text"), "")), "text");
    }

    #[test]
    fn same_page_links_use_the_private_schemes() {
        let anchor_link = RichText::AnchorLink(Box::new(types::RichTextAnchorLink {
            text: plain("up"),
            anchor_name: "top & more".into(),
            url: "https://example.com/#top".into(),
        }));
        assert_eq!(
            to_markup(&anchor_link),
            "<a href=\"papl-anchor:top &amp; more\">up</a>"
        );
        let reference_link = RichText::ReferenceLink(Box::new(types::RichTextReferenceLink {
            text: plain("[1]"),
            reference_name: "n1".into(),
            url: String::new(),
        }));
        assert_eq!(
            to_markup(&reference_link),
            "<a href=\"papl-reference:n1\">[1]</a>"
        );
    }

    #[test]
    fn anchors_and_references_are_collected() {
        let anchor = RichText::Anchor(types::RichTextAnchor { name: "a1".into() });
        let reference = RichText::Reference(Box::new(types::RichTextReference {
            name: "n1".into(),
            text: plain("note"),
        }));
        let text = many(vec![plain("x"), anchor, reference]);
        assert_eq!(to_markup(&text), "xnote");
        assert_eq!(anchors(&text), ["a1", "n1"]);
    }

    #[test]
    fn mentions_link_to_the_profile() {
        let mention = RichText::Mention(Box::new(types::RichTextMention {
            text: plain("@durov"),
            username: "durov".into(),
        }));
        assert_eq!(
            to_markup(&mention),
            "<a href=\"https://t.me/durov\">@durov</a>"
        );
        let by_id = RichText::MentionName(Box::new(types::RichTextMentionName {
            text: plain("Pavel"),
            user_id: 42,
        }));
        assert_eq!(to_markup(&by_id), "<a href=\"tg://user?id=42\">Pavel</a>");
    }

    #[test]
    fn custom_emoji_and_math_fall_back_to_text() {
        let emoji = RichText::CustomEmoji(types::RichTextCustomEmoji {
            custom_emoji_id: 1,
            alternative_text: "🙂".into(),
        });
        let math = RichText::MathematicalExpression(types::RichTextMathematicalExpression {
            expression: "a<b".into(),
        });
        assert_eq!(to_markup(&many(vec![emoji, math])), "🙂<tt>a&lt;b</tt>");
    }

    #[test]
    fn diff_strikes_the_old_text() {
        let diff = RichText::Diff(Box::new(types::RichTextDiff {
            text: plain("new"),
            old_text: plain("old"),
        }));
        assert_eq!(to_markup(&diff), "<s>old</s> <u>new</u>");
        assert_eq!(to_plain(&diff), "new");
    }

    #[test]
    fn emptiness() {
        assert!(is_empty(&plain("  ")));
        assert!(is_empty(&many(vec![])));
        assert!(!is_empty(&plain("x")));
    }

    #[test]
    fn list_numbering() {
        assert_eq!(list_item_number(3, "1"), "3");
        assert_eq!(list_item_number(1, "a"), "a");
        assert_eq!(list_item_number(27, "a"), "aa");
        assert_eq!(list_item_number(28, "A"), "AB");
        assert_eq!(list_item_number(4, "i"), "iv");
        assert_eq!(list_item_number(1994, "I"), "MCMXCIV");
        assert_eq!(list_item_number(0, "I"), "0");
    }
}
