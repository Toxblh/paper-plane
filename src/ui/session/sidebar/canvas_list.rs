//! The chat list's own list: cells on one canvas that a scroll frame moves
//! as a whole, in a plain `GtkScrolledWindow` (input, kinetic scrolling and
//! the scrollbar stay GTK's). The shape is the chat history's
//! (`content/chat_history/history_list.rs`); what differs is that the whole
//! model is known, so every chat has a place from the start.
//!
//! What a `GtkGridView` did inside frames and this does between them:
//!
//! - A cell (the `child` node of the stylesheet around a [`Row`]) is bound,
//!   measured, placed, drawn for the first time and marked for the image
//!   cache before the view reaches it: the band of cells kept ready reaches
//!   [`LEAD_BASE`] of a page beyond the view on both sides, plus
//!   [`LEAD_SECONDS`] of travel in the direction of the scroll. The work is
//!   done after a frame has been drawn and ends [`FRAME_MARGIN_US`] before
//!   the next is due. A frame that finds the view ahead of the band makes
//!   the missing cells itself; that is counted as `cell.urgent`.
//! - Cells are placed once, in content coordinates, on device pixels. A
//!   frame that only scrolls gives the canvas another transform and looks
//!   at two numbers (the band's ends).
//! - A cell is only ever a child of the canvas: it is never taken out and
//!   put back, and the order of the children is never touched. A chat that
//!   moves in the model keeps its cell, which gets another place (a
//!   transform): no style, no layout and no drawing of the cell.
//! - A chat on screen that changes while the list moves is brought up to
//!   date between frames too (`Row::defers`), and laid out and drawn there.
//!
//! Bounds: at most [`CEILING`] cells exist. Cells that leave the band wait
//! as spares; the [`SPARES_BOUND`] newest keep their chat, so a view that
//! turns round finds them as they were.
//!
//! Counted in `perf.rs` (`cell.*`, `canvas.*`, `list.allocate`);
//! `PAPER_PLANE_SIDEBAR_OFF=canvas` gives the grid view back, `prepare`,
//! `lead`, `keep-bound` switch the parts off. `PAPER_PLANE_SIDEBAR_CHECK=1`
//! compares the list with its model after every change and counts what is
//! wrong as `check.bad`.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::cell::OnceCell;
use std::sync::OnceLock;

use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::Row;
use super::perf;
use super::row_pool;
use crate::model;

/// Cells that exist at most, in the band and as spares. A view of 889 px
/// shows 13 and a fling keeps 48 ready; see the module's notes.
const CEILING: usize = 72;
/// Cells made while nothing else is to do, so that the first scroll finds
/// them: a page and the band around it at rest.
const WARM: usize = 28;
/// Spare cells that keep their chat.
const SPARES_BOUND: usize = 20;
/// How far beyond the view cells are kept ready on both sides, in pages.
const LEAD_BASE: f64 = 0.35;
/// How much of the travel ahead is kept ready, in seconds at the speed of
/// the scroll, and the most that gives, in pages.
const LEAD_SECONDS: f64 = 0.30;
const LEAD_MAX: f64 = 2.0;
/// How much farther than it is made ready at a cell is let go, in pages.
const KEEP_SLACK: f64 = 0.5;
/// How long before the next frame is due the work between frames stops.
const FRAME_MARGIN_US: i64 = 1_500;
/// How long the work goes on in one turn of the main loop when no frame is
/// due.
const SLICE_US: i64 = 2_000;
/// The canvas' own coordinates are content coordinates less a multiple of
/// this, so that they stay small enough for the device pixel grid.
const ORIGIN_STEP: f64 = 4096.0;
/// How long after the view last moved the cells take the pointer again,
/// in ms: see `freeze_hover`.
const HOVER_REST_MS: u64 = 150;
/// The height of a row nobody has measured yet (`DialogCell`'s 70 px).
const FIRST_ESTIMATE: i32 = 70;

/// What a chosen entry is given to.
type Activate = Box<dyn Fn(u32)>;

fn check() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PAPER_PLANE_SIDEBAR_CHECK").is_some_and(|value| value != "0"))
}

thread_local! {
    /// The width cells were last laid out at: what a list that has not
    /// been shown yet measures its cells at.
    static LAST_CELL_WIDTH: Cell<i32> = const { Cell::new(0) };
    /// The height of the view then.
    static LAST_PAGE: Cell<i32> = const { Cell::new(0) };
}

mod cell_imp {
    use super::*;

    /// The list's child for one chat: the `child` node of the stylesheet
    /// (`gridview.navigation-sidebar > child`), as the grid view's cell is,
    /// around the row.
    #[derive(Debug, Default)]
    pub(crate) struct ChatCell {
        pub(super) row: RefCell<Option<Row>>,
        /// Its chat's place in the model, while it has one.
        pub(super) index: Cell<Option<usize>>,
        /// Where it was last placed on the canvas (top, width, height).
        pub(super) placed: Cell<Option<(f32, i32, i32)>>,
        /// Whether it waits to be laid out and drawn again between frames.
        pub(super) dirty: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatCell {
        const NAME: &'static str = "PaplSidebarChatCell";
        type Type = super::ChatCell;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("child");
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_accessible_role(gtk::AccessibleRole::ListItem);
            // What `gtk_widget_activate()` does to a cell: open its chat.
            klass.set_activate_signal_from_name("activate");
        }
    }

    impl ObjectImpl for ChatCell {
        fn signals() -> &'static [glib::subclass::Signal] {
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![glib::subclass::Signal::builder("activate").action().build()])
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();
            obj.set_focusable(true);
            // As the grid view's cell has it: the theme's rules name it.
            obj.add_css_class("activatable");
            let row = row_pool::take();
            row.set_parent(obj);
            self.row.replace(Some(row));

            obj.connect_local("activate", false, |args| {
                let cell = args[0].get::<super::ChatCell>().ok()?;
                if let (Some(index), Some(list)) = (cell.imp().index.get(), cell.list()) {
                    list.activate(index as u32);
                }
                None
            });

            // A click opens the chat, as the grid view's
            // `single-click-activate` did; pressed, the cell is `:active`.
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            click.connect_pressed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| {
                    obj.set_state_flags(gtk::StateFlags::ACTIVE, false);
                    obj.grab_focus();
                }
            ));
            click.connect_released(clone!(
                #[weak]
                obj,
                move |gesture, _, x, y| {
                    obj.unset_state_flags(gtk::StateFlags::ACTIVE);
                    if obj.contains(x, y)
                        && let (Some(index), Some(list)) = (obj.imp().index.get(), obj.list())
                    {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        list.activate(index as u32);
                    }
                }
            ));
            click.connect_cancel(clone!(
                #[weak]
                obj,
                move |_, _| obj.unset_state_flags(gtk::StateFlags::ACTIVE)
            ));
            obj.add_controller(click);
        }

        fn dispose(&self) {
            if let Some(row) = self.row.take() {
                row.unparent();
                row_pool::give(row);
            }
        }
    }

    impl WidgetImpl for ChatCell {}
}

