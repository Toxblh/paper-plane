//! The banners above the chat list: the "Is it you?" question for a new
//! login (`updateUnconfirmedSession`) and the server's suggested actions
//! (`updateSuggestedActions`).
//!
//! One box per session, rebuilt whenever either changes. A banner is a card
//! with a title, a wrapping description and a row of buttons that share the
//! width, so it stays usable in a 360 px wide sidebar.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::SuggestedAction;

use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Whether a banner exists for a suggested action. The others need flows
/// this client does not have (passkeys, login email, broadcast groups) or
/// are hints of the mobile apps.
pub(crate) fn is_shown(action: &SuggestedAction) -> bool {
    match action {
        SuggestedAction::EnableArchiveAndMuteNewChats
        | SuggestedAction::CheckPassword
        | SuggestedAction::CheckPhoneNumber
        | SuggestedAction::SetPassword(_)
        | SuggestedAction::UpgradePremium
        | SuggestedAction::RestorePremium
        | SuggestedAction::SubscribeToAnnualPremium
        | SuggestedAction::GiftPremiumForChristmas
        | SuggestedAction::ExtendPremium(_)
        | SuggestedAction::SetBirthdate
        | SuggestedAction::SetProfilePhoto
        | SuggestedAction::Custom(_) => true,
        SuggestedAction::ViewChecksHint
        | SuggestedAction::ConvertToBroadcastGroup(_)
        | SuggestedAction::ExtendStarSubscriptions
        | SuggestedAction::SetLoginEmailAddress(_)
        | SuggestedAction::AddLoginPasskey => false,
    }
}

/// The suggestion to show: one at a time, in the server's order.
pub(crate) fn first_shown(actions: &[SuggestedAction]) -> Option<&SuggestedAction> {
    actions.iter().find(|action| is_shown(action))
}

/// A card with a title, a description and buttons.
fn card(title: &str, body: &str) -> (gtk::Box, gtk::Box) {
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .margin_start(8)
        .margin_end(8)
        .css_classes(["card", "sidebar-banner"])
        .build();
    card.append(
        &gtk::Label::builder()
            .label(title)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["heading"])
            .build(),
    );
    if !body.is_empty() {
        card.append(
            &gtk::Label::builder()
                .label(body)
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .css_classes(["dim-label"])
                .build(),
        );
    }
    let buttons = gtk::Box::builder()
        .spacing(6)
        .homogeneous(true)
        .margin_top(2)
        .build();
    card.append(&buttons);
    (card, buttons)
}

fn button(label: &str, style: Option<&str>) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .hexpand(true)
        .build();
    if let Some(child) = button.child().and_downcast::<gtk::Label>() {
        child.set_ellipsize(gtk::pango::EllipsizeMode::End);
    }
    if let Some(style) = style {
        button.add_css_class(style);
    }
    button
}

fn show_error(widget: &impl IsA<gtk::Widget>, context: &str, error: &tdlib::types::Error) {
    log::warn!("{context}: {error:?}");
    utils::show_toast(widget, format!("{context}: {}", error.message));
}

