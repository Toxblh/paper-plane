//! The chat wallpaper drawn behind the message list.
//!
//! What is drawn, most specific first: the chat's own background
//! (`chat.background`), the background of the chat's gift theme, the default
//! background chosen on the "Chat Background" settings page for the current
//! light/dark scheme, and finally the built-in freeform gradient.
//!
//! All four TDLib background types are handled here:
//! - `backgroundTypeFill`: a solid colour, a two-colour linear gradient, or a
//!   3–4 colour freeform gradient (see [`utils::freeform_gradient`]);
//! - `backgroundTypePattern`: a tiling pattern over a fill. A normal pattern
//!   darkens the fill by its intensity (soft light, as in the mobile clients);
//!   an inverted one (dark themes) shows the fill only through the pattern
//!   over black;
//! - `backgroundTypeWallpaper`: a picture, scaled to cover, optionally blurred
//!   (parallax motion is ignored);
//! - `backgroundTypeChatTheme`: resolved through the chat theme when its
//!   settings are known, otherwise the next candidate is used.
//!
//! Drawing: a pattern or a wallpaper is composed (fill, pattern, dimming) once
//! into a texture of the widget's size and drawn as one textured quad per
//! frame, because the history scrolls over it and damages the whole viewport.
//! A plain fill is cheap already and is drawn directly. The gradient shift on
//! a sent message cross-fades the previous picture into the new one, so it
//! composes once per send, not once per frame.
//!
//! Composing is a full offscreen render that waits for the GPU
//! (`gsk_renderer_render_texture`: render, sync, wait), tens of milliseconds
//! on a phone, so it must not happen while a chat is being opened:
//!
//! - The composed textures live in a small cache of the application
//!   (one of the pools of the memory cache setting, 40 MiB at least by
//!   default, least recently used first out), keyed by what
//!   the picture shows ([`PictureKey`]) and by its size and scale
//!   ([`ComposedKey`]). They survive a chat switch and the widget being
//!   hidden, and chats with the same background share them. The size is part
//!   of the key because the area differs from chat to chat (a pinned message
//!   bar takes some of it).
//! - A frame never composes. When the texture of the right size is missing,
//!   the frame draws the nearest cached size of the same picture (cropped
//!   when it covers the area, stretched otherwise), or the layers themselves
//!   when there is none, and the texture is composed [`COMPOSE_DELAY`] after
//!   the size last changed, between frames.
//! - The background a chat starts with is composed ahead once, shortly after
//!   start-up, at the size of the window ([`imp::Background::prewarm`]).
//! - A background whose file is still being decoded is drawn from the cache
//!   meanwhile if it was composed before.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

use crate::model;
use crate::ui;
use crate::utils;
use crate::utils::cache_core::Entered;
use crate::utils::cache_core::Joiner;
use crate::utils::freeform_gradient;
use crate::utils::mem_cache;
use crate::utils::mem_cache::Kind;

/// The size of the freeform gradient buffer; the Android client renders it at
/// 60×80 and lets the GPU scale it.
const GRADIENT_WIDTH: usize = 60;
const GRADIENT_HEIGHT: usize = 80;

/// A TDLib pattern is designed for a phone screen (the vector patterns are
/// 1440×2960 units, i.e. 360×740 points); it is tiled at that height.
const PATTERN_TILE_HEIGHT: f32 = 740.0;
/// Rasterised at twice the tile height so that it stays sharp on HiDPI.
const PATTERN_RASTER_HEIGHT: i32 = 1480;
/// The bundled pattern is drawn at this scale of its natural size.
const BUILTIN_PATTERN_SCALE: f32 = 0.3;

/// The longest side of a blurred wallpaper before blurring (the Android
/// client blurs a 450 px copy), and the gaussian sigma applied to it.
const BLUR_MAX_SIDE: u32 = 450;
const BLUR_SIGMA: f32 = 12.0;
/// The longest side an unblurred wallpaper is decoded at.
const WALLPAPER_MAX_SIDE: u32 = 2560;

const TGV_MIME_TYPE: &str = "application/x-tgwallpattern";

/// What the cache of composed backgrounds keeps alive at least under the
/// automatic memory setting (`utils::cache_core`, `Kind::Wallpaper`), counted
/// at four bytes per pixel: three to four pictures of a phone screen
/// (1080×2340 is 10 MiB), one of a 4K window.
#[cfg(test)]
const COMPOSED_CACHE_BYTES: usize = 40 * 1024 * 1024;
/// How long the size must have held before the background is composed for
/// it: past the frames of a chat being opened and of a window being resized.
const COMPOSE_DELAY: Duration = Duration::from_millis(150);
/// How often, and how many times, the start-up composition looks for a
/// renderer (the window is not realized when the widget is built).
const PREWARM_INTERVAL: Duration = Duration::from_millis(400);
const PREWARM_TRIES: u32 = 25;

thread_local! {
    /// The composed backgrounds, see the module docs.
    static COMPOSED: RefCell<utils::texture_cache::LruBytes<CacheKey, gdk::Texture>> = {
        mem_cache::register(mem_cache::Pool {
            kind: Kind::Wallpaper,
            used: Box::new(|| COMPOSED.with_borrow(|cache| cache.used())),
            set_budget: Box::new(|budget| {
                COMPOSED.with_borrow_mut(|cache| cache.set_budget(budget))
            }),
            clear: Box::new(|| COMPOSED.with_borrow_mut(|cache| cache.clear())),
        });
        // Two stay whatever the budget: a background that is not kept is
        // composed again for every frame that draws it.
        RefCell::new(
            utils::texture_cache::LruBytes::new(mem_cache::budget(Kind::Wallpaper))
                .with_min_entries(2),
        )
    };

    /// The decoded files of patterns and wallpapers. A chat page decodes
    /// its background's file when it is made and again after every change of
    /// theme; with this, each file is decoded once for all pages. At least
    /// two stay whatever their size: the light and the dark one.
    static SOURCES: RefCell<utils::texture_cache::LruBytes<SourceKey, gdk::Texture>> = {
        mem_cache::register(mem_cache::Pool {
            kind: Kind::WallpaperSource,
            used: Box::new(|| SOURCES.with_borrow(|cache| cache.used())),
            set_budget: Box::new(|budget| {
                SOURCES.with_borrow_mut(|cache| cache.set_budget(budget))
            }),
            clear: Box::new(|| SOURCES.with_borrow_mut(|cache| cache.clear())),
        });
        RefCell::new(
            utils::texture_cache::LruBytes::new(mem_cache::budget(Kind::WallpaperSource))
                .with_min_entries(2),
        )
    };

    /// Decodes of [`SOURCES`] in flight: pages that ask for the same file
    /// while it is decoded wait for that one decode.
    static SOURCE_LOADS: RefCell<Joiner<SourceKey, Option<gdk::Texture>>> = RefCell::default();
}

/// One decoded background file: the file (ids are per client) and how it
/// was decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SourceKey {
    client_id: i32,
    file_id: i32,
    vector: bool,
    pattern: bool,
    blurred: bool,
}

fn cached_source(key: &SourceKey) -> Option<gdk::Texture> {
    let texture = SOURCES.with_borrow_mut(|cache| cache.get(key));
    if texture.is_some() {
        mem_cache::hit(Kind::WallpaperSource);
    }
    texture
}

