//! Composer additions around the entry: the strip of stickers suggested for a
//! single typed emoji (`getStickers`) and the "send as" identity button
//! (`getChatAvailableMessageSenders`, `setChatMessageSender`).

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::ChatActionBarState;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// How long the entry has to rest on an emoji before stickers are asked for.
const SUGGESTION_DEBOUNCE: Duration = Duration::from_millis(250);
/// How many stickers the strip offers.
const SUGGESTION_LIMIT: i32 = 24;
/// Edge of one sticker cell in the strip and of the sticker in it (Android
/// `StickerCell`: a 76 by 78 dp cell around a 66 dp picture).
const SUGGESTION_CELL: i32 = 76;
const SUGGESTION_STICKER: i32 = 66;
/// Side of the sticker shown while one of the strip is held.
const SUGGESTION_PREVIEW: i32 = 200;

fn is_emoji_base(ch: char) -> bool {
    let code = ch as u32;
    matches!(
        code,
        0x1F000..=0x1FAFF
            | 0x2600..=0x27BF
            | 0x2190..=0x21FF
            | 0x2300..=0x23FF
            | 0x2460..=0x24FF
            | 0x25A0..=0x25FF
            | 0x2900..=0x297F
            | 0x2B00..=0x2BFF
            | 0x3030
            | 0x303D
            | 0x3297
            | 0x3299
            | 0x00A9
            | 0x00AE
            | 0x203C
            | 0x2049
            | 0x2122
            | 0x2139
    )
}

