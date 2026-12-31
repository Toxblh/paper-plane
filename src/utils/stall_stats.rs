//! What the main thread was doing while the main loop did not turn, in the
//! log, for a device nobody can look at (see [`super::frame_stats`], which
//! says *that* frames were late; this says *why*).
//!
//! Off by default and free then: no source, no thread, no signal handler.
//! Switched on by `PAPER_PLANE_STALL_STATS=1` in the environment, or at run
//! time by the `stall-stats` application action (Devel builds only):
//!
//! ```sh
//! gdbus call --session --dest io.github.toxblh.Strizh.Devel \
//!   --object-path /io/github/toxblh/Strizh/Devel \
//!   --method org.gtk.Actions.Activate stall-stats '[<true>]' '{}'
//! ```
//!
//! # How a stall is seen
//!
//! A `GSource` of the highest priority is attached to the default main
//! context. It is never ready and has no timeout, so it wakes nothing; GLib
//! calls its `prepare` first thing before every poll and its `check` first
//! thing after it. That brackets every poll of the main loop, which is all
//! that is needed: whatever runs between two polls is a dispatch, whether of
//! the frame clock (on Wayland it is an ordinary timeout source), of an input
//! event, of a TDLib update future, of an idle or of a D-Bus message.
//!
//! A *stretch* is the time the main thread went without either waiting in a
//! poll for at least [`IDLE_NS`] or finishing a frame (the frame clock's
//! `after-paint`). A stretch longer than the threshold (24 ms, one and a half
//! refresh cycles; `PAPER_PLANE_STALL_MS`) is a stall. Counting stretches,
//! not single iterations, also catches the main loop being kept busy by many
//! short dispatches of a priority above the frame clock's, which paints
//! nothing although no single dispatch is long.
//!
//! The main thread only stores two timestamps per iteration. A watchdog
//! thread sleeps until a stretch is over the threshold; it is parked while
//! the main loop waits in a poll and it has no timer of its own, so an idle
//! application is not woken. The activity gate ([`crate::ui::activity`])
//! switches everything off while nobody can see a window.
//!
//! # How the stack is taken
//!
//! While a stall lasts, the watchdog sends `SIGPROF` to the main thread with
//! `pthread_kill` every 5 ms (`PAPER_PLANE_STALL_SAMPLE_MS`). The handler
//! writes return addresses into a static array of atomics and does nothing
//! else: no allocation, no lock, no formatting. Names are looked up later on
//! the watchdog thread. Two ways to walk the stack
//! (`PAPER_PLANE_STALL_UNWIND=cfi|fp|none`):
//!
//! - `cfi`: `_Unwind_Backtrace` of libgcc, the unwinder exceptions use. It
//!   follows the `.eh_frame` tables every library on an aarch64 or x86-64
//!   Linux has, through the signal frame too. It is not async-signal-safe by
//!   the letter; what makes it safe in practice is `_dl_find_object` (glibc
//!   2.35, used by libgcc 12 and later), which finds the tables without the
//!   loader lock and without allocating. It is the default where the C
//!   library has that function. The vDSO has no tables it finds; a stack
//!   that ends there (`clock_gettime`) is completed from the link register
//!   and the frame records.
//! - `fp`: the chain of frame records (`x29` / `rbp`), each link checked
//!   against the bounds of the main thread's stack. Async-signal-safe without
//!   conditions, but it only sees code built with frame records, and it
//!   misses the caller of a leaf function that has none. Checked on aarch64
//!   ALT Sisyphus (glibc 2.43, GCC 16, GTK 4.24): every stack reached
//!   `main` either way, with the same depth give or take the leaf's caller;
//!   GCC keeps the records on aarch64 by default and so does rustc, so no
//!   library there needs a rebuild and `-C force-frame-pointers` is not
//!   needed. The default elsewhere (macOS, where everything has them, and a
//!   C library without `_dl_find_object`).
//!
//! Limits: a sample is one stack per 5 ms, so a stall of 30 ms gives one or
//! two; `SIGPROF` interrupts a blocking system call of the main thread, which
//! then restarts (`SA_RESTART`) or returns `EINTR`, as with any profiler; a
//! library with wrong unwind tables could crash the `cfi` walk (none seen).
//! If something else already handles `SIGPROF`, stalls are counted without
//! stacks.
//!
//! # What is logged
//!
//! Every [`PERIOD`] in which a stall happened, to stderr, prefixed
//! `stall-stats:` (see [`format_report`]):
//!
//! - the counters: number of stalls, their total and longest time, the CPU
//!   time the main thread used in them (much less than the wall time means
//!   it was waiting: a lock, I/O, the GPU, or it was not scheduled), how
//!   many were mostly inside a frame (`in_frame`) or mostly another source
//!   (`other`), and in which phase of the frame the samples fell: `events`
//!   (input delivered by the frame clock), `update` (tick callbacks and
//!   animations), `layout`, `paint` (snapshot, rendering, presenting),
//!   `after-paint`, or `other` (not in a frame: an event, a timeout, an
//!   idle, a future, a TDLib update);
//! - `ours`: the functions of this crate nearest to the leaf of each sample;
//! - `leaf`: the leaf functions themselves;
//! - `stack`: the most frequent stacks, cut to the [`STACK_DEPTH`] frames
//!   nearest to the leaf, with the phase most of their samples were in;
//! - `timers`: the explicit timers ([`scope`]) since `span_s` seconds ago:
//!   they are started again every [`PERIOD`] without a stall, so they are of
//!   the time around the report's stalls.
//!
//! Function and type names only: nothing from the account is ever logged.
//! A function that was inlined has no name of its own and counts for its
//! caller (at `opt-level = 1` few of ours are). The program's own symbol
//! table is read from its file (`strip --strip-debug`, which the phone build
//! does, keeps it); of a system library only the exported names are known,
//! and any other function shows as `library+0xSTART`, the address of its
//! first instruction in the file (from the unwind tables), which the
//! distribution's debug package can name off the device:
//! `addr2line -f -e libgtk-4.so.1.debug 0xSTART`.
//!
//! `PAPER_PLANE_STALL_STATS=2` also keeps every stack of the run and writes
//! them, at each report, to `stall-stats/stacks-<pid>.folded` in the cache
//! directory, in the "folded" format of the flame graph tools (the phase,
//! then root first, `;` between frames, a count at the end).
//!
//! Nothing is measured while no window is looked at (the activity gate; a
//! window without the keyboard focus counts as not looked at, which
//! `PAPER_PLANE_ALWAYS_ACTIVE=1` overrides).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_int;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::Mutex;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU8;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::Ordering::SeqCst;
use std::time::Duration;
use std::time::Instant;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::config;

/// How long a report collects after the first stall.
pub(crate) const PERIOD: Duration = Duration::from_secs(10);
/// A poll that took at least this long was a wait: the main loop had nothing
/// to do, and the stretch ends where the poll began.
const IDLE_NS: u64 = 500_000;
/// How many lines of `ours` and of `leaf` a report has.
const TOP_FUNCTIONS: usize = 10;
/// How many `stack` lines.
const TOP_STACKS: usize = 5;
/// How many frames of a stack are printed, counted from the leaf.
pub(crate) const STACK_DEPTH: usize = 12;
/// Longer names are cut (generic arguments make some very long).
const NAME_LIMIT: usize = 140;
/// Frames kept of one sample.
const MAX_FRAMES: usize = 192;
/// After this many samples of one stall the interval grows to
/// [`SLOW_SAMPLE`]: something that hangs for seconds needs no 200 stacks a
/// second.
const FAST_SAMPLES: u32 = 400;
const SLOW_SAMPLE: Duration = Duration::from_millis(100);
/// Samples kept for one report.
const MAX_SAMPLES: usize = 4000;
/// How long the watchdog waits for the handler to have run.
const SAMPLE_WAIT: Duration = Duration::from_millis(100);

/// The phases of a frame a sample can fall in.
const PHASES: [&str; 6] = [
    "other",
    "events",
    "update",
    "layout",
    "paint",
    "after-paint",
];
const PHASE_NONE: u8 = 0;
const PHASE_EVENTS: u8 = 1;
const PHASE_UPDATE: u8 = 2;
const PHASE_LAYOUT: u8 = 3;
const PHASE_PAINT: u8 = 4;
const PHASE_AFTER_PAINT: u8 = 5;

/// Asked for (environment or action).
static ENABLED: AtomicBool = AtomicBool::new(false);
/// Asked for and somebody can see a window. Everything on the main thread
/// tests only this.
static LIVE: AtomicBool = AtomicBool::new(false);
/// Keep every stack and write the folded file.
static DUMP: AtomicBool = AtomicBool::new(false);
/// When the current stretch began; 0 before the first one.
static BUSY_SINCE: AtomicU64 = AtomicU64::new(0);
/// When the main loop went into the poll it is in; 0 outside a poll.
static POLL_SINCE: AtomicU64 = AtomicU64::new(0);
/// The watchdog waits to be unparked by the next `check`.
static PARKED: AtomicBool = AtomicBool::new(false);
/// A report is being collected: the timers are not reset under it.
static WINDOW_OPEN: AtomicBool = AtomicBool::new(false);
static PHASE: AtomicU8 = AtomicU8::new(PHASE_NONE);
/// CPU time of the main thread at the start of the stretch.
static CPU_START: AtomicU64 = AtomicU64::new(0);
static FRAME_START: AtomicU64 = AtomicU64::new(0);
/// Time inside frames in the current stretch.
static FRAME_NS: AtomicU64 = AtomicU64::new(0);
static THRESHOLD_NS: AtomicU64 = AtomicU64::new(24_000_000);
static TIMERS_SINCE: AtomicU64 = AtomicU64::new(0);