/// "Is it you?" for the first unconfirmed session.
fn unconfirmed_session_card(
    session: &model::ClientStateSession,
    unconfirmed: &tdlib::types::UnconfirmedSession,
) -> gtk::Box {
    let place = if unconfirmed.location.is_empty() {
        unconfirmed.device_model.clone()
    } else if unconfirmed.device_model.is_empty() {
        unconfirmed.location.clone()
    } else {
        format!("{}, {}", unconfirmed.device_model, unconfirmed.location)
    };
    let body = gettext_f(
        "New login on {date}: {place}. If this was not you, the session is ended at once.",
        &[
            ("date", &strings::format_date_time(unconfirmed.date)),
            ("place", &place),
        ],
    );
    let (card, buttons) = card(&gettext("Someone just got access to your messages!"), &body);

    let yes = button(&gettext("Yes, It's Me"), None);
    let no = button(&gettext("No, It's Not Me"), Some("destructive-action"));
    buttons.append(&yes);
    buttons.append(&no);

    let client_id = session.client_().id();
    let session_type = unconfirmed.r#type.clone();
    let answer = move |card: gtk::Box, is_me: bool| {
        let session_type = session_type.clone();
        // One answer per question: TDLib replaces the banner through
        // `updateUnconfirmedSession` once the request went through.
        card.set_sensitive(false);
        // The card is gone by the time the answer is acknowledged; toasts
        // are shown from the banner area, which stays.
        let anchor = card.parent().unwrap_or_else(|| card.clone().upcast());
        utils::spawn(async move {
            use tdlib::enums::SessionType;
            use tdlib::functions;

            let result = match (session_type, is_me) {
                (SessionType::Device(data), true) => {
                    functions::confirm_session(data.session_id, client_id).await
                }
                (SessionType::Device(data), false) => {
                    functions::terminate_session(data.session_id, client_id).await
                }
                (SessionType::ConnectedBot(data), true) => {
                    functions::confirm_business_connected_bot(data.bot_user_id, client_id).await
                }
                (SessionType::ConnectedBot(data), false) => {
                    functions::delete_business_connected_bot(data.bot_user_id, client_id).await
                }
            };
            match result {
                Ok(()) if is_me => {}
                Ok(()) => utils::show_toast(
                    &anchor,
                    gettext("The session was ended. Check your devices in Privacy and Security."),
                ),
                Err(e) => {
                    card.set_sensitive(true);
                    show_error(&anchor, &gettext("Failed to answer"), &e);
                }
            }
        });
    };
    yes.connect_clicked(clone!(
        #[weak]
        card,
        #[strong]
        answer,
        move |_| answer(card, true)
    ));
    no.connect_clicked(clone!(
        #[weak]
        card,
        move |_| answer(card, false)
    ));

    card
}

fn hide(widget: &impl IsA<gtk::Widget>, client_id: i32, action: SuggestedAction) {
    let widget = widget.as_ref().clone();
    widget.set_sensitive(false);
    utils::spawn(async move {
        // On success TDLib removes the action through
        // `updateSuggestedActions`, which rebuilds the banners.
        if let Err(e) = tdlib::functions::hide_suggested_action(action, client_id).await {
            widget.set_sensitive(true);
            show_error(&widget, &gettext("Failed to hide the suggestion"), &e);
        }
    });
}

/// Asks for the two-step verification password and verifies it with
/// `getRecoveryEmailAddress` ("can be used to verify a password").
async fn check_password(card: gtk::Box, client_id: i32) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Your Password"))
        .body(gettext(
            "Enter your two-step verification password to make sure you still remember it.",
        ))
        .default_response("check")
        .close_response("cancel")
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("check", &gettext("C_heck"))]);
    dialog.set_response_appearance("check", adw::ResponseAppearance::Suggested);
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    dialog.set_extra_child(Some(&entry));

    if dialog.choose_future(Some(&card)).await != "check" {
        return;
    }
    let password = entry.text().to_string();
    if password.is_empty() {
        return;
    }
    match tdlib::functions::get_recovery_email_address(password, client_id).await {
        Ok(_) => {
            utils::show_toast(&card, gettext("That is the right password"));
            hide(&card, client_id, SuggestedAction::CheckPassword);
        }
        Err(e) if e.message.contains("PASSWORD_HASH_INVALID") => {
            utils::show_toast(
                &card,
                gettext("Wrong password. You can reset it in Privacy and Security."),
            );
        }
        Err(e) => show_error(&card, &gettext("Failed to check the password"), &e),
    }
}

async fn enable_archive_and_mute(card: gtk::Box, client_id: i32) {
    use tdlib::functions;

    let result = async {
        let tdlib::enums::ArchiveChatListSettings::ArchiveChatListSettings(mut settings) =
            functions::get_archive_chat_list_settings(client_id).await?;
        settings.archive_and_mute_new_chats_from_unknown_users = true;
        functions::set_archive_chat_list_settings(settings, client_id).await
    }
    .await;
    match result {
        Ok(()) => {
            utils::show_toast(
                &card,
                gettext("New chats from unknown users are archived and muted"),
            );
            hide(
                &card,
                client_id,
                SuggestedAction::EnableArchiveAndMuteNewChats,
            );
        }
        Err(e) => show_error(&card, &gettext("Failed to change the setting"), &e),
    }
}