glib::wrapper! {
    pub(crate) struct ChatCell(ObjectSubclass<cell_imp::ChatCell>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ChatCell {
    fn new() -> Self {
        glib::Object::new()
    }

    fn row(&self) -> Row {
        self.imp().row.borrow().clone().expect("a cell has its row until it is disposed")
    }

    /// The list the cell belongs to.
    pub(crate) fn list(&self) -> Option<CanvasList> {
        self.parent()?.parent().and_downcast()
    }
}

mod canvas_imp {
    use super::*;

    /// The parent of the cells, which the list moves as a whole. It has the
    /// grid view's style node name and class, so that the stylesheet's
    /// `chatlist gridview.navigation-sidebar > child` still holds, and the
    /// grid view's padding, which is part of what scrolls here.
    #[derive(Debug, Default)]
    pub(crate) struct Canvas;

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "PaplSidebarCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("gridview");
            klass.set_accessible_role(gtk::AccessibleRole::Presentation);
        }
    }

    impl ObjectImpl for Canvas {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().add_css_class("navigation-sidebar");
        }
    }

    impl WidgetImpl for Canvas {
        fn measure(&self, _orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, _width: i32, _height: i32, _baseline: i32) {
            // A cell asked for it.
            if let Some(list) = self.obj().parent().and_downcast::<super::CanvasList>() {
                list.imp().relayout();
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(list) = self.obj().parent().and_downcast::<super::CanvasList>() {
                list.imp().snapshot_cells(self.obj().upcast_ref(), snapshot);
            }
        }

        fn contains(&self, _x: f64, _y: f64) -> bool {
            // Between the cells is the list.
            false
        }
    }
}

