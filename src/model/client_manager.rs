use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs;
use std::sync::OnceLock;
use std::time::Duration;
use std::time::Instant;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use gio::subclass::prelude::*;
use glib::clone;
use glib::subclass::Signal;
use gtk::gio;
use gtk::glib;
use gtk::prelude::*;
use indexmap::IndexMap;

use crate::APPLICATION_OPTS;
use crate::model;
use crate::types::ClientId;
use crate::utils;

/// How long TDLib updates are handled in a row before the main loop gets to
/// draw a frame, so bursts don't freeze the UI. A time, not a count: what an
/// update costs differs a hundredfold between updates and between devices.
const UPDATE_BATCH_BUDGET: Duration = Duration::from_millis(2);
/// Updates further apart than this are not a burst: the main loop had its
/// turn in between.
const UPDATE_BATCH_PAUSE: Duration = Duration::from_millis(1);

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct ClientManager {
        pub(super) clients: RefCell<IndexMap<ClientId, model::Client>>,
        pub(super) pending_updates: RefCell<PendingUpdates<tdlib::enums::Update>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ClientManager {
        const NAME: &'static str = "ClientManager";
        type Type = super::ClientManager;
        type Interfaces = (gio::ListModel,);
    }

    impl ObjectImpl for ClientManager {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("client-removed")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("client-logged-in")
                        .param_types([model::Client::static_type()])
                        .build(),
                    Signal::builder("update-notification-group")
                        .param_types([
                            model::BoxedUpdateNotificationGroup::static_type(),
                            model::ClientStateSession::static_type(),
                        ])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();

            let obj = &*self.obj();

            // ####################################################################################
            // # Start taking updates from tdlib.                                                 #
            // ####################################################################################
            obj.start_update_delivery();

            // ####################################################################################
            // # Load the sessions from the data directory.                                       #
            // ####################################################################################
            match analyze_data_dir() {
                Err(e) => panic!("Could not initialize data directory: {e}"),
                Ok(database_infos) => {
                    if database_infos.is_empty() {
                        obj.add_new_client(APPLICATION_OPTS.get().unwrap().test_dc);
                    } else {
                        let remove_if_auth = database_infos.len() > 1;
                        database_infos.into_iter().for_each(|database_info| {
                            obj.add_client(tdlib::create_client(), database_info, remove_if_auth);
                        });
                    }
                }
            }
        }
    }

    impl ListModelImpl for ClientManager {
        fn item_type(&self) -> glib::Type {
            model::Client::static_type()
        }

        fn n_items(&self) -> u32 {
            self.clients.borrow().len() as u32
        }

        fn item(&self, position: u32) -> Option<glib::Object> {
            self.clients
                .borrow()
                .get_index(position as usize)
                .map(|(_, client)| client.to_owned().upcast())
        }
    }
}

glib::wrapper! {
    pub(crate) struct ClientManager(ObjectSubclass<imp::ClientManager>) @implements gio::ListModel;
}

impl Default for ClientManager {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl ClientManager {
    /// Function that returns all currently logged in users.
    pub(crate) fn sessions(&self) -> Vec<model::ClientStateSession> {
        self.imp()
            .clients
            .borrow()
            .values()
            .cloned()
            .filter_map(|client| client.state())
            .filter_map(|client_state| client_state.downcast::<model::ClientStateSession>().ok())
            .collect()
    }

    /// Function that returns all currently logged in users.
    pub(crate) fn logged_in_users(&self) -> Vec<model::User> {
        self.sessions()
            .iter()
            .map(model::ClientStateSession::me_)
            .collect()
    }

    pub(crate) fn first_client(&self) -> Option<model::Client> {
        self.imp().clients.borrow().values().next().cloned()
    }

    pub(crate) fn client_by_directory_base_name(
        &self,
        directory_base_name: &str,
    ) -> Option<model::Client> {
        self.imp()
            .clients
            .borrow()
            .values()
            .find(|client| directory_base_name == client.database_info().0.directory_base_name)
            .cloned()
    }