/// The decoded file at `path`: from the cache, or decoded once on a worker
/// however many pages ask.
async fn load_source(key: SourceKey, path: String) -> Option<gdk::Texture> {
    if let Some(texture) = cached_source(&key) {
        return Some(texture);
    }
    let entered = SOURCE_LOADS.with_borrow_mut(|loads| loads.enter(key));
    if let Entered::Wait(waiter) = entered {
        return waiter.recv().await.ok().flatten();
    }
    // A page that is closed while its decode runs must not leave the others
    // waiting.
    let abandon = utils::Defer::new(move || {
        let _ = SOURCE_LOADS.try_with(|loads| loads.borrow_mut().abandon(&key));
    });
    mem_cache::miss(Kind::WallpaperSource);

    let decoded = gio::spawn_blocking(move || {
        // Rasterising a vector pattern and blurring a wallpaper cost many
        // times what reading the result back does, so these two survive a
        // restart on disk. A plain picture is not worth it: its pixels are
        // larger than its file and decode about as fast as they read.
        let disk_key = match key {
            SourceKey {
                pattern: true,
                vector: true,
                ..
            } => utils::derived_cache::file_key("pattern", &path),
            SourceKey { blurred: true, .. } => utils::derived_cache::file_key("blur", &path),
            _ => None,
        };
        let started = std::time::Instant::now();
        if let Some(texture) = disk_key
            .as_deref()
            .and_then(utils::derived_cache::read_texture)
        {
            mem_cache::note(format_args!(
                "background source read from disk; {}x{} elapsed={:?}",
                texture.width(),
                texture.height(),
                started.elapsed(),
            ));
            return Ok(texture);
        }
        let texture = {
            let _timer = utils::stall_stats::scope("background.source.decode");
            match key {
                SourceKey {
                    pattern: true,
                    vector: true,
                    ..
                } => decode_vector_pattern(&path),
                SourceKey { pattern: true, .. } => utils::decode_image_from_path_at_size(
                    &path,
                    Some(PATTERN_RASTER_HEIGHT as u32),
                )
                .map(|texture| texture.upcast::<gdk::Texture>())
                .map_err(|e| e.to_string()),
                SourceKey { blurred, .. } => decode_wallpaper(&path, blurred),
            }
        }?;
        mem_cache::note(format_args!(
            "background source decoded; vector={} blurred={} {}x{} elapsed={:?}",
            key.vector,
            key.blurred,
            texture.width(),
            texture.height(),
            started.elapsed(),
        ));
        if let Some(disk_key) = disk_key {
            utils::derived_cache::write_texture(&disk_key, &texture);
        }
        Ok::<_, String>(texture)
    })
    .await;
    let texture = match decoded {
        Ok(Ok(texture)) => Some(texture),
        Ok(Err(e)) => {
            log::warn!("Failed to decode a chat background: {e}");
            None
        }
        Err(_) => None,
    };

    if let Some(texture) = &texture {
        let cost = texture.width().max(0) as usize * texture.height().max(0) as usize * 8;
        SOURCES.with_borrow_mut(|cache| cache.insert(key, texture.clone(), cost));
    }
    SOURCE_LOADS.with_borrow_mut(|loads| loads.finish(&key, texture.clone()));
    drop(abandon);
    texture
}

/// How the area is filled under a pattern (or alone).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Fill {
    Solid([f32; 3]),
    /// A linear gradient; `angle` is the clockwise rotation in degrees
    /// (0 is top to bottom).
    Linear {
        top: [f32; 3],
        bottom: [f32; 3],
        angle: i32,
    },
    /// Three or four colours of the freeform gradient.
    Freeform(Vec<[f32; 3]>),
}

impl Fill {
    pub(crate) fn from_td(fill: &tdlib::enums::BackgroundFill) -> Self {
        use tdlib::enums::BackgroundFill;

        match fill {
            BackgroundFill::Solid(data) => Self::Solid(freeform_gradient::rgb(data.color)),
            BackgroundFill::Gradient(data) => Self::Linear {
                top: freeform_gradient::rgb(data.top_color),
                bottom: freeform_gradient::rgb(data.bottom_color),
                angle: data.rotation_angle,
            },
            BackgroundFill::FreeformGradient(data) => {
                let colors: Vec<_> = data
                    .colors
                    .iter()
                    .copied()
                    .map(freeform_gradient::rgb)
                    .take(4)
                    .collect();
                // TDLib promises 3–4 colours; degrade instead of trusting it.
                match colors.as_slice() {
                    [] => Self::Solid([0.0; 3]),
                    [color] => Self::Solid(*color),
                    [top, bottom] => Self::Linear {
                        top: *top,
                        bottom: *bottom,
                        angle: 0,
                    },
                    _ => Self::Freeform(colors),
                }
            }
        }
    }
}

/// The pattern drawn over the fill.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PatternLook {
    /// `0.0..=1.0`.
    pub(crate) intensity: f32,
    /// The fill is visible only through the pattern, over black.
    pub(crate) inverted: bool,
}

/// What a resolved background needs to be drawn, without its files.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Look {
    Fill(Fill),
    Pattern {
        fill: Fill,
        look: PatternLook,
    },
    Wallpaper {
        blurred: bool,
    },
    /// A chat theme referenced by name; its settings come from elsewhere.
    ChatTheme(String),
}

impl Look {
    pub(crate) fn from_td(background_type: &tdlib::enums::BackgroundType) -> Self {
        use tdlib::enums::BackgroundType;

        match background_type {
            BackgroundType::Fill(data) => Self::Fill(Fill::from_td(&data.fill)),
            BackgroundType::Pattern(data) => Self::Pattern {
                fill: Fill::from_td(&data.fill),
                look: PatternLook {
                    intensity: data.intensity.clamp(0, 100) as f32 / 100.0,
                    inverted: data.is_inverted,
                },
            },
            BackgroundType::Wallpaper(data) => Self::Wallpaper {
                blurred: data.is_blurred,
            },
            BackgroundType::ChatTheme(data) => Self::ChatTheme(data.theme_name.clone()),
        }
    }
}

/// The start and end points of a linear gradient rotated clockwise by
/// `angle` degrees inside a `width`×`height` box (0 is top to bottom), so
/// that the gradient spans the whole box, as the mobile clients draw it.
pub(crate) fn linear_gradient_points(
    width: f32,
    height: f32,
    angle: i32,
) -> ((f32, f32), (f32, f32)) {
    let radians = (angle.rem_euclid(360) as f32).to_radians();
    // Direction of the gradient: down for 0°, rotating clockwise on screen.
    let (dx, dy) = (-radians.sin(), radians.cos());
    // Half the projection of the box on the direction.
    let half = (width * dx.abs() + height * dy.abs()) / 2.0;
    let (cx, cy) = (width / 2.0, height / 2.0);
    (
        (cx - dx * half, cy - dy * half),
        (cx + dx * half, cy + dy * half),
    )
}

/// The rectangle (x, y, width, height) that makes a `texture`-sized picture
/// cover a `width`×`height` box, centred.
pub(crate) fn cover_rect(
    width: f32,
    height: f32,
    texture_width: f32,
    texture_height: f32,
) -> (f32, f32, f32, f32) {
    if texture_width <= 0.0 || texture_height <= 0.0 {
        return (0.0, 0.0, width, height);
    }
    let scale = (width / texture_width).max(height / texture_height);
    let (w, h) = (texture_width * scale, texture_height * scale);
    ((width - w) / 2.0, (height - h) / 2.0, w, h)
}

fn rgba(color: [f32; 3], alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(color[0], color[1], color[2], alpha)
}

/// The colours of the built-in background.
fn builtin_fill(dark: bool) -> Fill {
    let colors: [i32; 4] = if dark {
        [0xd6932e, 0xbc40db, 0x4280d7, 0x614ed5]
    } else {
        [0x94dae9, 0x9aeddb, 0x94c3f6, 0xac96f7]
    };
    Fill::Freeform(colors.into_iter().map(freeform_gradient::rgb).collect())
}

