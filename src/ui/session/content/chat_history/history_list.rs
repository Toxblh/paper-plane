//! The chat history's own list: a bounded window of row widgets over the
//! history model, in a plain `GtkScrolledWindow` (input, kinetic scrolling
//! and the scrollbar stay GTK's).
//!
//! A Rust port of the owner's WindowedList prototype, with its geometry in
//! `geometry.rs`. What this file adds to that:
//!
//! - Rows are realised (created or taken from the pool, bound, measured) one
//!   at a time, nearest to the viewport first, between frames (see
//!   [`realise_between_frames`]). Only the rows the viewport itself
//!   needs are realised at once, whatever they cost. The range that can be
//!   scrolled is the realised rows, so a view cannot be scrolled into rows
//!   that are not there: it rests at the edge until they are.
//! - A row is allocated (laid out) when it first comes within a screen of the
//!   viewport ([`MAP_AHEAD_SCREENS`]), and is not child-visible farther away:
//!   such a row is unmapped and does no work. The screen of margin is there
//!   because a mapped row loads its media, which should be done by the time
//!   it scrolls in.
//! - Rows far behind the viewport are dropped a few per frame and wait in a
//!   pool by kind (message bubble, event line); a new row of that kind
//!   rebinds a waiting one. A waiting row stays a child of the list, not
//!   child-visible, and a new widget is always added as the last child,
//!   whatever its place in the model: GTK walks the style nodes of every
//!   later sibling of a child that is added or removed (85 µs per row on the
//!   touch rig, 8–10 ms a frame with a hundred rows when each new row was
//!   put in front of the others), so the order of the children is left
//!   alone and only `rows` knows the order of the model.
//! - A new width keeps the rows on screen only; the rest come back at the
//!   new width within the budget.
//!
//! The history's code was written against `GtkListView`'s adjustment, which
//! is zero-based and covers the whole model with estimates. [`HistoryList::
//! adjustment`] is such an adjustment: the scrolled window's value from its
//! lower bound, plus the mean row height for every item of the model that
//! is not realised. Paging decisions use it; the geometry never does.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::OnceLock;

use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::super::chat_history_row::RowKind;
use super::geometry::Side;
use super::geometry::Window;
use crate::ui;

/// The message lane: as wide as the list, up to this (the `AdwClampScrollable`
/// of the list view path).
const LANE_WIDTH: i32 = 560;
/// Rows dropped per frame, at most. Taking a row off the list costs a
/// fraction of a millisecond; a page of them at once is a long frame.
const TRIM_PER_FRAME: usize = 6;
/// New items between two realised rows are realised at once up to this
/// many (a date divider, a message that arrived out of order).
const INLINE_MAX: u32 = 8;
/// Rows of one kind that wait for reuse as they are, at most: what scrolling
/// drops at one end and takes at the other.
const POOL_WARM: usize = 24;
/// Message rows that wait for reuse hidden, at most. A row that was used
/// before costs a quarter of a new one (GTK works out the style of every
/// node of a new row and tells every widget in it about it, in the frame
/// after), so the list also makes spare ones while nothing else is going
/// on: see `spare_wanted`.
const POOL_MESSAGES: usize = 160;
/// Rows of the other pooled kinds that wait for reuse hidden, at most.
const POOL_OTHERS: usize = 24;
/// Seconds the pool outlives a list that is no longer shown. A chat opened
/// later than that makes every row anew (59–71 rows, 380–500 ms on the
/// phone). `PAPER_PLANE_HISTORY_POOL_TTL=0` keeps the pool for good: tried,
/// and a chat opened again then had a row placed at the height of what it
/// showed before (a critical from GTK, a frame of 100 ms), so not the
/// default.
const POOL_TTL_DEFAULT: u64 = 10;
/// Message rows made after start-up, before any chat is opened.
const WARM_ROWS: usize = 72;

/// Seconds the pool outlives a list that is no longer shown; 0: for good.
fn pool_ttl() -> u64 {
    static TTL: OnceLock<u64> = OnceLock::new();
    *TTL.get_or_init(|| env_number("PAPER_PLANE_HISTORY_POOL_TTL").map_or(POOL_TTL_DEFAULT, |value| value.max(0.0) as u64))
}

/// `PAPER_PLANE_HISTORY_WARM=0`: no rows are made before a chat is opened.
fn warm_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_number("PAPER_PLANE_HISTORY_WARM").is_none_or(|value| value != 0.0))
}
/// Rows this many viewport heights above and below the screen are mapped
/// too. A mapped row loads what it shows (pictures are decoded, covers and
/// previews fetched), so that is done when it scrolls in, and a row that
/// changes its height when it has loaded does so where nobody sees it.
const MAP_AHEAD_SCREENS: f64 = 1.0;
/// How long the view has to rest, with no finger or button down, before
/// the origin of the content coordinates is put back on the viewport
/// (see `rebase`), in µs. Longer than GTK's spring back from an overshoot.
const REBASE_REST_US: i64 = 1_000_000;
/// How long the view has to rest before spare rows are made, in µs.
const SPARE_REST_US: i64 = 250_000;

fn env_number(name: &str) -> Option<f64> {
    std::env::var(name).ok()?.trim().parse().ok().filter(|value: &f64| value.is_finite())
}

/// Time a frame may spend realising rows that are not on screen, in µs
/// (`PAPER_PLANE_HISTORY_BUDGET_US`). The row that is being realised when it
/// runs out is finished, so one frame can go over by one row.
fn budget() -> i64 {
    static BUDGET: OnceLock<i64> = OnceLock::new();
    *BUDGET.get_or_init(|| {
        env_number("PAPER_PLANE_HISTORY_BUDGET_US").map_or(4000, |value| value.max(0.0) as i64)
    })
}

/// Whether rows that are not on screen are realised between frames, in the
/// time until the next one is due, and not in a tick callback inside the
/// frame (`PAPER_PLANE_HISTORY_IDLE=0` for that).
///
/// A row costs 2 ms and more to realise (a long text or an album ten times
/// that) and cannot be stopped half way, so inside a frame even one row is
/// most of a 4 ms frame. Between frames the same work delays nothing as
/// long as it ends before the next frame is due.
fn realise_between_frames() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_number("PAPER_PLANE_HISTORY_IDLE").is_none_or(|value| value != 0.0))
}

/// The most one pause between frames is used for, in µs: what a 60 Hz
/// display leaves of a frame that fits the budget.
fn budget_between_frames() -> i64 {
    10_000
}

/// The list's size and the time slot it was looked at in, with its origin
/// on the surface then.
type KnownOrigin = ((i32, i32, i64), f32, f32);

/// How long the list's place in the window is taken as known, in µs.
const ORIGIN_PERIOD_US: i64 = 250_000;

/// Whether rows outside the viewport that are drawn from an image, or will
/// never be, are left out of the snapshot (`PAPER_PLANE_HISTORY_CULL=0`
/// snapshots every mapped row, as before). Rows are mapped a screen ahead
/// on each side, so two of three are not on screen.
fn cull_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_number("PAPER_PLANE_HISTORY_CULL").is_none_or(|value| value != 0.0))
}

/// Whether a row that is too large for one image has its smaller parts
/// marked (`PAPER_PLANE_ROW_CACHE_PARTS=0`: such a row is drawn as it is).
/// Whether the rows are children of one widget that the list moves as a
/// whole (`PAPER_PLANE_HISTORY_CANVAS=0`: each row is moved by itself, in
/// every frame).
///
/// A frame that only scrolls then gives one widget another place. The rows
/// are placed once, in content coordinates, and again when one comes, goes
/// or changes its height. Between that, a frame looks at the rows on the two
/// edges of the mapped ones only: it maps at most one on each side that has
/// come near the view, and unmaps at most one that has left.
fn canvas_mode() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("PAPER_PLANE_HISTORY_CANVAS").map_or(true, |value| value != "0"))
}

/// Whether a row that comes near the view is mapped, laid out and drawn
/// for the first time between two frames, and marked there and then
/// (`PAPER_PLANE_HISTORY_PREPARE=0`: in the frame that finds it near, and
/// marked once it has rested). Only with the canvas.
fn prepare_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("PAPER_PLANE_HISTORY_PREPARE").map_or(true, |value| value != "0"))
}

/// How much farther from the view than a frame maps a row, in heights of
/// the view, the time between two frames does: see `prepare_rows`.
const PREPARE_AHEAD_SCREENS: f64 = 0.25;

/// How far beyond the view a frame itself maps a row that the time
/// between frames has not reached, in pixels.
const FRAME_MAP_AHEAD: f64 = 96.0;

/// How much farther than `PREPARE_AHEAD_SCREENS` rows are made ready once
/// one has come that near, in viewport heights, the most steps of that in
/// one turn between frames, and the time one step is given (µs).
///
/// `PAPER_PLANE_HISTORY_BAND=0`: one row a turn, and a frame maps and
/// unmaps rows a screen ahead itself, as before.
const BAND_FILL_SCREENS: f64 = 0.5;
const BAND_STEPS: usize = 8;
const BAND_STEP_US: i64 = 2_500;

fn band_batches() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        prepare_rows() && std::env::var_os("PAPER_PLANE_HISTORY_BAND").is_none_or(|value| value != "0")
    })
}

/// How much farther than it is mapped at a row on the canvas is unmapped,
/// so that a view that turns round does not map and unmap the same row.
const UNMAP_SLACK: f64 = 96.0;

fn mark_parts() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_number("PAPER_PLANE_ROW_CACHE_PARTS").is_none_or(|value| value != 0.0))
}

/// What a row may draw outside its own box (a shadow), in pixels.
const CULL_MARGIN: f32 = 48.0;

/// How long before the next frame is due the work between frames stops.
const FRAME_MARGIN_US: i64 = 1_500;

/// How much is realised on each side of the viewport, in viewport heights
/// (`PAPER_PLANE_HISTORY_AHEAD`).
fn ahead_screens() -> f64 {
    static AHEAD: OnceLock<f64> = OnceLock::new();
    *AHEAD.get_or_init(|| env_number("PAPER_PLANE_HISTORY_AHEAD").map_or(4.0, |value| value.max(0.5)))
}

/// Whether rows that are not in use are kept hidden for reuse and spare ones
/// are made while the view rests (`PAPER_PLANE_HISTORY_SPARES=0` switches
/// both off, to measure what they are worth).
fn spares() -> bool {
    static SPARES: OnceLock<bool> = OnceLock::new();
    *SPARES.get_or_init(|| env_number("PAPER_PLANE_HISTORY_SPARES").is_none_or(|value| value != 0.0))
}

/// Whether a row whose content has not changed for a while is marked as
/// something that only moves (`PAPER_PLANE_ROW_CACHE=0` switches it off).
///
/// While the history scrolls, every frame is the same rows a few pixels
/// further. GTK keeps each row's render nodes, but the renderer goes through
/// all of them again (a few hundred nodes and a few thousand glyphs), and
/// that is most of such a frame on a phone: 2.8 of 4.1 ms in a channel of
/// pictures on a OnePlus 6T. The mark is a debug node with the message
/// [`CACHE_MARK`] around the row's nodes; a GTK with
/// `build-aux/patches/gtk/0008` draws such a node into an image once and
/// draws the image from then on, any other GTK draws it as it is.
fn row_cache() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| env_number("PAPER_PLANE_ROW_CACHE").is_none_or(|value| value != 0.0))
}

const CACHE_MARK: &str = crate::utils::render_node::CACHE_MARK;
use crate::utils::render_node::node_key;
/// How long a row's content has to stay as it is before it is marked, in
/// µs. A row that animates never gets there.
const MARK_REST_US: i64 = 120_000;
/// How often rows that have rested are looked for, in ms, while there are
/// rows that are not marked.
const MARK_PERIOD_MS: u64 = 40;
/// Rows are not marked while the view moves faster than this, in px/s.
const MARK_MAX_SPEED: f64 = 1000.0;
/// A row with more device pixels than this is drawn as it is
/// (`PAPER_PLANE_ROW_CACHE_PIXELS`). The frame that first shows a marked
/// row draws it into its image, and for a row with a photo that frame was
/// 25–35 ms on a OnePlus 6T, where a row of text adds nothing that could be
/// measured. 400 000 is a row 150 logical pixels tall on that phone.
fn mark_max_pixels() -> f32 {
    static PIXELS: OnceLock<f32> = OnceLock::new();
    *PIXELS.get_or_init(|| env_number("PAPER_PLANE_ROW_CACHE_PIXELS").map_or(400_000.0, |value| value.max(0.0) as f32))
}


/// What the places of the rows on the canvas depend on: the geometry's
/// serial, the lane and its left edge, the height of the view, and the
/// device pixel grid (scale and the list's left edge on it, as bits).
type PlaceKey = (u64, i32, i32, i32, u32, u32);

/// A row's content as it was marked: the nodes, and the mark around them.
#[derive(Debug)]
pub(crate) struct Marked {
    content: gsk::RenderNode,
    /// The marked nodes, in a node named `ROW`: what the row draws.
    mark: gsk::RenderNode,
}

impl Marked {
    fn new(content: gsk::RenderNode, mark: &gsk::RenderNode) -> Self {
        Self {
            content,
            mark: gsk::DebugNode::new(mark, ROW.into()).upcast(),
        }
    }
}

/// Where [`HistoryList::scroll_to`] puts an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Align {
    /// On screen with the least movement, as `GtkListView::scroll_to`
    /// without flags: nothing when it is there, else its top on the top
    /// edge or its bottom on the bottom edge, whichever is nearer.
    Nearest,
    /// Its top on the top edge.
    Start,
    /// In the middle.
    Centre,
}

