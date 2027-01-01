//! What a frame of the chat list costs, counted where the work is done.
//!
//! Counters are plain cells of the main thread and always on: an increment
//! costs less than the clock read next to it. They are read by the bench
//! below and by nothing else.
//!
//! The bench is the widget action `sidebar.bench` (Devel builds only), with
//! a string `"PIXELS_PER_FRAME:FRAMES"`:
//!
//! ```sh
//! build-aux/dev-drive.sh action-s sidebar.bench 12.5:600
//! cat "$CACHE_DIR/sidebar-bench.txt"
//! ```
//!
//! With 0 pixels nothing is scrolled: the frames of whatever else happens
//! meanwhile (a folder switch, new messages) are recorded.
//!
//! Unlike `auto-bench-list` it moves the list by a fixed distance per frame
//! instead of per second, so a frame does the same work whatever the rate
//! frames come at (a window nobody can see gets about five a second on
//! macOS), and it gives the main thread's CPU time per phase of the frame
//! next to the wall time: the wall time of a frame that waits for a display
//! that is asleep says nothing.
//!
//! Phases are those of the frame clock: `update` (tick callbacks, the
//! adjustment moves), `layout` (style validation, measure, allocation, and
//! the rows the list binds while it is allocated), `paint` (snapshot, the
//! renderer, the submit). Inside them, the pager's own allocation and
//! snapshot and the row binds are timed by the counters.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gtk::glib;
use gtk::prelude::*;

use crate::utils;

/// Whether `PAPER_PLANE_SIDEBAR_OFF` (a comma-separated list) names `what`:
/// each thing this module's users do to save work can be switched off by its
/// name there, to compare with and without it on one build.
///
/// - `early-style`: rows get their style contexts when they are made
/// - `pool`: rows are built ahead and kept (`row_pool.rs`)
/// - `premeasure`: rows brought up to date off screen are measured there
/// - `prepare-all`: pages are made ahead for the two neighbours only
/// - `hide-pages`: rows of pages that are not shown stay visible to GTK
/// - `canvas`: the chat list is a `GtkGridView`, as before (`canvas_list.rs`)
/// - `prepare`: cells are made ready in the frame that first shows them
/// - `draw-ahead`: a cell made ready between frames is first drawn by the
///   frame that shows it
/// - `lead`: the cells made ready ahead do not follow the speed of the scroll
/// - `defer-mapped`: a row on screen shows a change of its chat at once,
///   also while the list moves
/// - `keep-bound`: a cell that leaves the list gives its chat up at once
/// - `rest-pages`: the pages of the neighbouring folders stay unmapped
///   until they are shown (`folder_pager.rs`)
/// - `hover-freeze`: the cells take the pointer while the list moves
/// - `pointer`: the chat list takes no pointer at all (for measuring)
pub(crate) fn off(what: &str) -> bool {
    thread_local! {
        static OFF: Vec<String> = std::env::var("PAPER_PLANE_SIDEBAR_OFF")
            .map(|value| value.split(',').map(|name| name.trim().to_owned()).collect())
            .unwrap_or_default();
    }
    OFF.with(|off| off.iter().any(|name| name == what))
}

/// What is counted. A timer adds its time and one event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Stat {
    /// A row made from the template.
    RowSetup,
    /// A row brought up to date with its item.
    RowBind,
    /// A row given no item.
    RowUnbind,
    /// The pager's allocation (the list, its rows) and snapshot.
    PagerAllocate,
    PagerSnapshot,
    /// A row measured, allocated and drawn.
    RowMeasure,
    RowAllocate,
    RowSnapshot,
    /// The row pool (`row_pool.rs`): a spare row handed out, a row built
    /// in the frame because there was none, a spare row built in idle time,
    /// and a spare row that turned out to be in use.
    PoolHit,
    PoolMiss,
    PoolBuild,
    PoolBad,
    /// A row measured ahead of the frame that shows it.
    Premeasure,
    /// The canvas list (`canvas_list.rs`). Its allocation in a frame.
    ListAllocate,
    /// A cell made ready between frames, and one made ready inside a frame
    /// because the view had reached it (a miss of the former).
    CellPrepare,
    CellUrgent,
    /// A cell on screen whose chat changed, laid out and drawn again
    /// between frames.
    CellRefresh,
    /// Where a cell that was needed came from: the one that last showed
    /// the same chat, one without a chat, a new one, one that showed
    /// another chat, a new one above the ceiling.
    CellSame,
    CellBlank,
    CellBuilt,
    CellRebound,
    CellOver,
    /// A cell made while nothing else was to do.
    CellWarm,
    /// A cell given another place (its chat moved in the list).
    CellMove,
    /// A cell taken off the list.
    CellRelease,
    /// The mapped cells gone through in a frame because one asked for a
    /// layout, and the canvas' picture put together from its cells.
    CanvasRelayout,
    CanvasSnapshot,
    /// A change of the model taken over.
    ModelChange,
    /// The self-check found the list out of step with its model.
    CheckBad,
    /// A change of a chat on screen left for the time between frames.
    RowDeferred,
    /// A folder page shown that rested mapped beside the one on screen.
    PageRested,
}