fn builtin_pattern_look(dark: bool) -> PatternLook {
    if dark {
        PatternLook {
            intensity: 0.3,
            inverted: true,
        }
    } else {
        PatternLook {
            intensity: 0.5,
            inverted: false,
        }
    }
}

/// What a composed background texture was rendered for: the widget size in
/// logical pixels and the surface scale (in 1/1000, fractional scales differ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct ComposedKey {
    width: i32,
    height: i32,
    scale_milli: i32,
}

impl ComposedKey {
    pub(crate) fn new(width: i32, height: i32, scale: f64) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        Self {
            width,
            height,
            scale_milli: (scale * 1000.0).round() as i32,
        }
    }

    pub(crate) fn scale(&self) -> f32 {
        self.scale_milli as f32 / 1000.0
    }

    /// The texture size in device pixels: the widget size at the scale,
    /// rounded up so that the texture is drawn 1:1 (never stretched).
    pub(crate) fn pixel_size(&self) -> (i32, i32) {
        let side = |logical: i32| {
            ((i64::from(logical) * i64::from(self.scale_milli) + 999) / 1000).max(1) as i32
        };
        (side(self.width), side(self.height))
    }

    /// The area the texture covers in widget units; it may exceed the widget
    /// by a fraction of a pixel at a fractional scale.
    pub(crate) fn logical_size(&self) -> (f32, f32) {
        let (width, height) = self.pixel_size();
        (width as f32 / self.scale(), height as f32 / self.scale())
    }
}

/// Where a picture comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    /// The built-in pattern over the built-in gradient of a colour scheme.
    Builtin { dark: bool },
    /// A TDLib background: its id, and its type and file as text (colours,
    /// intensity, blur; no type of TDLib's is hashable).
    Td { id: i64, look: String },
}

impl Source {
    pub(crate) fn from_td(background: &tdlib::types::Background) -> Self {
        let file = background
            .document
            .as_ref()
            .map(|document| document.document.remote.unique_id.as_str())
            .unwrap_or_default();
        Self::Td {
            id: background.id,
            look: format!("{:?} {file}", background.r#type),
        }
    }
}

/// What a composed picture shows, whatever its size.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct PictureKey {
    pub(crate) source: Source,
    /// Percent of black over the picture.
    pub(crate) dimming: i32,
    /// The position of the freeform gradient.
    pub(crate) phase: u32,
}

/// One texture of the cache.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct CacheKey {
    picture: PictureKey,
    size: ComposedKey,
}

/// What a composed texture of this size keeps alive.
pub(crate) fn composed_cost(size: ComposedKey) -> usize {
    let (width, height) = size.pixel_size();
    width as usize * height as usize * 4
}

/// The cached size to draw while `wanted` is not composed yet: of the same
/// scale if there is one, then one that covers the wanted area (the smallest
/// such), then the largest.
pub(crate) fn best_stale(
    wanted: ComposedKey,
    candidates: impl Iterator<Item = ComposedKey>,
) -> Option<ComposedKey> {
    let area = |key: &ComposedKey| i64::from(key.width) * i64::from(key.height);
    candidates.max_by_key(|key| {
        let covers = key.width >= wanted.width && key.height >= wanted.height;
        (
            key.scale_milli == wanted.scale_milli,
            covers,
            if covers { -area(key) } else { area(key) },
        )
    })
}

/// The size at which a texture that covers `stale` widget units is drawn
/// from the top left corner of a `wanted` area: as it is when it covers the
/// area (the pattern then lies where the right texture will put it, only the
/// gradient is that of another height), scaled up to cover it otherwise.
pub(crate) fn stale_draw_size(wanted: (f32, f32), stale: (f32, f32)) -> (f32, f32) {
    if stale.0 <= 0.0 || stale.1 <= 0.0 {
        return wanted;
    }
    let scale = (wanted.0 / stale.0).max(wanted.1 / stale.1).max(1.0);
    (stale.0 * scale, stale.1 * scale)
}

/// The cached texture of `picture` for `size`, or failing that of another
/// size (see [`best_stale`]), with the size it was composed for.
fn cached_composed(picture: &PictureKey, size: ComposedKey) -> Option<(ComposedKey, gdk::Texture)> {
    COMPOSED.with_borrow_mut(|cache| {
        let mut key = CacheKey {
            picture: picture.clone(),
            size,
        };
        if let Some(texture) = cache.get(&key) {
            return Some((size, texture));
        }
        key.size = best_stale(
            size,
            cache
                .keys()
                .filter(|key| key.picture == *picture)
                .map(|key| key.size),
        )?;
        cache.get(&key).map(|texture| (key.size, texture))
    })
}

fn is_composed(picture: &PictureKey, size: Option<ComposedKey>) -> bool {
    COMPOSED.with_borrow(|cache| {
        cache
            .keys()
            .any(|key| key.picture == *picture && size.is_none_or(|size| key.size == size))
    })
}

/// A decoded pattern and the size of one tile in widget units.
#[derive(Debug, Clone)]
struct Pattern {
    texture: gdk::Texture,
    tile: (f32, f32),
    look: PatternLook,
}

mod imp {
    use super::*;

    pub(crate) struct Background {
        pub(super) fill: RefCell<Fill>,
        pub(super) pattern: RefCell<Option<Pattern>>,
        pub(super) wallpaper: RefCell<Option<gdk::Texture>>,
        /// Extra darkening of a chat's own background in the dark scheme.
        pub(super) dimming: Cell<f32>,

        pub(super) gradient_texture: RefCell<Option<gdk::Texture>>,
        pub(super) builtin_pattern: OnceCell<gdk::Texture>,

        /// Where the fill, pattern and wallpaper above come from: with the
        /// dimming and the phase, the key of their composed picture.
        pub(super) source: RefCell<Source>,
        /// The applied background while its file is being decoded: its
        /// composed picture is drawn from the cache if it is there, instead
        /// of what the fields above still hold.
        pub(super) ahead: RefCell<Option<Source>>,
        /// The size of the last frame.
        pub(super) last_size: Cell<Option<ComposedKey>>,
        /// The size waiting to be composed, and the timer that will do it.
        pub(super) wanted: Cell<Option<ComposedKey>>,
        pub(super) compose_timer: RefCell<Option<glib::SourceId>>,
        /// The picture before the running gradient shift, faded out under
        /// the new one.
        pub(super) previous: RefCell<Option<gdk::Texture>>,

        pub(super) animation: OnceCell<adw::Animation>,
        pub(super) progress: Cell<f32>,
        pub(super) phase: Cell<u32>,

        /// Bumped on every re-resolve; stale file loads compare against it.
        pub(super) generation: Cell<u64>,
        /// What is currently applied, to skip redundant reloads.
        pub(super) applied: RefCell<Option<(Option<tdlib::types::Background>, bool, i32)>>,