/// What realising one row cost, by step.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RowCost {
    pub(crate) kind: Option<RowKind>,
    /// The type of the message's content widget and how many messages the
    /// item holds (an album's cells), for a message row.
    pub(crate) content: Option<(glib::Type, usize)>,
    pub(crate) pooled: bool,
    pub(crate) create_us: i64,
    pub(crate) bind_us: i64,
    pub(crate) measure_us: i64,
}

/// Counters since the last [`HistoryList::take_frame_stats`], for the scroll
/// log.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameStats {
    /// Rows realised within the budget, and the time that took.
    pub(crate) realised: u32,
    pub(crate) realise_us: i64,
    /// Rows realised at once because the viewport needed them.
    pub(crate) urgent: u32,
    pub(crate) urgent_us: i64,
    pub(crate) trimmed: u32,
    /// Rows laid out for the first time (or again after a change), and the
    /// time of the whole allocation.
    pub(crate) allocated: u32,
    pub(crate) allocate_us: i64,
    /// Rows measured again because something in them asked for it.
    pub(crate) remeasure_us: i64,
    /// Time spent following the scroll value, with the history's handlers
    /// of the list-view-like adjustment (read receipts, paging decisions).
    pub(crate) scroll_us: i64,
    /// Time of the tick callback as a whole.
    pub(crate) tick_us: i64,
    /// Spare rows made while the view was at rest.
    pub(crate) spares: u32,
    pub(crate) spare_us: i64,
}

/// The receiver of [`RowCost`]s.
pub(crate) struct CostLog(Box<dyn Fn(&RowCost)>);

impl std::fmt::Debug for CostLog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CostLog")
    }
}

mod item_imp {
    use super::*;

    /// The list's child for one item: the `row` node of the stylesheet
    /// (`listview.chat-history > row`), as `GtkListItemWidget` is in a list
    /// view, around the `ChatHistoryRow`.
    #[derive(Debug, Default)]
    pub(crate) struct HistoryListItem {
        pub(super) row: ui::ChatHistoryRow,
        /// The size it was last laid out at; `None` when it must be laid
        /// out again (never was, or it asked for a resize).
        pub(super) laid_out: Cell<Option<(i32, i32)>>,
        /// What the row last drew as it is, and since when that has been
        /// its content (monotonic, µs). See `row_cache`.
        pub(super) live: RefCell<Option<gsk::RenderNode>>,
        pub(super) live_since: Cell<i64>,
        pub(super) marked: RefCell<Option<Marked>>,
        /// Too large for an image as it is now: see `mark_max_pixels`.
        pub(super) plain: Cell<bool>,
        /// Top and height in the list, as last placed.
        pub(super) placed: Cell<(f32, f32)>,
        /// Off screen, drawn from images, and left where it was last
        /// placed: see `allocate`.
        pub(super) parked: Cell<bool>,
        /// Out of the band of rows the canvas draws, but still mapped: see
        /// `keep_rows`.
        pub(super) kept: Cell<bool>,
        /// The renderer was asked for the image of `marked` between two
        /// frames: see `bake_between_frames`.
        pub(super) baked: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryListItem {
        const NAME: &'static str = "PaplHistoryListItem";
        type Type = super::HistoryListItem;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("row");
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_accessible_role(gtk::AccessibleRole::ListItem);
        }
    }

    impl ObjectImpl for HistoryListItem {
        fn constructed(&self) {
            self.parent_constructed();
            self.row.set_parent(&*self.obj());
        }

        fn dispose(&self) {
            self.row.unparent();
        }
    }

    impl WidgetImpl for HistoryListItem {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if !row_cache() {
                self.parent_snapshot(snapshot);
                return;
            }
            let obj = self.obj();
            let started = glib::monotonic_time();
            let content = gtk::Snapshot::new();
            obj.snapshot_child(&self.row, &content);
            let Some(node) = content.to_node() else {
                self.live.take();
                self.marked.take();
                return;
            };
            let key = node_key(&node);
            let same = |other: &gsk::RenderNode| node_key(other) == key && other.bounds() == node.bounds();
            {
                let marked = self.marked.borrow();
                if let Some(marked) = marked.as_ref().filter(|marked| same(&marked.content)) {
                    // The same node as before, not one like it: that is
                    // what the renderer knows its image by.
                    snapshot.append_node(&marked.mark);
                    super::count_item_draw(obj.upcast_ref(), 0, started);
                    return;
                }
            }
            let had_mark = self.marked.take().is_some();
            self.baked.set(false);
            if !self.live.borrow().as_ref().is_some_and(same) {
                self.live_since.set(glib::monotonic_time());
                self.plain.set(false);
                self.baked.set(false);
                super::count_item_draw(obj.upcast_ref(), if had_mark { 1 } else { 2 }, started);
            } else {
                super::count_item_draw(obj.upcast_ref(), 3, started);
            }
            snapshot.append_node(&node);
            // Holding the node keeps its address from being used again.
            self.live.replace(Some(node));
            if let Some(list) = super::list_of(obj.upcast_ref()) {
                list.imp().mark_later();
            }
        }
    }
}

/// `PAPER_PLANE_HISTORY_FRAME_LOG=1`: a line on stderr for every frame in
/// which the history did more than move, `pp-hist t=… layout_us=…
/// placed=… shown=… hidden=… canvas_us=… row_draws=kept/lost/new/same
/// row_us=…`; `t` is the monotonic time the layout began at, to be set
/// against the lines of `PP_GTK_FRAME_SLOW`.
fn frame_log() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_FRAME_LOG").is_some_and(|value| value != "0"))
}

/// `PAPER_PLANE_HISTORY_POOL_OTHER=0`: a row that holds neither a message
/// nor an event (the spacer) is dropped when it leaves the window and made
/// anew when it comes back, as before. Each of the two changes the list of
/// the canvas' children, and GTK then walks the style nodes of every row:
/// 20 to 26 ms on the phone, once per page of messages that lands.
fn pool_other() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_POOL_OTHER").is_none_or(|value| value != "0"))
}

/// A row that leaves the band the canvas draws stays mapped, so that it
/// keeps its render nodes and the renderer its image: unmapping a widget
/// marks all of it for drawing again, and a view that comes back (people
/// scroll back and forth all the time) then drew the row anew and made a
/// new image of it, in the frame that showed it. A kept row costs one
/// quad when it comes back. Only rows at rest are kept: one that drew
/// something new in the last `MARK_REST_US` (an animation) is unmapped as
/// before, and so stops. The renderer's cap on the images holds as it
/// did. `PAPER_PLANE_HISTORY_KEEP=0` unmaps every row that leaves.
// A message that is sent or comes in lands just below the realised rows,
// and the history is then put on its end. Asking for a place that is not
// realised started a new window there: every row on screen was given up
// and bound again in that frame, twice for a sent message (the message,
// then its final id): 70-90 ms and 22-34 ms on the phone. A place a few
// items below the window is reached by realising those items.
// `PAPER_PLANE_HISTORY_EXTEND=0`: a new window, as before.
fn extend_window() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_EXTEND").is_none_or(|value| value != "0"))
}

/// Items below the window that a scroll to one of them realises instead
/// of starting a new window.
const EXTEND_MAX: u32 = 8;

// A chat that opens realised every row of its first screen in the frame
// that showed it: 10 rows of 1-7 ms each. Now that frame binds rows for
// `OPEN_FRAME_US` (always the newest one), and the rest of the screen
// comes between the frames that follow, nearest to the view first, bound,
// laid out, drawn and imaged there like the rows a scroll brings.
// `PAPER_PLANE_HISTORY_OPEN_FILL=0`: the whole screen in the first frame.
fn open_fill() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_OPEN_FILL").is_none_or(|value| value != "0"))
}

/// What the frame that opens a chat spends on rows of the viewport.
const OPEN_FRAME_US: i64 = 0;

/// How long the frames of a new window leave its rows to the time between
/// them.
const OPEN_FILL_MAX_US: i64 = 600_000;

fn keep_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_KEEP").is_none_or(|value| value != "0"))
}

// The image of a marked row is made between two frames, not in the frame
// that first shows the row: that frame drew the row into the image and
// then the image, 1 to 3 ms more than a frame that only moves, which is
// why rows were not marked in a fling at all and a fling drew every row
// as it is in every frame. See `utils::render_node::bake` (GTK patch
// 0019; `PAPER_PLANE_HISTORY_BAKE=0`: images are made in frames, as
// before). With it rows are marked at any speed.

/// The name of the node around what a marked row draws.
const ROW: &str = crate::utils::render_node::ROW_MARK;

/// Rows whose images are made in one go between frames by `mark_rested`.
const BAKES_PER_TURN: usize = 2;

/// A row that is given its item between two frames is brought up to date
/// there and then: its styles are validated and it is laid out at the
/// size it was measured at, and meanwhile what it asks of its parents (a
/// new size) stays with it. Without this the frame after every such row
/// validated its styles (1.1 ms on the phone) and measured and laid out
/// every widget from the window down to the list and the rows near the
/// view (1.7 ms), for a row that is not even shown yet: four frames in ten
/// of a fling. Needs GTK patch 0020 (the data `RESIZE_STOP` and the action
/// `SETTLE`; on any other GTK the action is not known and nothing changes).
/// `PAPER_PLANE_HISTORY_SETTLE=0`: as before.
fn settle_rows() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_SETTLE").is_none_or(|value| value != "0"))
}

const RESIZE_STOP: &str = "pp-resize-stop";
const DRAW_STOP: &str = "pp-draw-stop";

/// `PAPER_PLANE_HISTORY_DRAW_STOP=0`: a kept row passes its requests to be
/// drawn on to the canvas, as any widget does.
fn draw_stop() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_HISTORY_DRAW_STOP").is_none_or(|value| value != "0"))
}
const SETTLE: &str = "pp.settle";

/// For `frame_log`: something that changes the list of the canvas'
/// children or which of them are visible, which sends GTK through the
/// style nodes of all of them.
fn log_children(what: &str) {
    if frame_log() {
        eprintln!("pp-children t={} {what}", glib::monotonic_time());
    }
}

/// What the history did in one frame, for `frame_log`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FrameLog {
    t: i64,
    layout_us: i64,
    placed: u32,
    shown: u32,
    hidden: u32,
    canvas_draws: u32,
    canvas_us: i64,
    row_draws: [u32; 4],
    row_us: i64,
}

/// Counts a row's drawing for `debug_state`: with its mark kept, with a
/// mark lost to new content, new content without a mark, the same content
/// still without one.
fn count_item_draw(item: &gtk::Widget, kind: usize, started: i64) {
    if let Some(list) = list_of(item) {
        let imp = list.imp();
        let mut draws = imp.item_draws.get();
        draws[kind] += 1;
        imp.item_draws.set(draws);
        if frame_log() && !imp.ahead.get() {
            let mut log = imp.frame_log.get();
            log.row_draws[kind] += 1;
            log.row_us += glib::monotonic_time() - started;
            imp.frame_log.set(log);
        }
    }
}

/// The list a row or the canvas belongs to.
fn list_of(widget: &gtk::Widget) -> Option<HistoryList> {
    let parent = widget.parent()?;
    parent
        .clone()
        .downcast::<HistoryList>()
        .ok()
        .or_else(|| parent.parent().and_downcast::<HistoryList>())
}

mod canvas_imp {
    use super::*;

    /// The parent of the rows when the list moves them as a whole: see
    /// `canvas_mode`. It has the list's style node name and class, so that
    /// the stylesheet's `listview.chat-history > row` still holds.
    #[derive(Debug, Default)]
    pub(crate) struct HistoryCanvas;

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryCanvas {
        const NAME: &'static str = "PaplHistoryCanvas";
        type Type = super::HistoryCanvas;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("listview");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for HistoryCanvas {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().add_css_class("chat-history");
        }
    }

    impl WidgetImpl for HistoryCanvas {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            // A row asked for it.
            if let Some(list) = self.obj().parent().and_downcast::<super::HistoryList>() {
                list.imp().allocate_near();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(list) = self.obj().parent().and_downcast::<super::HistoryList>() {
                list.imp().snapshot_rows(self.obj().upcast_ref(), snapshot);
            }
        }

        fn contains(&self, _x: f64, _y: f64) -> bool {
            // Between the rows is the list.
            false
        }
    }
}

