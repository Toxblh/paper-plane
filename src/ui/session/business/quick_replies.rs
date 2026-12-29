//! Quick replies: the list of shortcuts and the editor of one shortcut.
//!
//! The shortcuts live in `model::PremiumState`, which the session fills from
//! `updateQuickReplyShortcut*`; the pages redraw on its signals.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use super::Nav;
use super::profile;
use super::run;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;

/// Longest shortcut name the server accepts.
const NAME_LENGTH_MAX: usize = 32;

/// Whether `name` can be a shortcut name: 1–32 characters, letters, digits
/// and underscores only (the full check is `checkQuickReplyShortcutName`).
pub(crate) fn is_valid_shortcut_name(name: &str) -> bool {
    let length = name.chars().count();
    (1..=NAME_LENGTH_MAX).contains(&length) && name.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// A one-line preview of a quick reply message.
pub(crate) fn message_preview(content: &tdlib::enums::MessageContent) -> String {
    use tdlib::enums::MessageContent::*;
    let text = match content {
        MessageText(data) => data.text.text.clone(),
        MessagePhoto(data) => caption_or(&data.caption.text, gettext("Photo")),
        MessageVideo(data) => caption_or(&data.caption.text, gettext("Video")),
        MessageAnimation(data) => caption_or(&data.caption.text, gettext("GIF")),
        MessageDocument(data) => caption_or(&data.caption.text, gettext("File")),
        MessageAudio(data) => caption_or(&data.caption.text, gettext("Audio")),
        MessageVoiceNote(data) => caption_or(&data.caption.text, gettext("Voice message")),
        MessageSticker(data) => format!("{} {}", data.sticker.emoji, gettext("Sticker")),
        // Quick replies are text and media; anything else is just named.
        _ => gettext("Message"),
    };
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn caption_or(caption: &str, fallback: String) -> String {
    if caption.trim().is_empty() {
        fallback
    } else {
        caption.to_owned()
    }
}

/// Disconnects `handler` from the premium state when `owner` goes away.
fn disconnect_with(
    owner: &impl IsA<gtk::Widget>,
    state: &model::PremiumState,
    handler: glib::SignalHandlerId,
) {
    let state = state.downgrade();
    let handler = RefCell::new(Some(handler));
    owner.connect_destroy(move |_| {
        if let (Some(state), Some(handler)) = (state.upgrade(), handler.take()) {
            state.disconnect(handler);
        }
    });
}

pub(super) fn quick_replies_page(nav: &Nav) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&gettext("Quick Replies"));
    let client_id = nav.client_id();

    let actions = adw::PreferencesGroup::new();
    let create = profile::button_row(&gettext("New Quick Reply"), false);
    actions.add(&create);
    prefs.add(&actions);
    create.connect_activated({
        let nav = nav.clone();
        move |_| nav.push(&new_shortcut_page(&nav))
    });

    let group = profile::group(&prefs, &gettext("Shortcuts"));
    group.set_description(Some(&gettext(
        "Type “/” and the shortcut's name in a chat to send its messages.",
    )));
    let empty = profile::property_row(
        &gettext("No Quick Replies"),
        &gettext("Shortcuts you create will appear here."),
    );
    group.add(&empty);

    let state = nav.session().premium_state();
    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Default::default();
    let rebuild = {
        let nav = nav.clone();
        let group = group.downgrade();
        let empty = empty.downgrade();
        let rows = rows.clone();
        move |state: &model::PremiumState| {
            let (Some(group), Some(empty)) = (group.upgrade(), empty.upgrade()) else {
                return;
            };
            for row in rows.take() {
                group.remove(&row);
            }
            let shortcuts = state.quick_reply_shortcuts();
            empty.set_visible(shortcuts.is_empty());
            for shortcut in shortcuts {
                let count = ngettext_f(
                    "{count} message",
                    "{count} messages",
                    shortcut.message_count.max(0) as u32,
                    &[("count", &shortcut.message_count.to_string())],
                );
                let preview = message_preview(&shortcut.first_message.content);
                let row = profile::link_row(
                    &format!("/{}", shortcut.name),
                    &format!("{count} · {preview}"),
                    None,
                );
                row.set_subtitle_lines(1);
                let nav = nav.clone();
                row.connect_activated(move |_| nav.push(&shortcut_page(&nav, &shortcut)));
                group.add(&row);
                rows.borrow_mut().push(row);
            }
        }
    };
    rebuild(&state);
    let handler = state.connect_quick_replies_changed(rebuild);
    disconnect_with(&page, &state, handler);

    run(nav, async move {
        tdlib::functions::load_quick_reply_shortcuts(client_id).await
    });
    page
}

