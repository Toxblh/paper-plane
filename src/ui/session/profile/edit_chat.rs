//! Editing a group or channel: photo, title, description, public link,
//! slow mode, history visibility, topics, auto-delete timer, and leaving or
//! deleting the chat.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::helpers::AdminRight;
use super::helpers::GroupKind;
use crate::expressions;
use crate::i18n::gettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The longest chat description the server accepts, in characters.
const DESCRIPTION_MAX_LENGTH: i32 = 255;

/// What the editor needs to know about the chat before it can be shown.
struct Loaded {
    td_chat: tdlib::types::Chat,
    description: String,
    supergroup: Option<tdlib::types::Supergroup>,
    slow_mode_delay: i32,
    is_all_history_available: bool,
}

async fn load(nav: &Nav, chat: &model::Chat) -> Result<Loaded, tdlib::types::Error> {
    let client_id = nav.client_id();
    let tdlib::enums::Chat::Chat(td_chat) = tdlib::functions::get_chat(chat.id(), client_id).await?;

    match chat.chat_type() {
        model::ChatType::BasicGroup(basic_group) => {
            let info = basic_group.load_full_info(client_id).await?;
            Ok(Loaded {
                td_chat,
                description: info.description,
                supergroup: None,
                slow_mode_delay: 0,
                is_all_history_available: false,
            })
        }
        model::ChatType::Supergroup(supergroup) => {
            let info = supergroup.load_full_info(client_id).await?;
            let tdlib::enums::Supergroup::Supergroup(td_supergroup) =
                tdlib::functions::get_supergroup(supergroup.id(), client_id).await?;
            Ok(Loaded {
                td_chat,
                description: info.description,
                supergroup: Some(td_supergroup),
                slow_mode_delay: info.slow_mode_delay,
                is_all_history_available: info.is_all_history_available,
            })
        }
        model::ChatType::Private(_) | model::ChatType::Secret(_) => Err(tdlib::types::Error {
            code: 400,
            message: gettext("This chat can not be edited."),
        }),
    }
}

/// One pending change of the editor, applied in order on "Save".
#[derive(Debug, PartialEq)]
pub(crate) enum Change {
    Title(String),
    Description(String),
    Username(String),
    SlowMode(i32),
    HistoryAvailable(bool),
    Forum(bool),
    SignMessages(bool),
    AutoDelete(i32),
}

/// The edited values of the form.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Form {
    pub(crate) title: String,
    pub(crate) description: String,
    /// `None` when the chat can not have a public link.
    pub(crate) username: Option<String>,
    pub(crate) slow_mode: Option<i32>,
    pub(crate) history_available: Option<bool>,
    pub(crate) forum: Option<bool>,
    pub(crate) sign_messages: Option<bool>,
    pub(crate) auto_delete: i32,
}

/// The requests needed to get from `old` to `new`; untouched fields produce
/// nothing.
pub(crate) fn form_changes(old: &Form, new: &Form) -> Vec<Change> {
    let mut changes = Vec::new();
    if new.title.trim() != old.title {
        changes.push(Change::Title(new.title.trim().to_owned()));
    }
    if new.description != old.description {
        changes.push(Change::Description(new.description.clone()));
    }
    if let Some(username) = &new.username
        && Some(username) != old.username.as_ref()
    {
        changes.push(Change::Username(username.clone()));
    }
    if let Some(delay) = new.slow_mode
        && Some(delay) != old.slow_mode
    {
        changes.push(Change::SlowMode(delay));
    }
    if let Some(available) = new.history_available
        && Some(available) != old.history_available
    {
        changes.push(Change::HistoryAvailable(available));
    }
    if let Some(forum) = new.forum
        && Some(forum) != old.forum
    {
        changes.push(Change::Forum(forum));
    }
    if let Some(sign) = new.sign_messages
        && Some(sign) != old.sign_messages
    {
        changes.push(Change::SignMessages(sign));
    }
    if new.auto_delete != old.auto_delete {
        changes.push(Change::AutoDelete(new.auto_delete));
    }
    changes
}

