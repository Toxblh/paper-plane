use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::panel;
use super::sending::effective_permissions;
use crate::model;
use crate::strings;
use crate::types::MessageId;
use crate::utils;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChatActionBarState {
    #[default]
    Composing,
    Replying(i64),
    /// Replying to a message of another chat (chat id, message id): how a
    /// channel post is answered by someone who cannot write in the channel.
    ReplyingExternal(i64, i64),
    Editing(i64),
}

impl ChatActionBarState {
    pub(super) fn replying(&self) -> i64 {
        match self {
            Self::Replying(message_id) => *message_id,
            _ => 0,
        }
    }
}

impl ChatActionBar {
    pub(super) fn cancel_action(&self) {
        use ChatActionBarState::*;

        if let Editing(_) = self.imp().state.get() {
            if let Some(draft_message) = self.chat().and_then(|c| c.draft_message()) {
                self.load_draft_message(draft_message);
            } else {
                self.reset();
            }
        } else {
            self.set_state(Composing);
        }
    }

    pub(super) fn set_state(&self, state: ChatActionBarState) {
        let imp = self.imp();
        if imp.state.get() == state {
            return;
        }

        let generation = imp.state_change_generation.get().wrapping_add(1);
        imp.state_change_generation.set(generation);

        // A quote belongs to the reply it was picked for.
        imp.reply_quote.replace(None);

        if let ChatActionBarState::Editing(_) = imp.state.get() {
            self.imp().message_entry.set_formatted_text(None);
        }

        if let ChatActionBarState::Editing(_) = state {
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    if obj.imp().state_change_generation.get() != generation {
                        return;
                    }
                    obj.save_message_as_draft().await;
                    if obj.imp().state_change_generation.get() == generation {
                        obj.apply_state(state, generation);
                    }
                }
            ));
            return;
        }

        self.apply_state(state, generation);
    }

    fn apply_state(&self, state: ChatActionBarState, generation: u64) {
        let imp = self.imp();
        imp.state.set(state);

        self.update_top_bar();
        self.update_send_button();
        // Editing changes which panel is due (it hides the bot keyboard and
        // keeps the entry where new messages are not allowed).
        self.update_stack_page();

        if let ChatActionBarState::Editing(message_id) = state {
            self.load_message_to_edit(message_id, generation);
        }
    }

    pub(super) fn update_top_bar(&self) {
        use ChatActionBarState::*;
        let imp = self.imp();

        match imp.state.get() {
            Composing => {
                imp.top_bar_title_label.set_text(None);
                imp.top_bar_message_label.set_text(None);
                imp.top_bar_revealer.set_reveal_child(false);
            }
            Replying(message_id) => {
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&strings::message_sender(&message.sender(), true)));
                    // A quoting reply previews the quoted fragment.
                    let preview = match imp.reply_quote.borrow().as_ref() {
                        Some(quote) => format!("“{}”", quote.text.text),
                        None => strings::message_content(&message),
                    };
                    imp.top_bar_message_label.set_text(Some(&preview));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            ReplyingExternal(chat_id, message_id) => {
                let origin = self
                    .chat()
                    .and_then(|chat| chat.session_().try_chat(chat_id));
                imp.top_bar_title_label.set_text(Some(
                    &origin
                        .as_ref()
                        .map(|chat| chat.title())
                        .unwrap_or_else(|| gettext("Unknown")),
                ));
                // The message is at hand when the reply was started from
                // its chat; a draft restored later may not have it.
                let preview = origin
                    .and_then(|chat| chat.message(message_id))
                    .map(|message| strings::message_content(&message))
                    .unwrap_or_else(|| gettext("Message"));
                imp.top_bar_message_label.set_text(Some(&preview));
                imp.top_bar_image
                    .set_icon_name(Some("mail-reply-sender-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
            Editing(message_id) => {
                if let Some(message) = self.chat().and_then(|c| c.message(message_id)) {
                    imp.top_bar_title_label
                        .set_text(Some(&gettext("Edit Message")));
                    imp.top_bar_message_label
                        .set_text(Some(&strings::message_content(&message)));
                } else {
                    imp.top_bar_title_label.set_text(Some(&gettext("Unknown")));
                    imp.top_bar_message_label
                        .set_text(Some(&gettext("Deleted Message")));
                }

                imp.top_bar_image.set_icon_name(Some("edit-symbolic"));
                imp.top_bar_revealer.set_reveal_child(true);
            }
        }
    }

    /// Shows the button that fits the state: send, save (edit) or the
    /// microphone (see `panel::send_button_kind`).
    pub(super) fn update_send_button(&self) {
        let imp = self.imp();
        let text_is_blank = !imp
            .message_entry
            .formatted_text()
            .is_some_and(|text| text.0.text.contains(|c: char| !c.is_whitespace()));
        let editing = matches!(imp.state.get(), ChatActionBarState::Editing(_));
        let recording = self.is_recording();
        let can_send_voice_notes = self
            .chat()
            .is_some_and(|chat| effective_permissions(&chat).can_send_voice_notes);

        let kind =
            panel::send_button_kind(text_is_blank, editing, recording, can_send_voice_notes);
        let record = kind == panel::SendButtonKind::Record;
        imp.record_button.set_visible(record);
        imp.send_message_button.set_visible(!record);
        imp.send_message_button
            .set_icon_name(if kind == panel::SendButtonKind::Save {
                "done-symbolic"
            } else {
                "go-up-symbolic"
            });
        if recording {
            imp.record_button.set_icon_name("go-up-symbolic");
            imp.record_button
                .set_tooltip_text(Some(&gettext("Send Voice Message")));
        } else {
            imp.record_button
                .set_icon_name("audio-input-microphone-symbolic");
            imp.record_button
                .set_tooltip_text(Some(&gettext("Record Voice Message")));
        }
    }

    fn load_message_to_edit(&self, id: MessageId, generation: u64) {
        if let Some(chat) = self.chat()
            && let Some(message) = chat.message(id)
        {
            let text = match message.content().0 {
                tdlib::enums::MessageContent::MessageText(data) => Some(data.text),
                other => super::super::captioned_media_caption(&other).cloned(),
            };

            // The entities come back as formatting in the entry (bold as
            // bold, links as links), so no Markdown round trip is needed.
            if let Some(text) = text
                && imp_generation_matches(self, id, generation)
            {
                self.imp()
                    .message_entry
                    .set_formatted_text(Some(model::BoxedFormattedText(text)));
            }
        }
    }

    pub(super) fn reset(&self) {
        self.set_state(ChatActionBarState::Composing);
        self.imp().message_entry.set_formatted_text(None);
    }
}

/// Whether the bar is still editing `id` in the state change `generation`.
fn imp_generation_matches(obj: &ChatActionBar, id: MessageId, generation: u64) -> bool {
    let imp = obj.imp();
    imp.state_change_generation.get() == generation
        && imp.state.get() == ChatActionBarState::Editing(id)
}
