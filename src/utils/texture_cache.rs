//! Bounded caches of decoded textures, shared by every widget that shows a
//! TDLib file (avatars, photos, album cells, card thumbnails).
//!
//! A row asks for a file at the pixel size it shows it in. A hit is free and
//! synchronous, so scrolling back to a row paints without a decode and without
//! a placeholder frame; a miss decodes once on a worker thread, however many
//! rows asked for the same file at the same time. Each pool has a byte budget
//! and evicts least-recently-used textures, so memory stays bounded whatever
//! the scroll distance. A texture that is still shown by a widget outlives its
//! eviction (the widget holds its own reference); the budget bounds what the
//! cache keeps alive *beyond* the screen.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::hash::Hasher;

use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use super::image_decode::Resize;
use super::image_decode::decode_image_from_path_resized;

const MIB: usize = 1024 * 1024;

/// Budget of the avatar pool. A 160×160 avatar costs ~0.18 MiB (see
/// [`texture_cost`]), a 96×96 one ~0.06 MiB: 90 to 250 avatars.
/// Override with `PAPER_PLANE_AVATAR_CACHE_MIB`.
const AVATAR_BUDGET_MIB: usize = 16;
/// Budget of the minithumbnail pool (40×40 px placeholders, ~11 KiB each).
const MINITHUMBNAIL_BUDGET_MIB: usize = 2;

/// An LRU map with a byte budget. Pure bookkeeping: the values are opaque and
/// their cost is whatever the caller says.
#[derive(Debug)]
pub(crate) struct LruBytes<K, V> {
    budget: usize,
    used: usize,
    clock: u64,
    entries: HashMap<K, Slot<V>>,
    /// Use stamp → key, oldest first.
    order: BTreeMap<u64, K>,
}

#[derive(Debug)]
struct Slot<V> {
    value: V,
    bytes: usize,
    stamp: u64,
}

impl<K: Hash + Eq + Clone, V: Clone> LruBytes<K, V> {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            used: 0,
            clock: 0,
            entries: HashMap::new(),
            order: BTreeMap::new(),
        }
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    /// Looks a value up and marks it as the most recently used.
    pub(crate) fn get(&mut self, key: &K) -> Option<V> {
        let stamp = self.tick();
        let slot = self.entries.get_mut(key)?;
        self.order.remove(&slot.stamp);
        slot.stamp = stamp;
        self.order.insert(stamp, key.clone());
        Some(slot.value.clone())
    }

    /// Stores a value of `bytes`, evicting the least recently used ones until
    /// the pool fits its budget again. A value larger than the whole budget is
    /// not kept; returns whether it was.
    pub(crate) fn insert(&mut self, key: K, value: V, bytes: usize) -> bool {
        self.remove(&key);
        if bytes > self.budget {
            return false;
        }
        let stamp = self.tick();
        self.used += bytes;
        self.order.insert(stamp, key.clone());
        self.entries.insert(
            key,
            Slot {
                value,
                bytes,
                stamp,
            },
        );
        self.evict();
        true
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let slot = self.entries.remove(key)?;
        self.order.remove(&slot.stamp);
        self.used -= slot.bytes;
        Some(slot.value)
    }

    fn evict(&mut self) {
        while self.used > self.budget {
            let Some((_, key)) = self.order.pop_first() else {
                break;
            };
            if let Some(slot) = self.entries.remove(&key) {
                self.used -= slot.bytes;
            }
        }
    }

    /// The keys held, in no particular order. Looking does not count as use.
    pub(crate) fn keys(&self) -> impl Iterator<Item = &K> {
        self.entries.keys()
    }

    /// Changes the budget, evicting down to it.
    pub(crate) fn set_budget(&mut self, budget: usize) {
        self.budget = budget;
        self.evict();
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.used = 0;
    }

    #[cfg(test)]
    fn used(&self) -> usize {
        self.used
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }
}

/// Which pool a texture belongs to; the pools have separate budgets so a
/// burst of photos never evicts the avatars of the chat list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Pool {
    Avatars,
    Media,
}

