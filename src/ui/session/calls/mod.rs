//! The interface of calls: the call window and its compact bar, the calls
//! history, the video chat join bar and the group call window.
//!
//! Embedding, from anywhere under `crate::ui`:
//!
//! - the bar of the running 1:1 call (hidden while there is none):
//!   `container.append(&crate::ui::session::calls::CallBar::new(&session_model));`
//! - the join bar of a chat's video chat (hidden while there is none):
//!   `container.append(&crate::ui::session::calls::VideoChatBar::new(&chat));`

mod call_bar;
mod call_window;
mod group_call_window;
mod history;
mod participant_row;
mod rating;
mod video_chat_bar;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

// The call bar sits below the chat list (`sidebar/mod.rs`).
pub(crate) use self::call_bar::CallBar;
pub(crate) use self::call_window::CallWindow;
pub(crate) use self::group_call_window::GroupCallWindow;
pub(crate) use self::group_call_window::present_create_video_chat;
pub(crate) use self::history::CallsDialog;
// The join bar of a chat's video chat sits in the chat header (`content/`).
pub(crate) use self::video_chat_bar::VideoChatBar;
use crate::application::Application;
use crate::model;
use crate::model::calls::Call;
use crate::types::ClientId;
use crate::ui;
use crate::utils;

/// The application actions behind the buttons of the call notification.
const ACTION_ACCEPT: &str = "call-accept";
const ACTION_DECLINE: &str = "call-decline";

/// Installs the `session.*` actions of calls.
pub(super) fn install_actions(
    klass: &mut <super::imp::Session as glib::subclass::types::ObjectSubclass>::Class,
) {
    use gtk::subclass::prelude::*;

    klass.install_action(
        "session.call-user",
        Some(glib::VariantTy::INT64),
        |widget, _, parameter| {
            if let Some(user_id) = parameter.and_then(|parameter| parameter.get::<i64>()) {
                widget.start_call(user_id, false);
            }
        },
    );
    klass.install_action(
        "session.video-call-user",
        Some(glib::VariantTy::INT64),
        |widget, _, parameter| {
            if let Some(user_id) = parameter.and_then(|parameter| parameter.get::<i64>()) {
                widget.start_call(user_id, true);
            }
        },
    );
    klass.install_action("session.show-calls", None, |widget, _, _| {
        widget.show_calls();
    });
    // Starts or schedules a video chat in the chat given by its identifier.
    klass.install_action(
        "session.start-video-chat",
        Some(glib::VariantTy::INT64),
        |widget, _, parameter| {
            let chat = parameter
                .and_then(|parameter| parameter.get::<i64>())
                .and_then(|chat_id| widget.model()?.try_chat(chat_id));
            if let Some(chat) = chat {
                present_create_video_chat(widget, &chat);
            }
        },
    );
}

/// Connects a session widget to its account's calls: incoming calls open a
/// window, problems become toasts, the server's rating requests a dialog.
pub(super) fn setup(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let manager = model.call_manager();

    let handlers = vec![
        manager.connect_call_added(clone!(
            #[weak]
            session,
            move |_, call| {
                // The notification goes the moment the call stops ringing:
                // answered or declined in a window, or over.
                call.connect_is_ringing_incoming_notify(clone!(
                    #[weak]
                    session,
                    move |call| {
                        if !call.is_ringing_incoming() {
                            session.withdraw_call_notification(call);
                        }
                    }
                ));
                session.present_call(call)
            }
        )),
        manager.connect_call_ended(clone!(
            #[weak]
            session,
            move |_, call, text, is_error| {
                session.withdraw_call_notification(call);
                if is_error {
                    utils::show_toast(&session, text);
                }
            }
        )),
        manager.connect_conference_invitation(clone!(
            #[weak]
            session,
            move |_, chat_id, message_id, is_video| {
                // Several windows can show one account: ask in the visible one.
                if session.is_mapped() {
                    session.present_conference_invitation(chat_id, message_id, is_video);
                }
            }
        )),
        manager.connect_notice(clone!(
            #[weak]
            session,
            move |_, text| utils::show_toast(&session, text)
        )),
        manager.connect_rating_requested(clone!(
            #[weak]
            session,
            move |manager, call| {
                // Several windows can show one account: ask once.
                if session.is_mapped() && call.claim_rating() {
                    rating::present(&session, manager, call);
                }
            }
        )),
    ];

    // The manager outlives the widget: drop the handlers with it.
    let handlers = std::cell::RefCell::new(handlers);
    session.connect_destroy(move |_| {
        for handler in handlers.take() {
            manager.disconnect(handler);
        }
    });
}

impl ui::Session {
    /// Calls a user (`session.call-user`, `session.video-call-user`).
    pub(crate) fn start_call(&self, user_id: i64, is_video: bool) {
        let Some(model) = self.model() else {
            return;
        };
        // The window opens through "call-added"; errors (privacy, an old app
        // on the other side) arrive as toasts through "call-ended".
        model.call_manager().start_call(user_id, is_video);
    }

    /// Opens the calls history (`session.show-calls`).
    pub(crate) fn show_calls(&self) {
        if let Some(model) = self.model() {
            CallsDialog::new(&model).present(Some(self));
        }
    }

