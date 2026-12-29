//! Bot reply keyboards (`replyMarkupShowKeyboard`) and forced replies
//! (`replyMarkupForceReply`): the chat's default reply markup is loaded from
//! the message TDLib points at and rendered as a panel under the entry.

use gettextrs::gettext;
use adw::prelude::*;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::ChatActionBarState;
use super::compose;
use super::panel;
use super::sending::chat_kind;
use crate::i18n::gettext_f;
use crate::utils;

/// The keyboard currently attached to the chat.
#[derive(Debug, Clone)]
pub(super) struct BotKeyboard {
    /// The message the markup came from.
    pub(super) message_id: i64,
    pub(super) one_time: bool,
}

impl ChatActionBar {
    pub(super) fn setup_bot_keyboard(&self) {
        self.imp().keyboard_button.connect_toggled(clone!(
            #[weak(rename_to = obj)]
            self,
            move |button| {
                let imp = obj.imp();
                if !button.is_visible() {
                    return;
                }
                let hidden = !button.is_active();
                if imp.bot_keyboard_hidden.replace(hidden) != hidden {
                    obj.update_stack_page();
                }
            }
        ));
    }

    /// Loads the chat's default reply markup; called on chat switch and when
    /// `updateChatReplyMarkup` changes the message it comes from.
    pub(super) fn update_reply_markup(&self) {
        let imp = self.imp();
        imp.reply_markup_generation
            .set(imp.reply_markup_generation.get().wrapping_add(1));
        let generation = imp.reply_markup_generation.get();

        let Some(chat) = self.chat() else {
            self.clear_bot_keyboard();
            return;
        };
        let message_id = chat.reply_markup_message_id();
        if message_id == 0 {
            self.clear_bot_keyboard();
            return;
        }

        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_message(chat_id, message_id, client_id).await;
                if obj.imp().reply_markup_generation.get() != generation {
                    return;
                }
                let markup = match result {
                    Ok(tdlib::enums::Message::Message(message)) => message.reply_markup,
                    Err(e) => {
                        log::debug!("Reply markup message unavailable: {}", e.message);
                        None
                    }
                };
                match markup {
                    Some(tdlib::enums::ReplyMarkup::ShowKeyboard(keyboard)) => {
                        obj.show_bot_keyboard(message_id, keyboard);
                    }
                    Some(tdlib::enums::ReplyMarkup::ForceReply(data)) => {
                        obj.clear_bot_keyboard();
                        obj.force_reply(message_id, &data.input_field_placeholder);
                    }
                    // An inline keyboard belongs to its message, and a
                    // removed keyboard arrives as "no markup message".
                    Some(tdlib::enums::ReplyMarkup::InlineKeyboard(_))
                    | Some(tdlib::enums::ReplyMarkup::RemoveKeyboard(_))
                    | None => obj.clear_bot_keyboard(),
                }
            }
        ));
    }

    fn set_entry_placeholder(&self, placeholder: &str) {
        let text = if placeholder.is_empty() {
            gettext("Message")
        } else {
            placeholder.to_owned()
        };
        self.imp().message_entry.set_placeholder_text(Some(&text));
    }

    fn clear_bot_keyboard(&self) {
        let imp = self.imp();
        let had_keyboard = imp.bot_keyboard.take().is_some();
        while let Some(child) = imp.bot_keyboard_box.first_child() {
            imp.bot_keyboard_box.remove(&child);
        }
        self.set_entry_placeholder("");
        if had_keyboard {
            self.update_stack_page();
        }
    }

    fn show_bot_keyboard(&self, message_id: i64, keyboard: tdlib::types::ReplyMarkupShowKeyboard) {
        let imp = self.imp();
        while let Some(child) = imp.bot_keyboard_box.first_child() {
            imp.bot_keyboard_box.remove(&child);
        }

        for row in keyboard.rows {
            let row_box = gtk::Box::builder().spacing(6).homogeneous(true).build();
            for button in row {
                let widget = gtk::Button::builder()
                    .label(&button.text)
                    .hexpand(true)
                    .css_classes(["small-pill"])
                    .build();
                if let Some(label) = widget.child().and_downcast::<gtk::Label>() {
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                }
                match button.style {
                    tdlib::enums::ButtonStyle::Default => {}
                    tdlib::enums::ButtonStyle::Primary => widget.add_css_class("accent"),
                    tdlib::enums::ButtonStyle::Danger => widget.add_css_class("error"),
                    tdlib::enums::ButtonStyle::Success => widget.add_css_class("success"),
                }
                widget.connect_clicked(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |_| obj.bot_keyboard_button_clicked(&button)
                ));
                row_box.append(&widget);
            }
            imp.bot_keyboard_box.append(&row_box);
        }

        imp.bot_keyboard.replace(Some(BotKeyboard {
            message_id,
            one_time: keyboard.one_time,
        }));
        // A new keyboard from the bot shows up expanded.
        imp.bot_keyboard_hidden.set(false);
        self.set_entry_placeholder(&keyboard.input_field_placeholder);
        self.update_stack_page();
    }

    /// `replyMarkupForceReply`: start a reply to the bot's message, then tell
    /// TDLib the markup was used so it is not applied again.
    fn force_reply(&self, message_id: i64, placeholder: &str) {
        if self.imp().state.get() == ChatActionBarState::Composing {
            self.reply_to_message_id(message_id);
        }
        self.set_entry_placeholder(placeholder);
        self.delete_reply_markup(message_id);
    }

    fn delete_reply_markup(&self, message_id: i64) {
        let Some(chat) = self.chat() else {
            return;
        };
        let chat_id = chat.id();
        let client_id = chat.session_().client_().id();
        utils::spawn(async move {
            if let Err(e) =
                tdlib::functions::delete_chat_reply_markup(chat_id, message_id, client_id).await
            {
                log::debug!("Could not delete the chat reply markup: {}", e.message);
            }
        });
    }

    /// A one-time keyboard hides after its first use (it stays reachable
    /// through the toggle button until the bot replaces it).
    pub(super) fn bot_keyboard_used(&self) {
        let imp = self.imp();
        let Some(keyboard) = imp.bot_keyboard.borrow().clone() else {
            return;
        };
        if keyboard.one_time && !imp.bot_keyboard_hidden.replace(true) {
            self.delete_reply_markup(keyboard.message_id);
            self.update_stack_page();
        }
    }

    fn bot_keyboard_button_clicked(&self, button: &tdlib::types::KeyboardButton) {
        use tdlib::enums::KeyboardButtonType::*;

        match &button.r#type {
            Text => {
                let text = button.text.clone();
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        obj.send_keyboard_text(text).await;
                    }
                ));
            }
            RequestPhoneNumber => {
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        obj.share_own_phone_number().await;
                    }
                ));
            }
            RequestLocation => {
                self.send_location();
                self.bot_keyboard_used();
            }
            RequestPoll(data) => {
                self.create_poll(compose::poll_dialog::PollDialogOptions {
                    force_anonymous: false,
                    force_quiz: data.force_quiz,
                    force_regular: data.force_regular,
                });
                self.bot_keyboard_used();
            }
            RequestUsers(_) | RequestChat(_) | RequestManagedBot(_) => {
                utils::show_toast(self, gettext("This bot button is not supported yet"));
            }
            WebApp(_) => {
                utils::show_toast(self, gettext("Mini apps are not supported yet"));
            }
        }
    }

    /// A text button sends its label. In groups the message replies to the
    /// keyboard's message, so the bot can tell whom the answer is for.
    async fn send_keyboard_text(&self, text: String) {
        let imp = self.imp();
        let Some(mut target) = self.send_target() else {
            return;
        };
        let keyboard_message_id = imp.bot_keyboard.borrow().as_ref().map(|k| k.message_id);
        let in_group = matches!(
            chat_kind(&target.chat),
            panel::ChatKind::BasicGroup | panel::ChatKind::Supergroup
        );
        if target.reply_to.is_none()
            && in_group
            && let Some(message_id) = keyboard_message_id
        {
            target.reply_to = Some(tdlib::enums::InputMessageReplyTo::Message(
                tdlib::types::InputMessageReplyToMessage {
                    message_id,
                    ..Default::default()
                },
            ));
        }

        let content =
            tdlib::enums::InputMessageContent::InputMessageText(tdlib::types::InputMessageText {
                text: tdlib::types::FormattedText {
                    text,
                    entities: Vec::new(),
                },
                link_preview_options: None,
                // The button does not touch what the user is typing.
                clear_draft: false,
            });
        let result = tdlib::functions::send_message(
            target.chat_id,
            target.topic,
            target.reply_to,
            None,
            content,
            target.client_id,
        )
        .await;
        match result {
            Ok(_) => self.bot_keyboard_used(),
            Err(e) => {
                log::warn!("Error sending a keyboard button text: {e:?}");
                utils::show_toast(self, e.message);
            }
        }
    }

    /// `keyboardButtonTypeRequestPhoneNumber`: after an explicit confirmation,
    /// sends the user's own contact card.
    async fn share_own_phone_number(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Share your phone number?"))
            .body(gettext_f(
                "{chat} will receive your phone number.",
                &[("chat", &chat.title())],
            ))
            .build();
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("share", &gettext("_Share")),
        ]);
        dialog.set_response_appearance("share", adw::ResponseAppearance::Suggested);
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(self)).await != "share" {
            return;
        }

        let me = chat.session_().me_();
        self.send_user_as_contact(&me);
        self.bot_keyboard_used();
    }
}
