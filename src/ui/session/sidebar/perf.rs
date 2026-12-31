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
}

const STATS: usize = Stat::RowSnapshot as usize + 1;

const NAMES: [&str; STATS] = [
    "row.setup",
    "row.bind",
    "row.unbind",
    "pager.allocate",
    "pager.snapshot",
    "row.measure",
    "row.allocate",
    "row.snapshot",
];

thread_local! {
    static COUNTS: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
    static NANOS: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
    /// The longest single event of each kind.
    static LONGEST: [Cell<u64>; STATS] = const { [const { Cell::new(0) }; STATS] };
}

fn count(stat: Stat) {
    COUNTS.with(|counts| {
        let cell = &counts[stat as usize];
        cell.set(cell.get() + 1);
    });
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

/// One frame of a run: wall and CPU nanoseconds of its three phases.
#[derive(Clone, Copy, Default)]
struct Frame {
    wall: [u64; 3],
    cpu: [u64; 3],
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
    let (Some(adjustment), Some(clock)) = (found, root.frame_clock()) else {
        let _ = std::fs::write(&path, "error: no chat list on screen\n");
        return;
    };

    struct Run {
        frames: Vec<Frame>,
        current: Frame,
        mark: Option<(Instant, u64)>,
        direction: f64,
        turns: u32,
        since: Snapshot,
        handlers: Vec<glib::SignalHandlerId>,
    }
    let run = Rc::new(RefCell::new(Run {
        frames: Vec::with_capacity(count),
        current: Frame::default(),
        mark: None,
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
                    let frame = run.current;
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
        .filter(|v| v.is_finite() && *v != 0.0)?;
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
        assert_eq!(parse("0:600"), None);
        assert_eq!(parse("12.5"), None);
        assert_eq!(parse("12.5:0"), None);
        assert_eq!(parse("x:1"), None);
    }

    #[test]
    fn every_counter_has_a_name() {
        assert_eq!(NAMES.len(), STATS);
        assert_eq!(NAMES[Stat::RowSnapshot as usize], "row.snapshot");
        assert_eq!(NAMES[Stat::PagerAllocate as usize], "pager.allocate");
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
