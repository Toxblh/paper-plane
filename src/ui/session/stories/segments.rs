//! The segmented progress bar at the top of the story viewer: one segment
//! per story of the chat, the current one filling up.

use std::cell::Cell;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::playback::segment_fill;

/// The x position and width of every segment in a bar `width` wide. The gap
/// shrinks before the segments vanish when there are very many stories.
pub(crate) fn segment_layout(count: usize, width: f32) -> Vec<(f32, f32)> {
    if count == 0 || width <= 0.0 {
        return Vec::new();
    }
    let count_f = count as f32;
    let gap = if count == 1 {
        0.0
    } else {
        // At most 4 px, at most a third of the bar in total.
        4.0f32.min(width / 3.0 / (count_f - 1.0))
    };
    let segment = (width - gap * (count_f - 1.0)) / count_f;
    (0..count)
        .map(|index| (index as f32 * (segment + gap), segment))
        .collect()
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct SegmentBar {
        pub(super) count: Cell<usize>,
        pub(super) current: Cell<usize>,
        pub(super) fraction: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SegmentBar {
        const NAME: &'static str = "PaplStorySegmentBar";
        type Type = super::SegmentBar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storysegments");
            klass.set_accessible_role(gtk::AccessibleRole::ProgressBar);
        }
    }

    impl ObjectImpl for SegmentBar {}

    impl WidgetImpl for SegmentBar {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (24, 120, -1, -1),
                _ => (super::SegmentBar::HEIGHT, super::SegmentBar::HEIGHT, -1, -1),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            let radius = graphene::Size::new(height / 2.0, height / 2.0);
            let track = gdk::RGBA::new(1.0, 1.0, 1.0, 0.35);
            let fill = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);

            let current = self.current.get();
            let fraction = self.fraction.get();
            for (index, (x, segment)) in segment_layout(self.count.get(), width)
                .into_iter()
                .enumerate()
            {
                let rect = graphene::Rect::new(x, 0.0, segment, height);
                let rounded = gsk::RoundedRect::new(rect, radius, radius, radius, radius);
                snapshot.push_rounded_clip(&rounded);
                snapshot.append_color(&track, &rect);
                let filled = segment_fill(index, current, fraction) as f32;
                if filled > 0.0 {
                    snapshot.append_color(
                        &fill,
                        &graphene::Rect::new(x, 0.0, segment * filled, height),
                    );
                }
                snapshot.pop();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct SegmentBar(ObjectSubclass<imp::SegmentBar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SegmentBar {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SegmentBar {
    const HEIGHT: i32 = 3;

    /// `count` stories, story `current` is `fraction` (0..=1) done.
    pub(crate) fn set_state(&self, count: usize, current: usize, fraction: f64) {
        let imp = self.imp();
        let changed = imp.count.replace(count) != count
            || imp.current.replace(current) != current
            || imp.fraction.replace(fraction) != fraction;
        if changed {
            self.queue_draw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_fill_the_width() {
        let layout = segment_layout(4, 412.0);
        assert_eq!(layout.len(), 4);
        // 3 gaps of 4 px, 4 segments of 100 px.
        assert_eq!(layout[0], (0.0, 100.0));
        assert_eq!(layout[1], (104.0, 100.0));
        let (x, width) = layout[3];
        assert!((x + width - 412.0).abs() < 1e-3);
    }

    #[test]
    fn single_segment_has_no_gap() {
        assert_eq!(segment_layout(1, 300.0), [(0.0, 300.0)]);
        assert!(segment_layout(0, 300.0).is_empty());
        assert!(segment_layout(3, 0.0).is_empty());
    }

    #[test]
    fn many_segments_keep_two_thirds_of_the_bar() {
        let layout = segment_layout(100, 300.0);
        let drawn: f32 = layout.iter().map(|(_, width)| width).sum();
        assert!((drawn - 200.0).abs() < 1e-2);
        assert!(layout.iter().all(|(_, width)| *width > 0.0));
        let (x, width) = layout[99];
        assert!((x + width - 300.0).abs() < 1e-2);
    }
}
