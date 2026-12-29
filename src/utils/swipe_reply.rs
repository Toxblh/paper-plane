//! The math of the touch "swipe left to reply" gesture on a message row.
//!
//! The numbers are those of the Android client (`ChatActivity`, the
//! `slidingView` tracking in the chat list's touch handling): the row starts
//! to follow the finger after 0.4 cm of mostly horizontal leftward travel,
//! slides at most 80 dp, and replies when released at 50 dp or more. The
//! reply icon grows in between 20 dp and 50 dp. A dp is a logical pixel here.

/// Leftward travel before the row starts to follow the finger (0.4 cm at
/// 160 dpi).
pub(crate) const START_DISTANCE: f64 = 25.0;
/// The farthest the row slides.
pub(crate) const MAX_OFFSET: f64 = 80.0;
/// Releasing at or beyond this slide replies.
pub(crate) const TRIGGER_OFFSET: f64 = 50.0;
/// The reply icon starts to appear at this slide and is complete at
/// [`TRIGGER_OFFSET`].
const ICON_START_OFFSET: f64 = 20.0;
/// Vertical travel that means the touch is a scroll, not a swipe.
const VERTICAL_SLOP: f64 = 12.0;

/// What a touch that has moved `(dx, dy)` from where it went down is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    /// Not far enough to tell.
    Undecided,
    /// A reply swipe: the row follows the finger from here.
    Swipe,
    /// A scroll (or a rightward drag): never a reply swipe for this touch.
    NotSwipe,
}

/// Classifies a touch before the row follows it: a swipe needs
/// [`START_DISTANCE`] to the left with the horizontal travel more than three
/// times the vertical one.
pub(crate) fn decide(dx: f64, dy: f64) -> Decision {
    let dy = dy.abs();
    if dx <= -START_DISTANCE && -dx / 3.0 > dy {
        Decision::Swipe
    } else if dy > VERTICAL_SLOP || dx > VERTICAL_SLOP {
        Decision::NotSwipe
    } else {
        Decision::Undecided
    }
}

/// The slide of the row (zero or negative) for a finger `dx` away from where
/// the swipe was recognised.
pub(crate) fn offset(dx: f64) -> f64 {
    dx.clamp(-MAX_OFFSET, 0.0)
}

/// Whether releasing at `offset` replies.
pub(crate) fn triggers(offset: f64) -> bool {
    -offset >= TRIGGER_OFFSET
}

/// How much of the reply icon is revealed at `offset`, `0.0..=1.0`.
pub(crate) fn icon_progress(offset: f64) -> f64 {
    ((-offset - ICON_START_OFFSET) / (TRIGGER_OFFSET - ICON_START_OFFSET)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_leftward_horizontal_drag_is_a_swipe() {
        assert_eq!(decide(-START_DISTANCE, 0.0), Decision::Swipe);
        assert_eq!(decide(-40.0, 10.0), Decision::Swipe);
        assert_eq!(decide(-40.0, -10.0), Decision::Swipe);
    }

    #[test]
    fn short_or_ambiguous_travel_is_undecided() {
        assert_eq!(decide(0.0, 0.0), Decision::Undecided);
        assert_eq!(decide(-START_DISTANCE + 1.0, 0.0), Decision::Undecided);
        // Far enough but too diagonal, and not yet a scroll.
        assert_eq!(decide(-30.0, 11.0), Decision::Undecided);
    }

    #[test]
    fn vertical_or_rightward_travel_is_not_a_swipe() {
        assert_eq!(decide(0.0, 30.0), Decision::NotSwipe);
        assert_eq!(decide(-30.0, -20.0), Decision::NotSwipe);
        assert_eq!(decide(30.0, 0.0), Decision::NotSwipe);
    }

    #[test]
    fn offset_is_clamped_to_the_left() {
        assert_eq!(offset(10.0), 0.0);
        assert_eq!(offset(-30.0), -30.0);
        assert_eq!(offset(-500.0), -MAX_OFFSET);
    }

    #[test]
    fn release_replies_from_the_trigger_offset() {
        assert!(!triggers(0.0));
        assert!(!triggers(-TRIGGER_OFFSET + 0.5));
        assert!(triggers(-TRIGGER_OFFSET));
        assert!(triggers(-MAX_OFFSET));
    }

    #[test]
    fn icon_grows_between_its_start_and_the_trigger() {
        assert_eq!(icon_progress(0.0), 0.0);
        assert_eq!(icon_progress(-20.0), 0.0);
        assert_eq!(icon_progress(-35.0), 0.5);
        assert_eq!(icon_progress(-50.0), 1.0);
        assert_eq!(icon_progress(-80.0), 1.0);
    }
}
