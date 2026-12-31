//! The memory side of the caches as one thing: every pool of decoded
//! pictures takes its budget from here, reports what it holds, and is
//! emptied or resized from here (the "Memory cache" setting, the system's
//! low-memory warning, "Clear cache"). The arithmetic is in
//! [`super::cache_core`]; `docs/CACHES.md` lists the pools.
//!
//! Each pool also counts its lookups: `cache.<pool>.hit` and
//! `cache.<pool>.miss` in the `timers` line of the stall statistics, and in
//! [`counters`] for the settings page.
//!
//! `PAPER_PLANE_CACHE_STATS=1` (or a number of seconds, default 10) writes
//! them to stderr whenever they changed, one line prefixed `cache-stats:`
//! with `pool=hits/misses/MiB held` for every pool, so that the journal of a
//! phone shows the hit rates and the memory without the stall statistics.
//! Off, nothing runs.

use std::cell::Cell;
use std::cell::RefCell;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering::Relaxed;

use gtk::gio;
use gtk::prelude::*;

pub(crate) use super::cache_core::Kind;
use super::cache_core::MIB;
use super::cache_core::MemorySetting;
use super::cache_core::pool_budget;

const KINDS: usize = Kind::ALL.len();

static HITS: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];
static MISSES: [AtomicU64; KINDS] = [const { AtomicU64::new(0) }; KINDS];

/// Counts a lookup that the pool answered.
pub(crate) fn hit(kind: Kind) {
    HITS[kind.index()].fetch_add(1, Relaxed);
    super::stall_stats::count(kind.counter_names().0, 1);
}

/// Counts a lookup that led to work: a decode, a render, a read.
pub(crate) fn miss(kind: Kind) {
    MISSES[kind.index()].fetch_add(1, Relaxed);
    super::stall_stats::count(kind.counter_names().1, 1);
}

/// Counts a lookup by its outcome and hands the outcome back.
pub(crate) fn counted<T>(kind: Kind, found: Option<T>) -> Option<T> {
    match found {
        Some(_) => hit(kind),
        None => miss(kind),
    }
    found
}

/// Hits and misses of a pool since the start.
pub(crate) fn counters(kind: Kind) -> (u64, u64) {
    if kind == Kind::Lottie {
        let (hits, misses, ..) = rlt::frame_cache_stats();
        return (hits, misses);
    }
    (
        HITS[kind.index()].load(Relaxed),
        MISSES[kind.index()].load(Relaxed),
    )
}

