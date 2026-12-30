use std::cell::Cell;
use std::cell::OnceCell;

use glib::Properties;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::graphene;
use gtk::gsk;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::super::swipe::lerp_span;
use crate::model;
use crate::ui;

/// Thickness of the line under (beside, in the rail) the active tab.
const INDICATOR_THICKNESS: i32 = 3;
/// How much shorter than its tab the line is, at each end.
const INDICATOR_INSET: f64 = 10.0;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties, CompositeTemplate)]
    #[properties(wrapper_type = super::Bar)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/sidebar/chat_folder/bar.ui")]
    pub(crate) struct Bar {
        pub(super) vertical: Cell<bool>,
        /// Whether the startup auto-selection of the first folder has been
        /// claimed (by the folder list arriving, or by the user clicking).
        pub(super) first_folder_claimed: Cell<bool>,
        /// Whether the folder list's `items-changed` watch is connected.
        pub(super) folder_watch_wired: Cell<bool>,
        #[property(get, set)]
        pub(super) chat_folder_list: glib::WeakRef<model::ChatFolderList>,
        #[property(get, set)]
        pub(super) selected_chat_list: glib::WeakRef<model::ChatList>,
        /// The folder a swipe is bringing in and how far it is, 0 to 1: the
        /// indicator sits that far between the active tab and this one.
        pub(super) peek: glib::WeakRef<model::ChatList>,
        pub(super) peek_progress: Cell<f64>,
        /// The accent line marking the active tab. A child of the bar, not
        /// of a tab, so that it can travel between tabs.
        pub(super) indicator: OnceCell<gtk::Widget>,
        #[template_child]
        pub(super) scrolled_window: TemplateChild<gtk::ScrolledWindow>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
        #[template_child]
        pub(super) selection: TemplateChild<ui::SidebarChatFolderSelection>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Bar {
        const NAME: &'static str = "PaplSidebarChatFolderBar";
        type Type = super::Bar;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("chatfolderbar");
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Bar {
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

            let indicator = adw::Bin::builder()
                .css_classes(["folder-indicator"])
                .can_target(false)
                .build();
            indicator.set_parent(obj);
            self.indicator.set(indicator.upcast()).unwrap();

            // The indicator follows its tab: when the strip scrolls, when
            // tabs come, go or change size, and when the selection moves.
            for adjustment in [
                self.scrolled_window.hadjustment(),
                self.scrolled_window.vadjustment(),
            ] {
                adjustment.connect_value_changed(clone!(
                    #[weak]
                    obj,
                    move |_| obj.queue_allocate()
                ));
                adjustment.connect_changed(clone!(
                    #[weak]
                    obj,
                    move |_| obj.queue_allocate()
                ));
            }
            self.selection.connect_selection_changed(clone!(
                #[weak]
                obj,
                move |_, _, _| obj.queue_allocate()
            ));
            self.selection.connect_items_changed(clone!(
                #[weak]
                obj,
                move |_, _, _, _| obj.queue_allocate()
            ));
        }

        fn dispose(&self) {
            if let Some(indicator) = self.indicator.get() {
                indicator.unparent();
            }
            self.dispose_template();
        }
    }

    impl WidgetImpl for Bar {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.scrolled_window.request_mode()
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.scrolled_window.measure(orientation, for_size)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.scrolled_window.allocate(width, height, baseline, None);

            let Some(indicator) = self.indicator.get() else {
                return;
            };
            // Tabs are placed by now, so their bounds are this frame's.
            let span = self.indicator_span();
            indicator.set_child_visible(span.is_some());
            let Some((start, length)) = span else {
                return;
            };
            let (start, length) = (start.round() as i32, (length.round() as i32).max(1));
            let (x, y, w, h) = if self.vertical.get() {
                let x = if self.obj().direction() == gtk::TextDirection::Rtl {
                    width - INDICATOR_THICKNESS
                } else {
                    0
                };
                (x, start, INDICATOR_THICKNESS, length)
            } else {
                (start, height - INDICATOR_THICKNESS, length, INDICATOR_THICKNESS)
            };
            // Measured so that GTK accepts the allocation.
            let _ = indicator.measure(gtk::Orientation::Horizontal, -1);
            let transform =
                gsk::Transform::new().translate(&graphene::Point::new(x as f32, y as f32));
            indicator.allocate(w, h, -1, Some(transform));
        }
    }

    impl Bar {
        /// The (start, length) of `list`'s tab along the bar, less the
        /// inset; `None` while the tab has no widget (scrolled far away).
        fn tab_span(&self, list: &model::ChatList) -> Option<(f64, f64)> {
            let obj = self.obj();
            let mut item = self.list_view.first_child();
            while let Some(widget) = item {
                item = widget.next_sibling();
                let is_tab = widget
                    .first_child()
                    .and_downcast::<ui::SidebarChatFolderRow>()
                    .is_some_and(|row| row.chat_list().as_ref() == Some(list));
                if !is_tab || !widget.is_child_visible() {
                    continue;
                }
                let bounds = widget.compute_bounds(&*obj)?;
                let (start, length) = if self.vertical.get() {
                    (f64::from(bounds.y()), f64::from(bounds.height()))
                } else {
                    (f64::from(bounds.x()), f64::from(bounds.width()))
                };
                let inset = INDICATOR_INSET.min(length / 4.0);
                return Some((start + inset, length - 2.0 * inset));
            }
            None
        }

        fn indicator_span(&self) -> Option<(f64, f64)> {
            let active = self.tab_span(&self.obj().selected_chat_list()?)?;
            let progress = self.peek_progress.get();
            match self.peek.upgrade().and_then(|peek| self.tab_span(&peek)) {
                Some(peek) if progress > 0.0 => Some(lerp_span(active, peek, progress)),
                _ => Some(active),
            }
        }

        /// Scrolls the strip so that the active tab is on it, unless it
        /// already is: the strip does not move without need.
        fn reveal_selected_tab(&self) {
            let obj = self.obj();
            let Some(list) = obj.selected_chat_list() else {
                return;
            };
            let extent = f64::from(if self.vertical.get() {
                obj.height()
            } else {
                obj.width()
            });
            let on_strip = self.tab_span(&list).is_some_and(|(start, length)| {
                start - INDICATOR_INSET >= 0.0 && start + length + INDICATOR_INSET <= extent
            });
            // Before the first layout there is nothing to scroll (and the
            // first folders are at the start of the strip anyway).
            if !on_strip
                && extent > 0.0
                && let Some(position) = obj
                    .chat_folder_list()
                    .and_then(|folders| folders.position_of(&list))
            {
                self.list_view
                    .scroll_to(position, gtk::ListScrollFlags::NONE, None);
            }
            obj.queue_allocate();
        }
    }

    #[gtk::template_callbacks]
    impl Bar {
        #[template_callback]
        fn on_notify_chat_folder_list(&self) {
            let Some(folder_list) = self.obj().chat_folder_list() else {
                return;
            };

            // At startup the folder list is still empty (it only holds "All
            // Chats"), so selecting position 0 there is not the user's ask:
            // they want the first folder. Watch for the real list arriving
            // from `updateChatFolders` and claim the first folder once —
            // unless the user picked something in the meantime.
            if !self.folder_watch_wired.replace(true) {
                folder_list.connect_items_changed(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |list, _, _, _| obj.auto_select_first_folder(list),
                ));
            }

            self.auto_select_first_folder(&folder_list);
            if folder_list.n_items() == 1 {
                // No folders (yet): "All Chats" is the only choice.
                self.selection.select_item(0, true);
            }
        }

        /// Selects the first folder (skipping "All Chats" wherever the user
        /// parked it) once per session, on the folder list's first real
        /// content; a user click on the bar takes precedence.
        fn auto_select_first_folder(&self, list: &model::ChatFolderList) {
            if self.first_folder_claimed.get() || list.n_items() < 2 {
                return;
            }
            self.first_folder_claimed.set(true);
            let first = if list.main_chat_list_position() == 0 {
                1
            } else {
                0
            };
            self.selection.select_item(first, true);
        }

        #[template_callback]
        fn on_notify_selected_chat_list(&self) {
            if self.obj().selected_chat_list().is_none() {
                self.on_notify_chat_folder_list();
            }
            // Whichever way the folder changed (tap, swipe, start-up), its
            // tab must be on screen: it says where the user is.
            self.reveal_selected_tab();
        }

        #[template_callback]
        fn on_scroll_vertical(
            &self,
            _dx: f64,
            dy: f64,
            _scroll: gtk::EventControllerScroll,
        ) -> glib::Propagation {
            // A vertical rail scrolls natively; only the horizontal bar remaps the
            // wheel onto its horizontal adjustment.
            if self.vertical.get() {
                return glib::Propagation::Proceed;
            }
            let adj = self.scrolled_window.hadjustment();
            adj.set_value(adj.value() + dy * 25.0);

            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_gesture_click_button_3_pressed(gesture_click: &gtk::GestureClick) {
            gesture_click.set_state(gtk::EventSequenceState::Claimed);
        }

        #[template_callback]
        fn on_list_view_activated(&self, position: u32) {
            // A real activation (click/keyboard) is the user's choice: the
            // startup auto-selection must not override it later.
            self.first_folder_claimed.set(true);
            self.selection.select_item(position, true);
        }

        #[template_callback]
        fn on_signal_list_item_factory_bind(&self, list_item: &glib::Object) {
            let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
            list_item.set_selectable(false);

            let chat_list = list_item.item().and_downcast::<model::ChatList>().unwrap();

            list_item.set_child(Some(&ui::SidebarChatFolderRow::new(
                &self.obj(),
                &chat_list,
            )));
        }

        #[template_callback]
        fn on_signal_list_item_factory_unbind(&self, list_item: &glib::Object) {
            list_item
                .downcast_ref::<gtk::ListItem>()
                .unwrap()
                .set_child(gtk::Widget::NONE);
        }
    }
}

