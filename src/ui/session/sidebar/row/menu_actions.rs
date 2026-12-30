//! The chat row's context-menu actions beyond pin/archive/read: mute,
//! folders, block, clear history, delete and leave. Behaviour follows the
//! official clients' dialog menu (Android `DialogsActivity`, iOS
//! `ChatListController`); every call goes through TDLib and reports failures
//! with a toast.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::utils;

/// `mute_for` value TDLib treats as "muted forever" (anything above a year).
pub(super) const MUTE_FOREVER: i32 = i32::MAX;

/// Parses the menu's mute target: a number of seconds or `forever`.
pub(super) fn parse_mute_target(target: &str) -> Option<i32> {
    match target {
        "forever" => Some(MUTE_FOREVER),
        seconds => seconds.parse::<i32>().ok().filter(|seconds| *seconds > 0),
    }
}

/// The folder definition after taking `chat_id` out of it: the chat leaves the
/// explicit include and pin lists, and when a chat-type rule could still pull
/// it in, it is excluded explicitly (what the official clients do).
pub(super) fn folder_without_chat(
    mut folder: tdlib::types::ChatFolder,
    chat_id: i64,
) -> tdlib::types::ChatFolder {
    folder.included_chat_ids.retain(|id| *id != chat_id);
    folder.pinned_chat_ids.retain(|id| *id != chat_id);
    let has_type_rule = folder.include_contacts
        || folder.include_non_contacts
        || folder.include_bots
        || folder.include_groups
        || folder.include_channels;
    if has_type_rule && !folder.excluded_chat_ids.contains(&chat_id) {
        folder.excluded_chat_ids.push(chat_id);
    }
    folder
}

/// What kind of "get rid of this chat" entries the menu offers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Removal {
    /// Private, secret and Saved Messages chats: delete the conversation.
    Delete,
    /// Groups the user is a member of.
    LeaveGroup,
    /// Channels the user is subscribed to.
    LeaveChannel,
    /// A group or channel already left: only the local chat remains.
    DeleteLeft,
}

pub(super) fn removal_for(chat: &model::Chat) -> Removal {
    use tdlib::enums::ChatMemberStatus;
    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => Removal::Delete,
        model::ChatType::BasicGroup(group) => match group.status().0 {
            ChatMemberStatus::Left | ChatMemberStatus::Banned(_) => Removal::DeleteLeft,
            ChatMemberStatus::Creator(_)
            | ChatMemberStatus::Administrator(_)
            | ChatMemberStatus::Member(_)
            | ChatMemberStatus::Restricted(_) => Removal::LeaveGroup,
        },
        model::ChatType::Supergroup(group) => match group.status().0 {
            ChatMemberStatus::Left | ChatMemberStatus::Banned(_) => Removal::DeleteLeft,
            ChatMemberStatus::Creator(_)
            | ChatMemberStatus::Administrator(_)
            | ChatMemberStatus::Member(_)
            | ChatMemberStatus::Restricted(_) => {
                if group.is_channel() {
                    Removal::LeaveChannel
                } else {
                    Removal::LeaveGroup
                }
            }
        },
    }
}

pub(super) fn install(klass: &mut <super::imp::Row as ObjectSubclass>::Class) {
    klass.install_action(
        "sidebar-row.mute",
        Some(glib::VariantTy::STRING),
        |widget, _, target| {
            let Some(seconds) = target
                .and_then(|target| target.str().map(str::to_owned))
                .and_then(|target| parse_mute_target(&target))
            else {
                return;
            };
            widget.set_mute_for(seconds);
        },
    );
    klass.install_action("sidebar-row.unmute", None, |widget, _, _| {
        widget.set_mute_for(0);
    });
    klass.install_action(
        "sidebar-row.add-to-folder",
        Some(glib::VariantTy::INT32),
        |widget, _, target| {
            if let Some(folder_id) = target.and_then(|target| target.get::<i32>()) {
                widget.add_to_folder(folder_id);
            }
        },
    );
    klass.install_action(
        "sidebar-row.remove-from-folder",
        Some(glib::VariantTy::INT32),
        |widget, _, target| {
            if let Some(folder_id) = target.and_then(|target| target.get::<i32>()) {
                widget.remove_from_folder(folder_id);
            }
        },
    );
    // Calls, secret chats and stories live on the session widget; the row
    // only supplies the user or chat.
    for (name, session_action) in [
        ("sidebar-row.call", "session.call-user"),
        ("sidebar-row.video-call", "session.video-call-user"),
        ("sidebar-row.secret-chat", "session.new-secret-chat-with"),
    ] {
        klass.install_action(name, None, move |widget, _, _| {
            if let Some(user) = widget.callable_user() {
                widget.activate_session_action(session_action, user.id());
            }
        });
    }
    klass.install_action("sidebar-row.view-stories", None, |widget, _, _| {
        if let Some(item) = widget.item() {
            widget.activate_session_action("session.open-chat-stories", item.chat_().id());
        }
    });
    klass.install_action_async("sidebar-row.block-user", None, |widget, _, _| async move {
        widget.block_user(true).await;
    });
    klass.install_action_async("sidebar-row.unblock-user", None, |widget, _, _| async move {
        widget.block_user(false).await;
    });
    klass.install_action_async(
        "sidebar-row.clear-history",
        None,
        |widget, _, _| async move {
            widget.delete_history(false).await;
        },
    );
    klass.install_action_async("sidebar-row.delete-chat", None, |widget, _, _| async move {
        widget.delete_history(true).await;
    });
    klass.install_action_async("sidebar-row.leave-group", None, |widget, _, _| async move {
        widget.leave_chat().await;
    });
    klass.install_action_async(
        "sidebar-row.leave-channel",
        None,
        |widget, _, _| async move {
            widget.leave_chat().await;
        },
    );
}

