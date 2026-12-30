use std::cell::Cell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use tdlib::enums::BlockList;
use tdlib::enums::MessageSender;

use super::DynamicRows;
use super::chat_picker::ChatPickerKind;
use super::chat_picker::pick_chat;
use super::peer_row;
use super::row_button;
use super::show_error;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

const PAGE_SIZE: i32 = 100;

settings_page! {
    /// The main block list: who is blocked, unblock, block somebody.
    BlockedUsersPage,
    "PaplSettingsBlockedUsersPage",
    "/io/github/toxblh/strizh/ui/session/settings/blocked_users_page.ui",
    children {
        block_row: adw::ButtonRow,
        blocked_group: adw::PreferencesGroup,
        placeholder_row: adw::ActionRow,
        more_row: adw::ButtonRow,
    }
    state {
        rows: DynamicRows,
        loaded: Cell<i32>,
    }
}

impl BlockedUsersPage {
    pub(crate) fn new(session: &ui::Session) -> Self {
        let obj = Self::create(session);
        let imp = obj.imp();

        imp.block_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| obj.pick_user_to_block()
        ));
        imp.more_row.connect_activated(clone!(
            #[weak]
            obj,
            move |_| {
                utils::spawn(async move {
                    obj.load_more().await;
                });
            }
        ));

        utils::spawn(clone!(
            #[weak]
            obj,
            async move {
                obj.reload().await;
            }
        ));
        obj
    }

    async fn reload(&self) {
        let imp = self.imp();
        imp.rows.clear(&imp.blocked_group);
        imp.loaded.set(0);
        self.load_more().await;
    }

    async fn load_more(&self) {
        let imp = self.imp();

        let senders = match tdlib::functions::get_blocked_message_senders(
            BlockList::Main,
            imp.loaded.get(),
            PAGE_SIZE,
            self.client_id(),
        )
        .await
        {
            Ok(tdlib::enums::MessageSenders::MessageSenders(senders)) => senders,
            Err(e) => {
                show_error(self, &gettext("Failed to load the blocked users"), &e);
                imp.placeholder_row
                    .set_title(&gettext("Could not load the blocked users"));
                return;
            }
        };

        let model = self.model();
        let count = senders.senders.len() as i32;
        for sender in senders.senders {
            let row = match &sender {
                MessageSender::User(data) => {
                    let user = model.user_or_fetch(data.user_id);
                    let subtitle = if user.username().is_empty() {
                        user.phone_number()
                    } else {
                        format!("@{}", user.username())
                    };
                    peer_row(&user, &strings::user_display_name(&user, true), &subtitle)
                }
                MessageSender::Chat(data) => match model.chat_or_fetch(data.chat_id).await {
                    Some(chat) => peer_row(&chat, &chat.title(), ""),
                    None => adw::ActionRow::builder()
                        .title(gettext("Chat"))
                        .subtitle(data.chat_id.to_string())
                        .build(),
                },
            };

            let unblock_button = row_button("edit-delete-symbolic", &gettext("Unblock"));
            unblock_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    let sender = sender.clone();
                    utils::spawn(async move {
                        obj.set_blocked(sender, false).await;
                    });
                }
            ));
            row.add_suffix(&unblock_button);
            imp.rows.add(&imp.blocked_group, &row);
        }

        imp.loaded.set(imp.loaded.get() + count);
        imp.placeholder_row.set_title(&gettext("Nobody is blocked"));
        imp.placeholder_row.set_visible(imp.rows.len() == 0);
        imp.more_row
            .set_visible(count > 0 && imp.loaded.get() < senders.total_count);
    }

    fn pick_user_to_block(&self) {
        pick_chat(
            self,
            self.session(),
            ChatPickerKind::Users,
            &gettext("Block User"),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |chat: model::Chat| {
                    let Some(user) = chat.chat_type().user() else {
                        return;
                    };
                    let sender =
                        MessageSender::User(tdlib::types::MessageSenderUser { user_id: user.id() });
                    utils::spawn(async move {
                        obj.set_blocked(sender, true).await;
                    });
                }
            ),
        );
    }

    async fn set_blocked(&self, sender: MessageSender, blocked: bool) {
        let result = tdlib::functions::set_message_sender_block_list(
            sender,
            blocked.then_some(BlockList::Main),
            self.client_id(),
        )
        .await;

        match result {
            Ok(()) => self.reload().await,
            Err(e) => show_error(
                self,
                &if blocked {
                    gettext("Failed to block the user")
                } else {
                    gettext("Failed to unblock")
                },
                &e,
            ),
        }
    }
}
