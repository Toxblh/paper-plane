use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;

use super::CallWindow;
use crate::model;
use crate::model::calls::Call;
use crate::model::calls::CallManager;
use crate::model::calls::text;
use crate::strings;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/calls/call_bar.ui")]
    pub(crate) struct CallBar {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) manager: RefCell<Option<CallManager>>,
        pub(super) manager_handler: RefCell<Option<glib::SignalHandlerId>>,
        pub(super) call: RefCell<Option<(Call, glib::SignalHandlerId)>>,
        pub(super) timer: RefCell<Option<glib::SourceId>>,
        #[template_child]
        pub(super) open_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) state_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) hang_up_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CallBar {
        const NAME: &'static str = "PaplCallBar";
        type Type = super::CallBar;
        type ParentType = gtk::Box;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for CallBar {
        fn dispose(&self) {
            if let Some(manager) = self.manager.take()
                && let Some(handler) = self.manager_handler.take()
            {
                manager.disconnect(handler);
            }
            if let Some((call, handler)) = self.call.take() {
                call.disconnect(handler);
            }
            if let Some(timer) = self.timer.take() {
                timer.remove();
            }
        }
    }

    impl WidgetImpl for CallBar {
        fn map(&self) {
            self.parent_map();
            self.obj().start_timer();
        }

        fn unmap(&self) {
            if let Some(timer) = self.timer.take() {
                timer.remove();
            }
            self.parent_unmap();
        }
    }

    impl BoxImpl for CallBar {}
}

glib::wrapper! {
    /// A compact bar for the running 1:1 call: who, how long, mute, hang up.
    /// It hides itself while there is no call, so it can sit permanently in a
    /// chat header or above the chat list.
    pub(crate) struct CallBar(ObjectSubclass<imp::CallBar>)
        @extends gtk::Widget, gtk::Box,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Orientable;
}

impl CallBar {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        let manager = session.call_manager();
        imp.session.set(Some(session));

        imp.mute_button.connect_toggled(clone!(
            #[weak]
            manager,
            move |button| manager.set_muted(button.is_active())
        ));
        imp.hang_up_button.connect_clicked(clone!(
            #[weak]
            manager,
            move |_| manager.hang_up()
        ));
        imp.open_button.connect_clicked(clone!(
            #[weak]
            obj,
            move |_| obj.open_window()
        ));

        let handler = manager.connect_active_call_notify(clone!(
            #[weak]
            obj,
            move |manager| obj.set_call(manager.active_call())
        ));
        imp.manager_handler.replace(Some(handler));
        obj.set_call(manager.active_call());
        imp.manager.replace(Some(manager));
        obj
    }

    fn set_call(&self, call: Option<Call>) {
        let imp = self.imp();
        if let Some((old, handler)) = imp.call.take() {
            old.disconnect(handler);
        }
        if let Some(call) = call {
            imp.name_label
                .set_label(&strings::user_display_name(&call.user(), true));
            let handler = call.connect_notify_local(
                None,
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_, _| obj.update()
                ),
            );
            imp.call.replace(Some((call, handler)));
        }
        self.update();
    }

    fn current_call(&self) -> Option<Call> {
        self.imp().call.borrow().as_ref().map(|(call, _)| call.clone())
    }

    fn update(&self) {
        let imp = self.imp();
        let Some(call) = self.current_call() else {
            self.set_visible(false);
            return;
        };
        self.set_visible(true);
        let state = if call.is_connected() {
            text::format_call_duration(call.duration())
        } else {
            call.state_text()
        };
        imp.state_label.set_label(&state);
        imp.open_button.set_tooltip_text(Some(&if call.is_without_media() {
            text::no_media_notice()
        } else {
            gettext("Show Call")
        }));
        if imp.mute_button.is_active() != call.muted() {
            imp.mute_button.set_active(call.muted());
        }
    }

    fn start_timer(&self) {
        let imp = self.imp();
        if imp.timer.borrow().is_some() {
            return;
        }
        let source = glib::timeout_add_seconds_local(
            1,
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    if obj.current_call().is_some_and(|call| call.is_connected()) {
                        obj.update();
                    }
                    glib::ControlFlow::Continue
                }
            ),
        );
        imp.timer.replace(Some(source));
    }

    /// Raises the call's window, or opens one if it was never shown here.
    fn open_window(&self) {
        let Some(call) = self.current_call() else {
            return;
        };
        let existing = gtk::Window::list_toplevels()
            .into_iter()
            .filter_map(|window| window.downcast::<CallWindow>().ok())
            .next();
        match existing {
            Some(window) => window.present(),
            None => {
                if let Some(session) = self.imp().session.upgrade() {
                    call.claim_presentation();
                    CallWindow::new(&session, &call).present();
                }
            }
        }
    }
}