static START: OnceLock<Instant> = OnceLock::new();
static WATCHDOG: OnceLock<std::thread::Thread> = OnceLock::new();
static STALLS: Mutex<StallLog> = Mutex::new(StallLog {
    done: Vec::new(),
    pending: None,
});
static TIMERS: LazyLock<Mutex<HashMap<Cow<'static, str>, Timer>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Monotonic nanoseconds since the first call; never 0.
fn now_ns() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

pub(crate) fn thread_cpu_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid clock id and a valid pointer.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
}

/// One stall, as the main thread measured it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stall {
    pub(crate) wall_ns: u64,
    pub(crate) cpu_ns: u64,
    /// The part between `before-paint` and `after-paint`.
    pub(crate) frame_ns: u64,
}

/// The stalls of the report being collected.
struct StallLog {
    done: Vec<Stall>,
    /// A stretch over the threshold, as it was when the main loop went into
    /// a poll, and when it began. It becomes a stall once the poll turns out
    /// to be a wait; a poll that returns at once continues the stretch.
    pending: Option<(u64, Stall)>,
}

/// An explicit timer's numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Timer {
    pub(crate) count: u64,
    pub(crate) total_ns: u64,
    pub(crate) max_ns: u64,
}

/// Measures from its creation to its drop, when the statistics are on.
#[must_use = "the timer stops when this is dropped"]
pub(crate) struct Scope(Option<(Cow<'static, str>, Instant)>);

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some((name, start)) = self.0.take() {
            add_timer(name, 1, start.elapsed().as_nanos() as u64);
        }
    }
}

/// Times the code up to the drop of the returned guard under `name`, which
/// shows in the `timers` line as `name=count/total_ms/max_ms`. Costs one
/// atomic load while the statistics are off. Timers nest: an outer one
/// includes the inner ones.
///
/// `name` is logged: a constant that names code, never data.
pub(crate) fn scope(name: &'static str) -> Scope {
    if !LIVE.load(Relaxed) {
        return Scope(None);
    }
    Scope(Some((Cow::Borrowed(name), Instant::now())))
}

/// Like [`scope`], but only when called on the main thread: for blocking code
/// that belongs on a worker (a decode), to count the calls that are not there.
pub(crate) fn scope_main(name: &'static str) -> Scope {
    if !LIVE.load(Relaxed) || !sampler::on_main_thread() {
        return Scope(None);
    }
    Scope(Some((Cow::Borrowed(name), Instant::now())))
}

/// Like [`scope`], named `prefix.Variant` after the enum variant (or the
/// type) of `value`: only the first identifier of its `Debug` output is
/// taken, the formatting is stopped there and none of the content is read.
pub(crate) fn scope_variant(prefix: &'static str, value: &impl std::fmt::Debug) -> Scope {
    if !LIVE.load(Relaxed) {
        return Scope(None);
    }
    let name = format!("{prefix}.{}", variant_name(value));
    Scope(Some((Cow::Owned(name), Instant::now())))
}

/// Adds `n` to the counter `name` of the `timers` line (shown as
/// `name=n/0.0/0.0`), for sizes that go with a timer: rows of a page, items
/// of a batch.
pub(crate) fn count(name: &'static str, n: u64) {
    if LIVE.load(Relaxed) {
        add_timer(Cow::Borrowed(name), n, 0);
    }
}

fn add_timer(name: Cow<'static, str>, count: u64, ns: u64) {
    if let Ok(mut timers) = TIMERS.lock() {
        let timer = timers.entry(name).or_default();
        timer.count += count;
        timer.total_ns += ns;
        timer.max_ns = timer.max_ns.max(ns);
    }
}

/// The first identifier `value`'s `Debug` implementation writes.
pub(crate) fn variant_name(value: &impl std::fmt::Debug) -> String {
    struct First(String);
    impl std::fmt::Write for First {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            for character in text.chars() {
                if character.is_alphanumeric() || character == '_' {
                    if self.0.len() >= 64 {
                        return Err(std::fmt::Error);
                    }
                    self.0.push(character);
                } else {
                    // The name is over: stop the formatting here.
                    return Err(std::fmt::Error);
                }
            }
            Ok(())
        }
    }
    let mut first = First(String::new());
    let _ = std::fmt::write(&mut first, format_args!("{value:?}"));
    if first.0.is_empty() {
        "unknown".to_owned()
    } else {
        first.0
    }
}

/// What `PAPER_PLANE_STALL_STATS` asks for: 0 nothing, 1 the reports, 2 the
/// folded file with them.
fn requested_by_env() -> u8 {
    match std::env::var("PAPER_PLANE_STALL_STATS").as_deref() {
        Err(_) | Ok("" | "0") => 0,
        Ok("2") => 2,
        Ok(_) => 1,
    }
}

fn env_ms(name: &str, default: f64, range: std::ops::RangeInclusive<f64>) -> f64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| range.contains(value))
        .unwrap_or(default)
}

struct MainState {
    source: RefCell<Option<*mut glib::ffi::GSource>>,
    activity: RefCell<Option<crate::ui::activity::Subscription>>,
    app_handler: RefCell<Option<(gtk::Application, glib::SignalHandlerId)>>,
}

thread_local! {
    static MAIN: MainState = const {
        MainState {
            source: RefCell::new(None),
            activity: RefCell::new(None),
            app_handler: RefCell::new(None),
        }
    };
}

/// Call once at application start-up, on the main thread. Starts the
/// statistics when the environment asks for them and, on Devel builds, adds
/// the `stall-stats` action (boolean parameter) that switches them at run
/// time, and `stall-stats-test`, which blocks the main thread for 200 ms in
/// [`test_block`] to check that a stall is seen and named.
pub(crate) fn init(app: &impl IsA<gtk::Application>) {
    let app = app.as_ref();
    if config::PROFILE == "Devel" {
        let action = gio::SimpleAction::new("stall-stats", Some(glib::VariantTy::BOOLEAN));
        action.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, parameter| {
                set_enabled(
                    &app,
                    parameter
                        .and_then(glib::Variant::get::<bool>)
                        .unwrap_or(true),
                );
            }
        ));
        app.add_action(&action);

        let action = gio::SimpleAction::new("stall-stats-test", None);
        action.connect_activate(|_, _| test_block(Duration::from_millis(200)));
        app.add_action(&action);
    }
    let level = requested_by_env();
    DUMP.store(level >= 2, Relaxed);
    if level >= 1 {
        set_enabled(app, true);
    }
}

/// Keeps the main thread busy for `duration`. Only for the test action: its
/// name is what the report must show.
#[inline(never)]
pub(crate) fn test_block(duration: Duration) {
    let start = Instant::now();
    let mut spins = 0u64;
    while start.elapsed() < duration {
        spins = std::hint::black_box(spins.wrapping_add(1));
    }
}

/// Starts or stops the statistics. Main thread only.
pub(crate) fn set_enabled(app: &gtk::Application, enabled: bool) {
    if ENABLED.swap(enabled, SeqCst) == enabled {
        return;
    }
    if enabled {
        THRESHOLD_NS.store(
            (env_ms("PAPER_PLANE_STALL_MS", 24.0, 1.0..=10_000.0) * 1e6) as u64,
            Relaxed,
        );
        let sampler = sampler::install();
        eprintln!(
            "stall-stats: on threshold_ms={:.0} sample_ms={:.0} unwind={sampler} dump={}",
            THRESHOLD_NS.load(Relaxed) as f64 / 1e6,
            sample_interval().as_secs_f64() * 1e3,
            u8::from(DUMP.load(Relaxed)),
        );
        if WATCHDOG.get().is_none() {
            let dump_path = glib::user_cache_dir()
                .join("stall-stats")
                .join(format!("stacks-{}.folded", std::process::id()));
            match std::thread::Builder::new()
                .name("stall-stats".to_owned())
                .spawn(move || watchdog(dump_path))
            {
                Ok(handle) => {
                    let _ = WATCHDOG.set(handle.thread().clone());
                }
                Err(error) => eprintln!("stall-stats: no watchdog thread: {error}"),
            }
        }
        MAIN.with(|main| {
            if main.source.borrow().is_none() {
                main.source.replace(Some(attach_source()));
            }
            if main.activity.borrow().is_none() {
                main.activity
                    .replace(Some(crate::ui::activity::connect_changed(update_live)));
            }
            let handler = app.connect_window_added(|_, window| watch_window(window));
            main.app_handler.replace(Some((app.clone(), handler)));
        });
        for window in app.windows() {
            watch_window(&window);
        }
        update_live();
    } else {
        MAIN.with(|main| {
            if let Some(source) = main.source.take() {
                // SAFETY: the source made by `attach_source`, with its one
                // reference.
                unsafe {
                    glib::ffi::g_source_destroy(source);
                    glib::ffi::g_source_unref(source);
                }
            }
            main.activity.take();
            if let Some((app, handler)) = main.app_handler.take() {
                app.disconnect(handler);
            }
        });
        update_live();
        eprintln!("stall-stats: off");
    }
}

/// Follows the activity gate: nothing is measured while no window is looked
/// at.
fn update_live() {
    let live = ENABLED.load(SeqCst) && crate::ui::activity::is_active();
    if LIVE.swap(live, SeqCst) != live {
        POLL_SINCE.store(0, SeqCst);
        BUSY_SINCE.store(0, SeqCst);
        PHASE.store(PHASE_NONE, Relaxed);
        unpark_watchdog();
    }
}

fn unpark_watchdog() {
    if PARKED.swap(false, SeqCst)
        && let Some(thread) = WATCHDOG.get()
    {
        thread.unpark();
    }
}