const STATS: usize = Stat::PageRested as usize + 1;

const NAMES: [&str; STATS] = [
    "row.setup",
    "row.bind",
    "row.unbind",
    "pager.allocate",
    "pager.snapshot",
    "row.measure",
    "row.allocate",
    "row.snapshot",
    "pool.hit",
    "pool.miss",
    "pool.build",
    "pool.bad",
    "premeasure",
    "list.allocate",
    "cell.prepare",
    "cell.urgent",
    "cell.refresh",
    "cell.same",
    "cell.blank",
    "cell.built",
    "cell.rebound",
    "cell.over",
    "cell.warm",
    "cell.move",
    "cell.release",
    "canvas.relayout",
    "canvas.snapshot",
    "model.change",
    "check.bad",
    "row.deferred",
    "page.rested",
];

thread_local! {
    static COUNTS: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
    static NANOS: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
    /// The longest single event of each kind.
    static LONGEST: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
}

pub(crate) fn count(stat: Stat) {
    COUNTS.with(|counts| {
        let cell = &counts[stat as usize];
        cell.set(cell.get() + 1);
    });
}

thread_local! {
    /// When the chat list last moved or was drawn.
    static ACTIVITY: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Notes that the chat list is being laid out or drawn: work that can wait
/// stays out of the way for a moment (see [`since_activity`]).
pub(crate) fn note_activity() {
    ACTIVITY.set(Some(Instant::now()));
}

/// How long ago the chat list was last laid out or drawn.
pub(crate) fn since_activity() -> std::time::Duration {
    ACTIVITY
        .get()
        .map_or(std::time::Duration::MAX, |at| at.elapsed())
}

thread_local! {
    /// When the next frame of a chat list that moves is due (monotonic, µs).
    static FRAME_DUE: Cell<i64> = const { Cell::new(0) };
}

/// Notes when the frame after the one being laid out is due.
pub(crate) fn set_frame_due(due: i64) {
    FRAME_DUE.set(due);
}

/// When the next frame is due, if a chat list is being scrolled: work
/// between frames ends before it.
pub(crate) fn frame_due() -> Option<i64> {
    let due = FRAME_DUE.get();
    (due > glib::monotonic_time()).then_some(due)
}

/// Whether a chat list was laid out or drawn a moment ago: frames are
/// being made, and what can wait is left for the time between them.
pub(crate) fn frames_running() -> bool {
    since_activity() < std::time::Duration::from_millis(60)
}

/// Adds the time until it is dropped, and one event.
pub(crate) struct Timer(Stat, Instant);

pub(crate) fn timer(stat: Stat) -> Timer {
    Timer(stat, Instant::now())
}

impl Drop for Timer {
    fn drop(&mut self) {
        let ns = self.1.elapsed().as_nanos() as u64;
        let index = self.0 as usize;
        count(self.0);
        NANOS.with(|nanos| nanos[index].set(nanos[index].get() + ns));
        LONGEST.with(|longest| longest[index].set(longest[index].get().max(ns)));
    }
}

#[derive(Clone, Copy)]
struct Snapshot {
    counts: [u64; STATS],
    nanos: [u64; STATS],
}

fn snapshot() -> Snapshot {
    Snapshot {
        counts: COUNTS.with(|counts| std::array::from_fn(|i| counts[i].get())),
        nanos: NANOS.with(|nanos| std::array::from_fn(|i| nanos[i].get())),
    }
}

/// The counters since `since`, one per line: events, events per frame, ms
/// per frame, µs per event, and the longest event of the run in µs.
fn format_counters(since: &Snapshot, frames: usize) -> String {
    let now = snapshot();
    let frames = frames.max(1) as f64;
    let mut out = String::new();
    for index in 0..STATS {
        let n = now.counts[index] - since.counts[index];
        let ns = now.nanos[index] - since.nanos[index];
        if n == 0 {
            continue;
        }
        let longest = LONGEST.with(|longest| longest[index].get());
        out.push_str(&format!(
            "counter {:<15} n {:>6} per_frame {:>6.2} ms_per_frame {:>6.3} us_each {:>7.1} max_us {:>7.1}\n",
            NAMES[index],
            n,
            n as f64 / frames,
            ns as f64 / 1e6 / frames,
            ns as f64 / 1e3 / n as f64,
            longest as f64 / 1e3,
        ));
    }
    out
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            wall: [0; 3],
            cpu: [0; 3],
            setups: 0,
            binds: 0,
            inside: [(0, 0); STATS],
        }
    }
}

