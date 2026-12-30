//! Layout arithmetic of the session view on small screens: when the two-pane
//! layout has to collapse, when the content picker can stay docked, and when
//! the window gets the roomier touch styling.
//!
//! Everything here is in logical pixels. The split view breakpoints used to be
//! in `sp`, which follows the text scaling factor: at a factor of 0.75 the
//! 560sp threshold was 420 px, so a 432 px phone got the two-pane layout,
//! clipped.

/// The narrowest the chat page lays out without clipping (the composer row and
/// the chat header set it; measured at 360), plus room for the pane divider.
pub(crate) const CONTENT_MIN_WIDTH: i32 = 380;

/// The split view collapses to one pane at or below this window width: the
/// sidebar is pinned to its saved width, so two panes need that plus the
/// narrowest chat page.
pub(crate) fn collapse_threshold(sidebar_width: i32) -> i32 {
    sidebar_width + CONTENT_MIN_WIDTH
}

/// The content picker overlays the chat instead of sitting beside it at or
/// below this window width.
pub(crate) fn picker_overlay_threshold(sidebar_width: i32, picker_width: i32) -> i32 {
    collapse_threshold(sidebar_width) + picker_width
}

/// Whether controls get finger-sized targets (the `narrow` style class on the
/// window): on the one-pane layout, and on a device whose only pointing device
/// is a touchscreen (a phone turned sideways, a tablet). A laptop with both a
/// touchscreen and a pointer keeps the desktop density.
pub(crate) fn wants_touch_density(collapsed: bool, has_touch: bool, has_pointer: bool) -> bool {
    collapsed || (has_touch && !has_pointer)
}

/// The height of the emoji and sticker panel under the chat on the one-pane
/// layout, for a chat page `height` tall whose chat part (header, composer,
/// the least of the history) needs `chat_min`.
///
/// It is a share of the page, as the on-screen keyboard it stands in for. A
/// page too short to leave a readable piece of history beside it (the
/// keyboard is up for the panel's search field: about 400 px) gives the
/// history's room to the panel instead of keeping a strip of each.
pub(crate) fn picker_panel_height(height: i32, chat_min: i32) -> i32 {
    const SHARE: f64 = 0.45;
    const MIN: i32 = 260;
    const MAX: i32 = 440;
    /// Less history than this (about two short messages) is not worth it.
    const HISTORY_MIN: i32 = 96;

    let room = (height - chat_min).max(0);
    let wanted = ((f64::from(height) * SHARE) as i32).clamp(MIN, MAX);
    if room - wanted < HISTORY_MIN {
        room
    } else {
        wanted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_sidebar_collapses_past_the_old_breakpoint() {
        // 300 px sidebar: the two-pane minimum measured in the mobile audit
        // was 660 px, and every width up to it must be one pane.
        assert!(collapse_threshold(300) >= 660);
        // A PinePhone Pro at scale 1.25 (576 px) and a OnePlus 6T at 1.75
        // (617 px) were clipped two-pane layouts before.
        for width in [360, 432, 576, 617, 659] {
            assert!(width <= collapse_threshold(300), "{width} px must collapse");
        }
    }

    #[test]
    fn threshold_follows_the_saved_sidebar_width() {
        assert_eq!(collapse_threshold(240), 240 + CONTENT_MIN_WIDTH);
        assert_eq!(collapse_threshold(500), 500 + CONTENT_MIN_WIDTH);
        assert!(collapse_threshold(500) > collapse_threshold(240));
    }

    #[test]
    fn picker_docks_only_when_three_panes_fit() {
        let threshold = picker_overlay_threshold(300, 360);
        assert_eq!(threshold, 300 + 360 + CONTENT_MIN_WIDTH);
        assert!(threshold > collapse_threshold(300));
    }

    #[test]
    fn touch_density() {
        assert!(wants_touch_density(true, false, true));
        assert!(wants_touch_density(false, true, false));
        assert!(!wants_touch_density(false, true, true));
        assert!(!wants_touch_density(false, false, true));
    }

    #[test]
    fn picker_panel_is_a_share_of_a_phone_screen() {
        // PinePhone Pro and OnePlus 6T under Phosh; the chat part needs
        // about 110 px (header and composer).
        assert_eq!(picker_panel_height(673, 110), 302);
        assert_eq!(picker_panel_height(889, 110), 400);
        // A tall window does not give it more than a keyboard would take.
        assert_eq!(picker_panel_height(1400, 110), 440);
    }

    #[test]
    fn picker_panel_takes_the_history_room_under_the_keyboard() {
        // 360x400: the on-screen keyboard is up for the panel's search field.
        assert_eq!(picker_panel_height(400, 110), 290);
        // Never more than the page has.
        assert_eq!(picker_panel_height(200, 110), 90);
        assert_eq!(picker_panel_height(100, 110), 0);
    }
}