        pub(super) chat: glib::WeakRef<model::Chat>,
        pub(super) chat_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) session_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        /// `chat.background` and `chat.theme` of the shown chat.
        pub(super) chat_background: RefCell<Option<tdlib::types::ChatBackground>>,
        pub(super) chat_theme: RefCell<Option<tdlib::enums::ChatTheme>>,
    }

    impl Default for Background {
        fn default() -> Self {
            Self {
                fill: RefCell::new(builtin_fill(false)),
                pattern: Default::default(),
                wallpaper: Default::default(),
                dimming: Default::default(),
                gradient_texture: Default::default(),
                builtin_pattern: Default::default(),
                source: RefCell::new(Source::Builtin { dark: false }),
                ahead: Default::default(),
                last_size: Default::default(),
                wanted: Default::default(),
                compose_timer: Default::default(),
                previous: Default::default(),
                animation: Default::default(),
                progress: Cell::new(1.0),
                phase: Default::default(),
                generation: Default::default(),
                applied: Default::default(),
                chat: Default::default(),
                chat_handlers: Default::default(),
                session: Default::default(),
                session_handlers: Default::default(),
                chat_background: Default::default(),
                chat_theme: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Background {
        const NAME: &'static str = "PaplContentBackground";
        type Type = super::Background;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for Background {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = self.obj();

            let style_manager = adw::StyleManager::default();
            style_manager.connect_dark_notify(clone!(
                #[weak]
                obj,
                move |_| obj.refresh()
            ));

            if style_manager.is_high_contrast() {
                obj.add_css_class("fallback");
            }
            style_manager.connect_high_contrast_notify(clone!(
                #[weak]
                obj,
                move |style_manager| {
                    if style_manager.is_high_contrast() {
                        obj.add_css_class("fallback");
                    } else {
                        obj.remove_css_class("fallback");
                    }
                }
            ));

            let target = adw::CallbackAnimationTarget::new(clone!(
                #[weak]
                obj,
                move |progress| {
                    // Only the cross-fade factor changes: two textured quads
                    // per frame, nothing is recomposed.
                    obj.imp().progress.set(progress as f32);
                    obj.queue_draw();
                }
            ));

            let animation = adw::TimedAnimation::builder()
                .widget(&*obj)
                .value_from(0.0)
                .value_to(1.0)
                .duration(200)
                .target(&target)
                .easing(adw::Easing::EaseInOutQuad)
                .build();
            // Also reached when the animation is skipped (the widget was
            // unmapped, animations are disabled).
            animation.connect_done(clone!(
                #[weak]
                obj,
                move |_| {
                    let imp = obj.imp();
                    imp.previous.take();
                    imp.progress.set(1.0);
                    obj.queue_draw();
                }
            ));

            self.animation.set(animation.upcast()).unwrap();

            obj.refresh();

            // Compose the background the first chat will show before it is
            // opened. The window is realized some time after this.
            let mut tries = 0;
            glib::timeout_add_local_full(
                PREWARM_INTERVAL,
                glib::Priority::LOW,
                clone!(
                    #[weak]
                    obj,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        tries += 1;
                        if obj.imp().prewarm() || tries >= PREWARM_TRIES {
                            glib::ControlFlow::Break
                        } else {
                            glib::ControlFlow::Continue
                        }
                    }
                ),
            );
        }

        fn dispose(&self) {
            if let Some(timer) = self.compose_timer.take() {
                timer.remove();
            }
            self.obj().disconnect_sources();
        }
    }

    impl WidgetImpl for Background {
        fn unrealize(&self) {
            // A shift in flight is not worth keeping. The composed textures
            // stay: they are in memory, in a dmabuf or in the GL context all
            // the windows of the display share, none of which goes away with
            // this widget's renderer.
            self.previous.take();
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();

            let width = widget.width();
            let height = widget.height();

            if !widget.has_css_class("fallback") && width > 0 && height > 0 {
                let bounds = graphene::Rect::new(0.0, 0.0, width as f32, height as f32);

                // A gradient shift in progress: the old picture, with the new
                // one fading in over it.
                let previous = self.previous.borrow().clone();
                if let Some(previous) = &previous {
                    snapshot.append_texture(previous, &bounds);
                    snapshot.push_opacity(f64::from(self.progress.get()));
                }

                let composable = self.is_composable();
                let composed = self.composed_for_frame(width, height, composable);
                match &composed {
                    Some((key, texture)) => {
                        let (w, h) = stale_draw_size(
                            (width as f32, height as f32),
                            key.logical_size(),
                        );
                        snapshot.push_clip(&bounds);
                        snapshot.append_texture(texture, &graphene::Rect::new(0.0, 0.0, w, h));
                        snapshot.pop();
                    }
                    // A plain fill, or a picture that was never composed.
                    None => self.snapshot_layers(snapshot, &bounds, composable),
                }

                if previous.is_some() {
                    snapshot.pop();
                }

                // A composed picture (and the `previous` of one) carries its
                // dimming; a plain fill is dimmed here, over both.
                let dimming = self.dimming.get();
                if composed.is_none() && !composable && dimming > 0.0 {
                    snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, dimming), &bounds);
                }
            }

            if let Some(child) = widget.child() {
                widget.snapshot_child(&child, snapshot);
            }
        }
    }

    impl BinImpl for Background {}

    impl Background {
        /// Whether drawing takes several passes (a pattern) or a big scaled
        /// texture (a wallpaper), so that composing it once pays off.
        pub(super) fn is_composable(&self) -> bool {
            self.wallpaper.borrow().is_some() || self.pattern.borrow().is_some()
        }

        /// The key of the picture the fill, pattern and wallpaper make.
        pub(super) fn picture_key(&self) -> PictureKey {
            PictureKey {
                source: self.source.borrow().clone(),
                dimming: (self.dimming.get() * 100.0).round() as i32,
                phase: self.phase.get(),
            }
        }

        /// The size and scale a texture for a `width`×`height` widget has.
        fn size_key(&self, width: i32, height: i32) -> ComposedKey {
            let widget = self.obj();
            let scale = widget
                .native()
                .and_then(|native| native.surface())
                .map_or_else(
                    || f64::from(widget.scale_factor()),
                    |surface| surface.scale(),
                );
            ComposedKey::new(width, height, scale)
        }

        /// The texture a frame draws, with the size it was composed for:
        /// the one for this size, or another size of the same picture until
        /// this one is composed (which is asked for here, not done). `None`
        /// when the layers are to be drawn: a plain fill, or a picture that
        /// was never composed.
        fn composed_for_frame(
            &self,
            width: i32,
            height: i32,
            composable: bool,
        ) -> Option<(ComposedKey, gdk::Texture)> {
            let size = self.size_key(width, height);
            self.last_size.set(Some(size));

            // The background whose file is still being decoded, if it was
            // composed before. Nothing can be composed for it yet.
            let ahead = self.ahead.borrow().clone();
            if let Some(source) = ahead {
                let picture = PictureKey {
                    source,
                    ..self.picture_key()
                };
                if let Some(composed) = cached_composed(&picture, size) {
                    return Some(composed);
                }
            }

            if !composable {
                return None;
            }
            let composed = cached_composed(&self.picture_key(), size);
            if composed.as_ref().is_none_or(|(key, _)| *key != size) {
                self.compose_later(size);
            }
            composed
        }

        /// Composes the picture for `size` once that size has been asked for
        /// [`COMPOSE_DELAY`] long without another one in between.
        fn compose_later(&self, size: ComposedKey) {
            if self.wanted.get() == Some(size) && self.compose_timer.borrow().is_some() {
                return;
            }
            self.wanted.set(Some(size));
            if let Some(timer) = self.compose_timer.take() {
                timer.remove();
            }
            let obj = self.obj();
            let timer = glib::timeout_add_local_full(
                COMPOSE_DELAY,
                glib::Priority::LOW,
                clone!(
                    #[weak]
                    obj,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let imp = obj.imp();
                        // The source is gone when this returns.
                        imp.compose_timer.take();
                        if let Some(size) = imp.wanted.take()
                            && imp.compose(size)
                        {
                            obj.queue_draw();
                        }
                        glib::ControlFlow::Break
                    }
                ),
            );
            self.compose_timer.replace(Some(timer));
        }

        /// Renders the picture for `size` into the cache, unless it is there
        /// or there is nothing to compose or no renderer. Returns whether the
        /// cache has it now. Never called from a frame: the renderer waits
        /// for the GPU.
        pub(super) fn compose(&self, size: ComposedKey) -> bool {
            if !self.is_composable() {
                return false;
            }
            let picture = self.picture_key();
            if is_composed(&picture, Some(size)) {
                return true;
            }
            let Some(renderer) = self.obj().native().and_then(|native| native.renderer()) else {
                return false;
            };

            let _timer = utils::stall_stats::scope("background.compose");
            let (logical_width, logical_height) = size.logical_size();
            let (pixel_width, pixel_height) = size.pixel_size();

            let offscreen = gtk::Snapshot::new();
            offscreen.scale(size.scale(), size.scale());
            self.snapshot_layers(
                &offscreen,
                &graphene::Rect::new(0.0, 0.0, logical_width, logical_height),
                true,
            );
            let Some(node) = offscreen.to_node() else {
                return false;
            };
            let texture = renderer.render_texture(
                node,
                Some(&graphene::Rect::new(
                    0.0,
                    0.0,
                    pixel_width as f32,
                    pixel_height as f32,
                )),
            );

            // Lookups happen per frame and are not counted; every
            // composition is a miss.
            mem_cache::miss(Kind::Wallpaper);
            COMPOSED.with_borrow_mut(|cache| {
                cache.insert(CacheKey { picture, size }, texture, composed_cost(size))
            })
        }

        /// Composes the current picture at the size of the window, if it was
        /// never composed at any size: a chat that is opened later then has
        /// a texture to draw at once (cropped to its area) instead of the
        /// layers. Returns `false` while there is no renderer to do it with.
        pub(super) fn prewarm(&self) -> bool {
            if !self.is_composable() || is_composed(&self.picture_key(), None) {
                return true;
            }
            let widget = self.obj();
            let Some(root) = widget.root() else {
                return false;
            };
            let (width, height) = (root.width(), root.height());
            let has_renderer = widget
                .native()
                .is_some_and(|native| native.renderer().is_some());
            if width <= 0 || height <= 0 || !has_renderer {
                return false;
            }
            self.compose(self.size_key(width, height));
            true
        }

        /// The background drawn layer by layer: the wallpaper, or the fill
        /// with its pattern; then the dimming if `dimmed`.
        fn snapshot_layers(&self, snapshot: &gtk::Snapshot, bounds: &graphene::Rect, dimmed: bool) {
            if let Some(wallpaper) = &*self.wallpaper.borrow() {
                self.snapshot_wallpaper(snapshot, bounds, wallpaper);
            } else {
                match self.pattern.borrow().as_ref() {
                    None => self.snapshot_fill(snapshot, bounds),
                    Some(pattern) if pattern.look.inverted => {
                        snapshot.append_color(&gdk::RGBA::BLACK, bounds);
                        snapshot.push_mask(gsk::MaskMode::Alpha);
                        Self::snapshot_tiles(snapshot, bounds, pattern);
                        snapshot.pop();
                        self.snapshot_fill(snapshot, bounds);
                        snapshot.pop();
                    }
                    Some(pattern) => {
                        // Black through the pattern, soft-light blended
                        // onto the fill.
                        snapshot.push_blend(gsk::BlendMode::SoftLight);
                        self.snapshot_fill(snapshot, bounds);
                        snapshot.pop();
                        snapshot.push_mask(gsk::MaskMode::Alpha);
                        Self::snapshot_tiles(snapshot, bounds, pattern);
                        snapshot.pop();
                        snapshot.append_color(&gdk::RGBA::BLACK, bounds);
                        snapshot.pop();
                        snapshot.pop();
                    }
                }
            }

            let dimming = self.dimming.get();
            if dimmed && dimming > 0.0 {
                snapshot.append_color(&gdk::RGBA::new(0.0, 0.0, 0.0, dimming), bounds);
            }
        }

        fn snapshot_fill(&self, snapshot: &gtk::Snapshot, bounds: &graphene::Rect) {
            match &*self.fill.borrow() {
                Fill::Solid(color) => snapshot.append_color(&rgba(*color, 1.0), bounds),
                Fill::Linear { top, bottom, angle } => {
                    let (start, end) =
                        linear_gradient_points(bounds.width(), bounds.height(), *angle);
                    snapshot.append_linear_gradient(
                        bounds,
                        &graphene::Point::new(start.0, start.1),
                        &graphene::Point::new(end.0, end.1),
                        &[
                            gsk::ColorStop::new(0.0, rgba(*top, 1.0)),
                            gsk::ColorStop::new(1.0, rgba(*bottom, 1.0)),
                        ],
                    );
                }
                Fill::Freeform(colors) => {
                    let texture = self
                        .gradient_texture
                        .borrow_mut()
                        .get_or_insert_with(|| {
                            let pixels = freeform_gradient::generate(
                                GRADIENT_WIDTH,
                                GRADIENT_HEIGHT,
                                colors,
                                self.phase.get(),
                                // Always at rest: a shift cross-fades two
                                // such pictures instead of moving this one.
                                1.0,
                            );
                            gdk::MemoryTexture::new(
                                GRADIENT_WIDTH as i32,
                                GRADIENT_HEIGHT as i32,
                                gdk::MemoryFormat::R8g8b8a8,
                                &glib::Bytes::from_owned(pixels),
                                GRADIENT_WIDTH * 4,
                            )
                            .upcast()
                        })
                        .clone();
                    snapshot.append_texture(&texture, bounds);
                }
            }
        }

        /// The pattern tiled over `bounds`, with its intensity as opacity.
        fn snapshot_tiles(snapshot: &gtk::Snapshot, bounds: &graphene::Rect, pattern: &Pattern) {
            let tile = graphene::Rect::new(0.0, 0.0, pattern.tile.0, pattern.tile.1);
            snapshot.push_opacity(pattern.look.intensity as f64);
            snapshot.push_repeat(bounds, Some(&tile));
            utils::render_node::append_texture_fitted(snapshot, &pattern.texture, gsk::ScalingFilter::Trilinear, &tile);
            snapshot.pop();
            snapshot.pop();
        }

        fn snapshot_wallpaper(
            &self,
            snapshot: &gtk::Snapshot,
            bounds: &graphene::Rect,
            wallpaper: &gdk::Texture,
        ) {
            let (x, y, w, h) = cover_rect(
                bounds.width(),
                bounds.height(),
                wallpaper.width() as f32,
                wallpaper.height() as f32,
            );
            snapshot.push_clip(bounds);
            utils::render_node::append_texture_fitted(
                snapshot,
                wallpaper,
                gsk::ScalingFilter::Trilinear,
                &graphene::Rect::new(x, y, w, h),
            );
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Background(ObjectSubclass<imp::Background>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The background a theme sets for the light or the dark variant.
fn theme_background(
    light: &tdlib::types::ThemeSettings,
    dark_settings: &tdlib::types::ThemeSettings,
    dark: bool,
) -> Option<tdlib::types::Background> {
    if dark { dark_settings } else { light }.background.clone()
}

impl Background {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Follows the backgrounds of `chat`: its own one, its theme's, and the
    /// session default. `None` keeps the last session's default.
    pub(crate) fn set_chat(&self, chat: Option<&model::Chat>) {
        let imp = self.imp();
        if imp.chat.upgrade().as_ref() == chat {
            return;
        }

        self.disconnect_sources();
        imp.chat.set(chat);
        imp.chat_background.take();
        imp.chat_theme.take();

        if let Some(chat) = chat {
            let session = chat.session_();
            let handler = session.connect_default_background_serial_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.refresh()
            ));
            imp.session.set(Some(&session));
            imp.session_handlers.borrow_mut().push(handler);

            // The emoji chat themes arrive (and change) independently of
            // the chat that names one.
            let handler = session.connect_emoji_chat_themes_changed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.refresh()
            ));
            imp.session_handlers.borrow_mut().push(handler);

            // `chat.background` and `chat.theme` are kept current by
            // `updateChatBackground` / `updateChatTheme`.
            let sync = clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat: &model::Chat| {
                    let imp = obj.imp();
                    imp.chat_background
                        .replace(chat.background().map(|background| background.0));
                    imp.chat_theme.replace(chat.theme().map(|theme| theme.0));
                    obj.refresh();
                }
            );
            let mut handlers = imp.chat_handlers.borrow_mut();
            handlers.push(chat.connect_background_notify(sync.clone()));
            handlers.push(chat.connect_theme_notify(sync));
            drop(handlers);

            imp.chat_background
                .replace(chat.background().map(|background| background.0));
            imp.chat_theme.replace(chat.theme().map(|theme| theme.0));
        }

        self.refresh();
    }

    /// Moves the freeform gradient to its next position (on a sent message).
    pub(crate) fn animate(&self) {
        let imp = self.imp();
        if !matches!(&*imp.fill.borrow(), Fill::Freeform(_))
            || imp.wallpaper.borrow().is_some()
            || !self.is_mapped()
        {
            return;
        }

        // Nobody would see it, and the frame clock is stopped anyway.
        if self
            .root()
            .and_downcast::<gtk::Window>()
            .is_some_and(|window| window.is_suspended())
        {
            return;
        }

        let animation = imp.animation.get().unwrap();
        if animation.state() != adw::AnimationState::Playing {
            // What is on screen now fades out under the next phase.
            let size = imp.last_size.get();
            let previous = if imp.is_composable() {
                size.and_then(|size| cached_composed(&imp.picture_key(), size))
                    .map(|(_, texture)| texture)
            } else {
                imp.gradient_texture.borrow().clone()
            };

            // The colours rest at the anchors of `phase`; the next picture is
            // the one a step back.
            imp.phase
                .set((imp.phase.get() + freeform_gradient::PHASES - 1) % freeform_gradient::PHASES);
            imp.gradient_texture.take();
            // Composed here, before the frame that starts the fade, not in
            // it and not a moment later: the fade is between two textures.
            if let Some(size) = size {
                imp.compose(size);
            }

            match previous {
                Some(previous) => {
                    imp.previous.replace(Some(previous));
                    imp.progress.set(0.0);
                    animation.play();
                }
                // Nothing was drawn yet: there is nothing to fade from.
                None => self.queue_draw(),
            }
        }
    }

    fn disconnect_sources(&self) {
        let imp = self.imp();
        let chat_handlers = imp.chat_handlers.take();
        if let Some(chat) = imp.chat.upgrade() {
            for handler in chat_handlers {
                chat.disconnect(handler);
            }
        }
        let session_handlers = imp.session_handlers.take();
        if let Some(session) = imp.session.upgrade() {
            for handler in session_handlers {
                session.disconnect(handler);
            }
        }
    }

    /// Picks the background to show and applies it.
    fn refresh(&self) {
        let imp = self.imp();
        let dark = adw::StyleManager::default().is_dark();

        let is_usable = |background: &tdlib::types::Background| {
            !matches!(Look::from_td(&background.r#type), Look::ChatTheme(_))
        };
        let session = imp.session.upgrade();
        // An emoji chat theme by name, from `updateEmojiChatThemes`.
        let emoji_theme_background = |name: &str| {
            session
                .as_ref()
                .and_then(|session| session.emoji_chat_theme(name))
                .and_then(|theme| {
                    theme_background(&theme.light_settings, &theme.dark_settings, dark)
                })
                .filter(is_usable)
        };

        let mut dimming = 0;
        let mut chosen = None;

        if let Some(chat_background) = &*imp.chat_background.borrow() {
            chosen = match Look::from_td(&chat_background.background.r#type) {
                // The chat's background is "that of theme X".
                Look::ChatTheme(name) => emoji_theme_background(&name),
                Look::Fill(_) | Look::Pattern { .. } | Look::Wallpaper { .. } => {
                    Some(chat_background.background.clone())
                }
            };
            if chosen.is_some() && dark {
                dimming = chat_background.dark_theme_dimming.clamp(0, 100);
            }
        }

        if chosen.is_none() {
            chosen = match &*imp.chat_theme.borrow() {
                Some(tdlib::enums::ChatTheme::Emoji(theme)) => emoji_theme_background(&theme.name),
                Some(tdlib::enums::ChatTheme::Gift(theme)) => theme_background(
                    &theme.gift_theme.light_settings,
                    &theme.gift_theme.dark_settings,
                    dark,
                )
                .filter(is_usable),
                None => None,
            };
        }

        if chosen.is_none()
            && let Some(session) = session.as_ref()
        {
            chosen = session.default_background(dark).filter(is_usable);
        }

        self.apply(chosen, dark, dimming);
    }

    fn apply(&self, background: Option<tdlib::types::Background>, dark: bool, dimming: i32) {
        let imp = self.imp();

        // Anything but the built-in pattern can be of any brightness, in
        // either colour scheme. The style sheet then gives the date and
        // unread dividers a pill to stay readable, and drops the fades to
        // the window colour under the header and behind the composer
        // (`.custom-wallpaper` in style.css). The fades are outside this
        // widget, so the chat view gets the class as well.
        let custom = background.is_some();
        let history = self.ancestor(ui::ChatHistory::static_type());
        for widget in [Some(self.upcast_ref::<gtk::Widget>()), history.as_ref()]
            .into_iter()
            .flatten()
        {
            if custom {
                widget.add_css_class("custom-wallpaper");
            } else {
                widget.remove_css_class("custom-wallpaper");
            }
        }

        let key = (background, dark, dimming);
        if imp.applied.borrow().as_ref() == Some(&key) {
            return;
        }
        let (background, _, _) = key.clone();
        imp.applied.replace(Some(key));

        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        // The dimming is part of the composed picture (of its key), and a
        // wallpaper that is still loading keeps the old picture with the new
        // dimming.
        imp.dimming.set(dimming as f32 / 100.0);
        imp.ahead.take();
        self.queue_draw();

        let Some(background) = background else {
            self.show_builtin(dark);
            return;
        };

        let source = Source::from_td(&background);
        match Look::from_td(&background.r#type) {
            Look::Fill(fill) => self.show(fill, None, None, source),
            Look::Pattern { fill, look } => {
                // The fill is right at once; the pattern joins when decoded.
                // If this background was composed before, that picture is
                // drawn meanwhile.
                self.show(fill, None, None, source.clone());
                if let Some(document) = background.document {
                    imp.ahead.replace(Some(source.clone()));
                    self.load_document(generation, document, LoadKind::Pattern(look), source);
                }
            }
            Look::Wallpaper { blurred } => match background.document {
                // The previous picture stays until the wallpaper is decoded,
                // unless this one was composed before.
                Some(document) => {
                    imp.ahead.replace(Some(source.clone()));
                    self.load_document(
                        generation,
                        document,
                        LoadKind::Wallpaper { blurred },
                        source,
                    )
                }
                None => self.show_builtin(dark),
            },
            // Filtered out by `refresh`.
            Look::ChatTheme(_) => self.show_builtin(dark),
        }
    }

    fn show_builtin(&self, dark: bool) {
        let texture = self
            .imp()
            .builtin_pattern
            .get_or_init(|| gdk::Texture::from_resource("/io/github/toxblh/strizh/images/pattern.svg"))
            .clone();
        let pattern = Pattern {
            tile: (
                texture.width() as f32 * BUILTIN_PATTERN_SCALE,
                texture.height() as f32 * BUILTIN_PATTERN_SCALE,
            ),
            texture,
            look: builtin_pattern_look(dark),
        };
        self.show(
            builtin_fill(dark),
            Some(pattern),
            None,
            Source::Builtin { dark },
        );
    }

    /// Replaces what is drawn; `source` says where it comes from (the key
    /// of its composed picture).
    fn show(
        &self,
        fill: Fill,
        pattern: Option<Pattern>,
        wallpaper: Option<gdk::Texture>,
        source: Source,
    ) {
        let imp = self.imp();

        // The picture drawn ahead of its file is the one shown now.
        if imp.ahead.borrow().as_ref() == Some(&source)
            && (pattern.is_some() || wallpaper.is_some())
        {
            imp.ahead.take();
        }
        imp.fill.replace(fill);
        imp.pattern.replace(pattern);
        imp.wallpaper.replace(wallpaper);
        imp.source.replace(source);
        imp.gradient_texture.take();
        // A shift in flight belongs to the picture that is gone.
        if imp.previous.take().is_some()
            && let Some(animation) = imp.animation.get()
        {
            animation.skip();
        }
        self.queue_draw();
    }

    /// Downloads (if needed) and decodes the file of a pattern or wallpaper,
    /// then shows it unless another background was chosen meanwhile.
    fn load_document(
        &self,
        generation: u64,
        document: tdlib::types::Document,
        kind: LoadKind,
        source: Source,
    ) {
        let Some(session) = self.imp().session.upgrade() else {
            return;
        };
        let key = SourceKey {
            client_id: session.client_().id(),
            file_id: document.document.id,
            vector: document.mime_type == TGV_MIME_TYPE || document.file_name.ends_with(".tgv"),
            pattern: matches!(kind, LoadKind::Pattern(_)),
            blurred: matches!(kind, LoadKind::Wallpaper { blurred: true }),
        };
        // Decoded for another page or before a change of theme: shown in
        // this call, no file is touched.
        if let Some(texture) = cached_source(&key) {
            self.show_loaded(texture, kind, source);
            return;
        }

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let file = document.document;
                let path = if file.local.is_downloading_completed {
                    file.local.path
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file.local.path,
                        Err(e) => {
                            log::warn!("Failed to download a chat background: {e:?}");
                            return;
                        }
                    }
                };

                let Some(texture) = load_source(key, path).await else {
                    return;
                };
                if obj.imp().generation.get() != generation {
                    return;
                }
                obj.show_loaded(texture, kind, source);
            }
        ));
    }

    /// Shows the decoded file of a pattern or wallpaper.
    fn show_loaded(&self, texture: gdk::Texture, kind: LoadKind, source: Source) {
        let imp = self.imp();
        match kind {
            LoadKind::Pattern(look) => {
                if texture.height() == 0 {
                    return;
                }
                let scale = PATTERN_TILE_HEIGHT / texture.height() as f32;
                let pattern = Pattern {
                    tile: (texture.width() as f32 * scale, PATTERN_TILE_HEIGHT),
                    texture,
                    look,
                };
                let fill = imp.fill.borrow().clone();
                self.show(fill, Some(pattern), None, source);
            }
            LoadKind::Wallpaper { .. } => {
                let fill = imp.fill.borrow().clone();
                self.show(fill, None, Some(texture), source);
            }
        }
    }
}

