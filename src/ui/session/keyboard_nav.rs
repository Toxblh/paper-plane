//! Keyboard navigation of the chat list: previous/next chat, folders by
//! number and muting the open chat. The shortcuts themselves are application
//! accelerators (`Application::setup_accels`).

use gettextrs::gettext;
use glib::clone;
use gtk::gio::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;

/// The index to move to from `current` in a list of `len` chats. Without a
/// current chat, "next" starts at the top and "previous" does nothing; the
/// ends do not wrap (Telegram Desktop behaves the same).
fn adjacent_index(current: Option<usize>, len: usize, forward: bool) -> Option<usize> {
    match (current, forward) {
        (None, true) => (len > 0).then_some(0),
        (None, false) => None,
        (Some(index), true) => (index + 1 < len).then_some(index + 1),
        (Some(index), false) => index.checked_sub(1),
    }
}

impl ui::Session {
    fn folder_bar(&self) -> Option<ui::SidebarChatFolderBar> {
        utils::descendant::<_, ui::SidebarChatFolderBar>(&*self.imp().sidebar)
    }

    /// Opens the chat above (`forward` false) or below the open one in the
    /// chat list currently displayed.
    pub(crate) fn select_adjacent_chat(&self, forward: bool) {
        let Some(list) = self.folder_bar().and_then(|bar| bar.selected_chat_list()) else {
            return;
        };
        let chats: Vec<model::Chat> = (0..list.n_items())
            .filter_map(|position| list.item(position).and_downcast::<model::ChatListItem>())
            .map(|item| item.chat_())
            .collect();
        let current = self
            .imp()
            .content
            .chat()
            .and_then(|open| chats.iter().position(|chat| *chat == open));
        if let Some(index) = adjacent_index(current, chats.len(), forward) {
            self.select_chat(chats[index].id());
        }
    }

    /// Shows the `index`-th entry of the folder bar (0-based, "All Chats"
    /// counted at its position).
    pub(crate) fn select_folder(&self, index: u32) {
        let (Some(bar), Some(model)) = (self.folder_bar(), self.model()) else {
            return;
        };
        if let Some(list) = model
            .chat_folder_list()
            .item(index)
            .and_downcast::<model::ChatList>()
        {
            bar.set_selected_chat_list(list);
        }
    }

    /// Mutes the open chat forever, or unmutes it when it is muted.
    pub(crate) fn toggle_current_chat_mute(&self) {
        let Some(chat) = self.imp().content.chat().filter(|chat| !chat.is_own_chat()) else {
            return;
        };
        let mute = !chat.is_muted();
        utils::spawn(clone!(
            #[weak(rename_to = session)]
            self,
            async move {
                match chat.set_mute_for(if mute { i32::MAX } else { 0 }).await {
                    Ok(()) => utils::show_toast(
                        &session,
                        if mute {
                            gettext("Notifications muted")
                        } else {
                            gettext("Notifications unmuted")
                        },
                    ),
                    Err(e) => utils::show_toast(&session, e.message),
                }
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::adjacent_index;

    #[test]
    fn moves_within_the_list_without_wrapping() {
        assert_eq!(adjacent_index(Some(1), 3, true), Some(2));
        assert_eq!(adjacent_index(Some(2), 3, true), None);
        assert_eq!(adjacent_index(Some(1), 3, false), Some(0));
        assert_eq!(adjacent_index(Some(0), 3, false), None);
    }

    #[test]
    fn without_an_open_chat_next_starts_at_the_top() {
        assert_eq!(adjacent_index(None, 3, true), Some(0));
        assert_eq!(adjacent_index(None, 3, false), None);
        assert_eq!(adjacent_index(None, 0, true), None);
    }
}
