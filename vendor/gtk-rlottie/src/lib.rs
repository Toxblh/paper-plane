//! A GTK4 widget that displays a vector Lottie / `.tgs` animation.
//!
//! Unlike a naive "one renderer per widget" design, this crate uses tdesktop's
//! model so that a dense grid of animated stickers/emoji stays smooth:
//!
//! * **One shared render worker thread** for the whole process (not one OS thread
//!   per widget). It owns the parsed `rlottie` animations (an LRU, so memory is
//!   bounded) and rasterizes frames on request.
//! * **One process-wide frame cache** keyed by `(animation, frame, pixel-size)`,
//!   holding `GdkTexture`s that are *shared* across every widget showing the same
//!   sticker at the same size — so a frame is rasterized and uploaded to the GPU
//!   only once, no matter how many cells display it, and stays cached (byte-bounded
//!   LRU) rather than being dropped 1 s after a cell scrolls off.
//!
//! * **No idle wake-ups.** A widget holds a frame-clock tick callback only while it
//!   is playing, mapped and its toplevel is not suspended; a paused, finished or
//!   off-screen animation costs nothing.
//!
//! Tuning knobs for small devices: [`set_frame_cache_budget`], [`set_default_max_fps`]
//! and the per-widget `max-fps` property. Their defaults keep the stock behaviour
//! (96 MiB, no frame-rate cap).

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::hash::Hash;
use std::hash::Hasher;
use std::io::Read;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;

use flate2::read::GzDecoder;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

/// Identifies a parsed animation (a hash of its file path).
type AnimId = u64;

/// Opaque identifier for a parsed animation (a hash of its file path). Cheap to copy.
pub type AnimationId = AnimId;

/// Metadata for an animation, obtained via [`load_meta`].
#[derive(Clone, Copy, Debug)]
pub struct AnimationMeta {
    pub id: AnimationId,
    pub total_frames: usize,
    pub framerate: f64,
    pub default_size: (i32, i32),
}

/// Identifies one rasterized frame: `(animation, frame index, width, height)` in
/// device pixels.
type FrameKey = (AnimId, usize, i32, i32);

/// Default byte budget for the shared frame-texture cache (96 MiB). Bounds memory
/// across all animations and sizes regardless of how many are on screen.
pub const DEFAULT_FRAME_CACHE_BUDGET: usize = 96 * 1024 * 1024;

static FRAME_CACHE_BUDGET: AtomicUsize = AtomicUsize::new(DEFAULT_FRAME_CACHE_BUDGET);

/// Process-wide frame-rate cap as `f64` bits; `0.0` means uncapped.
static DEFAULT_MAX_FPS: AtomicU64 = AtomicU64::new(0);

/// The byte budget of the shared frame-texture cache.
pub fn frame_cache_budget() -> usize {
    FRAME_CACHE_BUDGET.load(Ordering::Relaxed)
}

/// Sets the byte budget of the shared frame-texture cache and evicts the least
/// recently used frames down to it. Call from the main thread (the cache lives
/// there). A phone with 3–4 GiB of RAM wants about 32 MiB.
pub fn set_frame_cache_budget(bytes: usize) {
    FRAME_CACHE_BUDGET.store(bytes, Ordering::Relaxed);
    FRAME_CACHE.with(|cache| cache.borrow_mut().frames.trim(bytes));
}

/// The process-wide frame-rate cap applied to every [`Animation`] whose own
/// `max-fps` is `0`. `0.0` (the default) means uncapped.
pub fn default_max_fps() -> f64 {
    f64::from_bits(DEFAULT_MAX_FPS.load(Ordering::Relaxed))
}

/// Sets the process-wide frame-rate cap (see [`default_max_fps`]); `0.0` or a
/// negative value removes it. 30 halves the rasterization of 60 fps stickers.
pub fn set_default_max_fps(max_fps: f64) {
    let max_fps = if max_fps > 0.0 { max_fps } else { 0.0 };
    DEFAULT_MAX_FPS.store(max_fps.to_bits(), Ordering::Relaxed);
}

/// How many source frames one shown frame spans when an animation authored at
/// `framerate` is capped to `max_fps`: playback shows frames `0, step, 2·step, …`.
/// `1` when there is no cap or the animation is not faster than the cap. Callers
/// that drive [`request_frame`] themselves can quantize with it to share cache
/// entries with [`Animation`] widgets.
pub fn frame_step(framerate: f64, max_fps: f64) -> usize {
    if max_fps <= 0.0 || framerate <= max_fps {
        return 1;
    }
    // The tolerance keeps 59.94 fps at a step of 2 for a 30 fps cap.
    ((framerate / max_fps) - 0.01).ceil().max(1.0) as usize
}