async fn apply(
    change: Change,
    chat: &model::Chat,
    supergroup: Option<&tdlib::types::Supergroup>,
    client_id: i32,
) -> Result<(), tdlib::types::Error> {
    let chat_id = chat.id();
    let supergroup_id = supergroup.map(|supergroup| supergroup.id).unwrap_or_default();
    match change {
        Change::Title(title) => tdlib::functions::set_chat_title(chat_id, title, client_id).await,
        Change::Description(description) => {
            tdlib::functions::set_chat_description(chat_id, description, client_id).await
        }
        Change::Username(username) => {
            if !username.is_empty() {
                use tdlib::enums::CheckChatUsernameResult::*;
                let message = match tdlib::functions::check_chat_username(
                    chat_id,
                    username.clone(),
                    client_id,
                )
                .await?
                {
                    Ok => None,
                    UsernameInvalid => Some(gettext("This link is invalid.")),
                    UsernameOccupied => Some(gettext("This link is already taken.")),
                    UsernamePurchasable => Some(gettext("This link can only be purchased.")),
                    PublicChatsTooMany => {
                        Some(gettext("You have too many public groups and channels."))
                    }
                    PublicGroupsUnavailable => Some(gettext("Public groups are not available.")),
                };
                if let Some(message) = message {
                    return Err(tdlib::types::Error { code: 400, message });
                }
            }
            tdlib::functions::set_supergroup_username(supergroup_id, username, client_id).await
        }
        Change::SlowMode(delay) => {
            tdlib::functions::set_chat_slow_mode_delay(chat_id, delay, client_id).await
        }
        Change::HistoryAvailable(available) => {
            tdlib::functions::toggle_supergroup_is_all_history_available(
                supergroup_id,
                available,
                client_id,
            )
            .await
        }
        Change::Forum(is_forum) => {
            let has_forum_tabs = supergroup.is_some_and(|supergroup| supergroup.has_forum_tabs);
            tdlib::functions::toggle_supergroup_is_forum(
                supergroup_id,
                is_forum,
                has_forum_tabs,
                client_id,
            )
            .await
        }
        Change::SignMessages(sign_messages) => {
            let show_sender = supergroup.is_some_and(|supergroup| supergroup.show_message_sender);
            tdlib::functions::toggle_supergroup_sign_messages(
                supergroup_id,
                sign_messages,
                sign_messages && show_sender,
                client_id,
            )
            .await
        }
        Change::AutoDelete(seconds) => {
            tdlib::functions::set_chat_message_auto_delete_time(chat_id, seconds, client_id).await
        }
    }
}

pub(crate) fn edit_chat_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Edit"));
    let save = super::header_action_button(&gettext("Save"));
    save.set_sensitive(false);
    header.pack_end(&save);

    utils::spawn(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        prefs,
        #[weak]
        save,
        async move {
            match load(&nav, &chat).await {
                Ok(loaded) => build(&nav, &chat, &prefs, &save, loaded),
                Err(e) => nav.error(&e),
            }
        }
    ));

    page
}

