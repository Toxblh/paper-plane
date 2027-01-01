//! Pages the chat list between chat folders: a horizontal swipe over the
//! centre of the list drags the neighbouring folder in, as the folder tabs
//! of Telegram for Android do (`DialogsActivity`'s two `viewPages`).
//!
//! The pager keeps a `ChatList` widget per folder visited, up to
//! [`MAX_PAGES`]; the one on screen is mapped and drawn, the pages of the two
//! folders next to it are mapped out of sight and not drawn (`rest_neighbours`),
//! the others are unmapped. A swipe or a tap on a tab puts the incoming
//! folder's page beside the current one and slides both.
//!
//! Pages are kept, and the neighbours of the folder on screen are built ahead
//! while nothing moves, because building a page is the expensive part: its
//! rows cost about 3 ms each on a phone, and GTK does not hand the row widgets
//! of one model to another (they are only reused while scrolling). A page that
//! exists is shown for the price of an allocation.
//!
//! The drag itself is libadwaita's `AdwSwipeTracker` (the pager is an
//! `AdwSwipeable`), which also gives the two-finger touchpad scroll. Where a
//! swipe may start, and where a released one goes, is decided in `swipe.rs`.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::time::Duration;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::Properties;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

use super::perf;
use super::swipe;
use crate::model;
use crate::ui;