fn is_emoji_modifier(ch: char) -> bool {
    let code = ch as u32;
    matches!(code, 0xFE0F | 0xFE0E | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

fn is_regional_indicator(ch: char) -> bool {
    (0x1F1E6..=0x1F1FF).contains(&(ch as u32))
}

/// The text as an emoji, when it is exactly one emoji (with its modifiers,
/// ZWJ sequence or flag pair) and nothing else but surrounding whitespace.
pub(crate) fn single_emoji(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    let mut chars = trimmed.chars().peekable();
    let first = chars.next()?;

    // Keycaps: a digit, '#' or '*' followed by the enclosing keycap.
    if first.is_ascii_digit() || first == '#' || first == '*' {
        let rest: Vec<char> = chars.collect();
        return matches!(rest.as_slice(), ['\u{FE0F}', '\u{20E3}'] | ['\u{20E3}'])
            .then_some(trimmed);
    }
    if !is_emoji_base(first) {
        return None;
    }
    if is_regional_indicator(first) {
        // A flag is exactly two regional indicators.
        let second = chars.next()?;
        return (is_regional_indicator(second) && chars.next().is_none()).then_some(trimmed);
    }

    let mut after_joiner = false;
    for ch in chars {
        if after_joiner {
            if !is_emoji_base(ch) || is_regional_indicator(ch) {
                return None;
            }
            after_joiner = false;
        } else if ch == '\u{200D}' {
            after_joiner = true;
        } else if !is_emoji_modifier(ch) {
            return None;
        }
    }
    (!after_joiner).then_some(trimmed)
}

impl ChatActionBar {
    // -----------------------------------------------------------------------
    // Sticker suggestions
    // -----------------------------------------------------------------------

    /// Called on every text change: when the entry holds a single emoji,
    /// asks for matching stickers after a short rest; hides the strip
    /// otherwise.
    pub(super) fn schedule_sticker_suggestions(&self) {
        let imp = self.imp();
        if let Some(source) = imp.sticker_suggestions_debounce.take() {
            source.remove();
        }
        let generation = imp.sticker_suggestions_generation.get().wrapping_add(1);
        imp.sticker_suggestions_generation.set(generation);

        let emoji = self.suggestion_emoji();
        let Some(emoji) = emoji else {
            self.hide_sticker_suggestions();
            return;
        };

        let source = glib::timeout_add_local_once(
            SUGGESTION_DEBOUNCE,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    obj.imp().sticker_suggestions_debounce.take();
                    obj.load_sticker_suggestions(emoji, generation);
                }
            ),
        );
        imp.sticker_suggestions_debounce.replace(Some(source));
    }

    /// The emoji to suggest stickers for: plain composing (not an edit), in a
    /// chat that accepts stickers, with exactly one unformatted emoji typed.
    fn suggestion_emoji(&self) -> Option<String> {
        let imp = self.imp();
        if matches!(imp.state.get(), ChatActionBarState::Editing(_)) {
            return None;
        }
        let chat = self.chat()?;
        if !super::sending::effective_permissions(&chat).can_send_other_messages {
            return None;
        }
        let formatted = imp.message_entry.formatted_text()?.0;
        if !formatted.entities.is_empty() {
            return None;
        }
        single_emoji(&formatted.text).map(str::to_owned)
    }

    pub(super) fn hide_sticker_suggestions(&self) {
        self.imp()
            .sticker_suggestions_revealer
            .set_reveal_child(false);
    }

    fn load_sticker_suggestions(&self, emoji: String, generation: u64) {
        let Some(chat) = self.chat() else {
            return;
        };
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::get_stickers(
                    tdlib::enums::StickerType::Regular,
                    emoji,
                    SUGGESTION_LIMIT,
                    chat_id,
                    client_id,
                )
                .await;
                if obj.imp().sticker_suggestions_generation.get() != generation {
                    return;
                }
                match result {
                    Ok(tdlib::enums::Stickers::Stickers(data)) if !data.stickers.is_empty() => {
                        obj.show_sticker_suggestions(&session, &data.stickers);
                    }
                    Ok(_) => obj.hide_sticker_suggestions(),
                    Err(e) => {
                        log::debug!("getStickers failed: {e:?}");
                        obj.hide_sticker_suggestions();
                    }
                }
            }
        ));
    }

    fn show_sticker_suggestions(
        &self,
        session: &model::ClientStateSession,
        stickers: &[tdlib::types::Sticker],
    ) {
        let imp = self.imp();
        // One row as wide as its stickers, scrolled horizontally; the row
        // decodes and animates only while mapped.
        let row = ui::StickerPickerRow::new_sized(
            stickers,
            session,
            Rc::new(Cell::new(false)),
            SUGGESTION_CELL,
            SUGGESTION_STICKER,
            stickers.len() as i32,
            true,
            true,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |sticker| obj.send_suggested_sticker(sticker)
            ),
        );
        // The strip scrolls; a row narrower than its cells would draw them
        // over one another.
        row.set_fixed_cells(true);
        row.set_halign(gtk::Align::Start);
        row.set_widget_name("sticker-suggestions-row");
        // Held, a sticker is shown large before it is sent (the official
        // clients' preview); the press then sends nothing.
        let long_press = gtk::GestureLongPress::new();
        let previewed = stickers.to_vec();
        long_press.connect_pressed(clone!(
            #[weak]
            row,
            #[weak]
            session,
            move |gesture, x, _| {
                let index = (x / f64::from(SUGGESTION_CELL)).floor().max(0.0) as usize;
                let Some(sticker) = previewed.get(index).cloned() else {
                    return;
                };
                gesture.set_state(gtk::EventSequenceState::Claimed);
                for controller in row.observe_controllers().iter::<glib::Object>().flatten() {
                    if let Ok(click) = controller.downcast::<gtk::GestureClick>() {
                        click.set_state(gtk::EventSequenceState::Denied);
                    }
                }
                let preview: ui::Sticker = glib::Object::new();
                preview.set_longer_side_size(SUGGESTION_PREVIEW);
                preview.update_sticker(sticker, true, session);
                let popover = gtk::Popover::builder()
                    .child(&preview)
                    .position(gtk::PositionType::Top)
                    .build();
                popover.add_css_class("sticker-preview-popover");
                popover.set_pointing_to(Some(&gtk::gdk::Rectangle::new(
                    index as i32 * SUGGESTION_CELL,
                    0,
                    SUGGESTION_CELL,
                    SUGGESTION_CELL,
                )));
                popover.set_parent(&row);
                popover.connect_closed(|popover| {
                    let popover = popover.clone();
                    glib::idle_add_local_once(move || popover.unparent());
                });
                popover.popup();
            }
        ));
        row.add_controller(long_press);
        imp.sticker_suggestions_scroller.set_child(Some(&row));
        imp.sticker_suggestions_scroller
            .hadjustment()
            .set_value(0.0);
        imp.sticker_suggestions_revealer.set_reveal_child(true);
    }

    /// Sends the picked sticker in place of the typed emoji.
    fn send_suggested_sticker(&self, sticker: tdlib::types::Sticker) {
        let content = tdlib::enums::InputMessageContent::InputMessageSticker(
            tdlib::types::InputMessageSticker {
                sticker: tdlib::types::InputSticker {
                    sticker: tdlib::enums::InputFile::Id(tdlib::types::InputFileId {
                        id: sticker.sticker.id,
                    }),
                    thumbnail: None,
                    width: sticker.width,
                    height: sticker.height,
                },
                emoji: sticker.emoji,
            },
        );
        self.hide_sticker_suggestions();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if obj.send_content(content, None).await.is_some() {
                    obj.reset();
                }
            }
        ));
    }

    // -----------------------------------------------------------------------
    // Send as
    // -----------------------------------------------------------------------

    /// Shows the "send as" avatar button when the chat lets the user choose
    /// an identity and more than one is available.
    pub(super) fn update_send_as(&self) {
        let imp = self.imp();
        let generation = imp.send_as_generation.get().wrapping_add(1);
        imp.send_as_generation.set(generation);

        let Some(chat) = self.chat() else {
            imp.send_as_button.set_visible(false);
            return;
        };
        // `chat.message_sender_id` is null when the sender cannot be changed.
        let Some(current) = chat.message_sender_id().map(|sender| sender.0) else {
            imp.send_as_button.set_visible(false);
            return;
        };
        imp.send_as_avatar
            .set_item(sender_object(&chat.session_(), &current));

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let senders = chat.available_message_senders().await;
                let imp = obj.imp();
                if imp.send_as_generation.get() != generation {
                    return;
                }
                match senders {
                    Ok(senders) => {
                        imp.send_as_button.set_visible(senders.len() > 1);
                        imp.send_as_senders.replace(senders);
                    }
                    Err(e) => {
                        log::debug!("getChatAvailableMessageSenders failed: {e:?}");
                        imp.send_as_button.set_visible(false);
                    }
                }
            }
        ));
    }

    /// Opens the list of identities to write as.
    pub(super) fn show_send_as_menu(&self) {
        let imp = self.imp();
        let Some(chat) = self.chat() else {
            return;
        };
        let session = chat.session_();
        let current = chat.message_sender_id().map(|sender| sender.0);
        let has_premium = session.me_().is_premium();

        let popover = imp.send_as_popover.get_or_init(|| {
            let popover = gtk::Popover::builder().has_arrow(false).build();
            popover.set_parent(&*imp.send_as_button);
            popover.set_position(gtk::PositionType::Top);
            popover
        });

        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        list.append(
            &gtk::Label::builder()
                .label(gettext("Send Message As…"))
                .css_classes(["caption-heading", "dim-label"])
                .xalign(0.0)
                .margin_start(8)
                .margin_end(8)
                .margin_bottom(4)
                .build(),
        );
        for entry in imp.send_as_senders.borrow().iter() {
            let sender = entry.sender.clone();
            let avatar = ui::Avatar::new();
            avatar.set_size(32);
            avatar.set_item(sender_object(&session, &sender));
            let content = gtk::Box::builder()
                .orientation(gtk::Orientation::Horizontal)
                .spacing(10)
                .build();
            content.append(&avatar);
            content.append(
                &gtk::Label::builder()
                    .label(sender_name(&session, &sender))
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .max_width_chars(28)
                    .build(),
            );
            if Some(&sender) == current.as_ref() {
                content.append(&gtk::Image::from_icon_name("object-select-symbolic"));
            } else if entry.needs_premium && !has_premium {
                content.append(&gtk::Image::from_icon_name("system-lock-screen-symbolic"));
            }
            let row = gtk::Button::builder()
                .child(&content)
                .css_classes(["flat", "menu-cmd-row"])
                .build();
            if entry.needs_premium && !has_premium {
                row.set_sensitive(false);
                row.set_tooltip_text(Some(&gettext("Requires Telegram Premium")));
            }
            row.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                popover,
                move |_| {
                    popover.popdown();
                    obj.set_message_sender(sender.clone());
                }
            ));
            list.append(&row);
        }
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_width(true)
            .propagate_natural_height(true)
            .max_content_height(320)
            .child(&list)
            .build();
        popover.set_child(Some(&scroller));
        popover.popup();
    }

    fn set_message_sender(&self, sender: tdlib::enums::MessageSender) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                // TDLib answers with `updateChatMessageSender`, which
                // refreshes the button.
                if let Err(e) =
                    tdlib::functions::set_chat_message_sender(chat_id, sender, client_id).await
                {
                    log::warn!("setChatMessageSender failed: {e:?}");
                    utils::show_toast(&obj, e.message);
                }
            }
        ));
    }
}