/// How many parsed `rlottie` animations the worker keeps at once.
const MAX_LOADED_ANIMATIONS: usize = 256;

#[derive(Clone, Copy)]
struct Meta {
    totalframe: usize,
    framerate: f64,
    default_size: (i32, i32),
}

/// A command for the shared render worker.
enum Command {
    Load {
        id: AnimId,
        file: gio::File,
        reply: async_channel::Sender<Option<Meta>>,
    },
    Render {
        id: AnimId,
        file: gio::File,
        frame: usize,
        width: i32,
        height: i32,
        reply: async_channel::Sender<gdk::MemoryTexture>,
    },
}

/// Size of the render worker pool. Each worker owns its own parsed-animation cache
/// and handles a fixed shard of animation ids (`id % RENDER_WORKERS`), so any given
/// animation is parsed once but different stickers rasterize in parallel — otherwise
/// a wall of animated emoji serializes behind one thread on the first loop.
const RENDER_WORKERS: usize = 4;

/// The worker responsible for `id` (each id is handled by exactly one worker, so it
/// is parsed a single time).
fn worker(id: AnimId) -> &'static async_channel::Sender<Command> {
    static WORKERS: OnceLock<Vec<async_channel::Sender<Command>>> = OnceLock::new();
    let workers = WORKERS.get_or_init(|| {
        (0..RENDER_WORKERS)
            .map(|i| {
                let (tx, rx) = async_channel::unbounded::<Command>();
                std::thread::Builder::new()
                    .name(format!("lottie-renderer-{i}"))
                    .spawn(move || run_worker(rx))
                    .expect("failed to spawn lottie render worker");
                tx
            })
            .collect()
    });
    &workers[(id as usize) % RENDER_WORKERS]
}

fn run_worker(rx: async_channel::Receiver<Command>) {
    // LRU of parsed animations, owned solely by this thread (rlottie::Animation is
    // not Send). Re-parsed transparently if evicted.
    let mut animations: HashMap<AnimId, rlottie::Animation> = HashMap::new();
    let mut order: VecDeque<AnimId> = VecDeque::new();

    while let Ok(command) = rx.recv_blocking() {
        match command {
            Command::Load { id, file, reply } => {
                let meta =
                    load_animation(&mut animations, &mut order, id, &file).map(|a| meta_of(a));
                let _ = reply.send_blocking(meta);
            }
            Command::Render {
                id,
                file,
                frame,
                width,
                height,
                reply,
            } => {
                if width <= 0 || height <= 0 {
                    continue;
                }
                if let Some(animation) = load_animation(&mut animations, &mut order, id, &file) {
                    let size = rlottie::Size::new(width as usize, height as usize);
                    let mut surface = rlottie::Surface::new(size);
                    animation.render(frame, &mut surface);
                    let data = glib::Bytes::from_owned(surface);
                    let texture = gdk::MemoryTexture::new(
                        width,
                        height,
                        gdk::MemoryFormat::B8g8r8a8,
                        &data,
                        width as usize * 4,
                    );
                    let _ = reply.send_blocking(texture);
                }
            }
        }
    }
}

/// Returns the parsed animation for `id`, parsing (and LRU-inserting) it if needed.
fn load_animation<'a>(
    animations: &'a mut HashMap<AnimId, rlottie::Animation>,
    order: &mut VecDeque<AnimId>,
    id: AnimId,
    file: &gio::File,
) -> Option<&'a mut rlottie::Animation> {
    if let std::collections::hash_map::Entry::Vacant(entry) = animations.entry(id) {
        let animation = parse_animation(file)?;
        entry.insert(animation);
        order.push_back(id);
        while order.len() > MAX_LOADED_ANIMATIONS {
            if let Some(evicted) = order.pop_front() {
                animations.remove(&evicted);
            }
        }
    } else if let Some(pos) = order.iter().position(|other| *other == id) {
        order.remove(pos);
        order.push_back(id);
    }
    animations.get_mut(&id)
}

