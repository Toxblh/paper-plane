//! One line per turn of the main loop that took long, in the log, for
//! judging single actions (opening a chat, a menu, a panel) rather than a
//! steady scroll: [`super::frame_stats`] gives percentiles over five seconds,
//! in which the one long frame of an action disappears.
//!
//! Off by default and free then: no source, nothing connected. Switched on
//! by `PAPER_PLANE_FRAME_LOG=<ms>` in the environment: every turn of the
//! main loop (from the return of one poll to the start of the next) that
//! took at least that long is written to stderr, prefixed `frame-log:`:
//!
//! ```text
//! frame-log: t=1767193000123.4 turn=7.31 cpu=6.80 frame=5.90 (update=0.42 layout=3.10 paint=2.31 after=0.07) spans: picker.build=1.20
//! ```
//!
//! - `t`: wall clock at the end of the turn, milliseconds since the epoch,
//!   so that a script can tell which action a line belongs to;
//! - `turn`: the whole turn: every source dispatched in it, the frame
//!   included. This is what delays the next frame;
//! - `cpu`: the CPU time the main thread used in the turn. Less than `turn`
//!   by what it waited for (the GPU driver, a lock, a core); on a machine
//!   that is busy with something else this is the number to compare;
//! - `frame`: the frames of the turn (normally one), from the frame clock's
//!   `before-paint` to its `after-paint`, and where that went: `update`
//!   (tick callbacks, animations), `layout` (style validation and
//!   allocation), `paint` (snapshot and the renderer's submission);
//! - `spans`: the explicit timers ([`span`]) that ended in the turn, summed
//!   by name, with the number of times when more than once;
//! - `css=visited/computed/cached`: with a GTK built for measuring (one
//!   that exports `pp_gtk_css_counters`; the stock library has no such
//!   function and the field is left out): the CSS nodes the style validation
//!   visited in the turn, the styles it computed from the style sheets and
//!   the ones it took from GTK's cache of styles. With `PP_GTK_CSS_TRACE=1`
//!   such a GTK also says whose styles were computed, as
//!   `region/WidgetType=count`.
//!
//! Names of code only: nothing from the account is ever logged.

use std::cell::Cell;
use std::cell::RefCell;
use std::os::raw::c_int;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering::Relaxed;
use std::time::Instant;

use gtk::glib;
use gtk::prelude::*;

static LIVE: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct Turn {
    started: Cell<Option<Instant>>,
    frames: Cell<u32>,
    frame_start: Cell<Option<Instant>>,
    phase_start: Cell<Option<Instant>>,
    frame_ms: Cell<f64>,
    update_ms: Cell<f64>,
    layout_ms: Cell<f64>,
    paint_ms: Cell<f64>,
    after_ms: Cell<f64>,
    spans: RefCell<Vec<(&'static str, u32, f64)>>,
    threshold_ms: Cell<f64>,
    css: Cell<[u64; 3]>,
    cpu_ns: Cell<u64>,
}

type CssCounters = unsafe extern "C" fn(*mut u64);
type CssTraceTake = unsafe extern "C" fn() -> *mut std::os::raw::c_char;

/// The counters of a GTK built for measuring, if this is one.
fn css_counters() -> Option<[u64; 3]> {
    static FUNCTION: std::sync::OnceLock<Option<CssCounters>> = std::sync::OnceLock::new();
    let function = (*FUNCTION.get_or_init(|| {
        // SAFETY: a lookup by name in the libraries already loaded; the
        // function, where it exists, has this signature.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"pp_gtk_css_counters".as_ptr());
            (!symbol.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, CssCounters>(symbol))
        }
    }))?;
    let mut out = [0u64; 3];
    // SAFETY: the function writes three counters.
    unsafe { function(out.as_mut_ptr()) };
    Some(out)
}

