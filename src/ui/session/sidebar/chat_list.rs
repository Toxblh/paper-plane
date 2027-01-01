use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::row_pool;
use super::swipe;
use crate::model;
use crate::ui;
use crate::utils;

/// How far in from the list's side a row is looked for when the touch began
/// in the margin beside the rows.
const ROW_PICK_INSET: f64 = 24.0;

/// What the touch in progress is doing to the rows.
#[derive(Debug, Default)]
enum RowTouch {
    /// Nothing (yet): it may still become a row swipe.
    #[default]
    Watching,
    /// The touch is taken and does nothing more: it began outside an open
    /// row (which closes, as on iOS), or it moved sideways where nothing
    /// swipes.
    Swallowed,
    /// A sideways drag that the folder pager is expected to take. Should it
    /// not (it gave the touch up before this), the drag is swallowed once it
    /// is long enough to leave no doubt.
    Yielded,
    /// It began on the content of the open row: a tap closes it, a
    /// horizontal drag moves it.
    OnOpenRow,
    /// It is dragging a row.
    Dragging {
        row: ui::SidebarRow,
        /// The row's offset when the drag took hold, less the finger's
        /// travel up to then.
        base: f64,
        /// (time in µs, finger travel in px) for the release velocity.
        samples: Vec<(i64, f64)>,
    },
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::ChatList)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/sidebar/chat_list.ui")]
    pub(crate) struct ChatList {
        pub(super) marked_as_unread_handler: RefCell<Option<(model::Chat, glib::SignalHandlerId)>>,
        /// Subscriptions to the bound model list that drive the loading
        /// placeholder (its `loading` property and `items-changed`). Each id
        /// carries the list it was connected to: `notify::chat-list` fires
        /// *after* the property moved on, so disconnecting through the
        /// current property hits the new list with the old list's ids
        /// ("instance has no handler with id" and a leaked subscription).
        pub(super) placeholder_handlers: RefCell<Vec<(model::ChatList, glib::SignalHandlerId)>>,
        #[property(get, set = Self::set_selected_chat, nullable, explicit_notify)]
        pub(super) selected_chat: glib::WeakRef<model::Chat>,
        #[property(get, set, nullable)]
        pub(super) chat_list: glib::WeakRef<model::ChatList>,
        #[property(get, set)]
        pub(super) compact: Cell<bool>,
        /// The row whose swipe actions are uncovered, if any.
        pub(super) open_row: glib::WeakRef<ui::SidebarRow>,
        pub(super) row_touch: RefCell<RowTouch>,
        /// Where the touch in progress began, and whether folders can be
        /// paged from there (`swipe.rs`).
        pub(super) press: Cell<(f64, f64, bool)>,
        #[template_child]
        pub(super) grid: TemplateChild<gtk::GridView>,
        #[template_child]
        pub(super) selection: TemplateChild<ui::SidebarSelection>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) scroller: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) empty_page: TemplateChild<adw::StatusPage>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChatList {
        const NAME: &'static str = "PaplSidebarChatList";
        type Type = super::ChatList;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("chatlist");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ChatList {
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

            // The template's property assignments run before the pages exist,
            // so pick the initial page here: while the session and folder list
            // are still attaching there is nothing bound to show yet.
            self.update_placeholder();
            self.setup_row_swipe();
            // For measuring with a pointer that happens to lie over the
            // window: the list takes none, as on a phone.
            if crate::ui::session::sidebar::perf::off("pointer") {
                self.scroller.set_can_target(false);
            }
            if crate::ui::session::sidebar::perf::off("canvas") {
                self.setup_factory();
            } else {
                self.setup_canvas();
            }
            // A page that is kept but not shown still gets every update of
            // its list, and its rows were styled again in the frames of the
            // page on screen. Invisible, they wait until the page is shown.
            if !crate::ui::session::sidebar::perf::off("hide-pages") {
                ui::style_scope::hide_while_unmapped(&*self.obj(), &*self.stack);
            }
        }

        fn dispose(&self) {
            self.disconnect_marked_as_unread_handler();
            self.disconnect_placeholder_handlers();
            self.dispose_template();
            // The unnamed template root child is not tracked by
            // dispose_template(); leaving it attached warns on finalize.
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for ChatList {}

    /// Row swipes: one touch gesture for the whole list, ahead of the
    /// scrolling and of the rows' own gestures. It takes a touch over only
    /// once it has moved clearly sideways from a place where rows swipe;
    /// until then, and for every other touch, the list scrolls as before.
    impl ChatList {
        /// Rows come from the pool and go back to it, so a list that grows
        /// or is scrolled from its top builds nothing in the frame, and a
        /// row serves whichever folder page needs one.
        fn setup_factory(&self) {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
                    item.set_child(Some(&row_pool::take()));
                }
            });
            factory.connect_bind(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk::ListItem>()
                    && let Some(row) = item.child().and_downcast::<ui::SidebarRow>()
                {
                    row.set_item(item.item().and_downcast_ref::<model::ChatListItem>());
                }
            });
            // Nothing on unbind: a recycled row goes from one chat straight
            // to the next and keeps what the two have in common. It gives
            // its chat up when the list drops it (`row_pool::give`).
            factory.connect_teardown(|_, item| {
                if let Some(item) = item.downcast_ref::<gtk::ListItem>()
                    && let Some(row) = item.child().and_downcast::<ui::SidebarRow>()
                {
                    item.set_child(gtk::Widget::NONE);
                    row_pool::give(row);
                }
            });
            self.grid.set_factory(Some(&factory));
            row_pool::fill_later();
        }

        /// The list on its own canvas in place of the grid view
        /// (`canvas_list.rs`): the same model, the same rows.
        fn setup_canvas(&self) {
            let list = super::super::canvas_list::CanvasList::new();
            self.grid.set_model(gtk::SelectionModel::NONE);
            list.set_model(Some(&*self.selection));
            list.connect_activate(clone!(
                #[weak(rename_to = imp)]
                self,
                move |position| imp.list_activate(position)
            ));
            self.scroller.set_child(Some(&list));
            row_pool::fill_later();
        }

        fn setup_row_swipe(&self) {
            let obj = &*self.obj();

            let drag = gtk::GestureDrag::new();
            drag.set_touch_only(true);
            drag.set_propagation_phase(gtk::PropagationPhase::Capture);
            drag.connect_drag_begin(clone!(
                #[weak]
                obj,
                move |gesture, x, y| obj.imp().row_touch_began(gesture, x, y)
            ));
            drag.connect_drag_update(clone!(
                #[weak]
                obj,
                move |gesture, dx, dy| obj.imp().row_touch_moved(gesture, dx, dy)
            ));
            drag.connect_drag_end(clone!(
                #[weak]
                obj,
                move |_, _, _| obj.imp().row_touch_ended(false)
            ));
            drag.connect_cancel(clone!(
                #[weak]
                obj,
                move |_, _| obj.imp().row_touch_ended(true)
            ));
            obj.add_controller(drag);

            // The overlay scrollbar lies over the right edge zone and takes
            // any press on it, shown or not, so a finger that lands at the
            // very edge would drag the slider instead of the row. It is a
            // pointer's tool: fingers scroll the list itself. So it stops
            // being a target once a touch is seen, and is one again when a
            // pointer moves.
            self.scroller.vscrollbar().set_can_target(false);
            let devices = gtk::EventControllerLegacy::new();
            devices.set_propagation_phase(gtk::PropagationPhase::Capture);
            devices.connect_event(clone!(
                #[weak(rename_to = scrollbar)]
                self.scroller.vscrollbar(),
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, event| {
                    match event.event_type() {
                        gdk::EventType::TouchBegin => scrollbar.set_can_target(false),
                        gdk::EventType::MotionNotify => scrollbar.set_can_target(true),
                        _ => {}
                    }
                    glib::Propagation::Proceed
                }
            ));
            obj.add_controller(devices);

            // Scrolling leaves an open row behind.
            self.scroller.vadjustment().connect_value_changed(clone!(
                #[weak]
                obj,
                move |_| obj.close_open_row()
            ));
            obj.connect_unmap(|obj| obj.close_open_row());
        }

        /// The chat row at a point of this widget.
        fn row_at(&self, x: f64, y: f64) -> Option<ui::SidebarRow> {
            let obj = self.obj();
            let row_at = |x: f64| {
                let picked = obj.pick(x, y, gtk::PickFlags::DEFAULT)?;
                utils::ancestor::<_, ui::SidebarRow>(&picked).or_else(|| {
                    // The list item's own padding around the row.
                    picked.first_child().and_downcast::<ui::SidebarRow>()
                })
            };
            // A finger at the very edge of the screen is beside the rows, in
            // the list's margin: it means the row level with it.
            let width = f64::from(obj.width());
            row_at(x).or_else(|| row_at(x.clamp(ROW_PICK_INSET, (width - ROW_PICK_INSET).max(ROW_PICK_INSET))))
        }

        fn row_touch_began(&self, gesture: &gtk::GestureDrag, x: f64, y: f64) {
            let obj = &*self.obj();
            let paging = utils::ancestor::<_, super::super::FolderPager>(obj)
                .is_some_and(|pager| pager.can_page());
            self.press.set((x, y, paging));

            let open_row = self.open_row.upgrade().filter(|row| row.is_swipe_open());
            let touch = match open_row {
                None => RowTouch::Watching,
                Some(row) => {
                    let picked = obj.pick(x, y, gtk::PickFlags::DEFAULT);
                    let on_row = picked.as_ref().is_some_and(|picked| picked.is_ancestor(&row));
                    let on_button = picked.is_some_and(|picked| {
                        picked.ancestor(gtk::Button::static_type()).is_some()
                    });
                    if on_row && on_button {
                        // The action buttons take their own taps.
                        gesture.set_state(gtk::EventSequenceState::Denied);
                        RowTouch::Watching
                    } else {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        if on_row {
                            RowTouch::OnOpenRow
                        } else {
                            row.close_swipe(true);
                            RowTouch::Swallowed
                        }
                    }
                }
            };
            self.row_touch.replace(touch);
        }

        fn row_touch_moved(&self, gesture: &gtk::GestureDrag, dx: f64, dy: f64) {
            let obj = &*self.obj();
            let (x, y, paging) = self.press.get();

            let mut touch = self.row_touch.borrow_mut();
            let on_open_row = match &mut *touch {
                RowTouch::Dragging { row, base, samples } => {
                    samples.push((glib::monotonic_time(), dx));
                    let (row, offset) = (row.clone(), *base + dx);
                    drop(touch);
                    row.drag_swipe(offset);
                    return;
                }
                RowTouch::Swallowed => return,
                RowTouch::Yielded => {
                    if dx.abs() >= 2.0 * swipe::DRAG_SLOP {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        *touch = RowTouch::Swallowed;
                    }
                    return;
                }
                RowTouch::Watching => false,
                RowTouch::OnOpenRow => true,
            };
            drop(touch);

            match swipe::drag_intent(dx, dy, swipe::DRAG_SLOP) {
                swipe::Intent::Undecided => {}
                swipe::Intent::Vertical => {
                    if on_open_row {
                        obj.close_open_row();
                        self.row_touch.replace(RowTouch::Swallowed);
                    } else {
                        gesture.set_state(gtk::EventSequenceState::Denied);
                    }
                }
                swipe::Intent::Horizontal => {
                    let row = if on_open_row {
                        // Any horizontal drag moves a row that is open.
                        self.open_row.upgrade()
                    } else {
                        swipe::row_swipe_side(x, f64::from(obj.width()), paging, dx).and_then(
                            |side| self.row_at(x, y).filter(|row| row.begin_swipe(side)),
                        )
                    };
                    let Some(row) = row else {
                        // A sideways drag that swipes no row. If it pages
                        // folders, it is left to the pager: its tracker
                        // listens in the bubble phase, after this gesture,
                        // and a claim here would deny it. If not (the first
                        // or last folder, an edge zone outwards), it must
                        // still not end as a tap on the row under it: the
                        // list's click gesture does not mind the travel.
                        let pages = utils::ancestor::<_, super::super::FolderPager>(obj)
                            .is_some_and(|pager| pager.takes_drag(dx));
                        if pages {
                            self.row_touch.replace(RowTouch::Yielded);
                        } else {
                            gesture.set_state(gtk::EventSequenceState::Claimed);
                            self.row_touch.replace(RowTouch::Swallowed);
                        }
                        return;
                    };
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    self.open_row.set(Some(&row));
                    // The row picks up from where it is, not from where the
                    // finger went down.
                    let base = row.swipe_offset() - dx;
                    self.row_touch.replace(RowTouch::Dragging {
                        row,
                        base,
                        samples: vec![(glib::monotonic_time(), dx)],
                    });
                }
            }
        }

        fn row_touch_ended(&self, cancelled: bool) {
            match self.row_touch.take() {
                RowTouch::Dragging { row, samples, .. } => {
                    if cancelled {
                        row.close_swipe(true);
                    } else {
                        row.end_swipe(swipe::fling_velocity(&samples));
                    }
                }
                // A tap on the open row's content closes it.
                RowTouch::OnOpenRow => self.obj().close_open_row(),
                RowTouch::Watching | RowTouch::Swallowed | RowTouch::Yielded => {}
            }
        }
    }

    #[gtk::template_callbacks]
    impl ChatList {
        fn disconnect_marked_as_unread_handler(&self) {
            if let Some((chat, handler)) = self.marked_as_unread_handler.take() {
                chat.disconnect(handler);
            }
        }

        fn disconnect_placeholder_handlers(&self) {
            for (list, handler) in self.placeholder_handlers.borrow_mut().drain(..) {
                list.disconnect(handler);
            }
        }

        /// Show the preload page whenever the pane has nothing to show yet:
        /// no list bound (session/folder still attaching) or a list still
        /// fetching before its first chats arrive.
        fn update_placeholder(&self) {
            let page = match self.obj().chat_list() {
                None => "loading",
                Some(list) if list.n_items() > 0 => "list",
                Some(list) if list.loading() => "loading",
                Some(list) => {
                    let (title, description) = match list.list_type().0 {
                        tdlib::enums::ChatList::Archive => (
                            gettext("No Archived Chats"),
                            gettext("Chats you archive are kept here."),
                        ),
                        tdlib::enums::ChatList::Main => (
                            gettext("No Chats"),
                            gettext("Start a conversation from your contacts."),
                        ),
                        tdlib::enums::ChatList::Folder(_) => (
                            gettext("No Chats in This Folder"),
                            gettext("Add chats to the folder in its settings."),
                        ),
                    };
                    self.empty_page.set_title(&title);
                    self.empty_page.set_description(Some(&description));
                    "empty"
                }
            };
            self.stack.set_visible_child_name(page);
        }

        pub(crate) fn set_selected_chat(&self, selected_chat: Option<&model::Chat>) {
            let obj = &*self.obj();
            if obj.selected_chat().as_ref() == selected_chat {
                return;
            }

            self.disconnect_marked_as_unread_handler();

            match selected_chat {
                Some(chat) => {
                    let handler_id = chat.connect_notify_local(
                        Some("is-marked-as-unread"),
                        clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |chat, _| {
                                if chat.is_marked_as_unread() {
                                    obj.set_selected_chat(None);
                                }
                            }
                        ),
                    );
                    self.marked_as_unread_handler
                        .replace(Some((chat.clone(), handler_id)));

                    self.selection.set_selected_chat(Some(chat));

                    if chat.is_marked_as_unread() {
                        utils::spawn(clone!(
                            #[weak]
                            chat,
                            async move {
                                if let Err(e) = chat.mark_as_read().await {
                                    log::warn!("Error on toggling chat's unread state: {e:?}");
                                }
                            }
                        ));
                    }
                }
                None => self.selection.set_selected_chat(None),
            }

            self.selected_chat.set(selected_chat);

            obj.notify_selected_chat();
        }

        #[template_callback]
        fn on_notify_chat_list(&self) {
            let obj = self.obj();

            // Folder switch (tdesktop): leave the forum topic page behind and
            // start the new folder's list at the very top. Deferred to idle:
            // this notify also fires while the sidebar template is still
            // being built, before its own template children are bound.
            let weak = obj.downgrade();
            glib::idle_add_local_once(move || {
                let Some(list) = weak.upgrade() else {
                    return;
                };
                list.imp().scroller.vadjustment().set_value(0.0);
                // Not for a folder page the pager builds ahead, out of sight.
                if list.is_child_visible()
                    && let Some(sidebar) = utils::ancestor::<_, ui::Sidebar>(&list)
                {
                    sidebar.pop_to_chats();
                }
            });

            self.disconnect_placeholder_handlers();
            obj.close_open_row();

            // Lazily load the chats of whichever list just became visible. `fetch`
            // is idempotent (it loads each list only once), so switching folders
            // back and forth is cheap, and folders that are never opened are never
            // loaded.
            if let Some(chat_list) = obj.chat_list() {
                chat_list.fetch();
                let handlers = [
                    chat_list.connect_loading_notify(clone!(
                        #[weak(rename_to = widget)]
                        obj,
                        move |_| widget.imp().update_placeholder()
                    )),
                    chat_list.connect_items_changed(clone!(
                        #[weak(rename_to = widget)]
                        obj,
                        move |_, _, _, _| widget.imp().update_placeholder()
                    )),
                ];
                self.placeholder_handlers.borrow_mut().extend(
                    handlers
                        .into_iter()
                        .map(|handler| (chat_list.clone(), handler)),
                );
            }

            self.update_placeholder();

            self.selection
                .set_selected_chat(obj.selected_chat().as_ref());
        }

        #[template_callback]
        fn list_activate(&self, pos: u32) {
            let obj = &*self.obj();
            let previously_selected = obj.selected_chat();
            self.selection.set_selected_position(pos);

            obj.set_selected_chat(self.selection.selected_chat());

            // Reveal the chat. On a collapsed (mobile) layout this navigates away from
            // the sidebar; the chat rows live inside the sidebar's own AdwNavigationView,
            // so a bubbled "navigation.push" action would be swallowed by it instead of
            // reaching the outer split view — drive the split view through Session instead.
            //
            // Re-activating the chat that is already open drops the view to its newest
            // message (the set_selected_chat above is a no-op in that case).
            let newly_selected = obj.selected_chat();
            // On the one-pane (phone) layout a forum shows its topic list
            // first, as Telegram for Android does; a tap on a topic reveals
            // the chat. Two panes show both at once.
            if let Some(chat) = newly_selected.as_ref()
                && let Some(sidebar) = utils::ancestor::<_, ui::Sidebar>(obj)
                && sidebar.show_topics_first(chat)
            {
                return;
            }
            if let Some(session) = utils::ancestor::<_, ui::Session>(obj) {
                session.show_chat_content();
                if newly_selected.is_some() && newly_selected == previously_selected {
                    session.scroll_content_to_latest();
                    // The property did not change, so nothing re-synced the
                    // sidebar: a re-clicked forum must show its topics again.
                    if let Some(sidebar) = utils::ancestor::<_, ui::Sidebar>(obj) {
                        sidebar.sync_topics_page();
                    }
                }
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct ChatList(ObjectSubclass<imp::ChatList>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for ChatList {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatList {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// Has the cells drawn again between frames: for a page that is mapped
    /// where nothing is drawn, whose rows changed since (`folder_pager.rs`).
    pub(super) fn draw_ahead(&self) {
        if let Some(list) = self
            .imp()
            .scroller
            .child()
            .and_downcast::<super::canvas_list::CanvasList>()
        {
            list.draw_ahead();
        }
    }

    /// Whether a row has its swipe actions uncovered.
    pub(crate) fn has_open_row(&self) -> bool {
        self.imp()
            .open_row
            .upgrade()
            .is_some_and(|row| row.is_swipe_open())
    }

    /// Returns the swiped row, if any, to rest.
    pub(crate) fn close_open_row(&self) {
        let imp = self.imp();
        // Not the row under the finger.
        if matches!(&*imp.row_touch.borrow(), RowTouch::Dragging { .. }) {
            return;
        }
        if let Some(row) = imp.open_row.upgrade() {
            row.close_swipe(true);
        }
    }

    /// `row` uncovered its actions by other means than a touch here; only
    /// one row is open at a time.
    pub(crate) fn note_open_row(&self, row: &ui::SidebarRow) {
        let imp = self.imp();
        if let Some(open) = imp.open_row.upgrade().filter(|open| open != row) {
            open.close_swipe(true);
        }
        imp.open_row.set(Some(row));
    }
}
