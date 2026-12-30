use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gio;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::model::calls::Call;
use crate::model::calls::text;
use crate::strings;
use crate::ui;

/// How long the window stays after the call ended, to show how it ended.
const CLOSE_DELAY: std::time::Duration = std::time::Duration::from_secs(2);

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/calls/call_window.ui")]
    pub(crate) struct CallWindow {
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) call: OnceCell<Call>,
        pub(super) call_handlers: RefCell<Vec<glib::SignalHandlerId>>,
        pub(super) timer: RefCell<Option<glib::SourceId>>,
        pub(super) closing: Cell<bool>,
        #[template_child]
        pub(super) toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub(super) avatar: TemplateChild<ui::Avatar>,
        #[template_child]
        pub(super) name_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) state_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) emojis_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) notice_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) controls: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) mute_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) speaker_button: TemplateChild<gtk::MenuButton>,
        #[template_child]
        pub(super) video_button: TemplateChild<gtk::ToggleButton>,
        #[template_child]
        pub(super) hang_up_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) incoming_controls: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) decline_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) accept_audio_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) accept_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CallWindow {
        const NAME: &'static str = "PaplCallWindow";
        type Type = super::CallWindow;
        type ParentType = adw::Window;

        fn class_init(klass: &mut Self::Class) {
            ui::Avatar::ensure_type();
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for CallWindow {
        fn dispose(&self) {
            if let Some(call) = self.call.get() {
                for handler in self.call_handlers.take() {
                    call.disconnect(handler);
                }
            }
            if let Some(timer) = self.timer.take() {
                timer.remove();
            }
        }
    }

    impl WidgetImpl for CallWindow {
        fn map(&self) {
            self.parent_map();
            self.obj().start_timer();
        }

        fn unmap(&self) {
            // The duration only ticks while the window is on screen.
            if let Some(timer) = self.timer.take() {
                timer.remove();
            }
            self.parent_unmap();
        }
    }

    impl WindowImpl for CallWindow {
        fn close_request(&self) -> glib::Propagation {
            // Closing the window of a running call hangs up.
            if let Some(call) = self.call.get()
                && !call.is_ended()
                && let Some(session) = self.session.upgrade()
            {
                let manager = session.call_manager();
                if manager.active_call().as_ref() == Some(call) {
                    manager.hang_up();
                }
            }
            self.parent_close_request()
        }
    }

    impl AdwWindowImpl for CallWindow {}
}

glib::wrapper! {
    /// The window of a 1:1 call.
    pub(crate) struct CallWindow(ObjectSubclass<imp::CallWindow>)
        @extends gtk::Widget, gtk::Window, adw::Window,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget,
            gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl CallWindow {
    pub(crate) fn new(session: &model::ClientStateSession, call: &Call) -> Self {
        let obj: Self = glib::Object::new();
        let imp = obj.imp();
        imp.session.set(Some(session));
        imp.call.set(call.clone()).unwrap();

        let user = call.user();
        let name = strings::user_display_name(&user, true);
        imp.avatar.set_item(Some(user.upcast()));
        imp.name_label.set_label(&name);
        imp.emojis_label.set_tooltip_text(Some(&gettext_f(
            "If the emoji on {name}'s screen are the same, this call is 100% secure.",
            &[("name", &name)],
        )));
        imp.notice_label.set_label(&text::no_media_notice());
        imp.accept_audio_button.set_visible(call.is_video());

        let manager = session.call_manager();
        imp.mute_button.connect_toggled(clone!(
            #[weak]
            manager,
            move |button| manager.set_muted(button.is_active())
        ));
        imp.video_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            obj,
            #[weak]
            manager,
            move |button| {
                if button.is_active() && !manager.has_media_engine() {
                    // No camera can be sent: say so instead of pretending.
                    button.set_active(false);
                    obj.toast(&text::not_in_this_build());
                    return;
                }
                manager.set_video_enabled(button.is_active());
            }
        ));
        imp.hang_up_button.connect_clicked(clone!(
            #[weak]
            manager,
            move |_| manager.hang_up()
        ));
        imp.decline_button.connect_clicked(clone!(
            #[weak]
            manager,
            move |_| manager.hang_up()
        ));
        imp.accept_button.connect_clicked(clone!(
            #[weak]
            manager,
            move |_| manager.accept()
        ));
        imp.accept_audio_button.connect_clicked(clone!(
            #[weak]
            manager,
            move |_| {
                manager.set_video_enabled(false);
                manager.accept();
            }
        ));
        obj.setup_output_menu(&manager);

        let handler = call.connect_notify_local(
            None,
            clone!(
                #[weak]
                obj,
                move |_, _| obj.update()
            ),
        );
        imp.call_handlers.borrow_mut().push(handler);
        obj.update();
        obj
    }

    fn call(&self) -> &Call {
        self.imp().call.get().unwrap()
    }

    fn toast(&self, text: &str) {
        self.imp().toast_overlay.add_toast(
            adw::Toast::builder()
                .title(text)
                .use_markup(false)
                .build(),
        );
    }

    /// The output device menu: the default device and what the engine lists.
    fn setup_output_menu(&self, manager: &model::calls::CallManager) {
        let action = gio::SimpleAction::new_stateful(
            "audio-output",
            Some(glib::VariantTy::STRING),
            &"".to_variant(),
        );
        action.connect_activate(clone!(
            #[weak]
            manager,
            move |action, parameter| {
                if let Some(device) = parameter.and_then(|parameter| parameter.str()) {
                    manager.set_audio_output(device);
                    action.set_state(&device.to_variant());
                }
            }
        ));
        let group = gio::SimpleActionGroup::new();
        group.add_action(&action);
        self.insert_action_group("call", Some(&group));

        // The engine's devices are only known once it runs: build on demand.
        self.imp().speaker_button.set_create_popup_func(clone!(
            #[weak]
            manager,
            move |button| {
                let menu = gio::Menu::new();
                menu.append(Some(&gettext("System Default")), Some("call.audio-output('')"));
                for (id, name) in manager.audio_outputs() {
                    let item = gio::MenuItem::new(Some(&name), None);
                    item.set_action_and_target_value(
                        Some("call.audio-output"),
                        Some(&id.to_variant()),
                    );
                    menu.append_item(&item);
                }
                button.set_menu_model(Some(&menu));
            }
        ));
    }

    fn update(&self) {
        let imp = self.imp();
        let call = self.call();

        let ended = call.is_ended();
        let state = if ended {
            call.end_text()
        } else if call.is_connected() {
            text::format_call_duration(call.duration())
        } else {
            call.state_text()
        };
        imp.state_label.set_label(&state);

        let emojis = call.emojis();
        imp.emojis_label.set_label(&emojis);
        imp.emojis_label.set_visible(!emojis.is_empty() && !ended);

        imp.notice_label.set_visible(call.is_without_media());

        let ringing = call.is_ringing_incoming();
        imp.incoming_controls.set_visible(ringing);
        imp.controls.set_visible(!ringing);
        imp.controls.set_sensitive(!ended);

        if imp.mute_button.is_active() != call.muted() {
            imp.mute_button.set_active(call.muted());
        }
        // Without an engine no camera is sent, whatever the call asked for.
        let has_engine = imp
            .session
            .upgrade()
            .is_some_and(|session| session.call_manager().has_media_engine());
        let video = call.video_enabled() && !ringing && has_engine;
        if imp.video_button.is_active() != video {
            imp.video_button.set_active(video);
        }

        if ended && !imp.closing.replace(true) {
            if let Some(timer) = imp.timer.take() {
                timer.remove();
            }
            glib::timeout_add_local_once(
                CLOSE_DELAY,
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move || obj.close()
                ),
            );
        }
    }

    fn start_timer(&self) {
        let imp = self.imp();
        if imp.timer.borrow().is_some() || self.call().is_ended() {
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
                    let call = obj.call();
                    if call.is_connected() {
                        obj.imp()
                            .state_label
                            .set_label(&text::format_call_duration(call.duration()));
                    }
                    glib::ControlFlow::Continue
                }
            ),
        );
        imp.timer.replace(Some(source));
    }
}