fn parse_animation(file: &gio::File) -> Option<rlottie::Animation> {
    let path = file.path()?;
    let cache_key = path.file_name()?.to_str()?.to_owned();

    // Plain JSON lottie files load directly.
    if let Some(animation) = rlottie::Animation::from_file(&path) {
        return Some(animation);
    }

    // `.tgs` files are gzip-compressed lottie JSON.
    let data = file.load_contents(gio::Cancellable::NONE).ok()?.0;
    let mut decoder = GzDecoder::new(&*data);
    let mut json = String::new();
    decoder.read_to_string(&mut json).ok()?;
    rlottie::Animation::from_data(json, cache_key, "")
}

fn meta_of(animation: &rlottie::Animation) -> Meta {
    let size = animation.size();
    Meta {
        totalframe: animation.totalframe(),
        framerate: animation.framerate(),
        default_size: (size.width as i32, size.height as i32),
    }
}

/// The stable id for an animation loaded from `file` (a hash of its path).
pub fn animation_id(file: &gio::File) -> AnimationId {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match file.path() {
        Some(path) => path.hash(&mut hasher),
        None => file.uri().hash(&mut hasher),
    }
    hasher.finish()
}

// ---------------------------------------------------------------------------
// Shared, main-thread frame cache with per-frame render coalescing.
// ---------------------------------------------------------------------------

type FrameNotify = Box<dyn FnOnce(&gdk::MemoryTexture)>;

/// A byte-bounded least-recently-used map of rasterized frames. Recency is a
/// monotonically increasing stamp, so a lookup costs `O(log n)` however many
/// frames are held (a small-emoji cache holds thousands).
struct Lru<T> {
    map: HashMap<FrameKey, (T, u64)>,
    order: BTreeMap<u64, FrameKey>,
    next_stamp: u64,
    bytes: usize,
}

impl<T> Default for Lru<T> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
            order: BTreeMap::new(),
            next_stamp: 0,
            bytes: 0,
        }
    }
}

impl<T: Clone> Lru<T> {
    fn len(&self) -> usize {
        self.map.len()
    }

    fn contains(&self, key: &FrameKey) -> bool {
        self.map.contains_key(key)
    }

    fn get(&mut self, key: &FrameKey) -> Option<T> {
        let (value, stamp) = self.map.get_mut(key)?;
        self.order.remove(stamp);
        *stamp = self.next_stamp;
        self.next_stamp += 1;
        self.order.insert(*stamp, *key);
        Some(value.clone())
    }

    fn insert(&mut self, key: FrameKey, value: T, budget: usize) {
        let stamp = self.next_stamp;
        self.next_stamp += 1;
        match self.map.insert(key, (value, stamp)) {
            Some((_, old_stamp)) => {
                self.order.remove(&old_stamp);
            }
            None => self.bytes += frame_bytes(&key),
        }
        self.order.insert(stamp, key);
        self.trim(budget);
    }

    /// Evicts least recently used entries until at most `budget` bytes are held;
    /// the most recent entry always stays.
    fn trim(&mut self, budget: usize) {
        while self.bytes > budget && self.order.len() > 1 {
            let Some((_, evicted)) = self.order.pop_first() else {
                break;
            };
            if self.map.remove(&evicted).is_some() {
                self.bytes = self.bytes.saturating_sub(frame_bytes(&evicted));
            }
        }
    }
}

#[derive(Default)]
struct FrameCache {
    frames: Lru<gdk::MemoryTexture>,
    /// Callers waiting for an in-flight render, keyed by frame. The first waiter
    /// initiates the render; the rest just get notified.
    pending: HashMap<FrameKey, Vec<FrameNotify>>,
}

thread_local! {
    static FRAME_CACHE: RefCell<FrameCache> = RefCell::new(FrameCache::default());
}

static CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

/// `(hits, misses, entries, bytes)` for the shared frame-texture cache.
pub fn frame_cache_stats() -> (u64, u64, usize, usize) {
    FRAME_CACHE.with(|cache| {
        let cache = cache.borrow();
        (
            CACHE_HITS.load(Ordering::Relaxed),
            CACHE_MISSES.load(Ordering::Relaxed),
            cache.frames.len(),
            cache.frames.bytes,
        )
    })
}

fn frame_bytes(key: &FrameKey) -> usize {
    (key.2.max(0) as usize) * (key.3.max(0) as usize) * 4
}

impl FrameCache {
    fn get(&mut self, key: &FrameKey) -> Option<gdk::MemoryTexture> {
        self.frames.get(key)
    }

    fn insert(&mut self, key: FrameKey, texture: gdk::MemoryTexture) {
        self.frames.insert(key, texture, frame_cache_budget());
    }
}

