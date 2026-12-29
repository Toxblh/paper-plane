//! The floating buttons above "scroll to bottom" that jump to the next
//! unread mention and to the next unread reaction, with their counters
//! (`searchChatMessages` with `searchMessagesFilterUnreadMention` /
//! `searchMessagesFilterUnreadReaction`). The mark is cleared by TDLib once
//! the message is viewed, which the history reports as rows become visible
//! (`viewMessages`).

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::ChatHistory;
use crate::utils;

/// Height the scroll-to-bottom button takes when shown (34 px + 2 × 9 px).
const SCROLL_DOWN_HEIGHT: i32 = 52;
/// How many unread marks one request looks at to find the oldest.
const SEARCH_LIMIT: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum JumpKind {
    Mention,
    Reaction,
}

/// The widgets of one jump button.
#[derive(Debug)]
struct JumpButton {
    root: gtk::Overlay,
    count: gtk::Label,
}

#[derive(Debug)]
pub(super) struct JumpButtons {
    container: gtk::Box,
    mention: JumpButton,
    reaction: JumpButton,
}

/// The counter text: nothing for zero, "99+" past two digits.
pub(super) fn count_label(count: i32) -> Option<String> {
    match count {
        i32::MIN..=0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

/// Which of the found messages to jump to: the oldest one that is not
/// `skip` (the message a previous press already went to and whose mark has
/// not been cleared yet). `ids` are newest first, as TDLib returns them.
pub(super) fn jump_target(ids: &[i64], skip: Option<i64>) -> Option<i64> {
    ids.iter()
        .rev()
        .copied()
        .find(|id| Some(*id) != skip)
        .or_else(|| ids.last().copied())
}

fn build_button(glyph: &str, tooltip: &str) -> (JumpButton, gtk::Button) {
    let button = gtk::Button::builder()
        .child(
            &gtk::Label::builder()
                .label(glyph)
                .css_classes(["jump-glyph"])
                .build(),
        )
        .halign(gtk::Align::Center)
        .valign(gtk::Align::End)
        .tooltip_text(tooltip)
        .css_classes(["circular", "opaque", "scroll-to-bottom"])
        .build();
    button.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    let count = gtk::Label::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .can_target(false)
        .css_classes(["unread-count"])
        .build();
    let root = gtk::Overlay::builder()
        .child(&button)
        .visible(false)
        .build();
    root.add_overlay(&count);
    (JumpButton { root, count }, button)
}

impl ChatHistory {
    /// Creates the buttons and puts them over the history; called once.
    pub(super) fn setup_jump_buttons(&self) {
        let imp = self.imp();

        let (mention, mention_button) = build_button("@", &gettext("Go to the next mention"));
        let (reaction, reaction_button) =
            build_button("\u{2665}\u{FE0E}", &gettext("Go to the next reaction"));
        mention_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.jump_to_unread(JumpKind::Mention)
        ));
        reaction_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.jump_to_unread(JumpKind::Reaction)
        ));

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .build();
        container.append(&mention.root);
        container.append(&reaction.root);
        imp.content_overlay.add_overlay(&container);

        // The pinned-list page covers the history; the buttons, added to the
        // overlay after it, stayed on top of that page.
        imp.pinned_view.connect_visible_notify(clone!(
            #[weak]
            container,
            move |pinned_view| container.set_visible(!pinned_view.get_visible())
        ));

        // Sit right above the scroll-to-bottom button while it is shown.
        imp.scroll_down_revealer
            .connect_reveal_child_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.update_jump_buttons_position()
            ));

        let _ = imp.jump_buttons.set(JumpButtons {
            container,
            mention,
            reaction,
        });
        self.update_jump_buttons_position();
    }

    pub(super) fn update_jump_buttons_position(&self) {
        let imp = self.imp();
        let Some(buttons) = imp.jump_buttons.get() else {
            return;
        };
        let scroll_down = if imp.scroll_down_revealer.reveals_child() {
            SCROLL_DOWN_HEIGHT
        } else {
            0
        };
        buttons
            .container
            .set_margin_bottom(imp.bottom_inset.get() + scroll_down);
    }

    /// Shows each button with its counter while the chat has unread marks of
    /// its kind. Inside a comment thread or a topic window the chat-wide
    /// counters do not describe what is on screen, so the buttons hide.
    pub(super) fn update_jump_buttons(&self) {
        let imp = self.imp();
        let Some(buttons) = imp.jump_buttons.get() else {
            return;
        };
        let chat = self
            .chat()
            .filter(|_| !self.is_thread_mode() && self.current_topic_id().is_none());
        let (mentions, reactions) = chat
            .map(|chat| (chat.unread_mention_count(), chat.unread_reaction_count()))
            .unwrap_or_default();
        for (button, count) in [(&buttons.mention, mentions), (&buttons.reaction, reactions)] {
            match count_label(count) {
                Some(label) => {
                    button.count.set_label(&label);
                    button.root.set_visible(true);
                }
                None => button.root.set_visible(false),
            }
        }
    }

    /// Reveals the oldest unread mention or reaction of the chat.
    fn jump_to_unread(&self, kind: JumpKind) {
        let Some(chat) = self.chat() else {
            return;
        };
        let imp = self.imp();
        let generation = imp.generation.get();
        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        let filter = match kind {
            JumpKind::Mention => tdlib::enums::SearchMessagesFilter::UnreadMention,
            JumpKind::Reaction => tdlib::enums::SearchMessagesFilter::UnreadReaction,
        };
        let skip = imp.last_jump_target.get().filter(|(k, _)| *k == kind).map(|(_, id)| id);

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    None,
                    String::new(),
                    None,
                    0,
                    0,
                    SEARCH_LIMIT,
                    Some(filter),
                    client_id,
                )
                .await;
                if !obj.is_current_chat(generation, chat_id) {
                    return;
                }
                match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                        let ids: Vec<i64> =
                            found.messages.iter().map(|message| message.id).collect();
                        for message in found.messages {
                            chat.upsert_message(message);
                        }
                        match jump_target(&ids, skip) {
                            Some(message_id) => {
                                obj.imp().last_jump_target.set(Some((kind, message_id)));
                                obj.reveal_message(message_id);
                            }
                            // The counter was stale: nothing is unread anymore.
                            None => obj.clear_stale_unread(kind),
                        }
                    }
                    Err(e) => {
                        log::warn!("Searching unread {kind:?} failed: {e:?}");
                        utils::show_toast(&obj, e.message);
                    }
                }
            }
        ));
    }

    /// The server reports nothing unread although the counter is positive:
    /// reset it (`readAllChatMentions` / `readAllChatReactions`).
    fn clear_stale_unread(&self, kind: JumpKind) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(async move {
            let result = match kind {
                JumpKind::Mention => {
                    tdlib::functions::read_all_chat_mentions(chat_id, client_id).await
                }
                JumpKind::Reaction => {
                    tdlib::functions::read_all_chat_reactions(chat_id, client_id).await
                }
            };
            if let Err(e) = result {
                log::warn!("Failed to reset unread {kind:?}: {e:?}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_hides_at_zero_and_caps_at_two_digits() {
        assert_eq!(count_label(0), None);
        assert_eq!(count_label(-3), None);
        assert_eq!(count_label(1).as_deref(), Some("1"));
        assert_eq!(count_label(99).as_deref(), Some("99"));
        assert_eq!(count_label(100).as_deref(), Some("99+"));
    }

    #[test]
    fn jump_goes_to_the_oldest_and_then_moves_on() {
        // Newest first.
        let ids = [30, 20, 10];
        assert_eq!(jump_target(&ids, None), Some(10));
        // 10 was visited but its mark is still pending: go to the next one.
        assert_eq!(jump_target(&ids, Some(10)), Some(20));
        // Only the visited one is left: stay on it.
        assert_eq!(jump_target(&[10], Some(10)), Some(10));
        assert_eq!(jump_target(&[], None), None);
    }
}
