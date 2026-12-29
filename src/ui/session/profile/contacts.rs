//! Contact-related pages: adding or editing a contact, the groups shared
//! with a user, and the list of blocked users.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use crate::expressions;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// The `importedContact` for the entered names and phone number.
fn imported_contact(
    phone_number: &str,
    first_name: &str,
    last_name: &str,
) -> tdlib::types::ImportedContact {
    tdlib::types::ImportedContact {
        phone_number: normalize_phone_number(phone_number),
        first_name: first_name.trim().to_owned(),
        last_name: last_name.trim().to_owned(),
        note: tdlib::types::FormattedText {
            text: String::new(),
            entities: vec![],
        },
    }
}

/// Keeps the digits of a typed phone number ("+1 (555) 123-45-67").
pub(crate) fn normalize_phone_number(phone_number: &str) -> String {
    phone_number.chars().filter(char::is_ascii_digit).collect()
}

/// Adds a contact by phone number (`user` is `None`) or adds/renames the
/// given user as a contact.
pub(crate) fn contact_editor_page(nav: &Nav, user: Option<&model::User>) -> adw::NavigationPage {
    let title = match user {
        Some(user) if user.is_contact() => gettext("Edit Contact"),
        _ => gettext("New Contact"),
    };
    let (page, header, prefs) = super::prefs_page(&title);

    let group = super::group(&prefs, "");
    let first_name = adw::EntryRow::builder()
        .title(gettext("First Name"))
        .text(user.map(|user| user.first_name()).unwrap_or_default())
        .build();
    let last_name = adw::EntryRow::builder()
        .title(gettext("Last Name"))
        .text(user.map(|user| user.last_name()).unwrap_or_default())
        .build();
    let phone = adw::EntryRow::builder()
        .title(gettext("Phone Number"))
        .input_purpose(gtk::InputPurpose::Phone)
        .visible(user.is_none())
        .build();
    group.add(&first_name);
    group.add(&last_name);
    group.add(&phone);

    let share_group = super::group(&prefs, "");
    let share = adw::SwitchRow::builder()
        .title(gettext("Share My Phone Number"))
        .subtitle(gettext("The contact will be able to see your phone number."))
        .visible(user.is_some())
        .build();
    share_group.add(&share);
    share_group.set_visible(user.is_some());

    let save = super::header_action_button(&gettext("Save"));
    header.pack_end(&save);

    let user = user.cloned();
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[weak]
        first_name,
        #[weak]
        last_name,
        #[weak]
        phone,
        #[weak]
        share,
        move |save| {
            let contact = imported_contact(&phone.text(), &first_name.text(), &last_name.text());
            if contact.first_name.is_empty() {
                nav.toast(&gettext("Enter a first name."));
                return;
            }
            if user.is_none() && contact.phone_number.is_empty() {
                nav.toast(&gettext("Enter a phone number."));
                return;
            }

            let client_id = nav.client_id();
            let share_phone_number = share.is_active();
            let user = user.clone();
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[strong]
                nav,
                #[weak]
                save,
                async move {
                    let result = match user {
                        Some(user) => {
                            let mut contact = contact;
                            contact.phone_number = user.phone_number();
                            tdlib::functions::add_contact(
                                user.id(),
                                contact,
                                share_phone_number,
                                client_id,
                            )
                            .await
                            .map(|()| true)
                        }
                        None => tdlib::functions::import_contacts(vec![contact], client_id)
                            .await
                            .map(|tdlib::enums::ImportedContacts::ImportedContacts(imported)| {
                                imported.user_ids.first().is_some_and(|id| *id != 0)
                            }),
                    };
                    save.set_sensitive(true);
                    match result {
                        Ok(true) => {
                            nav.toast(&gettext("Contact saved"));
                            nav.pop();
                        }
                        Ok(false) => nav.toast(&gettext("This phone number is not on Telegram.")),
                        Err(e) => nav.error(&e),
                    }
                }
            ));
        }
    ));

    page
}