impl super::Row {
    /// Refreshes the entries that depend on the chat's current state; called
    /// right before the menu pops up.
    pub(super) fn prepare_menu(&self) {
        let Some(item) = self.item() else {
            return;
        };
        let chat = item.chat_();
        let own = chat.is_own_chat();

        self.action_set_enabled("sidebar-row.mute", !own);
        self.action_set_enabled("sidebar-row.unmute", !own && chat.is_muted());

        let blockable = !own
            && !chat.is_replies_chat()
            && matches!(chat.chat_type(), model::ChatType::Private(_));
        self.action_set_enabled("sidebar-row.block-user", blockable && !chat.is_blocked());
        self.action_set_enabled("sidebar-row.unblock-user", blockable && chat.is_blocked());

        let callable = self.callable_user().is_some();
        self.action_set_enabled("sidebar-row.call", callable);
        self.action_set_enabled("sidebar-row.video-call", callable);
        self.action_set_enabled("sidebar-row.secret-chat", callable);
        self.action_set_enabled(
            "sidebar-row.view-stories",
            chat.session_()
                .story_store()
                .active_stories(chat.id())
                .is_some_and(|active| active.story_count() > 0),
        );

        let removal = removal_for(&chat);
        // Channels have no per-user history to clear; everything else does.
        let is_channel = matches!(
            chat.chat_type(),
            model::ChatType::Supergroup(group) if group.is_channel()
        );
        self.action_set_enabled(
            "sidebar-row.clear-history",
            !is_channel && chat.last_message().is_some(),
        );
        self.action_set_enabled(
            "sidebar-row.delete-chat",
            matches!(removal, Removal::Delete | Removal::DeleteLeft),
        );
        self.action_set_enabled("sidebar-row.leave-group", removal == Removal::LeaveGroup);
        self.action_set_enabled(
            "sidebar-row.leave-channel",
            removal == Removal::LeaveChannel,
        );

        self.fill_folder_section(&item);
    }

    /// Rebuilds the "Add to Folder" / "Remove from Folder" entries from the
    /// account's folder list.
    fn fill_folder_section(&self, item: &model::ChatListItem) {
        let Some(section) = self.imp().folder_section.get() else {
            return;
        };
        section.remove_all();

        let chat = item.chat_();
        let current_folder = item.chat_list_type().chat_folder_id();
        let folders = chat.session_().chat_folder_list();

        let add_menu = gio::Menu::new();
        for position in 0..folders.n_items() {
            let Some(list) = folders.item(position).and_downcast::<model::ChatList>() else {
                continue;
            };
            let Some(folder_id) = list.list_type().chat_folder_id() else {
                continue;
            };
            if Some(folder_id) == current_folder {
                continue;
            }
            let entry = gio::MenuItem::new(Some(&list.title()), None);
            entry.set_action_and_target_value(
                Some("sidebar-row.add-to-folder"),
                Some(&folder_id.to_variant()),
            );
            add_menu.append_item(&entry);
        }
        if add_menu.n_items() > 0 {
            section.append_submenu(Some(&gettext("Add to _Folder")), &add_menu);
        }

        if let Some(folder_id) = current_folder {
            let entry = gio::MenuItem::new(Some(&gettext("Remove from F_older")), None);
            entry.set_action_and_target_value(
                Some("sidebar-row.remove-from-folder"),
                Some(&folder_id.to_variant()),
            );
            section.append_item(&entry);
        }
    }

    /// The user of a private chat who can be called or invited to a secret
    /// chat: a regular user other than oneself.
    fn callable_user(&self) -> Option<model::User> {
        let chat = self.item()?.chat_();
        if chat.is_own_chat() || chat.is_replies_chat() {
            return None;
        }
        match chat.chat_type() {
            model::ChatType::Private(user) => {
                matches!(user.user_type().0, tdlib::enums::UserType::Regular).then_some(user)
            }
            model::ChatType::BasicGroup(_)
            | model::ChatType::Supergroup(_)
            | model::ChatType::Secret(_) => None,
        }
    }