glib::wrapper! {
    pub(crate) struct HistoryCanvas(ObjectSubclass<canvas_imp::HistoryCanvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

glib::wrapper! {
    pub(crate) struct HistoryListItem(ObjectSubclass<item_imp::HistoryListItem>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl HistoryListItem {
    fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn row(&self) -> &ui::ChatHistoryRow {
        &self.imp().row
    }

    /// Whether the canvas draws this row: mapped, and not merely kept.
    fn in_band(&self) -> bool {
        self.is_child_visible() && !self.imp().kept.get()
    }

    /// Takes the row into the band the canvas draws, or out of it. A row
    /// at rest that goes out stays mapped: see `keep_rows`. Returns
    /// whether the canvas' picture is another now.
    fn set_in_band(&self, near: bool) -> bool {
        let imp = self.imp();
        if near {
            let was = self.in_band();
            self.set_kept(false);
            if !self.is_child_visible() {
                self.set_child_visible(true);
            }
            !was
        } else if self.is_child_visible() && !imp.kept.get() {
            let drawn = imp.marked.borrow().is_some() || imp.plain.get();
            if keep_rows() && drawn && glib::monotonic_time() - imp.live_since.get() >= MARK_REST_US {
                self.set_kept(true);
            } else {
                self.set_child_visible(false);
            }
            true
        } else {
            false
        }
    }

    /// A kept row is mapped and not drawn: what it asks to have drawn
    /// stays with it (GTK patch 0021, `DRAW_STOP`), or every such row
    /// that is taken off the window, and every change in one, would make
    /// the canvas put its picture together again.
    fn set_kept(&self, kept: bool) {
        if self.imp().kept.replace(kept) == kept || !draw_stop() {
            return;
        }
        // SAFETY: only looked at for being there; set as a `bool`.
        unsafe {
            if kept {
                self.set_data(DRAW_STOP, true);
            } else {
                self.steal_data::<bool>(DRAW_STOP);
            }
        }
    }

    /// Forgets what the row drew: it is no longer shown.
    fn forget_picture(&self) {
        self.imp().live.take();
        self.imp().marked.take();
        self.imp().baked.set(false);
        self.imp().plain.set(false);
    }
}

mod imp {
    use super::*;

    #[derive(Debug)]
    pub(crate) struct HistoryList {
        pub(super) model: RefCell<Option<(gio::ListModel, glib::SignalHandlerId)>>,
        /// The realised rows, in model order; `window` has their heights.
        pub(super) rows: RefCell<Vec<HistoryListItem>>,
        pub(super) window: RefCell<Window>,
        /// The scrolled window's adjustments.
        pub(super) vadjustment: RefCell<Option<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub(super) hadjustment: RefCell<Option<gtk::Adjustment>>,
        /// The list-view-like adjustment the history works with.
        pub(super) facade: gtk::Adjustment,
        /// `facade.value` minus the scrolled window's value, as last synced.
        pub(super) facade_offset: Cell<f64>,
        /// Set while this object writes to an adjustment.
        pub(super) configuring: Cell<bool>,
        pub(super) syncing_facade: Cell<bool>,
        /// The facade was to be synced while it was being synced.
        pub(super) facade_stale: Cell<bool>,
        /// The width rows are measured for (the lane), 0 before the first
        /// allocation.
        pub(super) lane: Cell<i32>,
        /// A row asked for a resize: measure them again.
        pub(super) remeasure: Cell<bool>,
        /// A `scroll_to` waiting for the next allocation.
        pub(super) pending_scroll: Cell<Option<(u32, Align)>>,
        pub(super) tick: RefCell<Option<gtk::TickCallbackId>>,
        pub(super) pool: RefCell<HashMap<RowKind, Vec<HistoryListItem>>>,
        /// Rows that wait for reuse hidden, so that GTK leaves their style
        /// nodes alone when a state changes above them (every touch does
        /// that to the whole window). They are the last children, in this
        /// order: showing the first one disturbs no row that is in use.
        pub(super) resting: RefCell<HashMap<RowKind, VecDeque<HistoryListItem>>>,
        /// Spare rows made in the last frame. GTK has to see them once
        /// before they are hidden, or they would still be new when used.
        pub(super) fresh: RefCell<Vec<HistoryListItem>>,
        pub(super) pool_timer: RefCell<Option<glib::SourceId>>,
        /// When the view last moved (monotonic, µs).
        pub(super) moved_at: Cell<i64>,
        /// Images asked for between frames, and what asking took (µs).
        pub(super) bakes: Cell<(u32, i64)>,
        /// Rows are being made ready up to `BAND_FILL_SCREENS`; rows that
        /// came into or left the band so far; when the next frame is due.
        pub(super) band_fill: Cell<bool>,
        pub(super) band_steps: Cell<u32>,
        pub(super) idle_due: Cell<i64>,
        /// The origin of the content coordinates is to be put on the top of
        /// the viewport at the next layout.
        pub(super) rebase: Cell<bool>,
        /// A window was started and its first screen is not all realised
        /// yet: see `open_fill`.
        pub(super) opening: Cell<bool>,
        /// When the first frame of that window was laid out, 0 before it.
        pub(super) opening_since: Cell<i64>,
        pub(super) rebase_timer: RefCell<Option<glib::SourceId>>,
        /// A finger or a button is down somewhere in the window, and the
        /// controller on the window that says so.
        pub(super) pressed: Cell<bool>,
        pub(super) press_watch: RefCell<Option<(gtk::Widget, gtk::EventController)>>,
        pub(super) frame_stats: Cell<FrameStats>,
        pub(super) cost_log: RefCell<Option<CostLog>>,
        /// Frames in which the view rested on an edge of the realised rows
        /// with more of the model behind it.
        pub(super) edge_frames: Cell<u32>,
        /// The idle source that realises rows between two frames.
        pub(super) between_frames: RefCell<Option<glib::SourceId>>,
        /// The list's origin on the surface, by size and time slot.
        pub(super) origin: Cell<Option<KnownOrigin>>,
        /// The timer that marks rows that have rested, see `row_cache`.
        pub(super) marker: RefCell<Option<glib::SourceId>>,
        /// Where the view was at the last move and when, and how fast
        /// that move was (px/s).
        pub(super) speed_from: Cell<(f64, i64)>,
        pub(super) speed: Cell<f64>,
        /// Rows marked since the start.
        pub(super) marks: Cell<u32>,
        /// Rows marked by their parts, since the start.
        pub(super) part_marks: Cell<u32>,
        /// The rows' parent, see `canvas_mode`.
        pub(super) canvas: OnceCell<HistoryCanvas>,
        /// What the rows on the canvas were last placed for, and the scroll
        /// value of the last layout.
        pub(super) place_key: Cell<Option<PlaceKey>>,
        pub(super) placed_at: Cell<f64>,
        pub(super) place_pending: Cell<bool>,
        /// The rows that are mapped, as indices into `rows`, and the x all
        /// rows have on the canvas.
        pub(super) near: Cell<(usize, usize)>,
        pub(super) place_x: Cell<f32>,
        /// Where the canvas is in the list: what is added to a row's place
        /// on the canvas.
        pub(super) canvas_shift: Cell<f32>,
        /// Times the rows on the canvas were gone through, since the start.
        pub(super) placements: Cell<u32>,
        /// Times the canvas made its picture, and layouts of the list,
        /// since the start.
        pub(super) canvas_draws: Cell<u32>,
        pub(super) layouts: Cell<u32>,
        /// Why the rows were placed anew: no places yet or an edge row
        /// that did not fit in, rows moved, the lane or the grid changed,
        /// the view jumped.
        pub(super) place_reasons: Cell<[u32; 4]>,
        /// Time the canvas took for its pictures (µs) and the rows in them.
        pub(super) canvas_cost: Cell<(i64, u32)>,
        /// See `count_item_draw`.
        pub(super) item_draws: Cell<[u32; 4]>,
        /// See `frame_log`; and whether rows are being made ready between
        /// two frames, which is not a frame's work.
        pub(super) frame_log: Cell<FrameLog>,
        pub(super) ahead: Cell<bool>,
    }

    impl Default for HistoryList {
        fn default() -> Self {
            Self {
                model: Default::default(),
                rows: Default::default(),
                window: Default::default(),
                vadjustment: Default::default(),
                hadjustment: Default::default(),
                facade: gtk::Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
                facade_offset: Default::default(),
                configuring: Default::default(),
                syncing_facade: Default::default(),
                facade_stale: Default::default(),
                lane: Default::default(),
                remeasure: Default::default(),
                pending_scroll: Default::default(),
                tick: Default::default(),
                pool: Default::default(),
                resting: Default::default(),
                fresh: Default::default(),
                pool_timer: Default::default(),
                moved_at: Default::default(),
                bakes: Default::default(),
                band_fill: Default::default(),
                band_steps: Default::default(),
                idle_due: Default::default(),
                rebase: Default::default(),
                opening: Cell::new(false),
                opening_since: Cell::new(0),
                rebase_timer: Default::default(),
                pressed: Default::default(),
                press_watch: Default::default(),
                frame_stats: Default::default(),
                cost_log: Default::default(),
                edge_frames: Default::default(),
                marker: Default::default(),
                between_frames: Default::default(),
                origin: Default::default(),
                speed_from: Default::default(),
                speed: Default::default(),
                marks: Default::default(),
                part_marks: Default::default(),
                canvas: Default::default(),
                place_key: Default::default(),
                placed_at: Default::default(),
                place_pending: Default::default(),
                near: Default::default(),
                place_x: Default::default(),
                canvas_shift: Default::default(),
                placements: Default::default(),
                canvas_draws: Default::default(),
                layouts: Default::default(),
                place_reasons: Default::default(),
                item_draws: Default::default(),
                frame_log: Default::default(),
                ahead: Default::default(),
                canvas_cost: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HistoryList {
        const NAME: &'static str = "PaplHistoryList";
        type Type = super::HistoryList;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);

        fn class_init(klass: &mut Self::Class) {
            // The stylesheet's rules for the history are written for the
            // list view (`listview.chat-history > row`).
            klass.set_css_name("listview");
            klass.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    impl ObjectImpl for HistoryList {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vadjustment"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("hscroll-policy"),
                    glib::ParamSpecOverride::for_interface::<gtk::Scrollable>("vscroll-policy"),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "hadjustment" => {
                    self.hadjustment.replace(value.get().unwrap());
                }
                "vadjustment" => self.set_vadjustment(value.get().unwrap()),
                "hscroll-policy" | "vscroll-policy" => {}
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "hadjustment" => self.hadjustment.borrow().to_value(),
                "vadjustment" => self.outer().to_value(),
                "hscroll-policy" | "vscroll-policy" => gtk::ScrollablePolicy::Natural.to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            obj.add_css_class("chat-history");
            if canvas_mode() {
                let canvas: HistoryCanvas = glib::Object::new();
                // A GTK with build-aux/patches/gtk/0017 moves such a child
                // without drawing the widgets around it again.
                // SAFETY: the data is only ever looked at for being there.
                unsafe {
                    canvas.set_data("pp-live-transform", true);
                    if frame_log() {
                        canvas.set_data("pp-draw-trace", true);
                    }
                    // The list's layout asks for a picture itself when
                    // what it shows has changed.
                    obj.set_data("pp-quiet-allocate", true);
                }
                canvas.set_parent(&*obj);
                let _ = self.canvas.set(canvas);
            }
            // Code that sets the list-view-like value means to move the view.
            self.facade.connect_value_changed(clone!(
                #[weak]
                obj,
                move |facade| {
                    let imp = obj.imp();
                    let Some(outer) = imp.outer() else {
                        return;
                    };
                    // The value this object gave it is the scrolled
                    // window's; any other was set by the history, also
                    // from inside a handler of that very notification.
                    let target = facade.value() - imp.facade_offset.get();
                    if (target - outer.value()).abs() < 0.01 {
                        return;
                    }
                    outer.set_value(target);
                    // The scrolled window may have clamped it.
                    imp.sync_facade();
                }
            ));
        }

        fn dispose(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            if let Some(timer) = self.pool_timer.take() {
                timer.remove();
            }
            if let Some(timer) = self.rebase_timer.take() {
                timer.remove();
            }
            self.unwatch_presses();
            self.set_vadjustment(None);
            if let Some((model, handler)) = self.model.take() {
                model.disconnect(handler);
            }
            for item in self.rows.take() {
                item.unparent();
            }
            for item in self.take_pools() {
                item.unparent();
            }
            if let Some(canvas) = self.canvas.get() {
                canvas.unparent();
            }
        }
    }

    impl WidgetImpl for HistoryList {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            // GTK asks again only after something below queued a resize.
            self.remeasure.set(true);
            if let Some(canvas) = self.canvas.get() {
                let _ = canvas.measure(orientation, -1);
            }
            if orientation == gtk::Orientation::Horizontal {
                // As narrow as the rows on screen can be, like the list view.
                let rows = self.rows.borrow().clone();
                let minimum = rows
                    .iter()
                    .filter(|item| item.is_child_visible())
                    .map(|item| item.measure(gtk::Orientation::Horizontal, -1).0)
                    .max()
                    .unwrap_or(0);
                (minimum, minimum.max(LANE_WIDTH), -1, -1)
            } else {
                (0, 0, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.allocate(width, height);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if self.canvas.get().is_some() || !row_cache() || !cull_rows() {
                self.parent_snapshot(snapshot);
                return;
            }
            let obj = self.obj();
            let height = obj.height() as f32;
            // The rows are the only children that are drawn.
            for item in self.rows.borrow().iter() {
                if !item.is_child_visible() {
                    continue;
                }
                let imp = item.imp();
                let (top, row_height) = imp.placed.get();
                let on_screen = top + row_height > -CULL_MARGIN && top < height + CULL_MARGIN;
                // A row that still waits for its mark is snapshotted
                // wherever it is: that is where the mark is decided.
                let waits = !imp.plain.get() && imp.marked.borrow().is_none();
                if on_screen || waits {
                    obj.snapshot_child(item, snapshot);
                }
            }
        }

        fn unmap(&self) {
            if let Some(tick) = self.tick.take() {
                tick.remove();
            }
            if let Some(timer) = self.rebase_timer.take() {
                timer.remove();
            }
            self.unwatch_presses();
            self.expire_pool();
            if let Some(marker) = self.marker.take() {
                marker.remove();
            }
            if let Some(idle) = self.between_frames.take() {
                idle.remove();
            }
            for item in self.rows.borrow().iter() {
                item.forget_picture();
            }
            self.parent_unmap();
        }

        fn map(&self) {
            self.parent_map();
            self.watch_presses();
            self.ensure_tick();
            self.rebase_later();
        }
    }

    impl ScrollableImpl for HistoryList {}

    impl HistoryList {
        /// The parent of the rows.
        fn host(&self) -> gtk::Widget {
            match self.canvas.get() {
                Some(canvas) => canvas.clone().upcast(),
                None => self.obj().clone().upcast(),
            }
        }

        /// Places the rows on the canvas, in content coordinates, and maps
        /// those near the view: see `canvas_mode`.
        pub(super) fn place_rows(&self) {
            let Some((_, lane, x, height, scale, left)) = self.place_key.get() else {
                return;
            };
            self.place_pending.set(false);
            self.placements.set(self.placements.get() + 1);
            if frame_log() {
                let mut log = self.frame_log.get();
                log.placed += 1;
                self.frame_log.set(log);
            }
            let (scale, left) = (f32::from_bits(scale), f32::from_bits(left));
            let page = f64::from(height);
            let origin = self.placed_at.get().floor();
            let map_ahead = page * MAP_AHEAD_SCREENS;
            let rows = self.rows.borrow().clone();
            // The rows' own code runs in here: nothing is borrowed meanwhile.
            let (heights, mut top): (Vec<i32>, f64) = {
                let window = self.window.borrow();
                ((0..rows.len()).map(|index| window.height(index)).collect(), window.lower())
            };
            let x = x as f32;
            // On a device pixel when the canvas is on one.
            let x = if scale > 0.0 { ((left + x) * scale).round() / scale - left } else { x };
            self.place_x.set(x);
            let mut allocated = 0;
            let mut changed = false;
            let mut range: Option<(usize, usize)> = None;
            for (index, (item, row_height)) in rows.iter().zip(heights).enumerate() {
                let row_top = top;
                top += f64::from(row_height);
                let y = row_top - origin;
                let near = y + f64::from(row_height) > -map_ahead && y < page + map_ahead;
                let imp = item.imp();
                imp.parked.set(false);
                let y = if scale > 0.0 {
                    ((row_top * f64::from(scale)).round() / f64::from(scale)) as f32
                } else {
                    row_top as f32
                };
                // A kept row is not allocated again: it may stay only
                // where it is, or a press could find it in another's place.
                if !near && item.is_child_visible() && imp.placed.get() != (y, row_height as f32) {
                    changed |= item.in_band();
                    item.set_child_visible(false);
                    item.set_kept(false);
                }
                changed |= item.set_in_band(near);
                imp.placed.set((y, row_height as f32));
                if !near {
                    continue;
                }
                range = Some((range.map_or(index, |(first, _)| first), index + 1));
                if imp.laid_out.replace(Some((lane, row_height))) != Some((lane, row_height)) {
                    allocated += 1;
                }
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x, y));
                self.allocate_item(item, lane, row_height, transform);
            }
            self.near.set(range.unwrap_or((0, 0)));
            if changed && let Some(canvas) = self.canvas.get() {
                canvas.queue_draw();
            }
            self.add_stats(|stats| stats.allocated += allocated);
        }

        /// Gives the mapped rows the places they have: one of them asked
        /// for a layout of its own content.
        pub(super) fn allocate_near(&self) {
            if self.place_pending.get() {
                self.place_rows();
                return;
            }
            let Some((_, lane, ..)) = self.place_key.get() else {
                return;
            };
            let (first, last) = self.near.get();
            let near: Vec<HistoryListItem> = {
                let rows = self.rows.borrow();
                rows.get(first..last.min(rows.len())).map(<[_]>::to_vec).unwrap_or_default()
            };
            let x = self.place_x.get();
            for item in near {
                let (y, height) = item.imp().placed.get();
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x, y));
                self.allocate_item(&item, lane, height as i32, transform);
            }
        }

        /// Between two frames: the rows that have come near the view are
        /// made ready, so that the frame that shows them finds their
        /// picture. See `prepare_rows`.
        fn prepare_near(&self) {
            let (Some(canvas), Some(key), Some(outer)) = (self.canvas.get(), self.place_key.get(), self.outer()) else {
                self.band_fill.set(false);
                return;
            };
            if !prepare_rows()
                || self.place_pending.get()
                || !self.obj().is_mapped()
                || key.0 != self.window.borrow().serial()
            {
                self.band_fill.set(false);
                return;
            }
            // Several rows in one go, and then none for a while: every
            // row that comes or goes makes the canvas put its picture
            // together again in the next frame, so one row a turn did
            // that in most frames of a fling.
            if self.near_wanted() {
                self.band_fill.set(true);
            }
            if !self.band_fill.get() {
                return;
            }
            // What this leaves over is for the next turn, or the layout.
            self.ahead.set(true);
            for _ in 0..if band_batches() { BAND_STEPS } else { 1 } {
                let before = self.band_steps.get();
                self.step_near(canvas, outer.value(), f64::from(key.3), key.1, true);
                if self.band_steps.get() == before {
                    self.band_fill.set(false);
                    break;
                }
                if glib::monotonic_time() > self.idle_due.get() - FRAME_MARGIN_US - BAND_STEP_US {
                    break;
                }
            }
            self.ahead.set(false);
        }

        /// Draws a row that was just mapped, out of any frame: its nodes
        /// are there when the canvas next asks, and marked unless the view
        /// flies past (see `mark_rested`).
        fn draw_ahead(&self, canvas: &HistoryCanvas, item: &HistoryListItem) {
            let draw = || {
                let scratch = gtk::Snapshot::new();
                canvas.snapshot_child(item, &scratch);
            };
            draw();
            let renderer = self.baker();
            if !row_cache() || (self.speed.get() > MARK_MAX_SPEED && renderer.is_none()) {
                return;
            }
            let scale = self
                .obj()
                .native()
                .and_then(|native| native.surface())
                .map_or(1.0, |surface| surface.scale()) as f32;
            let content = item.imp().live.borrow().clone();
            if let Some(content) = content
                && item.imp().marked.borrow().is_none()
            {
                self.mark_item(item, content, scale);
                if item.imp().marked.borrow().is_some() {
                    draw();
                }
            }
            if let Some(renderer) = renderer {
                self.bake(&renderer, item);
            }
        }

        /// The renderer, when it makes images between frames.
        fn baker(&self) -> Option<gsk::Renderer> {
            crate::utils::render_node::baker(&*self.obj())
        }

        /// Has the image of a marked row made now, out of any frame.
        fn bake(&self, renderer: &gsk::Renderer, item: &HistoryListItem) {
            let imp = item.imp();
            // A row too large for an image has its photos sent to the
            // GPU all the same: the renderer uploads every texture below
            // the node it is given.
            let mark = imp.marked.borrow().as_ref().map(|marked| marked.mark.clone()).or_else(|| {
                let live = imp.live.borrow().clone().filter(|_| imp.plain.get())?;
                Some(gsk::DebugNode::new(&live, ROW.into()).upcast())
            });
            let Some(mark) = mark else {
                return;
            };
            if imp.baked.replace(true) {
                return;
            }
            let started = glib::monotonic_time();
            crate::utils::render_node::bake(renderer, &mark);
            let mut bakes = self.bakes.get();
            bakes.0 += 1;
            bakes.1 += glib::monotonic_time() - started;
            self.bakes.set(bakes);
        }

        /// Follows the view with the mapped rows, by one row on each edge
        /// at most. Returns `false` when that is not enough.
        fn step_near(&self, canvas: &HistoryCanvas, value: f64, page: f64, lane: i32, prepare: bool) -> bool {
            let (mut first, mut last) = self.near.get();
            // Nothing in here changes the rows: a row that is mapped or
            // placed does not reach the model.
            let rows = self.rows.borrow();
            if first >= last || last > rows.len() {
                return rows.is_empty();
            }
            let origin = value.floor();
            // Between frames a row is found before a frame would find it.
            let fill = if band_batches() { BAND_FILL_SCREENS } else { 0.0 };
            let unmap_ahead = page * (MAP_AHEAD_SCREENS + PREPARE_AHEAD_SCREENS + fill);
            // A frame maps only what it is about to show (a row costs its
            // layout and its drawing then, 5 to 25 ms for a long one):
            // the rest is for the time between frames.
            let between = band_batches();
            let map_ahead = if prepare {
                unmap_ahead
            } else if between {
                FRAME_MAP_AHEAD
            } else {
                page * MAP_AHEAD_SCREENS
            };
            // What a frame cannot do without: the rows in the view.
            let must = if prepare || !between { map_ahead } else { 0.0 };
            let within = |item: &HistoryListItem, ahead: f64| {
                let (top, height) = item.imp().placed.get();
                let y = f64::from(top) - origin;
                y + f64::from(height) > -ahead && y < page + ahead
            };
            let x = self.place_x.get();
            // The rows' own code runs when one is mapped: decided first,
            // with nothing borrowed after.
            let mut enough = true;
            let mut shown: [Option<HistoryListItem>; 2] = [None, None];
            let mut hidden: [Option<HistoryListItem>; 2] = [None, None];
            if first > 0 && within(&rows[first - 1], map_ahead) {
                first -= 1;
                shown[0] = Some(rows[first].clone());
                enough &= !(first > 0 && within(&rows[first - 1], must));
            }
            if last < rows.len() && within(&rows[last], map_ahead) {
                shown[1] = Some(rows[last].clone());
                last += 1;
                enough &= !(last < rows.len() && within(&rows[last], must));
            }
            // A row that goes changes the canvas' picture as one that comes
            // does: together with one, unless it is far out by now.
            let slack = if shown.iter().any(Option::is_some) { UNMAP_SLACK } else { 4.0 * UNMAP_SLACK };
            // With rows made ready between frames a frame takes none away.
            let hide = prepare || !between;
            if hide && last - first > 1 && !within(&rows[first], unmap_ahead + slack) {
                hidden[0] = Some(rows[first].clone());
                first += 1;
            }
            if hide && last - first > 1 && !within(&rows[last - 1], unmap_ahead + slack) {
                last -= 1;
                hidden[1] = Some(rows[last].clone());
            }
            self.near.set((first, last));
            let changed = shown.iter().chain(hidden.iter()).flatten().count() as u32;
            self.band_steps.set(self.band_steps.get() + changed);
            // A view that jumped has none of its rows among the mapped.
            let covered = within(&rows[first], 0.0) || within(&rows[last - 1], 0.0) || {
                let (top, _) = rows[first].imp().placed.get();
                let (bottom, height) = rows[last - 1].imp().placed.get();
                f64::from(top) <= origin && f64::from(bottom + height) >= origin + page
            };
            drop(rows);
            if frame_log() && !prepare {
                let mut log = self.frame_log.get();
                log.shown += shown.iter().flatten().count() as u32;
                log.hidden += hidden.iter().flatten().count() as u32;
                self.frame_log.set(log);
            }
            for item in shown.into_iter().flatten() {
                let imp = item.imp();
                let (y, height) = imp.placed.get();
                let height = height as i32;
                item.set_in_band(true);
                if imp.laid_out.replace(Some((lane, height))) != Some((lane, height)) {
                    self.add_stats(|stats| stats.allocated += 1);
                }
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x, y));
                self.allocate_item(&item, lane, height, transform);
                canvas.queue_draw();
                if prepare {
                    self.draw_ahead(canvas, &item);
                }
            }
            for item in hidden.into_iter().flatten() {
                item.set_in_band(false);
                canvas.queue_draw();
            }
            enough && covered
        }

        /// The canvas' picture: every mapped row. The renderer leaves out
        /// the ones outside the view; the picture stays the same while the
        /// view moves over them.
        pub(super) fn snapshot_rows(&self, canvas: &gtk::Widget, snapshot: &gtk::Snapshot) {
            self.canvas_draws.set(self.canvas_draws.get() + 1);
            let start = glib::monotonic_time();
            let mut rows = 0;
            for item in self.rows.borrow().iter() {
                if item.in_band() {
                    canvas.snapshot_child(item, snapshot);
                    rows += 1;
                }
            }
            let mut cost = self.canvas_cost.get();
            cost.0 += glib::monotonic_time() - start;
            cost.1 += rows;
            self.canvas_cost.set(cost);
            if frame_log() {
                let mut log = self.frame_log.get();
                log.canvas_draws += 1;
                log.canvas_us += glib::monotonic_time() - start;
                self.frame_log.set(log);
            }
        }

        pub(super) fn outer(&self) -> Option<gtk::Adjustment> {
            self.vadjustment
                .borrow()
                .as_ref()
                .map(|(adjustment, _)| adjustment.clone())
        }

        fn set_vadjustment(&self, adjustment: Option<gtk::Adjustment>) {
            if let Some((old, handler)) = self.vadjustment.take() {
                old.disconnect(handler);
            }
            let Some(adjustment) = adjustment else {
                return;
            };
            let handler = adjustment.connect_value_changed(clone!(
                #[weak(rename_to = obj)]
                self.obj(),
                move |adjustment| obj.imp().scrolled(adjustment.value())
            ));
            self.vadjustment.replace(Some((adjustment, handler)));
            self.obj().queue_allocate();
        }

        /// The scrolled window (a finger, a fling, the wheel, the scrollbar)
        /// or the history's code moved the view.
        fn scrolled(&self, value: f64) {
            if self.configuring.get() {
                return;
            }
            let start = glib::monotonic_time();
            let (last_value, last_at) = self.speed_from.replace((value, start));
            if start > last_at {
                self.speed.set((value - last_value).abs() * 1e6 / (start - last_at) as f64);
            }
            self.moved_at.set(start);
            self.window.borrow_mut().remember(value);
            self.obj().queue_allocate();
            self.sync_facade();
            self.ensure_tick();
            self.rebase_later();
            let elapsed = glib::monotonic_time() - start;
            self.add_stats(|stats| stats.scroll_us += elapsed);
        }

        // ---- the origin of the content coordinates ----
        //
        // The coordinates are stable so that a drag or a fling, which GTK
        // computes in absolute values, is not disturbed by what lands or is
        // dropped. But where their origin is matters to GTK too: its spring
        // back from an overshoot (`gtk_kinetic_scrolling_tick`, GTK 4.24)
        // clamps a distance from the edge with the adjustment's bounds, which
        // only works while 0 is between the lower bound and the highest
        // value. With the end of the chat at -519 a drag past it threw the
        // view 469 px up and left the fling's tick running for good. So the
        // origin is put on the top of the viewport whenever that is safe: for
        // a new window, and when the view has rested with nothing pressed
        // (GTK then holds no value of its own: it takes the adjustment's when
        // the next drag begins). What remains is a fling that travels farther
        // than the rows kept behind it and then runs into the end of the
        // realised rows before it ever rests.

        /// Watches every press and release in the window, from the capture
        /// phase at its root, where no other handler can have stopped them.
        fn watch_presses(&self) {
            if self.press_watch.borrow().is_some() {
                return;
            }
            let Some(root) = self.obj().root() else {
                return;
            };
            let controller = gtk::EventControllerLegacy::new();
            controller.set_propagation_phase(gtk::PropagationPhase::Capture);
            controller.connect_event(clone!(
                #[weak(rename_to = obj)]
                self.obj(),
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, event| {
                    let imp = obj.imp();
                    match event.event_type() {
                        gdk::EventType::TouchBegin | gdk::EventType::ButtonPress => {
                            imp.pressed.set(true);
                        }
                        gdk::EventType::TouchEnd
                        | gdk::EventType::TouchCancel
                        | gdk::EventType::ButtonRelease => {
                            imp.pressed.set(false);
                            // The fling, if one follows, starts now.
                            imp.moved_at.set(glib::monotonic_time());
                            imp.rebase_later();
                        }
                        _ => {}
                    }
                    glib::Propagation::Proceed
                }
            ));
            root.add_controller(controller.clone());
            self.press_watch
                .replace(Some((root.upcast(), controller.upcast())));
        }

        /// Ends a fling that is still running, for code that is about to
        /// put the view somewhere: GTK's deceleration writes its own next
        /// value every frame and would take the view straight back (a
        /// message sent a second after a flick stayed below the fold). GTK
        /// has no call for it; switching kinetic scrolling off and on is
        /// what cancels it. Not while a finger is down: that drag goes on.
        pub(super) fn stop_fling(&self) {
            if self.pressed.get() {
                return;
            }
            if let Some(scrolled) = self.obj().parent().and_downcast::<gtk::ScrolledWindow>()
                && scrolled.is_kinetic_scrolling()
            {
                scrolled.set_kinetic_scrolling(false);
                scrolled.set_kinetic_scrolling(true);
            }
        }

        fn unwatch_presses(&self) {
            if let Some((root, controller)) = self.press_watch.take() {
                root.remove_controller(&controller);
            }
            self.pressed.set(false);
        }

        /// Asks for a new origin once the view has rested.
        fn rebase_later(&self) {
            if self.rebase_timer.borrow().is_some() || !self.obj().is_mapped() {
                return;
            }
            let timer = glib::timeout_add_local_once(
                std::time::Duration::from_micros(REBASE_REST_US as u64 + 50_000),
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move || {
                        let imp = obj.imp();
                        imp.rebase_timer.take();
                        let rested = glib::monotonic_time() - imp.moved_at.get() >= REBASE_REST_US;
                        if imp.pressed.get() {
                            // The release asks again.
                        } else if !rested {
                            imp.rebase_later();
                        } else if imp.current_value().floor() != 0.0 {
                            imp.rebase.set(true);
                            obj.queue_allocate();
                        }
                    }
                ),
            );
            self.rebase_timer.replace(Some(timer));
        }

        fn ahead(&self) -> f64 {
            (self.window.borrow().page() * ahead_screens()).max(600.0)
        }

        /// Rows farther than this from the viewport are dropped: two more
        /// screens than are realised ahead, so that a row is not dropped and
        /// realised again while the reader moves back and forth.
        fn keep(&self) -> f64 {
            self.ahead() + self.window.borrow().page() * 2.0
        }

        fn add_stats(&self, f: impl FnOnce(&mut FrameStats)) {
            let mut stats = self.frame_stats.get();
            f(&mut stats);
            self.frame_stats.set(stats);
        }

        // ---- rows ----

        /// A row widget for the item at `position`: bound, a child of the
        /// list, and measured for the lane. Returns it with its height.
        fn realise(&self, position: u32) -> Option<(HistoryListItem, i32)> {
            self.realise_with(position, true)
        }

        fn realise_with(&self, position: u32, from_pool: bool) -> Option<(HistoryListItem, i32)> {
            let model = self.model.borrow().as_ref().map(|(model, _)| model.clone())?;
            let object = model.item(position)?;
            let kind = RowKind::of(&object);

            let start = glib::monotonic_time();
            let pooled = from_pool.then(|| self.take_pooled(kind)).flatten();
            let was_pooled = pooled.is_some();
            let item = pooled.unwrap_or_else(|| {
                let item = HistoryListItem::new();
                log_children("new");
                item.set_child_visible(false);
                // Always the last child: see the module documentation.
                item.insert_before(&self.host(), gtk::Widget::NONE);
                item
            });
            item.imp().laid_out.set(None);
            let created = glib::monotonic_time();

            let settle = settle_rows();
            if settle {
                // SAFETY: the data is only looked at for being there.
                unsafe { item.set_data(RESIZE_STOP, true) };
            }
            // The position first: binding the item looks at its neighbours.
            item.row().set_list_position(position, false);
            item.row().set_item(Some(object));
            let settled = settle && item.activate_action(SETTLE, None).is_ok();
            let bound = glib::monotonic_time();

            let height = self.measure_item(&item);
            if settled {
                // Where it goes is not known yet; the size is.
                item.allocate(self.lane.get().max(1), height, -1, None);
            }
            if settle {
                // SAFETY: set above, as a `bool`.
                unsafe { item.steal_data::<bool>(RESIZE_STOP) };
            }
            let measured = glib::monotonic_time();

            if frame_log() {
                eprintln!(
                    "pp-row t={start} at={position} pooled={was_pooled} create_us={} bind_us={} measure_us={} height={height} content={}",
                    created - start,
                    bound - created,
                    measured - bound,
                    item.row().content_kind().map_or_else(|| "-".to_owned(), |(kind, n)| format!("{}x{n}", kind.name())),
                );
            }
            if let Some(log) = self.cost_log.borrow().as_ref() {
                (log.0)(&RowCost {
                    kind: Some(kind),
                    content: item.row().content_kind(),
                    pooled: was_pooled,
                    create_us: created - start,
                    bind_us: bound - created,
                    measure_us: measured - bound,
                });
            }
            Some((item, height))
        }

        /// Gives a row its place. The height is the one the window keeps
        /// for it; a row that asked for a resize since (GTK then has no
        /// size for it, and says so when it is allocated unasked) is
        /// measured here, and if it is another height now, all rows are
        /// measured again in the next layout. Otherwise GTK answers from
        /// what it remembers.
        fn allocate_item(&self, item: &HistoryListItem, lane: i32, height: i32, transform: gsk::Transform) {
            let (minimum, natural, _, _) = item.measure(gtk::Orientation::Vertical, lane.max(1));
            if natural.max(0) != height && !self.remeasure.replace(true) {
                self.obj().queue_allocate();
            }
            item.allocate(lane, height.max(minimum), -1, Some(transform));
        }

        fn measure_item(&self, item: &HistoryListItem) -> i32 {
            let _timer = crate::utils::stall_stats::scope("history.row.measure");
            let (_, natural, _, _) = item.measure(gtk::Orientation::Vertical, self.lane.get().max(1));
            natural.max(0)
        }

        /// Takes a row out of the window. It waits in the pool for an item
        /// of its kind: still a child, but unmapped and without an item.
        fn recycle(&self, item: HistoryListItem) {
            if item.is_child_visible() {
                item.set_child_visible(false);
            }
            item.set_kept(false);
            item.forget_picture();
            item.row().unbind();
            // The classes the history puts on the list's rows.
            for class in ["message-selected", "selection-run-start", "selection-run-end", "menu-active"] {
                item.remove_css_class(class);
            }
            let kind = item.row().kind();
            if kind == RowKind::Other && !pool_other() {
                log_children("unparent-other");
                item.unparent();
                return;
            }
            {
                let mut pool = self.pool.borrow_mut();
                let warm = pool.entry(kind).or_default();
                if warm.len() < POOL_WARM {
                    warm.push(item);
                    return;
                }
            }
            self.rest(item, kind);
        }

        /// Puts a row that is not in use away hidden, or drops it when
        /// there are enough of its kind.
        fn rest(&self, item: HistoryListItem, kind: RowKind) {
            let room = if kind == RowKind::Message { POOL_MESSAGES } else { POOL_OTHERS };
            let mut resting = self.resting.borrow_mut();
            let hidden = resting.entry(kind).or_default();
            if hidden.len() >= room || !spares() {
                drop(resting);
                log_children("unparent-full");
                item.unparent();
                return;
            }
            log_children("rest");
            // Behind every other child, so that the order of the hidden
            // rows is the order they are taken in.
            if item.next_sibling().is_some() {
                item.insert_before(&self.host(), gtk::Widget::NONE);
            }
            item.set_visible(false);
            hidden.push_back(item);
        }

        /// A row of `kind` that was used before, if there is one.
        fn take_pooled(&self, kind: RowKind) -> Option<HistoryListItem> {
            if let Some(item) = self.pool.borrow_mut().get_mut(&kind).and_then(Vec::pop) {
                return Some(item);
            }
            if kind == RowKind::Message
                && let Some(item) = self.fresh.borrow_mut().pop()
            {
                return Some(item);
            }
            let item = self.resting.borrow_mut().get_mut(&kind).and_then(VecDeque::pop_front)?;
            log_children("wake");
            item.set_visible(true);
            Some(item)
        }

        /// Every row that waits for reuse, taken out of the pools.
        fn take_pools(&self) -> Vec<HistoryListItem> {
            let mut items: Vec<_> = self.pool.take().into_values().flatten().collect();
            items.extend(self.resting.take().into_values().flatten());
            items.append(&mut self.fresh.borrow_mut());
            items
        }

        /// Hides the spare rows of the frame before.
        fn rest_fresh(&self) {
            let fresh = self.fresh.take();
            for item in fresh {
                self.rest(item, RowKind::Message);
            }
        }

        /// Empties the pool some time after the list went off screen.
        fn expire_pool(&self) {
            if let Some(timer) = self.pool_timer.take() {
                timer.remove();
            }
            if pool_ttl() == 0 {
                return;
            }
            let timer = glib::timeout_add_local_once(
                std::time::Duration::from_secs(pool_ttl()),
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move || {
                        let imp = obj.imp();
                        imp.pool_timer.take();
                        if obj.is_mapped() {
                            return;
                        }
                        for item in imp.take_pools() {
                            item.unparent();
                        }
                    }
                ),
            );
            self.pool_timer.replace(Some(timer));
        }

        /// Makes one message row out of `sample` (an item of a history, of
        /// any chat) and puts it with the hidden spare ones: made, bound
        /// once so that it has its content widget and its styles, measured,
        /// unbound. Returns whether more are wanted.
        pub(super) fn warm_one(&self, sample: &glib::Object) -> bool {
            let have = self.resting.borrow().get(&RowKind::Message).map_or(0, VecDeque::len)
                + self.pool.borrow().get(&RowKind::Message).map_or(0, Vec::len)
                + self.fresh.borrow().len()
                + self.rows.borrow().len();
            if have >= WARM_ROWS || !spares() || RowKind::of(sample) != RowKind::Message {
                return false;
            }
            let start = glib::monotonic_time();
            let item = HistoryListItem::new();
            log_children("new");
            item.set_child_visible(false);
            item.insert_before(&self.host(), gtk::Widget::NONE);
            let settle = settle_rows();
            if settle {
                // SAFETY: the data is only looked at for being there.
                unsafe { item.set_data(RESIZE_STOP, true) };
            }
            item.row().set_item(Some(sample.clone()));
            let settled = settle && item.activate_action(SETTLE, None).is_ok();
            let lane = match self.lane.get() {
                lane if lane > 0 => lane,
                _ => self.obj().root().map_or(0, |root| root.width()).clamp(1, LANE_WIDTH),
            };
            let (_, height, _, _) = item.measure(gtk::Orientation::Vertical, lane);
            if settled {
                item.allocate(lane, height.max(0), -1, None);
            }
            if settle {
                // SAFETY: set above, as a `bool`.
                unsafe { item.steal_data::<bool>(RESIZE_STOP) };
            }
            item.row().unbind();
            self.rest(item, RowKind::Message);
            if frame_log() {
                eprintln!("pp-warm t={start} us={} have={}", glib::monotonic_time() - start, have + 1);
            }
            true
        }

        /// The position of an item to make a spare message row with, when
        /// one is wanted.
        ///
        /// Scrolling away from an end of the history adds rows at the
        /// front long before any is dropped at the back, and the same goes
        /// for the first move after a chat opens. With enough spare rows
        /// for the window at its largest, those rows are reused ones too.
        fn spare_wanted(&self) -> Option<u32> {
            let window = self.window.borrow();
            let mean = window.mean_height();
            if mean <= 0.0 || !spares() {
                return None;
            }
            let largest = (self.ahead_of(&window) + self.keep_of(&window) + window.page()) / mean;
            let rows = self.rows.borrow();
            let resting = self.resting.borrow().get(&RowKind::Message).map_or(0, VecDeque::len);
            let spare = resting
                + self.pool.borrow().get(&RowKind::Message).map_or(0, Vec::len)
                + self.fresh.borrow().len();
            if resting >= POOL_MESSAGES || (rows.len() + spare) as f64 >= largest {
                return None;
            }
            // Any message will do: the row is unbound again at once.
            rows.iter()
                .position(|item| item.row().kind() == RowKind::Message)
                .map(|index| window.start() + index as u32)
        }

        /// Makes one spare message row. Returns whether it did.
        fn make_spare(&self) -> bool {
            let Some(position) = self.spare_wanted() else {
                return false;
            };
            let Some((item, _)) = self.realise_with(position, false) else {
                return false;
            };
            item.row().unbind();
            self.fresh.borrow_mut().push(item);
            true
        }

        fn realise_side(&self, side: Side, position: u32) -> bool {
            match side {
                Side::Above => {
                    let Some((item, height)) = self.realise(position) else {
                        return false;
                    };
                    let before = self.edge_before(Side::Above);
                    self.rows.borrow_mut().insert(0, item.clone());
                    self.window.borrow_mut().push_front(height);
                    self.edge_after(before, Side::Above, Some(&item));
                }
                Side::Below => {
                    let Some((item, height)) = self.realise(position) else {
                        return false;
                    };
                    let before = self.edge_before(Side::Below);
                    self.rows.borrow_mut().push(item.clone());
                    self.window.borrow_mut().push_back(height);
                    self.edge_after(before, Side::Below, Some(&item));
                }
            }
            true
        }

        fn drop_side(&self, side: Side) {
            let before = self.edge_before(side);
            let item = match side {
                Side::Above => {
                    self.window.borrow_mut().pop_front();
                    self.rows.borrow_mut().remove(0)
                }
                Side::Below => {
                    self.window.borrow_mut().pop_back();
                    self.rows.borrow_mut().pop().unwrap()
                }
            };
            self.edge_after(before, side, None);
            self.recycle(item);
        }

        /// What `edge_after` needs from before a row comes or goes on
        /// `side` of the window: the geometry's serial and the far edge of
        /// the rows, which stays where it is when no other row moves.
        fn edge_before(&self, side: Side) -> (u64, f64) {
            let window = self.window.borrow();
            let far = match side {
                Side::Above => window.upper(),
                Side::Below => window.lower(),
            };
            (window.serial(), far)
        }

        /// A row came (`added`) or went on `side` of the window. When the
        /// other rows are where they were, their places on the canvas hold:
        /// the new row gets its place, and the next layout has nothing to
        /// go through.
        fn edge_after(&self, before: (u64, f64), side: Side, added: Option<&HistoryListItem>) {
            let Some(key) = self.place_key.get() else {
                return;
            };
            if self.canvas.get().is_none() {
                return;
            }
            let window = self.window.borrow();
            let far = match side {
                Side::Above => window.upper(),
                Side::Below => window.lower(),
            };
            let (first, last) = self.near.get();
            let len = (window.end() - window.start()) as usize;
            let near = match (side, added.is_some()) {
                (Side::Above, true) => Some((first + 1, last + 1)),
                (Side::Above, false) => (first > 0).then(|| (first - 1, last - 1)),
                (Side::Below, true) => Some((first, last)),
                (Side::Below, false) => (last <= len).then_some((first, last)),
            };
            let (Some(near), true) = (near, key.0 == before.0 && far == before.1 && first < last) else {
                // The next layout places every row.
                self.place_key.set(None);
                return;
            };
            if let Some(item) = added {
                let index = if side == Side::Above { 0 } else { len - 1 };
                let top = window.row_top(index);
                let scale = f64::from(f32::from_bits(key.4));
                let y = if scale > 0.0 { ((top * scale).round() / scale) as f32 } else { top as f32 };
                item.imp().placed.set((y, window.height(index) as f32));
                item.imp().parked.set(false);
            }
            self.near.set(near);
            self.place_key.set(Some((window.serial(), key.1, key.2, key.3, key.4, key.5)));
        }

        fn drop_all(&self) {
            let rows = self.rows.take();
            self.window.borrow_mut().clear();
            for item in rows {
                self.recycle(item);
            }
        }

        /// Starts a window at `position`.
        fn seed(&self, position: u32, at_bottom: bool) {
            if frame_log() {
                let window = self.window.borrow();
                eprintln!(
                    "pp-model t={} seed at={position} at_bottom={at_bottom} window={}..{} of {}",
                    glib::monotonic_time(),
                    window.start(),
                    window.end(),
                    window.n_items(),
                );
            }
            self.drop_all();
            // A new window: its first screen comes in turns (`open_fill`).
            self.opening.set(open_fill());
            self.opening_since.set(0);
            let Some((item, height)) = self.realise(position) else {
                return;
            };
            self.rows.borrow_mut().push(item);
            self.window.borrow_mut().seed(position, height, at_bottom);
            // A new window has its origin where it opens.
            self.rebase.set(true);
        }

        /// Realises what the viewport itself needs, at once.
        fn cover_viewport(&self) {
            let start = glib::monotonic_time();
            let mut count = 0;
            let staged = self.opening.get();
            // After the first frame of a new window its rows come between
            // frames, as long as something runs there.
            let since = self.opening_since.get();
            let waits = staged && since != 0 && start - since < OPEN_FILL_MAX_US && {
                self.ensure_tick();
                self.tick.borrow().is_some()
            };
            loop {
                let need = {
                    let window = self.window.borrow();
                    window.next_need(window.wanted_value(), 0.0)
                };
                let Some(need) = need.filter(|need| need.urgent) else {
                    if staged {
                        self.opening.set(false);
                    }
                    break;
                };
                if waits || !self.realise_side(need.side, need.position) {
                    break;
                }
                count += 1;
                if staged && glib::monotonic_time() - start >= OPEN_FRAME_US {
                    self.ensure_tick();
                    break;
                }
            }
            if staged && since == 0 {
                self.opening_since.set(start);
            }
            if count > 0 {
                let elapsed = glib::monotonic_time() - start;
                self.add_stats(|stats| {
                    stats.urgent += count;
                    stats.urgent_us += elapsed;
                });
            }
        }

        // ---- model ----

        pub(super) fn set_model(&self, model: Option<gio::ListModel>) {
            if let Some((old, handler)) = self.model.take() {
                old.disconnect(handler);
            }
            self.drop_all();
            self.pending_scroll.set(None);
            let n_items = model.as_ref().map_or(0, |model| model.n_items());
            self.window.borrow_mut().set_n_items(n_items);
            if let Some(model) = model {
                let handler = model.connect_items_changed(clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move |_, position, removed, added| {
                        obj.imp().items_changed(position, removed, added)
                    }
                ));
                self.model.replace(Some((model, handler)));
            }
            self.obj().queue_allocate();
            self.sync_facade();
        }

        /// Whether the place in the window where a change of the model at
        /// `position` begins is farther from the viewport than rows are
        /// mapped: nothing that happens there can be seen.
        fn off_screen(&self, position: u32) -> bool {
            let window = self.window.borrow();
            let Some(index) = window.index_of(position) else {
                return false;
            };
            let y = window.row_top(index) - self.current_value();
            let margin = window.page() * MAP_AHEAD_SCREENS;
            y < -margin || y > window.page() + margin
        }

        fn items_changed(&self, position: u32, removed: u32, added: u32) {
            // New items between realised rows are realised at once only
            // where that shows. A page of history lands between the last
            // realised message and the spacer at the end of the model, with
            // the window realised that far ahead of the viewport; in a
            // channel of albums a page is a handful of items, and realising
            // them here, outside the frame's budget, was a stall of several
            // rows' worth for every page (4 ms on average and up to 10 ms on
            // the touch rig). Away from the viewport the rows behind the
            // new items are given up instead and everything comes back
            // within the budget.
            let inline_max = if self.off_screen(position) {
                0
            } else {
                INLINE_MAX
            };
            let splice = self
                .window
                .borrow_mut()
                .splice(position, removed, added, inline_max);
            if frame_log() {
                eprintln!(
                    "pp-model t={} changed at={position} removed={removed} added={added} inline_max={inline_max} dropped={} cut={} fill={:?}",
                    glib::monotonic_time(),
                    splice.dropped.len(),
                    splice.cut.len(),
                    splice.fill.map(|(_, first, count)| (first, count)),
                );
            }
            let mut gone: Vec<HistoryListItem> = Vec::new();
            {
                let mut rows = self.rows.borrow_mut();
                gone.extend(rows.drain(splice.dropped.clone()));
                gone.extend(rows.drain(splice.cut.clone()));
            }
            for item in gone {
                self.recycle(item);
            }
            if let Some((index, first, count)) = splice.fill {
                let mut items = Vec::new();
                let mut heights = Vec::new();
                for position in first..first + count {
                    if let Some((item, height)) = self.realise(position) {
                        items.push(item);
                        heights.push(height);
                    }
                }
                if items.len() as u32 == count {
                    self.window.borrow_mut().insert(index, &heights);
                    self.rows.borrow_mut().splice(index..index, items);
                } else {
                    // The model does not have what it announced: start over.
                    for item in items {
                        self.recycle(item);
                    }
                    self.drop_all();
                }
            }

            // Positions follow the model; the rows next to the change have
            // new neighbours.
            let rows = self.rows.borrow().clone();
            let start = self.window.borrow().start();
            let edge = splice.dropped.start;
            let touched = !splice.dropped.is_empty() || splice.fill.is_some() || !splice.cut.is_empty();
            for (index, item) in rows.iter().enumerate() {
                let near = touched && (index + 1 >= edge && index <= edge + added as usize);
                item.row().set_list_position(start + index as u32, near);
            }
            // The end rows look at items that are not realised.
            if let Some(first) = rows.first() {
                first.row().apply_message_grouping();
            }
            if let Some(last) = rows.last() {
                last.row().apply_message_grouping();
                last.row().apply_bottom_inset();
            }

            self.obj().queue_allocate();
            self.sync_facade();
            self.ensure_tick();
        }

        // ---- layout ----

        fn allocate(&self, width: i32, height: i32) {
            let started = glib::monotonic_time();
            if frame_log() {
                let log = self.frame_log.replace(FrameLog { t: started, ..Default::default() });
                if log.layout_us > 500 || log.placed + log.shown + log.hidden + log.canvas_draws > 0 {
                    eprintln!(
                        "pp-hist t={} layout_us={} placed={} shown={} hidden={} canvas_draws={} canvas_us={} row_draws={}/{}/{}/{} row_us={}",
                        log.t,
                        log.layout_us,
                        log.placed,
                        log.shown,
                        log.hidden,
                        log.canvas_draws,
                        log.canvas_us,
                        log.row_draws[0],
                        log.row_draws[1],
                        log.row_draws[2],
                        log.row_draws[3],
                        log.row_us,
                    );
                }
            }
            let lane = width.clamp(1, LANE_WIDTH);
            let x = (width - lane) / 2;
            let page = f64::from(height);
            self.window.borrow_mut().set_page(page);

            if self.lane.replace(lane) != lane && !self.window.borrow().is_empty() {
                // A new width: every row has another height. Keep the rows
                // on screen and measure those; the rest come back at the new
                // width within the budget.
                loop {
                    let side = {
                        let window = self.window.borrow();
                        window.next_trim(window.value(), 0.0)
                    };
                    match side {
                        Some(side) => self.drop_side(side),
                        None => break,
                    }
                }
                self.remeasure.set(true);
            }

            if self.remeasure.replace(false) {
                let start = glib::monotonic_time();
                let rows = self.rows.borrow().clone();
                for (index, item) in rows.iter().enumerate() {
                    let height = self.measure_item(item);
                    let changed = self.window.borrow().height(index) != height;
                    if changed {
                        self.window.borrow_mut().set_height(index, height);
                        item.imp().laid_out.set(None);
                    }
                }
                let elapsed = glib::monotonic_time() - start;
                self.add_stats(|stats| stats.remeasure_us += elapsed);
            }

            self.apply_pending_scroll();
            if self.window.borrow().is_empty() {
                // A fresh window opens on the newest message.
                let n_items = self.window.borrow().n_items();
                if n_items > 0 {
                    self.seed(n_items - 1, true);
                }
            }
            self.cover_viewport();

            let Some(outer) = self.outer() else {
                return;
            };
            if self.rebase.replace(false) {
                // By whole pixels: the rows are laid out on those.
                let mut window = self.window.borrow_mut();
                let value = window.value().floor();
                if value != 0.0 {
                    window.shift(-value);
                }
            }
            let (value, lower, upper) = {
                let window = self.window.borrow();
                (window.value(), window.lower(), window.upper())
            };
            // The anchor gives back the value it was taken from only up to
            // rounding: a view that did not move keeps its exact value.
            let value = if (value - outer.value()).abs() < 0.01 {
                outer.value()
            } else {
                value
            };
            self.configuring.set(true);
            outer.configure(
                value,
                lower,
                upper.max(lower + page),
                page * 0.1,
                page * 0.9,
                page,
            );
            if let Some(hadjustment) = self.hadjustment.borrow().as_ref() {
                let width = f64::from(width);
                hadjustment.configure(0.0, 0.0, width, 0.0, width, width);
            }
            self.configuring.set(false);
            // The history follows the list-view-like adjustment and may move
            // the view from there (it scrolls a sticky view to the bottom).
            self.sync_facade();
            let value = outer.value();
            self.window.borrow_mut().remember(value);

            // Rows are laid out on whole pixels, as the list view did.
            let origin = value.floor();
            // The device pixel grid, when logical pixels are not on it:
            // the scale, and where the list is on the surface.
            let grid = row_cache()
                .then(|| self.obj().native())
                .flatten()
                .and_then(|native| {
                    let scale = native.surface()?.scale();
                    if scale.fract() == 0.0 {
                        return None;
                    }
                    // Where the list is in the window: the walk up the
                    // tree is 0.4 ms on a OnePlus 6T, and the answer only
                    // changes with the layout around the list.
                    let key = (width, height, started / ORIGIN_PERIOD_US);
                    let origin = match self.origin.get() {
                        Some((known, x, y)) if known == key => (x, y),
                        _ => {
                            let origin = self.obj().compute_point(&native, &graphene::Point::zero())?;
                            let (left, top) = native.surface_transform();
                            let origin = (left as f32 + origin.x(), top as f32 + origin.y());
                            self.origin.set(Some((key, origin.0, origin.1)));
                            origin
                        }
                    };
                    Some((scale as f32, origin.0, origin.1))
                });
            if let Some(canvas) = self.canvas.get() {
                let (scale, left, list_top) = grid.unwrap_or((0.0, 0.0, 0.0));
                // The canvas' origin is the origin of the content
                // coordinates, on a device pixel.
                let shift = if scale > 0.0 {
                    let scale = f64::from(scale);
                    (((f64::from(list_top) - origin) * scale).round() / scale - f64::from(list_top)) as f32
                } else {
                    -origin as f32
                };
                self.canvas_shift.set(shift);
                let serial = self.window.borrow().serial();
                let key: PlaceKey = (serial, lane, x, height, scale.to_bits(), left.to_bits());
                self.placed_at.set(value);
                self.layouts.set(self.layouts.get() + 1);
                let why = match self.place_key.get() {
                    None => 0,
                    Some(old) if old.0 != key.0 => 1,
                    Some(old) if old != key => 2,
                    Some(_) => 3,
                };
                if self.place_key.get() != Some(key) || !self.step_near(canvas, value, page, lane, false) {
                    let mut reasons = self.place_reasons.get();
                    reasons[why] += 1;
                    self.place_reasons.set(reasons);
                    self.place_key.set(Some(key));
                    self.place_pending.set(true);
                    canvas.queue_draw();
                }
                let transform = gsk::Transform::new().translate(&graphene::Point::new(0.0, shift));
                // A row that asks for a resize asks the canvas too.
                let _ = canvas.measure(gtk::Orientation::Horizontal, -1);
                canvas.allocate(width, height, -1, Some(transform));
                if self.place_pending.get() {
                    self.place_rows();
                }
                let at_edge = {
                    let window = self.window.borrow();
                    (window.unrealised_above() > 0 && value <= window.lower() + 0.5)
                        || (window.unrealised_below() > 0 && value + page >= window.upper() - 0.5)
                };
                if at_edge {
                    self.edge_frames.set(self.edge_frames.get() + 1);
                }
                let elapsed = glib::monotonic_time() - started;
                self.add_stats(|stats| stats.allocate_us += elapsed);
                if frame_log() {
                    let mut log = self.frame_log.get();
                    log.layout_us = elapsed;
                    self.frame_log.set(log);
                }
                self.ensure_tick();
                return;
            }
            let rows = self.rows.borrow().clone();
            let heights: Vec<i32> = {
                let window = self.window.borrow();
                (0..rows.len()).map(|index| window.height(index)).collect()
            };
            let mut top = self.window.borrow().lower();
            let map_ahead = page * MAP_AHEAD_SCREENS;
            let mut allocated = 0;
            for (item, row_height) in rows.iter().zip(heights) {
                let y = top - origin;
                top += f64::from(row_height);
                let near = y + f64::from(row_height) > -map_ahead && y < page + map_ahead;
                if item.is_child_visible() != near {
                    item.set_child_visible(near);
                }
                if !near {
                    item.imp().parked.set(false);
                    continue;
                }
                let fresh = item.imp().laid_out.replace(Some((lane, row_height))) != Some((lane, row_height));
                if fresh {
                    allocated += 1;
                }
                // A marked row's image has the pixels the row has on
                // screen only when the row starts on a device pixel.
                let (x, y) = (x as f32, y as f32);
                let (x, y) = grid.map_or((x, y), |(scale, left, top)| {
                    let snap = |at: f32| (at * scale).round() / scale;
                    (snap(left + x) - left, snap(top + y) - top)
                });
                let imp = item.imp();
                imp.placed.set((y, row_height as f32));
                // A row that is off screen and not snapshotted there (see
                // `snapshot`) is placed once, out of sight, and stays
                // there until it comes near: two of three mapped rows.
                let off_screen = y + row_height as f32 <= -CULL_MARGIN || y >= height as f32 + CULL_MARGIN;
                let idle = cull_rows()
                    && row_cache()
                    && off_screen
                    && !fresh
                    && (imp.plain.get() || imp.marked.borrow().is_some());
                if idle && imp.parked.get() {
                    continue;
                }
                imp.parked.set(idle);
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x, y));
                self.allocate_item(item, lane, row_height, transform);
            }

            let at_edge = {
                let window = self.window.borrow();
                (window.unrealised_above() > 0 && value <= window.lower() + 0.5)
                    || (window.unrealised_below() > 0 && value + page >= window.upper() - 0.5)
            };
            if at_edge {
                self.edge_frames.set(self.edge_frames.get() + 1);
            }
            let elapsed = glib::monotonic_time() - started;
            self.add_stats(|stats| {
                stats.allocated += allocated;
                stats.allocate_us += elapsed;
            });
            self.ensure_tick();
        }

        fn apply_pending_scroll(&self) {
            let Some((position, align)) = self.pending_scroll.take() else {
                return;
            };
            let n_items = self.window.borrow().n_items();
            if n_items == 0 {
                return;
            }
            let position = position.min(n_items - 1);
            let index = self.window.borrow().index_of(position);
            let index = match index {
                Some(index) => {
                    if align == Align::Nearest {
                        let mut window = self.window.borrow_mut();
                        let value = window.value();
                        if let Some(target) = window.reveal(index, value) {
                            window.remember(target);
                        }
                    }
                    index
                }
                None => {
                    let gap = {
                        let window = self.window.borrow();
                        (!window.is_empty() && position >= window.end()).then(|| position - window.end())
                    };
                    let extended = extend_window()
                        && gap.is_some_and(|gap| gap < EXTEND_MAX)
                        && self.extend_below(position);
                    let reached = self.window.borrow().index_of(position).filter(|_| extended);
                    match reached {
                        Some(index) => {
                            if align == Align::Nearest {
                                let mut window = self.window.borrow_mut();
                                let value = window.value();
                                if let Some(target) = window.reveal(index, value) {
                                    window.remember(target);
                                }
                            }
                            return self.align_pending(index, align);
                        }
                        None => {
                            // Not realised: a new window there. An item below
                            // what is realised arrives at the bottom edge,
                            // one above at the top edge, as a list view
                            // scrolls to an item.
                            let below = self.window.borrow().is_empty()
                                || position >= self.window.borrow().end();
                            self.seed(position, below && align == Align::Nearest);
                            0
                        }
                    }
                }
            };
            self.align_pending(index, align);
        }

        /// Realises the items from the end of the window down to
        /// `position`. Returns whether it got there.
        fn extend_below(&self, position: u32) -> bool {
            loop {
                let end = self.window.borrow().end();
                if end > position {
                    return true;
                }
                if !self.realise_side(Side::Below, end) || self.window.borrow().end() == end {
                    return false;
                }
            }
        }

        fn align_pending(&self, index: usize, align: Align) {
            // The rows this position needs around the item are realised
            // before the frame is drawn (`cover_viewport`).
            let mut window = self.window.borrow_mut();
            if window.is_empty() {
                return;
            }
            match align {
                Align::Nearest => {}
                Align::Start => window.anchor_at(index, 0.0),
                Align::Centre => {
                    let spare = (window.page() - f64::from(window.height(index))).max(0.0);
                    window.anchor_at(index, -(spare / 2.0).floor());
                }
            }
        }

        // ---- rows that only move ----

        /// Makes sure the rows that have rested long enough get marked.
        /// See `row_cache`.
        pub(super) fn mark_later(&self) {
            if self.marker.borrow().is_some() {
                return;
            }
            // Below the frame clock: only when no frame is due.
            let id = glib::timeout_add_local_full(
                std::time::Duration::from_millis(MARK_PERIOD_MS),
                glib::Priority::DEFAULT_IDLE,
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let imp = obj.imp();
                        if imp.mark_rested() {
                            glib::ControlFlow::Continue
                        } else {
                            imp.marker.take();
                            glib::ControlFlow::Break
                        }
                    }
                ),
            );
            self.marker.replace(Some(id));
        }

        /// Marks the rows that are due for it. Returns whether more rows
        /// will be.
        fn mark_rested(&self) -> bool {
            let obj = self.obj();
            if !obj.is_mapped() {
                return false;
            }
            let Some(native) = obj.native() else {
                return false;
            };
            let scale = native.surface().map_or(1.0, |surface| surface.scale()) as f32;
            let now = glib::monotonic_time();
            // Not in a fling: a row's image is made in the frame that
            // first shows the marked row, which costs more than drawing
            // the row once, and a fling shows a row for a few frames.
            let renderer = self.baker();
            if renderer.is_none() && self.speed.get() > MARK_MAX_SPEED && now - self.moved_at.get() < MARK_REST_US {
                return true;
            }
            let rows = self.rows.borrow().clone();
            let mut waiting = false;
            let mut bakes = 0;
            for item in rows.iter() {
                let imp = item.imp();
                if !item.in_band() {
                    continue;
                }
                if imp.marked.borrow().is_some() || imp.plain.get() {
                    // A few at a time: a frame may be due.
                    if let Some(renderer) = renderer.as_ref()
                        && !imp.baked.get()
                    {
                        if bakes < BAKES_PER_TURN {
                            self.bake(renderer, item);
                            bakes += 1;
                        } else {
                            waiting = true;
                        }
                    }
                    continue;
                }
                let Some(content) = imp.live.borrow().clone() else {
                    continue;
                };
                if now - imp.live_since.get() < MARK_REST_US {
                    waiting = true;
                    continue;
                }
                self.mark_item(item, content, scale);
            }
            waiting
        }

        /// Marks `item`, whose content is `content`: as a whole, by its
        /// parts when it is too large for one image, or as not to be marked.
        fn mark_item(&self, item: &HistoryListItem, content: gsk::RenderNode, scale: f32) {
            let imp = item.imp();
            imp.baked.set(false);
            let bounds = content.bounds();
            if bounds.width() * scale * bounds.height() * scale > mark_max_pixels() {
                // Too large as a whole: its parts that are not.
                let parts = mark_parts()
                    .then(|| crate::utils::render_node::mark_parts(&content, scale, mark_max_pixels()))
                    .flatten();
                match parts {
                    Some(mark) => {
                        imp.marked.replace(Some(Marked::new(content, &mark)));
                        item.queue_draw();
                        self.part_marks.set(self.part_marks.get() + 1);
                    }
                    None => imp.plain.set(true),
                }
                return;
            }
            let mark = gsk::DebugNode::new(&content, CACHE_MARK.into()).upcast();
            imp.marked.replace(Some(Marked::new(content, &mark)));
            item.queue_draw();
            self.marks.set(self.marks.get() + 1);
        }

        // ---- per-frame work ----

        pub(super) fn ensure_tick(&self) {
            if self.tick.borrow().is_some() || !self.obj().is_mapped() || !self.has_work() {
                return;
            }
            let id = self.obj().add_tick_callback(|obj, clock| {
                let imp = obj.imp();
                let more = if realise_between_frames() {
                    imp.maintain_after_frame(clock);
                    imp.has_work()
                } else {
                    imp.maintain(budget())
                };
                if more {
                    glib::ControlFlow::Continue
                } else {
                    imp.tick.take();
                    glib::ControlFlow::Break
                }
            });
            self.tick.replace(Some(id));
        }

        fn current_value(&self) -> f64 {
            self.outer()
                .map_or_else(|| self.window.borrow().value(), |outer| outer.value())
        }

        fn has_work(&self) -> bool {
            if self.lane.get() == 0 {
                return false;
            }
            let value = self.current_value();
            let window = self.window.borrow();
            let busy = window.next_need(value, self.ahead_of(&window)).is_some()
                || window.next_trim(value, self.keep_of(&window)).is_some();
            drop(window);
            busy
                || !self.fresh.borrow().is_empty()
                || self.spare_wanted().is_some()
                || self.band_fill.get()
                || self.near_wanted()
        }

        /// Whether a row next to the mapped ones has come near enough to
        /// be made ready between frames: see `prepare_near`.
        fn near_wanted(&self) -> bool {
            let (Some(_), Some(key), Some(outer)) = (self.canvas.get(), self.place_key.get(), self.outer()) else {
                return false;
            };
            if !prepare_rows() || self.place_pending.get() {
                return false;
            }
            let (first, last) = self.near.get();
            let rows = self.rows.borrow();
            if first >= last || last > rows.len() {
                return false;
            }
            let page = f64::from(key.3);
            let origin = outer.value().floor();
            let ahead = page * (MAP_AHEAD_SCREENS + PREPARE_AHEAD_SCREENS);
            let within = |item: &HistoryListItem| {
                let (top, height) = item.imp().placed.get();
                let y = f64::from(top) - origin;
                y + f64::from(height) > -ahead && y < page + ahead
            };
            (first > 0 && within(&rows[first - 1])) || (last < rows.len() && within(&rows[last]))
        }

        fn ahead_of(&self, window: &Window) -> f64 {
            (window.page() * ahead_screens()).max(600.0)
        }

        fn keep_of(&self, window: &Window) -> f64 {
            self.ahead_of(window) + window.page() * 2.0
        }

        /// Has the rows realised and dropped once this frame is done, in
        /// the time left until the next one is due. The frame itself then
        /// only places rows that are there.
        fn maintain_after_frame(&self, clock: &gdk::FrameClock) {
            if self.between_frames.borrow().is_some() {
                return;
            }
            let frame_time = clock.frame_time();
            let (interval, _) = clock.refresh_info(frame_time);
            let due = frame_time + if interval > 0 { interval } else { 16_667 };
            // Below the frame clock: after this frame's drawing.
            let id = glib::idle_add_local_full(
                glib::Priority::DEFAULT_IDLE,
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let imp = obj.imp();
                        imp.between_frames.take();
                        // Done a millisecond before the next frame is due;
                        // one row whatever the time, or a slow frame would
                        // leave the list without rows for good.
                        imp.idle_due.set(due);
                        imp.prepare_near();
                        let left = due - FRAME_MARGIN_US - glib::monotonic_time();
                        imp.maintain(left.clamp(0, budget_between_frames()));
                        glib::ControlFlow::Break
                    }
                ),
            );
            self.between_frames.replace(Some(id));
        }

        /// One share of realising and dropping rows, of about `budget` µs.
        /// Returns whether more is left.
        fn maintain(&self, budget: i64) -> bool {
            if self.lane.get() == 0 {
                return false;
            }
            let start = glib::monotonic_time();
            self.rest_fresh();
            let value = self.current_value();
            let ahead = self.ahead();
            let mut realised = 0;
            loop {
                let need = self.window.borrow().next_need(value, ahead);
                let Some(need) = need else {
                    break;
                };
                if !self.realise_side(need.side, need.position) {
                    break;
                }
                realised += 1;
                if glib::monotonic_time() - start >= budget {
                    break;
                }
            }
            let realise_us = glib::monotonic_time() - start;

            let keep = self.keep();
            let mut trimmed = 0;
            while trimmed < TRIM_PER_FRAME {
                let side = self.window.borrow().next_trim(value, keep);
                let Some(side) = side else {
                    break;
                };
                self.drop_side(side);
                trimmed += 1;
                if trimmed > 0 && glib::monotonic_time() - start >= budget {
                    break;
                }
            }

            if realised > 0 || trimmed > 0 {
                self.add_stats(|stats| {
                    stats.realised += realised;
                    stats.realise_us += realise_us;
                    stats.trimmed += trimmed as u32;
                });
                self.obj().queue_allocate();
            } else if start - self.moved_at.get() >= SPARE_REST_US {
                // Nothing else to do and the view is at rest: one spare
                // row a frame.
                let made = self.make_spare();
                let spare_us = glib::monotonic_time() - start;
                if made {
                    self.add_stats(|stats| {
                        stats.spares += 1;
                        stats.spare_us += spare_us;
                    });
                }
            }
            let more = self.has_work();
            let elapsed = glib::monotonic_time() - start;
            self.add_stats(|stats| stats.tick_us += elapsed);
            more
        }

        // ---- the list-view-like adjustment ----

        /// Brings the history's adjustment in line with the scrolled
        /// window's and the model.
        pub(super) fn sync_facade(&self) {
            // Handlers of the facade run inside `configure` below and may
            // get here again (the history moves the view from them): the
            // outermost call then goes round once more.
            if self.syncing_facade.replace(true) {
                self.facade_stale.set(true);
                return;
            }
            loop {
                self.facade_stale.set(false);
                self.sync_facade_once();
                if !self.facade_stale.get() {
                    break;
                }
            }
            self.syncing_facade.set(false);
        }

        fn sync_facade_once(&self) {
            let Some(outer) = self.outer() else {
                return;
            };
            let (above, below, lower, upper) = {
                let window = self.window.borrow();
                let mean = window.mean_height();
                (
                    f64::from(window.unrealised_above()) * mean,
                    f64::from(window.unrealised_below()) * mean,
                    window.lower(),
                    window.upper(),
                )
            };
            let page = outer.page_size();
            let offset = above - lower;
            self.facade_offset.set(offset);
            self.facade.configure(
                outer.value() + offset,
                0.0,
                (upper - lower).max(page) + above + below,
                outer.step_increment(),
                outer.page_increment(),
                page,
            );
        }
    }
}