struct SourceFuncs(glib::ffi::GSourceFuncs);
// SAFETY: plain function pointers, never written.
unsafe impl Sync for SourceFuncs {}

static SOURCE_FUNCS: SourceFuncs = SourceFuncs(glib::ffi::GSourceFuncs {
    prepare: Some(source_prepare),
    check: Some(source_check),
    dispatch: Some(source_dispatch),
    finalize: None,
    closure_callback: None,
    closure_marshal: None,
});

/// Before every poll of the main context.
unsafe extern "C" fn source_prepare(
    _source: *mut glib::ffi::GSource,
    timeout: *mut c_int,
) -> glib::ffi::gboolean {
    if !timeout.is_null() {
        // SAFETY: GLib's own out parameter. No timeout: this source wakes
        // nothing.
        unsafe { *timeout = -1 };
    }
    if LIVE.load(Relaxed) {
        let now = now_ns();
        POLL_SINCE.store(now, SeqCst);
        // If this poll waits, the stretch ends here. The main thread may not
        // come back for hours, so what there is to say is left now, for
        // whoever sees first that it was a wait: `check` or the watchdog.
        let since = BUSY_SINCE.load(Relaxed);
        if let Some(stall) = measure(since, now)
            && let Ok(mut stalls) = STALLS.lock()
        {
            stalls.pending = Some((since, stall));
        }
    }
    glib::ffi::GFALSE
}

/// After every poll of the main context.
unsafe extern "C" fn source_check(_source: *mut glib::ffi::GSource) -> glib::ffi::gboolean {
    if LIVE.load(Relaxed) {
        let after = now_ns();
        let before = POLL_SINCE.swap(0, SeqCst);
        let since = BUSY_SINCE.load(Relaxed);
        if since == 0 || before == 0 || after.saturating_sub(before) >= IDLE_NS {
            commit_pending(since);
            begin_stretch(after);
        }
        unpark_watchdog();
    }
    glib::ffi::GFALSE
}

/// Never called: the source is never ready.
unsafe extern "C" fn source_dispatch(
    _source: *mut glib::ffi::GSource,
    _callback: glib::ffi::GSourceFunc,
    _data: glib::ffi::gpointer,
) -> glib::ffi::gboolean {
    glib::ffi::G_SOURCE_CONTINUE
}

fn attach_source() -> *mut glib::ffi::GSource {
    // SAFETY: GLib only reads the functions; the source is a plain `GSource`
    // attached to the default context, which the main thread owns.
    unsafe {
        let source = glib::ffi::g_source_new(
            &SOURCE_FUNCS.0 as *const _ as *mut _,
            size_of::<glib::ffi::GSource>() as u32,
        );
        glib::ffi::g_source_set_name(source, c"strizh stall-stats".as_ptr());
        // Before every other source, in `prepare` and in `check`.
        glib::ffi::g_source_set_priority(source, c_int::MIN);
        glib::ffi::g_source_attach(source, std::ptr::null_mut());
        source
    }
}

fn begin_stretch(now: u64) {
    CPU_START.store(thread_cpu_ns(), Relaxed);
    FRAME_NS.store(0, Relaxed);
    BUSY_SINCE.store(now, SeqCst);
    // Timers of a time without stalls are of no interest: start them again,
    // so that a report's timers are of its own ten seconds or little more.
    if !WINDOW_OPEN.load(Relaxed)
        && now.saturating_sub(TIMERS_SINCE.load(Relaxed)) > PERIOD.as_nanos() as u64
    {
        TIMERS_SINCE.store(now, Relaxed);
        if let Ok(mut timers) = TIMERS.lock() {
            timers.clear();
        }
    }
}

/// The stretch from `since` to `end` as a stall, if it is long enough to be
/// one. Main thread only.
fn measure(since: u64, end: u64) -> Option<Stall> {
    let wall_ns = end.saturating_sub(since);
    if since == 0 || wall_ns < THRESHOLD_NS.load(Relaxed) {
        return None;
    }
    Some(Stall {
        wall_ns,
        cpu_ns: thread_cpu_ns().saturating_sub(CPU_START.load(Relaxed)),
        frame_ns: FRAME_NS.load(Relaxed).min(wall_ns),
    })
}

/// The stretch that began at `since` ended in a wait: what `prepare` left of
/// it is a stall, unless the watchdog has taken it already.
fn commit_pending(since: u64) {
    // Nothing is pending far more often than not; the lock is only taken by
    // the watchdog for a moment every ten seconds.
    if let Ok(mut stalls) = STALLS.lock()
        && let Some((began, stall)) = stalls.pending.take()
        && began == since
    {
        stalls.done.push(stall);
    }
}

/// The stretch that began at `since` ended with a frame at `end`.
fn finish_with_frame(since: u64, end: u64) {
    if let Some(stall) = measure(since, end)
        && let Ok(mut stalls) = STALLS.lock()
    {
        stalls.pending = None;
        stalls.done.push(stall);
    }
}

/// Follows the frame clock of `window`, to know the phase a sample falls in
/// and that a frame was finished.
fn watch_window(window: &gtk::Window) {
    const WATCHED: &str = "strizh-stall-stats";
    // SAFETY: the key is only used here, always with a `()`.
    unsafe {
        if window.data::<()>(WATCHED).is_some() {
            return;
        }
        window.set_data(WATCHED, ());
    }
    window.connect_realize(watch_clock);
    if window.is_realized() {
        watch_clock(window);
    }
}

fn watch_clock(window: &gtk::Window) {
    const WATCHED: &str = "strizh-stall-stats";
    let Some(clock) = window.frame_clock() else {
        return;
    };
    // SAFETY: as in `watch_window`.
    unsafe {
        if clock.data::<()>(WATCHED).is_some() {
            return;
        }
        clock.set_data(WATCHED, ());
    }
    // `after`: behind GTK's own handlers of the signal, so the phase that
    // follows is entered when the work of this one is done.
    let phase = |signal: &str, after: bool, phase: u8| {
        clock.connect_local(signal, after, move |_| {
            if LIVE.load(Relaxed) {
                PHASE.store(phase, Relaxed);
            }
            None
        });
    };
    phase("flush-events", false, PHASE_EVENTS);
    phase("flush-events", true, PHASE_NONE);
    clock.connect_local("before-paint", false, |_| {
        if LIVE.load(Relaxed) {
            FRAME_START.store(now_ns(), Relaxed);
            PHASE.store(PHASE_UPDATE, Relaxed);
        }
        None
    });
    phase("update", true, PHASE_LAYOUT);
    phase("layout", true, PHASE_PAINT);
    phase("paint", true, PHASE_AFTER_PAINT);
    clock.connect_local("after-paint", true, |_| {
        if LIVE.load(Relaxed) {
            let now = now_ns();
            let start = FRAME_START.swap(0, Relaxed);
            if start != 0 {
                FRAME_NS.fetch_add(now.saturating_sub(start), Relaxed);
            }
            PHASE.store(PHASE_NONE, Relaxed);
            // A frame is out: what follows is a new stretch.
            let since = BUSY_SINCE.load(Relaxed);
            if since != 0 {
                finish_with_frame(since, now);
                begin_stretch(now);
            }
        }
        None
    });
}

fn sample_interval() -> Duration {
    Duration::from_secs_f64(env_ms("PAPER_PLANE_STALL_SAMPLE_MS", 5.0, 0.5..=1000.0) / 1e3)
}

/// One stack of the main thread: return addresses, leaf first.
struct Sample {
    phase: u8,
    frames: Box<[usize]>,
}

/// What the watchdog collects for one report.
#[derive(Default)]
struct Window {
    opened_at: Option<u64>,
    samples: Vec<Sample>,
    lost: u32,
    skipped: u32,
    handler_ns: u64,
    handler_max_ns: u64,
}

fn watchdog(dump_path: PathBuf) {
    let interval = sample_interval();
    let period = PERIOD.as_nanos() as u64;
    let mut window = Window::default();
    let mut symbols = symbols::Symbolizer::default();
    let mut folded: HashMap<(u8, Box<[usize]>), u64> = HashMap::new();
    // The stretch being sampled and how many samples it has.
    let mut sampled = (0u64, 0u32);

    loop {
        let now = now_ns();
        let deadline = window.opened_at.map(|opened| opened + period);
        if deadline.is_some_and(|deadline| now >= deadline) {
            flush(&mut window, &mut symbols, &mut folded, &dump_path);
            continue;
        }
        let since = BUSY_SINCE.load(SeqCst);
        let stalled = |since: u64| since != 0 && POLL_SINCE.load(SeqCst) == 0 && LIVE.load(SeqCst);
        if !stalled(since) {
            // The main loop waits (or nothing is measured): sleep until its
            // next `check`, or until the report is due.
            PARKED.store(true, SeqCst);
            if stalled(BUSY_SINCE.load(SeqCst)) {
                PARKED.store(false, SeqCst);
                continue;
            }
            match deadline {
                Some(deadline) => {
                    std::thread::park_timeout(Duration::from_nanos(deadline.saturating_sub(now)));
                }
                None => std::thread::park(),
            }
            PARKED.store(false, SeqCst);
            continue;
        }
        let due = since + THRESHOLD_NS.load(Relaxed);
        if now < due {
            let wait = due - now;
            std::thread::sleep(Duration::from_nanos(
                deadline.map_or(wait, |deadline| wait.min(deadline - now)),
            ));
            continue;
        }

        // A stall is in progress.
        if window.opened_at.is_none() {
            window.opened_at = Some(now);
            WINDOW_OPEN.store(true, Relaxed);
        }
        if sampled.0 != since {
            sampled = (since, 0);
        }
        sampled.1 += 1;
        if window.samples.len() < MAX_SAMPLES {
            take_sample(&mut window, since);
        }
        std::thread::sleep(if sampled.1 > FAST_SAMPLES {
            SLOW_SAMPLE
        } else {
            interval
        });
    }
}