fn rows_so_far() -> (u64, u64) {
    COUNTS.with(|counts| {
        (
            counts[Stat::RowSetup as usize].get(),
            counts[Stat::RowBind as usize].get(),
        )
    })
}

/// One frame of a run: wall and CPU nanoseconds of its three phases.
#[derive(Clone, Copy)]
struct Frame {
    wall: [u64; 3],
    cpu: [u64; 3],
    /// Rows made and rows brought up to date since the frame before.
    setups: u64,
    binds: u64,
    /// What the counters gained inside the frame: events and nanoseconds.
    inside: [(u32, u32); STATS],
}

fn summary(values: &mut [f64]) -> String {
    values.sort_by(|a, b| a.total_cmp(b));
    let at = |q: f64| {
        values
            .get(((values.len() as f64 - 1.0) * q).round() as usize)
            .copied()
            .unwrap_or(0.0)
    };
    let mean = if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    };
    format!(
        "mean {:.3} p50 {:.3} p95 {:.3} p99 {:.3} max {:.3}",
        mean,
        at(0.5),
        at(0.95),
        at(0.99),
        values.last().copied().unwrap_or(0.0),
    )
}

fn report(frames: &[Frame], pixels: f64, since: &Snapshot, turns: u32) -> String {
    let ms = |ns: u64| ns as f64 / 1e6;
    let mut out = format!(
        "px_per_frame: {pixels}\nframes: {}\nturns: {turns}\n",
        frames.len()
    );
    let total = |frame: &Frame, cpu: bool| -> f64 {
        ms(if cpu { frame.cpu } else { frame.wall }.iter().sum())
    };
    for (name, cpu) in [("cpu_ms ", true), ("wall_ms", false)] {
        let mut all: Vec<f64> = frames.iter().map(|frame| total(frame, cpu)).collect();
        out.push_str(&format!("frame {name} {}\n", summary(&mut all)));
        for limit in [1.0, 2.0, 4.0, 8.0] {
            out.push_str(&format!(
                "frames_over_{limit}ms {name} {}\n",
                all.iter().filter(|value| **value > limit).count()
            ));
        }
        for (index, phase) in ["update", "layout", "paint "].into_iter().enumerate() {
            let mut values: Vec<f64> = frames
                .iter()
                .map(|frame| {
                    ms(if cpu {
                        frame.cpu[index]
                    } else {
                        frame.wall[index]
                    })
                })
                .collect();
            out.push_str(&format!("phase {phase} {name} {}\n", summary(&mut values)));
        }
    }
    // The frames that took longest, with what the list did before them.
    let mut order: Vec<usize> = (0..frames.len()).collect();
    order.sort_by(|a, b| total(&frames[*b], true).total_cmp(&total(&frames[*a], true)));
    for index in order.into_iter().take(30) {
        let frame = &frames[index];
        out.push_str(&format!(
            "worst frame {index:>5} cpu_ms {:.3} update {:.3} layout {:.3} paint {:.3} wall_ms {:.3} rows_made {} rows_bound {}\n",
            total(frame, true),
            ms(frame.cpu[0]),
            ms(frame.cpu[1]),
            ms(frame.cpu[2]),
            total(frame, false),
            frame.setups,
            frame.binds,
        ));
        let inside: Vec<String> = (0..STATS)
            .filter(|stat| frame.inside[*stat].0 > 0)
            .map(|stat| {
                let (n, ns) = frame.inside[stat];
                format!("{}={}/{:.3}", NAMES[stat], n, f64::from(ns) / 1e6)
            })
            .collect();
        out.push_str(&format!("      inside (n/ms): {}\n", inside.join(" ")));
    }
    // What the counters gained inside frames only: the rest of each total
    // below was done between frames.
    for stat in 0..STATS {
        let n: u64 = frames.iter().map(|frame| u64::from(frame.inside[stat].0)).sum();
        let ns: u64 = frames.iter().map(|frame| u64::from(frame.inside[stat].1)).sum();
        if n > 0 {
            out.push_str(&format!(
                "in_frames {:<15} n {:>6} ms_per_frame {:>6.3}\n",
                NAMES[stat],
                n,
                ns as f64 / 1e6 / frames.len().max(1) as f64,
            ));
        }
    }
    out.push_str(&format_counters(since, frames.len()));
    out
}