fn new_shortcut_page(nav: &Nav) -> adw::NavigationPage {
    let (page, header, prefs) = profile::prefs_page(&gettext("New Quick Reply"));
    let group = adw::PreferencesGroup::new();
    group.set_description(Some(&gettext(
        "The name may contain letters, digits and underscores.",
    )));
    let name = adw::EntryRow::builder()
        .title(gettext("Shortcut Name"))
        .build();
    let text = adw::EntryRow::builder()
        .title(gettext("Message Text"))
        .build();
    group.add(&name);
    group.add(&text);
    prefs.add(&group);
    name.connect_changed(|name| {
        if name.text().is_empty() || is_valid_shortcut_name(&name.text()) {
            name.remove_css_class("error");
        } else {
            name.add_css_class("error");
        }
    });

    let save = profile::header_action_button(&gettext("Create"));
    header.pack_end(&save);
    save.connect_clicked({
        let nav = nav.clone();
        move |_| {
            let shortcut_name = name.text().trim().trim_start_matches('/').to_owned();
            let message = text.text().trim().to_owned();
            if !is_valid_shortcut_name(&shortcut_name) {
                nav.toast(&gettext(
                    "Use 1–32 letters, digits or underscores for the name",
                ));
                return;
            }
            if message.is_empty() {
                nav.toast(&gettext("Enter the message text"));
                return;
            }
            let client_id = nav.client_id();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::check_quick_reply_shortcut_name(
                        shortcut_name.clone(),
                        client_id,
                    )
                    .await?;
                    add_text_message(shortcut_name, message, client_id).await?;
                    nav.pop();
                    Ok(())
                }
            });
        }
    });
    page
}

async fn add_text_message(
    shortcut_name: String,
    text: String,
    client_id: i32,
) -> Result<(), tdlib::types::Error> {
    let content =
        tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
            text: tdlib::types::FormattedText {
                text,
                entities: Vec::new(),
            },
            link_preview_options: None,
            clear_draft: false,
        });
    tdlib::functions::add_quick_reply_shortcut_message(shortcut_name, 0, content, client_id)
        .await?;
    Ok(())
}

