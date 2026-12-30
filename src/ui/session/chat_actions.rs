//! What the chat menus do to a chat as a whole: mute, block, clear, delete
//! and leave. Shared by the chat list's row menu, the chat header's menu and
//! the profile, so each asks the same questions. Every call goes through
//! TDLib and reports failures with a toast.

use adw::prelude::*;
use gettextrs::gettext;

use super::chat_menu_items::ChatKind;
use super::chat_menu_items::Removal;
use super::chat_menu_items::Role;
use super::chat_menu_items::removal;
use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

/// `mute_for` value TDLib treats as "muted forever" (anything above a year).
pub(crate) const MUTE_FOREVER: i32 = i32::MAX;

/// The periods "Mute for…" offers, in seconds.
const MUTE_PERIODS: [i32; 7] = [
    30 * 60,
    3600,
    4 * 3600,
    8 * 3600,
    24 * 3600,
    3 * 24 * 3600,
    7 * 24 * 3600,
];

/// What `chat` is for the menus.
pub(crate) fn kind(chat: &model::Chat) -> ChatKind {
    match chat.chat_type() {
        model::ChatType::Private(_) if chat.is_own_chat() => ChatKind::SavedMessages,
        model::ChatType::Private(user) => {
            if matches!(user.user_type().0, tdlib::enums::UserType::Bot(_)) {
                ChatKind::Bot
            } else {
                ChatKind::User
            }
        }
        model::ChatType::Secret(_) => ChatKind::Secret,
        model::ChatType::BasicGroup(_) => ChatKind::BasicGroup,
        model::ChatType::Supergroup(group) => {
            if group.is_channel() {
                ChatKind::Channel
            } else {
                ChatKind::Supergroup
            }
        }
    }
}

/// The user's standing in a group or channel; `Member` for other chats.
pub(crate) fn role(chat: &model::Chat) -> Role {
    use tdlib::enums::ChatMemberStatus::*;

    let status = match chat.chat_type() {
        model::ChatType::BasicGroup(group) => group.status().0,
        model::ChatType::Supergroup(group) => group.status().0,
        model::ChatType::Private(_) | model::ChatType::Secret(_) => return Role::Member,
    };
    match status {
        Creator(data) if data.is_member => Role::Owner,
        Creator(_) | Left | Banned(_) => Role::Outside,
        Administrator(_) => Role::Admin,
        Member(_) => Role::Member,
        Restricted(data) if data.is_member => Role::Member,
        Restricted(_) => Role::Outside,
    }
}

/// Whether a group or channel has a public username.
pub(crate) fn is_public(chat: &model::Chat) -> bool {
    chat.chat_type()
        .supergroup()
        .is_some_and(|group| group.is_public())
}

/// Mutes `chat` for `seconds` (0 unmutes), with a toast on failure.
pub(crate) fn mute(widget: &impl IsA<gtk::Widget>, chat: &model::Chat, seconds: i32) {
    let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
    let chat = chat.clone();
    utils::spawn(async move {
        if let Err(e) = chat.set_mute_for(seconds).await
            && let Some(widget) = widget.upgrade()
        {
            utils::show_toast(&widget, e.message);
        }
    });
}

/// Switches the notification sound of `chat`, with a toast on failure.
pub(crate) fn set_sound_enabled(widget: &impl IsA<gtk::Widget>, chat: &model::Chat, enabled: bool) {
    let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
    let chat = chat.clone();
    utils::spawn(async move {
        if let Err(e) = chat.set_sound_enabled(enabled).await
            && let Some(widget) = widget.upgrade()
        {
            utils::show_toast(&widget, e.message);
        }
    });
}

/// "Mute for…": asks for the period and mutes `chat` for it.
pub(crate) async fn mute_for_period(widget: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Mute for…"))
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("mute", &gettext("_Mute"))]);
    dialog.set_default_response(Some("mute"));
    dialog.set_close_response("cancel");
    dialog.set_response_appearance("mute", adw::ResponseAppearance::Suggested);

    let row = crate::ui::session::profile::duration_combo_row(
        &gettext("Period"),
        &MUTE_PERIODS,
        8 * 3600,
    );
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&row);
    dialog.set_extra_child(Some(&list));

    if dialog.choose_future(Some(widget)).await != "mute" {
        return;
    }
    let seconds = crate::ui::session::profile::selected_option(&row, &MUTE_PERIODS);
    mute(widget, chat, seconds);
}

