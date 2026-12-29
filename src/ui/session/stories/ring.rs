//! The avatar with the story ring: a gradient ring while something is
//! unread, a dimmed one once everything was seen. With several stories the
//! ring is split into one arc per story.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::f64::consts::PI;

use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::ui;

/// More arcs than this are unreadable at avatar size; the ring then shows
/// this many (the reference caps the segments as well).
pub(crate) const MAX_RING_SEGMENTS: u32 = 20;

/// The arcs of a ring with `count` stories: `(start, end)` angles in
/// radians, clockwise from the top, separated by `gap` radians. One story
/// (or none) gives a single closed ring.
pub(crate) fn ring_arcs(count: u32, gap: f64) -> Vec<(f64, f64)> {
    let count = count.clamp(1, MAX_RING_SEGMENTS);
    if count == 1 {
        return vec![(-PI / 2.0, 3.0 * PI / 2.0)];
    }
    let slice = 2.0 * PI / f64::from(count);
    (0..count)
        .map(|index| {
            let start = -PI / 2.0 + slice * f64::from(index) + gap / 2.0;
            (start, start + slice - gap)
        })
        .collect()
}

/// How many of the `shown` arcs are drawn as read, given `read` of `total`
/// stories were seen. When the ring is capped, the read share is scaled, but
/// an unread story always keeps at least one bright arc.
pub(crate) fn read_arcs(total: u32, read: u32, shown: u32) -> u32 {
    if total == 0 || shown == 0 {
        return 0;
    }
    let read = read.min(total);
    if total <= shown {
        return read;
    }
    let scaled = (u64::from(read) * u64::from(shown) / u64::from(total)) as u32;
    if read < total {
        scaled.min(shown - 1)
    } else {
        shown
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct StoryRing {
        pub(super) avatar: ui::Avatar,
        pub(super) total: Cell<u32>,
        pub(super) read: Cell<u32>,
        pub(super) close_friends: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StoryRing {
        const NAME: &'static str = "PaplStoryRing";
        type Type = super::StoryRing;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storyring");
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }

    impl ObjectImpl for StoryRing {
        fn constructed(&self) {
            self.parent_constructed();
            let margin = super::StoryRing::RING_SPACE;
            self.avatar.set_margin_top(margin);
            self.avatar.set_margin_bottom(margin);
            self.avatar.set_margin_start(margin);
            self.avatar.set_margin_end(margin);
            self.avatar.set_parent(&*self.obj());
        }

        fn dispose(&self) {
            self.avatar.unparent();
        }
    }

    impl WidgetImpl for StoryRing {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            self.parent_snapshot(snapshot);

            let total = self.total.get();
            if total == 0 {
                return;
            }
            snapshot_ring(
                snapshot,
                f64::from(widget.width()),
                f64::from(widget.height()),
                f64::from(super::StoryRing::RING_WIDTH),
                total,
                self.read.get(),
                self.close_friends.get(),
                &widget.color(),
            );
        }
    }
}

/// What a rasterised ring looks like; rings that share it share one texture.
/// Most rings in a list do (same size, one unread story), so a row scrolling
/// in costs a lookup instead of a Cairo drawing and a texture upload.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RingKey {
    /// Device pixels.
    width: i32,
    height: i32,
    /// The line width in 1/16 of a device pixel.
    line: i32,
    /// The raster scale in 1/1000.
    scale: i32,
    shown: u32,
    read: u32,
    close_friends: bool,
    /// The colour of the read arcs; zero while there are none, so that rings
    /// without them are shared across text colours.
    color: [u8; 4],
}

impl RingKey {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        width: f64,
        height: f64,
        line: f64,
        scale: f64,
        total: u32,
        read: u32,
        close_friends: bool,
        color: [f32; 4],
    ) -> Self {
        let shown = total.min(MAX_RING_SEGMENTS);
        let read = read_arcs(total, read, shown);
        let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        Self {
            width: (width * scale).ceil() as i32,
            height: (height * scale).ceil() as i32,
            line: (line * scale * 16.0).round() as i32,
            scale: (scale * 1000.0).round() as i32,
            shown,
            read,
            close_friends,
            color: if read > 0 { color.map(channel) } else { [0; 4] },
        }
    }
}

