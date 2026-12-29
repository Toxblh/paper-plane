//! Recognition and normalisation of Telegram links (`tg:` and `t.me`).
//!
//! Classification of a link is TDLib's job (`getInternalLinkType`); this
//! module only decides whether a URI should be handed to it at all and brings
//! what users paste or what the desktop passes on the command line into a form
//! TDLib accepts.

/// Hosts whose links are Telegram's own. Username subdomains
/// (`username.t.me`) are matched by suffix.
const TELEGRAM_HOSTS: &[&str] = &["t.me", "telegram.me", "telegram.dog"];

fn is_telegram_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    TELEGRAM_HOSTS.iter().any(|known| {
        host == *known
            || host
                .strip_suffix(known)
                .is_some_and(|prefix| prefix.len() > 1 && prefix.ends_with('.'))
    })
}

/// Splits `rest` (what follows `scheme://`) into the host and everything
/// after it, dropping userinfo and port from the host.
fn split_host(rest: &str) -> (&str, &str) {
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    (host, tail)
}

/// Strips an ASCII-case-insensitive `prefix` from `text`.
fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Brings a Telegram link into canonical form: `tg:` links get a lower-case
/// scheme, `t.me` links get `https://` and a lower-case host, and bare
/// `t.me/…` text (no scheme) is accepted too. Returns `None` for anything
/// that is not a Telegram link, so callers can fall back to the default URL
/// opener.
pub(crate) fn normalize(uri: &str) -> Option<String> {
    let uri = uri.trim();
    if uri.is_empty() || uri.contains(char::is_whitespace) {
        return None;
    }

    if let Some(rest) = strip_prefix_ignore_case(uri, "tg:") {
        // `tg:resolve?…` and `tg://resolve?…` are the same link.
        let rest = rest.strip_prefix("//").unwrap_or(rest);
        if rest.is_empty() {
            return None;
        }
        return Some(format!("tg://{rest}"));
    }

    let rest = match strip_prefix_ignore_case(uri, "https://")
        .or_else(|| strip_prefix_ignore_case(uri, "http://"))
    {
        Some(rest) => rest,
        // Bare `t.me/…` text: anything with a scheme, a port or userinfo
        // (`mailto:someone@t.me`) is not that.
        None => {
            let authority_end = uri.find(['/', '?', '#']).unwrap_or(uri.len());
            if uri[..authority_end].contains([':', '@']) {
                return None;
            }
            uri
        }
    };
    let (host, tail) = split_host(rest);
    if !is_telegram_host(host) {
        return None;
    }
    Some(format!("https://{}{tail}", host.to_ascii_lowercase()))
}

/// Whether `uri` is an ordinary web link (`http`/`https`).
pub(crate) fn is_web_link(uri: &str) -> bool {
    strip_prefix_ignore_case(uri, "https://").is_some()
        || strip_prefix_ignore_case(uri, "http://").is_some()
}

/// The first Telegram link in free text (clipboard contents), normalised.
/// Surrounding punctuation that commonly sticks to pasted links is ignored.
pub(crate) fn find_link(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|token| {
            token
                .trim_start_matches(['(', '<', '"', '\''])
                .trim_end_matches([')', '>', '"', '\'', ',', '.', ';', '!'])
        })
        .find_map(normalize)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tg_scheme_is_canonicalised() {
        assert_eq!(
            normalize("tg://resolve?domain=telegram").as_deref(),
            Some("tg://resolve?domain=telegram")
        );
        assert_eq!(
            normalize("TG:resolve?domain=telegram").as_deref(),
            Some("tg://resolve?domain=telegram")
        );
        assert_eq!(normalize("tg:"), None);
        assert_eq!(normalize("tg://"), None);
    }

    #[test]
    fn t_me_links_get_https_and_lowercase_host() {
        assert_eq!(
            normalize("http://T.me/Durov/12?single").as_deref(),
            Some("https://t.me/Durov/12?single")
        );
        assert_eq!(
            normalize("https://telegram.me/joinchat/AbC").as_deref(),
            Some("https://telegram.me/joinchat/AbC")
        );
        assert_eq!(
            normalize("  t.me/+AbCdEf  ").as_deref(),
            Some("https://t.me/+AbCdEf")
        );
        assert_eq!(
            normalize("www.t.me/telegram").as_deref(),
            Some("https://www.t.me/telegram")
        );
    }

    #[test]
    fn username_subdomains_are_telegram_links() {
        assert_eq!(
            normalize("https://durov.t.me").as_deref(),
            Some("https://durov.t.me")
        );
        assert!(normalize("https://durov.t.me/12").is_some());
    }

    #[test]
    fn port_and_userinfo_do_not_hide_the_host() {
        assert!(normalize("https://t.me:443/telegram").is_some());
        // The real host is what follows the userinfo.
        assert!(!normalize("https://t.me@example.com/telegram").is_some());
    }

    #[test]
    fn foreign_links_are_rejected() {
        assert_eq!(normalize("https://example.com/t.me/x"), None);
        assert_eq!(normalize("https://not-t.me/x"), None);
        assert_eq!(normalize("https://xt.me/x"), None);
        assert_eq!(normalize("https://.t.me/x"), None);
        assert_eq!(normalize("mailto:someone@t.me"), None);
        assert_eq!(normalize("ftp://t.me/x"), None);
        assert_eq!(normalize("t.me/a b"), None);
        assert_eq!(normalize(""), None);
    }

    #[test]
    fn web_links_are_recognised() {
        assert!(is_web_link("https://example.com"));
        assert!(is_web_link("HTTP://example.com"));
        assert!(!is_web_link("mailto:a@b.c"));
        assert!(!is_web_link("tg://resolve"));
    }

    #[test]
    fn first_link_is_found_in_text() {
        assert_eq!(
            find_link("look at (https://t.me/telegram/5), nice").as_deref(),
            Some("https://t.me/telegram/5")
        );
        assert_eq!(
            find_link("see https://example.com then tg://settings").as_deref(),
            Some("tg://settings")
        );
        assert_eq!(find_link("nothing here"), None);
    }
}