    fn activate_session_action(&self, name: &str, id: i64) {
        if let Err(e) = WidgetExt::activate_action(self, name, Some(&id.to_variant())) {
            log::warn!("Failed to activate {name}: {e}");
        }
    }

    pub(super) fn set_mute_for(&self, seconds: i32) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Err(e) = chat.set_mute_for(seconds).await {
                    utils::show_toast(&obj, e.message);
                }
            }
        ));
    }

    fn add_to_folder(&self, folder_id: i32) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let list = tdlib::enums::ChatList::Folder(tdlib::types::ChatListFolder {
                    chat_folder_id: folder_id,
                });
                match tdlib::functions::add_chat_to_list(chat_id, list, client_id).await {
                    Ok(()) => utils::show_toast(&obj, gettext("Chat added to the folder")),
                    Err(e) => utils::show_toast(&obj, e.message),
                }
            }
        ));
    }

    fn remove_from_folder(&self, folder_id: i32) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let folder = match tdlib::functions::get_chat_folder(folder_id, client_id).await {
                    Ok(tdlib::enums::ChatFolder::ChatFolder(folder)) => folder,
                    Err(e) => {
                        utils::show_toast(&obj, e.message);
                        return;
                    }
                };
                let folder = folder_without_chat(folder, chat_id);
                match tdlib::functions::edit_chat_folder(folder_id, folder, client_id).await {
                    Ok(_) => utils::show_toast(&obj, gettext("Chat removed from the folder")),
                    Err(e) => utils::show_toast(&obj, e.message),
                }
            }
        ));
    }

    async fn block_user(&self, block: bool) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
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
            if dialog.choose_future(Some(self)).await != "block" {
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
                self,
                if block {
                    gettext("User blocked")
                } else {
                    gettext("User unblocked")
                },
            ),
            Err(e) => utils::show_toast(self, e.message),
        }
    }

    /// Clears the history (`remove_from_chat_list` false) or deletes the whole
    /// chat, offering "also for the other side" when TDLib allows a revoke.
    async fn delete_history(&self, remove_from_chat_list: bool) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();

        // The revoke capability lives on the TDLib chat object only.
        let td_chat = match tdlib::functions::get_chat(chat_id, client_id).await {
            Ok(tdlib::enums::Chat::Chat(td_chat)) => td_chat,
            Err(e) => {
                utils::show_toast(self, e.message);
                return;
            }
        };
        let is_group = matches!(
            chat.chat_type(),
            model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_)
        );
        if !td_chat.can_be_deleted_only_for_self && !td_chat.can_be_deleted_for_all_users {
            utils::show_toast(self, gettext("This chat's history can't be deleted"));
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
        if dialog.choose_future(Some(self)).await != "confirm" {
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
            utils::show_toast(self, e.message);
        }
    }

    async fn leave_chat(&self) {
        let Some(chat) = self.item().map(|item| item.chat_()) else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let is_channel = removal_for(&chat) == Removal::LeaveChannel;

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
        if dialog.choose_future(Some(self)).await != "leave" {
            return;
        }

        if delete_check.is_some_and(|check| check.is_active()) {
            if let Err(e) = tdlib::functions::delete_chat(chat_id, client_id).await {
                utils::show_toast(self, e.message);
            }
            return;
        }

        if let Err(e) = tdlib::functions::leave_chat(chat_id, client_id).await {
            utils::show_toast(self, e.message);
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
}

#[cfg(test)]
mod tests {
    use super::folder_without_chat;
    use super::parse_mute_target;

    #[test]
    fn mute_targets_parse_seconds_and_forever() {
        assert_eq!(parse_mute_target("3600"), Some(3600));
        assert_eq!(parse_mute_target("forever"), Some(i32::MAX));
        assert_eq!(parse_mute_target("0"), None);
        assert_eq!(parse_mute_target("-5"), None);
        assert_eq!(parse_mute_target("soon"), None);
    }

    #[test]
    fn removing_a_chat_from_a_plain_folder_only_drops_it() {
        let folder = tdlib::types::ChatFolder {
            included_chat_ids: vec![1, 2, 3],
            pinned_chat_ids: vec![2],
            ..Default::default()
        };
        let folder = folder_without_chat(folder, 2);
        assert_eq!(folder.included_chat_ids, [1, 3]);
        assert!(folder.pinned_chat_ids.is_empty());
        assert!(folder.excluded_chat_ids.is_empty());
    }

    #[test]
    fn removing_a_chat_from_a_rule_folder_excludes_it_once() {
        let folder = tdlib::types::ChatFolder {
            include_groups: true,
            excluded_chat_ids: vec![9],
            ..Default::default()
        };
        let folder = folder_without_chat(folder, 7);
        assert_eq!(folder.excluded_chat_ids, [9, 7]);
        let folder = folder_without_chat(folder, 7);
        assert_eq!(folder.excluded_chat_ids, [9, 7]);
    }
}
