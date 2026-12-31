use std::cell::OnceCell;
use std::cell::RefCell;
use std::collections::HashMap;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use crate::config;
use crate::model;
use crate::strings;
use crate::types::ChatId;
use crate::types::ClientId;
use crate::ui;
use crate::ui::InitialView;
use crate::utils;

/// How long a link received at startup waits for the window's account to
/// load: `OPEN_URI_ATTEMPTS` polls, `OPEN_URI_RETRY_INTERVAL` apart.
const OPEN_URI_ATTEMPTS: u32 = 60;
const OPEN_URI_RETRY_INTERVAL: std::time::Duration = std::time::Duration::from_millis(500);

/// The notifications TDLib considers active, by client and notification
/// group, so that TDLib can be told when the user has dealt with them.
#[derive(Debug, Default)]
pub(crate) struct NotificationTracker {
    /// `(client, group)` to the group's chat and its active notification ids.
    groups: HashMap<(ClientId, i32), (ChatId, std::collections::BTreeSet<i32>)>,
}

/// The active notifications of one group, as taken from the tracker.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TrackedGroup {
    pub(crate) group_id: i32,
    pub(crate) notification_ids: Vec<i32>,
}

impl TrackedGroup {
    /// The argument of `removeNotificationGroup`: everything up to the
    /// newest notification the user has seen.
    pub(crate) fn max_notification_id(&self) -> i32 {
        self.notification_ids.iter().copied().max().unwrap_or(0)
    }
}

impl NotificationTracker {
    /// Applies an `updateNotificationGroup`.
    pub(crate) fn apply(
        &mut self,
        client_id: ClientId,
        group_id: i32,
        chat_id: ChatId,
        added: impl IntoIterator<Item = i32>,
        removed: &[i32],
    ) {
        let key = (client_id, group_id);
        let (group_chat_id, ids) = self.groups.entry(key).or_default();
        *group_chat_id = chat_id;
        ids.extend(added);
        for id in removed {
            ids.remove(id);
        }
        if ids.is_empty() {
            self.groups.remove(&key);
        }
    }

    /// Takes the active groups of a chat: the user is looking at the chat
    /// now, so its notifications are done with.
    pub(crate) fn take_chat(&mut self, client_id: ClientId, chat_id: ChatId) -> Vec<TrackedGroup> {
        let keys: Vec<_> = self
            .groups
            .iter()
            .filter(|((client, _), (chat, _))| *client == client_id && *chat == chat_id)
            .map(|(key, _)| *key)
            .collect();
        let mut groups: Vec<_> = keys
            .into_iter()
            .filter_map(|key| {
                self.groups.remove(&key).map(|(_, ids)| TrackedGroup {
                    group_id: key.1,
                    notification_ids: ids.into_iter().collect(),
                })
            })
            .collect();
        groups.sort_by_key(|group| group.group_id);
        groups
    }
}

fn in_flatpak() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}

/// The arguments of the autostart entry: started at login the application
/// runs as a service, that is without opening a window.
fn background_command_line(in_flatpak: bool, executable: Option<&str>) -> Vec<String> {
    let executable = match executable {
        // The portal wraps the command in `flatpak run` itself.
        Some(executable) if !in_flatpak => executable,
        _ => "strizh",
    };
    vec![executable.to_owned(), "--gapplication-service".to_owned()]
}

/// Asks the desktop, through `org.freedesktop.portal.Background`, to let the
/// application run without a window and to start it at login (or to stop
/// doing so). Desktops without the portal just keep the process alive; the
/// request then fails, which is harmless.
async fn request_background(background: bool, autostart: bool) -> Result<(), glib::Error> {
    let connection = gio::bus_get_future(gio::BusType::Session).await?;

    let executable = std::env::current_exe().ok();
    let command_line = background_command_line(
        in_flatpak(),
        executable.as_deref().and_then(|path| path.to_str()),
    );

    let options = glib::VariantDict::new(None);
    options.insert_value(
        "reason",
        &gettext("Receive messages and show notifications while the window is closed")
            .to_variant(),
    );
    options.insert_value("autostart", &autostart.to_variant());
    options.insert_value("commandline", &command_line.to_variant());
    options.insert_value("dbus-activatable", &false.to_variant());
    // No parent window: the request must not depend on one being open.
    let parameters = glib::Variant::tuple_from_iter(["".to_variant(), options.end()]);

    log::debug!("Background portal request: background={background} autostart={autostart}");
    connection
        .call_future(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Background",
            "RequestBackground",
            Some(&parameters),
            None,
            gio::DBusCallFlags::NONE,
            -1,
        )
        .await
        .map(|_| ())
}