/// Longest slide, for a whole page; shorter remainders take less.
const SLIDE_DURATION_MS: f64 = 280.0;
const MIN_SLIDE_DURATION_MS: f64 = 120.0;
/// Folder pages kept alive; the least recently shown one is rebound beyond.
const MAX_PAGES: usize = 6;
/// How long nothing may move before a neighbour's page is built ahead.
const PREPARE_DELAY: Duration = Duration::from_millis(350);

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::FolderPager)]
    pub(crate) struct FolderPager {
        #[property(get, set)]
        pub(super) chat_folder_list: glib::WeakRef<model::ChatFolderList>,
        #[property(get, set = Self::set_selected_chat_list, nullable, explicit_notify)]
        pub(super) selected_chat_list: glib::WeakRef<model::ChatList>,
        #[property(get, set = Self::set_selected_chat, nullable, explicit_notify)]
        pub(super) selected_chat: glib::WeakRef<model::Chat>,
        #[property(get, set)]
        pub(super) compact: Cell<bool>,
        /// The folder being dragged or slid in, for the tab indicator.
        #[property(get, nullable)]
        pub(super) peek_chat_list: glib::WeakRef<model::ChatList>,
        /// How far it is in, 0 to 1.
        #[property(get)]
        pub(super) peek_progress: Cell<f64>,
        /// Every page, least recently shown first; never empty once
        /// constructed, the last one is the page on screen.
        pub(super) pages: RefCell<Vec<ui::SidebarChatList>>,
        /// The page being dragged or slid in, while `side` is not 0.
        pub(super) other: RefCell<Option<ui::SidebarChatList>>,
        /// The pages of the folders next to the one on screen, mapped beside
        /// it where nothing is drawn: see `rest_neighbours`.
        pub(super) resting: RefCell<Vec<ui::SidebarChatList>>,
        pub(super) prepare_source: RefCell<Option<glib::SourceId>>,
        /// Travel in page widths: 0 at rest, 1 when the next folder is fully
        /// in, -1 for the previous one.
        pub(super) offset: Cell<f64>,
        /// The side the other page is on: -1, 0 (there is none) or 1.
        pub(super) side: Cell<i8>,
        pub(super) tracker: OnceCell<adw::SwipeTracker>,
        pub(super) animation: OnceCell<adw::TimedAnimation>,
        /// Where the running slide ends; `None` while none runs.
        pub(super) animation_target: Cell<Option<i8>>,
        /// Whether the touch in progress may not page: it began in a row
        /// zone, on an open row, or moved vertically first.
        pub(super) press_blocked: Cell<bool>,
        pub(super) press_judged: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FolderPager {
        const NAME: &'static str = "PaplSidebarFolderPager";
        type Type = super::FolderPager;
        type ParentType = gtk::Widget;
        type Interfaces = (adw::Swipeable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("folderpager");

            // Keyboard and automation route to the same slide as a swipe.
            klass.install_action("folder-pager.next", None, |widget, _, _| {
                widget.step(1);
            });
            klass.install_action("folder-pager.previous", None, |widget, _, _| {
                widget.step(-1);
            });
        }
    }

    impl ObjectImpl for FolderPager {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();

            obj.set_overflow(gtk::Overflow::Hidden);

            let first = self.new_page();
            first.set_child_visible(true);
            self.pages.borrow_mut().push(first);

            let tracker = adw::SwipeTracker::new(obj);
            tracker.connect_prepare(clone!(
                #[weak]
                obj,
                move |_, _| obj.imp().finish_slide()
            ));
            tracker.connect_update_swipe(clone!(
                #[weak]
                obj,
                move |_, progress| obj.imp().drag_to(progress)
            ));
            tracker.connect_end_swipe(clone!(
                #[weak]
                obj,
                move |_, velocity, _| {
                    let imp = obj.imp();
                    // The tracker reports px/ms along the progress axis.
                    let target = swipe::settle_page(
                        imp.offset.get(),
                        velocity * 1000.0,
                        f64::from(obj.width()),
                    );
                    imp.slide_to(target);
                }
            ));
            self.tracker.set(tracker).unwrap();
            self.sync_direction();

            // Notes where each touch starts and how it first moves; see
            // `swipe_area`. Added after the tracker so that it sees every
            // event first (controllers run newest first), and it never
            // claims anything.
            let watch = gtk::GestureDrag::new();
            watch.set_propagation_phase(gtk::PropagationPhase::Capture);
            watch.connect_drag_begin(clone!(
                #[weak]
                obj,
                move |_, x, _| {
                    let imp = obj.imp();
                    let pages = swipe::pages_folders(x, f64::from(obj.width()), obj.can_page());
                    imp.cancel_prepare();
                    imp.press_blocked
                        .set(!pages || imp.current_page().has_open_row());
                    imp.press_judged.set(false);
                }
            ));
            watch.connect_drag_update(clone!(
                #[weak]
                obj,
                move |_, dx, dy| {
                    let imp = obj.imp();
                    if imp.press_judged.get() {
                        return;
                    }
                    match swipe::drag_intent(dx, dy, swipe::PAGER_SLOP) {
                        swipe::Intent::Undecided => {}
                        swipe::Intent::Horizontal => imp.press_judged.set(true),
                        swipe::Intent::Vertical => {
                            imp.press_judged.set(true);
                            imp.press_blocked.set(true);
                        }
                    }
                }
            ));
            obj.add_controller(watch);
        }

        fn dispose(&self) {
            if let Some(animation) = self.animation.get() {
                self.animation_target.set(None);
                animation.reset();
            }
            self.cancel_prepare();
            self.other.take();
            for page in self.pages.take() {
                page.unparent();
            }
        }
    }

    impl WidgetImpl for FolderPager {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (minimum, natural, ..) = self.current_page().measure(orientation, for_size);
            (minimum, natural, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            perf::note_activity();
            let _timer = perf::timer(perf::Stat::PagerSnapshot);
            // The resting pages are not drawn.
            let obj = self.obj();
            obj.snapshot_child(&self.current_page(), snapshot);
            if self.side.get() != 0
                && let Some(other) = self.other.borrow().as_ref()
            {
                obj.snapshot_child(other, snapshot);
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            perf::note_activity();
            let _timer = perf::timer(perf::Stat::PagerAllocate);
            let mirror = if self.obj().direction() == gtk::TextDirection::Rtl {
                -1.0
            } else {
                1.0
            };
            let offset = self.offset.get();
            let place = |page: &ui::SidebarChatList, pages_away: f64| {
                let x = (pages_away * f64::from(width) * mirror).round() as f32;
                let transform = gsk::Transform::new().translate(&graphene::Point::new(x, 0.0));
                page.allocate(width, height, baseline, Some(transform));
            };
            place(&self.current_page(), -offset);
            let side = self.side.get();
            if side != 0
                && let Some(other) = self.other.borrow().as_ref()
            {
                // The incoming page takes the current one's size; GTK wants
                // it measured before it is placed.
                let _ = other.measure(gtk::Orientation::Horizontal, -1);
                place(other, f64::from(side) - offset);
            }
            // Out of sight, at the size they will be shown at.
            for (index, page) in self.resting.borrow().iter().enumerate() {
                let _ = page.measure(gtk::Orientation::Horizontal, -1);
                place(page, 3.0 + index as f64);
            }
        }

        fn direction_changed(&self, previous_direction: gtk::TextDirection) {
            self.parent_direction_changed(previous_direction);
            self.sync_direction();
        }
    }

    impl SwipeableImpl for FolderPager {
        fn cancel_progress(&self) -> f64 {
            0.0
        }

        fn distance(&self) -> f64 {
            f64::from(self.obj().width().max(1))
        }

        fn progress(&self) -> f64 {
            self.offset.get()
        }

        fn snap_points(&self) -> Vec<f64> {
            let mut points = Vec::with_capacity(3);
            if self.neighbour(-1).is_some() {
                points.push(-1.0);
            }
            points.push(0.0);
            if self.neighbour(1).is_some() {
                points.push(1.0);
            }
            points
        }

        fn swipe_area(&self, _: adw::NavigationDirection, is_drag: bool) -> gdk::Rectangle {
            let obj = self.obj();
            if is_drag && self.press_blocked.get() {
                // Nowhere: the touch belongs to a row or to the scrolling.
                gdk::Rectangle::new(0, 0, 0, 0)
            } else {
                gdk::Rectangle::new(0, 0, obj.width(), obj.height())
            }
        }
    }

    impl FolderPager {
        pub(super) fn current_page(&self) -> ui::SidebarChatList {
            self.pages.borrow().last().unwrap().clone()
        }

        fn new_page(&self) -> ui::SidebarChatList {
            let obj = &*self.obj();
            let page = ui::SidebarChatList::new();
            page.set_child_visible(false);
            page.set_parent(obj);
            obj.bind_property("compact", &page, "compact")
                .sync_create()
                .build();
            obj.bind_property("selected-chat", &page, "selected-chat")
                .bidirectional()
                .sync_create()
                .build();
            page
        }

        /// The page of `list`, not mapped: the one that has it, a new one, or
        /// beyond [`MAX_PAGES`] the least recently shown one rebound. Never
        /// the page on screen or the one sliding in.
        fn page_for(&self, list: &model::ChatList) -> ui::SidebarChatList {
            let current = self.current_page();
            let other = self.other.borrow().clone();
            let free = |page: &ui::SidebarChatList| *page != current && Some(page) != other.as_ref();

            let found = self
                .pages
                .borrow()
                .iter()
                .find(|page| free(page) && page.chat_list().as_ref() == Some(list))
                .cloned();
            if let Some(page) = found {
                return page;
            }
            let reused = if self.pages.borrow().len() < MAX_PAGES {
                None
            } else {
                self.pages.borrow().iter().find(|page| free(page)).cloned()
            };
            let page = reused.unwrap_or_else(|| {
                let page = self.new_page();
                self.pages.borrow_mut().insert(0, page.clone());
                page
            });
            page.set_chat_list(Some(list));
            page
        }

        /// Shows a page: where it is placed and drawn is the pager's matter.
        fn show_page(&self, page: &ui::SidebarChatList) {
            let mut resting = self.resting.borrow_mut();
            if let Some(index) = resting.iter().position(|other| other == page) {
                resting.remove(index);
                perf::count(perf::Stat::PageRested);
                page.set_can_target(true);
                page.set_can_focus(true);
            }
            drop(resting);
            page.set_child_visible(true);
        }

        fn hide_page(&self, page: &ui::SidebarChatList) {
            let mut resting = self.resting.borrow_mut();
            if let Some(index) = resting.iter().position(|other| other == page) {
                resting.remove(index);
                page.set_can_target(true);
                page.set_can_focus(true);
            }
            drop(resting);
            page.set_child_visible(false);
        }

        /// Maps the pages of the two folders next to the one on screen where
        /// nothing is drawn and nothing is clicked, in a quiet moment. A page
        /// that is mapped has its styles, its sizes and its rows' drawing
        /// done (the list draws its cells ahead once it has a place), so the
        /// frame that shows it only moves it into view; a page that is not
        /// has all of that done in that frame. Two pages at most: the others
        /// stay unmapped. `PAPER_PLANE_SIDEBAR_OFF=rest-pages` leaves them
        /// all unmapped.
        fn rest_neighbours(&self) -> bool {
            let current = self.current_page();
            let wanted: Vec<ui::SidebarChatList> = if perf::off("rest-pages") {
                Vec::new()
            } else {
                [-1, 1]
                    .into_iter()
                    .filter_map(|step| self.neighbour(step))
                    .filter_map(|list| {
                        self.pages
                            .borrow()
                            .iter()
                            .find(|page| **page != current && page.chat_list().as_ref() == Some(&list))
                            .cloned()
                    })
                    .collect()
            };
            let resting = self.resting.borrow().clone();
            for page in resting.iter().filter(|page| !wanted.contains(page)) {
                self.hide_page(page);
            }
            let mut changed = false;
            for page in wanted {
                if !resting.contains(&page) {
                    page.set_can_target(false);
                    page.set_can_focus(false);
                    page.set_child_visible(true);
                    self.resting.borrow_mut().push(page);
                    changed = true;
                }
            }
            if changed {
                self.obj().queue_allocate();
            }
            // Nothing draws a resting page, so nothing redraws a row of it
            // that changed: the list does, between frames.
            for page in self.resting.borrow().iter() {
                page.draw_ahead();
            }
            changed
        }

        /// Makes `page` the one on screen, at once.
        fn make_current(&self, page: &ui::SidebarChatList) {
            let previous = self.current_page();
            if previous != *page {
                previous.close_open_row();
                if perf::off("rest-pages") {
                    self.hide_page(&previous);
                } else {
                    // Most often the folder next to the new one: it stays
                    // mapped, and `rest_neighbours` unmaps it if it is not.
                    previous.set_can_target(false);
                    previous.set_can_focus(false);
                    self.resting.borrow_mut().push(previous.clone());
                }
                let mut pages = self.pages.borrow_mut();
                pages.retain(|other| other != page);
                pages.push(page.clone());
            }
            self.show_page(page);
            self.obj().queue_allocate();
        }

        pub(super) fn cancel_prepare(&self) {
            if let Some(source) = self.prepare_source.take() {
                source.remove();
            }
        }

        /// Builds the pages of the folders next to the one on screen, one per
        /// quiet moment, so that the swipe to them finds its rows made.
        fn schedule_prepare(&self) {
            self.cancel_prepare();
            let obj = self.obj();
            let source = glib::timeout_add_local_once(
                PREPARE_DELAY,
                clone!(
                    #[weak]
                    obj,
                    move || {
                        let imp = obj.imp();
                        imp.prepare_source.take();
                        if imp.side.get() != 0 || !obj.is_mapped() {
                            return;
                        }
                        // The neighbours first, then the folders further
                        // away, while there is room: a page made ahead is
                        // shown for the price of an allocation, one that is
                        // not styles and measures some thirty rows in the
                        // frame that shows it. No page is taken from a
                        // nearer folder for a farther one.
                        let reach: i8 = if perf::off("prepare-all") {
                            1
                        } else {
                            MAX_PAGES as i8
                        };
                        let room = imp.pages.borrow().len() < MAX_PAGES;
                        let missing = (1..=reach)
                            .flat_map(|distance| [distance, -distance])
                            .filter(|step| room || step.abs() == 1)
                            .find_map(|step| {
                                let list = imp.neighbour(step)?;
                                let cached = imp
                                    .pages
                                    .borrow()
                                    .iter()
                                    .any(|page| page.chat_list().as_ref() == Some(&list));
                                (!cached).then_some(list)
                            });
                        let rested = imp.rest_neighbours();
                        if let Some(list) = missing {
                            let _timer = crate::utils::stall_stats::scope("sidebar.page.prepare");
                            imp.page_for(&list);
                            imp.schedule_prepare();
                        } else if rested {
                            // Once more, for what the rows of a page that
                            // was just mapped load and then draw.
                            imp.schedule_prepare();
                        }
                    }
                ),
            );
            self.prepare_source.replace(Some(source));
        }

        fn sync_direction(&self) {
            if let Some(tracker) = self.tracker.get() {
                tracker.set_reversed(self.obj().direction() == gtk::TextDirection::Rtl);
            }
        }

        fn position_of(&self, list: &model::ChatList) -> Option<u32> {
            self.obj().chat_folder_list()?.position_of(list)
        }

        /// The folder before (-1) or after (1) the one on screen.
        pub(super) fn neighbour(&self, step: i8) -> Option<model::ChatList> {
            let folders = self.obj().chat_folder_list()?;
            let index = folders.position_of(&self.current_page().chat_list()?)?;
            let index = swipe::neighbour(index, folders.n_items(), step)?;
            folders.item(index).and_downcast()
        }

        fn set_selected_chat(&self, chat: Option<&model::Chat>) {
            if self.selected_chat.upgrade().as_ref() == chat {
                return;
            }
            self.selected_chat.set(chat);
            self.obj().notify_selected_chat();
        }

        fn set_selected_chat_list(&self, list: Option<&model::ChatList>) {
            if self.selected_chat_list.upgrade().as_ref() == list {
                return;
            }
            // A slide still under way lands first, so the new one starts
            // from a folder at rest.
            self.finish_slide();
            if self.selected_chat_list.upgrade().as_ref() == list {
                return;
            }
            self.selected_chat_list.set(list);
            self.show(list);
            self.obj().notify_selected_chat_list();
        }

        /// Brings `list` on screen: with a slide when both it and the folder
        /// on screen are tabs, at once otherwise (start-up, a removed folder).
        fn show(&self, list: Option<&model::ChatList>) {
            let obj = &*self.obj();
            let current = self.current_page().chat_list();
            if current.as_ref() == list {
                return;
            }
            // A finger is still dragging: drop what it dragged in.
            self.bind_other(0, None);
            self.set_offset(0.0);

            let step = match (current.as_ref(), list) {
                (Some(from), Some(to)) if obj.is_mapped() && adw::is_animations_enabled(obj) => {
                    match (self.position_of(from), self.position_of(to)) {
                        (Some(from), Some(to)) if to > from => 1,
                        (Some(from), Some(to)) if to < from => -1,
                        _ => 0,
                    }
                }
                _ => 0,
            };
            // The forum topics of a chat belong to the folder being left.
            // (A page bound afresh does the same from its own notify; a kept
            // one is not rebound.)
            glib::idle_add_local_once(clone!(
                #[weak]
                obj,
                move || {
                    if let Some(sidebar) = crate::utils::ancestor::<_, ui::Sidebar>(&obj) {
                        sidebar.pop_to_chats();
                    }
                }
            ));
            if step == 0 {
                match list {
                    // Start-up: the first page is still empty.
                    Some(list) if current.is_none() => {
                        self.current_page().set_chat_list(Some(list));
                        self.schedule_prepare();
                    }
                    Some(list) => {
                        let page = self.page_for(list);
                        self.make_current(&page);
                        self.schedule_prepare();
                    }
                    None => self.current_page().set_chat_list(None::<&model::ChatList>),
                }
                return;
            }
            self.bind_other(step, list);
            self.slide_to(step);
        }

        /// Maps the page of `list` at `side` of the one on screen, or unmaps
        /// the page that was there for side 0.
        fn bind_other(&self, side: i8, list: Option<&model::ChatList>) {
            let list = list.filter(|_| side != 0);
            let previous = self.other.take();
            let page = list.map(|list| {
                self.cancel_prepare();
                self.page_for(list)
            });
            if let Some(previous) = previous.filter(|previous| Some(previous) != page.as_ref()) {
                self.hide_page(&previous);
            }
            if let Some(page) = &page {
                self.show_page(page);
            }
            self.side.set(if page.is_some() { side } else { 0 });
            self.other.replace(page);
        }

        fn set_offset(&self, offset: f64) {
            let obj = self.obj();
            self.offset.set(offset);
            obj.queue_allocate();

            let peek = self
                .other
                .borrow()
                .as_ref()
                .and_then(|other| other.chat_list());
            let progress = if peek.is_some() { offset.abs().min(1.0) } else { 0.0 };
            if self.peek_chat_list.upgrade() != peek {
                self.peek_chat_list.set(peek.as_ref());
                obj.notify_peek_chat_list();
            }
            if self.peek_progress.get() != progress {
                self.peek_progress.set(progress);
                obj.notify_peek_progress();
            }
        }

        /// A finger moved the pages to `offset`.
        fn drag_to(&self, offset: f64) {
            let side: i8 = if offset > 0.0 {
                1
            } else if offset < 0.0 {
                -1
            } else {
                0
            };
            if side != self.side.get() {
                self.bind_other(side, self.neighbour(side).as_ref());
            }
            self.set_offset(offset);
        }

        /// Slides to the bound neighbour (`target` = its side) or back (0).
        pub(super) fn slide_to(&self, target: i8) {
            let obj = &*self.obj();
            let target = if target == self.side.get() { target } else { 0 };
            let animation = self.animation.get_or_init(|| {
                let callback = adw::CallbackAnimationTarget::new(clone!(
                    #[weak]
                    obj,
                    move |value| obj.imp().set_offset(value)
                ));
                let animation = adw::TimedAnimation::new(obj, 0.0, 0.0, 0, callback);
                animation.set_easing(adw::Easing::EaseOutCubic);
                animation.connect_done(clone!(
                    #[weak]
                    obj,
                    move |_| obj.imp().land()
                ));
                animation
            });
            let from = self.offset.get();
            let to = f64::from(target);
            animation.set_value_from(from);
            animation.set_value_to(to);
            animation.set_duration(
                ((to - from).abs() * SLIDE_DURATION_MS).clamp(MIN_SLIDE_DURATION_MS, SLIDE_DURATION_MS)
                    as u32,
            );
            self.animation_target.set(Some(target));
            animation.play();
        }

        /// Ends a running slide at once.
        pub(super) fn finish_slide(&self) {
            if self.animation_target.get().is_some()
                && let Some(animation) = self.animation.get()
            {
                animation.skip();
            }
        }

        /// The slide arrived: the page that came in becomes the current one.
        fn land(&self) {
            let Some(target) = self.animation_target.take() else {
                return;
            };
            let obj = self.obj();
            if target != 0
                && target == self.side.get()
                && let Some(page) = self.other.take()
            {
                self.side.set(0);
                self.make_current(&page);
            } else {
                // The other page never came in.
                self.bind_other(0, None);
            }
            self.set_offset(0.0);
            self.schedule_prepare();

            let list = self.current_page().chat_list();
            if self.selected_chat_list.upgrade() != list {
                self.selected_chat_list.set(list.as_ref());
                obj.notify_selected_chat_list();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct FolderPager(ObjectSubclass<imp::FolderPager>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, adw::Swipeable;
}

impl FolderPager {
    /// Whether there is more than one folder to page between.
    pub(crate) fn can_page(&self) -> bool {
        let imp = self.imp();
        imp.neighbour(-1).is_some() || imp.neighbour(1).is_some()
    }

    /// Whether the touch in progress, having moved `dx` sideways, is one the
    /// pager drags a folder in with: it began in the paging zone, did not
    /// start as a scroll, and there is a folder on that side (or pages are
    /// already off their rest position).
    pub(crate) fn takes_drag(&self, dx: f64) -> bool {
        let imp = self.imp();
        if imp.press_blocked.get() {
            return false;
        }
        let towards_end = (dx < 0.0) != (self.direction() == gtk::TextDirection::Rtl);
        imp.offset.get() != 0.0 || imp.neighbour(if towards_end { 1 } else { -1 }).is_some()
    }

    /// Slides to the next (1) or previous (-1) folder, if there is one.
    pub(crate) fn step(&self, step: i8) {
        let imp = self.imp();
        imp.finish_slide();
        if let Some(list) = imp.neighbour(step) {
            self.set_selected_chat_list(Some(&list));
        }
    }
}