/// Opens the preferences on one of their pages.
fn open_preferences(widget: &impl IsA<gtk::Widget>, tag: &str) {
    let Some(session) = utils::ancestor::<_, ui::Session>(widget) else {
        return;
    };
    let preferences = ui::PreferencesWindow::new(&session);
    preferences.present(Some(&session));
    preferences.open_page(tag);
}

fn activate(widget: &impl IsA<gtk::Widget>, action_name: &str) {
    if let Err(e) = widget.activate_action(action_name, None) {
        log::warn!("Failed to activate {action_name}: {e}");
    }
}

/// The banner of a suggested action, `None` when it has none (`is_shown`).
fn suggested_action_card(
    session: &model::ClientStateSession,
    action: &SuggestedAction,
) -> Option<gtk::Box> {
    let client_id = session.client_().id();

    // Title, description, the label of the main button.
    let (title, body, primary) = match action {
        SuggestedAction::EnableArchiveAndMuteNewChats => (
            gettext("Archive and Mute New Chats"),
            gettext("Chats from people who are not in your contacts go to the archive, muted."),
            gettext("Enable"),
        ),
        SuggestedAction::CheckPassword => (
            gettext("Do You Remember Your Password?"),
            gettext("Check that you still know your two-step verification password."),
            gettext("Check"),
        ),
        SuggestedAction::CheckPhoneNumber => (
            gettext("Is This Still Your Number?"),
            gettext_f(
                "Keep {number} up to date so you can always log in.",
                &[(
                    "number",
                    &format!("+{}", session.me_().phone_number().trim_start_matches('+')),
                )],
            ),
            gettext("Change"),
        ),
        SuggestedAction::SetPassword(data) => (
            gettext("Set a Password"),
            if data.authorization_delay > 0 {
                gettext_f(
                    "Without a two-step verification password you can only log in again after {days} days.",
                    &[("days", &data.authorization_delay.to_string())],
                )
            } else {
                gettext("Protect your account with a two-step verification password.")
            },
            gettext("Set"),
        ),
        SuggestedAction::UpgradePremium | SuggestedAction::SubscribeToAnnualPremium => (
            gettext("Telegram Premium for a Year"),
            gettext("Pay annually and save on your subscription."),
            gettext("View"),
        ),
        SuggestedAction::RestorePremium => (
            gettext("Restore Telegram Premium"),
            gettext("Your subscription has expired."),
            gettext("View"),
        ),
        SuggestedAction::ExtendPremium(_) => (
            gettext("Telegram Premium Is Expiring"),
            gettext("Extend your subscription to keep its features."),
            gettext("Extend"),
        ),
        SuggestedAction::GiftPremiumForChristmas => (
            gettext("Gift Telegram Premium"),
            gettext("Give your friends a subscription for the holidays."),
            gettext("View"),
        ),
        SuggestedAction::SetBirthdate => (
            gettext("Add Your Birthday"),
            gettext("Let your contacts know when you are celebrating."),
            gettext("Set"),
        ),
        SuggestedAction::SetProfilePhoto => (
            gettext("Set a Profile Photo"),
            gettext("Help your friends recognize you."),
            gettext("Set"),
        ),
        SuggestedAction::Custom(data) => (
            data.title.text.clone(),
            data.description.text.clone(),
            gettext("Open"),
        ),
        SuggestedAction::ViewChecksHint
        | SuggestedAction::ConvertToBroadcastGroup(_)
        | SuggestedAction::ExtendStarSubscriptions
        | SuggestedAction::SetLoginEmailAddress(_)
        | SuggestedAction::AddLoginPasskey => return None,
    };

    let (card, buttons) = card(&title, &body);
    let primary = button(&primary, Some("suggested-action"));
    // "Yes" for the phone number question, "Not Now" for everything else.
    let dismiss = button(
        &if matches!(action, SuggestedAction::CheckPhoneNumber) {
            gettext("Yes")
        } else {
            gettext("Not Now")
        },
        None,
    );
    buttons.append(&dismiss);
    buttons.append(&primary);

    dismiss.connect_clicked(clone!(
        #[weak]
        card,
        #[strong]
        action,
        move |_| hide(&card, client_id, action.clone())
    ));
    primary.connect_clicked(clone!(
        #[weak]
        card,
        #[weak]
        session,
        #[strong]
        action,
        move |_| match &action {
            SuggestedAction::EnableArchiveAndMuteNewChats => {
                utils::spawn(enable_archive_and_mute(card, client_id));
            }
            SuggestedAction::CheckPassword => utils::spawn(check_password(card, client_id)),
            SuggestedAction::CheckPhoneNumber => {
                if let Some(parent) = utils::ancestor::<_, ui::Session>(&card) {
                    ui::session::settings::present_change_phone_number(&parent, &session);
                }
            }
            SuggestedAction::SetPassword(_) => open_preferences(&card, "two-step"),
            SuggestedAction::UpgradePremium
            | SuggestedAction::SubscribeToAnnualPremium
            | SuggestedAction::RestorePremium
            | SuggestedAction::GiftPremiumForChristmas => activate(&card, "session.show-premium"),
            SuggestedAction::ExtendPremium(data) => {
                let opened = !data.manage_premium_subscription_url.is_empty()
                    && utils::ancestor::<_, ui::Session>(&card).is_some_and(|session| {
                        session.open_link(&data.manage_premium_subscription_url)
                    });
                if !opened {
                    activate(&card, "session.show-premium");
                }
            }
            SuggestedAction::SetBirthdate | SuggestedAction::SetProfilePhoto => {
                activate(&card, "session.edit-profile")
            }
            SuggestedAction::Custom(data) => {
                if let Some(session) = utils::ancestor::<_, ui::Session>(&card) {
                    session.open_link(&data.url);
                }
            }
            SuggestedAction::ViewChecksHint
            | SuggestedAction::ConvertToBroadcastGroup(_)
            | SuggestedAction::ExtendStarSubscriptions
            | SuggestedAction::SetLoginEmailAddress(_)
            | SuggestedAction::AddLoginPasskey => {}
        }
    ));

    Some(card)
}

