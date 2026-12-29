//! The "Links" page of the folder editor: the folder's invite links
//! (`getChatFolderInviteLinks`), creating one for every chat of the folder
//! that can be shared, copying and revoking.

use adw::prelude::*;
use gettextrs::gettext;
use gettextrs::ngettext;
use glib::clone;
use gtk::glib;

use crate::ui;
use crate::utils;

/// The subtitle of a link row: its name, if any, and how many chats it shares.
fn link_subtitle(name: &str, chat_count: usize) -> String {
    let chats = ngettext("{} chat", "{} chats", chat_count as u32)
        .replace("{}", &chat_count.to_string());
    if name.is_empty() {
        chats
    } else {
        format!("{name} · {chats}")
    }
}

/// Adds the page to the editor's view stack.
pub(super) fn add_page(stack: &adw::ViewStack, session: &ui::Session, chat_folder_id: i32) {
    let Some(client_id) = session.model().map(|model| model.client_().id()) else {
        return;
    };

    let group = adw::PreferencesGroup::builder()
        .title(gettext("Invite Links"))
        .description(gettext(
            "Share the folder with a link. Everyone who opens it can add the folder and join its chats.",
        ))
        .build();
    let create_button = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(gettext("Create Link"))
        .valign(gtk::Align::Center)
        .build();
    create_button.add_css_class("flat");
    group.set_header_suffix(Some(&create_button));

    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    let placeholder = gtk::Label::builder()
        .label(gettext("No invite links"))
        .margin_top(18)
        .margin_bottom(18)
        .build();
    placeholder.add_css_class("dim-label");
    list.set_placeholder(Some(&placeholder));
    group.add(&list);

    let overlay = adw::ToastOverlay::new();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    content.append(&group);
    overlay.set_child(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&content)
            .build(),
    ));

    utils::spawn(clone!(
        #[weak]
        list,
        #[weak]
        overlay,
        async move {
            match tdlib::functions::get_chat_folder_invite_links(chat_folder_id, client_id).await {
                Ok(tdlib::enums::ChatFolderInviteLinks::ChatFolderInviteLinks(data)) => {
                    for link in data.invite_links {
                        list.append(&link_row(&list, &overlay, chat_folder_id, client_id, &link));
                    }
                }
                Err(e) => overlay.add_toast(
                    adw::Toast::builder()
                        .title(&e.message)
                        .use_markup(false)
                        .build(),
                ),
            }
        }
    ));

    create_button.connect_clicked(clone!(
        #[weak]
        list,
        #[weak]
        overlay,
        move |button| {
            button.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                button,
                #[weak]
                list,
                #[weak]
                overlay,
                async move {
                    match create_link(chat_folder_id, client_id).await {
                        Ok(link) => {
                            list.append(&link_row(&list, &overlay, chat_folder_id, client_id, &link))
                        }
                        Err(message) => overlay.add_toast(
                            adw::Toast::builder()
                                .title(&message)
                                .use_markup(false)
                                .build(),
                        ),
                    }
                    button.set_sensitive(true);
                }
            ));
        }
    ));

    stack.add_titled_with_icon(
        &overlay,
        Some("links"),
        &gettext("Links"),
        "insert-link-symbolic",
    );
}

/// Creates an invite link for every chat of the folder that can be shared.
async fn create_link(
    chat_folder_id: i32,
    client_id: i32,
) -> Result<tdlib::types::ChatFolderInviteLink, String> {
    let tdlib::enums::Chats::Chats(chats) =
        tdlib::functions::get_chats_for_chat_folder_invite_link(chat_folder_id, client_id)
            .await
            .map_err(|e| e.message)?;
    if chats.chat_ids.is_empty() {
        return Err(gettext(
            "This folder has no chats that can be shared: only public chats and chats you can invite to qualify.",
        ));
    }
    let tdlib::enums::ChatFolderInviteLink::ChatFolderInviteLink(link) =
        tdlib::functions::create_chat_folder_invite_link(
            chat_folder_id,
            String::new(),
            chats.chat_ids,
            client_id,
        )
        .await
        .map_err(|e| e.message)?;
    Ok(link)
}

fn link_row(
    list: &gtk::ListBox,
    overlay: &adw::ToastOverlay,
    chat_folder_id: i32,
    client_id: i32,
    link: &tdlib::types::ChatFolderInviteLink,
) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(&link.invite_link)
        .title_lines(1)
        .subtitle(link_subtitle(&link.name, link.chat_ids.len()))
        .build();

    let copy_button = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .tooltip_text(gettext("Copy Link"))
        .valign(gtk::Align::Center)
        .build();
    copy_button.add_css_class("flat");
    let url = link.invite_link.clone();
    copy_button.connect_clicked(clone!(
        #[weak]
        overlay,
        move |button| {
            button.clipboard().set_text(&url);
            overlay.add_toast(
                adw::Toast::builder()
                    .title(gettext("Link copied"))
                    .use_markup(false)
                    .build(),
            );
        }
    ));
    row.add_suffix(&copy_button);

    let delete_button = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text(gettext("Revoke Link"))
        .valign(gtk::Align::Center)
        .build();
    delete_button.add_css_class("flat");
    let url = link.invite_link.clone();
    delete_button.connect_clicked(clone!(
        #[weak]
        list,
        #[weak]
        overlay,
        #[weak]
        row,
        move |button| {
            button.set_sensitive(false);
            let url = url.clone();
            utils::spawn(clone!(
                #[weak]
                button,
                #[weak]
                list,
                #[weak]
                overlay,
                #[weak]
                row,
                async move {
                    match tdlib::functions::delete_chat_folder_invite_link(
                        chat_folder_id,
                        url,
                        client_id,
                    )
                    .await
                    {
                        Ok(()) => list.remove(&row),
                        Err(e) => {
                            button.set_sensitive(true);
                            overlay.add_toast(
                                adw::Toast::builder()
                                    .title(&e.message)
                                    .use_markup(false)
                                    .build(),
                            );
                        }
                    }
                }
            ));
        }
    ));
    row.add_suffix(&delete_button);

    row
}

#[cfg(test)]
mod tests {
    use super::link_subtitle;

    #[test]
    fn subtitle_joins_name_and_count() {
        assert_eq!(link_subtitle("", 1), "1 chat");
        assert_eq!(link_subtitle("Team", 3), "Team · 3 chats");
    }
}