glib::wrapper! {
    pub(crate) struct Bar(ObjectSubclass<imp::Bar>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Bar {
    /// Whether the bar is laid out as a vertical rail (versus a horizontal tab strip).
    pub(crate) fn is_vertical(&self) -> bool {
        self.imp().vertical.get()
    }

    /// Switches the folder bar between a horizontal tab strip (default) and a vertical
    /// rail (for the far-left folder layout).
    pub(crate) fn set_vertical(&self, vertical: bool) {
        let imp = self.imp();
        imp.vertical.set(vertical);

        {
            let list_view = imp.list_view.get();
            list_view.set_orientation(if vertical {
                gtk::Orientation::Vertical
            } else {
                gtk::Orientation::Horizontal
            });
            if vertical {
                list_view.remove_css_class("navigation-tabbar");
            } else {
                list_view.add_css_class("navigation-tabbar");
            }
        }

        if vertical {
            imp.scrolled_window
                .set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
            imp.scrolled_window.set_propagate_natural_width(true);
            imp.scrolled_window.set_propagate_natural_height(false);
            self.add_css_class("vertical");
        } else {
            imp.scrolled_window
                .set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
            imp.scrolled_window.set_propagate_natural_width(false);
            imp.scrolled_window.set_propagate_natural_height(true);
            self.remove_css_class("vertical");
        }
        self.queue_allocate();
    }

    /// Places the tab indicator `progress` (0 to 1) of the way from the
    /// active tab to `list`'s: the folder a swipe is bringing in.
    pub(crate) fn set_peek(&self, list: Option<&model::ChatList>, progress: f64) {
        let imp = self.imp();
        imp.peek.set(list);
        imp.peek_progress.set(if list.is_some() { progress } else { 0.0 });
        self.queue_allocate();
    }
}
