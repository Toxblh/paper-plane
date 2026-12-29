//! A compact tokenizer-based syntax highlighter for code blocks
//! (`textEntityTypePreCode`).
//!
//! It is deliberately lexical: comments, strings, numbers, keywords, a few
//! literals, call names, capitalised type names and annotations. That is what
//! the official clients show for a chat message, and it never has to parse
//! (messages are fragments, often not even valid code).

use std::ops::Range;

/// What a highlighted span is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TokenKind {
    Comment,
    String,
    Number,
    Keyword,
    /// `true`, `null`, `None`, …
    Literal,
    /// An identifier directly followed by `(`.
    Function,
    /// A capitalised identifier in a language where that means a type.
    Type,
    /// Preprocessor lines, attributes, decorators, annotations.
    Meta,
    /// A markup tag name with its brackets.
    Tag,
    /// A markup attribute name.
    Attribute,
    /// A JSON object key.
    Key,
}

impl TokenKind {
    /// The colour of the kind as `0xRRGGBB`, for a light or a dark surface.
    pub(crate) fn color(self, dark: bool) -> u32 {
        match (self, dark) {
            (Self::Comment, false) => 0x6f6e73,
            (Self::Comment, true) => 0x9a9996,
            (Self::String, false) => 0x18794e,
            (Self::String, true) => 0x8ff0a4,
            (Self::Number | Self::Literal | Self::Attribute, false) => 0xa85400,
            (Self::Number | Self::Literal | Self::Attribute, true) => 0xffbe6f,
            (Self::Keyword, false) => 0x8230a8,
            (Self::Keyword, true) => 0xdc8add,
            (Self::Function | Self::Key, false) => 0x1a5fb4,
            (Self::Function | Self::Key, true) => 0x99c1f1,
            (Self::Type, false) => 0x0e7c86,
            (Self::Type, true) => 0x93ddc2,
            (Self::Meta, false) => 0x8a6100,
            (Self::Meta, true) => 0xf8e45c,
            (Self::Tag, false) => 0xc01c28,
            (Self::Tag, true) => 0xf66151,
        }
    }
}

/// A highlighted byte range of the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) range: Range<usize>,
    pub(crate) kind: TokenKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flavor {
    /// C-like and scripting languages, driven by the tables in [`Language`].
    Code,
    Json,
    Markup,
}

/// A supported language.
#[derive(Debug)]
pub(crate) struct Language {
    /// The name shown in the code block header.
    pub(crate) name: &'static str,
    aliases: &'static [&'static str],
    flavor: Flavor,
    keywords: &'static [&'static str],
    literals: &'static [&'static str],
    line_comments: &'static [&'static str],
    block_comment: Option<(&'static str, &'static str)>,
    /// Characters that open (and close) a string.
    quotes: &'static [char],
    /// `"""`/`'''` strings that span lines.
    triple_quotes: bool,
    /// `'` is a character literal or a lifetime, not a string quote.
    char_literals: bool,
    /// Keywords match in any case (SQL).
    case_insensitive: bool,
    /// Capitalised identifiers are type names.
    capitalized_types: bool,
    /// What starts a [`TokenKind::Meta`] token.
    meta: Meta,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meta {
    None,
    /// `#include …` to the end of the line.
    Preprocessor,
    /// `#[…]` / `#![…]`.
    RustAttribute,
    /// `@name`.
    At,
}

const NO_LANGUAGE: Language = Language {
    name: "",
    aliases: &[],
    flavor: Flavor::Code,
    keywords: &[],
    literals: &[],
    line_comments: &[],
    block_comment: None,
    quotes: &['"'],
    triple_quotes: false,
    char_literals: false,
    case_insensitive: false,
    capitalized_types: false,
    meta: Meta::None,
};

const C_COMMENT: Option<(&str, &str)> = Some(("/*", "*/"));

