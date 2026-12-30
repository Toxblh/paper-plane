//! The decisions behind the chat list's two horizontal swipes, kept free of
//! GTK so they can be tested.
//!
//! * A swipe that starts in the **centre** of the list pages between chat
//!   folders (`FolderPager`).
//! * A swipe that starts in an **edge zone** reveals the actions of the chat
//!   row under the finger (`ChatList` + `Row`): from the left edge rightwards
//!   Read/Unread and Pin, from the right edge leftwards Mute, Delete and
//!   Archive.
//!
//! With no folders to page between, the whole width belongs to the rows.
//! Either swipe starts only on clearly horizontal motion; anything else is
//! left to the list's vertical scrolling.
//!
//! The numbers follow Telegram for Android (`DialogsActivity`,
//! `ViewPagerFixed`): a page is taken once a third of the width is crossed
//! or on a fling; logical pixels stand in for Android's raw ones.

/// Share of the list width at each side where a swipe acts on the row.
pub(crate) const EDGE_ZONE_FRACTION: f64 = 0.20;
/// The edge zone is never narrower than this (a thumb must hit it) ...
pub(crate) const EDGE_ZONE_MIN: f64 = 56.0;
/// ... nor wider than this (a wide desktop sidebar keeps a large centre).
pub(crate) const EDGE_ZONE_MAX: f64 = 96.0;

/// Travel before a drag is judged. The same as libadwaita's swipe tracker
/// (`DRAG_THRESHOLD_DISTANCE`).
pub(crate) const DRAG_SLOP: f64 = 16.0;
/// The pager judges a little earlier than the tracker it gates.
pub(crate) const PAGER_SLOP: f64 = 12.0;
/// Horizontal travel must exceed the vertical one by this factor.
pub(crate) const HORIZONTAL_RATIO: f64 = 1.5;

/// A page is taken when this share of the width has been crossed.
pub(crate) const PAGE_DISTANCE_FRACTION: f64 = 1.0 / 3.0;
/// ... or when the finger leaves faster than this, in px/s. Android uses
/// 3500 raw px/s, which is 1170-1330 dp/s on its common densities.
pub(crate) const PAGE_FLING_VELOCITY: f64 = 1000.0;

/// A row stays open when this share of its actions is uncovered. The
/// finger has travelled `DRAG_SLOP` more than that: the row starts to move
/// only once the drag is judged.
pub(crate) const ROW_OPEN_FRACTION: f64 = 0.3;
/// ... or on a fling this fast, in px/s.
pub(crate) const ROW_FLING_VELOCITY: f64 = 500.0;
/// A swipe across this share of the row runs the outermost action at once
/// (iOS "full swipe"; Android archives at 0.45 of the width).
pub(crate) const ROW_TRIGGER_FRACTION: f64 = 0.6;
/// The trigger point is at least this far past the last action button.
pub(crate) const ROW_TRIGGER_PAST_ACTIONS: f64 = 48.0;

/// Velocity is measured over the last stretch of the drag, in microseconds.
const VELOCITY_WINDOW_US: i64 = 100_000;

/// Physical side of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
}

/// Where a press landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zone {
    Edge(Side),
    Centre,
}

/// Width of one edge zone for a list `width` px wide.
pub(crate) fn edge_zone_width(width: f64) -> f64 {
    (width * EDGE_ZONE_FRACTION)
        .clamp(EDGE_ZONE_MIN, EDGE_ZONE_MAX)
        .min(width / 3.0)
}

/// The zone of a press at `x` in a list `width` px wide.
pub(crate) fn press_zone(x: f64, width: f64) -> Zone {
    let edge = edge_zone_width(width);
    if x < edge {
        Zone::Edge(Side::Left)
    } else if x >= width - edge {
        Zone::Edge(Side::Right)
    } else {
        Zone::Centre
    }
}

/// Whether a horizontal drag that started at `x` pages between folders.
pub(crate) fn pages_folders(x: f64, width: f64, paging: bool) -> bool {
    paging && press_zone(x, width) == Zone::Centre
}

