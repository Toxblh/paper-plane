//! Secret chats: state notice, encryption key page, self-destruct timer and
//! the close/delete actions. TDLib runs the protocol; this is only the UI.
//!
//! Session actions (all take the chat id as an `x` parameter), installed by
//! [`install_actions`]:
//!
//! - `session.show-encryption-key`
//! - `session.set-self-destruct-timer`
//! - `session.close-secret-chat`
//! - `session.delete-secret-chat`
//!
//! Widgets for other modules to embed:
//!
//! - [`SecretChatStateBar`]: `let bar = SecretChatStateBar::new();
//!   bar.set_chat(Some(&chat));` and bind its `is-writable` property to the
//!   composer's `sensitive`.
//! - [`SelfDestructBadge`]: `badge.set_self_destruct(td_message
//!   .self_destruct_type.as_ref(), td_message.self_destruct_in);`
//! - [`timer_button`]: a header button showing the current timer.

mod countdown;
mod identicon;
mod key_page;
mod state_bar;
mod timer;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib;

// The three widgets below are this module's public surface for the chat
// view (see the module docs), which embeds them.
pub(crate) use self::countdown::SelfDestructBadge;
pub(crate) use self::key_page::present_encryption_key;
pub(crate) use self::state_bar::SecretChatStateBar;
pub(crate) use self::timer::present_timer_dialog;
pub(crate) use self::timer::timer_button;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The chat an action was activated for.
fn action_chat(session: &ui::Session, parameter: Option<&glib::Variant>) -> Option<model::Chat> {
    let chat_id = parameter?.get::<i64>()?;
    session.model()?.try_chat(chat_id)
}

/// Installs the secret chat actions on the session widget class.
pub(super) fn install_actions(klass: &mut <super::imp::Session as ObjectSubclass>::Class) {
    let chat_id = Some(glib::VariantTy::INT64);

    klass.install_action("session.show-encryption-key", chat_id, |session, _, param| {
        if let Some(chat) = action_chat(session, param) {
            present_encryption_key(session, &chat);
        }
    });
    klass.install_action(
        "session.set-self-destruct-timer",
        chat_id,
        |session, _, param| {
            if let Some(chat) = action_chat(session, param) {
                present_timer_dialog(session, &chat);
            }
        },
    );
    klass.install_action("session.close-secret-chat", chat_id, |session, _, param| {
        if let Some(chat) = action_chat(session, param) {
            close_secret_chat(session, &chat);
        }
    });
    klass.install_action("session.delete-secret-chat", chat_id, |session, _, param| {
        if let Some(chat) = action_chat(session, param) {
            delete_secret_chat(session, &chat);
        }
    });
}

fn partner_name(secret_chat: &model::SecretChat) -> String {
    secret_chat
        .user()
        .map(|user| user.first_name())
        .unwrap_or_default()
}

/// Asks for confirmation and closes the secret chat (`closeSecretChat`): the
/// history stays, but nobody can write any more.
pub(crate) fn close_secret_chat(session: &ui::Session, chat: &model::Chat) {
    let model::ChatType::Secret(secret_chat) = chat.chat_type() else {
        return;
    };
    let Some(model) = session.model() else {
        return;
    };
    let session = session.clone();
    utils::spawn(async move {
        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Cancel Secret Chat?"),
            &gettext_f(
                "Neither you nor {name} will be able to send messages in this chat any more.",
                &[("name", &partner_name(&secret_chat))],
            ),
            ("cancel", &gettext("_Keep")),
            ("confirm", &gettext("_Cancel Secret Chat")),
        );
        if dialog.choose_future(Some(&session)).await != "confirm" {
            return;
        }
        if let Err(e) =
            tdlib::functions::close_secret_chat(secret_chat.id(), model.client_().id()).await
        {
            log::warn!("Failed to close the secret chat: {e:?}");
            utils::show_toast(&session, e.message);
        }
    });
}

/// Asks for confirmation, closes the secret chat if it is still open and
/// deletes it with its history (`deleteChat`).
pub(crate) fn delete_secret_chat(session: &ui::Session, chat: &model::Chat) {
    let model::ChatType::Secret(secret_chat) = chat.chat_type() else {
        return;
    };
    let Some(model) = session.model() else {
        return;
    };
    let session = session.clone();
    let chat_id = chat.id();
    utils::spawn(async move {
        let dialog = ui::destructive_confirmation_dialog(
            &gettext("Delete Secret Chat?"),
            &gettext_f(
                "The secret chat with {name} and all its messages will be deleted from this device.",
                &[("name", &partner_name(&secret_chat))],
            ),
            ("cancel", &gettext("_Cancel")),
            ("confirm", &gettext("_Delete")),
        );
        if dialog.choose_future(Some(&session)).await != "confirm" {
            return;
        }
        let client_id = model.client_().id();
        if secret_chat.state() != model::SecretChatState::Closed
            && let Err(e) = tdlib::functions::close_secret_chat(secret_chat.id(), client_id).await
        {
            // Deleting still makes sense: TDLib closes what it can.
            log::warn!("Failed to close the secret chat before deleting: {e:?}");
        }
        if let Err(e) = tdlib::functions::delete_chat(chat_id, client_id).await {
            log::warn!("Failed to delete the secret chat: {e:?}");
            utils::show_toast(&session, e.message);
        }
    });
}