impl Default for Background {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, Copy)]
enum LoadKind {
    Pattern(PatternLook),
    Wallpaper { blurred: bool },
}

/// Rasterises a `.tgv` pattern: a gzip-compressed SVG subset.
fn decode_vector_pattern(path: &str) -> Result<gdk::Texture, String> {
    use gtk::gdk_pixbuf;

    let file = gio::File::for_path(path);
    let stream = file
        .read(gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    let decompressor = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Gzip);
    let stream = gio::ConverterInputStream::new(&stream, &decompressor);

    let pixbuf = gdk_pixbuf::Pixbuf::from_stream_at_scale(
        &stream,
        -1,
        PATTERN_RASTER_HEIGHT,
        true,
        gio::Cancellable::NONE,
    )
    .map_err(|e| e.to_string())?;

    let format = if pixbuf.has_alpha() {
        gdk::MemoryFormat::R8g8b8a8
    } else {
        gdk::MemoryFormat::R8g8b8
    };
    Ok(gdk::MemoryTexture::new(
        pixbuf.width(),
        pixbuf.height(),
        format,
        &pixbuf.read_pixel_bytes(),
        pixbuf.rowstride() as usize,
    )
    .upcast())
}

/// Decodes a wallpaper picture; a blurred one is shrunk and blurred once
/// here, so drawing it costs nothing extra.
fn decode_wallpaper(path: &str, blurred: bool) -> Result<gdk::Texture, String> {
    if !blurred {
        return utils::decode_image_from_path_at_size(path, Some(WALLPAPER_MAX_SIDE))
            .map(|texture| texture.upcast())
            .map_err(|e| e.to_string());
    }

    let image = image::ImageReader::open(path)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode()
        .map_err(|e| e.to_string())?
        .thumbnail(BLUR_MAX_SIDE, BLUR_MAX_SIDE)
        .to_rgb8();
    let image = image::imageops::blur(&image, BLUR_SIGMA);
    let (width, height) = image.dimensions();

    Ok(gdk::MemoryTexture::new(
        width as i32,
        height as i32,
        gdk::MemoryFormat::R8g8b8,
        &glib::Bytes::from_owned(image.into_raw()),
        width as usize * 3,
    )
    .upcast())
}

