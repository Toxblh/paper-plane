//! Pure maths of the media viewer: zoom and pan clamping, zooming about a
//! point, fitting a (rotated) image into the viewport, and the ordered
//! gallery of neighbouring media messages.

/// Zoom is relative to the fitted size: `1.0` shows the whole image.
pub(crate) const MIN_ZOOM: f64 = 1.0;
pub(crate) const MAX_ZOOM: f64 = 8.0;
/// The zoom a double click toggles to.
pub(crate) const DOUBLE_CLICK_ZOOM: f64 = 2.5;
/// One step of the zoom buttons and keys.
pub(crate) const ZOOM_STEP: f64 = 1.25;

pub(crate) fn clamp_zoom(zoom: f64) -> f64 {
    if zoom.is_finite() {
        zoom.clamp(MIN_ZOOM, MAX_ZOOM)
    } else {
        MIN_ZOOM
    }
}

/// The zoom after a scroll of `delta` (positive scrolls down, zooming out).
pub(crate) fn scroll_zoom(zoom: f64, delta: f64) -> f64 {
    clamp_zoom(zoom * 1.1f64.powf(-delta))
}

/// The size of an image of `image` pixels, rotated by `quarter_turns` × 90°,
/// fitted into `viewport` without upscaling. Returns the on-screen size of
/// the rotated image.
pub(crate) fn fit_size(image: (f64, f64), viewport: (f64, f64), quarter_turns: u8) -> (f64, f64) {
    let (width, height) = if quarter_turns % 2 == 1 {
        (image.1, image.0)
    } else {
        image
    };
    if width <= 0.0 || height <= 0.0 || viewport.0 <= 0.0 || viewport.1 <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = (viewport.0 / width).min(viewport.1 / height).min(1.0);
    (width * scale, height * scale)
}

/// Clamps the pan offset (image centre relative to the viewport centre) so a
/// zoomed image never leaves an empty band; an axis on which the image is
/// smaller than the viewport stays centred.
pub(crate) fn clamp_pan(pan: (f64, f64), content: (f64, f64), viewport: (f64, f64)) -> (f64, f64) {
    let axis = |offset: f64, content: f64, viewport: f64| {
        let slack = (content - viewport) / 2.0;
        if slack <= 0.0 {
            0.0
        } else {
            offset.clamp(-slack, slack)
        }
    };
    (
        axis(pan.0, content.0, viewport.0),
        axis(pan.1, content.1, viewport.1),
    )
}

/// The pan that keeps the image point under `anchor` (relative to the
/// viewport centre) fixed while the zoom changes from `old_zoom` to
/// `new_zoom`.
pub(crate) fn zoom_about(
    pan: (f64, f64),
    anchor: (f64, f64),
    old_zoom: f64,
    new_zoom: f64,
) -> (f64, f64) {
    if old_zoom <= 0.0 {
        return pan;
    }
    let ratio = new_zoom / old_zoom;
    (
        anchor.0 - (anchor.0 - pan.0) * ratio,
        anchor.1 - (anchor.1 - pan.1) * ratio,
    )
}

/// What a finished drag on an unzoomed image means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Swipe {
    /// Dragged right: show the previous (older) item.
    Previous,
    /// Dragged left: show the next (newer) item.
    Next,
    /// Dragged down: close the viewer.
    Dismiss,
}

/// Classifies a drag of `(dx, dy)` pixels; short or diagonal drags are not a
/// swipe.
pub(crate) fn classify_swipe(dx: f64, dy: f64) -> Option<Swipe> {
    const HORIZONTAL: f64 = 80.0;
    const VERTICAL: f64 = 120.0;
    if dx.abs() >= HORIZONTAL && dx.abs() > dy.abs() * 1.5 {
        Some(if dx > 0.0 {
            Swipe::Previous
        } else {
            Swipe::Next
        })
    } else if dy >= VERTICAL && dy > dx.abs() * 1.5 {
        Some(Swipe::Dismiss)
    } else {
        None
    }
}

/// Message ids of the chat's photos and videos around the one being viewed,
/// ascending (oldest first), so "previous" is the older neighbour.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Gallery {
    ids: Vec<i64>,
    /// No older / newer items are left to load.
    pub(crate) reached_start: bool,
    pub(crate) reached_end: bool,
}

impl Gallery {
    pub(crate) fn new(current: i64) -> Self {
        Self {
            ids: vec![current],
            ..Default::default()
        }
    }

    /// Merges a page of ids (any order). Returns how many were older and how
    /// many were newer than everything known before.
    pub(crate) fn merge(&mut self, ids: impl IntoIterator<Item = i64>) -> (usize, usize) {
        let (first, last) = (self.first(), self.last());
        let (mut older, mut newer) = (0, 0);
        for id in ids {
            if let Err(position) = self.ids.binary_search(&id) {
                self.ids.insert(position, id);
                if first.is_none_or(|first| id < first) {
                    older += 1;
                } else if last.is_none_or(|last| id > last) {
                    newer += 1;
                }
            }
        }
        (older, newer)
    }

    pub(crate) fn first(&self) -> Option<i64> {
        self.ids.first().copied()
    }

