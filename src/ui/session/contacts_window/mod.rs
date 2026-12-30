mod row;

use std::cell::OnceCell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use glib::subclass::Signal;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;

pub(crate) use self::row::Row;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::profile;
use crate::ui::session::profile::Nav;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/contacts_window/mod.ui")]
    pub(crate) struct ContactsWindow {
        pub(super) session: OnceCell<ui::Session>,
        /// The window the dialog is presented over.
        pub(super) parent: glib::WeakRef<gtk::Window>,
        pub(super) store: OnceCell<gio::ListStore>,
        pub(super) filter: OnceCell<gtk::CustomFilter>,
        pub(super) query: RefCell<String>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub(super) search_entry: TemplateChild<gtk::SearchEntry>,
        #[template_child]
        pub(super) stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) sort_model: TemplateChild<gtk::SortListModel>,
        #[template_child]
        pub(super) list_view: TemplateChild<gtk::ListView>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ContactsWindow {
        const NAME: &'static str = "PaplContactsWindow";
        type Type = super::ContactsWindow;
        type ParentType = adw::Dialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action("contacts.add", None, |widget, _, _| {
                if let Some(nav) = widget.nav() {
                    nav.push(&profile::contact_editor_page(&nav, None));
                }
            });
            klass.install_action("contacts.blocked-users", None, |widget, _, _| {
                if let Some(nav) = widget.nav() {
                    nav.push(&profile::blocked_users_page(&nav));
                }
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for ContactsWindow {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    Signal::builder("contact-activated")
                        .param_types([i64::static_type()])
                        .build(),
                ]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = &*self.obj();

            // Contacts are filtered locally by name and username.
            let store = gio::ListStore::new::<model::User>();
            let filter = gtk::CustomFilter::new(clone!(
                #[weak]
                obj,
                #[upgrade_or]
                true,
                move |item| {
                    let Some(user) = item.downcast_ref::<model::User>() else {
                        return false;
                    };
                    profile::user_matches(
                        &strings::user_display_name(user, true),
                        &user.username(),
                        &obj.imp().query.borrow(),
                    )
                }
            ));
            let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
            filtered.connect_items_changed(clone!(
                #[weak]
                obj,
                move |model, _, _, _| {
                    obj.imp()
                        .stack
                        .set_visible_child_name(if model.n_items() == 0 { "empty" } else { "list" });
                }
            ));
            self.sort_model.set_model(Some(&filtered));
            self.store.set(store).unwrap();
            self.filter.set(filter).unwrap();
        }
    }

    impl WidgetImpl for ContactsWindow {}
    impl AdwDialogImpl for ContactsWindow {}

    #[gtk::template_callbacks]
    impl ContactsWindow {
        #[template_callback]
        fn list_activate(&self, pos: u32) {
            let obj = self.obj();
            let Some(user) = self
                .list_view
                .model()
                .and_then(|model| model.item(pos))
                .and_downcast::<model::User>()
            else {
                return;
            };

            obj.emit_by_name::<()>("contact-activated", &[&user.id()]);
            obj.close();
        }

        #[template_callback]
        fn user_display_name(user: &model::User) -> String {
            strings::user_display_name(user, true)
        }

        #[template_callback]
        fn on_search_changed(&self) {
            self.query.replace(self.search_entry.text().into());
            if let Some(filter) = self.filter.get() {
                filter.changed(gtk::FilterChange::Different);
            }
        }

        /// Returning to the list from the contact editor or a profile: the
        /// contact list may have changed there.
        #[template_callback]
        fn on_page_popped(&self) {
            let obj = self.obj();
            if obj.imp().navigation_view.navigation_stack().n_items() <= 1 {
                obj.refresh();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct ContactsWindow(ObjectSubclass<imp::ContactsWindow>)
        @extends gtk::Widget, adw::Dialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::ShortcutManager;
}

impl ContactsWindow {
    pub(crate) fn new(parent: Option<&gtk::Window>, session: ui::Session) -> Self {
        let obj: Self = glib::Object::new();

        obj.imp().parent.set(parent);
        obj.imp().session.set(session).unwrap();
        obj.refresh();

        obj
    }

    /// Shows the dialog over the window given at construction: a bottom
    /// sheet on a phone, a floating dialog on a wide window.
    pub(crate) fn present(&self) {
        let parent = self.imp().parent.upgrade();
        AdwDialogExt::present(self, parent.as_ref());
    }

    /// Closes the dialog; harmless when it is already gone (a
    /// `contact-activated` handler may close it before the list does).
    pub(crate) fn close(&self) {
        if self.parent().is_some() {
            AdwDialogExt::close(self);
        }
    }

    /// Navigation handle for the pages pushed inside this window.
    fn nav(&self) -> Option<Nav> {
        let imp = self.imp();
        let session = imp.session.get()?;
        let parent = self.imp().parent.upgrade();
        Some(Nav::new(
            &session.model()?,
            &imp.navigation_view,
            &imp.toast_overlay,
            parent.as_ref().map(|window| window.upcast_ref()),
        ))
    }

    /// Reloads the contact list from TDLib.
    fn refresh(&self) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.fetch_contacts().await;
            }
        ));
    }

    async fn fetch_contacts(&self) {
        let imp = self.imp();
        let Some(model) = imp.session.get().and_then(|session| session.model()) else {
            return;
        };

        match model.fetch_contacts().await {
            Ok(users) => {
                let store = imp.store.get().unwrap();
                store.splice(0, store.n_items(), &users);
                if users.is_empty() {
                    imp.stack.set_visible_child_name("empty");
                }
            }
            Err(e) => {
                log::warn!("Error fetching contacts: {e:?}");
                if let Some(nav) = self.nav() {
                    nav.error(&e);
                }
            }
        }
    }

    pub(super) fn show_profile(&self, user: &model::User) {
        if let Some(nav) = self.nav() {
            nav.push_user_profile(user.id());
        }
    }

    pub(super) fn share_phone_number(&self, user: &model::User) {
        let Some(nav) = self.nav() else {
            return;
        };
        let (user_id, client_id, nav_) = (user.id(), nav.client_id(), nav.clone());
        nav.run(async move {
            tdlib::functions::share_phone_number(user_id, client_id).await?;
            nav_.toast(&gettext("Phone number shared"));
            Ok(())
        });
    }

    pub(super) fn block_user(&self, user: &model::User) {
        let Some(nav) = self.nav() else {
            return;
        };
        let name = strings::user_display_name(user, true);
        let (user_id, client_id, nav_) = (user.id(), nav.client_id(), nav.clone());
        nav.run(async move {
            let sender =
                tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser { user_id });
            tdlib::functions::set_message_sender_block_list(
                sender,
                Some(tdlib::enums::BlockList::Main),
                client_id,
            )
            .await?;
            nav_.toast(&gettext_f("{name} was blocked", &[("name", &name)]));
            Ok(())
        });
    }

    pub(super) fn delete_contact(&self, user: &model::User) {
        let Some(nav) = self.nav() else {
            return;
        };
        let name = strings::user_display_name(user, true);
        let user_id = user.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let heading = gettext("Delete Contact?");
                let body = gettext_f(
                    "{name} will be removed from your contact list.",
                    &[("name", &name)],
                );
                if !profile::confirm(&nav, &heading, &body, &gettext("_Delete")).await {
                    return;
                }
                match tdlib::functions::remove_contacts(vec![user_id], nav.client_id()).await {
                    Ok(()) => obj.fetch_contacts().await,
                    Err(e) => nav.error(&e),
                }
            }
        ));
    }

    pub(crate) fn connect_contact_activated<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("contact-activated", true, move |values| {
            let obj = values[0].get().unwrap();
            let user_id = values[1].get().unwrap();
            f(obj, user_id);
            None
        })
    }
}
