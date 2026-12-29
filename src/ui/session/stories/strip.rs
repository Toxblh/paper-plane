//! The stories strip above the chat list: a horizontal row of avatars with
//! story rings, "My Story" first. It hides itself while there is nothing to
//! show.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use super::StoryRing;
use super::StoryViewer;
use super::playback::ChatEntry;
use crate::i18n::gettext_f;
use crate::model;
use crate::model::StoryListKind;
use crate::utils;

const AVATAR_SIZE: i32 = 48;

/// What the stealth mode action does right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StealthState {
    /// Active for this many more seconds.
    Active(i64),
    /// Recently used: available again in this many seconds.
    Cooldown(i64),
    Available,
}

pub(crate) fn stealth_state(now: i64, active_until: i32, cooldown_until: i32) -> StealthState {
    let (active_until, cooldown_until) = (i64::from(active_until), i64::from(cooldown_until));
    if active_until > now {
        StealthState::Active(active_until - now)
    } else if cooldown_until > now {
        StealthState::Cooldown(cooldown_until - now)
    } else {
        StealthState::Available
    }
}

/// How many of a chat's stories count as read for the ring.
pub(crate) fn read_count(story_ids: &[i32], max_read_story_id: i32) -> u32 {
    story_ids
        .iter()
        .filter(|id| **id <= max_read_story_id)
        .count() as u32
}

mod cell {
    use super::*;

    mod imp {
        use super::*;

        #[derive(Debug, Default)]
        pub(crate) struct StoryCell {
            pub(super) ring: OnceCell<StoryRing>,
            pub(super) label: gtk::Label,
            /// The list item on show: a `model::ActiveStories`, or the
            /// current `model::User` for "My Story".
            pub(super) item: RefCell<Option<glib::Object>>,
            pub(super) active: RefCell<Option<(model::ActiveStories, Vec<glib::SignalHandlerId>)>>,
        }

        #[glib::object_subclass]
        impl ObjectSubclass for StoryCell {
            const NAME: &'static str = "PaplStoryCell";
            type Type = super::StoryCell;
            type ParentType = adw::Bin;

            fn class_init(klass: &mut Self::Class) {
                klass.set_css_name("storycell");
            }
        }

        impl ObjectImpl for StoryCell {
            fn constructed(&self) {
                self.parent_constructed();
                let ring = self.ring.get_or_init(|| StoryRing::new(AVATAR_SIZE));
                ring.set_halign(gtk::Align::Center);

                self.label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                self.label.set_max_width_chars(9);
                self.label.set_width_chars(9);
                self.label.set_justify(gtk::Justification::Center);
                self.label.add_css_class("caption");

                let content = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(2)
                    .build();
                content.append(ring);
                content.append(&self.label);
                self.obj().set_child(Some(&content));
            }

            fn dispose(&self) {
                self.obj().unbind();
            }
        }

        impl WidgetImpl for StoryCell {}
        impl BinImpl for StoryCell {}
    }

    glib::wrapper! {
        pub(crate) struct StoryCell(ObjectSubclass<imp::StoryCell>)
            @extends adw::Bin, gtk::Widget,
            @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
    }

    impl Default for StoryCell {
        fn default() -> Self {
            glib::Object::new()
        }
    }

    impl StoryCell {
        pub(crate) fn item(&self) -> Option<glib::Object> {
            self.imp().item.borrow().clone()
        }

        fn ring(&self) -> &StoryRing {
            self.imp().ring.get().unwrap()
        }

        fn watch(&self, active: Option<model::ActiveStories>) {
            let imp = self.imp();
            if let Some((old, handlers)) = imp.active.take() {
                for handler in handlers {
                    old.disconnect(handler);
                }
            }
            if let Some(active) = active {
                let handlers = ["story-count", "max-read-story-id", "is-for-close-friends"]
                    .into_iter()
                    .map(|property| {
                        active.connect_notify_local(
                            Some(property),
                            clone!(
                                #[weak(rename_to = obj)]
                                self,
                                move |_, _| obj.update_ring()
                            ),
                        )
                    })
                    .collect();
                imp.active.replace(Some((active, handlers)));
            }
            self.update_ring();
        }