/// Which side's row actions a horizontal drag of `dx` that started at `x`
/// reveals, if any. The content follows the finger, so moving right uncovers
/// the left side. While folders can be paged only an edge zone starts it,
/// and only inwards.
pub(crate) fn row_swipe_side(x: f64, width: f64, paging: bool, dx: f64) -> Option<Side> {
    let side = if dx > 0.0 {
        Side::Left
    } else if dx < 0.0 {
        Side::Right
    } else {
        return None;
    };
    if !paging {
        return Some(side);
    }
    (press_zone(x, width) == Zone::Edge(side)).then_some(side)
}

/// What a drag of (`dx`, `dy`) from the press point is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Intent {
    /// Too short to tell.
    Undecided,
    Horizontal,
    /// Vertical or diagonal: the list scrolls.
    Vertical,
}

pub(crate) fn drag_intent(dx: f64, dy: f64, slop: f64) -> Intent {
    if dx.hypot(dy) < slop {
        Intent::Undecided
    } else if dx.abs() >= dy.abs() * HORIZONTAL_RATIO {
        Intent::Horizontal
    } else {
        Intent::Vertical
    }
}

/// The folder next to `index` among `n`, `step` being -1 or 1. There is no
/// wrap-around: the first and the last folder end the swipe, as on Android.
pub(crate) fn neighbour(index: u32, n: u32, step: i8) -> Option<u32> {
    let target = i64::from(index) + i64::from(step);
    (step != 0 && target >= 0 && target < i64::from(n)).then_some(target as u32)
}

/// Where a released page swipe goes: -1 (previous folder), 0 (stay) or 1
/// (next folder). `offset` is the travel in page widths (positive towards
/// the next folder), `velocity` its speed in px/s with the same sign.
pub(crate) fn settle_page(offset: f64, velocity: f64, width: f64) -> i8 {
    if offset == 0.0 || width <= 0.0 {
        return 0;
    }
    let side: i8 = if offset > 0.0 { 1 } else { -1 };
    let forward = velocity * f64::from(side);
    if forward <= -PAGE_FLING_VELOCITY {
        // Flung back where it came from.
        0
    } else if forward >= PAGE_FLING_VELOCITY || offset.abs() >= PAGE_DISTANCE_FRACTION {
        side
    } else {
        0
    }
}

/// Where a released row swipe goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowSettle {
    Close,
    /// Rest with the action buttons uncovered.
    Open,
    /// Run the outermost action.
    Trigger,
}

/// How far a row must be dragged for [`RowSettle::Trigger`].
pub(crate) fn row_trigger_distance(actions_width: f64, row_width: f64) -> f64 {
    (row_width * ROW_TRIGGER_FRACTION)
        .max(actions_width + ROW_TRIGGER_PAST_ACTIONS)
        .min(row_width)
}

/// `reveal` is how many px of the row are uncovered, `velocity` the speed
/// of uncovering in px/s (negative while closing).
pub(crate) fn settle_row(
    reveal: f64,
    velocity: f64,
    actions_width: f64,
    row_width: f64,
) -> RowSettle {
    if reveal <= 0.0 || velocity <= -ROW_FLING_VELOCITY {
        RowSettle::Close
    } else if reveal >= row_trigger_distance(actions_width, row_width) {
        RowSettle::Trigger
    } else if reveal >= actions_width * ROW_OPEN_FRACTION || velocity >= ROW_FLING_VELOCITY {
        RowSettle::Open
    } else {
        RowSettle::Close
    }
}

/// Speed in px/s at the end of a drag, from (time in µs, position in px)
/// samples in the order they were taken.
pub(crate) fn fling_velocity(samples: &[(i64, f64)]) -> f64 {
    let Some(&(end_time, end)) = samples.last() else {
        return 0.0;
    };
    let Some(&(start_time, start)) = samples
        .iter()
        .find(|(time, _)| end_time - time <= VELOCITY_WINDOW_US)
    else {
        return 0.0;
    };
    if end_time <= start_time {
        return 0.0;
    }
    (end - start) * 1_000_000.0 / (end_time - start_time) as f64
}