/// Handles a link while `client` is still logging in. TDLib can classify
/// links before authorization; only a login code and a proxy are useful at
/// that point.
async fn open_link_before_login(window: &ui::Window, client: &model::Client, link: String) {
    use tdlib::enums::InternalLinkType;

    let link_type = match tdlib::functions::get_internal_link_type(link, client.id()).await {
        Ok(link_type) => link_type,
        Err(e) => {
            utils::show_toast(window, e.message);
            return;
        }
    };
    match link_type {
        InternalLinkType::AuthenticationCode(data) => {
            let code_state = client
                .state()
                .and_downcast::<model::ClientStateAuth>()
                .and_then(|auth| auth.state())
                .and_downcast::<model::ClientStateAuthCode>();
            match code_state {
                Some(state) => {
                    if let Err(e) = state.send_code(data.code).await {
                        utils::show_toast(window, e.message);
                    }
                }
                None => utils::show_toast(
                    window,
                    gettext("Enter your phone number first, then open the link again"),
                ),
            }
        }
        InternalLinkType::Proxy(data) => match data.proxy {
            Some(proxy) => {
                let (kind, secret, username, password) = match proxy.r#type {
                    tdlib::enums::ProxyType::Mtproto(data) => (
                        utils::proxy_link::ProxyKindTag::Mtproto,
                        data.secret,
                        String::new(),
                        String::new(),
                    ),
                    tdlib::enums::ProxyType::Socks5(data) => (
                        utils::proxy_link::ProxyKindTag::Socks5,
                        String::new(),
                        data.username,
                        data.password,
                    ),
                    tdlib::enums::ProxyType::Http(data) => (
                        utils::proxy_link::ProxyKindTag::Http,
                        String::new(),
                        data.username,
                        data.password,
                    ),
                };
                let link = utils::proxy_link::ProxyLink {
                    server: proxy.server,
                    port: u16::try_from(proxy.port).unwrap_or_default(),
                    kind,
                    secret,
                    username,
                    password,
                    name: None,
                };
                ui::ProxyEditor::for_link(window.upcast_ref(), client, &link);
            }
            None => utils::show_toast(window, gettext("The proxy link is invalid")),
        },
        // Everything else needs a logged-in account; the full, per-variant
        // dispatcher is `ui::session::link_handler`.
        _ => utils::show_toast(window, gettext("Log in to open this link")),
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct Application {
        /// The single TDLib-backed client manager, shared by every window.
        pub(super) client_manager: OnceCell<model::ClientManager>,
        /// Which window currently displays a given chat, so a chat can't be opened in
        /// a second separate window. Updated as each window navigates.
        pub(super) open_chats: RefCell<HashMap<(ClientId, ChatId), glib::WeakRef<ui::Window>>>,
        /// The desktop notification of each ringing incoming call, by client
        /// and call, so it can be withdrawn the moment the call stops ringing.
        pub(super) call_notifications: RefCell<HashMap<(ClientId, i32), String>>,
        /// Kept alive for the change handlers of the two badge keys.
        pub(super) badge_settings: OnceCell<utils::PaperPlaneSettings>,
        /// The main chat lists whose unread counts are already watched.
        pub(super) watched_unread: RefCell<Vec<glib::WeakRef<model::ChatList>>>,
        /// The notifications TDLib has active, to remove them from TDLib
        /// once the user opened their chat from a notification.
        pub(super) notifications: RefCell<NotificationTracker>,
        /// Keeps the application running without a window ("run in
        /// background"); `None` when the setting is off.
        pub(super) background_hold: RefCell<Option<gio::ApplicationHoldGuard>>,
        /// Kept alive for the change handlers of the background keys.
        pub(super) background_settings: OnceCell<utils::PaperPlaneSettings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Application {
        const NAME: &'static str = "PaplApplication";
        type Type = super::Application;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for Application {}

    impl ApplicationImpl for Application {
        fn activate(&self) {
            log::debug!("GtkApplication<Application>::activate");

            let obj = self.obj();

            if let Some(window) = obj.existing_window() {
                window.present();
                return;
            }

            let window = ui::Window::new(&obj);
            window.init_session(InitialView::RestoreLast);
            window.present();
        }

        /// `tg:` and `t.me` links handed over by the desktop (the app is the
        /// `x-scheme-handler/tg` handler) or by a second invocation, which
        /// single-instance activation forwards here.
        fn open(&self, files: &[gio::File], _hint: &str) {
            log::debug!("GtkApplication<Application>::open");

            let obj = self.obj();
            obj.activate();
            for file in files {
                obj.open_uri(file.uri().to_string(), OPEN_URI_ATTEMPTS);
            }
        }

        fn startup(&self) {
            log::debug!("GtkApplication<Application>::startup");

            log::info!("Strizh ({})", config::APP_ID);
            log::info!("Version: {} ({})", config::VERSION, config::PROFILE);
            log::info!("Datadir: {}", config::PKGDATADIR);

            self.parent_startup();

            let obj = self.obj();

            // Before any window: the gate that tells widgets whether anybody
            // can see them, with the animation frame rate cap and cache budget.
            ui::activity::init();
            // The derived results on disk follow the storage settings.
            utils::derived_cache::init();
            utils::mem_cache::init();

            // Frame statistics in the log, when asked for (off: nothing runs).
            utils::frame_stats::init(&*obj);
            // Single long turns of the main loop, for judging one action.
            utils::frame_log::init(&*obj);
            // What the main thread does while the main loop stalls, likewise.
            utils::stall_stats::init(&*obj);

            // Set icons for shell
            gtk::Window::set_default_icon_name(config::APP_ID);

            // The single shared client manager owns the TDLib thread. It must be created
            // exactly once — a second one would spawn a second thread competing for the
            // global TDLib receive queue.
            let client_manager = model::ClientManager::default();
            client_manager.connect_update_notification_group(clone!(
                #[weak]
                obj,
                move |_, notification_group, session| {
                    obj.handle_notifications(notification_group, session);
                }
            ));
            // The unread count in the window title follows every account.
            client_manager.connect_client_logged_in(clone!(
                #[weak]
                obj,
                move |_, _| {
                    // The client's session state is set right after the signal.
                    glib::idle_add_local_once(clone!(
                        #[weak]
                        obj,
                        move || obj.watch_unread_counts()
                    ));
                }
            ));
            client_manager.connect_client_removed(clone!(
                #[weak]
                obj,
                move |_, _| {
                    glib::idle_add_local_once(clone!(
                        #[weak]
                        obj,
                        move || obj.update_unread_badge()
                    ));
                }
            ));
            self.client_manager
                .set(client_manager)
                .expect("Client manager already set.");
            let badge_settings = utils::PaperPlaneSettings::default();
            for key in ["badge-include-muted", "badge-count-messages"] {
                badge_settings.connect_changed(
                    Some(key),
                    clone!(
                        #[weak]
                        obj,
                        move |_, _| obj.update_unread_badge()
                    ),
                );
            }
            self.badge_settings.set(badge_settings).ok();

            obj.setup_gactions();
            ui::setup_app_settings(&*obj);
            obj.setup_session_actions();
            ui::Session::register_call_app_actions(&obj);
            obj.setup_accels();
            obj.load_color_scheme();
            obj.setup_automation();
            obj.setup_background();
            obj.setup_hidden_window_release();
        }

        fn shutdown(&self) {
            self.parent_shutdown();

            // Close the TDLib clients while libtdjson is still fully alive.
            // Exiting with live connections makes TDLib's static destructors
            // abort (CHECK in the session/pollable-fd teardown) or race the
            // receive thread, which is the intermittent crash on window close.
            if let Some(client_manager) = self.client_manager.get() {
                client_manager.shutdown();
            }
        }
    }

    impl GtkApplicationImpl for Application {}

    impl AdwApplicationImpl for Application {}
}

glib::wrapper! {
    pub(crate) struct Application(ObjectSubclass<imp::Application>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionMap, gio::ActionGroup;
}

impl Default for Application {
    fn default() -> Self {
        Self::new()
    }
}

impl Application {
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("application-id", config::APP_ID)
            .property("resource-base-path", "/io/github/toxblh/strizh/")
            .property("flags", gio::ApplicationFlags::HANDLES_OPEN)
            .build()
    }

    /// The first live application window, if any. Derived from `windows()` so it never
    /// dangles the way a cached handle would once its window closes.
    pub(crate) fn existing_window(&self) -> Option<ui::Window> {
        self.windows()
            .into_iter()
            .find_map(|window| window.downcast::<ui::Window>().ok())
    }

    /// A window to use as a last-resort target for actions that have no better one.
    /// While the application runs in the background there is none: one is opened,
    /// as on activation.
    pub(crate) fn main_window(&self) -> ui::Window {
        self.existing_window().unwrap_or_else(|| {
            let window = ui::Window::new(self);
            window.init_session(InitialView::RestoreLast);
            window.present();
            window
        })
    }

    pub(crate) fn client_manager(&self) -> model::ClientManager {
        self.imp().client_manager.get().unwrap().clone()
    }

    /// Opens `chat_id` (belonging to `client`) in a new separate window, unless it is
    /// already displayed in another window — in which case that window is raised and a
    /// toast is shown on `current`.
    pub(crate) fn open_chat_in_window(
        &self,
        client: &model::Client,
        chat_id: ChatId,
        current: &ui::Window,
    ) {
        if let Some(window) = self.window_showing_chat(client.id(), chat_id) {
            if window != *current {
                utils::show_toast(current, gettext("Chat is already open in another window"));
                window.present();
            }
            return;
        }
        self.present_window_for_chat(client, chat_id);
    }

    pub(crate) fn present_window_for_chat(&self, client: &model::Client, chat_id: ChatId) {
        let window = ui::Window::new(self);
        window.init_session(InitialView::Chat(client.clone(), chat_id));
        window.present();
    }

    pub(crate) fn present_window_for_account(&self, client: &model::Client) {
        let window = ui::Window::new(self);
        window.init_session(InitialView::Account(client.clone()));
        window.present();
    }

    /// Opens a window on a chat while the application runs in the background
    /// (a notification was activated and there is no window to show it in).
    fn present_window_from_background(
        &self,
        client_id: ClientId,
        chat_id: ChatId,
        message_id: i64,
        forum_topic_id: i32,
    ) {
        let client = self
            .client_manager()
            .sessions()
            .into_iter()
            .map(|session| session.client_())
            .find(|client| client.id() == client_id);
        let Some(client) = client else {
            // The account is gone or not logged in any more.
            self.activate();
            return;
        };
        let window = ui::Window::new(self);
        window.init_session(InitialView::Chat(client, chat_id));
        window.present();
        if forum_topic_id != 0 {
            // The session view of the new window is built by now or in
            // this main loop turn; the topic is opened right after.
            glib::idle_add_local_once(clone!(
                #[weak]
                window,
                move || {
                    window.select_chat_open_topic(client_id, chat_id, forum_topic_id, message_id);
                }
            ));
        }
    }

    /// A toplevel that is hidden but still realized keeps its surface and
    /// its frame clock, and GTK's layout callback on a hidden root never
    /// settles: the clock then runs at the display's refresh rate with
    /// nothing to draw (measured with GTK 4.24 on macOS: 120 frames a second
    /// for an empty hidden window, about 2 % of a core and 700 to 1000
    /// context switches a second). Dropping the surface ends that; the next
    /// `present` realizes the window again with all its widgets intact.
    fn setup_hidden_window_release(&self) {
        self.connect_window_added(|_, window| {
            window.connect_hide(|window| {
                // After the emission: `hide` is still unmapping the window.
                glib::idle_add_local_once(clone!(
                    #[weak]
                    window,
                    move || {
                        if !window.is_visible() && window.is_realized() {
                            WidgetExt::unrealize(&window);
                        }
                    }
                ));
            });
        });
    }

    /// "Run in background": with the `run-in-background` setting on, closing
    /// the last window leaves the application running so that messages and
    /// notifications keep arriving; activating it (the launcher, a
    /// notification) opens a window again and "Quit" (Ctrl+Q) really quits.
    ///
    /// In the background there is no window, hence no widget, no texture and
    /// no animation: what remains is TDLib (its threads and network
    /// connections, told `online = false`, with its own timers such as the
    /// keep-alive pings), the thread that waits for its updates, and the
    /// models that those updates keep current.
    fn setup_background(&self) {
        let settings = utils::PaperPlaneSettings::default();
        for key in ["run-in-background", "autostart"] {
            settings.connect_changed(
                Some(key),
                clone!(
                    #[weak(rename_to = app)]
                    self,
                    move |_, _| app.apply_background_settings(true)
                ),
            );
        }
        self.imp().background_settings.set(settings).ok();

        // The last window is gone: nobody is looking, whatever the window
        // reported while it was closing.
        self.connect_window_removed(|app, _| {
            if app.existing_window().is_none() && app.imp().background_hold.borrow().is_some() {
                log::info!("No window left: running in the background");
                app.set_all_offline();
            }
        });

        self.apply_background_settings(false);
    }

    /// Takes or drops the hold that keeps the application alive without a
    /// window, and tells the desktop (the Background portal) about it.
    /// `changed` is false at start-up, when a setting that is off needs no
    /// request.
    fn apply_background_settings(&self, changed: bool) {
        let imp = self.imp();
        let Some(settings) = imp.background_settings.get() else {
            return;
        };
        // The demo mode is for benchmarks and screenshots: its process must
        // end with its window.
        let background = settings.boolean("run-in-background") && !crate::demo::is_enabled();
        let autostart = background && settings.boolean("autostart");

        if background {
            if imp.background_hold.borrow().is_none() {
                let guard = self.hold();
                imp.background_hold.replace(Some(guard));
            }
        } else {
            // Without a window this ends the application.
            imp.background_hold.take();
        }

        // At start-up the portal is asked only for what it has to do: the
        // autostart entry, and inside Flatpak the permission to stay. A
        // changed setting is always passed on (it also removes the entry).
        if changed || autostart || (background && in_flatpak()) {
            utils::spawn(async move {
                if let Err(e) = request_background(background, autostart).await {
                    log::debug!("The Background portal did not take the request: {e}");
                }
            });
        }
    }

    /// Tells TDLib that the user is not looking at any account.
    fn set_all_offline(&self) {
        for session in self.client_manager().sessions() {
            let client = session.client_();
            utils::spawn(async move {
                client.set_online(false).await;
            });
        }
    }

    /// The window currently displaying `(client_id, chat_id)`, if any. Prunes the entry
    /// if the window has been destroyed.
    pub(crate) fn window_showing_chat(
        &self,
        client_id: ClientId,
        chat_id: ChatId,
    ) -> Option<ui::Window> {
        let mut open_chats = self.imp().open_chats.borrow_mut();
        let key = (client_id, chat_id);
        match open_chats.get(&key).and_then(glib::WeakRef::upgrade) {
            Some(window) => Some(window),
            None => {
                open_chats.remove(&key);
                None
            }
        }
    }

    /// Records that `window` moved from displaying `old` to displaying `new` (either may
    /// be `None`). Called whenever a window's open chat changes.
    pub(crate) fn set_window_chat(
        &self,
        window: &ui::Window,
        old: Option<(ClientId, ChatId)>,
        new: Option<(ClientId, ChatId)>,
    ) {
        let mut open_chats = self.imp().open_chats.borrow_mut();
        if let Some(old) = old {
            open_chats.remove(&old);
        }
        if let Some(new) = new {
            open_chats.insert(new, window.downgrade());
        }
    }

    /// Drops every registry entry pointing at `window` (called when it closes).
    pub(crate) fn unregister_window(&self, window: &ui::Window) {
        self.imp()
            .open_chats
            .borrow_mut()
            .retain(|_, w| w.upgrade().is_some_and(|w| &w != window));
    }

    fn setup_gactions(&self) {
        // Quit
        let action_quit = gio::SimpleAction::new("quit", None);
        action_quit.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                // Close every window first so each saves its state.
                for window in app.windows() {
                    window.close();
                }
                app.quit();
            }
        ));
        self.add_action(&action_quit);

        // About
        let action_about = gio::SimpleAction::new("about", None);
        action_about.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.show_about_dialog();
            }
        ));
        self.add_action(&action_about);

        // Select chat: (client, chat, message, forum topic) — 0s mean "none";
        // a forum notification carries its message and topic so activation
        // lands inside the topic window on that message.
        let action_select_chat =
            gio::SimpleAction::new("select-chat", Some(glib::VariantTy::new("(ixxi)").unwrap()));
        action_select_chat.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, data| {
                let (client_id, chat_id, message_id, forum_topic_id) = data.unwrap().get().unwrap();
                app.dismiss_chat_notifications(client_id, chat_id);
                // Prefer a window already showing this chat; otherwise the primary one.
                let Some(window) = app
                    .window_showing_chat(client_id, chat_id)
                    .or_else(|| app.existing_window())
                else {
                    // Running in the background, without a window.
                    app.present_window_from_background(
                        client_id,
                        chat_id,
                        message_id,
                        forum_topic_id,
                    );
                    return;
                };
                window.present();
                if forum_topic_id != 0 {
                    window.select_chat_open_topic(client_id, chat_id, forum_topic_id, message_id);
                } else {
                    window.select_chat(client_id, chat_id);
                }
            }
        ));
        self.add_action(&action_select_chat);

        // New login on production server
        let action_new_login_production_server =
            gio::SimpleAction::new("new-login-production-server", None);
        action_new_login_production_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.focused_window()
                    .client_manager_view()
                    .add_new_client(false);
            }
        ));
        self.add_action(&action_new_login_production_server);

        // New login on test server
        let action_new_login_test_server = gio::SimpleAction::new("new-login-test-server", None);
        action_new_login_test_server.connect_activate(clone!(
            #[weak(rename_to = app)]
            self,
            move |_, _| {
                app.focused_window()
                    .client_manager_view()
                    .add_new_client(true);
            }
        ));
        self.add_action(&action_new_login_test_server);
    }

    /// Keyboard navigation and link actions. They are application actions (not
    /// widget actions) so their accelerators work wherever the focus is; each
    /// one acts on the session shown in the focused window.
    fn setup_session_actions(&self) {
        fn add(
            app: &Application,
            name: &str,
            parameter_type: Option<&glib::VariantTy>,
            f: impl Fn(&ui::Session, Option<&glib::Variant>) + 'static,
        ) {
            let action = gio::SimpleAction::new(name, parameter_type);
            action.connect_activate(clone!(
                #[weak]
                app,
                move |_, parameter| {
                    if let Some(session) = app.focused_session() {
                        f(&session, parameter);
                    }
                }
            ));
            app.add_action(&action);
        }

        // Quick switcher: focus the chat search. Application accelerators
        // run before the focused widget sees the key, so while a message
        // entry has the focus this hands Ctrl+K over to it: there it is the
        // link shortcut, as in Telegram Desktop.
        add(self, "search-chats", None, |session, _| {
            match focused_message_entry(session) {
                Some(entry) => entry.show_link_popover(),
                None => session.begin_chats_search(),
            }
        });
        add(self, "previous-chat", None, |session, _| {
            session.select_adjacent_chat(false)
        });
        add(self, "next-chat", None, |session, _| {
            session.select_adjacent_chat(true)
        });
        // Folder by position in the folder bar (0-based).
        add(
            self,
            "select-folder",
            Some(glib::VariantTy::INT32),
            |session, parameter| {
                if let Some(index) = parameter.and_then(|parameter| parameter.get::<i32>())
                    && let Ok(index) = u32::try_from(index)
                {
                    session.select_folder(index);
                }
            },
        );
        // Likewise Ctrl+Shift+M: monospace in a focused message entry.
        add(self, "toggle-mute", None, |session, _| {
            match focused_message_entry(session) {
                Some(entry) => entry.toggle_code_format(),
                None => session.toggle_current_chat_mute(),
            }
        });
        // Open the Telegram link held by the clipboard.
        add(self, "paste-link", None, |session, _| session.paste_link());
        // Open a link given as the parameter (used by the automation bridge
        // and `gapplication action`).
        add(
            self,
            "open-link",
            Some(glib::VariantTy::STRING),
            |session, parameter| {
                if let Some(link) = parameter.and_then(|parameter| parameter.str())
                    && !session.open_link(link)
                {
                    utils::show_toast(session, gettext("This link can't be opened"));
                }
            },
        );
    }

    /// The session shown in the focused window, if its account is logged in.
    fn focused_session(&self) -> Option<ui::Session> {
        let window = self
            .active_window()
            .and_downcast::<ui::Window>()
            .or_else(|| self.existing_window())?;
        utils::descendant::<_, ui::Session>(&window)
    }

    /// Opens a link received from outside (see `open`). The window may still
    /// be starting up, so the link waits for the account's session or login
    /// page to exist, retrying up to `attempts` times.
    fn open_uri(&self, uri: String, attempts: u32) {
        let Some(link) = utils::tg_link::normalize(&uri) else {
            log::warn!("Ignoring an unsupported URI: {uri}");
            return;
        };

        if let Some(session) = self.focused_session() {
            session.open_telegram_link(link);
            return;
        }

        // No session: the account is not logged in (yet). A few links make
        // sense on the login page itself.
        let window = self.existing_window();
        let auth_client = window
            .as_ref()
            .and_then(|window| window.client_manager_view().active_client())
            .filter(|client| {
                client
                    .state()
                    .and_downcast::<model::ClientStateAuth>()
                    .is_some_and(|auth| auth.state().is_some())
            });
        if let (Some(window), Some(client)) = (window, auth_client) {
            utils::spawn(async move {
                open_link_before_login(&window, &client, link).await;
            });
            return;
        }

        if attempts == 0 {
            log::warn!("No session became available to open {link}");
            return;
        }
        glib::timeout_add_local_once(
            OPEN_URI_RETRY_INTERVAL,
            clone!(
                #[weak(rename_to = app)]
                self,
                move || app.open_uri(uri, attempts - 1)
            ),
        );
    }

    /// The currently focused window, or the primary one if none is focused.
    fn focused_window(&self) -> ui::Window {
        self.active_window()
            .and_downcast::<ui::Window>()
            .unwrap_or_else(|| self.main_window())
    }

    // Sets up keyboard shortcuts. `<primary>k` and `<primary><shift>m` are
    // shared with the message entry (see `focused_message_entry`).
    fn setup_accels(&self) {
        self.set_accels_for_action("app.quit", &["<primary>q"]);
        self.set_accels_for_action("win.show-shortcuts", &["<primary>question"]);

        // Chat list navigation (Telegram Desktop's bindings).
        self.set_accels_for_action("app.search-chats", &["<primary>k"]);
        self.set_accels_for_action("app.previous-chat", &["<alt>Up"]);
        self.set_accels_for_action("app.next-chat", &["<alt>Down"]);
        for number in 1..=9 {
            self.set_accels_for_action(
                &format!("app.select-folder({})", number - 1),
                &[&format!("<primary>{number}")],
            );
        }
        self.set_accels_for_action("app.toggle-mute", &["<primary><shift>m"]);
        self.set_accels_for_action("app.paste-link", &["<primary><shift>l"]);
    }

    fn load_color_scheme(&self) {
        let style_manager = adw::StyleManager::default();
        let settings = gio::Settings::new(config::APP_ID);
        match settings.string("color-scheme").as_ref() {
            "light" => style_manager.set_color_scheme(adw::ColorScheme::ForceLight),
            "dark" => style_manager.set_color_scheme(adw::ColorScheme::ForceDark),
            _ => style_manager.set_color_scheme(adw::ColorScheme::PreferLight),
        }
    }

    fn show_about_dialog(&self) {
        let about = adw::AboutDialog::builder()
            .application_name("Strizh")
            .application_icon(config::APP_ID)
            .version(config::VERSION)
            .website("https://github.com/Toxblh/paper-plane")
            .issue_url("https://github.com/Toxblh/paper-plane/issues")
            .developer_name(gettext("Strizh developers"))
            // Strizh is a fork: the upstream authors keep their copyright line.
            .copyright("© 2021–2023 Marco Melorio and the Paper Plane authors\n© 2026 Strizh contributors")
            .comments(gettext("Unofficial Telegram client. A fork of Paper Plane."))
            .license_type(gtk::License::Gpl30)
            .developers([
                "Karol Lademan https://github.com/karl0d",
                "Marco Melorio (orig. author) https://github.com/melix99",
                "Marcus Behrendt https://github.com/marhkb",
                "Nikolay Sinyov https://github.com/sprainbrains",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .designers([
                "Marco Melorio https://github.com/melix99",
                "Yuri Izmer https://github.com/yuraiz",
            ])
            .artists([
                "Mateus Santos https://github.com/swyknox",
                "noëlle https://github.com/jannuary",
            ])
            .build();

        about.add_acknowledgement_section(
            Some(&gettext("Sponsors")),
            &["Alisson Lauffer", "Jordan Maris"],
        );
        about.add_legal_section(
            "Maps",
            Some(&gettext(
                "<span size=\"small\">Map data by \
                <a href=\"https://www.openstreetmap.org\">OpenStreetMap</a> \
                and contributors</span>",
            )),
            gtk::License::Custom,
            Some(&gettext(
                "OpenStreetMap® is open data, licensed under the \
                <a href=\"https://opendatacommons.org/licenses/odbl\">\
                Open Data Commons Open Database License </a> (ODbL) by the \
                <a href=\"https://osmfoundation.org\">OpenStreetMap Foundation</a> (OSMF).",
            )),
        );

        about.present(Some(&self.focused_window()));
    }

    fn handle_notifications(
        &self,
        notification_group: model::BoxedUpdateNotificationGroup,
        session: &model::ClientStateSession,
    ) {
        // Respect the user's notifications preference.
        if !gio::Settings::new(config::APP_ID).boolean("notifications-enabled") {
            return;
        }

        let chat = session.chat(notification_group.0.chat_id);

        self.imp().notifications.borrow_mut().apply(
            session.client_().id(),
            notification_group.0.notification_group_id,
            notification_group.0.chat_id,
            notification_group
                .0
                .added_notifications
                .iter()
                .map(|notification| notification.id),
            &notification_group.0.removed_notification_ids,
        );

        for notification in notification_group.0.added_notifications {
            let notification_id = notification.id;
            // Where activation should land: (message, forum topic), 0 = none.
            let mut jump = (0i64, 0i32);

            let notification = match notification.r#type {
                tdlib::enums::NotificationType::NewMessage(data) => {
                    let message = chat.upsert_message(data.message);
                    jump = (message.id(), message.topic_forum_id().unwrap_or(0));
                    let mut body = strings::message_content(&message);

                    // Add the sender's name to the body if the chat is a group
                    if matches!(chat.chat_type(), model::ChatType::BasicGroup(_))
                        || matches!(chat.chat_type(), model::ChatType::Supergroup(s) if !s.is_channel())
                    {
                        let sender_name = strings::message_sender(&message.sender(), true);
                        body.insert_str(0, &(sender_name + ": "));
                    }

                    // In a forum, the topic joins the title. The name comes
                    // from the cached topic list (loaded while the forum's row
                    // is on screen); an unknown topic must not delay the
                    // notification for a server fetch.
                    // shortcut: first-ever forum notification may lack the
                    // topic name; every later one has it once the list lands.
                    let title = if chat.is_forum() {
                        let topic_name = message.topic_forum_id().and_then(|id| {
                            chat.try_forum_topic_list()
                                .and_then(|list| list.topic(id))
                                .map(|topic| topic.name())
                        });
                        strings::forum_notification_parts(
                            &chat.title(),
                            topic_name.as_deref(),
                            body.clone(),
                        )
                        .0
                    } else {
                        chat.title()
                    };

                    let notification = gio::Notification::new(&title);
                    notification.set_body(Some(&body));

                    Some(notification)
                }
                tdlib::enums::NotificationType::NewCall(data) => {
                    self.imp().call_notifications.borrow_mut().insert(
                        (session.client_().id(), data.call_id),
                        notification_id.to_string(),
                    );
                    Some(ui::Session::incoming_call_notification(
                        &chat.title(),
                        session.client_().id(),
                        data.call_id,
                    ))
                }
                _ => None,
            };

            if let Some(notification) = notification {
                notification.set_default_action_and_target_value(
                    "app.select-chat",
                    Some(&(session.client_().id(), chat.id(), jump.0, jump.1).to_variant()),
                );

                if let Some(avatar) = chat.avatar() {
                    let avatar_file = avatar.0.clone();
                    let client_id = session.client_().id();
                    let pool = utils::texture_cache::Pool::Avatars;
                    // The chat list usually shows this avatar: its texture is
                    // taken as it is. Otherwise the file is decoded on a
                    // worker, never here.
                    if let Some(texture) =
                        utils::texture_cache::cached_any_size(pool, client_id, avatar_file.id)
                    {
                        notification.set_icon(&texture);
                        self.send_notification(Some(&notification_id.to_string()), &notification);
                    } else {
                        if !avatar_file.local.is_downloading_completed {
                            // Shown at once; the avatar follows the download.
                            self.send_notification(
                                Some(&notification_id.to_string()),
                                &notification,
                            );
                        }
                        utils::spawn(clone!(
                            #[weak]
                            session,
                            #[weak(rename_to = app)]
                            self,
                            async move {
                                let path = if avatar_file.local.is_downloading_completed {
                                    Some(avatar_file.local.path)
                                } else {
                                    match session.download_file(avatar_file.id).await {
                                        Ok(file) => Some(file.local.path),
                                        Err(e) => {
                                            log::warn!("Failed to download an avatar: {e:?}");
                                            return;
                                        }
                                    }
                                };
                                let key = utils::texture_cache::TextureKey::fitted(
                                    client_id,
                                    avatar_file.id,
                                    None,
                                );
                                let texture = match path {
                                    Some(path) => {
                                        utils::texture_cache::load(pool, key, path).await
                                    }
                                    None => None,
                                };
                                if let Some(texture) = texture {
                                    notification.set_icon(&texture);
                                }
                                app.send_notification(
                                    Some(&notification_id.to_string()),
                                    &notification,
                                );
                            }
                        ));
                    }
                }
            }
        }

        for notification_id in notification_group.0.removed_notification_ids {
            let notification_id = notification_id.to_string();
            self.imp()
                .call_notifications
                .borrow_mut()
                .retain(|_, id| *id != notification_id);
            self.withdraw_notification(&notification_id);
        }
    }

    /// The user reacted to a notification of this chat: withdraws the chat's
    /// other desktop notifications and tells TDLib that the groups were
    /// seen, so it neither keeps them active nor shows them again.
    ///
    /// `GNotification` reports activation only; a notification swept away in
    /// the shell stays active in TDLib until its message is read.
    fn dismiss_chat_notifications(&self, client_id: ClientId, chat_id: ChatId) {
        let groups = self
            .imp()
            .notifications
            .borrow_mut()
            .take_chat(client_id, chat_id);
        for group in groups {
            for notification_id in &group.notification_ids {
                self.withdraw_notification(&notification_id.to_string());
            }
            let (group_id, max_notification_id) = (group.group_id, group.max_notification_id());
            utils::spawn(async move {
                if let Err(e) = tdlib::functions::remove_notification_group(
                    group_id,
                    max_notification_id,
                    client_id,
                )
                .await
                {
                    log::warn!("Failed to remove the notification group {group_id}: {e:?}");
                }
            });
        }
    }

    /// Connects the unread counts of every account not watched yet.
    fn watch_unread_counts(&self) {
        for session in self.client_manager().sessions() {
            let list = session.main_chat_list();
            let known = self
                .imp()
                .watched_unread
                .borrow()
                .iter()
                .any(|watched| watched.upgrade().as_ref() == Some(&list));
            if known {
                continue;
            }
            for property in [
                "unread-chat-count",
                "unread-unmuted-chat-count",
                "unread-message-count",
                "unread-unmuted-message-count",
            ] {
                list.connect_notify_local(
                    Some(property),
                    clone!(
                        #[weak(rename_to = app)]
                        self,
                        move |_, _| app.update_unread_badge()
                    ),
                );
            }
            let mut watched = self.imp().watched_unread.borrow_mut();
            watched.retain(|list| list.upgrade().is_some());
            watched.push(list.downgrade());
        }
        self.update_unread_badge();
    }

    /// Shows the unread count of all accounts in the title of the main
    /// windows ("(3) Strizh"), the place a desktop shows per window.
    /// What is counted follows `badge-include-muted` and
    /// `badge-count-messages`.
    fn update_unread_badge(&self) {
        let settings = utils::PaperPlaneSettings::default();
        let include_muted = settings.boolean("badge-include-muted");
        let count_messages = settings.boolean("badge-count-messages");
        let count: i32 = self
            .client_manager()
            .sessions()
            .iter()
            .map(|session| {
                session
                    .main_chat_list()
                    .badge_count(include_muted, count_messages)
            })
            .sum();
        let title = if count > 0 {
            format!("({count}) Strizh")
        } else {
            String::from("Strizh")
        };
        for window in self.windows() {
            if window.is::<ui::Window>() && window.title().as_deref() != Some(title.as_str()) {
                window.set_title(Some(&title));
            }
        }
    }

    /// Withdraws the notification of an incoming call that stopped ringing
    /// (answered, declined or over). TDLib removes its notification too, but
    /// only with the next notification group update.
    pub(crate) fn withdraw_call_notification(&self, client_id: ClientId, call_id: i32) {
        let notification_id = self
            .imp()
            .call_notifications
            .borrow_mut()
            .remove(&(client_id, call_id));
        if let Some(notification_id) = notification_id {
            self.withdraw_notification(&notification_id);
        }
    }
}

