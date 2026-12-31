//! Chat rows made ahead of the frame that needs them, and kept when a list
//! lets them go.
//!
//! A chat list keeps about thirty rows around the part on screen, fewer at
//! its ends. So a list that is scrolled from its top asks for a new row
//! every 70 px until it has them all, a folder page asks for some twenty
//! when it is first laid out, and every chat that joins a list asks for
//! one. Building a row from its template is by far the most expensive thing
//! a row ever does (see `PoolBuild` in `sidebar-bench.txt`), and GTK builds
//! it inside the frame that asked.
//!
//! Here rows are built while nothing moves, one per turn of the main loop,
//! and handed out by the list's factory; a row the list drops comes back.
//! Rows are not bound to a list, so one pool serves every folder page.
//!
//! - Bounded: at most [`CAPACITY`] spare rows, refilled up to [`TARGET`].
//! - Checked: a row is taken only if it has no parent and no item; one that
//!   has is dropped and counted as `pool.bad`.
//! - Counted: `pool.hit`, `pool.miss` (the row was built in the frame, as
//!   without the pool), `pool.build`.
//! - `PAPER_PLANE_SIDEBAR_OFF=pool` builds every row when it is asked for.

use std::cell::Cell;
use std::cell::RefCell;
use std::time::Duration;

use gtk::glib;
use gtk::prelude::*;

use super::Row;
use super::perf;

/// Spare rows the pool fills up to while the main loop is idle: a few more
/// than a folder page keeps around its top (33 in a 889 px window), so that
/// a page made ahead finds all its rows here.
const TARGET: usize = 36;
/// Spare rows kept at most; a list that lets go of more drops them.
const CAPACITY: usize = 64;
/// How long the chat list must have been still before a row is built.
const QUIET: Duration = Duration::from_millis(120);

thread_local! {
    static SPARE: RefCell<Vec<Row>> = const { RefCell::new(Vec::new()) };
    static FILLING: Cell<bool> = const { Cell::new(false) };
}

/// A row with no item and no parent: a spare one, or a new one.
pub(super) fn take() -> Row {
    let spare = if perf::off("pool") {
        None
    } else {
        loop {
            let Some(row) = SPARE.with(|spare| spare.borrow_mut().pop()) else {
                break None;
            };
            if row.parent().is_none() && row.item().is_none() {
                break Some(row);
            }
            perf::count(perf::Stat::PoolBad);
        }
    };
    fill_later();
    match spare {
        Some(row) => {
            perf::count(perf::Stat::PoolHit);
            row
        }
        None => {
            let _timer = perf::timer(perf::Stat::PoolMiss);
            Row::new()
        }
    }
}

/// Takes back a row that a list no longer shows.
pub(super) fn give(row: Row) {
    if perf::off("pool") || row.parent().is_some() {
        return;
    }
    row.set_item(None);
    SPARE.with(|spare| {
        let mut spare = spare.borrow_mut();
        if spare.len() < CAPACITY {
            spare.push(row);
        }
    });
}

/// Builds rows up to [`TARGET`], one per idle turn of the main loop and
/// only while the chat list has been still for [`QUIET`].
pub(super) fn fill_later() {
    if perf::off("pool") || FILLING.replace(true) {
        return;
    }
    glib::idle_add_local_full(glib::Priority::LOW, || {
        if SPARE.with(|spare| spare.borrow().len()) >= TARGET {
            FILLING.set(false);
            return glib::ControlFlow::Break;
        }
        if perf::since_activity() < QUIET {
            // Look again when the list has come to rest.
            glib::timeout_add_local_once(QUIET, || {
                FILLING.set(false);
                fill_later();
            });
            return glib::ControlFlow::Break;
        }
        let row = {
            let _timer = perf::timer(perf::Stat::PoolBuild);
            Row::new()
        };
        SPARE.with(|spare| spare.borrow_mut().push(row));
        glib::ControlFlow::Continue
    });
}