/// A (start, length) span `t` of the way from `from` to `to`: the tab
/// indicator between two tabs.
pub(crate) fn lerp_span(from: (f64, f64), to: (f64, f64), t: f64) -> (f64, f64) {
    let t = t.clamp(0.0, 1.0);
    (
        from.0 + (to.0 - from.0) * t,
        from.1 + (to.1 - from.1) * t,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edge_zones_are_a_fifth_within_limits() {
        // PinePhone Pro and OnePlus 6T under Phosh.
        assert_eq!(edge_zone_width(360.0), 72.0);
        assert!((edge_zone_width(432.0) - 86.4).abs() < 1e-9);
        // A narrow desktop sidebar keeps a usable zone, a wide one a large centre.
        assert_eq!(edge_zone_width(260.0), 56.0);
        assert_eq!(edge_zone_width(900.0), 96.0);
        // Never more than a third each, whatever the width.
        assert_eq!(edge_zone_width(120.0), 40.0);
    }

    #[test]
    fn a_press_falls_in_one_of_three_zones() {
        assert_eq!(press_zone(0.0, 360.0), Zone::Edge(Side::Left));
        assert_eq!(press_zone(71.9, 360.0), Zone::Edge(Side::Left));
        assert_eq!(press_zone(72.0, 360.0), Zone::Centre);
        assert_eq!(press_zone(180.0, 360.0), Zone::Centre);
        assert_eq!(press_zone(287.9, 360.0), Zone::Centre);
        assert_eq!(press_zone(288.0, 360.0), Zone::Edge(Side::Right));
        assert_eq!(press_zone(359.0, 360.0), Zone::Edge(Side::Right));
    }

    #[test]
    fn only_the_centre_pages_and_only_with_folders() {
        assert!(pages_folders(180.0, 360.0, true));
        assert!(!pages_folders(30.0, 360.0, true));
        assert!(!pages_folders(340.0, 360.0, true));
        assert!(!pages_folders(180.0, 360.0, false));
    }

    #[test]
    fn edges_swipe_rows_inwards_only() {
        // From the left edge rightwards: the left actions.
        assert_eq!(row_swipe_side(30.0, 360.0, true, 20.0), Some(Side::Left));
        // From the right edge leftwards: the right actions.
        assert_eq!(row_swipe_side(340.0, 360.0, true, -20.0), Some(Side::Right));
        // Outwards from an edge, or from the centre: not a row swipe.
        assert_eq!(row_swipe_side(30.0, 360.0, true, -20.0), None);
        assert_eq!(row_swipe_side(340.0, 360.0, true, 20.0), None);
        assert_eq!(row_swipe_side(180.0, 360.0, true, 20.0), None);
        assert_eq!(row_swipe_side(180.0, 360.0, true, -20.0), None);
        assert_eq!(row_swipe_side(30.0, 360.0, true, 0.0), None);
    }

    #[test]
    fn without_folders_the_whole_row_swipes() {
        assert_eq!(row_swipe_side(180.0, 360.0, false, 20.0), Some(Side::Left));
        assert_eq!(row_swipe_side(180.0, 360.0, false, -20.0), Some(Side::Right));
        assert_eq!(row_swipe_side(30.0, 360.0, false, -20.0), Some(Side::Right));
    }

    #[test]
    fn every_press_has_exactly_one_owner_per_direction() {
        // With folders, no press both pages and swipes a row.
        for x in (0..360).map(f64::from) {
            for dx in [-20.0, 20.0] {
                let row = row_swipe_side(x, 360.0, true, dx).is_some();
                assert!(!(row && pages_folders(x, 360.0, true)), "x={x} dx={dx}");
            }
        }
    }

    #[test]
    fn only_clearly_horizontal_motion_is_a_swipe() {
        assert_eq!(drag_intent(10.0, 2.0, DRAG_SLOP), Intent::Undecided);
        assert_eq!(drag_intent(20.0, 2.0, DRAG_SLOP), Intent::Horizontal);
        assert_eq!(drag_intent(-20.0, 5.0, DRAG_SLOP), Intent::Horizontal);
        // Scrolling, also with some sideways drift.
        assert_eq!(drag_intent(0.0, 20.0, DRAG_SLOP), Intent::Vertical);
        assert_eq!(drag_intent(8.0, -20.0, DRAG_SLOP), Intent::Vertical);
        // A diagonal is not clearly horizontal: the list keeps it.
        assert_eq!(drag_intent(15.0, 15.0, DRAG_SLOP), Intent::Vertical);
        assert_eq!(drag_intent(18.0, 13.0, DRAG_SLOP), Intent::Vertical);
        assert_eq!(drag_intent(18.0, 12.0, DRAG_SLOP), Intent::Horizontal);
        // The pager judges at its shorter slop.
        assert_eq!(drag_intent(3.0, 13.0, PAGER_SLOP), Intent::Vertical);
        assert_eq!(drag_intent(3.0, 13.0, DRAG_SLOP), Intent::Undecided);
    }

    #[test]
    fn folders_do_not_wrap_around() {
        assert_eq!(neighbour(0, 3, 1), Some(1));
        assert_eq!(neighbour(1, 3, 1), Some(2));
        assert_eq!(neighbour(2, 3, 1), None);
        assert_eq!(neighbour(2, 3, -1), Some(1));
        assert_eq!(neighbour(0, 3, -1), None);
        assert_eq!(neighbour(0, 1, 1), None);
        assert_eq!(neighbour(0, 0, 1), None);
        assert_eq!(neighbour(1, 3, 0), None);
    }

    #[test]
    fn a_page_is_taken_at_a_third_or_on_a_fling() {
        // Slow release: the distance decides.
        assert_eq!(settle_page(0.2, 0.0, 360.0), 0);
        assert_eq!(settle_page(0.34, 0.0, 360.0), 1);
        assert_eq!(settle_page(-0.34, 0.0, 360.0), -1);
        assert_eq!(settle_page(-0.2, 0.0, 360.0), 0);
        // A fling takes the page from a short drag.
        assert_eq!(settle_page(0.08, 1200.0, 360.0), 1);
        assert_eq!(settle_page(-0.08, -1200.0, 360.0), -1);
        assert_eq!(settle_page(0.08, 900.0, 360.0), 0);
        // A fling back cancels a long drag.
        assert_eq!(settle_page(0.6, -1200.0, 360.0), 0);
        assert_eq!(settle_page(-0.6, 1200.0, 360.0), 0);
        // A slow drift back does not.
        assert_eq!(settle_page(0.6, -300.0, 360.0), 1);
        // Nothing moved.
        assert_eq!(settle_page(0.0, 5000.0, 360.0), 0);
    }

    #[test]
    fn a_row_closes_opens_or_triggers() {
        // 344 px row, three 64 px buttons.
        let (actions, row) = (192.0, 344.0);
        assert_eq!(row_trigger_distance(actions, row), 240.0);
        assert_eq!(settle_row(40.0, 0.0, actions, row), RowSettle::Close);
        assert_eq!(settle_row(60.0, 0.0, actions, row), RowSettle::Open);
        assert_eq!(settle_row(200.0, 0.0, actions, row), RowSettle::Open);
        assert_eq!(settle_row(250.0, 0.0, actions, row), RowSettle::Trigger);
        // A short flick opens, a flick back closes whatever the distance.
        assert_eq!(settle_row(30.0, 700.0, actions, row), RowSettle::Open);
        assert_eq!(settle_row(250.0, -700.0, actions, row), RowSettle::Close);
        assert_eq!(settle_row(0.0, 700.0, actions, row), RowSettle::Close);
        // Two buttons: the share of the row decides the trigger point.
        assert!((row_trigger_distance(128.0, row) - 206.4).abs() < 1e-9);
    }

    #[test]
    fn velocity_comes_from_the_last_tenth_of_a_second() {
        assert_eq!(fling_velocity(&[]), 0.0);
        assert_eq!(fling_velocity(&[(0, 5.0)]), 0.0);
        // 100 px in 50 ms.
        assert_eq!(fling_velocity(&[(0, 0.0), (50_000, 100.0)]), 2000.0);
        // A pause before the release: the earlier dash does not count.
        let samples = [(0, 0.0), (20_000, 200.0), (400_000, 200.0), (450_000, 201.0)];
        assert_eq!(fling_velocity(&samples), 20.0);
        // Moving back is negative.
        assert_eq!(fling_velocity(&[(0, 100.0), (100_000, 50.0)]), -500.0);
    }

    #[test]
    fn the_indicator_travels_between_tabs() {
        let (from, to) = ((10.0, 50.0), (80.0, 70.0));
        assert_eq!(lerp_span(from, to, 0.0), from);
        assert_eq!(lerp_span(from, to, 1.0), to);
        assert_eq!(lerp_span(from, to, 0.5), (45.0, 60.0));
        assert_eq!(lerp_span(from, to, 2.0), to);
    }
}
