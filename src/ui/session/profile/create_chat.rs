//! Creating a group, a channel or a secret chat.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::user_picker;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// What `session.new-…` creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NewChatKind {
    Group,
    Channel,
    SecretChat,
}

/// Opens the creation flow on top of the session's window.
pub(crate) fn present_new_chat(session: &ui::Session, kind: NewChatKind) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = super::host_dialog(&model, session, 440, 640);
    let me = model.me_().id();

    let first = match kind {
        NewChatKind::Group => {
            let options = user_picker::PickerOptions {
                title: gettext("New Group"),
                action: gettext("Next"),
                multiple: true,
                allow_empty: true,
                source: user_picker::PickerSource::Contacts,
                exclude: vec![me],
            };
            user_picker::user_picker_page(&nav, options, |nav, users| {
                nav.push(&details_page(nav, NewChatKind::Group, users));
            })
        }
        NewChatKind::Channel => details_page(&nav, NewChatKind::Channel, Vec::new()),
        NewChatKind::SecretChat => {
            let options = user_picker::PickerOptions {
                title: gettext("New Secret Chat"),
                action: String::new(),
                multiple: false,
                allow_empty: false,
                source: user_picker::PickerSource::Contacts,
                exclude: vec![me],
            };
            user_picker::user_picker_page(&nav, options, |nav, users| {
                let Some(user) = users.into_iter().next() else {
                    return;
                };
                let (nav_, user_id, client_id) = (nav.clone(), user.id(), nav.client_id());
                nav.run(async move {
                    let tdlib::enums::Chat::Chat(chat) =
                        tdlib::functions::create_new_secret_chat(user_id, client_id).await?;
                    nav_.open_chat(chat.id);
                    Ok(())
                });
            })
        }
    };
    nav.push(&first);

    dialog.present(Some(session));
}

/// What is created from the details page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CreateRequest {
    /// `createNewBasicGroupChat`, members included.
    BasicGroup { user_ids: Vec<i64> },
    /// `createNewSupergroupChat` followed by `addChatMembers`.
    Supergroup {
        is_forum: bool,
        is_channel: bool,
        user_ids: Vec<i64>,
    },
}

/// Chooses the creation request: an ordinary group starts as a basic group
/// (it is upgraded by the server when needed), a group with topics has to be
/// a supergroup from the start, and a channel always is one.
pub(crate) fn create_request(kind: NewChatKind, with_topics: bool, user_ids: Vec<i64>) -> CreateRequest {
    match kind {
        NewChatKind::Channel => CreateRequest::Supergroup {
            is_forum: false,
            is_channel: true,
            user_ids,
        },
        NewChatKind::Group | NewChatKind::SecretChat if with_topics => CreateRequest::Supergroup {
            is_forum: true,
            is_channel: false,
            user_ids,
        },
        NewChatKind::Group | NewChatKind::SecretChat => CreateRequest::BasicGroup { user_ids },
    }
}

/// Sends the creation requests; resolves to the new chat's identifier and
/// the number of users who could not be added.
async fn create(
    request: CreateRequest,
    title: String,
    description: String,
    auto_delete: i32,
    client_id: i32,
) -> Result<(i64, usize), tdlib::types::Error> {
    match request {
        CreateRequest::BasicGroup { user_ids } => {
            let tdlib::enums::CreatedBasicGroupChat::CreatedBasicGroupChat(created) =
                tdlib::functions::create_new_basic_group_chat(user_ids, title, auto_delete, client_id)
                    .await?;
            Ok((
                created.chat_id,
                created.failed_to_add_members.failed_to_add_members.len(),
            ))
        }
        CreateRequest::Supergroup {
            is_forum,
            is_channel,
            user_ids,
        } => {
            let tdlib::enums::Chat::Chat(chat) = tdlib::functions::create_new_supergroup_chat(
                title,
                is_forum,
                is_channel,
                description,
                None,
                auto_delete,
                false,
                client_id,
            )
            .await?;
            let mut failed = 0;
            if !user_ids.is_empty() {
                // The chat exists already; a failure here only affects members.
                match tdlib::functions::add_chat_members(chat.id, user_ids.clone(), client_id).await
                {
                    Ok(tdlib::enums::FailedToAddMembers::FailedToAddMembers(result)) => {
                        failed = result.failed_to_add_members.len();
                    }
                    Err(e) => {
                        log::warn!("Failed to add members to the new chat: {e:?}");
                        failed = user_ids.len();
                    }
                }
            }
            Ok((chat.id, failed))
        }
    }
}