/// Scrolls the longest chat list on screen under `root` by `pixels` each
/// frame for `count` frames, turning at the ends, and writes what the frames
/// cost to `sidebar-bench.txt` in the automation directory.
pub(crate) fn run(root: &gtk::Widget, pixels: f64, count: usize) {
    let path = crate::automation::output_dir().join("sidebar-bench.txt");
    let _ = std::fs::remove_file(&path);

    let mut found: Option<gtk::Adjustment> = None;
    let range = |adjustment: &gtk::Adjustment| {
        adjustment.upper() - adjustment.page_size() - adjustment.lower()
    };
    utils::for_each_descendant::<_, super::ChatList>(root, &mut |list| {
        let adjustment = utils::descendant::<_, gtk::ScrolledWindow>(list)
            .filter(|_| list.is_mapped())
            .map(|scrolled| scrolled.vadjustment());
        if let Some(adjustment) = adjustment
            && found
                .as_ref()
                .is_none_or(|best| range(&adjustment) > range(best))
        {
            found = Some(adjustment);
        }
    });
    // Standing still needs no list: that is how the frames of start-up and
    // of a folder switch are recorded (`PAPER_PLANE_SIDEBAR_BENCH`).
    let (adjustment, Some(clock)) = (found, root.frame_clock()) else {
        let _ = std::fs::write(&path, "error: no frame clock\n");
        return;
    };
    if adjustment.is_none() && pixels != 0.0 {
        let _ = std::fs::write(&path, "error: no chat list on screen\n");
        return;
    }

    struct Run {
        frames: Vec<Frame>,
        current: Frame,
        mark: Option<(Instant, u64)>,
        /// The counters when the frame began.
        began: Snapshot,
        /// Rows made and bound when the frame before ended.
        rows: (u64, u64),
        direction: f64,
        turns: u32,
        since: Snapshot,
        handlers: Vec<glib::SignalHandlerId>,
    }
    let run = Rc::new(RefCell::new(Run {
        frames: Vec::with_capacity(count),
        current: Frame::default(),
        mark: None,
        began: snapshot(),
        rows: rows_so_far(),
        direction: 1.0,
        turns: 0,
        since: snapshot(),
        handlers: Vec::new(),
    }));

    // The handlers are connected after GTK's own, so each runs when the
    // phase's work is done.
    let lap = |run: &Rc<RefCell<Run>>, phase: usize| {
        let mut run = run.borrow_mut();
        let now = (Instant::now(), utils::stall_stats::thread_cpu_ns());
        if let Some((wall, cpu)) = run.mark.replace(now) {
            run.current.wall[phase] += (now.0 - wall).as_nanos() as u64;
            run.current.cpu[phase] += now.1.saturating_sub(cpu);
        }
    };
    let handlers = vec![
        clock.connect_before_paint({
            let run = run.clone();
            move |_| {
                let mut run = run.borrow_mut();
                run.current = Frame::default();
                run.began = snapshot();
                run.mark = Some((Instant::now(), utils::stall_stats::thread_cpu_ns()));
            }
        }),
        clock.connect_update({
            let run = run.clone();
            move |_| lap(&run, 0)
        }),
        clock.connect_layout({
            let run = run.clone();
            move |_| lap(&run, 1)
        }),
        clock.connect_paint({
            let run = run.clone();
            move |_| lap(&run, 2)
        }),
        clock.connect_after_paint({
            let run = run.clone();
            move |_| {
                lap(&run, 2);
                let mut run = run.borrow_mut();
                if run.mark.take().is_some() {
                    let rows = rows_so_far();
                    let mut frame = run.current;
                    frame.setups = rows.0 - run.rows.0;
                    frame.binds = rows.1 - run.rows.1;
                    let now = snapshot();
                    frame.inside = std::array::from_fn(|stat| {
                        (
                            (now.counts[stat] - run.began.counts[stat]) as u32,
                            (now.nanos[stat] - run.began.nanos[stat]) as u32,
                        )
                    });
                    run.rows = rows;
                    run.frames.push(frame);
                }
            }
        }),
    ];
    run.borrow_mut().handlers = handlers;

    root.add_tick_callback(move |_, clock| {
        let done = run.borrow().frames.len() >= count;
        if done {
            let mut run = run.borrow_mut();
            for handler in run.handlers.drain(..) {
                clock.disconnect(handler);
            }
            let text = report(&run.frames, pixels, &run.since, run.turns);
            if let Err(e) = std::fs::write(&path, text) {
                log::warn!("sidebar bench: failed to write {}: {e:?}", path.display());
            }
            return glib::ControlFlow::Break;
        }
        let Some(adjustment) = adjustment.as_ref().filter(|_| pixels != 0.0) else {
            return glib::ControlFlow::Continue;
        };
        let (lower, upper) = (
            adjustment.lower(),
            adjustment.upper() - adjustment.page_size(),
        );
        let mut value = adjustment.value() + run.borrow().direction * pixels;
        if value >= upper || value <= lower {
            value = value.clamp(lower, upper);
            let mut run = run.borrow_mut();
            run.direction = -run.direction;
            run.turns += 1;
        }
        adjustment.set_value(value);
        glib::ControlFlow::Continue
    });
}