/// Identifies one decoded texture: a TDLib file (ids are per client) at the
/// pixel box it was reduced for. `(0, 0)` is the undecimated image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct TextureKey {
    pub(crate) client_id: i32,
    pub(crate) file_id: i32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl TextureKey {
    pub(crate) fn new(client_id: i32, file_id: i32, target: (i32, i32)) -> Self {
        Self {
            client_id,
            file_id,
            width: target.0.max(0) as u32,
            height: target.1.max(0) as u32,
        }
    }

    fn resize(&self) -> Resize {
        if self.width == 0 || self.height == 0 {
            Resize::None
        } else {
            Resize::Cover(self.width, self.height)
        }
    }
}

/// What a `width × height` texture keeps alive: the decoded pixels (3 bytes
/// each for the usual JPEG, counted as such) plus the RGBA copy the renderer
/// uploads to the GPU and caches for as long as the texture lives.
pub(crate) fn texture_cost(width: i32, height: i32) -> usize {
    const CPU_BYTES_PER_PIXEL: usize = 3;
    const GPU_BYTES_PER_PIXEL: usize = 4;
    width.max(0) as usize * height.max(0) as usize * (CPU_BYTES_PER_PIXEL + GPU_BYTES_PER_PIXEL)
}

/// The media pool budget for a machine with `total_ram` bytes: 32 MiB below
/// 3 GiB, 64 MiB on the 4–6 GB phones (PinePhone Pro, OnePlus 6T), 128 MiB
/// above. `None` (unknown) is treated as a phone.
pub(crate) fn media_budget_for_ram(total_ram: Option<u64>) -> usize {
    const GIB: u64 = 1024 * 1024 * 1024;
    match total_ram {
        Some(ram) if ram < 3 * GIB => 32 * MIB,
        Some(ram) if ram >= 6 * GIB => 128 * MIB,
        Some(_) | None => 64 * MIB,
    }
}

/// `MemTotal` of `/proc/meminfo`, in bytes.
fn parse_mem_total(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|line| line.starts_with("MemTotal:"))?;
    let kib = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(kib * 1024)
}

fn budget_from_env(variable: &str) -> Option<usize> {
    std::env::var(variable)
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()
        .map(|mib| mib * MIB)
}

fn media_budget() -> usize {
    budget_from_env("PAPER_PLANE_TEXTURE_CACHE_MIB").unwrap_or_else(|| {
        let total_ram = std::fs::read_to_string("/proc/meminfo")
            .ok()
            .as_deref()
            .and_then(parse_mem_total);
        media_budget_for_ram(total_ram)
    })
}

type Waiters = Vec<async_channel::Sender<Option<gdk::Texture>>>;

struct State {
    avatars: RefCell<LruBytes<TextureKey, gdk::Texture>>,
    media: RefCell<LruBytes<TextureKey, gdk::Texture>>,
    minithumbnails: RefCell<LruBytes<(u64, usize), gdk::Texture>>,
    /// Decodes in flight, with everyone else who asked for the same texture.
    pending: RefCell<HashMap<(Pool, TextureKey), Waiters>>,
    /// Kept alive for its low-memory signal.
    _memory_monitor: gio::MemoryMonitor,
}

impl State {
    fn pool(&self, pool: Pool) -> &RefCell<LruBytes<TextureKey, gdk::Texture>> {
        match pool {
            Pool::Avatars => &self.avatars,
            Pool::Media => &self.media,
        }
    }
}

thread_local! {
    // Main-thread only: textures are handed to widgets, and the bookkeeping
    // needs no lock this way.
    static STATE: State = State {
        avatars: RefCell::new(LruBytes::new(
            budget_from_env("PAPER_PLANE_AVATAR_CACHE_MIB").unwrap_or(AVATAR_BUDGET_MIB * MIB),
        )),
        media: RefCell::new(LruBytes::new(media_budget())),
        minithumbnails: RefCell::new(LruBytes::new(MINITHUMBNAIL_BUDGET_MIB * MIB)),
        pending: RefCell::default(),
        _memory_monitor: watch_memory_pressure(),
    };
}