/// Rings kept at most; a list shows a handful of distinct ones.
const RING_CACHE_LIMIT: usize = 64;

thread_local! {
    static RING_CACHE: RefCell<HashMap<RingKey, gdk::Texture>> = RefCell::default();
}

/// The scale rings are rasterised at: the highest of the connected monitors,
/// so a ring is sharp wherever the window is.
fn raster_scale() -> f64 {
    let Some(display) = gdk::Display::default() else {
        return 1.0;
    };
    let monitors = display.monitors();
    (0..monitors.n_items())
        .filter_map(|index| monitors.item(index).and_downcast::<gdk::Monitor>())
        .map(|monitor| monitor.scale())
        .fold(1.0, f64::max)
        .min(4.0)
}

/// Draws the ring with Cairo into a texture of `key`'s size.
fn rasterize_ring(key: &RingKey, color: &gdk::RGBA) -> Option<gdk::Texture> {
    use gtk::cairo;

    if key.width <= 0 || key.height <= 0 {
        return None;
    }
    let (width, height) = (f64::from(key.width), f64::from(key.height));
    let line = f64::from(key.line) / 16.0;
    let radius = (width.min(height) - line) / 2.0;
    if radius <= 0.0 {
        return None;
    }
    let (cx, cy) = (width / 2.0, height / 2.0);
    // A gap in arc length of about 3 logical px.
    let scale = f64::from(key.scale) / 1000.0;
    let arcs = ring_arcs(key.shown, (3.0 * scale + line) / radius);

    let mut surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, key.width, key.height).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.set_line_width(line);
        cr.set_line_cap(cairo::LineCap::Round);

        let gradient = cairo::LinearGradient::new(0.0, height, width, 0.0);
        if key.close_friends {
            gradient.add_color_stop_rgb(0.0, 0.494, 0.827, 0.129);
            gradient.add_color_stop_rgb(1.0, 0.788, 0.922, 0.220);
        } else {
            gradient.add_color_stop_rgb(0.0, 0.224, 0.875, 0.235);
            gradient.add_color_stop_rgb(1.0, 0.302, 0.733, 1.0);
        }

        for (index, (start, end)) in arcs.iter().enumerate() {
            if (index as u32) < key.read {
                cr.set_source_rgba(
                    f64::from(color.red()),
                    f64::from(color.green()),
                    f64::from(color.blue()),
                    0.25,
                );
            } else if cr.set_source(&gradient).is_err() {
                continue;
            }
            cr.new_path();
            cr.arc(cx, cy, radius, *start, *end);
            let _ = cr.stroke();
        }
    }
    surface.flush();

    let stride = surface.stride() as usize;
    let data = surface.data().ok()?;
    let bytes = glib::Bytes::from(&*data);
    // Cairo's ARGB32 is premultiplied and native-endian.
    let format = if cfg!(target_endian = "little") {
        gdk::MemoryFormat::B8g8r8a8Premultiplied
    } else {
        gdk::MemoryFormat::A8r8g8b8Premultiplied
    };
    Some(gdk::MemoryTexture::new(key.width, key.height, format, &bytes, stride).upcast())
}

/// Draws the story ring into a `width` × `height` area: one arc per story
/// (capped), the first `read` of `total` dimmed in `color`, the rest in the
/// story gradient (green for close friends). The ring is a cached texture.
#[allow(clippy::too_many_arguments)]
pub(crate) fn snapshot_ring(
    snapshot: &gtk::Snapshot,
    width: f64,
    height: f64,
    line: f64,
    total: u32,
    read: u32,
    close_friends: bool,
    color: &gtk::gdk::RGBA,
) {
    if total == 0 || width <= 0.0 || height <= 0.0 {
        return;
    }
    if (width.min(height) - line) / 2.0 <= 0.0 {
        return;
    }

    let scale = raster_scale();
    let key = RingKey::new(
        width,
        height,
        line,
        scale,
        total,
        read,
        close_friends,
        [color.red(), color.green(), color.blue(), color.alpha()],
    );

    let texture = RING_CACHE.with(|cache| {
        if let Some(texture) = cache.borrow().get(&key) {
            return Some(texture.clone());
        }
        let texture = rasterize_ring(&key, color)?;
        let mut cache = cache.borrow_mut();
        if cache.len() >= RING_CACHE_LIMIT {
            cache.clear();
        }
        cache.insert(key, texture.clone());
        Some(texture)
    });

    if let Some(texture) = texture {
        // The texture is the area rounded up to whole device pixels.
        snapshot.append_texture(
            &texture,
            &graphene::Rect::new(
                0.0,
                0.0,
                (f64::from(key.width) / scale) as f32,
                (f64::from(key.height) / scale) as f32,
            ),
        );
    }
}