/// Parses `"PIXELS_PER_FRAME:FRAMES"`.
pub(crate) fn parse(parameter: &str) -> Option<(f64, usize)> {
    let (pixels, frames) = parameter.split_once(':')?;
    let pixels = pixels
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())?;
    let frames = frames.trim().parse::<usize>().ok().filter(|v| *v > 0)?;
    Some((pixels, frames))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_parameter_is_pixels_and_frames() {
        assert_eq!(parse("12.5:600"), Some((12.5, 600)));
        assert_eq!(parse(" 25 : 10 "), Some((25.0, 10)));
        assert_eq!(parse("0:600"), Some((0.0, 600)));
        assert_eq!(parse("12.5"), None);
        assert_eq!(parse("12.5:0"), None);
        assert_eq!(parse("x:1"), None);
    }

    #[test]
    fn every_counter_has_a_name() {
        assert_eq!(NAMES.len(), STATS);
        assert_eq!(NAMES[Stat::RowSnapshot as usize], "row.snapshot");
        assert_eq!(NAMES[Stat::PoolBad as usize], "pool.bad");
        assert_eq!(NAMES[Stat::Premeasure as usize], "premeasure");
        assert_eq!(NAMES[Stat::PagerAllocate as usize], "pager.allocate");
        assert_eq!(NAMES[Stat::ListAllocate as usize], "list.allocate");
        assert_eq!(NAMES[Stat::CellOver as usize], "cell.over");
        assert_eq!(NAMES[Stat::RowDeferred as usize], "row.deferred");
        assert_eq!(NAMES[Stat::PageRested as usize], "page.rested");
    }

    #[test]
    fn a_timer_counts_one_event() {
        let before = snapshot();
        drop(timer(Stat::RowBind));
        let after = snapshot();
        assert_eq!(
            after.counts[Stat::RowBind as usize] - before.counts[Stat::RowBind as usize],
            1
        );
        assert_eq!(
            after.counts[Stat::RowSetup as usize],
            before.counts[Stat::RowSetup as usize]
        );
    }
}
