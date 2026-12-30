use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::AdwDialogExt;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use crate::Application;
use crate::config;
use crate::model;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::types::MessageId;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/window.ui")]
    pub(crate) struct Window {
        pub(super) settings: utils::PaperPlaneSettings,
        #[template_child]
        pub(super) client_manager_view: TemplateChild<ui::ClientManagerView>,
        #[template_child]
        pub(super) media_viewer: TemplateChild<ui::MediaViewer>,
        /// Follows the activity gate for the online status.
        pub(super) activity: RefCell<Option<ui::activity::Subscription>>,
        /// The online status last derived for this window.
        pub(super) online: Cell<Option<bool>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "PaplWindow";
        type Type = super::Window;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.install_action("win.show-shortcuts", None, |window, _, _| {
                window.show_shortcuts();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for Window {
        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            // Devel profile
            if config::PROFILE == "Devel" {
                obj.add_css_class("devel");
            }

            // Load latest window state
            obj.load_window_size();

            // Hover effects follow a pointer only (the `touch` CSS class).
            ui::touch_mode::install(obj);

            // The session gives the window its phone classes when it knows
            // the layout (`Session::apply_adaptive_layout`), which is after
            // everything in the window was built and styled: adding a class
            // to the window then styles all of it once more. On a device
            // with a touch screen and no pointer the answer does not depend
            // on the layout, so they are set while the window is empty.
            if ui::touch_mode::is_touch_only(&gtk::prelude::WidgetExt::display(obj)) {
                for class in ["narrow", "low-gfx"] {
                    obj.add_css_class(class);
                }
            }

            // "Online" needs more than the focus: a suspended window (covered,
            // or behind the lock screen) is not looked at. The gate also
            // reports a locked or idle session, which changes no property of
            // the window.
            obj.connect_suspended_notify(|obj| obj.sync_online());
            let subscription = ui::activity::connect_changed(clone!(
                #[weak]
                obj,
                move || obj.sync_online()
            ));
            self.activity.replace(Some(subscription));
        }

        fn dispose(&self) {
            self.activity.take();
        }
    }

    impl WidgetImpl for Window {}

    impl WindowImpl for Window {
        // Save window state on delete event
        fn close_request(&self) -> glib::Propagation {
            let obj = self.obj();

            if let Err(err) = obj.save_window_size() {
                log::warn!("Failed to save window state, {err}");
            }

            // Drop this window's entries from the cross-window open-chat registry.
            if let Some(app) = obj.application().and_downcast::<Application>() {
                app.unregister_window(&obj);
            }

            // Pass close request on to the parent
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for Window {}
    impl AdwApplicationWindowImpl for Window {}

    #[gtk::template_callbacks]
    impl Window {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            if key == gdk::Key::w && modifier == gdk::ModifierType::CONTROL_MASK {
                self.obj().close();
            }

            if key == gdk::Key::Escape && modifier.is_empty() {
                let obj = self.obj();
                // An open media viewer swallows the key first; this is the
                // safety net for when focus escaped the overlay.
                if self.media_viewer.is_visible() {
                    self.media_viewer.close();
                    return glib::Propagation::Stop;
                }
                // The sidebar keeps Escape for itself (search, folder rail);
                // everywhere else it walks the chat ladder: selection, thread
                // back, close the chat.
                let focus_in_sidebar =
                    <gtk::Window as gtk::prelude::GtkWindowExt>::focus(obj.upcast_ref())
                        .is_some_and(|focus| utils::ancestor::<_, ui::Sidebar>(&focus).is_some());
                if !focus_in_sidebar
                    && let Some(session) = utils::descendant::<_, ui::Session>(&*obj)
                    && session.handle_escape()
                {
                    return glib::Propagation::Stop;
                }
            }

            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_notify_is_active(&self) {
            self.online
                .set(Some(ui::activity::window_online(&*self.obj())));
            self.obj().client_manager_view().set_active_client_online();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Window(ObjectSubclass<imp::Window>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager, gio::ActionGroup, gio::ActionMap;
}

impl Window {
    fn show_shortcuts(&self) {
        let builder = gtk::Builder::from_resource("/io/github/toxblh/strizh/ui/shortcuts.ui");
        let dialog = builder
            .object::<adw::Dialog>("shortcuts_dialog")
            .expect("shortcuts resource must contain an AdwShortcutsDialog");
        dialog.present(Some(self));
    }

    pub(crate) fn new(app: &Application) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    /// Wires this window's client-manager view to the shared manager and shows the
    /// requested initial account/chat. Must be called once, right after `new`.
    pub(crate) fn init_session(&self, initial: ui::InitialView) {
        let app = self.application().and_downcast::<Application>().unwrap();
        self.client_manager_view()
            .init(&app.client_manager(), initial);
    }

    pub(crate) fn select_chat(&self, client_id: ClientId, chat_id: ChatId) {
        self.client_manager_view().select_chat(client_id, chat_id);
    }

    /// As [`select_chat`], but lands inside a forum topic (and optionally a
    /// message within it): the route taken when a forum notification is
    /// activated. `message_id` 0 means "open the topic at its newest end".
    pub(crate) fn select_chat_open_topic(
        &self,
        client_id: ClientId,
        chat_id: ChatId,
        forum_topic_id: i32,
        message_id: MessageId,
    ) {
        self.client_manager_view().select_chat_open_topic(
            client_id,
            chat_id,
            forum_topic_id,
            message_id,
        );
    }

    /// Sends the online status again when what the activity gate knows
    /// changed it (the session got locked or idle, or came back).
    fn sync_online(&self) {
        let online = ui::activity::window_online(self);
        if self.imp().online.replace(Some(online)) != Some(online) {
            self.client_manager_view().set_active_client_online();
        }
    }

    pub(crate) fn client_manager_view(&self) -> &ui::ClientManagerView {
        &self.imp().client_manager_view
    }

    pub(crate) fn open_media_viewer(&self, message: &model::Message) {
        self.imp().media_viewer.open(message);
    }

    /// Opens the media viewer on photos that belong to no message (profile
    /// and chat photos), starting at `index`.
    pub(crate) fn open_photo_viewer(&self, photos: Vec<tdlib::types::Photo>, index: usize) {
        self.imp().media_viewer.open_photos(photos, index);
    }

    fn save_window_size(&self) -> Result<(), glib::BoolError> {
        let imp = self.imp();

        let (width, height) = self.default_size();
        imp.settings.set_int("window-width", width)?;
        imp.settings.set_int("window-height", height)?;

        imp.settings
            .set_boolean("is-maximized", self.is_maximized())?;

        Ok(())
    }

    fn load_window_size(&self) {
        let imp = self.imp();

        let width = imp.settings.int("window-width");
        let height = imp.settings.int("window-height");
        self.set_default_size(width, height);

        let is_maximized = imp.settings.boolean("is-maximized");
        if is_maximized {
            self.maximize();
        }
    }
}