fn shortcut_page(nav: &Nav, shortcut: &tdlib::types::QuickReplyShortcut) -> adw::NavigationPage {
    let (page, _header, prefs) = profile::prefs_page(&format!("/{}", shortcut.name));
    let client_id = nav.client_id();
    let shortcut_id = shortcut.id;
    let shortcut_name = shortcut.name.clone();

    // Name.
    let name_group = profile::group(&prefs, &gettext("Name"));
    let name = adw::EntryRow::builder()
        .title(gettext("Shortcut Name"))
        .text(shortcut.name.as_str())
        .show_apply_button(true)
        .build();
    name_group.add(&name);
    name.connect_apply({
        let nav = nav.clone();
        move |name| {
            let new_name = name.text().trim().trim_start_matches('/').to_owned();
            if !is_valid_shortcut_name(&new_name) {
                nav.toast(&gettext(
                    "Use 1–32 letters, digits or underscores for the name",
                ));
                return;
            }
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::set_quick_reply_shortcut_name(
                        shortcut_id,
                        new_name,
                        client_id,
                    )
                    .await?;
                    nav.toast(&gettext("Renamed"));
                    Ok(())
                }
            });
        }
    });

    // Messages.
    let messages_group = profile::group(&prefs, &gettext("Messages"));
    let state = nav.session().premium_state();
    let rows: Rc<RefCell<Vec<adw::ActionRow>>> = Default::default();
    let rebuild = {
        let nav = nav.clone();
        let group = messages_group.downgrade();
        let rows = rows.clone();
        move |state: &model::PremiumState, changed_id: i32| {
            if changed_id != shortcut_id {
                return;
            }
            let Some(group) = group.upgrade() else {
                return;
            };
            for row in rows.take() {
                group.remove(&row);
            }
            for message in state.quick_reply_messages(shortcut_id) {
                let row = adw::ActionRow::builder()
                    .title(message_preview(&message.content))
                    .use_markup(false)
                    .title_lines(3)
                    .build();
                let delete = gtk::Button::builder()
                    .icon_name("user-trash-symbolic")
                    .tooltip_text(gettext("Delete Message"))
                    .valign(gtk::Align::Center)
                    .build();
                delete.add_css_class("flat");
                let nav = nav.clone();
                let message_id = message.id;
                delete.connect_clicked(move |_| {
                    run(&nav, async move {
                        tdlib::functions::delete_quick_reply_shortcut_messages(
                            shortcut_id,
                            vec![message_id],
                            client_id,
                        )
                        .await
                    });
                });
                row.add_suffix(&delete);
                group.add(&row);
                rows.borrow_mut().push(row);
            }
        }
    };
    rebuild(&state, shortcut_id);
    let handler = state.connect_quick_reply_messages_changed(rebuild);
    disconnect_with(&page, &state, handler);
    run(nav, async move {
        tdlib::functions::load_quick_reply_shortcut_messages(shortcut_id, client_id).await
    });

    // Add a message.
    let add_group = profile::group(&prefs, &gettext("Add a Message"));
    let text = adw::EntryRow::builder()
        .title(gettext("Message Text"))
        .show_apply_button(true)
        .build();
    add_group.add(&text);
    text.connect_apply({
        let nav = nav.clone();
        let shortcut_name = shortcut_name.clone();
        move |text| {
            let message = text.text().trim().to_owned();
            if message.is_empty() {
                return;
            }
            text.set_text("");
            let shortcut_name = shortcut_name.clone();
            run(&nav, async move {
                add_text_message(shortcut_name, message, client_id).await
            });
        }
    });

    // Send and delete.
    let actions = adw::PreferencesGroup::new();
    let send = profile::button_row(&gettext("Send to the Open Chat"), false);
    send.connect_activated({
        let nav = nav.clone();
        move |_| {
            let chat = nav
                .ui_session()
                .and_then(|session| session.imp().content.chat());
            let Some(chat) = chat else {
                nav.toast(&gettext("Open a chat first"));
                return;
            };
            let chat_id = chat.id();
            let title = chat.title();
            run(&nav, {
                let nav = nav.clone();
                async move {
                    tdlib::functions::send_quick_reply_shortcut_messages(
                        chat_id,
                        shortcut_id,
                        0,
                        client_id,
                    )
                    .await?;
                    nav.toast(&gettext_f("Sent to {chat}", &[("chat", &title)]));
                    Ok(())
                }
            });
        }
    });
    actions.add(&send);

    let delete = profile::button_row(&gettext("Delete Quick Reply"), true);
    delete.connect_activated({
        let nav = nav.clone();
        move |_| {
            run(&nav, {
                let nav = nav.clone();
                let shortcut_name = shortcut_name.clone();
                async move {
                    let confirmed = profile::confirm(
                        &nav,
                        &gettext("Delete the Quick Reply?"),
                        &gettext_f(
                            "The shortcut /{name} and its messages will be deleted.",
                            &[("name", &shortcut_name)],
                        ),
                        &gettext("_Delete"),
                    )
                    .await;
                    if confirmed {
                        tdlib::functions::delete_quick_reply_shortcut(shortcut_id, client_id)
                            .await?;
                        nav.pop();
                    }
                    Ok(())
                }
            });
        }
    });
    actions.add(&delete);
    prefs.add(&actions);

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_names() {
        assert!(is_valid_shortcut_name("hello"));
        assert!(is_valid_shortcut_name("away_2"));
        assert!(is_valid_shortcut_name("привет"));
        assert!(is_valid_shortcut_name(&"a".repeat(32)));
        assert!(!is_valid_shortcut_name(""));
        assert!(!is_valid_shortcut_name(&"a".repeat(33)));
        assert!(!is_valid_shortcut_name("two words"));
        assert!(!is_valid_shortcut_name("/slash"));
    }

    #[test]
    fn previews_are_one_line() {
        assert_eq!(
            caption_or("Hello,\n  world", "Photo".into()),
            "Hello,\n  world"
        );
        assert_eq!(caption_or("  ", "Photo".into()), "Photo");
        let content = tdlib::enums::MessageContent::MessageText(tdlib::types::MessageText {
            text: tdlib::types::FormattedText {
                text: "Hello,\n  world".into(),
                entities: vec![],
            },
            link_preview: None,
            link_preview_options: None,
        });
        assert_eq!(message_preview(&content), "Hello, world");
        assert_eq!(
            message_preview(&tdlib::enums::MessageContent::MessageExpiredPhoto),
            "Message"
        );
    }
}