    pub(crate) fn last(&self) -> Option<i64> {
        self.ids.last().copied()
    }

    pub(crate) fn previous(&self, current: i64) -> Option<i64> {
        match self.ids.binary_search(&current) {
            Ok(position) | Err(position) => position.checked_sub(1).map(|i| self.ids[i]),
        }
    }

    pub(crate) fn next(&self, current: i64) -> Option<i64> {
        let position = match self.ids.binary_search(&current) {
            Ok(position) => position + 1,
            Err(position) => position,
        };
        self.ids.get(position).copied()
    }

    /// How many items lie before / after `current`.
    pub(crate) fn distance_to_edges(&self, current: i64) -> (usize, usize) {
        match self.ids.binary_search(&current) {
            Ok(position) => (position, self.ids.len() - position - 1),
            Err(position) => (position, self.ids.len() - position),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_is_clamped() {
        assert_eq!(clamp_zoom(0.2), MIN_ZOOM);
        assert_eq!(clamp_zoom(100.0), MAX_ZOOM);
        assert_eq!(clamp_zoom(f64::NAN), MIN_ZOOM);
        assert_eq!(clamp_zoom(3.0), 3.0);
        assert!(scroll_zoom(1.0, -1.0) > 1.0);
        assert_eq!(scroll_zoom(1.0, 1.0), MIN_ZOOM);
        assert_eq!(scroll_zoom(MAX_ZOOM, -5.0), MAX_ZOOM);
    }

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        assert_eq!(
            fit_size((2000.0, 1000.0), (1000.0, 800.0), 0),
            (1000.0, 500.0)
        );
        assert_eq!(
            fit_size((2000.0, 1000.0), (1000.0, 800.0), 1),
            (400.0, 800.0)
        );
        assert_eq!(
            fit_size((2000.0, 1000.0), (1000.0, 800.0), 2),
            (1000.0, 500.0)
        );
        assert_eq!(fit_size((100.0, 50.0), (1000.0, 800.0), 0), (100.0, 50.0));
        assert_eq!(fit_size((0.0, 50.0), (1000.0, 800.0), 0), (0.0, 0.0));
    }

    #[test]
    fn pan_is_clamped_to_the_overflow() {
        let viewport = (1000.0, 800.0);
        // Fits entirely: always centred.
        assert_eq!(
            clamp_pan((50.0, -30.0), (800.0, 600.0), viewport),
            (0.0, 0.0)
        );
        // Wider than the viewport by 400: ±200 horizontally, centred vertically.
        assert_eq!(
            clamp_pan((500.0, 40.0), (1400.0, 700.0), viewport),
            (200.0, 0.0)
        );
        assert_eq!(
            clamp_pan((-500.0, 40.0), (1400.0, 1000.0), viewport),
            (-200.0, 40.0)
        );
    }

    #[test]
    fn zooming_keeps_the_anchor_fixed() {
        // The image point under the anchor: (anchor - pan) / zoom.
        let (pan, anchor) = ((10.0, -20.0), (120.0, 60.0));
        let point = ((anchor.0 - pan.0) / 1.5, (anchor.1 - pan.1) / 1.5);
        let new_pan = zoom_about(pan, anchor, 1.5, 3.0);
        let new_point = ((anchor.0 - new_pan.0) / 3.0, (anchor.1 - new_pan.1) / 3.0);
        assert!((point.0 - new_point.0).abs() < 1e-9);
        assert!((point.1 - new_point.1).abs() < 1e-9);
        // Zooming about the centre of a centred image keeps it centred.
        assert_eq!(zoom_about((0.0, 0.0), (0.0, 0.0), 1.0, 4.0), (0.0, 0.0));
    }

    #[test]
    fn swipes_are_classified() {
        assert_eq!(classify_swipe(150.0, 10.0), Some(Swipe::Previous));
        assert_eq!(classify_swipe(-150.0, -20.0), Some(Swipe::Next));
        assert_eq!(classify_swipe(10.0, 200.0), Some(Swipe::Dismiss));
        assert_eq!(classify_swipe(10.0, -200.0), None);
        assert_eq!(classify_swipe(40.0, 5.0), None);
        assert_eq!(classify_swipe(100.0, 100.0), None);
    }

    #[test]
    fn gallery_orders_and_navigates() {
        let mut gallery = Gallery::new(50);
        assert_eq!(gallery.previous(50), None);
        assert_eq!(gallery.next(50), None);

        assert_eq!(gallery.merge([70, 30, 50, 60, 40]), (2, 2));
        assert_eq!(gallery.previous(50), Some(40));
        assert_eq!(gallery.next(50), Some(60));
        assert_eq!(gallery.next(70), None);
        assert_eq!(gallery.previous(30), None);
        assert_eq!(gallery.distance_to_edges(40), (1, 3));

        // A repeated page adds nothing in either direction.
        assert_eq!(gallery.merge([30, 40]), (0, 0));
        // An id that vanished from the list still finds its neighbours.
        assert_eq!(gallery.previous(55), Some(50));
        assert_eq!(gallery.next(55), Some(60));
        assert_eq!((gallery.first(), gallery.last()), (Some(30), Some(70)));
    }
}