fn rebuild(container: &gtk::Box, session: &model::ClientStateSession) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
    if let Some(unconfirmed) = session.unconfirmed_session() {
        container.append(&unconfirmed_session_card(session, &unconfirmed));
    }
    if let Some(card) = first_shown(&session.suggested_actions())
        .and_then(|action| suggested_action_card(session, action))
    {
        container.append(&card);
    }
    container.set_visible(container.first_child().is_some());
}

/// The banner area for `session`; hidden while there is nothing to show.
pub(crate) fn new(session: &model::ClientStateSession) -> gtk::Box {
    let container = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    rebuild(&container, session);

    let on_change = clone!(
        #[weak]
        container,
        move |session: &model::ClientStateSession| rebuild(&container, session)
    );
    let handlers = vec![
        session.connect_unconfirmed_session_changed(on_change.clone()),
        session.connect_suggested_actions_changed(on_change),
    ];
    let handlers = std::cell::RefCell::new(handlers);
    container.connect_destroy(clone!(
        #[weak]
        session,
        move |_| {
            for id in handlers.take() {
                session.disconnect(id);
            }
        }
    ));

    container
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_supported_suggestion_is_shown() {
        let actions = [
            SuggestedAction::ViewChecksHint,
            SuggestedAction::AddLoginPasskey,
            SuggestedAction::CheckPassword,
            SuggestedAction::SetBirthdate,
        ];
        assert_eq!(first_shown(&actions), Some(&SuggestedAction::CheckPassword));
    }

    #[test]
    fn unsupported_suggestions_show_nothing() {
        assert_eq!(first_shown(&[]), None);
        assert_eq!(
            first_shown(&[
                SuggestedAction::ViewChecksHint,
                SuggestedAction::ExtendStarSubscriptions,
            ]),
            None
        );
    }
}