glib::wrapper! {
    pub(crate) struct StoryRing(ObjectSubclass<imp::StoryRing>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for StoryRing {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl StoryRing {
    const RING_WIDTH: i32 = 2;
    /// Ring width plus the gap between the ring and the avatar.
    const RING_SPACE: i32 = 5;

    pub(crate) fn new(avatar_size: i32) -> Self {
        let obj = Self::default();
        obj.imp().avatar.set_size(avatar_size);
        obj
    }

    /// The chat or user whose avatar is shown.
    pub(crate) fn set_item(&self, item: Option<glib::Object>) {
        self.imp().avatar.set_item(item);
    }

    /// `total` stories of which the first `read` were seen; `total` 0 hides
    /// the ring.
    pub(crate) fn set_stories(&self, total: u32, read: u32, close_friends: bool) {
        let imp = self.imp();
        imp.total.set(total);
        imp.read.set(read.min(total));
        imp.close_friends.set(close_friends);
        self.queue_draw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_story_is_a_closed_ring() {
        let arcs = ring_arcs(1, 0.2);
        assert_eq!(arcs.len(), 1);
        assert!((arcs[0].1 - arcs[0].0 - 2.0 * PI).abs() < 1e-9);
        assert_eq!(ring_arcs(0, 0.2).len(), 1);
    }

    #[test]
    fn arcs_cover_the_ring_with_gaps() {
        let gap = 0.1;
        let arcs = ring_arcs(4, gap);
        assert_eq!(arcs.len(), 4);
        // Starts at the top (plus half a gap) and goes clockwise.
        assert!((arcs[0].0 - (-PI / 2.0 + gap / 2.0)).abs() < 1e-9);
        for pair in arcs.windows(2) {
            assert!((pair[1].0 - pair[0].1 - gap).abs() < 1e-9);
        }
        let drawn: f64 = arcs.iter().map(|(start, end)| end - start).sum();
        assert!((drawn + 4.0 * gap - 2.0 * PI).abs() < 1e-9);
    }

    #[test]
    fn segments_are_capped() {
        assert_eq!(ring_arcs(500, 0.01).len(), MAX_RING_SEGMENTS as usize);
    }

    #[test]
    fn equal_looking_rings_share_a_key() {
        let key = |total, read, color: [f32; 4]| {
            RingKey::new(52.0, 52.0, 2.0, 2.0, total, read, false, color)
        };
        let black = [0.0, 0.0, 0.0, 1.0];
        let white = [1.0, 1.0, 1.0, 1.0];
        // Without read arcs the text colour does not show.
        assert_eq!(key(1, 0, black), key(1, 0, white));
        assert_ne!(key(2, 1, black), key(2, 1, white));
        // Capped rings look the same from 20 stories on.
        assert_eq!(key(20, 0, black), key(500, 0, black));
        assert_ne!(key(1, 0, black), key(2, 0, black));
        // Another size or scale is another texture.
        assert_ne!(
            key(1, 0, black),
            RingKey::new(52.0, 52.0, 2.0, 1.0, 1, 0, false, black)
        );
        assert_ne!(
            key(1, 0, black),
            RingKey::new(52.0, 52.0, 2.0, 2.0, 1, 0, true, black)
        );
    }

    #[test]
    fn read_share() {
        assert_eq!(read_arcs(3, 0, 3), 0);
        assert_eq!(read_arcs(3, 2, 3), 2);
        assert_eq!(read_arcs(3, 3, 3), 3);
        assert_eq!(read_arcs(3, 9, 3), 3);
        // Capped ring: scaled, but one unread story keeps a bright arc.
        assert_eq!(read_arcs(40, 20, 20), 10);
        assert_eq!(read_arcs(40, 39, 20), 19);
        assert_eq!(read_arcs(40, 40, 20), 20);
        assert_eq!(read_arcs(0, 0, 20), 0);
    }
}