/// The cached texture, if there is one. Free and synchronous: call it before
/// showing a placeholder.
pub(crate) fn cached(pool: Pool, key: &TextureKey) -> Option<gdk::Texture> {
    STATE.with(|state| state.pool(pool).borrow_mut().get(key))
}

/// Removes the pending entry when the decode ends or its future is dropped,
/// so nobody waits on a decode that will never report.
struct PendingGuard(Pool, TextureKey);

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let _ = STATE.try_with(|state| state.pending.borrow_mut().remove(&(self.0, self.1)));
    }
}

/// The texture of the file at `path`, reduced to the key's pixel box: from
/// the cache, or decoded once on a worker thread and cached. Concurrent
/// requests for the same key share one decode. `None` when the file cannot be
/// decoded (logged here).
pub(crate) async fn load(pool: Pool, key: TextureKey, path: String) -> Option<gdk::Texture> {
    if let Some(texture) = cached(pool, &key) {
        return Some(texture);
    }
    if path.is_empty() {
        return None;
    }

    let waiter = STATE.with(
        |state| match state.pending.borrow_mut().entry((pool, key)) {
            Entry::Occupied(mut entry) => {
                let (sender, receiver) = async_channel::bounded(1);
                entry.get_mut().push(sender);
                Some(receiver)
            }
            Entry::Vacant(entry) => {
                entry.insert(Vec::new());
                None
            }
        },
    );
    if let Some(waiter) = waiter {
        return waiter.recv().await.ok().flatten();
    }
    let guard = PendingGuard(pool, key);

    let resize = key.resize();
    let texture =
        match gio::spawn_blocking(move || decode_image_from_path_resized(&path, resize)).await {
            Ok(Ok(texture)) => Some(texture.upcast::<gdk::Texture>()),
            Ok(Err(error)) => {
                log::warn!("Failed to decode file {}: {error}", key.file_id);
                None
            }
            Err(_) => {
                log::warn!("Decoder task of file {} failed", key.file_id);
                None
            }
        };

    let waiters = STATE.with(|state| {
        if let Some(texture) = texture.as_ref() {
            let cost = texture_cost(texture.width(), texture.height());
            state
                .pool(pool)
                .borrow_mut()
                .insert(key, texture.clone(), cost);
        }
        state
            .pending
            .borrow_mut()
            .remove(&(pool, key))
            .unwrap_or_default()
    });
    drop(guard);
    for waiter in waiters {
        let _ = waiter.try_send(texture.clone());
    }
    texture
}

/// The inline blurry placeholder of a media (a ~40 px JPEG, under 1 KiB of
/// base64). Decoded once per distinct image and kept in a small LRU, so a row
/// that rebinds or a chat list row that updates does not decode it again. The
/// decode itself stays on the caller's thread: it takes ~0.1 ms, and a
/// placeholder that arrived a frame late would defeat its purpose.
pub(crate) fn minithumbnail(minithumbnail: &tdlib::types::Minithumbnail) -> Option<gdk::Texture> {
    let data = minithumbnail.data.as_str();
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    let key = (hasher.finish(), data.len());

    STATE.with(|state| {
        if let Some(texture) = state.minithumbnails.borrow_mut().get(&key) {
            return Some(texture);
        }
        let _timer = super::stall_stats::scope("minithumbnail.decode");
        let texture =
            gdk::Texture::from_bytes(&glib::Bytes::from_owned(glib::base64_decode(data))).ok()?;
        let cost = texture_cost(texture.width(), texture.height());
        state
            .minithumbnails
            .borrow_mut()
            .insert(key, texture.clone(), cost);
        Some(texture)
    })
}

