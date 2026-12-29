//! Dialogs the server asks for: service notifications
//! (`updateServiceNotification`) and new terms of service
//! (`updateTermsOfService`).
//!
//! Both wait on the session model until the session's widget is on screen,
//! then are shown one after the other.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The reason TDLib prescribes for deleting the account over declined terms.
const DECLINE_REASON: &str = "Decline ToS update";

/// The dialog body for a service notification: Pango markup.
fn notification_markup(content: tdlib::enums::MessageContent) -> String {
    match content {
        tdlib::enums::MessageContent::MessageText(data) => utils::parse_formatted_text(data.text),
        other => {
            // The server sends text; anything else has no dialog form.
            log::warn!("Service notification with unexpected content: {other:?}");
            glib::markup_escape_text(&gettext("Telegram sent a notification this version can not show."))
                .into()
        }
    }
}

async fn show_service_notification(
    session: &ui::Session,
    client_id: i32,
    notification: model::ServiceNotification,
) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Telegram"))
        .body(notification_markup(notification.content))
        .body_use_markup(true)
        .build();

    match notification.kind {
        model::ServiceNotificationKind::Info => {
            dialog.add_response("ok", &gettext("_OK"));
            dialog.set_default_response(Some("ok"));
            dialog.set_close_response("ok");
            dialog.choose_future(Some(session)).await;
        }
        model::ServiceNotificationKind::AuthKeyDrop => {
            dialog.add_responses(&[
                ("cancel", &gettext("_Cancel")),
                ("log-out", &gettext("_Log Out")),
            ]);
            dialog.set_response_appearance("log-out", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            if dialog.choose_future(Some(session)).await == "log-out" {
                // "if user presses the second, all local data must be
                // destroyed using Destroy method".
                if let Err(e) = tdlib::functions::destroy(client_id).await {
                    log::warn!("Failed to destroy the local data: {e:?}");
                    utils::show_toast(
                        session,
                        gettext_f("Failed to log out: {error}", &[("error", &e.message)]),
                    );
                }
            }
        }
    }
}

/// Asks to confirm deleting the account (with the two-step verification
/// password when one is set). Resolves to the password on confirmation.
async fn confirm_account_deletion(session: &ui::Session, client_id: i32) -> Option<String> {
    let has_password = match tdlib::functions::get_password_state(client_id).await {
        Ok(tdlib::enums::PasswordState::PasswordState(state)) => state.has_password,
        Err(e) => {
            log::warn!("Failed to load the password state: {e:?}");
            false
        }
    };

    let dialog = ui::destructive_confirmation_dialog(
        &gettext("Delete Your Account?"),
        &gettext(
            "Telegram can only be used with the terms of service accepted. Declining them deletes your account with all of its messages, groups and contacts. This cannot be undone.",
        ),
        ("back", &gettext("_Back")),
        ("delete", &gettext("_Delete Account")),
    );
    let password_entry = gtk::PasswordEntry::builder()
        .placeholder_text(gettext("Two-step verification password"))
        .show_peek_icon(true)
        .build();
    if has_password {
        dialog.set_extra_child(Some(&password_entry));
        dialog.set_response_enabled("delete", false);
        password_entry.connect_changed(clone!(
            #[weak]
            dialog,
            move |entry| dialog.set_response_enabled("delete", !entry.text().is_empty())
        ));
    }

    (dialog.choose_future(Some(session)).await == "delete")
        .then(|| password_entry.text().to_string())
}