fn take_sample(window: &mut Window, since: u64) {
    let phase = PHASE.load(Relaxed);
    match sampler::sample(since) {
        sampler::Outcome::Frames(frames, handler_ns) => {
            window.handler_ns += handler_ns;
            window.handler_max_ns = window.handler_max_ns.max(handler_ns);
            window.samples.push(Sample { phase, frames });
        }
        sampler::Outcome::Skipped => window.skipped += 1,
        sampler::Outcome::Lost => window.lost += 1,
        sampler::Outcome::Unavailable => (),
    }
}

fn flush(
    window: &mut Window,
    symbols: &mut symbols::Symbolizer,
    folded: &mut HashMap<(u8, Box<[usize]>), u64>,
    dump_path: &std::path::Path,
) {
    let window = std::mem::take(window);
    let now = now_ns();
    let stalls = STALLS
        .lock()
        .map(|mut stalls| {
            // The main loop has been waiting since the stall: it will only
            // say so when it wakes.
            let poll = POLL_SINCE.load(SeqCst);
            if poll != 0
                && now.saturating_sub(poll) >= IDLE_NS
                && let Some((began, stall)) = stalls.pending
                && began == BUSY_SINCE.load(SeqCst)
            {
                stalls.pending = None;
                stalls.done.push(stall);
            }
            std::mem::take(&mut stalls.done)
        })
        .unwrap_or_default();
    let (timers, timers_ns) = TIMERS
        .lock()
        .map(|mut timers| {
            let since = TIMERS_SINCE.swap(now, Relaxed);
            (std::mem::take(&mut *timers), now.saturating_sub(since))
        })
        .unwrap_or_default();
    WINDOW_OPEN.store(false, Relaxed);

    // A stall that has not ended yet (a hang) is not in `stalls`.
    let since = BUSY_SINCE.load(SeqCst);
    let in_progress_ns = if since != 0 && POLL_SINCE.load(SeqCst) == 0 {
        now.saturating_sub(since)
    } else {
        0
    };

    let mut names = Names::default();
    let samples: Vec<(u8, Vec<u32>)> = window
        .samples
        .iter()
        .map(|sample| {
            let frames = sample
                .frames
                .iter()
                .enumerate()
                .map(|(index, address)| {
                    // A return address is behind the call: look up the call.
                    let address = address.saturating_sub(usize::from(index != 0));
                    names.intern(symbols.name(address))
                })
                .collect();
            (sample.phase, frames)
        })
        .collect();

    let meta = Meta {
        lost: window.lost,
        skipped: window.skipped,
        handler_ns: window.handler_ns,
        handler_max_ns: window.handler_max_ns,
        in_progress_ns,
        threshold_ns: THRESHOLD_NS.load(Relaxed),
        timers_ns,
    };
    let mut timers: Vec<(Cow<'static, str>, Timer)> = timers.into_iter().collect();
    timers.sort_by(|a, b| b.1.total_ns.cmp(&a.1.total_ns).then(a.0.cmp(&b.0)));
    for line in format_report(&stalls, &samples, &names.list, &timers, &meta) {
        eprintln!("{line}");
    }

    if DUMP.load(Relaxed) {
        for sample in window.samples {
            *folded.entry((sample.phase, sample.frames)).or_default() += 1;
        }
        match write_folded(folded, symbols, dump_path) {
            Ok(()) => eprintln!(
                "stall-stats: folded stacks={} file={}",
                folded.len(),
                dump_path.display()
            ),
            Err(error) => eprintln!("stall-stats: folded file not written: {error}"),
        }
    }
}

fn write_folded(
    folded: &HashMap<(u8, Box<[usize]>), u64>,
    symbols: &mut symbols::Symbolizer,
    path: &std::path::Path,
) -> std::io::Result<()> {
    use std::io::Write;

    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }
    let mut lines: Vec<String> = folded
        .iter()
        .map(|((phase, frames), count)| {
            let mut line = format!("[{}]", PHASES[usize::from(*phase).min(PHASES.len() - 1)]);
            for (index, address) in frames.iter().enumerate().rev() {
                let address = address.saturating_sub(usize::from(index != 0));
                line.push(';');
                line.push_str(&symbols.name(address).replace(';', ":"));
            }
            format!("{line} {count}")
        })
        .collect();
    lines.sort();
    let mut file = std::io::BufWriter::new(std::fs::File::create(path)?);
    for line in lines {
        writeln!(file, "{line}")?;
    }
    file.flush()
}

/// The distinct function names of a report.
#[derive(Default)]
struct Names {
    list: Vec<String>,
    index: HashMap<String, u32>,
}

impl Names {
    fn intern(&mut self, name: String) -> u32 {
        if let Some(index) = self.index.get(&name) {
            return *index;
        }
        let index = self.list.len() as u32;
        self.list.push(name.clone());
        self.index.insert(name, index);
        index
    }
}

/// What a report says besides stalls, samples and timers.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Meta {
    /// Samples the handler did not deliver in time.
    pub(crate) lost: u32,
    /// Samples that found the main loop back in a poll.
    pub(crate) skipped: u32,
    /// Time spent in the signal handler: total and longest.
    pub(crate) handler_ns: u64,
    pub(crate) handler_max_ns: u64,
    /// How long the stall that is still going on has lasted.
    pub(crate) in_progress_ns: u64,
    pub(crate) threshold_ns: u64,
    /// The time the timers cover.
    pub(crate) timers_ns: u64,
}

/// Whether a function belongs to this crate (generic code of a dependency
/// instantiated with one of our types counts: it runs our code).
fn is_ours(name: &str) -> bool {
    name.contains("strizh::")
        && !name.contains("utils::stall_stats::sampler")
        // Under every stack: says nothing.
        && !name.ends_with("ApplicationExtManual>::run")
        && name != "strizh::main"
}

/// [`cut`] for a function of ours: when the part that is ours is far into a
/// long generic name, the name starts there.
fn cut_ours(name: &str) -> Cow<'_, str> {
    match name.find("strizh::") {
        Some(at) if at > 48 && name.chars().count() > NAME_LIMIT => {
            Cow::Owned(format!("…{}", cut(&name[at..])))
        }
        _ => cut(name),
    }
}

fn cut(name: &str) -> Cow<'_, str> {
    if name.chars().count() <= NAME_LIMIT {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.chars().take(NAME_LIMIT).chain(['…']).collect())
    }
}

fn ms(ns: u64) -> f64 {
    ns as f64 / 1e6
}

/// The most frequent keys, most frequent first, equal counts by key.
fn top<K: Ord + Clone>(counts: HashMap<K, u32>, n: usize) -> Vec<(K, u32)> {
    let mut list: Vec<(K, u32)> = counts.into_iter().collect();
    list.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    list.truncate(n);
    list
}