/// Follows the system's low-memory warnings (the low-memory-monitor
/// service, present on Phosh and GNOME): the first level halves the media
/// pool, the higher ones drop every cached texture. What is on screen stays
/// alive through its widgets; the budget returns with the next session start.
fn watch_memory_pressure() -> gio::MemoryMonitor {
    let monitor = gio::MemoryMonitor::dup_default();
    monitor.connect_low_memory_warning(|_, level| {
        let _ = STATE.try_with(|state| match level {
            gio::MemoryMonitorWarningLevel::Low => {
                let budget = media_budget() / 2;
                state.media.borrow_mut().set_budget(budget);
            }
            _ => {
                state.avatars.borrow_mut().clear();
                state.media.borrow_mut().clear();
                state.minithumbnails.borrow_mut().clear();
            }
        });
    });
    monitor
}

/// Device pixels per logical pixel of the surface a widget is on: fractional
/// where the compositor says so (2.5 on a OnePlus 6T), unlike
/// `scale_factor()`, which rounds up.
pub(crate) fn pixel_scale(widget: &impl IsA<gtk::Widget>) -> f64 {
    let widget = widget.as_ref();
    widget
        .native()
        .and_then(|native| native.surface())
        .map(|surface| surface.scale())
        .filter(|scale| *scale > 0.0)
        .unwrap_or_else(|| f64::from(widget.scale_factor().max(1)))
}

/// The logical size of the window a widget is in: nothing inside it is shown
/// larger. Deterministic for a given window size, which keeps cache keys
/// stable between a row's first map and its later ones. A widget that is not
/// in an allocated window yet gets a generous phone-sized default.
pub(crate) fn viewport_size(widget: &impl IsA<gtk::Widget>) -> (i32, i32) {
    const FALLBACK: (i32, i32) = (480, 960);
    widget
        .as_ref()
        .root()
        .map(|root| (root.width(), root.height()))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .unwrap_or(FALLBACK)
}

/// The pixel box a picture of `source` pixels occupies when it is fitted,
/// whole and never enlarged, inside `bound`: the most a card or preview can
/// show of it in a window of that size. A picture of unknown size is bounded
/// by the width alone.
pub(crate) fn fit_box(source: (i32, i32), bound: (i32, i32)) -> (i32, i32) {
    let (width, height) = source;
    let (bound_width, bound_height) = (bound.0.max(1), bound.1.max(1));
    if width <= 0 || height <= 0 {
        return (bound_width, 1);
    }
    let scale = (f64::from(bound_width) / f64::from(width))
        .min(f64::from(bound_height) / f64::from(height))
        .min(1.0);
    let side = |value: i32| ((f64::from(value) * scale).ceil() as i32).clamp(1, value);
    (side(width), side(height))
}

/// The pixel box a picture of `source` pixels can fill at most in the window
/// of `widget` (see [`fit_box`]).
pub(crate) fn fit_in_viewport(widget: &impl IsA<gtk::Widget>, source: (i32, i32)) -> (i32, i32) {
    let (width, height) = viewport_size(widget);
    let bound = to_pixels((f64::from(width), f64::from(height)), pixel_scale(widget));
    fit_box(source, bound)
}