// Keyword tables read better packed than one word per line.
#[rustfmt::skip]
static LANGUAGES: &[Language] = &[
    Language {
        name: "Rust",
        aliases: &["rust", "rs"],
        keywords: &[
            "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
            "extern", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
            "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait",
            "type", "unsafe", "use", "where", "while", "union", "macro_rules",
        ],
        literals: &["true", "false", "None", "Some", "Ok", "Err"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        char_literals: true,
        capitalized_types: true,
        meta: Meta::RustAttribute,
        ..NO_LANGUAGE
    },
    Language {
        name: "C",
        aliases: &["c", "h"],
        keywords: C_KEYWORDS,
        literals: &["NULL", "true", "false"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        char_literals: true,
        meta: Meta::Preprocessor,
        ..NO_LANGUAGE
    },
    Language {
        name: "C++",
        aliases: &["cpp", "c++", "cc", "cxx", "hpp", "hxx", "hh"],
        keywords: CPP_KEYWORDS,
        literals: &["NULL", "nullptr", "true", "false"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        char_literals: true,
        meta: Meta::Preprocessor,
        ..NO_LANGUAGE
    },
    Language {
        name: "Python",
        aliases: &["python", "py", "python3", "py3"],
        keywords: &[
            "and", "as", "assert", "async", "await", "break", "case", "class", "continue", "def",
            "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
            "in", "is", "lambda", "match", "nonlocal", "not", "or", "pass", "raise", "return",
            "try", "while", "with", "yield", "self",
        ],
        literals: &["True", "False", "None"],
        line_comments: &["#"],
        quotes: &['"', '\''],
        triple_quotes: true,
        capitalized_types: true,
        meta: Meta::At,
        ..NO_LANGUAGE
    },
    Language {
        name: "JavaScript",
        aliases: &["javascript", "js", "jsx", "mjs", "cjs", "node"],
        keywords: JS_KEYWORDS,
        literals: JS_LITERALS,
        line_comments: &["//"],
        block_comment: C_COMMENT,
        quotes: &['"', '\'', '`'],
        capitalized_types: true,
        ..NO_LANGUAGE
    },
    Language {
        name: "TypeScript",
        aliases: &["typescript", "ts", "tsx"],
        keywords: TS_KEYWORDS,
        literals: JS_LITERALS,
        line_comments: &["//"],
        block_comment: C_COMMENT,
        quotes: &['"', '\'', '`'],
        capitalized_types: true,
        meta: Meta::At,
        ..NO_LANGUAGE
    },
    Language {
        name: "Go",
        aliases: &["go", "golang"],
        keywords: &[
            "break", "case", "chan", "const", "continue", "default", "defer", "else",
            "fallthrough", "for", "func", "go", "goto", "if", "import", "interface", "map",
            "package", "range", "return", "select", "struct", "switch", "type", "var", "string",
            "int", "int8", "int16", "int32", "int64", "uint", "uint8", "uint16", "uint32",
            "uint64", "float32", "float64", "bool", "byte", "rune", "error", "any",
        ],
        literals: &["true", "false", "nil", "iota"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        quotes: &['"', '`'],
        char_literals: true,
        ..NO_LANGUAGE
    },
    Language {
        name: "Java",
        aliases: &["java"],
        keywords: &[
            "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class",
            "const", "continue", "default", "do", "double", "else", "enum", "extends", "final",
            "finally", "float", "for", "goto", "if", "implements", "import", "instanceof", "int",
            "interface", "long", "native", "new", "package", "private", "protected", "public",
            "record", "return", "sealed", "short", "static", "strictfp", "super", "switch",
            "synchronized", "this", "throw", "throws", "transient", "try", "var", "void",
            "volatile", "while", "yield",
        ],
        literals: &["true", "false", "null"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        triple_quotes: true,
        char_literals: true,
        capitalized_types: true,
        meta: Meta::At,
        ..NO_LANGUAGE
    },
    Language {
        name: "Kotlin",
        aliases: &["kotlin", "kt", "kts"],
        keywords: &[
            "abstract", "actual", "annotation", "as", "break", "by", "catch", "class",
            "companion", "const", "constructor", "continue", "crossinline", "data", "do", "else",
            "enum", "expect", "external", "final", "finally", "for", "fun", "get", "if", "import",
            "in", "infix", "init", "inline", "inner", "interface", "internal", "is", "lateinit",
            "noinline", "object", "open", "operator", "out", "override", "package", "private",
            "protected", "public", "reified", "return", "sealed", "set", "super", "suspend",
            "tailrec", "this", "throw", "try", "typealias", "val", "value", "var", "vararg",
            "when", "where", "while",
        ],
        literals: &["true", "false", "null"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        triple_quotes: true,
        char_literals: true,
        capitalized_types: true,
        meta: Meta::At,
        ..NO_LANGUAGE
    },
    Language {
        name: "Swift",
        aliases: &["swift"],
        keywords: &[
            "actor", "any", "as", "associatedtype", "async", "await", "break", "case", "catch",
            "class", "continue", "convenience", "default", "defer", "deinit", "do", "else",
            "enum", "extension", "fallthrough", "fileprivate", "final", "for", "func", "get",
            "guard", "if", "import", "in", "indirect", "init", "inout", "internal", "is", "lazy",
            "let", "mutating", "nonisolated", "open", "operator", "override", "private",
            "protocol", "public", "repeat", "required", "rethrows", "return", "self", "Self",
            "set", "some", "static", "struct", "subscript", "super", "switch", "throw", "throws",
            "try", "typealias", "unowned", "var", "weak", "where", "while",
        ],
        literals: &["true", "false", "nil"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        triple_quotes: true,
        capitalized_types: true,
        meta: Meta::At,
        ..NO_LANGUAGE
    },
    Language {
        name: "JSON",
        aliases: &["json", "json5", "jsonc"],
        flavor: Flavor::Json,
        literals: &["true", "false", "null"],
        line_comments: &["//"],
        block_comment: C_COMMENT,
        ..NO_LANGUAGE
    },
    Language {
        name: "Bash",
        aliases: &["bash", "sh", "shell", "zsh", "console"],
        keywords: &[
            "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case",
            "esac", "in", "function", "select", "return", "exit", "break", "continue", "local",
            "export", "readonly", "declare", "unset", "shift", "source", "alias", "echo", "cd",
            "set", "trap", "eval", "exec", "test",
        ],
        literals: &["true", "false"],
        line_comments: &["#"],
        quotes: &['"', '\'', '`'],
        ..NO_LANGUAGE
    },
    Language {
        name: "SQL",
        aliases: &[
            "sql", "mysql", "postgresql", "postgres", "psql", "pgsql", "sqlite", "plsql", "tsql",
        ],
        keywords: &[
            "add", "all", "alter", "and", "any", "as", "asc", "begin", "between", "by", "case",
            "check", "column", "commit", "constraint", "create", "cross", "database", "default",
            "delete", "desc", "distinct", "drop", "else", "end", "exists", "foreign", "from",
            "full", "group", "having", "if", "in", "index", "inner", "insert", "intersect", "into",
            "is", "join", "key", "left", "like", "limit", "not", "offset", "on", "or", "order",
            "outer", "primary", "references", "returning", "right", "rollback", "select", "set",
            "table", "then", "transaction", "union", "unique", "update", "using", "values", "view",
            "when", "where", "with",
        ],
        literals: &["true", "false", "null"],
        line_comments: &["--"],
        block_comment: C_COMMENT,
        quotes: &['\'', '"'],
        case_insensitive: true,
        ..NO_LANGUAGE
    },
    Language {
        name: "HTML",
        aliases: &["html", "htm", "xhtml", "vue", "svelte"],
        flavor: Flavor::Markup,
        ..NO_LANGUAGE
    },
    Language {
        name: "XML",
        aliases: &["xml", "svg", "xsl", "plist", "rss"],
        flavor: Flavor::Markup,
        ..NO_LANGUAGE
    },
];

// Keyword tables read better packed than one word per line.
#[rustfmt::skip]
const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else",
    "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long", "register",
    "restrict", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef",
    "union", "unsigned", "void", "volatile", "while", "bool", "size_t", "int8_t", "int16_t",
    "int32_t", "int64_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t",
];

// Keyword tables read better packed than one word per line.
#[rustfmt::skip]
const CPP_KEYWORDS: &[&str] = &[
    "alignas", "alignof", "auto", "bool", "break", "case", "catch", "char", "class", "concept",
    "const", "consteval", "constexpr", "constinit", "const_cast", "continue", "co_await",
    "co_return", "co_yield", "decltype", "default", "delete", "do", "double", "dynamic_cast",
    "else", "enum", "explicit", "export", "extern", "final", "float", "for", "friend", "goto",
    "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept", "operator",
    "override", "private", "protected", "public", "register", "reinterpret_cast", "requires",
    "return", "short", "signed", "sizeof", "static", "static_assert", "static_cast", "struct",
    "switch", "template", "this", "thread_local", "throw", "try", "typedef", "typeid",
    "typename", "union", "unsigned", "using", "virtual", "void", "volatile", "while", "size_t",
    "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t",
];

// Keyword tables read better packed than one word per line.
#[rustfmt::skip]
const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
    "default", "delete", "do", "else", "export", "extends", "finally", "for", "from", "function",
    "get", "if", "import", "in", "instanceof", "let", "new", "of", "return", "set", "static",
    "super", "switch", "this", "throw", "try", "typeof", "var", "void", "while", "with", "yield",
];

// Keyword tables read better packed than one word per line.
#[rustfmt::skip]
const TS_KEYWORDS: &[&str] = &[
    "abstract", "any", "as", "asserts", "async", "await", "boolean", "break", "case", "catch",
    "class", "const", "continue", "debugger", "declare", "default", "delete", "do", "else",
    "enum", "export", "extends", "finally", "for", "from", "function", "get", "if", "implements",
    "import", "in", "infer", "instanceof", "interface", "is", "keyof", "let", "namespace",
    "never", "new", "number", "object", "of", "override", "private", "protected", "public",
    "readonly", "return", "satisfies", "set", "static", "string", "super", "switch", "symbol",
    "this", "throw", "try", "type", "typeof", "unknown", "var", "void", "while", "with", "yield",
];

const JS_LITERALS: &[&str] = &["true", "false", "null", "undefined", "NaN", "Infinity"];

/// Code longer than this is left plain (a message cannot be, but rich
/// messages and pasted previews can).
const MAX_HIGHLIGHT_BYTES: usize = 128 * 1024;

/// The language for the tag of a `preCode` entity (`rust`, `c++`, `py`, …),
/// matched case-insensitively.
pub(crate) fn language(tag: &str) -> Option<&'static Language> {
    let tag = tag.trim().to_lowercase();
    if tag.is_empty() {
        return None;
    }
    LANGUAGES
        .iter()
        .find(|language| language.aliases.contains(&tag.as_str()))
}

/// The tokens of `code` in `language`, in source order and never
/// overlapping. Byte ranges always fall on character boundaries.
pub(crate) fn tokenize(code: &str, language: &Language) -> Vec<Token> {
    if code.len() > MAX_HIGHLIGHT_BYTES {
        return Vec::new();
    }
    match language.flavor {
        Flavor::Code => tokenize_code(code, language),
        Flavor::Json => tokenize_json(code, language),
        Flavor::Markup => tokenize_markup(code),
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_ident_continue(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The first character of `code[at..]`.
fn char_at(code: &str, at: usize) -> Option<char> {
    code[at..].chars().next()
}

/// The end of the line starting at `from` (excluding the newline).
fn line_end(code: &str, from: usize) -> usize {
    code[from..].find('\n').map_or(code.len(), |i| from + i)
}

/// The end of a string that opens with `quote` at `start`, honouring
/// backslash escapes. A single-line string stops at the end of its line.
fn string_end(code: &str, start: usize, quote: char, multiline: bool) -> usize {
    let mut chars = code[start + quote.len_utf8()..].char_indices();
    let base = start + quote.len_utf8();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c == quote {
            return base + i + c.len_utf8();
        } else if c == '\n' && !multiline {
            return base + i;
        }
    }
    code.len()
}

/// The end of a number starting at `start`: digits, letters (hex digits,
/// suffixes, exponents), `_`, `.` followed by a digit, and an exponent sign.
fn number_end(code: &str, start: usize) -> usize {
    let bytes = code.as_bytes();
    let is_hex = code[start..].starts_with("0x") || code[start..].starts_with("0X");
    let mut end = start;
    while end < bytes.len() {
        let b = bytes[end];
        let accept = match b {
            b'0'..=b'9' | b'_' | b'a'..=b'z' | b'A'..=b'Z' => true,
            b'.' => bytes.get(end + 1).is_some_and(u8::is_ascii_digit),
            b'+' | b'-' => !is_hex && end > start && matches!(bytes[end - 1], b'e' | b'E'),
            _ => false,
        };
        if !accept {
            break;
        }
        end += 1;
    }
    end
}

fn tokenize_code(code: &str, language: &Language) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut push = |range: Range<usize>, kind| {
        if !range.is_empty() {
            tokens.push(Token { range, kind });
        }
    };

    let mut at = 0;
    // Whether only whitespace precedes `at` on its line (for `#include`).
    let mut line_start = true;

    while at < code.len() {
        let rest = &code[at..];
        let c = char_at(code, at).unwrap();

        if c == '\n' {
            line_start = true;
            at += 1;
            continue;
        }
        if c.is_whitespace() {
            at += c.len_utf8();
            continue;
        }
        let was_line_start = std::mem::replace(&mut line_start, false);

        if let Some((open, close)) = language.block_comment
            && rest.starts_with(open)
        {
            let end = rest[open.len()..]
                .find(close)
                .map_or(code.len(), |i| at + open.len() + i + close.len());
            push(at..end, TokenKind::Comment);
            at = end;
            continue;
        }

        if language
            .line_comments
            .iter()
            .any(|prefix| rest.starts_with(prefix))
            // `$#` and `${#var}` are not comments in a shell.
            && !(c == '#' && at > 0 && matches!(code.as_bytes()[at - 1], b'$' | b'{'))
        {
            let end = line_end(code, at);
            push(at..end, TokenKind::Comment);
            at = end;
            continue;
        }

        match language.meta {
            Meta::Preprocessor if c == '#' && was_line_start => {
                // The directive itself; its arguments are tokenized normally
                // except for an `<header>` name.
                let name_end = at
                    + 1
                    + rest[1..]
                        .find(|c: char| !c.is_whitespace())
                        .map_or(0, |skip| {
                            skip + rest[1 + skip..]
                                .find(|c: char| !c.is_alphanumeric() && c != '_')
                                .unwrap_or(rest.len() - 1 - skip)
                        });
                push(at..name_end, TokenKind::Meta);
                at = name_end;
                let line = line_end(code, at);
                let tail = &code[at..line];
                if let Some(open) = tail.find('<')
                    && tail[..open].trim().is_empty()
                    && let Some(close) = tail[open..].find('>')
                {
                    push(at + open..at + open + close + 1, TokenKind::String);
                    at += open + close + 1;
                }
                continue;
            }
            Meta::RustAttribute
                if c == '#' && (rest.starts_with("#[") || rest.starts_with("#![")) =>
            {
                let mut depth = 0usize;
                let mut end = code.len();
                for (i, c) in rest.char_indices() {
                    match c {
                        '[' => depth += 1,
                        ']' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                end = at + i + 1;
                                break;
                            }
                        }
                        '\n' if depth == 0 => {
                            end = at + i;
                            break;
                        }
                        _ => {}
                    }
                }
                push(at..end, TokenKind::Meta);
                at = end;
                continue;
            }
            Meta::At if c == '@' && rest[1..].starts_with(is_ident_start) => {
                let end = at
                    + 1
                    + rest[1..]
                        .find(|c: char| !is_ident_continue(c) && c != '.')
                        .unwrap_or(rest.len() - 1);
                push(at..end, TokenKind::Meta);
                at = end;
                continue;
            }
            _ => {}
        }

        if language.triple_quotes
            && let Some(quote) = ["\"\"\"", "'''"]
                .into_iter()
                .find(|quote| rest.starts_with(quote))
        {
            let end = rest[3..].find(quote).map_or(code.len(), |i| at + 3 + i + 3);
            push(at..end, TokenKind::String);
            at = end;
            continue;
        }

        if language.quotes.contains(&c) {
            let end = string_end(code, at, c, c == '`');
            push(at..end, TokenKind::String);
            at = end;
            continue;
        }

        if c == '\'' && language.char_literals {
            // `'a'`, `'\n'`, `'\u{1F600}'`; anything else (a Rust lifetime)
            // is left alone.
            let mut chars = rest[1..].char_indices();
            let closing = match chars.next() {
                Some((_, '\\')) => rest[2..]
                    .char_indices()
                    .skip(1)
                    .take(10)
                    .find(|(_, c)| *c == '\'')
                    .map(|(i, _)| 2 + i),
                Some((_, '\'')) | None => None,
                Some((i, first)) => {
                    let next = 1 + i + first.len_utf8();
                    rest[next..].starts_with('\'').then_some(next)
                }
            };
            if let Some(closing) = closing {
                push(at..at + closing + 1, TokenKind::String);
                at += closing + 1;
            } else {
                at += 1;
                // Skip the lifetime's name so that it is not read as a keyword.
                at += code[at..]
                    .find(|c: char| !is_ident_continue(c))
                    .unwrap_or(code.len() - at);
            }
            continue;
        }

        if c.is_ascii_digit() || (c == '.' && rest[1..].starts_with(|c: char| c.is_ascii_digit())) {
            let end = number_end(code, at).max(at + 1);
            push(at..end, TokenKind::Number);
            at = end;
            continue;
        }

        if is_ident_start(c) {
            let end = at
                + rest
                    .find(|c: char| !is_ident_continue(c))
                    .unwrap_or(rest.len());
            let word = &code[at..end];
            let matches = |list: &[&str]| {
                if language.case_insensitive {
                    list.iter().any(|item| item.eq_ignore_ascii_case(word))
                } else {
                    list.contains(&word)
                }
            };
            let after = code[end..].trim_start_matches([' ', '\t']);
            if matches(language.keywords) {
                push(at..end, TokenKind::Keyword);
            } else if matches(language.literals) {
                push(at..end, TokenKind::Literal);
            } else if after.starts_with('(') || (after.starts_with('!') && is_rust_macro(after)) {
                push(at..end, TokenKind::Function);
            } else if language.capitalized_types
                && word.starts_with(char::is_uppercase)
                && word.chars().any(char::is_lowercase)
            {
                push(at..end, TokenKind::Type);
            }
            at = end;
            continue;
        }

        at += c.len_utf8();
    }

    tokens
}

/// `name!(`, `name![`, `name!{` — but not `a != b`.
fn is_rust_macro(after: &str) -> bool {
    after[1..].starts_with(['(', '[', '{'])
}

fn tokenize_json(code: &str, language: &Language) -> Vec<Token> {
    let mut tokens = tokenize_code(code, language);
    // A string followed by a colon is an object key.
    for token in &mut tokens {
        if token.kind == TokenKind::String && code[token.range.end..].trim_start().starts_with(':')
        {
            token.kind = TokenKind::Key;
        }
    }
    tokens
}

fn tokenize_markup(code: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut at = 0;

    while at < code.len() {
        let rest = &code[at..];
        let Some(open) = rest.find(['<', '&']) else {
            break;
        };
        at += open;
        let rest = &code[at..];

        if let Some(reference) = rest.strip_prefix('&') {
            // A character reference: `&amp;`, `&#x20;`.
            let end = reference
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '#'))
                .map(|i| 1 + i);
            match end {
                Some(end) if end > 1 && rest[end..].starts_with(';') => {
                    tokens.push(Token {
                        range: at..at + end + 1,
                        kind: TokenKind::Literal,
                    });
                    at += end + 1;
                }
                _ => at += 1,
            }
            continue;
        }

        if let Some(comment) = rest.strip_prefix("<!--") {
            let end = comment.find("-->").map_or(code.len(), |i| at + 4 + i + 3);
            tokens.push(Token {
                range: at..end,
                kind: TokenKind::Comment,
            });
            at = end;
            continue;
        }

        // `<name`, `</name`, `<?xml`, `<!DOCTYPE`.
        let name_start = 1 + rest[1..]
            .find(|c: char| !matches!(c, '/' | '?' | '!'))
            .unwrap_or(0);
        let name_len = rest[name_start..]
            .find(|c: char| !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
            .unwrap_or(rest.len() - name_start);
        if name_len == 0 {
            // A lone `<` in text.
            at += 1;
            continue;
        }
        tokens.push(Token {
            range: at..at + name_start + name_len,
            kind: TokenKind::Tag,
        });
        at += name_start + name_len;

        // Attributes up to the closing bracket.
        while at < code.len() {
            let c = char_at(code, at).unwrap();
            if c == '>' {
                tokens.push(Token {
                    range: at..at + 1,
                    kind: TokenKind::Tag,
                });
                at += 1;
                break;
            }
            if (c == '/' || c == '?') && code[at + 1..].starts_with('>') {
                tokens.push(Token {
                    range: at..at + 2,
                    kind: TokenKind::Tag,
                });
                at += 2;
                break;
            }
            if c == '"' || c == '\'' {
                let end = code[at + 1..]
                    .find(c)
                    .map_or(code.len(), |i| at + 1 + i + 1);
                tokens.push(Token {
                    range: at..end,
                    kind: TokenKind::String,
                });
                at = end;
                continue;
            }
            if c == '<' {
                // An unclosed tag; start over at the next one.
                break;
            }
            if c.is_alphabetic() || matches!(c, '_' | ':' | '@') {
                let end = at
                    + code[at..]
                        .find(|c: char| {
                            !(c.is_alphanumeric() || matches!(c, '-' | '_' | ':' | '.' | '@'))
                        })
                        .unwrap_or(code.len() - at);
                tokens.push(Token {
                    range: at..end,
                    kind: TokenKind::Attribute,
                });
                at = end;
                continue;
            }
            at += c.len_utf8();
        }
    }

    tokens
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tokens of `code` as `(text, kind)` pairs.
    fn lex<'a>(code: &'a str, tag: &str) -> Vec<(&'a str, TokenKind)> {
        let language = language(tag).unwrap_or_else(|| panic!("no language {tag}"));
        let tokens = tokenize(code, language);
        // Tokens are ordered, disjoint, non-empty and on char boundaries.
        let mut previous = 0;
        for token in &tokens {
            assert!(token.range.start >= previous, "{tokens:?}");
            assert!(token.range.end > token.range.start, "{tokens:?}");
            assert!(code.is_char_boundary(token.range.start));
            assert!(code.is_char_boundary(token.range.end));
            previous = token.range.end;
        }
        tokens
            .into_iter()
            .map(|token| (&code[token.range], token.kind))
            .collect()
    }

    use TokenKind::*;

    #[test]
    fn language_tags_resolve() {
        assert_eq!(language("rust").unwrap().name, "Rust");
        assert_eq!(language(" RS ").unwrap().name, "Rust");
        assert_eq!(language("c").unwrap().name, "C");
        assert_eq!(language("C++").unwrap().name, "C++");
        assert_eq!(language("py").unwrap().name, "Python");
        assert_eq!(language("js").unwrap().name, "JavaScript");
        assert_eq!(language("tsx").unwrap().name, "TypeScript");
        assert_eq!(language("golang").unwrap().name, "Go");
        assert_eq!(language("java").unwrap().name, "Java");
        assert_eq!(language("kt").unwrap().name, "Kotlin");
        assert_eq!(language("swift").unwrap().name, "Swift");
        assert_eq!(language("json").unwrap().name, "JSON");
        assert_eq!(language("sh").unwrap().name, "Bash");
        assert_eq!(language("postgresql").unwrap().name, "SQL");
        assert_eq!(language("html").unwrap().name, "HTML");
        assert_eq!(language("xml").unwrap().name, "XML");
        assert!(language("").is_none());
        assert!(language("brainfuck").is_none());
    }

    #[test]
    fn every_alias_is_unique_and_lowercase() {
        let mut seen = std::collections::HashSet::new();
        for language in LANGUAGES {
            for alias in language.aliases {
                assert_eq!(*alias, alias.to_lowercase());
                assert!(seen.insert(*alias), "duplicate alias {alias}");
            }
        }
    }

    #[test]
    fn rust() {
        let code = "#[derive(Debug)]\nfn main() {\n    let x: Vec<u8> = vec![0x1f, 2]; // hi\n    println!(\"a\\\"b\");\n}";
        assert_eq!(
            lex(code, "rust"),
            vec![
                ("#[derive(Debug)]", Meta),
                ("fn", Keyword),
                ("main", Function),
                ("let", Keyword),
                ("Vec", Type),
                ("vec", Function),
                ("0x1f", Number),
                ("2", Number),
                ("// hi", Comment),
                ("println", Function),
                ("\"a\\\"b\"", String),
            ]
        );
    }

    #[test]
    fn rust_lifetimes_and_chars() {
        assert_eq!(
            lex("fn f<'a>(x: &'a str) -> char { 'x' }", "rs"),
            vec![("fn", Keyword), ("'x'", String)]
        );
        assert_eq!(
            lex("let c = '\\n'; let d = '\\u{1F600}'; a != b", "rs"),
            vec![
                ("let", Keyword),
                ("'\\n'", String),
                ("let", Keyword),
                ("'\\u{1F600}'", String),
            ]
        );
        assert_eq!(lex("&'static str", "rs"), vec![]);
    }

    #[test]
    fn c_and_cpp() {
        assert_eq!(
            lex(
                "#include <stdio.h>\nint main(void) { return 0; /* x\ny */ }",
                "c"
            ),
            vec![
                ("#include", Meta),
                ("<stdio.h>", String),
                ("int", Keyword),
                ("main", Function),
                ("void", Keyword),
                ("return", Keyword),
                ("0", Number),
                ("/* x\ny */", Comment),
            ]
        );
        assert_eq!(
            lex("#define N 3\nauto p = nullptr; char c = 'a';", "cpp"),
            vec![
                ("#define", Meta),
                ("3", Number),
                ("auto", Keyword),
                ("nullptr", Literal),
                ("char", Keyword),
                ("'a'", String),
            ]
        );
        // `#` in the middle of a line is not a directive.
        assert_eq!(lex("a # b", "c"), vec![]);
    }

    #[test]
    fn python() {
        let code = "@decorator\ndef f(x):\n    \"\"\"doc\n    string\"\"\"\n    return None if x else 'a#b'  # c";
        assert_eq!(
            lex(code, "python"),
            vec![
                ("@decorator", Meta),
                ("def", Keyword),
                ("f", Function),
                ("\"\"\"doc\n    string\"\"\"", String),
                ("return", Keyword),
                ("None", Literal),
                ("if", Keyword),
                ("else", Keyword),
                ("'a#b'", String),
                ("# c", Comment),
            ]
        );
    }

    #[test]
    fn javascript_and_typescript() {
        assert_eq!(
            lex("const s = `a\n${b}`; // c\nfoo(1.5e-3, null)", "js"),
            vec![
                ("const", Keyword),
                ("`a\n${b}`", String),
                ("// c", Comment),
                ("foo", Function),
                ("1.5e-3", Number),
                ("null", Literal),
            ]
        );
        assert_eq!(
            lex("interface A { x: number }", "ts"),
            vec![("interface", Keyword), ("number", Keyword)]
        );
        assert_eq!(
            lex("let p: Promise<void>", "ts"),
            vec![("let", Keyword), ("Promise", Type), ("void", Keyword)]
        );
    }

    #[test]
    fn go_java_kotlin_swift() {
        assert_eq!(
            lex("func main() { s := `raw\n` ; r := 'x' }", "go"),
            vec![
                ("func", Keyword),
                ("main", Function),
                ("`raw\n`", String),
                ("'x'", String),
            ]
        );
        assert_eq!(
            lex("@Override public String f() { return null; }", "java"),
            vec![
                ("@Override", Meta),
                ("public", Keyword),
                ("String", Type),
                ("f", Function),
                ("return", Keyword),
                ("null", Literal),
            ]
        );
        assert_eq!(
            lex("val x: Int = 1 // c", "kt"),
            vec![
                ("val", Keyword),
                ("Int", Type),
                ("1", Number),
                ("// c", Comment)
            ]
        );
        assert_eq!(
            lex("guard let x = y else { return nil }", "swift"),
            vec![
                ("guard", Keyword),
                ("let", Keyword),
                ("else", Keyword),
                ("return", Keyword),
                ("nil", Literal),
            ]
        );
    }

    #[test]
    fn json() {
        assert_eq!(
            lex(
                "{\"a\": [1, -2.5, true], \"b\" : \"c: d\", \"e\":null}",
                "json"
            ),
            vec![
                ("\"a\"", Key),
                ("1", Number),
                ("2.5", Number),
                ("true", Literal),
                ("\"b\"", Key),
                ("\"c: d\"", String),
                ("\"e\"", Key),
                ("null", Literal),
            ]
        );
    }

    #[test]
    fn bash() {
        assert_eq!(
            lex(
                "#!/bin/sh\nif [ $# -gt 0 ]; then echo \"x # y\"; fi # done",
                "bash"
            ),
            vec![
                ("#!/bin/sh", Comment),
                ("if", Keyword),
                ("0", Number),
                ("then", Keyword),
                ("echo", Keyword),
                ("\"x # y\"", String),
                ("fi", Keyword),
                ("# done", Comment),
            ]
        );
    }

    #[test]
    fn sql_keywords_ignore_case() {
        assert_eq!(
            lex(
                "SELECT name FROM t where id = 3 -- c\n AND s = 'it''s'",
                "sql"
            ),
            vec![
                ("SELECT", Keyword),
                ("FROM", Keyword),
                ("where", Keyword),
                ("3", Number),
                ("-- c", Comment),
                ("AND", Keyword),
                ("'it'", String),
                ("'s'", String),
            ]
        );
    }

    #[test]
    fn markup() {
        assert_eq!(
            lex(
                "<!-- c --><a href=\"x\" disabled>t &amp; u</a><br/> 1 < 2",
                "html"
            ),
            vec![
                ("<!-- c -->", Comment),
                ("<a", Tag),
                ("href", Attribute),
                ("\"x\"", String),
                ("disabled", Attribute),
                (">", Tag),
                ("&amp;", Literal),
                ("</a", Tag),
                (">", Tag),
                ("<br", Tag),
                ("/>", Tag),
            ]
        );
        assert_eq!(
            lex("<?xml version='1.0'?><ns:a/>", "xml"),
            vec![
                ("<?xml", Tag),
                ("version", Attribute),
                ("'1.0'", String),
                ("?>", Tag),
                ("<ns:a", Tag),
                ("/>", Tag),
            ]
        );
    }

    #[test]
    fn unterminated_constructs_end_at_the_source_end() {
        assert_eq!(lex("/* open", "c"), vec![("/* open", Comment)]);
        assert_eq!(lex("x = \"open\nnext", "js"), vec![("\"open", String)]);
        assert_eq!(lex("'''open", "py"), vec![("'''open", String)]);
        assert_eq!(
            lex("<a href=\"open", "html"),
            vec![("<a", Tag), ("href", Attribute), ("\"open", String)]
        );
        assert_eq!(lex("<!-- open", "xml"), vec![("<!-- open", Comment)]);
    }

    #[test]
    fn non_ascii_text_keeps_char_boundaries() {
        assert_eq!(
            lex("let привет = \"мир 🌍\"; // комментарий", "rust"),
            vec![
                ("let", Keyword),
                ("\"мир 🌍\"", String),
                ("// комментарий", Comment),
            ]
        );
        assert_eq!(lex("<тег атрибут='значение'>текст</тег>", "xml").len(), 6);
        assert_eq!(lex("'é' 'ab'", "rs"), vec![("'é'", String)]);
    }

    #[test]
    fn oversized_code_is_left_plain() {
        let code = "x ".repeat(MAX_HIGHLIGHT_BYTES);
        assert!(tokenize(&code, language("rust").unwrap()).is_empty());
    }

    #[test]
    fn colours_differ_between_schemes() {
        for kind in [
            Comment, String, Number, Keyword, Literal, Function, Type, Meta, Tag, Attribute, Key,
        ] {
            assert_ne!(kind.color(false), kind.color(true), "{kind:?}");
        }
    }
}