/// Whether `key` is in the shared cache, without touching its LRU position.
fn is_cached(key: &FrameKey) -> bool {
    FRAME_CACHE.with(|cache| cache.borrow().frames.contains(key))
}

/// Returns `(id, frame, width, height)`'s texture from the shared cache if present,
/// touching its LRU position. Cheap enough to call from `snapshot`/tick. `width` and
/// `height` are device pixels.
pub fn cached_frame(
    id: AnimationId,
    frame: usize,
    width: i32,
    height: i32,
) -> Option<gdk::MemoryTexture> {
    FRAME_CACHE.with(|cache| cache.borrow_mut().get(&(id, frame, width, height)))
}

/// Requests the texture for `(id, frame, width, height)`. If cached, returns it and
/// does **not** call `notify`. Otherwise schedules a render (coalesced across all
/// callers waiting for the same frame) and invokes `notify(&texture)` on the main
/// thread once it lands. `file` lets the worker re-parse the animation if it was
/// evicted from its LRU.
pub fn request_frame(
    id: AnimationId,
    file: &gio::File,
    frame: usize,
    width: i32,
    height: i32,
    notify: impl FnOnce(&gdk::MemoryTexture) + 'static,
) -> Option<gdk::MemoryTexture> {
    let key = (id, frame, width, height);
    if let Some(texture) = FRAME_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        CACHE_HITS.fetch_add(1, Ordering::Relaxed);
        return Some(texture);
    }

    let initiate = FRAME_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let waiters = cache.pending.entry(key).or_default();
        waiters.push(Box::new(notify));
        waiters.len() == 1
    });
    if initiate {
        CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
    if !initiate {
        return None;
    }

    let (reply_tx, reply_rx) = async_channel::bounded(1);
    let sent = worker(id).send_blocking(Command::Render {
        id,
        file: file.clone(),
        frame,
        width,
        height,
        reply: reply_tx,
    });
    if sent.is_err() {
        FRAME_CACHE.with(|cache| {
            cache.borrow_mut().pending.remove(&key);
        });
        return None;
    }

    glib::spawn_future_local(async move {
        let result = reply_rx.recv().await;
        let (texture, waiters) = FRAME_CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            let waiters = cache.pending.remove(&key).unwrap_or_default();
            let texture = result.ok();
            if let Some(texture) = &texture {
                cache.insert(key, texture.clone());
            }
            (texture, waiters)
        });
        if let Some(texture) = texture {
            for notify in waiters {
                notify(&texture);
            }
        }
    });

    None
}

/// Asynchronously loads an animation's metadata via the shared worker. `callback`
/// runs on the main thread; `None` means the file could not be parsed.
pub fn load_meta(file: gio::File, callback: impl FnOnce(Option<AnimationMeta>) + 'static) {
    let id = animation_id(&file);
    let (reply_tx, reply_rx) = async_channel::bounded(1);
    if worker(id)
        .send_blocking(Command::Load {
            id,
            file,
            reply: reply_tx,
        })
        .is_err()
    {
        callback(None);
        return;
    }
    glib::spawn_future_local(async move {
        let meta = reply_rx
            .recv()
            .await
            .ok()
            .flatten()
            .map(|meta| AnimationMeta {
                id,
                total_frames: meta.totalframe,
                framerate: meta.framerate,
                default_size: meta.default_size,
            });
        callback(meta);
    });
}

/// Decrements the owning widget's in-flight render count when the notify closure
/// that holds it is dropped, whether or not the render succeeded.
struct InFlight(glib::WeakRef<Animation>);