        fn update_ring(&self) {
            let active = self
                .imp()
                .active
                .borrow()
                .as_ref()
                .map(|(active, _)| active.clone());
            match active {
                Some(active) => {
                    let ids = active.story_ids();
                    self.ring().set_stories(
                        ids.len() as u32,
                        read_count(&ids, active.max_read_story_id()),
                        active.is_for_close_friends(),
                    );
                }
                None => self.ring().set_stories(0, 0, false),
            }
        }

        pub(crate) fn bind(&self, item: &glib::Object) {
            let imp = self.imp();
            imp.item.replace(Some(item.clone()));

            if let Some(active) = item.downcast_ref::<model::ActiveStories>() {
                let chat = active.chat();
                // Like the reference: the first name for people, the title
                // for everything else.
                let title = match chat.chat_type() {
                    model::ChatType::Private(user) if !user.first_name().is_empty() => {
                        user.first_name()
                    }
                    _ => chat.title(),
                };
                imp.label.set_label(&title);
                self.set_tooltip_text(Some(&chat.title()));
                self.ring().set_item(Some(chat.upcast()));
                self.watch(Some(active.clone()));
            } else if let Some(me) = item.downcast_ref::<model::User>() {
                imp.label.set_label(&gettext("My Story"));
                let active = me
                    .session()
                    .and_then(|session| session.story_store().active_stories(me.id()));
                self.set_tooltip_text(Some(&if active.is_some() {
                    gettext("My Story")
                } else {
                    gettext("Post a Story")
                }));
                self.ring().set_item(Some(me.clone().upcast()));
                self.watch(active);
            }
        }

        pub(crate) fn unbind(&self) {
            self.imp().item.take();
            self.watch(None);
            if let Some(ring) = self.imp().ring.get() {
                ring.set_item(None);
            }
        }
    }
}