/// The single "Delete" of the chat list: deletes a conversation, leaves a
/// group or a channel, each after its own question.
pub(crate) async fn remove_chat(widget: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    match removal(kind(chat), role(chat)) {
        Removal::DeleteChat => delete_history(widget, chat, true).await,
        Removal::LeaveGroup | Removal::LeaveChannel => leave_chat(widget, chat).await,
    }
}

/// "Delete and Block" of a bot: stops it and removes the conversation.
pub(crate) async fn delete_and_block(widget: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    let model::ChatType::Private(user) = chat.chat_type() else {
        return;
    };
    let dialog = crate::ui::destructive_confirmation_dialog(
        &gettext("Delete and Block?"),
        &gettext_f(
            "The chat with {name} will be deleted and the bot blocked.",
            &[("name", &chat.title())],
        ),
        ("cancel", &gettext("_Cancel")),
        ("confirm", &gettext("_Delete and Block")),
    );
    if dialog.choose_future(Some(widget)).await != "confirm" {
        return;
    }
    let client_id = chat.session_().client_().id();
    let sender =
        tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser { user_id: user.id() });
    if let Err(e) = tdlib::functions::set_message_sender_block_list(
        sender,
        Some(tdlib::enums::BlockList::Main),
        client_id,
    )
    .await
    {
        utils::show_toast(widget, e.message);
        return;
    }
    if let Err(e) = tdlib::functions::delete_chat_history(chat.id(), true, false, client_id).await {
        utils::show_toast(widget, e.message);
    }
}

/// Sends a bot command such as `/help` to `chat` as a message.
pub(crate) fn send_command(widget: &impl IsA<gtk::Widget>, chat: &model::Chat, command: &str) {
    let widget = widget.upcast_ref::<gtk::Widget>().downgrade();
    let chat_id = chat.id();
    let client_id = chat.session_().client_().id();
    let content =
        tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
            text: tdlib::types::FormattedText {
                text: command.to_owned(),
                entities: Vec::new(),
            },
            link_preview_options: None,
            clear_draft: false,
        });
    utils::spawn(async move {
        if let Err(e) =
            tdlib::functions::send_message(chat_id, None, None, None, content, client_id).await
            && let Some(widget) = widget.upgrade()
        {
            utils::show_toast(&widget, e.message);
        }
    });
}

/// Blocks the user of a private chat after a confirmation, or unblocks them.
pub(crate) async fn block_user(widget: &impl IsA<gtk::Widget>, chat: &model::Chat, block: bool) {
    let model::ChatType::Private(user) = chat.chat_type() else {
        return;
    };
    if block {
        let dialog = crate::ui::destructive_confirmation_dialog(
            &gettext("Block User?"),
            &gettext_f(
                "{name} will no longer be able to message or call you.",
                &[("name", &chat.title())],
            ),
            ("cancel", &gettext("_Cancel")),
            ("block", &gettext("_Block")),
        );
        if dialog.choose_future(Some(widget)).await != "block" {
            return;
        }
    }
    let sender =
        tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser { user_id: user.id() });
    let block_list = block.then_some(tdlib::enums::BlockList::Main);
    match tdlib::functions::set_message_sender_block_list(
        sender,
        block_list,
        chat.session_().client_().id(),
    )
    .await
    {
        Ok(()) => utils::show_toast(
            widget,
            if block {
                gettext("User blocked")
            } else {
                gettext("User unblocked")
            },
        ),
        Err(e) => utils::show_toast(widget, e.message),
    }
}

