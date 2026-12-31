use std::cell::OnceCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;

use super::settings;
use crate::config;
use crate::ui;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/preferences_window.ui")]
    pub(crate) struct PreferencesWindow {
        pub(super) session: OnceCell<ui::Session>,
        #[template_child]
        pub(super) debug_options_switch_row: TemplateChild<adw::SwitchRow>,
        #[template_child]
        pub(super) version_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PreferencesWindow {
        const NAME: &'static str = "PaplPreferencesWindow";
        type Type = super::PreferencesWindow;
        type ParentType = adw::PreferencesDialog;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();

            klass.install_action(
                "preferences.open-page",
                Some(glib::VariantTy::STRING),
                |widget, _, target| {
                    if let Some(tag) = target.and_then(|target| target.get::<String>()) {
                        widget.open_page(&tag);
                    }
                },
            );

            klass.install_action("preferences.open-website", None, |widget, _, _| {
                widget.open_uri("https://github.com/paper-plane-developers/paper-plane");
            });
            klass.install_action("preferences.report-issue", None, |widget, _, _| {
                widget.open_uri("https://github.com/paper-plane-developers/paper-plane/issues");
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for PreferencesWindow {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<ui::Session>("session")
                        .construct_only()
                        .build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "session" => self.session.set(value.get().unwrap()).unwrap(),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            let obj = self.obj();

            match pspec.name() {
                "session" => obj.session().to_value(),
                _ => unimplemented!(),
            }
        }

        fn constructed(&self) {
            self.parent_constructed();

            self.version_label.set_label(config::VERSION);

            // Debug options toggle, backed directly by the gsetting; message rows read
            // this key to decide whether to expose "Copy Debug Entry".
            utils::PaperPlaneSettings::default()
                .bind(
                    "debug-options-enabled",
                    &*self.debug_options_switch_row,
                    "active",
                )
                .build();

            // The session keeps the dialog between its uses: the next one
            // starts where a new dialog would, on the first page, at its top.
            self.obj().connect_closed(|obj| {
                while obj.pop_subpage() {}
                if let Some(page) = obj.visible_page() {
                    page.scroll_to_top();
                }
            });
        }
    }

    impl WidgetImpl for PreferencesWindow {}
    impl AdwDialogImpl for PreferencesWindow {}
    impl PreferencesDialogImpl for PreferencesWindow {}
}

glib::wrapper! {
    pub(crate) struct PreferencesWindow(ObjectSubclass<imp::PreferencesWindow>)
        @extends gtk::Widget, adw::Dialog, adw::PreferencesDialog,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PreferencesWindow {
    pub(crate) fn new(session: &ui::Session) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    /// Pushes the settings page with the given tag. The tags are the
    /// `action-target`s of the rows in the template.
    pub(crate) fn open_page(&self, tag: &str) {
        let session = self.session();

        let page: adw::NavigationPage = match tag {
            "notifications" => settings::NotificationsPage::new(session).upcast(),
            "privacy" => settings::PrivacyPage::new(session).upcast(),
            "sessions" => settings::ActiveSessionsPage::new(session).upcast(),
            "two-step" => settings::TwoStepPage::new(session).upcast(),
            "passcode" => settings::PasscodePage::new(session).upcast(),
            "data-storage" => settings::DataStoragePage::new(session).upcast(),
            "appearance" => settings::AppearancePage::new(session).upcast(),
            "language" => settings::LanguagePage::new(session).upcast(),
            "folders" => settings::FoldersPage::new(session).upcast(),
            other => {
                log::warn!("Unknown settings page: {other}");
                return;
            }
        };
        self.push_subpage(&page);
    }

    fn open_uri(&self, uri: &str) {
        let launcher = gtk::UriLauncher::new(uri);
        let parent = self.root().and_downcast::<gtk::Window>();
        launcher.launch(parent.as_ref(), gio::Cancellable::NONE, |result| {
            if let Err(e) = result {
                log::warn!("Failed to open URI: {e:?}");
            }
        });
    }

    pub(crate) fn session(&self) -> &ui::Session {
        self.imp().session.get().unwrap()
    }
}