glib::wrapper! {
    pub(crate) struct Canvas(ObjectSubclass<canvas_imp::Canvas>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// One chat of the model.
#[derive(Debug)]
struct Entry {
    item: model::ChatListItem,
    /// Its cell's height as measured; 0 while nobody has.
    height: i32,
    cell: Option<ChatCell>,
}

/// The list's size and the time slot it was looked at in, with its origin
/// on the surface then.
type KnownOrigin = ((i32, i32, i64), f32, f32);

mod imp {
    use super::*;

    #[derive(Default)]
    pub(crate) struct CanvasList {
        pub(super) canvas: OnceCell<Canvas>,
        pub(super) model: RefCell<Option<gtk::SelectionModel>>,
        pub(super) model_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) vadjustment: RefCell<Option<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub(super) hadjustment: RefCell<Option<gtk::Adjustment>>,
        pub(super) activate: RefCell<Option<Activate>>,

        /// The model's items in its order.
        pub(super) entries: RefCell<Vec<Entry>>,
        /// The top of every entry and the end of the last, from the first
        /// one's top; valid unless `tops_dirty`.
        pub(super) tops: RefCell<Vec<i32>>,
        pub(super) tops_dirty: Cell<bool>,
        /// The height of an entry nobody has measured.
        pub(super) estimate: Cell<i32>,
        /// The content coordinate of the first entry's top, less the
        /// padding: the adjustment's lower bound. It moves when something
        /// above the view changes its height, so that the view stays.
        pub(super) offset: Cell<f64>,
        /// The entries whose cells are placed and mapped: a range.
        pub(super) band: Cell<(usize, usize)>,
        /// The cells that belong to an entry.
        pub(super) live: RefCell<Vec<ChatCell>>,
        /// The cells that do not, oldest first.
        pub(super) spares: RefCell<VecDeque<ChatCell>>,
        pub(super) n_cells: Cell<usize>,
        /// Cells on screen whose content changed.
        pub(super) dirty: RefCell<Vec<ChatCell>>,

        /// The cells' width and the view's height, as last allocated.
        pub(super) cell_width: Cell<i32>,
        pub(super) page: Cell<i32>,
        /// The canvas' padding: top, bottom, left and right.
        pub(super) padding: Cell<Option<(i32, i32, i32, i32)>>,
        /// What the canvas' coordinates are less than the content's.
        pub(super) origin: Cell<f64>,
        /// The scale and the list's place on the surface, when logical
        /// pixels are not device pixels.
        pub(super) grid: Cell<Option<(f32, f32)>>,
        pub(super) known_origin: Cell<Option<KnownOrigin>>,
        pub(super) places_dirty: Cell<bool>,
        pub(super) configuring: Cell<bool>,

        /// The scroll's speed in px/s, its direction, and when and where
        /// the view last moved.
        pub(super) speed: Cell<f64>,
        pub(super) direction: Cell<f64>,
        pub(super) moved: Cell<(i64, f64)>,
        pub(super) idle: RefCell<Option<glib::SourceId>>,
        pub(super) in_frame: Cell<bool>,
        /// The timer that gives the cells the pointer back.
        pub(super) hover_timer: RefCell<Option<glib::SourceId>>,
        /// Mapped since the cells were last drawn ahead: a list that was
        /// made ready unseen has its cells drawn once it has a place.
        pub(super) undrawn: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CanvasList {
        const NAME: &'static str = "PaplSidebarCanvasList";
        type Type = super::CanvasList;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("chatcanvas");
            klass.set_accessible_role(gtk::AccessibleRole::List);
        }
    }

    impl ObjectImpl for CanvasList {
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
                "vadjustment" => self.adjustment().to_value(),
                "hscroll-policy" | "vscroll-policy" => gtk::ScrollablePolicy::Minimum.to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();
            obj.set_overflow(gtk::Overflow::Hidden);
            self.estimate.set(FIRST_ESTIMATE);
            self.direction.set(1.0);
            let canvas: Canvas = glib::Object::new();
            // A GTK with build-aux/patches/gtk/0017 moves such a child
            // without drawing the widgets around it again, and does not
            // draw a list again whose layout was only asked for.
            // SAFETY: the data is only ever looked at for being there.
            unsafe {
                canvas.set_data("pp-live-transform", true);
                obj.set_data("pp-quiet-allocate", true);
            }
            canvas.set_parent(obj);
            let _ = self.canvas.set(canvas);

            let keys = gtk::EventControllerKey::new();
            keys.connect_key_pressed(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, key, _, state| obj.imp().key_pressed(key, state)
            ));
            obj.add_controller(keys);
        }

        fn dispose(&self) {
            self.set_model(None);
            if let Some((adjustment, handler)) = self.vadjustment.take() {
                adjustment.disconnect(handler);
            }
            if let Some(idle) = self.idle.take() {
                idle.remove();
            }
            if let Some(timer) = self.hover_timer.take() {
                timer.remove();
            }
            for cell in self.spares.take() {
                cell.unparent();
            }
            if let Some(canvas) = self.canvas.get() {
                canvas.unparent();
            }
        }
    }

    impl WidgetImpl for CanvasList {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::ConstantSize
        }

        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let _ = self.canvas().measure(orientation, -1);
            // What is in the cells does not reach the window's size: the
            // list is as narrow as it is made and scrolls the rest.
            (0, 0, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            self.allocate(width, height);
        }

        fn map(&self) {
            self.parent_map();
            self.undrawn.set(true);
            self.obj().queue_allocate();
            self.schedule();
        }

        fn unmap(&self) {
            if let Some(idle) = self.idle.take() {
                idle.remove();
            }
            self.speed.set(0.0);
            self.parent_unmap();
            // The rest of a list nobody sees is made ready like any other.
            self.schedule();
        }

        fn focus(&self, direction: gtk::DirectionType) -> bool {
            // Tab comes to the list and leaves it; inside, the arrow keys
            // move (see `key_pressed`).
            let obj = self.obj();
            if obj.focus_child().is_some() {
                return false;
            }
            match direction {
                gtk::DirectionType::TabForward | gtk::DirectionType::TabBackward => {
                    let index = self.selected_index().unwrap_or_else(|| self.view_range().0);
                    self.focus_index(index)
                }
                _ => false,
            }
        }
    }

    impl ScrollableImpl for CanvasList {}

    impl CanvasList {
        pub(super) fn canvas(&self) -> &Canvas {
            self.canvas.get().expect("the canvas is made with the list")
        }

        pub(super) fn adjustment(&self) -> Option<gtk::Adjustment> {
            self.vadjustment.borrow().as_ref().map(|(adjustment, _)| adjustment.clone())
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

        /// The view moved: the next frame gives the canvas its place.
        fn scrolled(&self, value: f64) {
            if self.configuring.get() {
                return;
            }
            let now = glib::monotonic_time();
            let (then, was) = self.moved.replace((now, value));
            let elapsed = now - then;
            if elapsed > 0 && elapsed < 100_000 {
                let speed = (value - was).abs() * 1e6 / elapsed as f64;
                // Smoothed: one late frame is not a fling.
                self.speed.set(self.speed.get() * 0.5 + speed * 0.5);
                if value != was {
                    self.direction.set((value - was).signum());
                }
            } else {
                self.speed.set(0.0);
            }
            self.freeze_hover();
            self.obj().queue_allocate();
        }

        /// Takes the pointer off the cells while the view moves.
        ///
        /// A pointer that rests over the list is over another cell every
        /// few frames of a scroll, and each time GTK works out the styles
        /// of the cell it left, the one it came to and, where the styles
        /// were first worked out while a cell was measured, of every cell
        /// after them (3 ms a frame on a laptop with GTK 4.24.2; GTK with
        /// `build-aux/patches/gtk/0005` keeps that to the two cells). What
        /// lies under the pointer is looked at again once the view rests;
        /// a press while it moves stops the scroll, as before.
        /// `PAPER_PLANE_SIDEBAR_OFF=hover-freeze`: as before.
        fn freeze_hover(&self) {
            if perf::off("hover-freeze") || self.hover_timer.borrow().is_some() {
                return;
            }
            self.canvas().set_can_target(false);
            self.arm_hover_timer(HOVER_REST_MS);
        }

        fn arm_hover_timer(&self, ms: u64) {
            let id = glib::timeout_add_local_once(
                std::time::Duration::from_millis(ms),
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move || {
                        let imp = obj.imp();
                        imp.hover_timer.take();
                        let rested = (glib::monotonic_time() - imp.moved.get().0) / 1000;
                        if rested >= HOVER_REST_MS as i64 {
                            imp.canvas().set_can_target(true);
                        } else {
                            imp.arm_hover_timer(HOVER_REST_MS - rested.max(0) as u64 + 1);
                        }
                    }
                ),
            );
            self.hover_timer.replace(Some(id));
        }

        // ---- the model ----

        pub(super) fn set_model(&self, model: Option<gtk::SelectionModel>) {
            if let Some(old) = self.model.take() {
                for handler in self.model_handlers.take() {
                    old.disconnect(handler);
                }
                let n = self.entries.borrow().len() as u32;
                self.items_changed(None, 0, n, 0);
            }
            let Some(model) = model else {
                return;
            };
            let handlers = vec![
                model.connect_items_changed(clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move |model, position, removed, added| {
                        obj.imp().items_changed(Some(model), position, removed, added);
                    }
                )),
                model.connect_selection_changed(clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    move |model, position, n_items| {
                        let imp = obj.imp();
                        let range = position as usize..(position + n_items) as usize;
                        for cell in imp.live.borrow().iter() {
                            if let Some(index) = cell.imp().index.get().filter(|index| range.contains(index)) {
                                super::set_selected(cell, model.is_selected(index as u32));
                            }
                        }
                    }
                )),
            ];
            self.model_handlers.replace(handlers);
            let n = model.n_items();
            self.model.replace(Some(model.clone()));
            self.items_changed(Some(&model), 0, 0, n);
        }

        /// Takes over a change of the model. An item that is both in what
        /// went and in what came (a chat that moved) keeps its cell and its
        /// height.
        fn items_changed(&self, model: Option<&gtk::SelectionModel>, position: u32, removed: u32, added: u32) {
            let _timer = perf::timer(perf::Stat::ModelChange);
            let (position, removed, added) = (position as usize, removed as usize, added as usize);
            let adjustment = self.adjustment();
            let value = adjustment.as_ref().map_or(0.0, |adjustment| adjustment.value());
            let at_top = value <= self.offset.get() + 0.5;
            // What the view is held by: the first entry in it.
            let anchor = {
                self.ensure_tops();
                let entries = self.entries.borrow();
                let (first, last) = self.view_range();
                (first..last)
                    .find(|index| *index < position || *index >= position + removed)
                    .or((first < last).then_some(first))
                    .and_then(|index| entries.get(index).map(|entry| (entry.item.clone(), self.top_of(index))))
            };

            let mut gone: HashMap<model::ChatListItem, Entry> = {
                let mut entries = self.entries.borrow_mut();
                let end = (position + removed).min(entries.len());
                entries
                    .drain(position.min(end)..end)
                    .map(|entry| (entry.item.clone(), entry))
                    .collect()
            };
            let mut new = Vec::with_capacity(added);
            if let Some(model) = model {
                for index in position..position + added {
                    let Some(item) = model.item(index as u32).and_downcast::<model::ChatListItem>() else {
                        continue;
                    };
                    new.push(gone.remove(&item).unwrap_or(Entry { item, height: 0, cell: None }));
                }
            }
            {
                let mut entries = self.entries.borrow_mut();
                let at = position.min(entries.len());
                entries.splice(at..at, new);
            }
            // The cells of the chats that left.
            for (_, entry) in gone.drain() {
                if let Some(cell) = entry.cell {
                    self.release(cell);
                }
            }
            // Every cell's place in the model, and the band: the cells
            // around the view that are still side by side.
            let band = {
                let entries = self.entries.borrow();
                let mut live = self.live.borrow_mut();
                live.clear();
                for (index, entry) in entries.iter().enumerate().skip(position) {
                    if let Some(cell) = entry.cell.as_ref() {
                        cell.imp().index.set(Some(index));
                    }
                }
                live.extend(entries.iter().filter_map(|entry| entry.cell.clone()));
                drop(live);
                self.tops_dirty.set(true);
                self.band_around(&entries, anchor.as_ref().map(|(item, _)| item))
            };
            self.band.set(band);
            self.ensure_tops();
            // The view stays on what it showed, unless it was at the top:
            // there it shows what is new.
            if !at_top
                && let Some((item, top)) = anchor
            {
                let index = self
                    .live
                    .borrow()
                    .iter()
                    .find(|cell| cell.row().item().as_ref() == Some(&item))
                    .and_then(|cell| cell.imp().index.get())
                    .or_else(|| self.entries.borrow().iter().position(|entry| entry.item == item));
                if let Some(index) = index {
                    let moved = self.top_of(index) - top;
                    self.offset.set(self.offset.get() - moved);
                }
            }
            self.let_go_outside_band();
            self.place_all();
            self.configure(at_top);
            self.self_check("items-changed");
            self.obj().queue_allocate();
            self.schedule();
        }

        /// The range of entries with placed cells around `anchor` (or the
        /// old band's start).
        fn band_around(&self, entries: &[Entry], anchor: Option<&model::ChatListItem>) -> (usize, usize) {
            let placed = |entry: &Entry| {
                entry
                    .cell
                    .as_ref()
                    .is_some_and(|cell| cell.is_child_visible() && cell.imp().placed.get().is_some())
            };
            let start = anchor
                .and_then(|item| {
                    entries
                        .iter()
                        .position(|entry| entry.cell.is_some() && entry.item == *item)
                })
                .or_else(|| entries.iter().position(placed));
            let Some(start) = start.filter(|start| placed(&entries[*start])) else {
                return (0, 0);
            };
            let mut first = start;
            while first > 0 && placed(&entries[first - 1]) {
                first -= 1;
            }
            let mut last = start + 1;
            while last < entries.len() && placed(&entries[last]) {
                last += 1;
            }
            (first, last)
        }

        /// Takes the cells off the entries that are not in the band.
        fn let_go_outside_band(&self) {
            let (first, last) = self.band.get();
            let out: Vec<ChatCell> = {
                let mut entries = self.entries.borrow_mut();
                entries
                    .iter_mut()
                    .enumerate()
                    .filter(|(index, entry)| {
                        (*index < first || *index >= last)
                            && entry.cell.as_ref().is_some_and(|cell| cell.is_child_visible())
                    })
                    .filter_map(|(_, entry)| entry.cell.take())
                    .collect()
            };
            for cell in out {
                self.live.borrow_mut().retain(|other| *other != cell);
                self.release(cell);
            }
        }

        // ---- geometry ----

        fn height_of(&self, entry: &Entry) -> i32 {
            if entry.height > 0 { entry.height } else { self.estimate.get() }
        }

        pub(super) fn ensure_tops(&self) {
            if !self.tops_dirty.replace(false) {
                return;
            }
            let entries = self.entries.borrow();
            let mut tops = self.tops.borrow_mut();
            tops.clear();
            tops.reserve(entries.len() + 1);
            let mut top = 0;
            tops.push(0);
            for entry in entries.iter() {
                top += self.height_of(entry);
                tops.push(top);
            }
            self.places_dirty.set(true);
        }

        /// The padding of the canvas: top, bottom, left, right.
        fn padding(&self) -> (i32, i32, i32, i32) {
            if let Some(padding) = self.padding.get() {
                return padding;
            }
            #[allow(deprecated)]
            let border = self.canvas().style_context().padding();
            let padding = (
                i32::from(border.top()),
                i32::from(border.bottom()),
                i32::from(border.left()),
                i32::from(border.right()),
            );
            self.padding.set(Some(padding));
            padding
        }

        /// The content coordinate of an entry's top.
        pub(super) fn top_of(&self, index: usize) -> f64 {
            let tops = self.tops.borrow();
            let top = tops.get(index).or(tops.last()).copied().unwrap_or(0);
            self.offset.get() + f64::from(self.padding().0) + f64::from(top)
        }

        /// The entries that lie in `from..to` of the content.
        fn range_of(&self, from: f64, to: f64) -> (usize, usize) {
            let tops = self.tops.borrow();
            let n = tops.len().saturating_sub(1);
            if n == 0 {
                return (0, 0);
            }
            let base = self.offset.get() + f64::from(self.padding().0);
            let (from, to) = (from - base, to - base);
            // The first entry that ends after `from`, the first that
            // begins at or after `to`.
            let first = tops[1..].partition_point(|end| f64::from(*end) <= from);
            let last = tops[..n].partition_point(|top| f64::from(*top) < to);
            (first.min(n), last.max(first).min(n))
        }

        pub(super) fn value(&self) -> f64 {
            self.adjustment().map_or(self.offset.get(), |adjustment| adjustment.value())
        }

        /// The entries in the view.
        pub(super) fn view_range(&self) -> (usize, usize) {
            let value = self.value();
            self.range_of(value, value + f64::from(self.page.get().max(1)))
        }

        /// The entries to keep ready: the view and what lies ahead of it.
        fn want_range(&self, slack: f64) -> (usize, usize) {
            let page = f64::from(self.page.get().max(1));
            let value = self.value();
            let base = page * (LEAD_BASE + slack);
            let lead = if perf::off("lead") {
                0.0
            } else {
                (self.speed.get() * LEAD_SECONDS).min(page * LEAD_MAX)
            };
            let (before, after) = if self.direction.get() < 0.0 { (base + lead, base) } else { (base, base + lead) };
            self.range_of(value - before, value + page + after)
        }

        /// Tells the adjustment what there is to scroll.
        fn configure(&self, to_top: bool) {
            let Some(adjustment) = self.adjustment() else {
                return;
            };
            self.ensure_tops();
            let page = f64::from(self.page.get());
            let (top, bottom, ..) = self.padding();
            let total = f64::from(self.tops.borrow().last().copied().unwrap_or(0));
            let lower = self.offset.get();
            let upper = (lower + f64::from(top) + total + f64::from(bottom)).max(lower + page);
            let value = if to_top { lower } else { adjustment.value().clamp(lower, (upper - page).max(lower)) };
            if adjustment.lower() == lower
                && adjustment.upper() == upper
                && adjustment.page_size() == page
                && adjustment.value() == value
            {
                return;
            }
            self.configuring.set(true);
            adjustment.configure(value, lower, upper, page * 0.1, page * 0.9, page);
            self.configuring.set(false);
        }

        // ---- cells ----

        /// A cell for `item`: the spare one that last showed it, one that
        /// shows nothing, a new one, or the oldest spare.
        fn take_cell(&self, item: &model::ChatListItem) -> ChatCell {
            let found = {
                let mut spares = self.spares.borrow_mut();
                let same = spares.iter().position(|cell| cell.row().item().as_ref() == Some(item));
                if let Some(index) = same {
                    perf::count(perf::Stat::CellSame);
                    spares.remove(index)
                } else if let Some(index) = spares.iter().position(|cell| cell.row().item().is_none()) {
                    perf::count(perf::Stat::CellBlank);
                    spares.remove(index)
                } else if self.n_cells.get() < CEILING {
                    None
                } else {
                    perf::count(perf::Stat::CellRebound);
                    spares.pop_front()
                }
            };
            found.unwrap_or_else(|| {
                let over = self.n_cells.get() >= CEILING;
                let _timer = perf::timer(if over { perf::Stat::CellOver } else { perf::Stat::CellBuilt });
                self.new_cell()
            })
        }

        fn new_cell(&self) -> ChatCell {
            let cell = ChatCell::new();
            cell.set_child_visible(false);
            cell.set_parent(self.canvas());
            self.n_cells.set(self.n_cells.get() + 1);
            cell
        }

        /// Takes a cell that no entry has any more off the list: it waits
        /// as a spare.
        fn release(&self, cell: ChatCell) {
            perf::count(perf::Stat::CellRelease);
            let imp = cell.imp();
            imp.index.set(None);
            imp.placed.set(None);
            imp.dirty.set(false);
            if cell.is_child_visible() {
                cell.set_child_visible(false);
                self.canvas().queue_draw();
            }
            cell.unset_state_flags(gtk::StateFlags::SELECTED | gtk::StateFlags::ACTIVE);
            if self.n_cells.get() > CEILING {
                self.n_cells.set(self.n_cells.get() - 1);
                cell.unparent();
                return;
            }
            if perf::off("keep-bound") {
                cell.row().set_item(None);
            }
            self.spares.borrow_mut().push_back(cell);
        }

        /// Makes the entry's cell ready: bound, measured, placed and
        /// mapped; between frames also drawn.
        fn prepare(&self, index: usize) {
            let in_frame = self.in_frame.get();
            let _timer = perf::timer(if in_frame { perf::Stat::CellUrgent } else { perf::Stat::CellPrepare });
            let Some((item, cell)) = self
                .entries
                .borrow()
                .get(index)
                .map(|entry| (entry.item.clone(), entry.cell.clone()))
            else {
                return;
            };
            let cell = cell.unwrap_or_else(|| {
                let cell = self.take_cell(&item);
                if let Some(entry) = self.entries.borrow_mut().get_mut(index) {
                    entry.cell = Some(cell.clone());
                }
                self.live.borrow_mut().push(cell.clone());
                cell
            });
            cell.imp().index.set(Some(index));
            self.bind(&cell, &item, index);
            let width = self.cell_width.get();
            if width <= 0 {
                return;
            }
            self.measure_cell(&cell, index, width);
            self.ensure_tops();
            if !cell.is_child_visible() {
                cell.set_child_visible(true);
            }
            self.place(&cell, index, true);
            self.canvas().queue_draw();
            if !in_frame {
                self.draw_ahead(&cell);
            }
        }

        fn bind(&self, cell: &ChatCell, item: &model::ChatListItem, index: usize) {
            let row = cell.row();
            row.set_item(Some(item));
            row.bring_up_to_date();
            let selected = self.model.borrow().as_ref().is_some_and(|model| model.is_selected(index as u32));
            super::set_selected(cell, selected);
        }

        /// Measures the cell and takes its height over. Returns whether
        /// the height is another than the entry had.
        fn measure_cell(&self, cell: &ChatCell, index: usize, width: i32) -> bool {
            let (height, ..) = cell.measure(gtk::Orientation::Vertical, width);
            let height = height.max(1);
            let (first, _) = self.view_range();
            let mut entries = self.entries.borrow_mut();
            let Some(entry) = entries.get_mut(index) else {
                return false;
            };
            let before = self.height_of(entry);
            entry.height = height;
            drop(entries);
            if before == height {
                return false;
            }
            self.tops_dirty.set(true);
            if index < first {
                // Above the view: the view stays on what it shows.
                self.offset.set(self.offset.get() - f64::from(height - before));
            }
            true
        }

        /// Gives the cell its place on the canvas.
        fn place(&self, cell: &ChatCell, index: usize, always: bool) {
            let (height, top) = {
                let tops = self.tops.borrow();
                let (Some(top), Some(end)) = (tops.get(index), tops.get(index + 1)) else {
                    return;
                };
                (*end - *top, self.offset.get() + f64::from(*top) - self.origin.get())
            };
            let width = self.cell_width.get();
            // On a device pixel when the canvas is on one.
            let y = match self.grid.get() {
                Some((scale, _)) => ((top * f64::from(scale)).round() / f64::from(scale)) as f32,
                None => top as f32,
            };
            let imp = cell.imp();
            let place = Some((y, width, height));
            let before = imp.placed.replace(place);
            if before == place && !always {
                return;
            }
            if before.is_some() && before != place {
                perf::count(perf::Stat::CellMove);
            }
            let transform = gsk::Transform::new().translate(&graphene::Point::new(0.0, y));
            // A cell that asked for a resize since its height was taken has
            // no size GTK knows of: measured here (an answer from memory
            // otherwise), and the layout that follows takes a new height.
            let (minimum, ..) = cell.measure(gtk::Orientation::Vertical, width);
            cell.allocate(width, height.max(minimum), -1, Some(transform));
        }

        /// Gives every cell of the band the place it has now.
        fn place_all(&self) {
            self.ensure_tops();
            self.places_dirty.set(false);
            if self.cell_width.get() <= 0 {
                return;
            }
            let cells: Vec<(usize, ChatCell)> = {
                let (first, last) = self.band.get();
                let entries = self.entries.borrow();
                (first..last.min(entries.len()))
                    .filter_map(|index| entries[index].cell.clone().map(|cell| (index, cell)))
                    .collect()
            };
            let mut moved = false;
            for (index, cell) in cells {
                let before = cell.imp().placed.get();
                self.place(&cell, index, false);
                moved |= before != cell.imp().placed.get();
            }
            if moved {
                self.canvas().queue_draw();
            }
        }

        /// Draws a cell out of any frame: its nodes are there when the
        /// canvas next asks, and the row marks them for an image.
        fn draw_ahead(&self, cell: &ChatCell) {
            let canvas = self.canvas();
            if !canvas.is_mapped() || !cell.is_mapped() || perf::off("draw-ahead") {
                return;
            }
            crate::utils::render_node::forget_pending_bakes();
            let scratch = gtk::Snapshot::new();
            canvas.snapshot_child(cell, &scratch);
            // The image of the cell, and the glyphs in it, are made now
            // and not in the frame that first shows the cell (GTK patch
            // 0019; glyphs new to the atlas cost that frame 12 to 60 ms
            // on the phone).
            if !perf::off("bake-ahead") {
                crate::utils::render_node::bake_pending(canvas);
            }
        }

        /// A cell asked for a layout inside a frame: the cells of the band
        /// are measured (GTK has the answer for those that did not ask)
        /// and given their places.
        pub(super) fn relayout(&self) {
            let _timer = perf::timer(perf::Stat::CanvasRelayout);
            let width = self.cell_width.get();
            if width <= 0 {
                return;
            }
            let cells: Vec<(usize, ChatCell)> = {
                let (first, last) = self.band.get();
                let entries = self.entries.borrow();
                (first..last.min(entries.len()))
                    .filter_map(|index| entries[index].cell.clone().map(|cell| (index, cell)))
                    .collect()
            };
            let mut changed = false;
            for (index, cell) in &cells {
                changed |= self.measure_cell(cell, *index, width);
            }
            self.ensure_tops();
            for (index, cell) in &cells {
                self.place(cell, *index, true);
            }
            self.places_dirty.set(false);
            if changed {
                self.update_estimate();
                self.configure(false);
                // The view may reach farther now.
                self.obj().queue_allocate();
            }
        }

        /// The canvas' picture: every mapped cell. The renderer leaves out
        /// the ones outside the view; the picture stays the same while the
        /// view moves over them.
        pub(super) fn snapshot_cells(&self, canvas: &gtk::Widget, snapshot: &gtk::Snapshot) {
            let _timer = perf::timer(perf::Stat::CanvasSnapshot);
            for cell in self.live.borrow().iter() {
                if cell.is_child_visible() {
                    canvas.snapshot_child(cell, snapshot);
                }
            }
        }

        /// The height of a row nobody has measured is the one most of the
        /// measured have.
        fn update_estimate(&self) {
            let mut heights: Vec<i32> = self
                .entries
                .borrow()
                .iter()
                .filter(|entry| entry.cell.is_some() && entry.height > 0)
                .map(|entry| entry.height)
                .collect();
            if heights.is_empty() {
                return;
            }
            heights.sort_unstable();
            let mut best = (0, heights[0]);
            let mut run = (0, heights[0]);
            for height in heights {
                run = if height == run.1 { (run.0 + 1, height) } else { (1, height) };
                if run.0 > best.0 {
                    best = run;
                }
            }
            if self.estimate.replace(best.1) != best.1 {
                self.tops_dirty.set(true);
            }
        }

        // ---- a frame ----

        fn allocate(&self, width: i32, height: i32) {
            let _timer = perf::timer(perf::Stat::ListAllocate);
            perf::note_activity();
            let obj = self.obj();
            if let Some(clock) = obj.frame_clock() {
                let frame_time = clock.frame_time();
                let (interval, _) = clock.refresh_info(frame_time);
                perf::set_frame_due(frame_time + if interval > 0 { interval } else { 16_667 });
            }
            // A padding that changed has asked for this layout.
            self.padding.set(None);
            let (_, _, left, right) = self.padding();
            let cell_width = (width - left - right).max(1);
            self.page.set(height);
            LAST_PAGE.set(height);
            if self.cell_width.replace(cell_width) != cell_width {
                // Another width: every height is to be found again.
                LAST_CELL_WIDTH.set(cell_width);
                for entry in self.entries.borrow_mut().iter_mut() {
                    if entry.cell.is_none() {
                        entry.height = 0;
                    }
                }
                self.tops_dirty.set(true);
                self.canvas().queue_allocate();
            }
            self.update_grid(width, height);

            self.in_frame.set(true);
            // A cell that is measured for the first time may have another
            // height than was guessed, and the view then holds other
            // entries: looked at again, a few times at most.
            for _ in 0..4 {
                self.configure(false);
                let (first, last) = self.view_range();
                self.cover(first, last);
                if !self.tops_dirty.get() {
                    break;
                }
                self.update_estimate();
            }
            self.in_frame.set(false);
            self.configure(false);

            let value = self.value();
            // The canvas' coordinates stay near the view.
            let origin = (value / ORIGIN_STEP).round() * ORIGIN_STEP;
            if (value - self.origin.get()).abs() > 2.0 * ORIGIN_STEP && self.origin.replace(origin) != origin {
                self.places_dirty.set(true);
            }
            if self.places_dirty.get() {
                self.place_all();
            }
            // The canvas' origin on a device pixel.
            let shift = match self.grid.get() {
                Some((scale, top)) => {
                    let scale = f64::from(scale);
                    let top = f64::from(top);
                    (((top + self.origin.get() - value) * scale).round() / scale - top) as f32
                }
                None => (self.origin.get() - value.floor()) as f32,
            };
            let transform = gsk::Transform::new().translate(&graphene::Point::new(0.0, shift));
            let _ = self.canvas().measure(gtk::Orientation::Horizontal, -1);
            self.canvas().allocate(width, height, -1, Some(transform));
            if let Some(hadjustment) = self.hadjustment.borrow().as_ref() {
                let width = f64::from(width);
                hadjustment.configure(0.0, 0.0, width, 0.0, width, width);
            }
            self.self_check("allocate");
            if self.undrawn.get() && obj.is_mapped() {
                // Drawn by this frame when the list is on screen, and after
                // it when it rests beside the one that is (`folder_pager.rs`).
                self.undrawn.set(false);
                let live = self.live.borrow().clone();
                for cell in &live {
                    self.cell_changed(cell);
                }
            }
            self.schedule();
        }

        /// The device pixel grid, when logical pixels are not on it: the
        /// scale, and where the list's top is on the surface.
        fn update_grid(&self, width: i32, height: i32) {
            let obj = self.obj();
            let grid = obj.native().and_then(|native| {
                let scale = native.surface()?.scale();
                if scale.fract() == 0.0 {
                    return None;
                }
                // The walk up the tree is 0.4 ms on a OnePlus 6T, and the
                // answer only changes with the layout around the list.
                let key = (width, height, glib::monotonic_time() / 250_000);
                let top = match self.known_origin.get() {
                    Some((known, _, top)) if known == key => top,
                    _ => {
                        let origin = obj.compute_point(&native, &graphene::Point::zero())?;
                        let (left, top) = native.surface_transform();
                        let top = top as f32 + origin.y();
                        self.known_origin.set(Some((key, left as f32 + origin.x(), top)));
                        top
                    }
                };
                Some((scale as f32, top + self.padding().0 as f32))
            });
            if self.grid.replace(grid) != grid {
                self.places_dirty.set(true);
            }
        }

        /// Makes sure the entries `first..last` are in the band.
        fn cover(&self, first: usize, last: usize) {
            if first >= last {
                return;
            }
            let (mut from, mut to) = self.band.get();
            if from >= to || first > to || last < from {
                // The view jumped: none of its cells are among the ready.
                self.band.set((first, first));
                self.let_go_outside_band();
                (from, to) = (first, first);
            }
            while from > first {
                from -= 1;
                self.band.set((from, to));
                self.prepare(from);
            }
            while to < last {
                self.prepare(to);
                to += 1;
                self.band.set((from, to));
            }
        }

        // ---- between frames ----

        fn has_work(&self) -> bool {
            if self.cell_width.get() <= 0 && LAST_CELL_WIDTH.get() <= 0 {
                return false;
            }
            !self.dirty.borrow().is_empty()
                || self.next_step().is_some()
                || self.n_cells.get() < self.warm_target()
                || self.spare_to_unbind().is_some()
        }

        /// The oldest spare cell that still has its chat, when more than
        /// [`SPARES_BOUND`] have.
        fn spare_to_unbind(&self) -> Option<ChatCell> {
            let spares = self.spares.borrow();
            let mut bound = spares.iter().filter(|cell| cell.row().item().is_some());
            let oldest = bound.next()?.clone();
            (bound.count() >= SPARES_BOUND).then_some(oldest)
        }

        fn warm_target(&self) -> usize {
            WARM.min(self.entries.borrow().len())
        }

        /// The next entry to add to the band or to take off it.
        fn next_step(&self) -> Option<Step> {
            self.ensure_tops();
            let n = self.entries.borrow().len();
            let (from, to) = self.band.get();
            let (first, last) = self.want_range(0.0);
            let (first, last) = if perf::off("prepare") { self.view_range() } else { (first, last) };
            if first >= last {
                return (from < to).then_some(Step::Trim(true));
            }
            if from >= to {
                let (view_first, _) = self.view_range();
                return (view_first < n).then_some(Step::Seed(view_first));
            }
            // The side the view moves to first.
            let forward = self.direction.get() >= 0.0;
            let grow_after = (to < last.min(n)).then_some(Step::Grow(true));
            let grow_before = (from > first).then_some(Step::Grow(false));
            let (keep_first, keep_last) = self.want_range(KEEP_SLACK);
            let trim = if to > keep_last.max(from + 1) {
                Some(Step::Trim(true))
            } else if from < keep_first.min(to.saturating_sub(1)) {
                Some(Step::Trim(false))
            } else {
                None
            };
            if forward { grow_after.or(grow_before) } else { grow_before.or(grow_after) }.or(trim)
        }

        /// One piece of the work that is left. Returns whether there was
        /// any.
        fn work_step(&self) -> bool {
            // A chat on screen that changed.
            let dirty = self.dirty.borrow_mut().pop();
            if let Some(cell) = dirty {
                self.refresh(&cell);
                return true;
            }
            if self.cell_width.get() <= 0 {
                // Never shown: measured at the size of the list that was.
                self.cell_width.set(LAST_CELL_WIDTH.get());
                self.page.set(LAST_PAGE.get());
            }
            match self.next_step() {
                Some(Step::Seed(index)) => {
                    self.band.set((index, index + 1));
                    self.prepare(index);
                    self.after_prepare();
                    return true;
                }
                Some(Step::Grow(after)) => {
                    let (from, to) = self.band.get();
                    if after {
                        self.band.set((from, to + 1));
                        self.prepare(to);
                    } else {
                        self.band.set((from - 1, to));
                        self.prepare(from - 1);
                    }
                    self.after_prepare();
                    return true;
                }
                Some(Step::Trim(after)) => {
                    let (from, to) = self.band.get();
                    let index = if after { to - 1 } else { from };
                    self.band.set(if after { (from, to - 1) } else { (from + 1, to) });
                    let cell = self.entries.borrow_mut().get_mut(index).and_then(|entry| entry.cell.take());
                    if let Some(cell) = cell {
                        self.live.borrow_mut().retain(|other| *other != cell);
                        self.release(cell);
                    }
                    return true;
                }
                None => {}
            }
            if self.n_cells.get() < self.warm_target() {
                let _timer = perf::timer(perf::Stat::CellWarm);
                let cell = self.new_cell();
                // Its styles, where nobody waits for them.
                let width = self.cell_width.get();
                if width > 0 {
                    let _ = cell.measure(gtk::Orientation::Vertical, width);
                }
                self.spares.borrow_mut().push_front(cell);
                return true;
            }
            // The oldest spares give their chats up: a cell nobody sees
            // does no work.
            if let Some(cell) = self.spare_to_unbind() {
                cell.row().set_item(None);
                let mut spares = self.spares.borrow_mut();
                // Behind the ones that keep their chat, before the other
                // empty ones: it is taken after them.
                if let Some(index) = spares.iter().position(|other| *other == cell) {
                    spares.remove(index);
                }
                let at = spares.iter().position(|other| other.row().item().is_some()).unwrap_or(spares.len());
                spares.insert(at, cell);
                return true;
            }
            false
        }

        /// A cell was measured between frames: the places follow.
        fn after_prepare(&self) {
            if self.tops_dirty.get() {
                self.update_estimate();
                self.place_all();
                self.configure(false);
            }
        }

        /// Lays out and draws a cell whose chat changed, out of any frame.
        fn refresh(&self, cell: &ChatCell) {
            let imp = cell.imp();
            imp.dirty.set(false);
            let Some(index) = imp.index.get() else {
                return;
            };
            let width = self.cell_width.get();
            if width <= 0 || imp.placed.get().is_none() {
                return;
            }
            let _timer = perf::timer(perf::Stat::CellRefresh);
            if self.measure_cell(cell, index, width) {
                self.update_estimate();
                self.place_all();
                self.configure(false);
                self.obj().queue_allocate();
            }
            self.ensure_tops();
            self.place(cell, index, true);
            self.draw_ahead(cell);
        }

        /// Has the work done once the main loop has nothing else to do,
        /// which is after a frame has been drawn.
        pub(super) fn schedule(&self) {
            if self.idle.borrow().is_some() || !self.has_work() {
                return;
            }
            let id = glib::idle_add_local_full(
                glib::Priority::DEFAULT_IDLE,
                clone!(
                    #[weak(rename_to = obj)]
                    self.obj(),
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        let imp = obj.imp();
                        let now = glib::monotonic_time();
                        // Done before the next frame is due; one piece
                        // whatever the time, or a slow frame would leave
                        // the list without cells for good.
                        let deadline = match perf::frame_due() {
                            Some(due) => due - FRAME_MARGIN_US,
                            None => now + SLICE_US,
                        };
                        loop {
                            if !imp.work_step() {
                                imp.idle.take();
                                imp.self_check("idle");
                                return glib::ControlFlow::Break;
                            }
                            if glib::monotonic_time() >= deadline {
                                break;
                            }
                        }
                        imp.self_check("idle");
                        match perf::frame_due() {
                            // The frame goes first; then this again.
                            Some(due) => {
                                let wait = (due - glib::monotonic_time()).max(0) as u64 / 1000 + 1;
                                let id = glib::timeout_add_local_once(
                                    std::time::Duration::from_millis(wait),
                                    clone!(
                                        #[weak]
                                        obj,
                                        move || {
                                            obj.imp().idle.take();
                                            obj.imp().schedule();
                                        }
                                    ),
                                );
                                imp.idle.replace(Some(id));
                                glib::ControlFlow::Break
                            }
                            None => glib::ControlFlow::Continue,
                        }
                    }
                ),
            );
            self.idle.replace(Some(id));
        }

        /// A row says that what it shows has changed.
        pub(super) fn cell_changed(&self, cell: &ChatCell) {
            if cell.imp().index.get().is_none() || cell.imp().dirty.replace(true) {
                return;
            }
            self.dirty.borrow_mut().push(cell.clone());
            self.schedule();
        }

        // ---- keys and focus ----

        pub(super) fn selected_index(&self) -> Option<usize> {
            let model = self.model.borrow().clone()?;
            let selection = model.selection();
            (!selection.is_empty()).then(|| selection.minimum() as usize)
        }

        pub(super) fn focused_index(&self) -> Option<usize> {
            self.canvas().focus_child().and_downcast::<ChatCell>()?.imp().index.get()
        }

        /// Puts the keyboard focus on an entry, which is brought into view.
        pub(super) fn focus_index(&self, index: usize) -> bool {
            let n = self.entries.borrow().len();
            if index >= n || self.cell_width.get() <= 0 {
                return false;
            }
            self.scroll_to(index);
            self.ensure_tops();
            self.cover(index, index + 1);
            self.after_prepare();
            let cell = self.entries.borrow().get(index).and_then(|entry| entry.cell.clone());
            cell.is_some_and(|cell| cell.grab_focus())
        }

        /// Scrolls as little as shows the entry whole.
        pub(super) fn scroll_to(&self, index: usize) {
            let Some(adjustment) = self.adjustment() else {
                return;
            };
            self.ensure_tops();
            let top = self.top_of(index);
            let bottom = self.top_of(index + 1);
            let page = f64::from(self.page.get());
            let value = adjustment.value();
            if top < value {
                adjustment.set_value(if index == 0 { self.offset.get() } else { top });
            } else if bottom > value + page {
                adjustment.set_value(bottom - page);
            }
        }

        pub(super) fn key_pressed(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
            if state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let Some(index) = self.focused_index() else {
                return glib::Propagation::Proceed;
            };
            let n = self.entries.borrow().len();
            if n == 0 {
                return glib::Propagation::Proceed;
            }
            let page = {
                let (first, last) = self.view_range();
                (last - first).saturating_sub(1).max(1)
            };
            let target = match key {
                gdk::Key::Up | gdk::Key::KP_Up => index.checked_sub(1),
                gdk::Key::Down | gdk::Key::KP_Down => (index + 1 < n).then_some(index + 1),
                gdk::Key::Home | gdk::Key::KP_Home => Some(0),
                gdk::Key::End | gdk::Key::KP_End => Some(n - 1),
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => Some(index.saturating_sub(page)),
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => Some((index + page).min(n - 1)),
                gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter | gdk::Key::space | gdk::Key::KP_Space => {
                    self.obj().activate(index as u32);
                    return glib::Propagation::Stop;
                }
                _ => return glib::Propagation::Proceed,
            };
            match target {
                Some(target) if target != index => {
                    self.focus_index(target);
                    glib::Propagation::Stop
                }
                // At the end: the key is not for the widgets around.
                _ => glib::Propagation::Stop,
            }
        }

        // ---- checks ----

        /// Compares the list with its model and the cells with the
        /// entries (`PAPER_PLANE_SIDEBAR_CHECK=1`).
        fn self_check(&self, after: &str) {
            if !check() {
                return;
            }
            let mut wrong: Vec<String> = Vec::new();
            let entries = self.entries.borrow();
            if let Some(model) = self.model.borrow().as_ref() {
                if model.n_items() as usize != entries.len() {
                    wrong.push(format!("{} entries for {} items", entries.len(), model.n_items()));
                } else {
                    for (index, entry) in entries.iter().enumerate() {
                        if model.item(index as u32).and_downcast::<model::ChatListItem>().as_ref() != Some(&entry.item) {
                            wrong.push(format!("entry {index} is not the model's item"));
                            break;
                        }
                    }
                }
            }
            let (first, last) = self.band.get();
            let mut cells = 0;
            for (index, entry) in entries.iter().enumerate() {
                let Some(cell) = entry.cell.as_ref() else {
                    if index >= first && index < last {
                        wrong.push(format!("entry {index} of the band {first}..{last} has no cell"));
                    }
                    continue;
                };
                cells += 1;
                if cell.imp().index.get() != Some(index) {
                    wrong.push(format!("the cell of entry {index} says {:?}", cell.imp().index.get()));
                }
                if cell.row().item().as_ref() != Some(&entry.item) {
                    wrong.push(format!("the cell of entry {index} shows another chat"));
                }
                if (index < first || index >= last) && cell.is_child_visible() {
                    wrong.push(format!("the cell of entry {index} is mapped outside the band {first}..{last}"));
                }
            }
            if cells != self.live.borrow().len() {
                wrong.push(format!("{cells} entries have cells, {} cells are live", self.live.borrow().len()));
            }
            let total = self.live.borrow().len() + self.spares.borrow().len();
            if total != self.n_cells.get() {
                wrong.push(format!("{total} cells are known of {}", self.n_cells.get()));
            }
            if !self.tops_dirty.get() && self.tops.borrow().len() != entries.len() + 1 {
                wrong.push("the tops are not the entries'".to_owned());
            }
            if !wrong.is_empty() {
                perf::count(perf::Stat::CheckBad);
                log::error!("chat list out of step after {after}: {}", wrong.join("; "));
            }
        }
    }
}