/// Whose styles such a GTK computed since the last call.
fn css_trace() -> Option<String> {
    static FUNCTION: std::sync::OnceLock<Option<CssTraceTake>> = std::sync::OnceLock::new();
    let function = (*FUNCTION.get_or_init(|| {
        // SAFETY: as in `css_counters`.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"pp_gtk_css_trace_take".as_ptr());
            (!symbol.is_null()).then(|| std::mem::transmute::<*mut libc::c_void, CssTraceTake>(symbol))
        }
    }))?;
    // SAFETY: the function returns a string of GLib's allocator, or null.
    unsafe {
        let text = function();
        if text.is_null() {
            return None;
        }
        let owned = std::ffi::CStr::from_ptr(text).to_string_lossy().into_owned();
        glib::ffi::g_free(text.cast());
        Some(owned)
    }
}

thread_local! {
    static TURN: Turn = Turn::default();
}

fn threshold_from_env() -> Option<f64> {
    let value = std::env::var("PAPER_PLANE_FRAME_LOG").ok()?;
    value.trim().parse::<f64>().ok().filter(|ms| *ms >= 0.0)
}

/// Call once at application start-up, on the main thread.
pub(crate) fn init(app: &impl IsA<gtk::Application>) {
    let Some(threshold) = threshold_from_env() else {
        return;
    };
    TURN.with(|turn| turn.threshold_ms.set(threshold));
    LIVE.store(true, Relaxed);
    attach_source();
    let app = app.as_ref();
    app.connect_window_added(|_, window| watch(window));
    for window in app.windows() {
        watch(&window);
    }
    eprintln!("frame-log: on, turns of {threshold} ms and more");
}

/// Times the code up to the drop of the returned guard under `name`. Costs
/// one atomic load while the log is off. Main thread only: elsewhere the
/// time is not recorded.
pub(crate) fn span(name: &'static str) -> Span {
    if !LIVE.load(Relaxed) {
        return Span(None);
    }
    Span(Some((name, Instant::now())))
}

/// Adds `n` to the counter `name` of the turn's line (shown as `name=n`).
pub(crate) fn count(name: &'static str, n: u32) {
    if LIVE.load(Relaxed) {
        add(name, n, 0.0);
    }
}