/// Clears the history (`remove_from_chat_list` false) or deletes the whole
/// chat, offering "also for the other side" when TDLib allows a revoke.
pub(crate) async fn delete_history(
    widget: &impl IsA<gtk::Widget>,
    chat: &model::Chat,
    remove_from_chat_list: bool,
) {
    let client_id = chat.session_().client_().id();
    let chat_id = chat.id();

    // The revoke capability lives on the TDLib chat object only.
    let td_chat = match tdlib::functions::get_chat(chat_id, client_id).await {
        Ok(tdlib::enums::Chat::Chat(td_chat)) => td_chat,
        Err(e) => {
            utils::show_toast(widget, e.message);
            return;
        }
    };
    let is_group = matches!(
        chat.chat_type(),
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
    );
    if !td_chat.can_be_deleted_only_for_self && !td_chat.can_be_deleted_for_all_users {
        utils::show_toast(widget, gettext("This chat's history can't be deleted"));
        return;
    }

    let title = if chat.is_own_chat() {
        gettext("Saved Messages")
    } else {
        chat.title()
    };
    let (heading, body, confirm) = if remove_from_chat_list {
        (
            gettext("Delete Chat?"),
            gettext_f(
                "The chat with {name} and all its messages will be deleted.",
                &[("name", &title)],
            ),
            gettext("_Delete"),
        )
    } else {
        (
            gettext("Clear History?"),
            gettext_f(
                "All messages in the chat with {name} will be deleted.",
                &[("name", &title)],
            ),
            gettext("_Clear"),
        )
    };
    let dialog = crate::ui::destructive_confirmation_dialog(
        &heading,
        &body,
        ("cancel", &gettext("_Cancel")),
        ("confirm", &confirm),
    );

    // Revoking is a choice only when both modes are possible; when the
    // chat can only be deleted for everyone the dialog says so instead.
    let revoke_check = (td_chat.can_be_deleted_for_all_users
        && td_chat.can_be_deleted_only_for_self
        && !chat.is_own_chat())
    .then(|| {
        let label = if is_group {
            gettext("Also delete for all members")
        } else {
            gettext_f("Also delete for {name}", &[("name", &title)])
        };
        let check = gtk::CheckButton::with_label(&label);
        dialog.set_extra_child(Some(&check));
        check
    });
    if dialog.choose_future(Some(widget)).await != "confirm" {
        return;
    }
    let revoke = match &revoke_check {
        Some(check) => check.is_active(),
        None => !td_chat.can_be_deleted_only_for_self,
    };

    // A secret chat is closed first, the way the official clients do, so
    // the other side learns the conversation ended.
    if remove_from_chat_list
        && let model::ChatType::Secret(secret) = chat.chat_type()
        && let Err(e) = tdlib::functions::close_secret_chat(secret.id(), client_id).await
    {
        log::warn!("Failed to close the secret chat: {e:?}");
    }

    // Deleting a whole group for everyone is `deleteChat`; everything
    // else is a history delete with or without revoke.
    let result = if remove_from_chat_list && revoke && is_group {
        tdlib::functions::delete_chat(chat_id, client_id).await
    } else {
        tdlib::functions::delete_chat_history(
            chat_id,
            remove_from_chat_list,
            revoke,
            client_id,
        )
        .await
    };
    if let Err(e) = result {
        utils::show_toast(widget, e.message);
    }
}

/// Leaves a group or channel after a confirmation; its owner may delete
/// it for everyone instead.
pub(crate) async fn leave_chat(widget: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    let client_id = chat.session_().client_().id();
    let chat_id = chat.id();
    let is_channel = matches!(
        chat.chat_type(),
        model::ChatType::Supergroup(group) if group.is_channel()
    );

    // An owner may delete the chat for everyone instead of just leaving.
    let can_delete_for_all = match tdlib::functions::get_chat(chat_id, client_id).await {
        Ok(tdlib::enums::Chat::Chat(td_chat)) => td_chat.can_be_deleted_for_all_users,
        Err(e) => {
            log::warn!("Failed to read the chat before leaving: {e:?}");
            false
        }
    };

    let (heading, body) = if is_channel {
        (
            gettext("Leave Channel?"),
            gettext_f(
                "Do you want to leave the channel {name}?",
                &[("name", &chat.title())],
            ),
        )
    } else {
        (
            gettext("Leave Group?"),
            gettext_f(
                "Do you want to leave the group {name}?",
                &[("name", &chat.title())],
            ),
        )
    };
    let dialog = crate::ui::destructive_confirmation_dialog(
        &heading,
        &body,
        ("cancel", &gettext("_Cancel")),
        ("leave", &gettext("_Leave")),
    );
    let delete_check = can_delete_for_all.then(|| {
        let check = gtk::CheckButton::with_label(&if is_channel {
            gettext("Delete the channel for all subscribers")
        } else {
            gettext("Delete the group for all members")
        });
        dialog.set_extra_child(Some(&check));
        check
    });
    if dialog.choose_future(Some(widget)).await != "leave" {
        return;
    }

    if delete_check.is_some_and(|check| check.is_active()) {
        if let Err(e) = tdlib::functions::delete_chat(chat_id, client_id).await {
            utils::show_toast(widget, e.message);
        }
        return;
    }

    if let Err(e) = tdlib::functions::leave_chat(chat_id, client_id).await {
        utils::show_toast(widget, e.message);
        return;
    }
    // A left basic group stays in the chat list until its history is
    // removed; supergroups and channels disappear on their own.
    if matches!(chat.chat_type(), model::ChatType::BasicGroup(_))
        && let Err(e) =
            tdlib::functions::delete_chat_history(chat_id, true, false, client_id).await
    {
        log::warn!("Failed to remove the left group from the chat list: {e:?}");
    }
}