/// The model object behind a sender, for the avatar.
fn sender_object(
    session: &model::ClientStateSession,
    sender: &tdlib::enums::MessageSender,
) -> Option<glib::Object> {
    match sender {
        tdlib::enums::MessageSender::User(data) => {
            Some(session.user_or_fetch(data.user_id).upcast())
        }
        tdlib::enums::MessageSender::Chat(data) => {
            session.try_chat(data.chat_id).map(|chat| chat.upcast())
        }
    }
}

fn sender_name(session: &model::ClientStateSession, sender: &tdlib::enums::MessageSender) -> String {
    match sender {
        tdlib::enums::MessageSender::User(data) => {
            strings::user_display_name(&session.user_or_fetch(data.user_id), true)
        }
        tdlib::enums::MessageSender::Chat(data) => session
            .try_chat(data.chat_id)
            .map(|chat| chat.title())
            .unwrap_or_else(|| gettext("Unknown chat")),
    }
}

#[cfg(test)]
mod tests {
    use super::single_emoji;

    #[test]
    fn one_emoji_with_modifiers_is_recognised() {
        assert_eq!(single_emoji("👍"), Some("👍"));
        assert_eq!(single_emoji("  👍🏽 \n"), Some("👍🏽"));
        assert_eq!(single_emoji("❤️"), Some("❤️"));
        assert_eq!(single_emoji("👨\u{200D}👩\u{200D}👧"), Some("👨\u{200D}👩\u{200D}👧"));
        assert_eq!(single_emoji("🇷🇺"), Some("🇷🇺"));
        assert_eq!(single_emoji("1\u{FE0F}\u{20E3}"), Some("1\u{FE0F}\u{20E3}"));
    }

    #[test]
    fn text_and_several_emoji_are_not() {
        assert_eq!(single_emoji(""), None);
        assert_eq!(single_emoji("   "), None);
        assert_eq!(single_emoji("a"), None);
        assert_eq!(single_emoji("1"), None);
        assert_eq!(single_emoji("👍👍"), None);
        assert_eq!(single_emoji("👍 ok"), None);
        assert_eq!(single_emoji("ok 👍"), None);
        assert_eq!(single_emoji("🇷"), None);
        assert_eq!(single_emoji("🇷🇺🇷🇺"), None);
        assert_eq!(single_emoji("👨\u{200D}"), None);
    }
}