#[must_use]
pub(crate) struct Span(Option<(&'static str, Instant)>);

impl Drop for Span {
    fn drop(&mut self) {
        if let Some((name, started)) = self.0.take() {
            add(name, 1, started.elapsed().as_secs_f64() * 1000.0);
        }
    }
}

fn add(name: &'static str, n: u32, ms: f64) {
    let _ = TURN.try_with(|turn| {
        let Ok(mut spans) = turn.spans.try_borrow_mut() else {
            return;
        };
        if turn.started.get().is_none() {
            return;
        }
        match spans.iter_mut().find(|span| span.0 == name) {
            Some(span) => {
                span.1 += n;
                span.2 += ms;
            }
            None => spans.push((name, n, ms)),
        }
    });
}

fn watch(window: &gtk::Window) {
    let attach = |window: &gtk::Window| {
        let Some(clock) = window.frame_clock() else {
            return;
        };
        // SAFETY: a marker of our own on the clock, read back as the type
        // it was stored with.
        unsafe {
            if clock.data::<bool>("strizh-frame-log").is_some() {
                return;
            }
            clock.set_data("strizh-frame-log", true);
        }
        clock.connect_before_paint(|_| {
            TURN.with(|turn| {
                let now = Instant::now();
                turn.frame_start.set(Some(now));
                turn.phase_start.set(Some(now));
            });
        });
        // Connected after GTK's own handlers: these run when the phase is done.
        clock.connect_update(|_| phase_done(|turn| &turn.update_ms));
        clock.connect_layout(|_| phase_done(|turn| &turn.layout_ms));
        clock.connect_paint(|_| phase_done(|turn| &turn.paint_ms));
        clock.connect_after_paint(|_| {
            phase_done(|turn| &turn.after_ms);
            TURN.with(|turn| {
                if let Some(started) = turn.frame_start.take() {
                    turn.frames.set(turn.frames.get() + 1);
                    turn.frame_ms
                        .set(turn.frame_ms.get() + started.elapsed().as_secs_f64() * 1000.0);
                }
            });
        });
    };
    window.connect_realize(attach);
    if window.is_realized() {
        attach(window);
    }
}

fn phase_done(cell: impl Fn(&Turn) -> &Cell<f64>) {
    TURN.with(|turn| {
        let now = Instant::now();
        if let Some(started) = turn.phase_start.replace(Some(now)) {
            let cell = cell(turn);
            cell.set(cell.get() + (now - started).as_secs_f64() * 1000.0);
        }
    });
}

fn turn_begins() {
    TURN.with(|turn| {
        turn.started.set(Some(Instant::now()));
        turn.cpu_ns.set(super::stall_stats::thread_cpu_ns());
        if let Some(css) = css_counters() {
            turn.css.set(css);
        }
    });
}

fn turn_ends() {
    TURN.with(|turn| {
        let Some(started) = turn.started.take() else {
            return;
        };
        let turn_ms = started.elapsed().as_secs_f64() * 1000.0;
        let cpu_ms =
            super::stall_stats::thread_cpu_ns().saturating_sub(turn.cpu_ns.get()) as f64 / 1e6;
        let frames = turn.frames.take();
        let frame_ms = turn.frame_ms.take();
        let update = turn.update_ms.take();
        let layout = turn.layout_ms.take();
        let paint = turn.paint_ms.take();
        let after = turn.after_ms.take();
        let spans = std::mem::take(&mut *turn.spans.borrow_mut());
        let css = css_counters().map(|now| {
            let before = turn.css.get();
            [now[0] - before[0], now[1] - before[1], now[2] - before[2]]
        });
        if turn_ms < turn.threshold_ms.get() {
            return;
        }
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or_default();
        let mut line = format!("frame-log: t={wall:.1} turn={turn_ms:.2} cpu={cpu_ms:.2}");
        if frames > 0 {
            line.push_str(&format!(
                " frame={frame_ms:.2} (update={update:.2} layout={layout:.2} paint={paint:.2} after={after:.2})"
            ));
            if frames > 1 {
                line.push_str(&format!(" frames={frames}"));
            }
        }
        if let Some([visited, computed, cached]) = css
            && visited + computed + cached > 0
        {
            line.push_str(&format!(" css={visited}/{computed}/{cached}"));
            if computed > 0
                && let Some(trace) = css_trace()
            {
                line.push_str(&format!(" [{}]", trace.trim()));
            }
        }
        if !spans.is_empty() {
            line.push_str(" spans:");
            for (name, n, ms) in spans {
                if ms == 0.0 {
                    line.push_str(&format!(" {name}={n}"));
                } else if n > 1 {
                    line.push_str(&format!(" {name}={ms:.2}/{n}"));
                } else {
                    line.push_str(&format!(" {name}={ms:.2}"));
                }
            }
        }
        eprintln!("{line}");
    });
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

/// Before every poll of the main context: the turn is over.
unsafe extern "C" fn source_prepare(
    _source: *mut glib::ffi::GSource,
    timeout: *mut c_int,
) -> glib::ffi::gboolean {
    if !timeout.is_null() {
        // SAFETY: GLib's own out parameter. No timeout: this source wakes
        // nothing.
        unsafe { *timeout = -1 };
    }
    turn_ends();
    glib::ffi::GFALSE
}

/// After every poll of the main context: a turn begins.
unsafe extern "C" fn source_check(_source: *mut glib::ffi::GSource) -> glib::ffi::gboolean {
    turn_begins();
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

fn attach_source() {
    // SAFETY: GLib only reads the functions; the source is a plain `GSource`
    // attached to the default context, which the main thread owns, and it
    // lives as long as the process.
    unsafe {
        let source = glib::ffi::g_source_new(
            &SOURCE_FUNCS.0 as *const _ as *mut _,
            size_of::<glib::ffi::GSource>() as u32,
        );
        glib::ffi::g_source_set_name(source, c"strizh frame-log".as_ptr());
        glib::ffi::g_source_set_priority(source, c_int::MIN);
        glib::ffi::g_source_attach(source, std::ptr::null_mut());
    }
}