/// Converts a logical size to device pixels, rounding up.
pub(crate) fn to_pixels(logical: (f64, f64), scale: f64) -> (i32, i32) {
    let side = |value: f64| (value * scale).ceil().max(1.0) as i32;
    (side(logical.0), side(logical.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_least_recently_used_beyond_the_budget() {
        let mut cache = LruBytes::new(100);
        assert!(cache.insert("a", 1, 40));
        assert!(cache.insert("b", 2, 40));
        // Touch "a": "b" is now the oldest.
        assert_eq!(cache.get(&"a"), Some(1));
        assert!(cache.insert("c", 3, 40));

        assert!(cache.contains(&"a"));
        assert!(!cache.contains(&"b"));
        assert!(cache.contains(&"c"));
        assert_eq!(cache.used(), 80);
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn never_exceeds_the_budget() {
        let mut cache = LruBytes::new(1000);
        for key in 0..500u32 {
            cache.insert(key, key, 1 + (key as usize * 37) % 300);
            assert!(cache.used() <= 1000, "over budget after inserting {key}");
        }
        // The survivors are the most recent ones.
        assert!(cache.contains(&499));
        assert!(!cache.contains(&0));
    }

    #[test]
    fn an_oversized_value_is_not_kept_and_evicts_nothing() {
        let mut cache = LruBytes::new(100);
        cache.insert("a", 1, 60);
        assert!(!cache.insert("big", 2, 101));
        assert!(cache.contains(&"a"));
        assert_eq!(cache.used(), 60);
    }

    #[test]
    fn replacing_a_key_accounts_for_the_old_value() {
        let mut cache = LruBytes::new(100);
        cache.insert("a", 1, 60);
        cache.insert("a", 2, 30);
        assert_eq!(cache.used(), 30);
        assert_eq!(cache.get(&"a"), Some(2));
        assert_eq!(cache.remove(&"a"), Some(2));
        assert_eq!(cache.used(), 0);
        assert_eq!(cache.get(&"a"), None);
    }

    #[test]
    fn shrinking_the_budget_evicts_down_to_it() {
        let mut cache = LruBytes::new(100);
        for key in 0..10u32 {
            cache.insert(key, (), 10);
        }
        cache.set_budget(35);
        assert_eq!(cache.used(), 30);
        assert!(cache.contains(&9) && cache.contains(&7) && !cache.contains(&6));
        cache.clear();
        assert_eq!((cache.len(), cache.used()), (0, 0));
    }

    #[test]
    fn budgets_follow_the_device_ram() {
        const GIB: u64 = 1024 * 1024 * 1024;
        assert_eq!(media_budget_for_ram(Some(2 * GIB)), 32 * MIB);
        // A "4 GB" PinePhone Pro reports about 3.8 GiB.
        assert_eq!(media_budget_for_ram(Some(3_900_000_000)), 64 * MIB);
        assert_eq!(media_budget_for_ram(Some(8 * GIB)), 128 * MIB);
        assert_eq!(media_budget_for_ram(None), 64 * MIB);
    }

    #[test]
    fn mem_total_is_read_in_kib() {
        let meminfo = "MemTotal:        3906432 kB\nMemFree:          123456 kB\n";
        assert_eq!(parse_mem_total(meminfo), Some(3_906_432 * 1024));
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
    }

    #[test]
    fn texture_cost_counts_cpu_and_gpu_copies() {
        // A 160×160 avatar: 25 600 px × 7 bytes.
        assert_eq!(texture_cost(160, 160), 179_200);
        assert_eq!(texture_cost(-1, 10), 0);
    }

    #[test]
    fn logical_sizes_round_up_to_device_pixels() {
        assert_eq!(to_pixels((360.0, 270.0), 2.0), (720, 540));
        assert_eq!(to_pixels((262.5, 350.0), 2.5), (657, 875));
        assert_eq!(to_pixels((0.0, 0.0), 2.0), (1, 1));
    }

    #[test]
    fn pictures_are_fitted_in_the_window_and_never_enlarged() {
        // A 1280×960 link preview in a 720×1440 px window.
        assert_eq!(fit_box((1280, 960), (720, 1440)), (720, 540));
        // Tall picture: the height bounds it.
        assert_eq!(fit_box((1000, 4000), (720, 1440)), (360, 1440));
        // Smaller than the window: as it is.
        assert_eq!(fit_box((320, 240), (720, 1440)), (320, 240));
        // Unknown size: bounded by the width alone.
        assert_eq!(fit_box((0, 0), (720, 1440)), (720, 1));
    }

    #[test]
    fn an_unsized_key_decodes_the_whole_image() {
        assert_eq!(TextureKey::new(1, 2, (0, 0)).resize(), Resize::None);
        assert_eq!(
            TextureKey::new(1, 2, (80, 60)).resize(),
            Resize::Cover(80, 60)
        );
    }
}
