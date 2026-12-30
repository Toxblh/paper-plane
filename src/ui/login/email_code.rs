use std::cell::RefCell;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use glib::subclass::InitializingObject;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/login/email_code.ui")]
    #[properties(wrapper_type = super::EmailCode)]
    pub(crate) struct EmailCode {
        #[property(get, set = Self::set_model, explicit_notify)]
        pub(super) model: glib::WeakRef<model::ClientStateAuthEmailCode>,
        pub(super) model_handlers:
            RefCell<Option<(model::ClientStateAuthEmailCode, Vec<glib::SignalHandlerId>)>>,
        #[template_child]
        pub(super) status_page: TemplateChild<adw::StatusPage>,
        #[template_child]
        pub(super) input_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) entry_row: TemplateChild<adw::EntryRow>,
        #[template_child]
        pub(super) next_button_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub(super) resend_link_button: TemplateChild<gtk::LinkButton>,
        #[template_child]
        pub(super) reset_link_button: TemplateChild<gtk::LinkButton>,
        #[template_child]
        pub(super) reset_pending_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for EmailCode {
        const NAME: &'static str = "PaplLoginEmailCode";
        type Type = super::EmailCode;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
            klass.bind_template_callbacks();

            klass.install_action_async("login.email-code.next", None, |widget, _, _| async move {
                widget.next().await;
            });
            klass.install_action_async(
                "login.email-code.resend",
                None,
                |widget, _, _| async move {
                    widget.resend().await;
                },
            );
            klass.install_action_async(
                "login.email-code.reset-email",
                None,
                |widget, _, _| async move {
                    widget.reset_email().await;
                },
            );
        }

        fn instance_init(obj: &InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for EmailCode {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }
        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }
        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn dispose(&self) {
            self.disconnect_model();
            self.dispose_template();
        }
    }

    impl WidgetImpl for EmailCode {
        fn root(&self) {
            self.parent_root();
            self.obj().focus_entry_row();
        }
    }

    #[gtk::template_callbacks]
    impl EmailCode {
        #[template_callback]
        fn on_entry_row_activated(&self) {
            self.obj()
                .activate_action("login.email-code.next", None)
                .unwrap();
        }

        fn disconnect_model(&self) {
            if let Some((model, handlers)) = self.model_handlers.take() {
                for handler in handlers {
                    model.disconnect(handler);
                }
            }
        }

        fn set_model(&self, model: Option<&model::ClientStateAuthEmailCode>) {
            let obj = &*self.obj();
            if obj.model().as_ref() == model {
                return;
            }

            self.disconnect_model();
            self.model.set(model);

            if let Some(model) = model {
                let update = clone!(
                    #[weak]
                    obj,
                    move |_: &model::ClientStateAuthEmailCode| obj.update_from_model()
                );
                let handlers = vec![
                    model.connect_email_address_pattern_notify(update.clone()),
                    model.connect_can_reset_notify(update.clone()),
                    model.connect_reset_in_notify(update),
                ];
                self.model_handlers.replace(Some((model.clone(), handlers)));
            }

            obj.update_from_model();
            obj.notify_model();
        }
    }
}

glib::wrapper! {
    pub(crate) struct EmailCode(ObjectSubclass<imp::EmailCode>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl From<&model::ClientStateAuthEmailCode> for EmailCode {
    fn from(model: &model::ClientStateAuthEmailCode) -> Self {
        glib::Object::builder().property("model", model).build()
    }
}

impl EmailCode {
    fn update_from_model(&self) {
        let imp = self.imp();
        let Some(model) = self.model() else {
            return;
        };

        imp.status_page.set_description(Some(&gettext_f(
            "Enter the code that was sent to {email}.",
            &[("email", &model.email_address_pattern())],
        )));

        imp.reset_link_button.set_visible(model.can_reset());

        let reset_in = model.reset_in();
        imp.reset_pending_label.set_visible(reset_in > 0);
        if reset_in > 0 {
            imp.reset_pending_label.set_label(&gettext_f(
                "The email address will be reset in {time}; after that the code can be sent by SMS.",
                &[("time", &utils::human_friendly_duration(reset_in))],
            ));
        }
    }

    async fn next(&self) {
        let Some(model) = self.model() else {
            return;
        };

        self.freeze(true);

        if let Err(e) = model
            .send_code(self.imp().entry_row.text().trim().to_string())
            .await
        {
            utils::show_toast(
                self,
                gettext_f("Failed to authenticate: {error}", &[("error", &e.message)]),
            );
            self.focus_entry_row();
        }

        self.freeze(false);
    }

    async fn resend(&self) {
        let Some(model) = self.model() else {
            return;
        };

        match model.resend_code().await {
            Ok(()) => utils::show_toast(self, gettext("The code was sent again")),
            Err(e) => utils::show_toast(
                self,
                gettext_f(
                    "Failed to resend the code: {error}",
                    &[("error", &e.message)],
                ),
            ),
        }
    }

    async fn reset_email(&self) {
        let Some(model) = self.model() else {
            return;
        };

        if let Err(e) = model.reset_email_address().await {
            utils::show_toast(
                self,
                gettext_f(
                    "Failed to reset the email address: {error}",
                    &[("error", &e.message)],
                ),
            );
        }
    }

    fn focus_entry_row(&self) {
        super::focus_on_idle(&*self.imp().entry_row);
    }

    fn freeze(&self, freeze: bool) {
        let imp = self.imp();

        super::set_input_frozen(&*imp.input_box, &imp.next_button_stack, freeze);

        self.action_set_enabled("login.email-code.next", !freeze);
        self.action_set_enabled("login.email-code.resend", !freeze);
        self.action_set_enabled("login.email-code.reset-email", !freeze);
    }
}
