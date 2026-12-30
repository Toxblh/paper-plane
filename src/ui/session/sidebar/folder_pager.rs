//! Pages the chat list between chat folders: a horizontal swipe over the
//! centre of the list drags the neighbouring folder in, as the folder tabs
//! of Telegram for Android do (`DialogsActivity`'s two `viewPages`).
//!
//! The pager owns two `ChatList` widgets. At rest one of them shows the
//! selected folder and the other has no model and is not mapped, so there is
//! one live `GtkListView`. A swipe (or a tap on a tab) binds the second one
//! to the incoming folder, slides both, and then swaps their roles; the page
//! that left is unbound again.
//!
//! The drag itself is libadwaita's `AdwSwipeTracker` (the pager is an
//! `AdwSwipeable`), which also gives the two-finger touchpad scroll. Where a
//! swipe may start, and where a released one goes, is decided in `swipe.rs`.

use std::cell::Cell;
use std::cell::OnceCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::Properties;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;

use super::swipe;
use crate::model;
use crate::ui;

/// Longest slide, for a whole page; shorter remainders take less.
const SLIDE_DURATION_MS: f64 = 280.0;
const MIN_SLIDE_DURATION_MS: f64 = 120.0;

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
        pub(super) pages: OnceCell<[ui::SidebarChatList; 2]>,
        /// Index into `pages` of the page showing the selected folder.
        pub(super) current: Cell<usize>,
        /// Travel in page widths: 0 at rest, 1 when the next folder is fully
        /// in, -1 for the previous one.
        pub(super) offset: Cell<f64>,
        /// The side the other page is bound on: -1, 0 (unbound) or 1.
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

            let pages = [ui::SidebarChatList::new(), ui::SidebarChatList::new()];
            for page in &pages {
                page.set_parent(obj);
                obj.bind_property("compact", page, "compact")
                    .sync_create()
                    .build();
                obj.bind_property("selected-chat", page, "selected-chat")
                    .bidirectional()
                    .sync_create()
                    .build();
            }
            pages[1].set_child_visible(false);
            self.pages.set(pages).unwrap();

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
            if let Some(pages) = self.pages.get() {
                for page in pages {
                    page.unparent();
                }
            }
        }
    }

    impl WidgetImpl for FolderPager {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (minimum, natural, ..) = self.current_page().measure(orientation, for_size);
            (minimum, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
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
            place(self.current_page(), -offset);
            let side = self.side.get();
            if side != 0 {
                // The incoming page takes the current one's size; GTK wants
                // it measured before it is placed.
                let other = self.other_page();
                let _ = other.measure(gtk::Orientation::Horizontal, -1);
                place(other, f64::from(side) - offset);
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
        pub(super) fn current_page(&self) -> &ui::SidebarChatList {
            &self.pages.get().unwrap()[self.current.get()]
        }

        pub(super) fn other_page(&self) -> &ui::SidebarChatList {
            &self.pages.get().unwrap()[1 - self.current.get()]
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
            if step == 0 {
                self.current_page().set_chat_list(list);
                return;
            }
            self.bind_other(step, list);
            self.slide_to(step);
        }

        /// Binds the page that is not on screen to `list` at `side`, or unmaps
        /// it for side 0.
        ///
        /// An unmapped page keeps its folder and with it its rows: GtkListView
        /// holds about 200 row widgets whatever the height, and building them
        /// costs over a second on a phone. Kept, they are rebound to the next
        /// folder, and swiping back to the folder just left costs nothing.
        fn bind_other(&self, side: i8, list: Option<&model::ChatList>) {
            let other = self.other_page();
            let list = list.filter(|_| side != 0);
            let side = if list.is_some() { side } else { 0 };
            if list.is_some() && other.chat_list().as_ref() != list {
                other.set_chat_list(list);
            }
            other.set_child_visible(side != 0);
            self.side.set(side);
        }

        fn set_offset(&self, offset: f64) {
            let obj = self.obj();
            self.offset.set(offset);
            obj.queue_allocate();

            let peek = (self.side.get() != 0)
                .then(|| self.other_page().chat_list())
                .flatten();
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
            if target != 0 && target == self.side.get() {
                self.current.set(1 - self.current.get());
            }
            // What is now the other page left the screen (or never came in).
            self.bind_other(0, None);
            self.set_offset(0.0);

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