/// The `cache-stats:` line: every pool that was used, by name.
fn stats_line() -> String {
    let usage = usage();
    Kind::ALL
        .iter()
        .filter_map(|kind| {
            let (hits, misses) = counters(*kind);
            let bytes = usage
                .iter()
                .filter(|(other, _)| other == kind)
                .map(|(_, bytes)| *bytes)
                .sum::<usize>();
            (hits + misses > 0 || bytes > 0).then(|| {
                // "cache.media.hit" names the pool between the dots.
                let name = kind.counter_names().0;
                let name = name
                    .strip_prefix("cache.")
                    .and_then(|name| name.strip_suffix(".hit"))
                    .unwrap_or(name);
                format!("{name}={hits}/{misses}/{:.1}", bytes as f64 / MIB as f64)
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

static STATS_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Writes a `cache-stats:` line about a rare, slow event (a background
/// decoded, read back from disk) when the log is on. Any thread.
pub(crate) fn note(message: std::fmt::Arguments<'_>) {
    if STATS_ON.load(Relaxed) {
        eprintln!("cache-stats: {message}");
    }
}

/// Starts the `cache-stats:` log if the environment asks for it.
pub(crate) fn init() {
    let Ok(value) = std::env::var("PAPER_PLANE_CACHE_STATS") else {
        return;
    };
    let seconds = match value.trim().parse::<u32>() {
        Ok(0) => return,
        Ok(1) | Err(_) => 10,
        Ok(seconds) => seconds,
    };
    STATS_ON.store(true, Relaxed);
    let last = RefCell::new(String::new());
    gtk::glib::timeout_add_seconds_local(seconds, move || {
        let line = stats_line();
        if *last.borrow() != line {
            eprintln!("cache-stats: {line}");
            last.replace(line);
        }
        gtk::glib::ControlFlow::Continue
    });
}

/// A pool as this module sees it.
pub(crate) struct Pool {
    pub(crate) kind: Kind,
    /// Bytes held now.
    pub(crate) used: Box<dyn Fn() -> usize>,
    /// Takes a new budget, evicting down to it.
    pub(crate) set_budget: Box<dyn Fn(usize)>,
    pub(crate) clear: Box<dyn Fn()>,
}

struct State {
    pools: RefCell<Vec<Pool>>,
    /// The low-memory warning halved the budgets; a change of the setting
    /// restores them.
    pressed: Cell<bool>,
    settings: gio::Settings,
    /// Kept alive for its signal.
    _memory_monitor: gio::MemoryMonitor,
}

thread_local! {
    // Main-thread only, like the pools themselves.
    static STATE: State = {
        let settings = gio::Settings::new(crate::config::APP_ID);
        settings.connect_changed(Some("memory-cache-mib"), |_, _| apply());
        State {
            pools: RefCell::default(),
            pressed: Cell::new(false),
            settings,
            _memory_monitor: watch_memory_pressure(),
        }
    };
}

/// `MemTotal` of `/proc/meminfo`, in bytes.
pub(crate) fn parse_mem_total(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find(|line| line.starts_with("MemTotal:"))?;
    let kib = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(kib * 1024)
}

/// The machine's memory in bytes; `None` where nothing says.
/// `PAPER_PLANE_RAM_MIB` stands in for it, to try a phone's budgets on a
/// desktop.
pub(crate) fn total_ram() -> Option<u64> {
    thread_local! {
        static TOTAL: Option<u64> = std::env::var("PAPER_PLANE_RAM_MIB")
            .ok()
            .and_then(|mib| mib.trim().parse::<u64>().ok())
            .map(|mib| mib * 1024 * 1024)
            .or_else(|| {
                std::fs::read_to_string("/proc/meminfo")
                    .ok()
                    .as_deref()
                    .and_then(parse_mem_total)
            });
    }
    TOTAL.with(|total| *total)
}

/// The "Memory cache" setting; `PAPER_PLANE_MEMORY_CACHE_MIB` (0, a size,
/// -1) stands in for it, to measure a choice without touching the settings.
fn setting() -> MemorySetting {
    thread_local! {
        static FORCED: Option<i32> = std::env::var("PAPER_PLANE_MEMORY_CACHE_MIB")
            .ok()
            .and_then(|mib| mib.trim().parse().ok());
    }
    let mib = FORCED
        .with(|forced| *forced)
        .unwrap_or_else(|| STATE.with(|state| state.settings.int("memory-cache-mib")));
    MemorySetting::from_mib(mib)
}

fn budget_from_env(variable: &str) -> Option<usize> {
    std::env::var(variable)
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()
        .map(|mib| mib * MIB)
}

/// The budget of a pool under the current setting. The environment
/// variables that sized single pools before still do.
pub(crate) fn budget(kind: Kind) -> usize {
    let overridden = match kind {
        Kind::Avatars => budget_from_env("PAPER_PLANE_AVATAR_CACHE_MIB"),
        Kind::Media => budget_from_env("PAPER_PLANE_TEXTURE_CACHE_MIB"),
        _ => None,
    };
    overridden.unwrap_or_else(|| pool_budget(kind, setting(), total_ram()))
}

/// Puts a pool under the setting. Call it once, when the pool is made, with
/// the pool already sized by [`budget`].
pub(crate) fn register(pool: Pool) {
    let _ = STATE.try_with(|state| state.pools.borrow_mut().push(pool));
}

/// Gives every pool its budget again: after a change of the setting.
pub(crate) fn apply() {
    let _ = STATE.try_with(|state| {
        state.pressed.set(false);
        for pool in state.pools.borrow().iter() {
            (pool.set_budget)(budget(pool.kind));
        }
    });
    rlt::set_frame_cache_budget(budget(Kind::Lottie));
}

/// Bytes each pool holds now, the animation frames included.
pub(crate) fn usage() -> Vec<(Kind, usize)> {
    let mut usage: Vec<(Kind, usize)> = STATE.with(|state| {
        state
            .pools
            .borrow()
            .iter()
            .map(|pool| (pool.kind, (pool.used)()))
            .collect()
    });
    let (.., lottie_bytes) = rlt::frame_cache_stats();
    usage.push((Kind::Lottie, lottie_bytes));
    usage
}

pub(crate) fn used_total() -> usize {
    usage().iter().map(|(_, bytes)| bytes).sum()
}

/// The sum of the pools' budgets; `None` when nothing is evicted.
pub(crate) fn budget_total() -> Option<usize> {
    Kind::ALL
        .iter()
        .filter(|kind| **kind != Kind::Disk)
        .try_fold(0usize, |sum, kind| sum.checked_add(budget(*kind)))
}

/// Drops everything the pools hold beyond what is on screen (a widget keeps
/// its own reference to what it shows).
pub(crate) fn clear_all() {
    let _ = STATE.try_with(|state| {
        for pool in state.pools.borrow().iter() {
            (pool.clear)();
        }
    });
    let lottie = rlt::frame_cache_budget();
    rlt::set_frame_cache_budget(0);
    rlt::set_frame_cache_budget(lottie);
}

/// Follows the system's low-memory warnings (the low-memory-monitor service,
/// present on Phosh and GNOME), whatever the setting: the first level halves
/// every pool, the higher ones drop every cached texture. What is on screen
/// stays alive through its widgets. The budgets return with a change of the
/// setting or the next start.
fn watch_memory_pressure() -> gio::MemoryMonitor {
    let monitor = gio::MemoryMonitor::dup_default();
    monitor.connect_low_memory_warning(|_, level| match level {
        gio::MemoryMonitorWarningLevel::Low => {
            let _ = STATE.try_with(|state| {
                if state.pressed.replace(true) {
                    return;
                }
                for pool in state.pools.borrow().iter() {
                    // Half of what is held when nothing was being evicted.
                    let budget = match budget(pool.kind) {
                        usize::MAX => (pool.used)(),
                        budget => budget,
                    };
                    (pool.set_budget)(budget / 2);
                }
            });
            rlt::set_frame_cache_budget(rlt::frame_cache_stats().3.min(budget(Kind::Lottie)) / 2);
        }
        _ => clear_all(),
    });
    monitor
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mem_total_is_read_in_kib() {
        let meminfo = "MemFree:  100 kB\nMemTotal:       3883932 kB\nMemAvailable: 1 kB\n";
        assert_eq!(parse_mem_total(meminfo), Some(3_883_932 * 1024));
        assert_eq!(parse_mem_total("nothing"), None);
    }
}