impl InFlight {
    fn new(animation: &Animation) -> Self {
        let imp = animation.imp();
        imp.in_flight.set(imp.in_flight.get() + 1);
        Self(animation.downgrade())
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if let Some(animation) = self.0.upgrade() {
            let imp = animation.imp();
            imp.in_flight.set(imp.in_flight.get().saturating_sub(1));
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Animation {
        pub(super) id: Cell<AnimId>,
        pub(super) file: RefCell<Option<gio::File>>,

        /// Monotonic time (µs) that maps to playback position 0, set on play.
        pub(super) frame_start: Cell<i64>,
        pub(super) frame_num: Cell<usize>,
        pub(super) totalframe: Cell<usize>,
        pub(super) framerate: Cell<f64>,
        pub(super) default_size: Cell<(i32, i32)>,
        /// Logical draw size (before scale factor), tracked from allocation.
        pub(super) size: Cell<(f64, f64)>,
        /// The frame texture to blit on the next snapshot.
        pub(super) current: RefCell<Option<gdk::MemoryTexture>>,

        pub(super) loop_: Cell<bool>,
        pub(super) playing: Cell<bool>,
        pub(super) reversed: Cell<bool>,
        pub(super) use_cache: Cell<bool>,
        /// Per-widget frame-rate cap; `0` defers to [`default_max_fps`].
        pub(super) max_fps: Cell<f64>,

        /// The installed tick callback. Present only while the animation is
        /// playing, mapped and its toplevel is not suspended, so an idle widget
        /// does not keep the frame clock running.
        pub(super) tick_id: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) in_tick: Cell<bool>,
        /// Monotonic time (µs) at which ticking stopped while playing; playback
        /// is shifted by the idle time when ticking resumes.
        pub(super) paused_at: Cell<Option<i64>>,
        /// Renders requested by this widget that have not landed yet.
        pub(super) in_flight: Cell<u32>,
        pub(super) suspended: Cell<bool>,
        pub(super) root_watch: RefCell<Option<(glib::WeakRef<gtk::Window>, glib::SignalHandlerId)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Animation {
        const NAME: &'static str = "LottieAnimation";
        type Type = super::Animation;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Animation {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecBoolean::builder("loop").build(),
                    glib::ParamSpecBoolean::builder("playing").build(),
                    glib::ParamSpecDouble::builder("progress")
                        .minimum(0.0)
                        .maximum(1.0)
                        .build(),
                    glib::ParamSpecBoolean::builder("reversed").build(),
                    glib::ParamSpecBoolean::builder("use-cache").build(),
                    glib::ParamSpecDouble::builder("max-fps")
                        .minimum(0.0)
                        .default_value(0.0)
                        .build(),
                ]
            })
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "loop" => self.loop_.get().to_value(),
                "playing" => self.playing.get().to_value(),
                "progress" => {
                    let total = self.totalframe.get().max(1);
                    (self.frame_num.get() as f64 / (total.max(2) - 1) as f64).to_value()
                }
                "reversed" => self.reversed.get().to_value(),
                "use-cache" => self.use_cache.get().to_value(),
                "max-fps" => self.max_fps.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            let obj = self.obj();
            match pspec.name() {
                "loop" => self.loop_.set(value.get().unwrap()),
                "playing" => {
                    let playing: bool = value.get().unwrap();
                    self.playing.set(playing);
                    if playing {
                        // Anchor position 0 so playback resumes from the current frame.
                        obj.anchor();
                    }
                    obj.sync_tick();
                    obj.queue_draw();
                }
                "progress" => {
                    let progress: f64 = value.get().unwrap();
                    let total = self.totalframe.get().max(2);
                    let frame_num = ((total - 1) as f64 * progress) as usize;
                    obj.show_frame(frame_num, true);
                    if self.playing.get() {
                        obj.anchor();
                    }
                }
                "reversed" => self.reversed.set(value.get().unwrap()),
                "use-cache" => self.use_cache.set(value.get().unwrap()),
                "max-fps" => self.max_fps.set(value.get().unwrap()),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            // A frame rasterized for another scale would be blurry or oversized.
            self.obj().connect_scale_factor_notify(|obj| obj.refresh_frame());
        }

        fn dispose(&self) {
            self.obj().unwatch_root();
        }
    }

    impl WidgetImpl for Animation {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let Some((draw_width, draw_height)) = widget.fit_size(widget.width(), widget.height())
            else {
                return;
            };
            if let Some(texture) = &*self.current.borrow() {
                texture.snapshot(snapshot, draw_width, draw_height);
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let widget = self.obj();
            if widget.update_draw_size(width, height) {
                widget.refresh_frame();
            }
        }

        fn map(&self) {
            self.parent_map();
            let widget = self.obj();
            widget.watch_root();
            widget.sync_tick();
        }

        fn unmap(&self) {
            self.parent_unmap();
            let widget = self.obj();
            widget.unwatch_root();
            widget.sync_tick();
        }

        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (default_width, default_height) = self.default_size.get();
            let aspect_ratio = if default_height > 0 {
                default_width as f64 / default_height as f64
            } else {
                1.0
            };

            if for_size < 0 {
                return match orientation {
                    gtk::Orientation::Horizontal => (0, default_width.max(0), -1, -1),
                    _ => (0, default_height.max(0), -1, -1),
                };
            }