use cell::StoryCell;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::StoriesStrip)]
    pub(crate) struct StoriesStrip {
        #[property(get, set = Self::set_session, nullable, explicit_notify)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// Which story list is shown; the main one by default.
        #[property(get, set = Self::set_list_kind, explicit_notify, builder(StoryListKind::Main))]
        pub(super) list_kind: Cell<StoryListKind>,
        /// The sidebar is the whole window (one-pane layout): the strip is
        /// drawn with less padding.
        #[property(get, set = Self::set_compact, explicit_notify)]
        pub(super) compact: Cell<bool>,
        pub(super) scrolled: gtk::ScrolledWindow,
        pub(super) list_view: gtk::ListView,
        /// Holds the current user while "My Story" is shown.
        pub(super) own_store: OnceCell<gio::ListStore>,
        pub(super) own_has_stories: Cell<bool>,
        pub(super) list: RefCell<Option<(model::ActiveStoriesList, glib::SignalHandlerId)>>,
        pub(super) store: RefCell<Option<(model::StoryStore, Vec<glib::SignalHandlerId>)>>,
        pub(super) popover: RefCell<Option<gtk::PopoverMenu>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StoriesStrip {
        const NAME: &'static str = "PaplStoriesStrip";
        type Type = super::StoriesStrip;
        type ParentType = adw::Bin;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storiesstrip");

            let chat_id = Some(glib::VariantTy::INT64);
            klass.install_action("stories.open-chat", chat_id, |obj, _, param| {
                if let Some(chat_id) = param.and_then(|param| param.get::<i64>()) {
                    obj.open_chat(chat_id);
                }
            });
            klass.install_action("stories.hide", chat_id, |obj, _, param| {
                if let Some(chat_id) = param.and_then(|param| param.get::<i64>()) {
                    obj.move_to_list(chat_id, StoryListKind::Archive);
                }
            });
            klass.install_action("stories.unhide", chat_id, |obj, _, param| {
                if let Some(chat_id) = param.and_then(|param| param.get::<i64>()) {
                    obj.move_to_list(chat_id, StoryListKind::Main);
                }
            });
            klass.install_action("stories.stealth", None, |obj, _, _| obj.stealth_mode());
            klass.install_action("stories.show-hidden", None, |obj, _, _| obj.show_hidden());
            klass.install_action("stories.post", None, |obj, _, _| obj.post_story());
            klass.install_action("stories.archive", None, |obj, _, _| obj.show_archive());
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for StoriesStrip {
        fn constructed(&self) {
            self.parent_constructed();
            self.list_kind.set(StoryListKind::Main);
            self.obj().build();
        }

        fn dispose(&self) {
            let obj = self.obj();
            obj.disconnect_model();
            if let Some(popover) = self.popover.take() {
                popover.unparent();
            }
        }
    }

    impl WidgetImpl for StoriesStrip {}
    impl BinImpl for StoriesStrip {}

    impl StoriesStrip {
        fn set_session(&self, session: Option<&model::ClientStateSession>) {
            let obj = self.obj();
            if obj.session().as_ref() == session {
                return;
            }
            self.session.set(session);
            obj.rebuild();
            obj.notify_session();
        }

        fn set_list_kind(&self, kind: StoryListKind) {
            let obj = self.obj();
            if self.list_kind.replace(kind) == kind {
                return;
            }
            obj.rebuild();
            obj.notify_list_kind();
        }

        fn set_compact(&self, compact: bool) {
            let obj = self.obj();
            if self.compact.replace(compact) == compact {
                return;
            }
            obj.update_visibility();
            obj.notify_compact();
        }
    }
}

glib::wrapper! {
    pub(crate) struct StoriesStrip(ObjectSubclass<imp::StoriesStrip>)
        @extends adw::Bin, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for StoriesStrip {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl StoriesStrip {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    fn own_store(&self) -> &gio::ListStore {
        self.imp()
            .own_store
            .get_or_init(gio::ListStore::new::<glib::Object>)
    }

    fn build(&self) {
        let imp = self.imp();

        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, item| {
                let item = item.downcast_ref::<gtk::ListItem>().unwrap();
                let cell = StoryCell::default();

                let menu_click = gtk::GestureClick::new();
                menu_click.set_button(gdk::BUTTON_SECONDARY);
                menu_click.connect_pressed(clone!(
                    #[weak]
                    obj,
                    #[weak]
                    cell,
                    move |gesture, _, x, y| {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        obj.show_menu(&cell, x, y);
                    }
                ));
                cell.add_controller(menu_click);

                // The same menu by a long press, for touchscreens; claimed,
                // so lifting the finger does not also open the story.
                let long_press = gtk::GestureLongPress::builder().touch_only(true).build();
                long_press.connect_pressed(clone!(
                    #[weak]
                    obj,
                    #[weak]
                    cell,
                    move |gesture, x, y| {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        obj.show_menu(&cell, x, y);
                    }
                ));
                cell.add_controller(long_press);
                item.set_child(Some(&cell));
            }
        ));
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            if let (Some(cell), Some(object)) =
                (item.child().and_downcast::<StoryCell>(), item.item())
            {
                cell.bind(&object);
            }
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(cell) = item.child().and_downcast::<StoryCell>() {
                cell.unbind();
            }
        });

        imp.list_view.set_orientation(gtk::Orientation::Horizontal);
        imp.list_view.set_factory(Some(&factory));
        imp.list_view.set_single_click_activate(true);
        imp.list_view.add_css_class("stories-strip");
        imp.list_view.connect_activate(clone!(
            #[weak(rename_to = obj)]
            self,
            move |list_view, position| {
                if let Some(item) = list_view.model().and_then(|model| model.item(position)) {
                    obj.activate_item(&item);
                }
            }
        ));

        imp.scrolled
            .set_policy(gtk::PolicyType::External, gtk::PolicyType::Never);
        imp.scrolled.set_propagate_natural_height(true);
        imp.scrolled.set_child(Some(&imp.list_view));
        imp.scrolled.connect_edge_reached(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, position| {
                if position == gtk::PositionType::Right || position == gtk::PositionType::Left {
                    obj.load_more();
                }
            }
        ));

        // There is no scrollbar: the wheel scrolls the strip sideways.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.connect_scroll(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, _, dy| {
                let adjustment = obj.imp().scrolled.hadjustment();
                if adjustment.upper() <= adjustment.page_size() {
                    return glib::Propagation::Proceed;
                }
                adjustment.set_value(adjustment.value() + dy * 48.0);
                glib::Propagation::Stop
            }
        ));
        imp.scrolled.add_controller(scroll);

        self.set_child(Some(&imp.scrolled));
        self.set_visible(false);
    }

    fn disconnect_model(&self) {
        let imp = self.imp();
        if let Some((list, handler)) = imp.list.take() {
            list.disconnect(handler);
        }
        if let Some((store, handlers)) = imp.store.take() {
            for handler in handlers {
                store.disconnect(handler);
            }
        }
    }

    fn rebuild(&self) {
        let imp = self.imp();
        self.disconnect_model();
        self.own_store().remove_all();
        imp.own_has_stories.set(false);

        let kind = self.list_kind();
        let Some((session, list)) = self
            .session()
            .and_then(|session| Some((session.clone(), session.story_list(kind)?)))
        else {
            imp.list_view.set_model(gtk::SelectionModel::NONE);
            self.update_visibility();
            return;
        };

        // "My Story" is a cell of its own, so the current user's entry is
        // left out of the list part.
        let me = session.me_().id();
        let filter = gtk::CustomFilter::new(move |item| {
            item.downcast_ref::<model::ActiveStories>()
                .is_some_and(|active| active.chat_id() != me)
        });
        let others = gtk::FilterListModel::new(Some(list.clone()), Some(filter));
        let parts = gio::ListStore::new::<gio::ListModel>();
        parts.append(self.own_store());
        parts.append(&others);
        let flat = gtk::FlattenListModel::new(Some(parts));
        flat.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| obj.update_visibility()
        ));
        imp.list_view
            .set_model(Some(&gtk::NoSelection::new(Some(flat))));

        let handler = list.connect_items_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, _, _, _| obj.sync_own()
        ));
        imp.list.replace(Some((list.clone(), handler)));

        let store = session.story_store();
        let mut handlers = vec![store.connect_active_stories_changed(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_, chat_id| {
                if chat_id == me {
                    obj.sync_own();
                }
            }
        ))];
        if kind == StoryListKind::Main {
            // One strip per session reports the outcome of posting.
            handlers.push(store.connect_story_post_failed(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, reason| utils::show_toast(&obj, reason)
            )));
            handlers.push(store.connect_story_post_succeeded(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_, _, _, _| utils::show_toast(&obj, gettext("Story posted"))
            )));
        }
        imp.store.replace(Some((store, handlers)));

        self.sync_own();
        list.load_more();
    }

    /// Shows or drops the "My Story" cell: it is there (in the main list)
    /// whenever anyone has stories, and rebinds when own stories appear or
    /// go away.
    fn sync_own(&self) {
        let imp = self.imp();
        let own_store = self.own_store();
        let Some(session) = self.session() else {
            return;
        };
        let me = session.me_();
        let own_has_stories = session.story_store().active_stories(me.id()).is_some();
        let others = imp.list.borrow().as_ref().is_some_and(|(list, _)| {
            (0..list.n_items())
                .filter_map(|i| list.item(i).and_downcast::<model::ActiveStories>())
                .any(|active| active.chat_id() != me.id())
        });
        let wanted = self.list_kind() == StoryListKind::Main && (own_has_stories || others);

        let shown = own_store.n_items() > 0;
        let flipped = imp.own_has_stories.replace(own_has_stories) != own_has_stories;
        if wanted && (!shown || flipped) {
            own_store.splice(0, own_store.n_items(), &[me.upcast::<glib::Object>()]);
        } else if !wanted && shown {
            own_store.remove_all();
        }
        self.update_visibility();
    }

    fn update_visibility(&self) {
        let imp = self.imp();
        let has_items = imp
            .list_view
            .model()
            .is_some_and(|model| model.n_items() > 0);
        // The one-pane (phone) sidebar keeps the strip, a little tighter:
        // without it "My Story" and the stories of chats further down the
        // list have no entry point.
        if self.compact() {
            self.add_css_class("compact");
        } else {
            self.remove_css_class("compact");
        }
        self.set_visible(has_items);
    }

    fn load_more(&self) {
        if let Some((list, _)) = self.imp().list.borrow().as_ref() {
            list.load_more();
        }
    }

    /// The viewer sequence of the strip, in display order, and the index
    /// of `chat_id` in it.
    fn sequence(&self, chat_id: i64) -> (Vec<ChatEntry>, usize) {
        let mut entries = Vec::new();
        let Some(model) = self.imp().list_view.model() else {
            return (entries, 0);
        };
        for item in (0..model.n_items()).filter_map(|i| model.item(i)) {
            let active = match item.downcast::<model::ActiveStories>() {
                Ok(active) => Some(active),
                Err(item) => item.downcast_ref::<model::User>().and_then(|me| {
                    me.session()
                        .and_then(|session| session.story_store().active_stories(me.id()))
                }),
            };
            if let Some(entry) = active.as_ref().and_then(super::active_entry) {
                entries.push(entry);
            }
        }
        let index = entries
            .iter()
            .position(|entry| entry.chat_id == chat_id)
            .unwrap_or(0);
        (entries, index)
    }

    fn activate_item(&self, item: &glib::Object) {
        let Some(session) = self.session() else {
            return;
        };
        let chat_id = if let Some(active) = item.downcast_ref::<model::ActiveStories>() {
            active.chat_id()
        } else if let Some(me) = item.downcast_ref::<model::User>() {
            if session.story_store().active_stories(me.id()).is_none() {
                self.post_story();
                return;
            }
            me.id()
        } else {
            return;
        };
        let (entries, index) = self.sequence(chat_id);
        if entries.get(index).is_some_and(|entry| entry.chat_id == chat_id) {
            StoryViewer::present_sequence(self, &session, entries, index);
        }
    }

    fn show_menu(&self, cell: &StoryCell, x: f64, y: f64) {
        let imp = self.imp();
        let Some(item) = cell.item() else {
            return;
        };

        let menu = gio::Menu::new();
        let section = gio::Menu::new();
        if let Some(active) = item.downcast_ref::<model::ActiveStories>() {
            let target = active.chat_id().to_variant();
            let open = gio::MenuItem::new(Some(&gettext("Open Chat")), None);
            open.set_action_and_target_value(Some("stories.open-chat"), Some(&target));
            section.append_item(&open);
            match active.list() {
                StoryListKind::Main => {
                    let hide = gio::MenuItem::new(Some(&gettext("Hide Stories")), None);
                    hide.set_action_and_target_value(Some("stories.hide"), Some(&target));
                    section.append_item(&hide);
                }
                StoryListKind::Archive => {
                    let unhide = gio::MenuItem::new(Some(&gettext("Unhide Stories")), None);
                    unhide.set_action_and_target_value(Some("stories.unhide"), Some(&target));
                    section.append_item(&unhide);
                }
                StoryListKind::None => {}
            }
        } else {
            section.append(Some(&gettext("Post a Story")), Some("stories.post"));
            section.append(Some(&gettext("My Stories")), Some("stories.archive"));
        }
        menu.append_section(None, &section);

        let section = gio::Menu::new();
        section.append(Some(&gettext("Stealth Mode")), Some("stories.stealth"));
        if self.list_kind() == StoryListKind::Main {
            section.append(Some(&gettext("Hidden Stories")), Some("stories.show-hidden"));
        }
        menu.append_section(None, &section);

        if let Some(old) = imp.popover.take() {
            old.unparent();
        }
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(cell);
        popover.set_has_arrow(false);
        popover.set_halign(gtk::Align::Start);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.popup();
        imp.popover.replace(Some(popover));
    }

    fn open_chat(&self, chat_id: i64) {
        let Some(model) = self.session() else {
            return;
        };
        if let Some(session) = super::ui_session_for(self, &model) {
            // Inside the "Hidden Stories" dialog: close it first.
            if let Some(dialog) = utils::ancestor::<_, adw::Dialog>(self) {
                dialog.close();
            }
            session.select_chat(chat_id);
        }
    }

    fn move_to_list(&self, chat_id: i64, kind: StoryListKind) {
        let (Some(session), Some(td_list)) = (self.session(), kind.to_td()) else {
            return;
        };
        let client_id = session.client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                match tdlib::functions::set_chat_active_stories_list(chat_id, td_list, client_id)
                    .await
                {
                    Ok(()) => utils::show_toast(
                        &obj,
                        match kind {
                            StoryListKind::Archive => gettext("Stories moved to Hidden Stories"),
                            _ => gettext("Stories are shown in the chat list again"),
                        },
                    ),
                    Err(e) => {
                        log::warn!("Failed to move stories to another list: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }

    fn stealth_mode(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let store = session.story_store();
        let now = glib::DateTime::now_utc().map_or(0, |now| now.to_unix());
        let minutes = |seconds: i64| ((seconds + 59) / 60).to_string();
        match stealth_state(
            now,
            store.stealth_active_until(),
            store.stealth_cooldown_until(),
        ) {
            StealthState::Active(left) => utils::show_toast(
                self,
                gettext_f(
                    "Stealth mode is on for {num} more min",
                    &[("num", &minutes(left))],
                ),
            ),
            StealthState::Cooldown(left) => utils::show_toast(
                self,
                gettext_f(
                    "Stealth mode can be turned on again in {num} min",
                    &[("num", &minutes(left))],
                ),
            ),
            StealthState::Available => {
                let client_id = session.client_().id();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let dialog = adw::AlertDialog::builder()
                            .heading(gettext("Stealth Mode"))
                            .body(gettext(
                                "Hides the stories you viewed recently and the ones you open next from their viewer lists. Needs Telegram Premium.",
                            ))
                            .build();
                        dialog.add_responses(&[
                            ("cancel", &gettext("_Cancel")),
                            ("enable", &gettext("_Turn On")),
                        ]);
                        dialog.set_response_appearance("enable", adw::ResponseAppearance::Suggested);
                        dialog.set_close_response("cancel");
                        if dialog.choose_future(Some(&obj)).await != "enable" {
                            return;
                        }
                        match tdlib::functions::activate_story_stealth_mode(client_id).await {
                            Ok(()) => utils::show_toast(&obj, gettext("Stealth mode is on")),
                            Err(e) => {
                                log::warn!("Failed to activate stealth mode: {e:?}");
                                utils::show_toast(&obj, e.message);
                            }
                        }
                    }
                ));
            }
        }
    }

    /// The archive story list ("hidden" chats) in a dialog of its own.
    fn show_hidden(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let strip = Self::new();
        strip.set_list_kind(StoryListKind::Archive);
        strip.set_session(Some(&session));
        strip.set_valign(gtk::Align::Start);

        let empty = adw::StatusPage::builder()
            .icon_name("view-conceal-symbolic")
            .title(gettext("No Hidden Stories"))
            .description(gettext(
                "Stories hidden with “Hide Stories” are collected here.",
            ))
            .build();
        empty.add_css_class("compact");
        strip
            .bind_property("visible", &empty, "visible")
            .invert_boolean()
            .sync_create()
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .margin_top(12)
            .margin_bottom(12)
            .build();
        content.append(&strip);
        content.append(&empty);

        let toolbar_view = adw::ToolbarView::new();
        toolbar_view.add_top_bar(&adw::HeaderBar::new());
        toolbar_view.set_content(Some(&content));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&toolbar_view));
        let dialog = adw::Dialog::builder()
            .title(gettext("Hidden Stories"))
            .content_width(420)
            .child(&toasts)
            .build();
        dialog.present(Some(self));
    }

    fn post_story(&self) {
        if let Some(session) = self
            .session()
            .and_then(|model| super::ui_session_for(self, &model))
        {
            super::present_post_story(&session);
        }
    }

    fn show_archive(&self) {
        if let Some(session) = self
            .session()
            .and_then(|model| super::ui_session_for(self, &model))
        {
            super::present_archive(&session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stealth_states() {
        assert_eq!(stealth_state(100, 0, 0), StealthState::Available);
        assert_eq!(stealth_state(100, 160, 500), StealthState::Active(60));
        assert_eq!(stealth_state(100, 90, 500), StealthState::Cooldown(400));
        assert_eq!(stealth_state(100, 90, 100), StealthState::Available);
    }

    #[test]
    fn ring_read_count() {
        assert_eq!(read_count(&[3, 5, 8], 0), 0);
        assert_eq!(read_count(&[3, 5, 8], 5), 2);
        assert_eq!(read_count(&[3, 5, 8], 99), 3);
        assert_eq!(read_count(&[], 99), 0);
    }
}