/// A row for a chat: avatar, title and a chevron.
fn chat_row(chat: &model::Chat) -> adw::ActionRow {
    let avatar = ui::Avatar::new();
    avatar.set_size(36);
    avatar.set_item(Some(chat.clone().upcast()));
    let row = adw::ActionRow::builder()
        .title(expressions::chat_display_name_str(chat))
        .use_markup(false)
        .activatable(true)
        .build();
    row.add_prefix(&avatar);
    row
}

/// The groups the current user shares with `user_id`.
pub(crate) fn common_groups_page(nav: &Nav, user_id: i64) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Groups in Common"));
    let group = super::group(&prefs, "");

    let client_id = nav.client_id();
    utils::spawn(clone!(
        #[strong]
        nav,
        #[weak]
        group,
        async move {
            let result =
                tdlib::functions::get_groups_in_common(user_id, 0, 100, client_id).await;
            let chats = match result {
                Ok(tdlib::enums::Chats::Chats(chats)) => chats,
                Err(e) => {
                    nav.error(&e);
                    return;
                }
            };
            for chat_id in chats.chat_ids {
                let Some(chat) = nav.session().chat_or_fetch(chat_id).await else {
                    continue;
                };
                let row = chat_row(&chat);
                row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
                row.connect_activated(clone!(
                    #[strong]
                    nav,
                    move |_| nav.push_chat_profile(&chat)
                ));
                group.add(&row);
            }
        }
    ));

    page
}

/// The users and chats on the main block list, each with an unblock button.
pub(crate) fn blocked_users_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Blocked Users"));
    let group = adw::PreferencesGroup::builder()
        .description(gettext(
            "Blocked users can not send you messages or add you to groups.",
        ))
        .build();
    prefs.add(&group);

    let client_id = nav.client_id();
    utils::spawn(clone!(
        #[strong]
        nav,
        #[weak]
        group,
        async move {
            let result = tdlib::functions::get_blocked_message_senders(
                tdlib::enums::BlockList::Main,
                0,
                100,
                client_id,
            )
            .await;
            let senders = match result {
                Ok(tdlib::enums::MessageSenders::MessageSenders(senders)) => senders.senders,
                Err(e) => {
                    nav.error(&e);
                    return;
                }
            };
            if senders.is_empty() {
                group.set_description(Some(&gettext("You have not blocked anyone.")));
            }

            for td_sender in senders {
                let sender = model::MessageSender::new(nav.session(), &td_sender);
                let avatar = ui::Avatar::new();
                avatar.set_size(36);
                avatar.set_item(Some(match &sender {
                    model::MessageSender::User(user) => user.clone().upcast(),
                    model::MessageSender::Chat(chat) => chat.clone().upcast(),
                }));
                let row = adw::ActionRow::builder()
                    .title(strings::message_sender(&sender, true))
                    .use_markup(false)
                    .build();
                row.add_prefix(&avatar);

                let unblock = gtk::Button::builder()
                    .label(gettext("Unblock"))
                    .valign(gtk::Align::Center)
                    .build();
                unblock.connect_clicked(clone!(
                    #[strong]
                    nav,
                    #[weak]
                    row,
                    #[weak]
                    group,
                    move |_| {
                        let td_sender = td_sender.clone();
                        utils::spawn(clone!(
                            #[strong]
                            nav,
                            async move {
                                let result = tdlib::functions::set_message_sender_block_list(
                                    td_sender,
                                    None,
                                    nav.client_id(),
                                )
                                .await;
                                match result {
                                    Ok(()) => group.remove(&row),
                                    Err(e) => nav.error(&e),
                                }
                            }
                        ));
                    }
                ));
                row.add_suffix(&unblock);
                group.add(&row);
            }
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_numbers_keep_only_digits() {
        assert_eq!(normalize_phone_number("+1 (555) 123-45-67"), "15551234567");
        assert_eq!(normalize_phone_number(""), "");
    }

    #[test]
    fn imported_contact_is_trimmed() {
        let contact = imported_contact("+44 20 7946", " Ann ", "");
        assert_eq!(contact.phone_number, "44207946");
        assert_eq!(contact.first_name, "Ann");
        assert!(contact.last_name.is_empty());
    }
}