            match orientation {
                gtk::Orientation::Vertical => (0, (for_size as f64 * aspect_ratio) as i32, -1, -1),
                _ => (0, (for_size as f64 / aspect_ratio) as i32, -1, -1),
            }
        }
    }
}

glib::wrapper! {
    /// Widget that displays a vector Lottie animation.
    pub struct Animation(ObjectSubclass<imp::Animation>)
        @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Animation {
    /// Whether the frame clock has anything to do for this widget right now.
    fn should_tick(&self) -> bool {
        let imp = self.imp();
        imp.playing.get() && imp.totalframe.get() > 0 && !imp.suspended.get() && self.is_mapped()
    }

    /// Installs or removes the tick callback so that it exists exactly while
    /// [`Self::should_tick`] holds. Called on every state change that feeds it.
    fn sync_tick(&self) {
        let imp = self.imp();
        let want = self.should_tick();
        let ticking = imp.tick_id.borrow().is_some();
        if want && !ticking {
            if let Some(paused_at) = imp.paused_at.take() {
                let idle = (glib::monotonic_time() - paused_at).max(0);
                imp.frame_start.set(imp.frame_start.get() + idle);
            }
            let id = self.add_tick_callback(Self::tick);
            imp.tick_id.replace(Some(id));
        } else if !want && ticking && !imp.in_tick.get() {
            // Inside the callback itself the removal happens by returning `Break`.
            let id = imp.tick_id.take();
            if let Some(id) = id {
                id.remove();
            }
            imp.paused_at.set(Some(glib::monotonic_time()));
        }
    }

    fn tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
        let imp = self.imp();
        if self.should_tick() {
            imp.in_tick.set(true);
            self.advance(clock.frame_time());
            imp.in_tick.set(false);
        }
        if self.should_tick() {
            glib::ControlFlow::Continue
        } else {
            imp.tick_id.take();
            imp.paused_at.set(Some(glib::monotonic_time()));
            glib::ControlFlow::Break
        }
    }

    /// Moves playback to the frame that `frame_time` maps to.
    fn advance(&self, frame_time: i64) {
        let imp = self.imp();
        let totalframe = imp.totalframe.get();
        if totalframe == 0 {
            return;
        }
        let last = totalframe - 1;
        let fps = imp.framerate.get().max(1.0);
        let elapsed_us = (frame_time - imp.frame_start.get()).max(0);
        let elapsed_frames = (elapsed_us as f64 / 1_000_000.0 * fps) as i64;

        // A one-shot ends on its last frame even when the clock skipped past it
        // (a dropped frame or the fps cap must not make it wrap around and replay).
        let finished = !imp.loop_.get() && elapsed_frames >= last as i64;
        let position = if finished {
            last
        } else {
            let position = elapsed_frames.rem_euclid(totalframe as i64) as usize;
            position - position % frame_step(fps, self.effective_max_fps())
        };
        let target = if imp.reversed.get() {
            last - position
        } else {
            position
        };

        if target != imp.frame_num.get() || imp.current.borrow().is_none() {
            self.show_frame(target, finished);
        }
        if finished {
            self.pause();
        }
    }

    /// Anchors the playback clock so that it continues from the current frame; a
    /// one-shot that already reached its end starts over.
    fn anchor(&self) {
        let imp = self.imp();
        let totalframe = imp.totalframe.get();
        let mut position = imp.frame_num.get();
        if totalframe > 0 {
            let last = totalframe - 1;
            if imp.reversed.get() {
                position = last.saturating_sub(position);
            }
            if !imp.loop_.get() && position >= last {
                position = 0;
            }
        }
        let fps = imp.framerate.get().max(1.0);
        let now = glib::monotonic_time();
        let offset = (position as f64 / fps * 1_000_000.0) as i64;
        imp.frame_start.set(now - offset);
        let ticking = imp.tick_id.borrow().is_some();
        imp.paused_at.set((!ticking).then_some(now));
    }

    fn effective_max_fps(&self) -> f64 {
        let max_fps = self.imp().max_fps.get();
        if max_fps > 0.0 {
            max_fps
        } else {
            default_max_fps()
        }
    }

    /// The aspect-fit logical draw size inside a `width`×`height` allocation.
    fn fit_size(&self, width: i32, height: i32) -> Option<(f64, f64)> {
        let (default_width, default_height) = self.imp().default_size.get();
        if width <= 0 || height <= 0 || default_width <= 0 || default_height <= 0 {
            return None;
        }
        let aspect_ratio = default_width as f64 / default_height as f64;
        let widget_aspect_ratio = width as f64 / height as f64;
        Some(if aspect_ratio < widget_aspect_ratio {
            (height as f64 * aspect_ratio, height as f64)
        } else {
            (width as f64, width as f64 / aspect_ratio)
        })
    }

    /// Records the draw size for an allocation; `true` when it changed.
    fn update_draw_size(&self, width: i32, height: i32) -> bool {
        let Some(size) = self.fit_size(width, height) else {
            return false;
        };
        self.imp().size.replace(size) != size
    }

    /// Re-requests the current frame, e.g. after the pixel size changed.
    fn refresh_frame(&self) {
        if self.imp().totalframe.get() > 0 {
            self.show_frame(self.imp().frame_num.get(), true);
        }
    }

    /// Applies `frame_num` as the current frame, pulling its texture from the shared
    /// cache (or rendering it once, shared across all widgets showing it).
    ///
    /// Unless `force` is set, a frame that is not cached yet is skipped while an
    /// earlier render of this widget is still in flight: when the renderer is slower
    /// than playback, frames are dropped instead of queueing up behind each other.
    fn show_frame(&self, frame_num: usize, force: bool) {
        let imp = self.imp();

        let (logical_width, logical_height) = imp.size.get();
        let scale = self.scale_factor().max(1) as f64;
        let width = (logical_width * scale).round() as i32;
        let height = (logical_height * scale).round() as i32;
        let file = imp.file.borrow().clone();
        let Some(file) = file.filter(|_| width > 0 && height > 0) else {
            imp.frame_num.set(frame_num);
            return;
        };

        let id = imp.id.get();
        if !force && imp.in_flight.get() > 0 && !is_cached(&(id, frame_num, width, height)) {
            return;
        }
        imp.frame_num.set(frame_num);

        let guard = InFlight::new(self);
        if let Some(texture) = request_frame(id, &file, frame_num, width, height, move |texture| {
            if let Some(obj) = guard.0.upgrade() {
                // A forced request may have moved on while this one rendered.
                let stale = obj.imp().frame_num.get() != frame_num
                    && obj.imp().current.borrow().is_some();
                if !stale {
                    obj.set_current(texture.clone());
                }
            }
        }) {
            self.set_current(texture);
        }
    }

    fn set_current(&self, texture: gdk::MemoryTexture) {
        self.imp().current.replace(Some(texture));
        self.queue_draw();
    }

    /// Follows the toplevel's `suspended` state while mapped, so a window that is
    /// minimized, fully covered or on a blanked screen does no animation work.
    fn watch_root(&self) {
        self.unwatch_root();
        let imp = self.imp();
        let Some(window) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };
        imp.suspended.set(window.is_suspended());
        let id = window.connect_suspended_notify(glib::clone!(
            #[weak(rename_to = obj)]
            self,
            move |window| {
                obj.imp().suspended.set(window.is_suspended());
                obj.sync_tick();
            }
        ));
        imp.root_watch.replace(Some((window.downgrade(), id)));
    }

    fn unwatch_root(&self) {
        let imp = self.imp();
        let watch = imp.root_watch.take();
        if let Some((window, id)) = watch {
            if let Some(window) = window.upgrade() {
                window.disconnect(id);
            }
        }
        imp.suspended.set(false);
    }

    /// Loads an animation from a file, asynchronously fetching its metadata.
    pub fn open(&self, file: gio::File) {
        let id = animation_id(&file);
        self.imp().id.set(id);
        self.imp().file.replace(Some(file.clone()));

        load_meta(
            file,
            glib::clone!(
                #[weak(rename_to = obj)]
                self,
                move |meta| {
                    if let Some(meta) = meta {
                        let imp = obj.imp();
                        imp.frame_num.set(0);
                        imp.totalframe.set(meta.total_frames);
                        imp.framerate.set(meta.framerate.max(1.0));
                        imp.default_size.set(meta.default_size);
                        // Rasterize at the allocated size; before the first
                        // allocation nothing is rendered (`size_allocate` asks
                        // for the frame once the size is known).
                        imp.size.set((0.0, 0.0));
                        obj.update_draw_size(obj.width(), obj.height());
                        if imp.playing.get() {
                            obj.anchor();
                        }
                        obj.show_frame(0, true);
                        obj.queue_resize();
                        obj.sync_tick();
                    }
                }
            ),
        );
    }

    /// Creates an animation from a JSON or `.tgs` file.
    pub fn from_file(file: &impl IsA<gio::File>) -> Self {
        let obj: Self = glib::Object::new();
        obj.open(file.to_owned().upcast());
        obj
    }

    /// Creates an animation from a JSON or `.tgs` file at the given path.
    pub fn from_filename(path: &str) -> Self {
        Self::from_file(&gio::File::for_path(path))
    }

    /// Whether the animation caches rasterized frames (always true now — kept for
    /// API compatibility).
    pub fn use_cache(&self, value: bool) {
        self.set_property("use-cache", value);
    }

    /// See [`Animation::use_cache`].
    pub fn set_use_cache(&self, value: bool) {
        self.set_property("use-cache", value);
    }

    /// Whether frames play in reverse order.
    pub fn is_reversed(&self) -> bool {
        self.property("reversed")
    }

    /// Sets reversed or default frame order.
    pub fn set_reversed(&self, value: bool) {
        self.set_property("reversed", value);
    }

    /// Returns the current progress in `0.0..=1.0`.
    pub fn progress(&self) -> f64 {
        self.property("progress")
    }

    /// Sets the current progress in `0.0..=1.0`.
    pub fn set_progress(&self, value: f64) {
        self.set_property("progress", value);
    }

    /// Returns whether the animation is currently playing.
    pub fn is_playing(&self) -> bool {
        self.imp().playing.get()
    }

    /// Plays the animation. A one-shot that already reached its last frame starts
    /// over from the first one.
    pub fn play(&self) {
        if !self.is_playing() {
            self.set_property("playing", true);
        }
    }

    /// Pauses the animation, keeping the last frame on screen. Does nothing (and
    /// does not notify `playing`) when it is not playing.
    pub fn pause(&self) {
        if self.is_playing() {
            self.set_property("playing", false);
        }
    }

    /// Returns whether the animation loops.
    pub fn is_loop(&self) -> bool {
        self.property("loop")
    }

    /// Sets whether the animation loops.
    pub fn set_loop(&self, loop_: bool) {
        self.set_property("loop", loop_);
    }

    /// The frame-rate cap of this widget in frames per second; `0` means that the
    /// process-wide [`default_max_fps`] applies.
    pub fn max_fps(&self) -> f64 {
        self.imp().max_fps.get()
    }

    /// Caps how many distinct frames per second this widget shows. An animation
    /// authored at a higher rate then plays every n-th frame (60 fps capped to 30
    /// rasterizes half the frames). `0` defers to [`default_max_fps`].
    pub fn set_max_fps(&self, max_fps: f64) {
        self.set_property("max-fps", max_fps.max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_step_caps_only_faster_animations() {
        assert_eq!(frame_step(60.0, 0.0), 1);
        assert_eq!(frame_step(30.0, 30.0), 1);
        assert_eq!(frame_step(24.0, 30.0), 1);
        assert_eq!(frame_step(60.0, 30.0), 2);
        assert_eq!(frame_step(60.0, 20.0), 3);
        assert_eq!(frame_step(60.0, 25.0), 3);
        assert_eq!(frame_step(59.94, 30.0), 2);
    }

    #[test]
    fn lru_evicts_least_recently_used_within_budget() {
        let mut lru = Lru::<u32>::default();
        let key = |frame| (1, frame, 10, 10);
        for frame in 0..4 {
            lru.insert(key(frame), frame as u32, 1600);
        }
        assert_eq!(lru.bytes, 1600);
        // Touch frame 0 so that frame 1 is the oldest.
        assert_eq!(lru.get(&key(0)), Some(0));
        lru.insert(key(4), 4, 1600);
        assert_eq!(lru.bytes, 1600);
        assert!(lru.contains(&key(0)));
        assert!(!lru.contains(&key(1)));
        assert_eq!(lru.len(), 4);

        lru.trim(400);
        assert_eq!(lru.len(), 1);
        assert!(lru.contains(&key(4)));
        // One entry always survives, even over budget.
        lru.trim(0);
        assert_eq!(lru.len(), 1);
    }

    #[test]
    fn lru_reinsert_does_not_double_count() {
        let mut lru = Lru::<u32>::default();
        lru.insert((1, 0, 10, 10), 1, 4096);
        lru.insert((1, 0, 10, 10), 2, 4096);
        assert_eq!(lru.bytes, 400);
        assert_eq!(lru.get(&(1, 0, 10, 10)), Some(2));
    }
}