/// What the time between frames is used for next.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The first cell of an empty band.
    Seed(usize),
    /// One more cell after (`true`) or before the band.
    Grow(bool),
    /// The last (`true`) or first cell of the band goes.
    Trim(bool),
}

fn set_selected(cell: &ChatCell, selected: bool) {
    if selected {
        cell.set_state_flags(gtk::StateFlags::SELECTED, false);
    } else {
        cell.unset_state_flags(gtk::StateFlags::SELECTED);
    }
}

glib::wrapper! {
    pub(crate) struct CanvasList(ObjectSubclass<imp::CanvasList>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl Default for CanvasList {
    fn default() -> Self {
        Self::new()
    }
}

impl CanvasList {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    pub(crate) fn set_model(&self, model: Option<&impl IsA<gtk::SelectionModel>>) {
        self.imp().set_model(model.map(|model| model.clone().upcast()));
    }

    /// `f` is called with the position of a chat that was clicked or
    /// chosen with the keyboard.
    pub(crate) fn connect_activate(&self, f: impl Fn(u32) + 'static) {
        self.imp().activate.replace(Some(Box::new(f)));
    }

    fn activate(&self, position: u32) {
        // Not borrowed while it runs: it may come back here.
        let f = self.imp().activate.take();
        if let Some(f) = f {
            f(position);
            self.imp().activate.replace(Some(f));
        }
    }

    /// A row of this list says that what it shows has changed: it is laid
    /// out and drawn again before the next frame needs it.
    pub(crate) fn cell_changed(&self, cell: &ChatCell) {
        self.imp().cell_changed(cell);
    }

    /// Draws every cell of the band again between frames: what the frames
    /// do for a list on screen, and nothing does for one that is mapped
    /// out of sight.
    pub(crate) fn draw_ahead(&self) {
        let imp = self.imp();
        if !self.is_mapped() {
            return;
        }
        let live = imp.live.borrow().clone();
        for cell in &live {
            imp.cell_changed(cell);
        }
    }

    /// The cells that exist, the ones in the band and the spares, what has
    /// the focus and what is selected, and the cells in the view with
    /// their places and chats: for the Devel action `sidebar.dev-list`.
    pub(crate) fn debug_state(&self) -> String {
        let imp = self.imp();
        imp.ensure_tops();
        let (first, last) = imp.band.get();
        let value = imp.value();
        let mut out = format!(
            "cells {} live {} spares {} band {first}..{last} view {:?} entries {} estimate {} offset {} value {value} focus {:?} selected {:?} takes_pointer {}\n",
            imp.n_cells.get(),
            imp.live.borrow().len(),
            imp.spares.borrow().len(),
            imp.view_range(),
            imp.entries.borrow().len(),
            imp.estimate.get(),
            imp.offset.get(),
            imp.focused_index(),
            imp.selected_index(),
            imp.canvas().can_target(),
        );
        let (view_first, view_last) = imp.view_range();
        let entries = imp.entries.borrow();
        for index in view_first..view_last.min(entries.len()) {
            let entry = &entries[index];
            let title = entry.item.chat().map(|chat| chat.title()).unwrap_or_default();
            let cell = entry.cell.as_ref();
            out.push_str(&format!(
                "row {index} top {} height {} cell {} mapped {} flags {:?} title {title}\n",
                imp.top_of(index) - value,
                entry.height,
                cell.is_some(),
                cell.is_some_and(|cell| cell.is_mapped()),
                cell.map(|cell| cell.state_flags() & (gtk::StateFlags::SELECTED | gtk::StateFlags::FOCUSED | gtk::StateFlags::FOCUS_VISIBLE)),
            ));
        }
        out
    }

    /// Does what a click, a key or a right click would, by name: for the
    /// Devel action `sidebar.dev-list` (`activate:N`, `focus:N`,
    /// `key:Down`, `menu:N`, `scroll:PIXELS`). Returns whether it was done.
    pub(crate) fn dev_command(&self, command: &str) -> bool {
        let imp = self.imp();
        let (name, argument) = command.split_once(':').unwrap_or((command, ""));
        let cell_at = |index: usize| {
            imp.focus_index(index);
            imp.entries.borrow().get(index).and_then(|entry| entry.cell.clone())
        };
        match name {
            "activate" => argument
                .parse()
                .ok()
                .and_then(cell_at)
                .is_some_and(|cell| gtk::prelude::WidgetExt::activate(&cell)),
            "focus" => argument.parse().is_ok_and(|index| imp.focus_index(index)),
            "key" => {
                if imp.focused_index().is_none() {
                    imp.focus_index(imp.view_range().0);
                }
                gdk::Key::from_name(argument).is_some_and(|key| {
                    imp.key_pressed(key, gdk::ModifierType::empty()) == glib::Propagation::Stop
                })
            }
            "menu" => argument.parse().ok().and_then(cell_at).is_some_and(|cell| {
                cell.row().dev_show_menu();
                true
            }),
            "scroll" => match (argument.parse::<f64>(), imp.adjustment()) {
                (Ok(pixels), Some(adjustment)) => {
                    adjustment.set_value(adjustment.value() + pixels);
                    true
                }
                _ => false,
            },
            _ => false,
        }
    }
}