/// Name, photo and options of the new group or channel.
fn details_page(nav: &Nav, kind: NewChatKind, users: Vec<model::User>) -> adw::NavigationPage {
    let channel = kind == NewChatKind::Channel;
    let (page, header, prefs) = super::prefs_page(&if channel {
        gettext("New Channel")
    } else {
        gettext("New Group")
    });

    let group = super::group(&prefs, "");
    let title = adw::EntryRow::builder()
        .title(if channel {
            gettext("Channel Name")
        } else {
            gettext("Group Name")
        })
        .max_length(128)
        .build();
    group.add(&title);
    let description = adw::EntryRow::builder()
        .title(gettext("Description (Optional)"))
        .max_length(255)
        .visible(channel)
        .build();
    group.add(&description);

    // The photo is applied right after the chat exists.
    let photo_path: std::rc::Rc<std::cell::RefCell<Option<String>>> = Default::default();
    let photo = adw::ActionRow::builder()
        .title(gettext("Photo"))
        .subtitle(gettext("None"))
        .activatable(true)
        .build();
    photo.add_suffix(&gtk::Image::from_icon_name("camera-photo-symbolic"));
    photo.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        photo_path,
        move |row| {
            let (nav, photo_path) = (nav.clone(), photo_path.clone());
            utils::spawn(clone!(
                #[weak]
                row,
                async move {
                    if let Some(path) = super::choose_image(&nav).await {
                        let name = std::path::Path::new(&path)
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        row.set_subtitle(&glib::markup_escape_text(&name));
                        photo_path.replace(Some(path));
                    }
                }
            ));
        }
    ));
    group.add(&photo);

    let options = super::group(&prefs, "");
    let topics = adw::SwitchRow::builder()
        .title(gettext("Topics"))
        .subtitle(gettext("Organize the group into separate topics"))
        .visible(!channel)
        .build();
    options.add(&topics);
    let auto_delete = super::duration_combo_row(
        &gettext("Auto-Delete Messages"),
        &helpers::AUTO_DELETE_TIMES,
        0,
    );
    options.add(&auto_delete);

    if !users.is_empty() {
        let members = super::group(
            &prefs,
            &ngettext_f(
                "{num} Member",
                "{num} Members",
                users.len() as u32,
                &[("num", &users.len().to_string())],
            ),
        );
        for user in &users {
            let avatar = ui::Avatar::new();
            avatar.set_size(32);
            avatar.set_item(Some(user.clone().upcast()));
            let row = adw::ActionRow::builder()
                .title(crate::strings::user_display_name(user, true))
                .use_markup(false)
                .build();
            row.add_prefix(&avatar);
            members.add(&row);
        }
    }

    let create_button = super::header_action_button(&gettext("Create"));
    header.pack_end(&create_button);
    let user_ids: Vec<i64> = users.iter().map(|user| user.id()).collect();
    create_button.connect_clicked(clone!(
        #[strong]
        nav,
        move |button| {
            let name: String = title.text().trim().to_owned();
            if name.is_empty() {
                nav.toast(&gettext("Enter a name."));
                return;
            }
            let request = create_request(kind, topics.is_active(), user_ids.clone());
            let about: String = description.text().trim().to_owned();
            let timer = super::selected_option(&auto_delete, &helpers::AUTO_DELETE_TIMES);
            let photo_path = photo_path.borrow().clone();

            let nav = nav.clone();
            button.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                button,
                async move {
                    let client_id = nav.client_id();
                    let (chat_id, failed) =
                        match create(request, name, about, timer, client_id).await {
                            Ok(created) => created,
                            Err(e) => {
                                nav.error(&e);
                                button.set_sensitive(true);
                                return;
                            }
                        };

                    if let Some(path) = photo_path
                        && let Err(e) = tdlib::functions::set_chat_photo(
                            chat_id,
                            Some(super::input_photo(path)),
                            client_id,
                        )
                        .await
                    {
                        log::warn!("Failed to set the photo of the new chat: {e:?}");
                    }

                    let session = nav.ui_session();
                    if failed > 0
                        && let Some(session) = &session
                    {
                        utils::show_toast(
                            session,
                            ngettext_f(
                                "{num} user could not be added because of their privacy settings.",
                                "{num} users could not be added because of their privacy settings.",
                                failed as u32,
                                &[("num", &failed.to_string())],
                            ),
                        );
                    }
                    // The chat arrives through `updateNewChat`; make sure it is
                    // known before selecting it.
                    nav.session().chat_or_fetch(chat_id).await;
                    nav.open_chat(chat_id);
                }
            ));
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_groups_start_as_basic_groups() {
        assert_eq!(
            create_request(NewChatKind::Group, false, vec![1, 2]),
            CreateRequest::BasicGroup {
                user_ids: vec![1, 2]
            }
        );
    }

    #[test]
    fn topics_and_channels_need_a_supergroup() {
        assert_eq!(
            create_request(NewChatKind::Group, true, vec![1]),
            CreateRequest::Supergroup {
                is_forum: true,
                is_channel: false,
                user_ids: vec![1]
            }
        );
        // The topics switch is not offered for channels and must not leak in.
        assert_eq!(
            create_request(NewChatKind::Channel, true, vec![]),
            CreateRequest::Supergroup {
                is_forum: false,
                is_channel: true,
                user_ids: vec![]
            }
        );
    }
}