    /// This function is used to add a new session for a so far unknown account. This means it will
    /// go through the login process.
    pub(crate) fn add_new_client(&self, use_test_dc: bool) -> model::Client {
        self.add_client(
            tdlib::create_client(),
            model::DatabaseInfo {
                directory_base_name: generate_database_dir_base_name(),
                use_test_dc,
            },
            false,
        )
    }

    fn add_client(
        &self,
        id: ClientId,
        database_info: model::DatabaseInfo,
        remove_if_auth: bool,
    ) -> model::Client {
        let client = model::Client::new(self, remove_if_auth, id, database_info);
        let (position, replaced) = self.imp().clients.borrow_mut().insert_full(
            id,
            // Important: Here, we basically say that we just want to wait for
            // `AuthorizationState::Ready` and skip the login process.
            client.clone(),
        );
        self.items_changed(position as u32, u32::from(replaced.is_some()), 1);

        let pending_updates = self.imp().pending_updates.borrow_mut().take(id);
        for update in pending_updates {
            self.handle_update(update, id);
        }

        client
    }

    pub(super) fn on_client_logged_in(&self, client: &model::Client) {
        self.emit_by_name::<()>("client-logged-in", &[&client]);
    }

    pub(super) fn on_update_notification_group(
        &self,
        group: tdlib::types::UpdateNotificationGroup,
        session: &model::ClientStateSession,
    ) {
        self.emit_by_name::<()>(
            "update-notification-group",
            &[&model::BoxedUpdateNotificationGroup(group), session],
        );
    }

    pub(crate) fn connect_client_removed<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-removed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_client_logged_in<F: Fn(&Self, &model::Client) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("client-logged-in", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let client = values[1].get::<model::Client>().unwrap();
            f(&obj, &client);

            None
        })
    }

    pub(crate) fn connect_update_notification_group<
        F: Fn(&Self, model::BoxedUpdateNotificationGroup, &model::ClientStateSession) + 'static,
    >(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("update-notification-group", true, move |values| {
            let obj: &Self = values[0].get().unwrap();
            let notification_group: model::BoxedUpdateNotificationGroup = values[1].get().unwrap();
            let session: &model::ClientStateSession = values[2].get().unwrap();

            f(obj, notification_group, session);

            None
        })
    }

    pub(crate) fn remove_client(&self, client: &model::Client) {
        let mut list = self.imp().clients.borrow_mut();
        if let Some((position, _, _)) = list.shift_remove_full(&client.id()) {
            drop(list);
            // Retire the TDLib instance too (actual destruction happens at
            // shutdown, once the receive loop can no longer race it).
            tdlib::destroy_client(client.id());
            self.items_changed(position as u32, 1, 0);
            self.emit_by_name::<()>("client-removed", &[&client]);
        }
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update, id: ClientId) {
        let _timer = crate::utils::stall_stats::scope_variant("tdlib", &update);
        let client = self.imp().clients.borrow().get(&id).cloned();
        if let Some(client) = client {
            client.handle_update(update);
        } else {
            self.imp().pending_updates.borrow_mut().push(id, update);
        }
    }

    /// Connects TDLib's receiver threads to the main loop.
    ///
    /// The threads block inside TDLib until something arrives and decode it
    /// there, so nothing here polls: the channel wakes the main context only
    /// when an update has been pushed, and an idle application is not woken
    /// at all. Must run before the first client is created.
    fn start_update_delivery(&self) {
        let (sender, receiver) = async_channel::unbounded();
        glib::spawn_future_local(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let mut burst_started = None;
                let mut last_handled = Instant::now();
                while let Ok((update, client_id)) = receiver.recv().await {
                    let now = Instant::now();
                    if now.duration_since(last_handled) >= UPDATE_BATCH_PAUSE {
                        burst_started = None;
                    }
                    let started = *burst_started.get_or_insert(now);

                    obj.handle_update(update, client_id);
                    last_handled = Instant::now();

                    // A large backlog (e.g. the burst of chat updates right after
                    // login) would otherwise be drained in a single main-loop
                    // iteration, blocking rendering and freezing the UI. Yield
                    // periodically so GTK can paint and the chats stream in
                    // progressively.
                    if last_handled.duration_since(started) >= UPDATE_BATCH_BUDGET {
                        burst_started = None;
                        crate::utils::stall_stats::count("tdlib.batch-yield", 1);
                        // The frame drawn now shows the chats handled so far;
                        // without a burst the lists catch up by themselves.
                        model::ChatList::flush_all();
                        glib::timeout_future(Duration::from_millis(1)).await;
                        last_handled = Instant::now();
                    }
                }
            }
        ));

        // Runs on a receiver thread. The channel is unbounded, so this never
        // blocks; it fails only once the future above is gone, and then the
        // update has nowhere to go.
        tdlib::set_update_handler(move |update, client_id| {
            _ = sender.try_send((update, client_id));
        });
    }

    /// Final teardown, called from the application's `shutdown` handler while
    /// libtdjson is still fully alive: stops the receiver threads, then
    /// destroys every client so the process can exit without live TDLib
    /// connections. (Exiting via the deprecated global client instead aborts
    /// inside TDLib's static destructors.)
    pub(crate) fn shutdown(&self) {
        tdlib::shutdown();
    }
}