    /// Withdraws the desktop notification of `call`, if it has one.
    fn withdraw_call_notification(&self, call: &Call) {
        let (Some(model), Some(app)) = (
            self.model(),
            gio::Application::default().and_downcast::<Application>(),
        ) else {
            return;
        };
        app.withdraw_call_notification(model.client_().id(), call.id());
    }

    /// Asks whether to join the conference call the message invites to
    /// (`messageGroupCall`); declining tells the caller
    /// (`declineGroupCallInvitation`).
    fn present_conference_invitation(&self, chat_id: i64, message_id: i64, is_video: bool) {
        let Some(model) = self.model() else {
            return;
        };
        let caller = model
            .try_chat(chat_id)
            .map(|chat| chat.title())
            .unwrap_or_else(|| sender_name(&model, chat_id));
        let dialog = adw::AlertDialog::builder()
            .heading(if is_video {
                gettext("Incoming Group Video Call")
            } else {
                gettext("Incoming Group Call")
            })
            .body(crate::i18n::gettext_f(
                "{name} invites you to a group call.",
                &[("name", &caller)],
            ))
            .build();
        dialog.add_responses(&[
            ("decline", &gettext("_Decline")),
            ("join", &gettext("_Join")),
        ]);
        dialog.set_response_appearance("decline", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("join", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("join"));
        // Closing the dialog neither joins nor declines: the invitation
        // stays in the chat.
        dialog.add_response("later", &gettext("_Later"));
        dialog.set_close_response("later");
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                let response = dialog.choose_future(Some(&session)).await;
                match response.as_str() {
                    "join" => GroupCallWindow::present_for_input(
                        &model,
                        tdlib::enums::InputGroupCall::Message(
                            tdlib::types::InputGroupCallMessage {
                                chat_id,
                                message_id,
                            },
                        ),
                        &session,
                    ),
                    "decline" => {
                        if let Err(e) = tdlib::functions::decline_group_call_invitation(
                            chat_id,
                            message_id,
                            model.client_().id(),
                        )
                        .await
                        {
                            utils::show_toast(&session, e.message);
                        }
                    }
                    _ => {}
                }
            }
        ));
    }

    fn present_call(&self, call: &Call) {
        let Some(model) = self.model() else {
            return;
        };
        if !call.claim_presentation() {
            return;
        }
        let window = CallWindow::new(&model, call);
        if let Some(parent) = self.root().and_downcast::<gtk::Window>() {
            window.set_application(parent.application().as_ref());
        }
        window.present();
    }

    /// The desktop notification of an incoming call, with Accept and Decline
    /// buttons. It is withdrawn when the call stops ringing (see
    /// `withdraw_call_notification`) and when TDLib removes its notification.
    pub(crate) fn incoming_call_notification(
        title: &str,
        client_id: ClientId,
        call_id: i32,
    ) -> gio::Notification {
        let notification = gio::Notification::new(title);
        notification.set_body(Some(&gettext("Incoming call")));
        notification.set_priority(gio::NotificationPriority::Urgent);
        let target = (client_id, call_id).to_variant();
        notification.add_button_with_target_value(
            &gettext("Accept"),
            &format!("app.{ACTION_ACCEPT}"),
            Some(&target),
        );
        notification.add_button_with_target_value(
            &gettext("Decline"),
            &format!("app.{ACTION_DECLINE}"),
            Some(&target),
        );
        notification
    }

    /// Registers the application actions of the call notification.
    pub(crate) fn register_call_app_actions(app: &Application) {
        for (name, accept) in [(ACTION_ACCEPT, true), (ACTION_DECLINE, false)] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::new("(ii)").unwrap()));
            action.connect_activate(clone!(
                #[weak]
                app,
                move |_, parameter| {
                    let Some((client_id, call_id)) =
                        parameter.and_then(|parameter| parameter.get::<(ClientId, i32)>())
                    else {
                        return;
                    };
                    let Some(manager) = call_manager_of(&app, client_id) else {
                        return;
                    };
                    // The notification may be older than the call it names.
                    let is_current = manager.active_call().is_some_and(|call| {
                        call.id() == call_id && call.is_ringing_incoming()
                    });
                    if !is_current {
                        return;
                    }
                    if accept {
                        manager.accept();
                        if let Some(window) = app
                            .windows()
                            .into_iter()
                            .find(|window| window.is::<CallWindow>())
                        {
                            window.present();
                        }
                    } else {
                        manager.hang_up();
                    }
                }
            ));
            app.add_action(&action);
        }
    }
}

fn call_manager_of(app: &Application, client_id: ClientId) -> Option<model::calls::CallManager> {
    app.client_manager()
        .sessions()
        .into_iter()
        .find(|session| session.client_().id() == client_id)
        .map(|session| session.call_manager())
}

/// The name to show for a participant or a caller.
fn sender_name(session: &model::ClientStateSession, sender_id: i64) -> String {
    if sender_id > 0 {
        crate::strings::user_display_name(&session.user_or_fetch(sender_id), true)
    } else {
        session
            .try_chat(sender_id)
            .map(|chat| chat.title())
            .unwrap_or_else(|| gettext("Chat"))
    }
}

/// The object to give to an avatar for a participant or a caller.
fn sender_object(session: &model::ClientStateSession, sender_id: i64) -> Option<glib::Object> {
    if sender_id > 0 {
        Some(session.user_or_fetch(sender_id).upcast())
    } else {
        session.try_chat(sender_id).map(|chat| chat.upcast())
    }
}