/// Shows the pending terms of service. Returns `false` when the user put the
/// decision off (only possible when the server does not require a popup).
async fn show_terms_of_service(
    session: &ui::Session,
    model: &model::ClientStateSession,
    pending: model::PendingTermsOfService,
) -> bool {
    let client_id = model.client_().id();
    let blocking = pending.terms.show_popup;

    loop {
        // Off screen (another account was switched to) nothing can be asked;
        // the caller comes back when the session is mapped again.
        if !session.is_mapped() {
            return true;
        }
        let mut body = utils::parse_formatted_text(pending.terms.text.clone());
        if pending.terms.min_user_age > 0 {
            body.push_str("\n\n");
            body.push_str(&glib::markup_escape_text(&gettext_f(
                "By accepting you confirm that you are at least {age} years old.",
                &[("age", &pending.terms.min_user_age.to_string())],
            )));
        }
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Terms of Service"))
            .body(body)
            .body_use_markup(true)
            // A wide dialog reads better; it still shrinks to a phone.
            .prefer_wide_layout(true)
            .build();
        // Escape closes an alert dialog with its close response. Terms
        // that must be answered are simply shown again then.
        dialog.set_close_response("later");
        if !blocking {
            dialog.add_response("later", &gettext("_Later"));
        }
        dialog.add_responses(&[
            ("decline", &gettext("_Decline")),
            ("accept", &gettext("_Accept")),
        ]);
        dialog.set_response_appearance("decline", adw::ResponseAppearance::Destructive);
        dialog.set_response_appearance("accept", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("accept"));

        let response = dialog.choose_future(Some(session)).await;

        match response.as_str() {
            "accept" => {
                match tdlib::functions::accept_terms_of_service(pending.id.clone(), client_id)
                    .await
                {
                    Ok(()) => {
                        model.clear_terms_of_service(&pending.id);
                        return true;
                    }
                    Err(e) => {
                        log::warn!("Failed to accept the terms of service: {e:?}");
                        utils::show_toast(
                            session,
                            gettext_f(
                                "Failed to accept the terms: {error}",
                                &[("error", &e.message)],
                            ),
                        );
                        if !blocking {
                            return false;
                        }
                        // Ask again rather than leave a required answer open.
                    }
                }
            }
            "decline" => {
                if let Some(password) = confirm_account_deletion(session, client_id).await {
                    match tdlib::functions::delete_account(
                        DECLINE_REASON.to_owned(),
                        password,
                        client_id,
                    )
                    .await
                    {
                        // The authorization state takes it from here.
                        Ok(()) => {
                            model.clear_terms_of_service(&pending.id);
                            return true;
                        }
                        Err(e) => {
                            log::warn!("Failed to delete the account: {e:?}");
                            utils::show_toast(
                                session,
                                gettext_f(
                                    "Failed to delete the account: {error}",
                                    &[("error", &e.message)],
                                ),
                            );
                        }
                    }
                }
                // "Back", or the deletion failed: the terms are shown again.
            }
            _ if blocking => {}
            _ => return false,
        }
    }
}

/// Shows everything that is waiting, one dialog at a time.
async fn run(session: &ui::Session, model: &model::ClientStateSession, postponed: &Cell<bool>) {
    loop {
        // Only a session on screen can show a dialog; `map` resumes.
        if !session.is_mapped() {
            return;
        }
        if let Some(notification) = model.take_service_notification() {
            show_service_notification(session, model.client_().id(), notification).await;
            continue;
        }
        if !postponed.get()
            && let Some(pending) = model.pending_terms_of_service()
        {
            if !show_terms_of_service(session, model, pending).await {
                // "Later": not again before the next update or restart.
                postponed.set(true);
            }
            continue;
        }
        return;
    }
}

/// Starts watching the session model for server prompts.
pub(super) fn setup(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };

    let running = Rc::new(Cell::new(false));
    let postponed = Rc::new(Cell::new(false));
    let start = clone!(
        #[weak]
        session,
        #[weak]
        model,
        #[strong]
        postponed,
        move || {
            if running.replace(true) {
                return;
            }
            let (running, postponed) = (running.clone(), postponed.clone());
            utils::spawn(async move {
                run(&session, &model, &postponed).await;
                running.set(false);
            });
        }
    );

    let handlers = vec![
        model.connect_service_notification({
            let start = start.clone();
            move |_| start()
        }),
        model.connect_terms_of_service_changed({
            let start = start.clone();
            let postponed = postponed.clone();
            move |_| {
                // New terms are a new question.
                postponed.set(false);
                start()
            }
        }),
    ];
    session.connect_map(move |_| start());

    let handlers = std::cell::RefCell::new(handlers);
    session.connect_destroy(clone!(
        #[weak]
        model,
        move |_| {
            for id in handlers.take() {
                model.disconnect(id);
            }
        }
    ));
}