#[derive(Debug)]
struct PendingUpdates<T>(HashMap<ClientId, VecDeque<T>>);

impl<T> Default for PendingUpdates<T> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<T> PendingUpdates<T> {
    fn push(&mut self, client_id: ClientId, update: T) {
        self.0.entry(client_id).or_default().push_back(update);
    }

    fn take(&mut self, client_id: ClientId) -> VecDeque<T> {
        self.0.remove(&client_id).unwrap_or_default()
    }
}

/// This function analyzes the data directory.
///
/// First, it checks whether the directory exists. It will create it and return immediately if
/// it doesn't.
///
/// If the data directory exists, information about the sessions is gathered. This is reading the
/// recently used sessions file and checking the individual session's database directory.
fn analyze_data_dir() -> Result<Vec<model::DatabaseInfo>, anyhow::Error> {
    if !utils::data_dir().exists() {
        // Create the Strizh data directory if it does not exist and return.
        fs::create_dir_all(utils::data_dir())?;
        return Ok(Vec::new());
    }

    // All directories with the result of reading the session info file.
    let database_infos = fs::read_dir(utils::data_dir())?
        // Remove entries with error
        .filter_map(|res| res.ok())
        // Only consider directories.
        .filter(|entry| entry.path().is_dir())
        // Only consider directories with a "*.binlog" file
        .filter_map(|entry| {
            if entry.path().join("td.binlog").is_file() {
                return Some((entry, false));
            } else if entry.path().join("td_test.binlog").is_file() {
                return Some((entry, true));
            }
            None
        })
        .map(|(entry, use_test_dc)| model::DatabaseInfo {
            directory_base_name: entry
                .path()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
            use_test_dc,
        })
        .collect::<Vec<_>>();

    Ok(database_infos)
}

/// This function generates a new database directory name based on the current UNIX system time
/// (e.g. db1638487692420). In the very unlikely case that a name is already taken it tries to
/// append a number at the end.
fn generate_database_dir_base_name() -> String {
    let database_dir_base_name = format!(
        "db{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards")
            .as_millis()
    );

    // Just to be sure!
    if utils::data_dir().join(&database_dir_base_name).exists() {
        (2..)
            .map(|count| format!("{database_dir_base_name}_{count}"))
            .find(|alternative_base_name| !utils::data_dir().join(alternative_base_name).exists())
            .unwrap()
    } else {
        database_dir_base_name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_updates_are_scoped_to_client_and_keep_order() {
        let mut updates = PendingUpdates::default();
        updates.push(1, "first");
        updates.push(2, "other client");
        updates.push(1, "second");

        assert_eq!(updates.take(1), ["first", "second"]);
        assert!(updates.take(1).is_empty());
        assert_eq!(updates.take(2), ["other client"]);
    }
}