glib::wrapper! {
    pub(crate) struct HistoryList(ObjectSubclass<imp::HistoryList>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl Default for HistoryList {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl HistoryList {
    pub(crate) fn model(&self) -> Option<gio::ListModel> {
        self.imp().model.borrow().as_ref().map(|(model, _)| model.clone())
    }

    /// Makes spare message rows out of `sample` while nothing else is
    /// going on, one a turn of the main loop, so that the first chat that
    /// is opened finds its rows made (see `warm_one`).
    pub(crate) fn warm_pool(&self, sample: &glib::Object) {
        if !warm_rows() {
            return;
        }
        let sample = sample.clone();
        glib::idle_add_local_full(
            glib::Priority::LOW,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    // Not while a chat is open: its own rows come first.
                    if obj.imp().model.borrow().is_some() || !obj.imp().warm_one(&sample) {
                        glib::ControlFlow::Break
                    } else {
                        glib::ControlFlow::Continue
                    }
                }
            ),
        );
    }

    pub(crate) fn set_model(&self, model: Option<&impl IsA<gio::ListModel>>) {
        self.imp().set_model(model.map(|model| model.clone().upcast()));
    }

    /// The adjustment the history works with: zero-based, the whole model
    /// (see the module documentation). Setting its value moves the view.
    pub(crate) fn adjustment(&self) -> gtk::Adjustment {
        self.imp().facade.clone()
    }

    /// Puts the item at `position` on screen at the next layout.
    pub(crate) fn scroll_to(&self, position: u32, align: Align) {
        self.imp().stop_fling();
        self.imp().pending_scroll.set(Some((position, align)));
        self.queue_allocate();
    }

    /// Puts the view on the end of the model.
    pub(crate) fn scroll_to_end(&self) {
        let imp = self.imp();
        let (n_items, behind) = {
            let window = imp.window.borrow();
            (window.n_items(), window.unrealised_below())
        };
        if n_items == 0 {
            return;
        }
        imp.stop_fling();
        match imp.outer().filter(|_| behind == 0 && !imp.window.borrow().is_empty()) {
            Some(outer) => {
                let max = (outer.upper() - outer.page_size()).max(outer.lower());
                if outer.value() != max {
                    outer.set_value(max);
                } else {
                    imp.window.borrow_mut().remember(max);
                }
            }
            None => self.scroll_to(n_items - 1, Align::Nearest),
        }
    }

    /// Where `row` is: the y of its top in the viewport and its height,
    /// whether or not it is on screen. `None` for a row that is not in the
    /// list (it waits in the pool).
    pub(crate) fn row_bounds(&self, row: &ui::ChatHistoryRow) -> Option<(f64, f64)> {
        let imp = self.imp();
        let item = row.parent()?;
        let index = imp
            .rows
            .borrow()
            .iter()
            .position(|candidate| candidate.upcast_ref::<gtk::Widget>() == &item)?;
        let window = imp.window.borrow();
        let value = imp.outer().map_or_else(|| window.value(), |outer| outer.value());
        Some((
            window.row_top(index) - value.floor(),
            f64::from(window.height(index)),
        ))
    }

    /// The first realised row, in model order, for which `f` holds.
    pub(crate) fn find_row(&self, mut f: impl FnMut(&ui::ChatHistoryRow) -> bool) -> Option<ui::ChatHistoryRow> {
        let rows = self.imp().rows.borrow().clone();
        rows.iter()
            .find(|item| f(item.row()))
            .map(|item| item.row().clone())
    }

    /// Calls `f` for every realised row with the height it was measured at.
    /// Calls `f` with every row that has a part in the viewport, the y of
    /// its top there and its height: what [`Self::row_bounds`] gives, for
    /// all of them in one pass.
    pub(crate) fn for_each_row_in_view(&self, mut f: impl FnMut(&ui::ChatHistoryRow, f64, f64)) {
        let imp = self.imp();
        let in_view: Vec<(HistoryListItem, f64, f64)> = {
            let window = imp.window.borrow();
            let value = imp.outer().map_or_else(|| window.value(), |outer| outer.value());
            let origin = value.floor();
            let page = window.page();
            let mut top = window.lower() - origin;
            imp.rows
                .borrow()
                .iter()
                .enumerate()
                .filter_map(|(index, item)| {
                    let height = f64::from(window.height(index));
                    let y = top;
                    top += height;
                    (y + height > 0.0 && y < page).then(|| (item.clone(), y, height))
                })
                .collect()
        };
        for (item, y, height) in in_view {
            f(item.row(), y, height);
        }
    }

    pub(crate) fn for_each_row_height(&self, mut f: impl FnMut(&ui::ChatHistoryRow, i32)) {
        let imp = self.imp();
        let rows = imp.rows.borrow().clone();
        let heights: Vec<i32> = {
            let window = imp.window.borrow();
            (0..rows.len()).map(|index| window.height(index)).collect()
        };
        for (item, height) in rows.iter().zip(heights) {
            f(item.row(), height);
        }
    }

    /// Takes the counters of the frames since the last call.
    pub(crate) fn take_frame_stats(&self) -> FrameStats {
        self.imp().frame_stats.take()
    }

    /// Calls `log` with the cost of every row that is realised from now on.
    pub(crate) fn set_cost_log(&self, log: impl Fn(&RowCost) + 'static) {
        self.imp().cost_log.replace(Some(CostLog(Box::new(log))));
    }

    /// The state of the window, for `auto-inspect-history`.
    /// Rows marked as only moving, now and so far, for the bench.
    pub(crate) fn row_cache_state(&self) -> String {
        let imp = self.imp();
        let rows = imp.rows.borrow();
        let mapped = rows.iter().filter(|item| item.is_child_visible()).count();
        let kept = rows.iter().filter(|item| item.imp().kept.get()).count();
        let marked = rows.iter().filter(|item| item.imp().marked.borrow().is_some()).count();
        format!(
            "row_cache: on={} rows_mapped={mapped} kept={kept} marked={marked} bakes={:?} marks={} part_marks={}",
            row_cache(),
            imp.bakes.get(),
            imp.marks.get(),
            imp.part_marks.get(),
        )
    }

    pub(crate) fn debug_state(&self) -> String {
        use std::fmt::Write;

        let imp = self.imp();
        let window = imp.window.borrow();
        let rows = imp.rows.borrow();
        let mut out = String::new();
        // What a tap would hit: the middle of every row on screen must be
        // that row, whatever rows are parked out of sight.
        {
            let (width, height) = (self.width() as f32, self.height() as f32);
            let (mut hit, mut missed, mut parked) = (0, 0, 0);
            // A row's place is on the canvas when there is one.
            let shift = if imp.canvas.get().is_some() { imp.canvas_shift.get() } else { 0.0 };
            for item in rows.iter().filter(|item| item.in_band()) {
                if item.imp().parked.get() {
                    parked += 1;
                }
                let (top, row_height) = item.imp().placed.get();
                let middle = top + shift + row_height / 2.0;
                if middle < 0.0 || middle >= height {
                    continue;
                }
                let picked = self.pick(f64::from(width / 2.0), f64::from(middle), gtk::PickFlags::DEFAULT);
                let own = picked.is_some_and(|picked| picked == *item || picked.is_ancestor(item));
                if own {
                    hit += 1;
                } else {
                    missed += 1;
                }
            }
            let _ = writeln!(
                out,
                "taps: rows hit={hit} missed={missed} parked={parked} layouts={} placements={} {:?} canvas_draws={} {:?} row_draws={:?}",
                imp.layouts.get(),
                imp.placements.get(),
                imp.place_reasons.get(),
                imp.canvas_draws.get(),
                imp.canvas_cost.get(),
                imp.item_draws.get()
            );
        }
        let _ = writeln!(
            out,
            "window: items {}..{} of {} ({} rows), content {:.0}..{:.0}, anchor {:?}",
            window.start(),
            window.end(),
            window.n_items(),
            rows.len(),
            window.lower(),
            window.upper(),
            window.anchor(),
        );
        let pool: Vec<String> = imp
            .pool
            .borrow()
            .iter()
            .map(|(kind, spare)| format!("{kind:?} {}", spare.len()))
            .chain(
                imp.resting
                    .borrow()
                    .iter()
                    .map(|(kind, hidden)| format!("{kind:?} {} hidden", hidden.len())),
            )
            .collect();
        let _ = writeln!(
            out,
            "lane: {} budget_us: {} ahead: {:.0} pool: [{}] edge_frames: {}",
            imp.lane.get(),
            budget(),
            (window.page() * ahead_screens()).max(600.0),
            pool.join(", "),
            imp.edge_frames.get(),
        );
        if let Some(outer) = imp.outer() {
            let _ = writeln!(
                out,
                "scrolled: lower={} value={} upper={} page_size={}",
                outer.lower(),
                outer.value(),
                outer.upper(),
                outer.page_size()
            );
            let origin = outer.value().floor();
            let mut on_screen = 0;
            let mut mapped = 0;
            for (index, item) in rows.iter().enumerate() {
                mapped += u32::from(item.is_mapped());
                let y = window.row_top(index) - origin;
                if y + f64::from(window.height(index)) <= 0.0 || y >= outer.page_size() {
                    continue;
                }
                on_screen += 1;
                let _ = writeln!(
                    out,
                    "row {}: position={} y={:.0} height={} mapped={}",
                    item.type_().name(),
                    window.start() + index as u32,
                    window.row_top(index) - origin,
                    window.height(index),
                    item.is_mapped(),
                );
            }
            let _ = writeln!(out, "rows on screen: {on_screen}, mapped: {mapped}");
        }
        out
    }
}