fn build(
    nav: &Nav,
    chat: &model::Chat,
    prefs: &adw::PreferencesPage,
    save: &gtk::Button,
    loaded: Loaded,
) {
    let Some(kind) = super::group_kind(chat) else {
        return;
    };
    let channel = kind == GroupKind::Channel;
    let owner = super::i_am_owner(chat);
    let supergroup = loaded.supergroup.clone();

    // Photo.
    let photo_group = adw::PreferencesGroup::new();
    let avatar = ui::Avatar::new();
    avatar.set_size(96);
    avatar.set_item(Some(chat.clone().upcast()));
    avatar.set_halign(gtk::Align::Center);
    let set_photo = gtk::Button::builder()
        .label(gettext("Set New Photo"))
        .css_classes(["pill"])
        .build();
    let remove_photo = gtk::Button::builder()
        .label(gettext("Remove"))
        .css_classes(["pill"])
        .build();
    let photo_buttons = gtk::Box::builder()
        .spacing(6)
        .halign(gtk::Align::Center)
        .build();
    photo_buttons.append(&set_photo);
    photo_buttons.append(&remove_photo);
    let photo_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    photo_box.append(&avatar);
    photo_box.append(&photo_buttons);
    photo_group.add(&photo_box);
    prefs.add(&photo_group);

    set_photo.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| {
            let (nav, chat_id) = (nav.clone(), chat.id());
            utils::spawn(async move {
                let Some(path) = super::choose_image(&nav).await else {
                    return;
                };
                let photo = Some(super::input_photo(path));
                match tdlib::functions::set_chat_photo(chat_id, photo, nav.client_id()).await {
                    Ok(()) => nav.toast(&gettext("Photo updated")),
                    Err(e) => nav.error(&e),
                }
            });
        }
    ));
    remove_photo.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| {
            let (chat_id, client_id) = (chat.id(), nav.client_id());
            nav.run(async move { tdlib::functions::set_chat_photo(chat_id, None, client_id).await });
        }
    ));

    // Title and description.
    let about = super::group(prefs, "");
    let title = adw::EntryRow::builder()
        .title(if channel {
            gettext("Channel Name")
        } else {
            gettext("Group Name")
        })
        .text(loaded.td_chat.title.as_str())
        .max_length(128)
        .build();
    // Several lines that wrap: a one-line entry showed the first 36
    // characters of a description on a phone.
    let description = gtk::TextBuffer::builder()
        .text(loaded.description.as_str())
        .build();
    description.connect_changed(|buffer| {
        if buffer.char_count() > DESCRIPTION_MAX_LENGTH {
            let mut start = buffer.iter_at_offset(DESCRIPTION_MAX_LENGTH);
            let mut end = buffer.end_iter();
            buffer.delete(&mut start, &mut end);
        }
    });
    let description_view = gtk::TextView::builder()
        .buffer(&description)
        .wrap_mode(gtk::WrapMode::WordChar)
        .accepts_tab(false)
        .css_classes(["inline-text-view"])
        .build();
    let description_title = gtk::Label::builder()
        .label(gettext("Description"))
        .xalign(0.0)
        .css_classes(["caption", "dim-label"])
        .build();
    description_view.update_relation(&[gtk::accessible::Relation::LabelledBy(&[
        description_title.upcast_ref(),
    ])]);
    let description_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(2)
        .margin_top(8)
        .margin_bottom(8)
        .margin_start(12)
        .margin_end(12)
        .build();
    description_box.append(&description_title);
    description_box.append(&description_view);
    let description_row = adw::PreferencesRow::builder()
        .activatable(false)
        .focusable(false)
        .child(&description_box)
        .build();
    about.add(&title);
    about.add(&description_row);

    // Public link: only the owner of a supergroup or channel can change it.
    let current_username = supergroup
        .as_ref()
        .and_then(|supergroup| supergroup.usernames.as_ref())
        .map(|usernames| usernames.editable_username.clone())
        .unwrap_or_default();
    let username = (owner && supergroup.is_some()).then(|| {
        let group = adw::PreferencesGroup::builder()
            .title(if channel {
                gettext("Channel Type")
            } else {
                gettext("Group Type")
            })
            .description(gettext(
                "With a public link anyone can find the chat in search and join. Leave it empty to keep the chat private.",
            ))
            .build();
        let row = adw::EntryRow::builder()
            .title(gettext("Public Link (t.me/…)"))
            .text(current_username.as_str())
            .max_length(32)
            .build();
        group.add(&row);
        prefs.add(&group);
        row
    });

    // Settings.
    let settings = super::group(prefs, &gettext("Settings"));
    let slow_mode = (matches!(kind, GroupKind::Supergroup { .. })
        && super::i_can(chat, AdminRight::RestrictMembers))
    .then(|| {
        let row = super::duration_combo_row(
            &gettext("Slow Mode"),
            &helpers::SLOW_MODE_DELAYS,
            loaded.slow_mode_delay,
        );
        row.set_subtitle(&gettext("How long members wait between messages"));
        settings.add(&row);
        row
    });
    let history = (matches!(kind, GroupKind::Supergroup { .. }) && current_username.is_empty())
        .then(|| {
            let row = adw::SwitchRow::builder()
                .title(gettext("Chat History for New Members"))
                .subtitle(gettext("New members can see earlier messages"))
                .active(loaded.is_all_history_available)
                .build();
            settings.add(&row);
            row
        });
    let forum = (matches!(kind, GroupKind::Supergroup { .. }) && owner).then(|| {
        let row = adw::SwitchRow::builder()
            .title(gettext("Topics"))
            .subtitle(gettext("Organize the group into separate topics"))
            .active(supergroup.as_ref().is_some_and(|supergroup| supergroup.is_forum))
            .build();
        settings.add(&row);
        row
    });
    let sign_messages = channel.then(|| {
        let row = adw::SwitchRow::builder()
            .title(gettext("Sign Messages"))
            .subtitle(gettext("Add the names of admins to their posts"))
            .active(
                supergroup
                    .as_ref()
                    .is_some_and(|supergroup| supergroup.sign_messages),
            )
            .build();
        settings.add(&row);
        row
    });
    let auto_delete = super::duration_combo_row(
        &gettext("Auto-Delete Messages"),
        &helpers::AUTO_DELETE_TIMES,
        loaded.td_chat.message_auto_delete_time,
    );
    settings.add(&auto_delete);

    // The form as loaded, to send only what was changed.
    let initial = Form {
        title: loaded.td_chat.title.clone(),
        description: loaded.description.clone(),
        username: username.as_ref().map(|_| current_username.clone()),
        slow_mode: slow_mode
            .as_ref()
            .map(|row| super::selected_option(row, &helpers::SLOW_MODE_DELAYS)),
        history_available: history.as_ref().map(|row| row.is_active()),
        forum: forum.as_ref().map(|row| row.is_active()),
        sign_messages: sign_messages.as_ref().map(|row| row.is_active()),
        auto_delete: super::selected_option(&auto_delete, &helpers::AUTO_DELETE_TIMES),
    };

    let supergroup = Rc::new(supergroup);
    save.set_sensitive(true);
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |save| {
            let form = Form {
                title: title.text().into(),
                description: description
                    .text(&description.start_iter(), &description.end_iter(), false)
                    .into(),
                username: username
                    .as_ref()
                    .map(|row| row.text().trim().trim_start_matches('@').to_owned()),
                slow_mode: slow_mode
                    .as_ref()
                    .map(|row| super::selected_option(row, &helpers::SLOW_MODE_DELAYS)),
                history_available: history.as_ref().map(|row| row.is_active()),
                forum: forum.as_ref().map(|row| row.is_active()),
                sign_messages: sign_messages.as_ref().map(|row| row.is_active()),
                auto_delete: super::selected_option(&auto_delete, &helpers::AUTO_DELETE_TIMES),
            };
            if form.title.trim().is_empty() {
                nav.toast(&gettext("Enter a name."));
                return;
            }
            if let Some(Err(error)) = form.username.as_deref().map(helpers::validate_username) {
                nav.toast(&error.message());
                return;
            }

            let changes = form_changes(&initial, &form);
            let (nav, chat, supergroup) = (nav.clone(), chat.clone(), supergroup.clone());
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                save,
                async move {
                    let client_id = nav.client_id();
                    for change in changes {
                        if let Err(e) = apply(change, &chat, (*supergroup).as_ref(), client_id).await
                        {
                            nav.error(&e);
                            save.set_sensitive(true);
                            return;
                        }
                    }
                    nav.pop();
                }
            ));
        }
    ));

    // Which reactions members may use; an editor of its own that saves on
    // its own.
    if super::i_can(chat, AdminRight::ChangeInfo) {
        let reactions_group = super::group(prefs, "");
        let row = super::link_row(
            &gettext("Reactions"),
            &super::reactions::summary(chat.available_reactions().as_ref()),
            None,
        );
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            move |_| nav.push(&super::reactions::reactions_page(&nav, &chat))
        ));
        // Coming back from the editor maps the row again: show the value
        // `updateChatAvailableReactions` brought meanwhile.
        row.connect_map(clone!(
            #[weak]
            chat,
            move |row| row.set_subtitle(&super::reactions::summary(
                chat.available_reactions().as_ref()
            ))
        ));
        reactions_group.add(&row);
    }

    // Leaving or deleting.
    let danger = super::group(prefs, "");
    let chat_title = expressions::chat_display_name_str(chat);
    let (label, body, delete) = if owner {
        (
            if channel {
                gettext("Delete Channel")
            } else {
                gettext("Delete Group")
            },
            gettext_f(
                "“{chat}” and all of its messages will be deleted for all members. This can not be undone.",
                &[("chat", &chat_title)],
            ),
            true,
        )
    } else {
        (
            if channel {
                gettext("Leave Channel")
            } else {
                gettext("Leave Group")
            },
            gettext_f("Do you want to leave “{chat}”?", &[("chat", &chat_title)]),
            false,
        )
    };
    let row = super::button_row(&label, true);
    row.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| {
            let (nav, chat_id) = (nav.clone(), chat.id());
            let (label, body) = (label.clone(), body.clone());
            utils::spawn(async move {
                let action = if delete {
                    gettext("_Delete")
                } else {
                    gettext("_Leave")
                };
                if !super::confirm(&nav, &label, &body, &action).await {
                    return;
                }
                let client_id = nav.client_id();
                let result = if delete {
                    tdlib::functions::delete_chat(chat_id, client_id).await
                } else {
                    tdlib::functions::leave_chat(chat_id, client_id).await
                };
                match result {
                    Ok(()) => nav.close(),
                    Err(e) => nav.error(&e),
                }
            });
        }
    ));
    danger.add(&row);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> Form {
        Form {
            title: "Group".into(),
            description: String::new(),
            username: Some(String::new()),
            slow_mode: Some(0),
            history_available: Some(false),
            forum: Some(false),
            sign_messages: None,
            auto_delete: 0,
        }
    }

    #[test]
    fn an_untouched_form_sends_nothing() {
        assert!(form_changes(&form(), &form()).is_empty());
    }

    #[test]
    fn only_changed_fields_are_sent_in_order() {
        let old = form();
        let mut new = form();
        new.title = "  Renamed ".into();
        new.username = Some("public_group".into());
        new.forum = Some(true);
        new.auto_delete = 86_400;
        assert_eq!(
            form_changes(&old, &new),
            vec![
                Change::Title("Renamed".into()),
                Change::Username("public_group".into()),
                Change::Forum(true),
                Change::AutoDelete(86_400),
            ]
        );
    }

    #[test]
    fn fields_the_chat_does_not_have_are_skipped() {
        let old = form();
        let mut new = form();
        // No switch on the page: nothing to compare, nothing to send.
        new.slow_mode = None;
        new.history_available = None;
        new.sign_messages = None;
        assert!(form_changes(&old, &new).is_empty());
    }
}