#[cfg(test)]
mod tests {
    use tdlib::enums::BackgroundFill;
    use tdlib::enums::BackgroundType;
    use tdlib::types::BackgroundFillFreeformGradient;
    use tdlib::types::BackgroundFillGradient;
    use tdlib::types::BackgroundFillSolid;
    use tdlib::types::BackgroundTypeChatTheme;
    use tdlib::types::BackgroundTypeFill;
    use tdlib::types::BackgroundTypePattern;
    use tdlib::types::BackgroundTypeWallpaper;

    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01
    }

    #[test]
    fn fills_map_from_tdlib() {
        let solid = BackgroundFill::Solid(BackgroundFillSolid { color: 0xff0000 });
        assert_eq!(Fill::from_td(&solid), Fill::Solid([1.0, 0.0, 0.0]));

        let gradient = BackgroundFill::Gradient(BackgroundFillGradient {
            top_color: 0x0000ff,
            bottom_color: 0x00ff00,
            rotation_angle: 45,
        });
        assert_eq!(
            Fill::from_td(&gradient),
            Fill::Linear {
                top: [0.0, 0.0, 1.0],
                bottom: [0.0, 1.0, 0.0],
                angle: 45,
            }
        );

        let freeform = |colors: Vec<i32>| {
            Fill::from_td(&BackgroundFill::FreeformGradient(
                BackgroundFillFreeformGradient { colors },
            ))
        };
        assert!(matches!(freeform(vec![1, 2, 3]), Fill::Freeform(colors) if colors.len() == 3));
        assert!(
            matches!(freeform(vec![1, 2, 3, 4, 5]), Fill::Freeform(colors) if colors.len() == 4)
        );
        // Malformed colour lists degrade instead of panicking.
        assert!(matches!(freeform(vec![1, 2]), Fill::Linear { .. }));
        assert!(matches!(freeform(vec![1]), Fill::Solid(_)));
        assert!(matches!(freeform(vec![]), Fill::Solid(_)));
    }

    #[test]
    fn types_map_from_tdlib() {
        let fill = BackgroundFill::Solid(BackgroundFillSolid { color: 0 });

        let pattern = BackgroundType::Pattern(BackgroundTypePattern {
            fill: fill.clone(),
            intensity: 40,
            is_inverted: true,
            is_moving: true,
        });
        assert_eq!(
            Look::from_td(&pattern),
            Look::Pattern {
                fill: Fill::Solid([0.0; 3]),
                look: PatternLook {
                    intensity: 0.4,
                    inverted: true,
                },
            }
        );

        assert_eq!(
            Look::from_td(&BackgroundType::Fill(BackgroundTypeFill { fill })),
            Look::Fill(Fill::Solid([0.0; 3]))
        );
        assert_eq!(
            Look::from_td(&BackgroundType::Wallpaper(BackgroundTypeWallpaper {
                is_blurred: true,
                is_moving: false,
            })),
            Look::Wallpaper { blurred: true }
        );
        assert_eq!(
            Look::from_td(&BackgroundType::ChatTheme(BackgroundTypeChatTheme {
                theme_name: "🏠".into(),
            })),
            Look::ChatTheme("🏠".into())
        );
    }

    #[test]
    fn linear_gradient_follows_the_rotation() {
        // 0°: top to bottom.
        let (start, end) = linear_gradient_points(100.0, 200.0, 0);
        assert!(close(start, (50.0, 0.0)) && close(end, (50.0, 200.0)));
        // 90° clockwise: the top colour ends up on the right.
        let (start, end) = linear_gradient_points(100.0, 200.0, 90);
        assert!(close(start, (100.0, 100.0)) && close(end, (0.0, 100.0)));
        // 180°: bottom to top.
        let (start, end) = linear_gradient_points(100.0, 200.0, 180);
        assert!(close(start, (50.0, 200.0)) && close(end, (50.0, 0.0)));
        // 45°: corner to corner of a square.
        let (start, end) = linear_gradient_points(100.0, 100.0, 45);
        assert!(close(start, (100.0, 0.0)) && close(end, (0.0, 100.0)));
        // Full turns and negative angles wrap.
        assert_eq!(
            linear_gradient_points(100.0, 200.0, 360),
            linear_gradient_points(100.0, 200.0, 0)
        );
    }

    #[test]
    fn cover_rect_fills_the_box() {
        // A wide picture in a tall box: full height, cropped sideways.
        assert_eq!(
            cover_rect(100.0, 200.0, 400.0, 200.0),
            (-150.0, 0.0, 400.0, 200.0)
        );
        // A tall picture in a wide box: full width, cropped vertically.
        assert_eq!(
            cover_rect(200.0, 100.0, 100.0, 200.0),
            (0.0, -150.0, 200.0, 400.0)
        );
        assert_eq!(cover_rect(10.0, 20.0, 0.0, 0.0), (0.0, 0.0, 10.0, 20.0));
    }

    #[test]
    fn composed_texture_size_follows_the_scale() {
        // Integer scales: exact device pixels.
        let key = ComposedKey::new(360, 660, 2.0);
        assert_eq!(key.pixel_size(), (720, 1320));
        assert_eq!(key.logical_size(), (360.0, 660.0));

        // A fractional scale rounds up, so the texture maps 1:1 and covers
        // the widget.
        let key = ComposedKey::new(411, 731, 2.5);
        assert_eq!(key.pixel_size(), (1028, 1828));
        let (width, height) = key.logical_size();
        assert!((411.0..412.0).contains(&width) && (731.0..732.0).contains(&height));

        // Never an empty texture, never a broken scale.
        assert_eq!(ComposedKey::new(0, 0, 1.0).pixel_size(), (1, 1));
        assert_eq!(ComposedKey::new(10, 10, f64::NAN).pixel_size(), (10, 10));
        assert_eq!(ComposedKey::new(10, 10, 0.0).pixel_size(), (10, 10));
    }

    #[test]
    fn composed_key_changes_with_size_and_scale() {
        let key = ComposedKey::new(360, 660, 2.0);
        assert_eq!(key, ComposedKey::new(360, 660, 2.0));
        assert_ne!(key, ComposedKey::new(360, 400, 2.0));
        assert_ne!(key, ComposedKey::new(360, 660, 1.75));
    }

    fn picture(id: i64, phase: u32) -> PictureKey {
        PictureKey {
            source: Source::Td {
                id,
                look: String::new(),
            },
            dimming: 0,
            phase,
        }
    }

    #[test]
    fn stale_size_prefers_scale_then_cover_then_area() {
        let wanted = ComposedKey::new(432, 789, 2.0);
        let taller = ComposedKey::new(432, 843, 2.0);
        let window = ComposedKey::new(432, 889, 2.0);
        let smaller = ComposedKey::new(432, 600, 2.0);
        let other_scale = ComposedKey::new(432, 789, 1.0);

        assert_eq!(best_stale(wanted, std::iter::empty()), None);
        // The smallest one that covers the area.
        assert_eq!(
            best_stale(wanted, [window, smaller, taller].into_iter()),
            Some(taller)
        );
        // None covers it: the largest.
        assert_eq!(
            best_stale(window, [smaller, wanted].into_iter()),
            Some(wanted)
        );
        // The same scale first, even when it does not cover.
        assert_eq!(
            best_stale(window, [other_scale, smaller].into_iter()),
            Some(smaller)
        );
        assert_eq!(
            best_stale(wanted, [other_scale].into_iter()),
            Some(other_scale)
        );
    }

    #[test]
    fn stale_texture_is_cropped_or_stretched_to_cover() {
        // Covers the area: drawn as it is (and clipped by the caller).
        assert_eq!(
            stale_draw_size((432.0, 789.0), (432.0, 843.0)),
            (432.0, 843.0)
        );
        // The same size.
        assert_eq!(
            stale_draw_size((432.0, 789.0), (432.0, 789.0)),
            (432.0, 789.0)
        );
        // Too short: scaled up until it covers, keeping its shape.
        let (width, height) = stale_draw_size((432.0, 889.0), (432.0, 800.0));
        assert!((height - 889.0).abs() < 0.01 && width > 432.0);
        assert!((width / height - 432.0 / 800.0).abs() < 0.001);
        // Nothing to scale.
        assert_eq!(stale_draw_size((10.0, 20.0), (0.0, 0.0)), (10.0, 20.0));
    }

    #[test]
    fn pictures_differ_by_source_dimming_and_phase() {
        assert_eq!(picture(1, 0), picture(1, 0));
        assert_ne!(picture(1, 0), picture(2, 0));
        assert_ne!(picture(1, 0), picture(1, 1));
        assert_ne!(
            picture(1, 0),
            PictureKey {
                dimming: 40,
                ..picture(1, 0)
            }
        );
        assert_ne!(
            Source::Builtin { dark: false },
            Source::Builtin { dark: true }
        );
    }

    #[test]
    fn composed_cache_is_bounded_and_keeps_the_recent() {
        let size = ComposedKey::new(1080, 2340, 1.0);
        let cost = composed_cost(size);
        assert_eq!(cost, 1080 * 2340 * 4);
        // "A couple of entries" of a phone screen, not more.
        assert!((2..=4).contains(&(COMPOSED_CACHE_BYTES / cost)));

        let mut cache = utils::texture_cache::LruBytes::<CacheKey, u32>::new(3 * cost);
        let key = |id| CacheKey {
            picture: picture(id, 0),
            size,
        };
        for id in 1..=3 {
            assert!(cache.insert(key(id), id as u32, cost));
        }
        // The first is used again, so the fourth pushes the second out.
        assert_eq!(cache.get(&key(1)), Some(1));
        assert!(cache.insert(key(4), 4, cost));
        let mut ids: Vec<_> = cache
            .keys()
            .map(|key| match key.picture.source {
                Source::Td { id, .. } => id,
                Source::Builtin { .. } => 0,
            })
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, [1, 3, 4]);
    }

    #[test]
    fn built_in_fill_is_a_four_colour_gradient() {
        for dark in [false, true] {
            assert!(matches!(builtin_fill(dark), Fill::Freeform(colors) if colors.len() == 4));
        }
        assert!(builtin_pattern_look(true).inverted);
        assert!(!builtin_pattern_look(false).inverted);
    }
}