/// The lines of one report. `samples` are the phase and the frames (leaf
/// first, as indexes into `names`) of each stack; `timers` come sorted.
///
/// ```text
/// stall-stats: stalls=3 total_ms=412.0 max_ms=250.1 cpu_ms=390.2 in_frame=2/350.3ms
///   other=1/61.7ms samples=71 lost=0 skipped=1 phases=other:11,events:0,update:2,
///   layout:50,paint:8,after-paint:0 sample_us=38/120 in_progress_ms=0 threshold_ms=24
/// stall-stats: ours 50 70.4% strizh::ui::session::sidebar::row::Row::set_item
/// stall-stats: leaf 12 16.9% pango_layout_get_extents
/// stall-stats: stack 9 12.7% phase=layout gtk_widget_measure;...;hb_shape_full
/// stall-stats: timers span_s=10.2 tdlib.UpdateNewMessage=4/3.1/1.2 sidebar.row.bind=40/61.0/4.4
/// ```
///
/// In the first line `in_frame` are the stalls of which at least half was
/// inside a frame, `other` the rest, each as count/time; `sample_us` is the
/// mean and the longest time the signal handler took. In `timers` each entry
/// is count/total ms/longest ms.
pub(crate) fn format_report(
    stalls: &[Stall],
    samples: &[(u8, Vec<u32>)],
    names: &[String],
    timers: &[(Cow<'static, str>, Timer)],
    meta: &Meta,
) -> Vec<String> {
    let mut lines = Vec::new();
    let name = |index: &u32| names.get(*index as usize).map_or("?", String::as_str);

    let total: u64 = stalls.iter().map(|stall| stall.wall_ns).sum();
    let longest = stalls.iter().map(|stall| stall.wall_ns).max().unwrap_or(0);
    let cpu: u64 = stalls.iter().map(|stall| stall.cpu_ns).sum();
    let (in_frame, other): (Vec<&Stall>, Vec<&Stall>) = stalls
        .iter()
        .partition(|stall| stall.frame_ns * 2 >= stall.wall_ns);
    let sum = |stalls: &[&Stall]| stalls.iter().map(|stall| stall.wall_ns).sum::<u64>();
    let mut phases = [0usize; PHASES.len()];
    for (phase, _) in samples {
        phases[usize::from(*phase).min(PHASES.len() - 1)] += 1;
    }
    let phases = PHASES
        .iter()
        .zip(phases)
        .map(|(name, count)| format!("{name}:{count}"))
        .collect::<Vec<_>>()
        .join(",");
    lines.push(format!(
        "stall-stats: stalls={} total_ms={:.1} max_ms={:.1} cpu_ms={:.1} in_frame={}/{:.1}ms \
         other={}/{:.1}ms samples={} lost={} skipped={} phases={phases} sample_us={:.0}/{:.0} \
         in_progress_ms={:.0} threshold_ms={:.0}",
        stalls.len(),
        ms(total),
        ms(longest),
        ms(cpu),
        in_frame.len(),
        ms(sum(&in_frame)),
        other.len(),
        ms(sum(&other)),
        samples.len(),
        meta.lost,
        meta.skipped,
        meta.handler_ns as f64 / 1e3 / samples.len().max(1) as f64,
        meta.handler_max_ns as f64 / 1e3,
        ms(meta.in_progress_ns),
        ms(meta.threshold_ns),
    ));

    let share = |count: u32| f64::from(count) * 100.0 / samples.len().max(1) as f64;
    let mut ours: HashMap<&str, u32> = HashMap::new();
    let mut leaves: HashMap<&str, u32> = HashMap::new();
    let mut stacks: HashMap<String, (u32, [u32; PHASES.len()])> = HashMap::new();
    for (phase, frames) in samples {
        if let Some(leaf) = frames.first() {
            *leaves.entry(name(leaf)).or_default() += 1;
        }
        if let Some(own) = frames.iter().map(name).find(|name| is_ours(name)) {
            *ours.entry(own).or_default() += 1;
        }
        let stack = frames
            .iter()
            .take(STACK_DEPTH)
            .rev()
            .map(|frame| {
                let name = name(frame);
                if is_ours(name) {
                    cut_ours(name)
                } else {
                    cut(name)
                }
            })
            .collect::<Vec<_>>()
            .join(";");
        let entry = stacks.entry(stack).or_default();
        entry.0 += 1;
        entry.1[usize::from(*phase).min(PHASES.len() - 1)] += 1;
    }
    for (function, count) in top(ours, TOP_FUNCTIONS) {
        lines.push(format!(
            "stall-stats: ours {count} {:.1}% {}",
            share(count),
            cut_ours(function)
        ));
    }
    for (function, count) in top(leaves, TOP_FUNCTIONS) {
        lines.push(format!(
            "stall-stats: leaf {count} {:.1}% {}",
            share(count),
            cut(function)
        ));
    }
    let stack_phases: HashMap<String, [u32; PHASES.len()]> = stacks
        .iter()
        .map(|(stack, (_, phases))| (stack.clone(), *phases))
        .collect();
    let counts: HashMap<String, u32> = stacks
        .into_iter()
        .map(|(stack, (count, _))| (stack, count))
        .collect();
    for (stack, count) in top(counts, TOP_STACKS) {
        let phases = stack_phases.get(&stack).copied().unwrap_or_default();
        let mut main = 0;
        for index in 1..phases.len() {
            if phases[index] > phases[main] {
                main = index;
            }
        }
        lines.push(format!(
            "stall-stats: stack {count} {:.1}% phase={} {stack}",
            share(count),
            PHASES[main]
        ));
    }

    if !timers.is_empty() {
        let mut line = format!(
            "stall-stats: timers span_s={:.1}",
            meta.timers_ns as f64 / 1e9
        );
        for (name, timer) in timers.iter().take(32) {
            line.push_str(&format!(
                " {name}={}/{:.1}/{:.1}",
                timer.count,
                ms(timer.total_ns),
                ms(timer.max_ns)
            ));
        }
        lines.push(line);
    }
    lines
}

/// The signal handler and the stack walk.
mod sampler {
    use super::*;

    pub(super) enum Outcome {
        /// The stack (leaf first) and the time the handler took.
        Frames(Box<[usize]>, u64),
        /// The main loop was back in a poll when the signal arrived.
        Skipped,
        /// The handler did not run in time.
        Lost,
        /// No handler is installed.
        Unavailable,
    }

    const MODE_NONE: u8 = 0;
    const MODE_CFI: u8 = 1;
    const MODE_FP: u8 = 2;

    static MODE: AtomicU8 = AtomicU8::new(MODE_NONE);
    /// The main thread, as a `pthread_t`.
    static MAIN_THREAD: AtomicUsize = AtomicUsize::new(0);
    /// The bounds of the main thread's stack, for the frame pointer walk.
    static STACK_LOW: AtomicUsize = AtomicUsize::new(0);
    static STACK_HIGH: AtomicUsize = AtomicUsize::new(0);
    /// Where the dynamic loader's code is mapped; 0, 0 when unknown.
    static LOADER_LOW: AtomicUsize = AtomicUsize::new(0);
    static LOADER_HIGH: AtomicUsize = AtomicUsize::new(0);

    /// The number of the sample asked for, and of the one delivered.
    static REQUESTED: AtomicU32 = AtomicU32::new(0);
    static DELIVERED: AtomicU32 = AtomicU32::new(0);
    /// The stretch the sample is for.
    static FOR_STRETCH: AtomicU64 = AtomicU64::new(0);
    static IN_HANDLER: AtomicBool = AtomicBool::new(false);
    /// What the handler leaves: the interrupted program counter, the frames
    /// (with the handler's own at the front in `cfi` mode), whether it
    /// declined, and how long it took.
    static PC: AtomicUsize = AtomicUsize::new(0);
    static LEN: AtomicUsize = AtomicUsize::new(0);
    static DECLINED: AtomicBool = AtomicBool::new(false);
    static HANDLER_NS: AtomicU64 = AtomicU64::new(0);
    static FRAMES: [AtomicUsize; MAX_FRAMES] = [const { AtomicUsize::new(0) }; MAX_FRAMES];

    #[repr(C)]
    struct UnwindContext {
        _private: [u8; 0],
    }
    type UnwindTrace = unsafe extern "C" fn(*mut UnwindContext, *mut c_void) -> c_int;
    unsafe extern "C" {
        fn _Unwind_Backtrace(trace: UnwindTrace, argument: *mut c_void) -> c_int;
        fn _Unwind_GetIP(context: *mut UnwindContext) -> usize;
    }

    /// Installs the handler (once) and returns the name of the stack walk,
    /// or why there is none. Main thread only.
    pub(super) fn install() -> &'static str {
        match MODE.load(Relaxed) {
            MODE_CFI => return "cfi",
            MODE_FP => return "fp",
            _ => (),
        }
        let mode = match std::env::var("PAPER_PLANE_STALL_UNWIND").as_deref() {
            Ok("cfi") => MODE_CFI,
            Ok("fp") => MODE_FP,
            Ok("none") => return "none",
            _ if lock_free_unwind_tables() => MODE_CFI,
            _ => MODE_FP,
        };
        // SAFETY: plain libc calls with valid arguments; the handler only
        // does what a handler may (see `handler`).
        unsafe {
            MAIN_THREAD.store(libc::pthread_self() as usize, Relaxed);
            let (low, high) = stack_bounds();
            STACK_LOW.store(low, Relaxed);
            STACK_HIGH.store(high, Relaxed);
            let (low, high) = loader_bounds();
            LOADER_LOW.store(low, Relaxed);
            LOADER_HIGH.store(high, Relaxed);

            let mut old: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(libc::SIGPROF, std::ptr::null(), &mut old) != 0
                || (old.sa_sigaction != libc::SIG_DFL && old.sa_sigaction != libc::SIG_IGN)
            {
                // Somebody else profiles this process: leave it alone.
                return "none(SIGPROF-in-use)";
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = handler as *const () as usize;
            action.sa_flags = libc::SA_SIGINFO | libc::SA_RESTART;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(libc::SIGPROF, &action, std::ptr::null_mut()) != 0 {
                return "none(sigaction-failed)";
            }
        }
        MODE.store(mode, SeqCst);
        if mode == MODE_CFI { "cfi" } else { "fp" }
    }

    /// Whether the caller is the thread that installed the handler.
    pub(super) fn on_main_thread() -> bool {
        // SAFETY: `pthread_self` has no preconditions.
        MAIN_THREAD.load(Relaxed) == unsafe { libc::pthread_self() } as usize
    }

    /// Whether the C library finds unwind tables without the loader lock
    /// (`_dl_find_object`, glibc 2.35), which is what lets `_Unwind_Backtrace`
    /// run in a signal handler.
    fn lock_free_unwind_tables() -> bool {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        // SAFETY: a lookup by name in the loaded libraries.
        unsafe {
            !libc::dlsym(libc::RTLD_DEFAULT, c"_dl_find_object".as_ptr()).is_null()
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        false
    }

    /// The lowest and the end address of the dynamic loader's segments;
    /// (0, 0) when unknown.
    ///
    /// A sample that lands in the loader is of a symbol being bound on its
    /// first call (`_dl_runtime_resolve`). The unwind tables do not lead out
    /// of that trampoline (seen on aarch64 with glibc 2.43: gdb gives up
    /// there too, and `_Unwind_Backtrace` read through a wild pointer and
    /// took the process down, in three of some forty-five starts of the
    /// demo with stacks on). Such a sample is walked by its frame records
    /// instead.
    fn loader_bounds() -> (usize, usize) {
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        {
            unsafe extern "C" fn visit(
                info: *mut libc::dl_phdr_info,
                _size: libc::size_t,
                data: *mut c_void,
            ) -> c_int {
                // SAFETY: `data` is the array passed below; the loader's
                // records are valid for the time of the call.
                unsafe {
                    let found = &mut *data.cast::<[usize; 3]>();
                    let info = &*info;
                    if info.dlpi_phdr.is_null() {
                        return 0;
                    }
                    let headers = std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum));
                    let (mut low, mut high) = (usize::MAX, 0usize);
                    for header in headers.iter().filter(|header| header.p_type == libc::PT_LOAD) {
                        let start = info.dlpi_addr as usize + header.p_vaddr as usize;
                        low = low.min(start);
                        high = high.max(start + header.p_memsz as usize);
                    }
                    if (low..high).contains(&found[0]) {
                        found[1] = low;
                        found[2] = high;
                        return 1;
                    }
                }
                0
            }
            // SAFETY: a read of the auxiliary vector, then a walk over the
            // loaded objects with a callback that only reads them.
            unsafe {
                // Where the kernel mapped the loader. (Not the address of a
                // function it exports: the C library exports the same names.)
                let inside = libc::getauxval(libc::AT_BASE) as usize;
                if inside == 0 {
                    return (0, 0);
                }
                let mut found = [inside, 0usize, 0usize];
                libc::dl_iterate_phdr(Some(visit), (&raw mut found).cast());
                (found[1], found[2])
            }
        }
        #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
        (0, 0)
    }

    #[cfg(all(test, target_os = "linux", target_env = "gnu"))]
    #[test]
    fn loader_bounds_are_the_loaders_not_the_c_librarys() {
        let (low, high) = loader_bounds();
        // SAFETY: a read of the auxiliary vector.
        let base = unsafe { libc::getauxval(libc::AT_BASE) } as usize;
        // A statically linked test binary has no loader.
        if base != 0 {
            assert!((low..high).contains(&base));
            assert!(!(low..high).contains(&(libc::getpid as *const () as usize)));
            assert!(!(low..high).contains(&(loader_bounds as *const () as usize)));
        }
    }

    /// The lowest and the end address of the calling thread's stack; (0, 0)
    /// when unknown.
    unsafe fn stack_bounds() -> (usize, usize) {
        #[cfg(target_os = "linux")]
        // SAFETY: the attribute object is initialised by the first call and
        // destroyed after use.
        unsafe {
            let mut attributes: libc::pthread_attr_t = std::mem::zeroed();
            if libc::pthread_getattr_np(libc::pthread_self(), &mut attributes) != 0 {
                return (0, 0);
            }
            let mut address: *mut c_void = std::ptr::null_mut();
            let mut size = 0usize;
            let result = libc::pthread_attr_getstack(&attributes, &mut address, &mut size);
            libc::pthread_attr_destroy(&mut attributes);
            if result != 0 {
                return (0, 0);
            }
            (address as usize, address as usize + size)
        }
        #[cfg(target_os = "macos")]
        // SAFETY: both only read the thread's own record.
        unsafe {
            let thread = libc::pthread_self();
            let high = libc::pthread_get_stackaddr_np(thread) as usize;
            (high - libc::pthread_get_stacksize_np(thread), high)
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        (0, 0)
    }

    /// The program counter, the frame pointer and the link register (0 where
    /// there is none) of the interrupted code.
    #[allow(unused_variables)]
    fn registers(context: *mut c_void) -> Option<(usize, usize, usize)> {
        if context.is_null() {
            return None;
        }
        let context = context as *const libc::ucontext_t;
        // SAFETY: the kernel's context of the interrupted thread, valid for
        // the time of the handler.
        unsafe {
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            return Some((
                (*context).uc_mcontext.pc as usize,
                (*context).uc_mcontext.regs[29] as usize,
                (*context).uc_mcontext.regs[30] as usize,
            ));
            #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
            return Some((
                (*context).uc_mcontext.gregs[libc::REG_RIP as usize] as usize,
                (*context).uc_mcontext.gregs[libc::REG_RBP as usize] as usize,
                0,
            ));
            #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
            return Some((
                (*(*context).uc_mcontext).__ss.__pc as usize,
                (*(*context).uc_mcontext).__ss.__fp as usize,
                (*(*context).uc_mcontext).__ss.__lr as usize,
            ));
            #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
            return Some((
                (*(*context).uc_mcontext).__ss.__rip as usize,
                (*(*context).uc_mcontext).__ss.__rbp as usize,
                0,
            ));
            #[allow(unreachable_code)]
            None
        }
    }

    fn clock_ns() -> u64 {
        let mut time = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `clock_gettime` is async-signal-safe.
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
        time.tv_sec as u64 * 1_000_000_000 + time.tv_nsec as u64
    }

    unsafe extern "C" fn trace(context: *mut UnwindContext, argument: *mut c_void) -> c_int {
        // SAFETY: `argument` is the counter `handler` passed.
        unsafe {
            let count = &mut *(argument as *mut usize);
            if let Some(slot) = FRAMES.get(*count) {
                slot.store(_Unwind_GetIP(context), Relaxed);
                *count += 1;
                0 // _URC_NO_REASON: go on
            } else {
                5 // _URC_END_OF_STACK
            }
        }
    }

    /// Runs on the main thread, in the middle of anything. Only atomics,
    /// `clock_gettime` and the stack walk: no allocation, no lock, no
    /// formatting, nothing that can panic.
    unsafe extern "C" fn handler(
        _signal: c_int,
        _info: *mut libc::siginfo_t,
        context: *mut c_void,
    ) {
        if IN_HANDLER.swap(true, SeqCst) {
            return;
        }
        // The interrupted code may be between a system call and its look
        // at `errno`.
        // SAFETY: the thread's own `errno`.
        let errno = unsafe { *errno_location() };
        let requested = REQUESTED.load(SeqCst);
        if requested != DELIVERED.load(SeqCst) {
            let start = clock_ns();
            let registers = registers(context);
            let mut count = 0usize;
            // The stall is over, or the main loop is in a poll again: this
            // stack would be of the wrong code.
            let declined =
                POLL_SINCE.load(SeqCst) != 0 || BUSY_SINCE.load(SeqCst) != FOR_STRETCH.load(SeqCst);
            if !declined {
                let in_loader = registers.is_some_and(|(pc, _, _)| {
                    (LOADER_LOW.load(Relaxed)..LOADER_HIGH.load(Relaxed)).contains(&pc)
                });
                if in_loader {
                    // See `loader_bounds`.
                    if let Some((pc, fp, _)) = registers {
                        count = walk_frame_pointers(pc, fp, 0);
                    }
                } else if MODE.load(Relaxed) == MODE_CFI {
                    // SAFETY: the callback only stores into `FRAMES`.
                    unsafe { _Unwind_Backtrace(trace, (&raw mut count).cast()) };
                    // The tables end at the interrupted function when it has
                    // none the unwinder finds (the vDSO: `clock_gettime`).
                    // Such code is a leaf without a frame of its own, so its
                    // caller is in the link register and the frame records
                    // start with the caller's.
                    if let Some((pc, fp, lr)) = registers
                        && count > 0
                        && FRAMES[count - 1].load(Relaxed) == pc
                    {
                        count = walk_frame_pointers(pc, fp, lr);
                    }
                } else if let Some((pc, fp, _)) = registers {
                    count = walk_frame_pointers(pc, fp, 0);
                }
            }
            PC.store(registers.map_or(0, |(pc, _, _)| pc), Relaxed);
            LEN.store(count, Relaxed);
            DECLINED.store(declined, Relaxed);
            HANDLER_NS.store(clock_ns().saturating_sub(start), Relaxed);
            DELIVERED.store(requested, SeqCst);
        }
        // SAFETY: as above.
        unsafe { *errno_location() = errno };
        IN_HANDLER.store(false, SeqCst);
    }

    unsafe fn errno_location() -> *mut c_int {
        #[cfg(target_os = "linux")]
        // SAFETY: always valid for the calling thread.
        unsafe {
            libc::__errno_location()
        }
        #[cfg(not(target_os = "linux"))]
        // SAFETY: always valid for the calling thread.
        unsafe {
            libc::__error()
        }
    }

    /// Follows the frame records from `fp`: each is the caller's frame
    /// pointer and the return address, on aarch64 and on x86-64 alike. Every
    /// record must lie in the main thread's stack, above the one before.
    /// `lr`, when not 0, is taken as the return address of a leaf that has
    /// no record.
    fn walk_frame_pointers(pc: usize, mut fp: usize, lr: usize) -> usize {
        let low = STACK_LOW.load(Relaxed);
        let high = STACK_HIGH.load(Relaxed);
        let mut count = 0;
        FRAMES[0].store(pc, Relaxed);
        count += 1;
        if lr >= 4096 {
            FRAMES[1].store(lr, Relaxed);
            count += 1;
        }
        while count < MAX_FRAMES {
            if fp < low
                || fp.saturating_add(2 * size_of::<usize>()) > high
                || !fp.is_multiple_of(size_of::<usize>())
            {
                break;
            }
            // SAFETY: both words are inside the thread's own stack.
            let (next, ret) = unsafe {
                let record = fp as *const usize;
                (record.read(), record.add(1).read())
            };
            // With pointer authentication the saved return address is
            // signed in the bits above the address.
            #[cfg(target_arch = "aarch64")]
            let ret = ret & 0x0000_ffff_ffff_ffff;
            if ret < 4096 {
                break;
            }
            FRAMES[count].store(ret, Relaxed);
            count += 1;
            if next <= fp {
                break;
            }
            fp = next;
        }
        count
    }

    /// Asks the main thread for its stack and waits for it. Watchdog thread
    /// only. `since` is the stretch being sampled.
    pub(super) fn sample(since: u64) -> Outcome {
        if MODE.load(Relaxed) == MODE_NONE {
            return Outcome::Unavailable;
        }
        // The handler of an earlier request has not run yet (the thread was
        // not scheduled): do not ask again until it has.
        if REQUESTED.load(SeqCst) != DELIVERED.load(SeqCst) {
            return Outcome::Lost;
        }
        FOR_STRETCH.store(since, SeqCst);
        let request = REQUESTED.fetch_add(1, SeqCst).wrapping_add(1);
        // SAFETY: the main thread lives as long as the process.
        let sent = unsafe {
            libc::pthread_kill(MAIN_THREAD.load(Relaxed) as libc::pthread_t, libc::SIGPROF)
        };
        if sent != 0 {
            DELIVERED.store(request, SeqCst);
            return Outcome::Unavailable;
        }
        let start = Instant::now();
        while DELIVERED.load(SeqCst) != request {
            if start.elapsed() > SAMPLE_WAIT {
                return Outcome::Lost;
            }
            std::thread::sleep(Duration::from_micros(100));
        }
        if DECLINED.load(Relaxed) {
            return Outcome::Skipped;
        }
        let count = LEN.load(Relaxed).min(MAX_FRAMES);
        let pc = PC.load(Relaxed);
        // The unwinder may end with a null address.
        let frames: Vec<usize> = FRAMES[..count]
            .iter()
            .map(|frame| frame.load(Relaxed))
            .filter(|frame| *frame >= 4096)
            .collect();
        // The unwinder starts in the handler: what is before the interrupted
        // program counter is the handler and the kernel's trampoline.
        let first = frames.iter().position(|frame| *frame == pc);
        let frames = match first {
            Some(first) => frames[first..].into(),
            None if pc != 0 => std::iter::once(pc).chain(frames).collect(),
            None => frames.into(),
        };
        Outcome::Frames(frames, HANDLER_NS.load(Relaxed))
    }
}

/// Names for addresses. Watchdog thread only.
mod symbols {
    use super::*;

    #[derive(Default)]
    pub(super) struct Symbolizer {
        cache: HashMap<usize, String>,
        #[cfg(target_os = "linux")]
        modules: Vec<elf::Module>,
    }

    impl Symbolizer {
        /// The function at `address`: a demangled Rust path, a C symbol, or
        /// `library+0xOFFSET` when the library has no name for it.
        pub(super) fn name(&mut self, address: usize) -> String {
            if let Some(name) = self.cache.get(&address) {
                return name.clone();
            }
            let name = self.resolve(address);
            self.cache.insert(address, name.clone());
            name
        }

        #[cfg(target_os = "linux")]
        fn resolve(&mut self, address: usize) -> String {
            let find = |modules: &[elf::Module]| {
                modules.iter().position(|module| module.contains(address))
            };
            let index = find(&self.modules).or_else(|| {
                // A library loaded since the last look.
                self.modules = elf::modules();
                find(&self.modules)
            });
            match index {
                Some(index) => {
                    let module = &mut self.modules[index];
                    match module.symbol(address) {
                        Some(symbol) => demangle(&symbol),
                        // The kernel's own code: `clock_gettime` and the like.
                        None if module.name.starts_with("linux-vdso") => "[vdso]".to_owned(),
                        // A function the library does not export. Its start
                        // (from the unwind tables) makes one name of it.
                        None => {
                            let start = module.function_start(address);
                            format!("{}+{start:#x}", module.name)
                        }
                    }
                }
                None => format!("?+{address:#x}"),
            }
        }

        #[cfg(not(target_os = "linux"))]
        fn resolve(&mut self, address: usize) -> String {
            // SAFETY: `dladdr` fills the record or returns 0; the strings it
            // points to belong to the loaded images.
            unsafe {
                let mut info: libc::Dl_info = std::mem::zeroed();
                if libc::dladdr(address as *const c_void, &mut info) == 0 {
                    return format!("?+{address:#x}");
                }
                if !info.dli_sname.is_null() {
                    return demangle(&std::ffi::CStr::from_ptr(info.dli_sname).to_string_lossy());
                }
                let image = if info.dli_fname.is_null() {
                    "?".to_owned()
                } else {
                    let path = std::ffi::CStr::from_ptr(info.dli_fname).to_string_lossy();
                    path.rsplit('/').next().unwrap_or("?").to_owned()
                };
                format!(
                    "{image}+{:#x}",
                    address.wrapping_sub(info.dli_fbase as usize)
                )
            }
        }
    }

    /// A readable name: Rust paths without their hashes; anything else as it
    /// is.
    pub(super) fn demangle(symbol: &str) -> String {
        format!("{:#}", rustc_demangle::demangle(symbol))
    }

    /// The loaded ELF images and their symbol tables, read from the files.
    #[cfg(target_os = "linux")]
    mod elf {
        use std::fs::File;
        use std::os::unix::fs::FileExt;

        use super::*;

        pub(super) struct Module {
            /// The file name, without its directory.
            pub(super) name: String,
            path: PathBuf,
            /// Where the image is, and what to subtract for an address in
            /// the file.
            start: usize,
            end: usize,
            pub(super) bias: usize,
            /// `None`: not read yet. `Some(None)`: the file has no table.
            table: Option<Option<Table>>,
            /// Where the functions start (addresses in the file, sorted), read
            /// from the image's unwind table when first needed.
            starts: Option<Vec<u64>>,
        }

        struct Table {
            file: File,
            /// Address in the file, size, offset of the name in the file.
            functions: Vec<(u64, u64, u64)>,
        }

        impl Module {
            pub(super) fn contains(&self, address: usize) -> bool {
                (self.start..self.end).contains(&address)
            }

            /// The symbol of the function that covers `address`.
            pub(super) fn symbol(&mut self, address: usize) -> Option<String> {
                let table = self
                    .table
                    .get_or_insert_with(|| read_table(&self.path))
                    .as_ref()?;
                let target = address.wrapping_sub(self.bias) as u64;
                let after = table.functions.partition_point(|entry| entry.0 <= target);
                let (start, size, name) = *table.functions.get(after.checked_sub(1)?)?;
                if size != 0 && target >= start + size {
                    return None;
                }
                let mut buffer = [0u8; 1024];
                let read = table.file.read_at(&mut buffer, name).ok()?;
                let end = buffer[..read]
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(read);
                Some(String::from_utf8_lossy(&buffer[..end]).into_owned())
            }
        }

        impl Module {
            /// The address in the file of the start of the function that
            /// covers `address`, or of `address` itself when the image has
            /// no table that says.
            pub(super) fn function_start(&mut self, address: usize) -> u64 {
                let target = address.wrapping_sub(self.bias) as u64;
                let start = self.start;
                let starts = self.starts.get_or_insert_with(|| function_starts(start));
                let after = starts.partition_point(|start| *start <= target);
                after
                    .checked_sub(1)
                    .and_then(|index| starts.get(index))
                    .copied()
                    .unwrap_or(target)
            }
        }

        /// The function starts of the image loaded at `image_start`, from its
        /// `.eh_frame_hdr` (the sorted search table of the unwinder: one
        /// entry per function, static ones included). Read from memory, in
        /// the loader's callback, where the image cannot be unloaded.
        fn function_starts(image_start: usize) -> Vec<u64> {
            const PT_GNU_EH_FRAME: u32 = 0x6474_e550;
            // Four-byte values: an absolute count, and a table of offsets
            // from the header. What every linker writes.
            const UDATA4: u8 = 0x03;
            const DATAREL_SDATA4: u8 = 0x3b;

            struct Request {
                image_start: usize,
                starts: Vec<u64>,
            }
            unsafe extern "C" fn each(
                info: *mut libc::dl_phdr_info,
                _size: usize,
                data: *mut c_void,
            ) -> c_int {
                // SAFETY: the loader's record of one image, whose segments
                // are mapped for the time of the callback; `data` is the
                // request `function_starts` passed.
                unsafe {
                    let request = &mut *(data as *mut Request);
                    let info = &*info;
                    let bias = info.dlpi_addr as usize;
                    let headers =
                        std::slice::from_raw_parts(info.dlpi_phdr, usize::from(info.dlpi_phnum));
                    let lowest = headers
                        .iter()
                        .filter(|header| header.p_type == libc::PT_LOAD)
                        .map(|header| bias + header.p_vaddr as usize)
                        .min();
                    if lowest != Some(request.image_start) {
                        return 0;
                    }
                    let Some(header) = headers
                        .iter()
                        .find(|header| header.p_type == PT_GNU_EH_FRAME)
                    else {
                        return 1;
                    };
                    let table = std::slice::from_raw_parts(
                        (bias + header.p_vaddr as usize) as *const u8,
                        header.p_memsz as usize,
                    );
                    if table.len() < 12
                        || table[0] != 1
                        || table[2] != UDATA4
                        || table[3] != DATAREL_SDATA4
                    {
                        return 1;
                    }
                    // The pointer to `.eh_frame` is four bytes in every
                    // encoding in use; the count follows it.
                    let word = |at: usize| {
                        table.get(at..at + 4).map(|bytes| {
                            i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                        })
                    };
                    let count = word(8).unwrap_or(0) as u32 as usize;
                    for index in 0..count {
                        let Some(offset) = word(12 + index * 8) else {
                            break;
                        };
                        request
                            .starts
                            .push((header.p_vaddr as i64 + i64::from(offset)) as u64);
                    }
                }
                1
            }
            let mut request = Request {
                image_start,
                starts: Vec::new(),
            };
            // SAFETY: the callback gets the request for the time of the call.
            unsafe { libc::dl_iterate_phdr(Some(each), (&raw mut request).cast()) };
            request.starts.sort_unstable();
            request.starts
        }

        /// The images loaded now.
        pub(super) fn modules() -> Vec<Module> {
            unsafe extern "C" fn each(
                info: *mut libc::dl_phdr_info,
                _size: usize,
                data: *mut c_void,
            ) -> c_int {
                // SAFETY: the loader's record of one image and the vector
                // `modules` passed.
                unsafe {
                    let modules = &mut *(data as *mut Vec<Module>);
                    let info = &*info;
                    let bias = info.dlpi_addr as usize;
                    let (mut start, mut end) = (usize::MAX, 0);
                    for index in 0..usize::from(info.dlpi_phnum) {
                        let header = &*info.dlpi_phdr.add(index);
                        if header.p_type == libc::PT_LOAD {
                            let low = bias + header.p_vaddr as usize;
                            start = start.min(low);
                            end = end.max(low + header.p_memsz as usize);
                        }
                    }
                    let path = if info.dlpi_name.is_null() {
                        String::new()
                    } else {
                        std::ffi::CStr::from_ptr(info.dlpi_name)
                            .to_string_lossy()
                            .into_owned()
                    };
                    // The program itself has no name in the list.
                    let (name, path) = if path.is_empty() && modules.is_empty() {
                        ("strizh".to_owned(), PathBuf::from("/proc/self/exe"))
                    } else {
                        let name = path.rsplit('/').next().unwrap_or("?").to_owned();
                        (name, PathBuf::from(path))
                    };
                    if start < end {
                        modules.push(Module {
                            name,
                            path,
                            start,
                            end,
                            bias,
                            table: None,
                            starts: None,
                        });
                    }
                }
                0
            }
            let mut modules: Vec<Module> = Vec::new();
            // SAFETY: the callback gets the vector for the time of the call.
            unsafe { libc::dl_iterate_phdr(Some(each), (&raw mut modules).cast()) };
            modules
        }

        /// The function symbols of a 64-bit little-endian ELF file: `.symtab`
        /// when the file has one (`strip --strip-debug` keeps it), otherwise
        /// the exported ones of `.dynsym`. Only the two tables are read, not
        /// the file.
        fn read_table(path: &std::path::Path) -> Option<Table> {
            const SHT_SYMTAB: u32 = 2;
            const SHT_DYNSYM: u32 = 11;
            const STT_FUNC: u8 = 2;
            const STT_GNU_IFUNC: u8 = 10;

            let file = File::open(path).ok()?;
            let read = |offset: u64, size: usize| {
                let mut buffer = vec![0u8; size];
                file.read_exact_at(&mut buffer, offset).ok()?;
                Some(buffer)
            };
            let u16_at = |data: &[u8], at: usize| {
                Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
            };
            let u32_at = |data: &[u8], at: usize| {
                Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
            };
            let u64_at = |data: &[u8], at: usize| {
                Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?))
            };

            let header = read(0, 64)?;
            if header[..4] != *b"\x7fELF" || header[4] != 2 || header[5] != 1 {
                return None;
            }
            let section_offset = u64_at(&header, 0x28)?;
            let section_size = usize::from(u16_at(&header, 0x3a)?);
            let section_count = usize::from(u16_at(&header, 0x3c)?);
            if section_size < 64 || section_count == 0 {
                return None;
            }
            let sections = read(section_offset, section_size * section_count)?;
            let section =
                |index: usize| sections.get(index * section_size..(index + 1) * section_size);
            let find = |kind: u32| {
                (0..section_count)
                    .find(|index| section(*index).and_then(|data| u32_at(data, 4)) == Some(kind))
            };
            let symbols = section(find(SHT_SYMTAB).or_else(|| find(SHT_DYNSYM))?)?;
            let strings = section(u32_at(symbols, 0x28)? as usize)?;
            let strings_offset = u64_at(strings, 0x18)?;
            let strings_size = u64_at(strings, 0x20)?;
            let entry_size = u64_at(symbols, 0x38)? as usize;
            let size = u64_at(symbols, 0x20)? as usize;
            // Not a file to trust blindly: a table of gigabytes is not read.
            if entry_size < 24 || size > 1 << 30 {
                return None;
            }
            let data = read(u64_at(symbols, 0x18)?, size)?;

            let mut functions = Vec::new();
            for entry in data.chunks_exact(entry_size) {
                let kind = entry[4] & 0xf;
                let name = u64::from(u32_at(entry, 0)?);
                let defined = u16_at(entry, 6)? != 0;
                let value = u64_at(entry, 8)?;
                if (kind == STT_FUNC || kind == STT_GNU_IFUNC)
                    && defined
                    && value != 0
                    && name < strings_size
                {
                    functions.push((value, u64_at(entry, 16)?, strings_offset + name));
                }
            }
            functions.sort_unstable();
            Some(Table { file, functions })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    #[allow(dead_code)]
    enum Update {
        NewMessage(String),
        ChatPosition { order: i64 },
        Plain,
    }

    #[test]
    fn the_variant_name_is_the_first_identifier() {
        assert_eq!(
            variant_name(&Update::NewMessage("secret text".to_owned())),
            "NewMessage"
        );
        assert_eq!(
            variant_name(&Update::ChatPosition { order: 7 }),
            "ChatPosition"
        );
        assert_eq!(variant_name(&Update::Plain), "Plain");
        assert_eq!(variant_name(&"quoted"), "unknown");
        assert_eq!(variant_name(&42), "42");
    }

    #[test]
    fn our_functions_are_told_from_the_rest() {
        assert!(is_ours(
            "strizh::ui::session::sidebar::row::Row::set_item"
        ));
        assert!(is_ours(
            "<glib::subclass::basic::ClassStruct<strizh::ui::Row> as gtk4::WidgetClassExt>::x"
        ));
        assert!(!is_ours("gtk_widget_measure"));
        assert!(!is_ours(
            "strizh::utils::stall_stats::sampler::handler"
        ));
        assert!(is_ours("strizh::utils::stall_stats::test_block"));
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(cut("short"), "short");
        let long = "x".repeat(NAME_LIMIT + 10);
        let cut = cut(&long);
        assert_eq!(cut.chars().count(), NAME_LIMIT + 1);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn rust_symbols_are_demangled() {
        assert_eq!(
            symbols::demangle("_RNvNtCs1234_7mycrate3foo3bar"),
            "mycrate::foo::bar"
        );
        assert_eq!(
            symbols::demangle("_ZN7mycrate3foo3bar17h0123456789abcdefE"),
            "mycrate::foo::bar"
        );
        assert_eq!(
            symbols::demangle("gtk_widget_measure"),
            "gtk_widget_measure"
        );
    }

    #[test]
    fn a_report_counts_and_ranks() {
        let names: Vec<String> = [
            "pango_layout_get_extents",
            "gtk_widget_measure",
            "strizh::ui::session::sidebar::row::Row::set_item",
            "g_main_context_dispatch",
            "strizh::utils::stall_stats::test_block",
            "strizh::application::Application::run",
        ]
        .map(str::to_owned)
        .to_vec();
        let stalls = [
            Stall {
                wall_ns: 250_000_000,
                cpu_ns: 240_000_000,
                frame_ns: 200_000_000,
            },
            Stall {
                wall_ns: 60_000_000,
                cpu_ns: 5_000_000,
                frame_ns: 0,
            },
        ];
        let samples = vec![
            (PHASE_LAYOUT, vec![0, 1, 2, 3, 5]),
            (PHASE_LAYOUT, vec![0, 1, 2, 3, 5]),
            (PHASE_PAINT, vec![1, 2, 3, 5]),
            (PHASE_NONE, vec![4, 3, 5]),
        ];
        let timers = vec![(
            Cow::Borrowed("sidebar.row.bind"),
            Timer {
                count: 40,
                total_ns: 61_000_000,
                max_ns: 4_400_000,
            },
        )];
        let meta = Meta {
            lost: 1,
            skipped: 2,
            handler_ns: 160_000,
            handler_max_ns: 70_000,
            in_progress_ns: 0,
            threshold_ns: 24_000_000,
            timers_ns: 10_200_000_000,
        };
        let lines = format_report(&stalls, &samples, &names, &timers, &meta);
        assert_eq!(
            lines,
            [
                "stall-stats: stalls=2 total_ms=310.0 max_ms=250.0 cpu_ms=245.0 \
                 in_frame=1/250.0ms other=1/60.0ms samples=4 lost=1 skipped=2 \
                 phases=other:1,events:0,update:0,layout:2,paint:1,after-paint:0 \
                 sample_us=40/70 in_progress_ms=0 threshold_ms=24",
                "stall-stats: ours 3 75.0% strizh::ui::session::sidebar::row::Row::set_item",
                "stall-stats: ours 1 25.0% strizh::utils::stall_stats::test_block",
                "stall-stats: leaf 2 50.0% pango_layout_get_extents",
                "stall-stats: leaf 1 25.0% gtk_widget_measure",
                "stall-stats: leaf 1 25.0% strizh::utils::stall_stats::test_block",
                "stall-stats: stack 2 50.0% phase=layout \
                 strizh::application::Application::run;g_main_context_dispatch;\
                 strizh::ui::session::sidebar::row::Row::set_item;gtk_widget_measure;\
                 pango_layout_get_extents",
                "stall-stats: stack 1 25.0% phase=paint \
                 strizh::application::Application::run;g_main_context_dispatch;\
                 strizh::ui::session::sidebar::row::Row::set_item;gtk_widget_measure",
                "stall-stats: stack 1 25.0% phase=other \
                 strizh::application::Application::run;g_main_context_dispatch;\
                 strizh::utils::stall_stats::test_block",
                "stall-stats: timers span_s=10.2 sidebar.row.bind=40/61.0/4.4",
            ]
        );
    }

    #[test]
    fn a_report_without_samples_has_only_the_counters() {
        let stalls = [Stall {
            wall_ns: 30_000_000,
            cpu_ns: 30_000_000,
            frame_ns: 30_000_000,
        }];
        let lines = format_report(&stalls, &[], &[], &[], &Meta::default());
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("stall-stats: stalls=1 total_ms=30.0 max_ms=30.0"));
    }
}
