//! Widgets that are built once and kept between their uses, instead of
//! being built for every use: the sheet of the message menu with its rows
//! and reactions, the settings dialog, the emoji page of the picker, the
//! rows of the search page.
//!
//! Building is what an action's first frame pays for: construction from the
//! template, the first style computation of every node and its first
//! layout (see `docs/perf-actions.md`). A kept widget pays that once.
//!
//! Every kind has a name. `PAPER_PLANE_KEEP_OFF` switches kinds off for a
//! comparison on one build: a list of names (`menu,preferences`) or `all`; such
//! a kind is built for every use, as before. Each use is counted as a hit
//! (the kept widget was used) or a miss (it was built), and the counts are
//! in the frame log (`PAPER_PLANE_FRAME_LOG`) as `keep.<name>.hit` and
//! `keep.<name>.miss`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use crate::utils;

/// What can be kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Kind {
    /// The bottom sheet of the message menu and what is in it.
    MenuSheet,
    /// The rows of the message menu, when the next message has the same ones.
    MenuRows,
    /// The quick reactions of the message menu, likewise.
    MenuReactions,
    /// The settings dialog.
    Preferences,
    /// The emoji page of the picker, built before its first use.
    Picker,
    /// The rows of the search page: the results of a new search take the
    /// rows of the last one.
    SearchRows,
}

impl Kind {
    fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::MenuSheet => ("menu", "keep.menu.hit", "keep.menu.miss"),
            Self::MenuRows => ("menu-rows", "keep.menu-rows.hit", "keep.menu-rows.miss"),
            Self::MenuReactions => (
                "reactions",
                "keep.reactions.hit",
                "keep.reactions.miss",
            ),
            Self::Preferences => ("preferences", "keep.preferences.hit", "keep.preferences.miss"),
            Self::Picker => ("picker", "keep.picker.hit", "keep.picker.miss"),
            Self::SearchRows => (
                "search-rows",
                "keep.search-rows.hit",
                "keep.search-rows.miss",
            ),
        }
    }
}

/// Whether `list` (the value of `PAPER_PLANE_KEEP_OFF`) switches `name` off.
fn is_off(list: &str, name: &str) -> bool {
    list.split(',')
        .map(str::trim)
        .any(|entry| entry == "all" || entry == name)
}

/// Whether widgets of `kind` are kept (the default).
pub(crate) fn enabled(kind: Kind) -> bool {
    static OFF: OnceLock<String> = OnceLock::new();
    let off = OFF.get_or_init(|| std::env::var("PAPER_PLANE_KEEP_OFF").unwrap_or_default());
    !is_off(off, kind.names().0)
}

thread_local! {
    static COUNTS: RefCell<HashMap<Kind, (u64, u64)>> = RefCell::default();
}

/// Counts a use that found the kept widget.
pub(crate) fn hit(kind: Kind) {
    COUNTS.with_borrow_mut(|counts| counts.entry(kind).or_default().0 += 1);
    utils::frame_log::count(kind.names().1, 1);
}

/// Counts a use that had to build.
pub(crate) fn miss(kind: Kind) {
    COUNTS.with_borrow_mut(|counts| counts.entry(kind).or_default().1 += 1);
    utils::frame_log::count(kind.names().2, 1);
}

/// Hits and misses of `kind` so far.
#[cfg(test)]
pub(crate) fn counts(kind: Kind) -> (u64, u64) {
    COUNTS.with_borrow(|counts| counts.get(&kind).copied().unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_list_names_kinds() {
        assert!(!is_off("", "menu"));
        assert!(is_off("menu", "menu"));
        assert!(is_off("preferences, menu", "menu"));
        assert!(is_off("all", "menu"));
        // A name is matched whole: "menu" does not switch "menu-rows" off.
        assert!(!is_off("menu", "menu-rows"));
        assert!(!is_off("menus", "menu"));
    }

    #[test]
    fn uses_are_counted() {
        let before = counts(Kind::Picker);
        hit(Kind::Picker);
        miss(Kind::Picker);
        miss(Kind::Picker);
        let after = counts(Kind::Picker);
        assert_eq!((after.0 - before.0, after.1 - before.1), (1, 2));
    }
}