/// The message entry holding the keyboard focus in the window of `session`,
/// if any: the composer, or the caption entry of a dialog over it. Its
/// formatting shortcuts take precedence over the application accelerators
/// with the same keys.
fn focused_message_entry(session: &ui::Session) -> Option<ui::MessageEntry> {
    let focus = gtk::prelude::RootExt::focus(&session.root()?)?;
    utils::ancestor::<_, ui::MessageEntry>(&focus)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracker_follows_group_updates() {
        let mut tracker = NotificationTracker::default();
        tracker.apply(1, 10, 100, [1, 2, 3], &[]);
        tracker.apply(1, 10, 100, [4], &[1]);

        let groups = tracker.take_chat(1, 100);
        assert_eq!(
            groups,
            [TrackedGroup {
                group_id: 10,
                notification_ids: vec![2, 3, 4],
            }]
        );
        assert_eq!(groups[0].max_notification_id(), 4);
        // Taken once.
        assert!(tracker.take_chat(1, 100).is_empty());
    }

    #[test]
    fn autostart_runs_as_a_service() {
        assert_eq!(
            background_command_line(false, Some("/usr/bin/strizh")),
            ["/usr/bin/strizh", "--gapplication-service"]
        );
        // Inside Flatpak the path of the sandbox means nothing to the host.
        assert_eq!(
            background_command_line(true, Some("/app/bin/strizh")),
            ["strizh", "--gapplication-service"]
        );
        assert_eq!(
            background_command_line(false, None),
            ["strizh", "--gapplication-service"]
        );
    }

    #[test]
    fn tracker_forgets_emptied_groups() {
        let mut tracker = NotificationTracker::default();
        tracker.apply(1, 10, 100, [1, 2], &[]);
        tracker.apply(1, 10, 100, [], &[1, 2]);
        assert!(tracker.take_chat(1, 100).is_empty());
        // Removing from an unknown group leaves nothing behind either.
        tracker.apply(1, 11, 100, [], &[7]);
        assert!(tracker.take_chat(1, 100).is_empty());
    }

    #[test]
    fn tracker_separates_chats_and_clients() {
        let mut tracker = NotificationTracker::default();
        // A chat can have several groups (messages, mentions).
        tracker.apply(1, 10, 100, [1], &[]);
        tracker.apply(1, 11, 100, [2], &[]);
        tracker.apply(1, 12, 200, [3], &[]);
        tracker.apply(2, 10, 100, [4], &[]);

        let groups = tracker.take_chat(1, 100);
        assert_eq!(
            groups.iter().map(|group| group.group_id).collect::<Vec<_>>(),
            [10, 11]
        );
        assert_eq!(tracker.take_chat(1, 200).len(), 1);
        assert_eq!(tracker.take_chat(2, 100)[0].notification_ids, [4]);
    }
}
