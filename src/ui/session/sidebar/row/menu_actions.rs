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

use crate::model;
use crate::ui::session::chat_actions;
use crate::ui::session::chat_menu_items::ListFacts;
use crate::ui::session::chat_menu_items::ListItem;
use crate::ui::session::chat_menu_items::list_groups;
use crate::utils;

pub(super) use crate::ui::session::chat_actions::MUTE_FOREVER;

/// Telegram's service notifications account.
const SERVICE_USER_ID: i64 = 777000;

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
    // The menu's single "Delete": a conversation is deleted, a group or a
    // channel is left.
    klass.install_action_async("sidebar-row.delete", None, |widget, _, _| async move {
        if let Some(chat) = widget.item().map(|item| item.chat_()) {
            chat_actions::remove_chat(&widget, &chat).await;
        }
    });
    // Never activated: enabled while the "Mute" submenu is to be shown.
    klass.install_action("sidebar-row.mute-menu", None, |_, _, _| {});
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
        let kind = chat_actions::kind(&chat);
        let user = chat.chat_type().user();
        let folders = chat.session_().chat_folder_list();
        let facts = ListFacts {
            kind,
            is_public: chat_actions::is_public(&chat),
            pinned: item.is_pinned(),
            muted: chat.is_muted(),
            archived: matches!(item.chat_list_type().0, tdlib::enums::ChatList::Archive),
            unread: super::updates::effective_unread(&chat) > 0 || chat.is_marked_as_unread(),
            is_service: chat.is_replies_chat()
                || user.as_ref().is_some_and(|user| {
                    user.id() == SERVICE_USER_ID
                        || !matches!(
                            user.user_type().0,
                            tdlib::enums::UserType::Regular | tdlib::enums::UserType::Bot(_)
                        )
                }),
            is_support: user.as_ref().is_some_and(|user| user.is_support()),
            is_blocked: chat.is_blocked(),
            in_folder: item.chat_list_type().chat_folder_id().is_some(),
            has_folders: folders.n_items() > 0,
            has_history: chat.last_message().is_some(),
        };
        let shown = list_groups(&facts).concat();
        for (action, entry) in [
            ("sidebar-row.pin", ListItem::Pin),
            ("sidebar-row.unpin", ListItem::Unpin),
            ("sidebar-row.mute-menu", ListItem::Mute),
            ("sidebar-row.unmute", ListItem::Unmute),
            ("sidebar-row.archive", ListItem::Archive),
            ("sidebar-row.unarchive", ListItem::Unarchive),
            ("sidebar-row.mark-as-read", ListItem::MarkAsRead),
            ("sidebar-row.mark-as-unread", ListItem::MarkAsUnread),
            ("sidebar-row.clear-history", ListItem::ClearHistory),
            ("sidebar-row.block-user", ListItem::BlockUser),
            ("sidebar-row.unblock-user", ListItem::UnblockUser),
        ] {
            self.action_set_enabled(action, shown.contains(&entry));
        }

        // What only this application has here; a pointer convenience, so
        // the phone layout leaves it out as the mobile clients do.
        let touch = self
            .root()
            .is_some_and(|root| root.has_css_class("narrow"));
        self.action_set_enabled("sidebar-row.open-in-window", !touch);
        let callable = !touch && self.callable_user().is_some();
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

        // The swipe's delete action goes by the same rule as before.
        let removal = removal_for(&chat);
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
        if let Some(chat) = self.item().map(|item| item.chat_()) {
            chat_actions::block_user(self, &chat, block).await;
        }
    }

    async fn delete_history(&self, remove_from_chat_list: bool) {
        if let Some(chat) = self.item().map(|item| item.chat_()) {
            chat_actions::delete_history(self, &chat, remove_from_chat_list).await;
        }
    }

    async fn leave_chat(&self) {
        if let Some(chat) = self.item().map(|item| item.chat_()) {
            chat_actions::leave_chat(self, &chat).await;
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
