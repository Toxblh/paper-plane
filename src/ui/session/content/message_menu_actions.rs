//! Handlers behind the message menu entries that are not `message-row.*`
//! actions: translating, reporting, saving a GIF, and the seen-by summary.
//! File-level entries ("Save as…", "Copy image", "Show in folder") live in
//! [`super::media::actions`].

use adw::prelude::*;
use gettextrs::gettext;
use gettextrs::ngettext;
use gtk::glib;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Languages accepted by `translateText.to_language_code` (TDLib 1.8.66),
/// without the regional variants handled separately in [`ui_language_code`].
const TRANSLATION_LANGUAGES: &[&str] = &[
    "af", "sq", "am", "ar", "hy", "az", "eu", "be", "bn", "bs", "bg", "ca", "ceb", "zh", "co",
    "hr", "cs", "da", "nl", "en", "eo", "et", "fi", "fr", "fy", "gl", "ka", "de", "el", "gu", "ht",
    "ha", "haw", "he", "hi", "hmn", "hu", "is", "ig", "id", "ga", "it", "ja", "jv", "kn", "kk",
    "km", "rw", "ko", "ku", "ky", "lo", "la", "lv", "lt", "lb", "mk", "mg", "ms", "ml", "mt", "mi",
    "mr", "mn", "my", "ne", "no", "ny", "or", "ps", "fa", "pl", "pt", "pa", "ro", "ru", "sm", "gd",
    "sr", "st", "sn", "sd", "si", "sk", "sl", "so", "es", "su", "sw", "sv", "tl", "tg", "ta", "tt",
    "te", "th", "tr", "tk", "uk", "ur", "ug", "uz", "vi", "cy", "xh", "yi", "yo", "zu",
];

/// Maps the UI locale list (most preferred first, as `g_get_language_names`
/// returns it: `ru_RU.UTF-8`, `ru_RU`, `ru`, `C`) to the language code to
/// translate into. Falls back to English for `C`/`POSIX` and unsupported
/// languages.
pub(crate) fn ui_language_code<S: AsRef<str>>(names: &[S]) -> String {
    for name in names {
        // Strip the codeset and modifier: "pt_BR.UTF-8@latin" -> "pt_BR".
        let locale = name.as_ref().split(['.', '@']).next().unwrap_or_default();
        let mut parts = locale.split(['_', '-']);
        let language = parts.next().unwrap_or_default().to_lowercase();
        let region = parts.next().unwrap_or_default().to_uppercase();

        match (language.as_str(), region.as_str()) {
            ("zh", "TW" | "HK" | "MO") => return "zh-TW".to_owned(),
            ("zh", _) => return "zh-CN".to_owned(),
            ("pt", "BR") => return "pt-BR".to_owned(),
            // Norwegian Bokmål / Nynorsk are served as "no".
            ("nb" | "nn", _) => return "no".to_owned(),
            _ => {}
        }
        if TRANSLATION_LANGUAGES.contains(&language.as_str()) {
            return language;
        }
    }
    "en".to_owned()
}

/// Whether the message has text or a caption `translateMessageText` can work on.
pub(crate) fn has_translatable_text(content: &tdlib::enums::MessageContent) -> bool {
    match content {
        tdlib::enums::MessageContent::MessageText(data) => !data.text.text.trim().is_empty(),
        other => super::captioned_media_caption(other)
            .is_some_and(|caption| !caption.text.trim().is_empty()),
    }
}

/// Whether "Translate" is worth a row: the mobile clients leave it out for
/// text in the interface language. No language detector is at hand here,
/// so the writing system stands in for the language.
pub(crate) fn worth_translating(content: &tdlib::enums::MessageContent) -> bool {
    let text = match content {
        tdlib::enums::MessageContent::MessageText(data) => data.text.text.clone(),
        other => super::captioned_media_caption(other)
            .map(|caption| caption.text.clone())
            .unwrap_or_default(),
    };
    let language = glib::language_names()
        .first()
        .map(|name| name.to_string())
        .unwrap_or_default();
    differs_from_interface_script(&text, &language)
}

/// Whether most letters of `text` are outside the writing system of the
/// interface `language` (a locale name such as `ru_RU.UTF-8`).
pub(crate) fn differs_from_interface_script(text: &str, language: &str) -> bool {
    fn is_cyrillic(c: char) -> bool {
        ('\u{0400}'..='\u{052F}').contains(&c)
    }
    fn is_latin(c: char) -> bool {
        c.is_ascii_alphabetic() || ('\u{00C0}'..='\u{024F}').contains(&c)
    }
    let code = language
        .split(['_', '.', '@', '-'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let own: fn(char) -> bool = match code.as_str() {
        "ru" | "uk" | "be" | "bg" | "sr" | "mk" | "kk" | "ky" | "tg" | "mn" => is_cyrillic,
        // Scripts not told apart here: keep the row.
        "ar" | "fa" | "he" | "zh" | "ja" | "ko" | "hi" | "th" | "el" | "ka" | "hy" => {
            return true;
        }
        _ => is_latin,
    };
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let own_letters = text.chars().filter(|c| own(*c)).count();
    letters > 0 && own_letters * 2 < letters
}

/// The saved-animation input of a GIF message, for "Save to GIFs".
pub(crate) fn message_animation_file_id(content: &tdlib::enums::MessageContent) -> Option<i32> {
    match content {
        tdlib::enums::MessageContent::MessageAnimation(data) => Some(data.animation.animation.id),
        _ => None,
    }
}

/// The menu label summarising `getMessageViewers`: "3 seen", or "Nobody viewed".
pub(crate) fn viewers_label(count: usize) -> String {
    if count == 0 {
        gettext("Nobody Viewed")
    } else {
        ngettext("{} Seen", "{} Seen", count as u32).replace("{}", &count.to_string())
    }
}

/// The menu label for a private chat's `getMessageReadDate` result, or `None`
/// when there is nothing to show (unread, or hidden by privacy settings).
pub(crate) fn read_date_label(read_date: &tdlib::enums::MessageReadDate) -> Option<String> {
    use tdlib::enums::MessageReadDate::*;
    match read_date {
        Read(data) => {
            Some(gettext("Read {}").replace("{}", &strings::format_date_time(data.read_date)))
        }
        Unread | TooOld | UserPrivacyRestricted | MyPrivacyRestricted => None,
    }
}

/// "Save to GIFs": adds the message's animation to the saved GIFs.
pub(crate) fn save_to_gifs(anchor: &gtk::Widget, message: &model::Message) {
    let Some(file_id) = message_animation_file_id(&message.content().0) else {
        return;
    };
    let client_id = message.chat_().session_().client_().id();
    let anchor = anchor.clone();
    utils::spawn(async move {
        let input = tdlib::enums::InputFile::Id(tdlib::types::InputFileId { id: file_id });
        match tdlib::functions::add_saved_animation(input, client_id).await {
            Ok(()) => utils::show_toast(&anchor, gettext("GIF saved")),
            Err(e) => {
                log::warn!("Failed to save a GIF: {}", e.message);
                utils::show_toast(&anchor, gettext("Could not save the GIF"));
            }
        }
    });
}

/// Whether the message is a poll that is still open.
pub(crate) fn is_open_poll(content: &tdlib::enums::MessageContent) -> bool {
    matches!(content, tdlib::enums::MessageContent::MessagePoll(data) if !data.poll.is_closed)
}

/// "Stop Poll": closes the poll for good (`stopPoll`), after a confirmation.
pub(crate) fn stop_poll(anchor: &gtk::Widget, message: &model::Message) {
    let chat = message.chat_();
    let client_id = chat.session_().client_().id();
    let (chat_id, message_id) = (chat.id(), message.id());
    let anchor = anchor.clone();
    utils::spawn(async move {
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Stop Poll?"))
            .body(gettext(
                "If you stop this poll now, nobody will be able to vote in it anymore. \
                 This action cannot be undone.",
            ))
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("stop", &gettext("_Stop"))]);
        dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(&anchor)).await != "stop" {
            return;
        }
        if let Err(e) = tdlib::functions::stop_poll(chat_id, message_id, client_id).await {
            log::warn!("stopPoll failed: {e:?}");
            utils::show_toast(&anchor, e.message);
        }
    });
}

/// The sticker file of a sticker message, for the favourites entries.
pub(crate) fn message_sticker_file_id(content: &tdlib::enums::MessageContent) -> Option<i32> {
    match content {
        tdlib::enums::MessageContent::MessageSticker(data) => Some(data.sticker.sticker.id),
        _ => None,
    }
}

/// Whether sticker file `file_id` is among the favourite stickers.
pub(crate) async fn is_favorite_sticker(file_id: i32, client_id: i32) -> bool {
    match tdlib::functions::get_favorite_stickers(client_id).await {
        Ok(tdlib::enums::Stickers::Stickers(data)) => data
            .stickers
            .iter()
            .any(|sticker| sticker.sticker.id == file_id),
        Err(e) => {
            log::debug!("getFavoriteStickers failed: {e:?}");
            false
        }
    }
}

/// Adds the sticker file to the favourites or removes it from them
/// (`addFavoriteSticker` / `removeFavoriteSticker`).
pub(crate) fn set_sticker_favorite(
    anchor: &gtk::Widget,
    file_id: i32,
    client_id: i32,
    favorite: bool,
) {
    let anchor = anchor.clone();
    utils::spawn(async move {
        let input = tdlib::enums::InputFile::Id(tdlib::types::InputFileId { id: file_id });
        let result = if favorite {
            tdlib::functions::add_favorite_sticker(input, client_id).await
        } else {
            tdlib::functions::remove_favorite_sticker(input, client_id).await
        };
        match result {
            Ok(()) if favorite => utils::show_toast(&anchor, gettext("Sticker added to Favorites")),
            Ok(()) => utils::show_toast(&anchor, gettext("Sticker removed from Favorites")),
            Err(e) => {
                log::warn!("Failed to change a favorite sticker: {e:?}");
                utils::show_toast(&anchor, e.message);
            }
        }
    });
}

/// "Translate": translates the message text into the UI language and shows
/// the result in a popover on the message.
pub(crate) fn translate(anchor: &gtk::Widget, message: &model::Message) {
    let label = gtk::Label::builder()
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .max_width_chars(48)
        .xalign(0.0)
        .selectable(true)
        .visible(false)
        .build();
    let spinner = adw::Spinner::builder()
        .width_request(24)
        .height_request(24)
        .build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.set_margin_start(6);
    content.set_margin_end(6);
    content.append(&spinner);
    content.append(&label);

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .max_content_height(360)
        .child(&content)
        .build();
    let popover = gtk::Popover::builder().child(&scrolled).build();
    popover.add_css_class("translation-popover");
    popover.set_parent(anchor);
    // The popover is created per use; drop it from the row once dismissed.
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        glib::idle_add_local_once(move || popover.unparent());
    });
    popover.popup();

    let language = ui_language_code(&glib::language_names());
    let chat = message.chat_();
    let client_id = chat.session_().client_().id();
    let (chat_id, message_id) = (chat.id(), message.id());
    utils::spawn(async move {
        let result = tdlib::functions::translate_message_text(
            chat_id,
            message_id,
            language,
            String::new(),
            client_id,
        )
        .await;
        spinner.set_visible(false);
        label.set_visible(true);
        match result {
            Ok(tdlib::enums::FormattedText::FormattedText(text)) => {
                // Premium accounts get the formatting back as entities.
                label.set_markup(&utils::parse_formatted_text(text));
            }
            Err(e) => {
                log::warn!("Failed to translate a message: {}", e.message);
                label.set_label(&gettext("Could not translate this message"));
                label.add_css_class("dim-label");
            }
        }
    });
}

/// "Report": drives the option-based `reportChat` flow for one message. The
/// server answers each step with the next thing it needs — a choice among
/// options, a free-text comment — until it accepts the report.
pub(crate) fn report(anchor: &gtk::Widget, message: &model::Message) {
    let chat = message.chat_();
    let client_id = chat.session_().client_().id();
    let (chat_id, message_id) = (chat.id(), message.id());
    let anchor = anchor.clone();

    utils::spawn(async move {
        let mut option_id = String::new();
        let mut text = String::new();
        // The option tree is a few levels deep; the cap only guards against a
        // server that keeps asking.
        for _ in 0..16 {
            let result = tdlib::functions::report_chat(
                chat_id,
                option_id.clone(),
                vec![message_id],
                text.clone(),
                client_id,
            )
            .await;
            match result {
                Ok(tdlib::enums::ReportChatResult::Ok) => {
                    utils::show_toast(&anchor, gettext("Report sent"));
                    return;
                }
                Ok(tdlib::enums::ReportChatResult::OptionRequired(data)) => {
                    match choose_report_option(&anchor, &data.title, &data.options).await {
                        Some(chosen) => option_id = chosen,
                        None => return,
                    }
                }
                Ok(tdlib::enums::ReportChatResult::TextRequired(data)) => {
                    option_id = data.option_id;
                    match ask_report_text(&anchor, data.is_optional).await {
                        Some(comment) => text = comment,
                        None => return,
                    }
                }
                // The message is already part of the request; nothing more to pick.
                Ok(tdlib::enums::ReportChatResult::MessagesRequired) => {
                    utils::show_toast(&anchor, gettext("Could not send the report"));
                    return;
                }
                Err(e) => {
                    log::warn!("Failed to report a message: {}", e.message);
                    utils::show_toast(&anchor, gettext("Could not send the report"));
                    return;
                }
            }
        }
    });
}

/// Shows one level of the report option tree; `None` when cancelled.
pub(crate) async fn choose_report_option(
    anchor: &gtk::Widget,
    title: &str,
    options: &[tdlib::types::ReportOption],
) -> Option<String> {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    for option in options {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&option.text))
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        list.append(&row);
    }

    let dialog = adw::AlertDialog::builder()
        .heading(if title.is_empty() {
            gettext("Report")
        } else {
            title.to_owned()
        })
        .extra_child(&list)
        .build();
    dialog.add_responses(&[("cancel", &gettext("_Cancel"))]);
    dialog.set_close_response("cancel");

    let (sender, receiver) = async_channel::bounded::<Option<usize>>(1);
    list.connect_row_activated({
        let sender = sender.clone();
        let dialog = dialog.downgrade();
        move |_, row| {
            let _ = sender.try_send(Some(row.index() as usize));
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
        }
    });
    dialog.connect_response(None, move |_, _| {
        // A row activation got there first when the buffer is already full.
        let _ = sender.try_send(None);
    });
    dialog.present(Some(anchor));

    let index = receiver.recv().await.ok().flatten()?;
    options.get(index).map(|option| option.id.clone())
}

/// Asks for the free-text comment of a report; `None` when cancelled.
async fn ask_report_text(anchor: &gtk::Widget, is_optional: bool) -> Option<String> {
    let entry = gtk::Entry::builder()
        .placeholder_text(if is_optional {
            gettext("Additional details (optional)")
        } else {
            gettext("Additional details")
        })
        .max_length(1024)
        .activates_default(true)
        .build();
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Report"))
        .body(gettext("Please add details that help the moderators."))
        .extra_child(&entry)
        .build();
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("send", &gettext("_Send Report")),
    ]);
    dialog.set_response_appearance("send", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("send"));
    dialog.set_close_response("cancel");
    if !is_optional {
        dialog.set_response_enabled("send", false);
        entry.connect_changed({
            let dialog = dialog.downgrade();
            move |entry| {
                if let Some(dialog) = dialog.upgrade() {
                    dialog.set_response_enabled("send", !entry.text().trim().is_empty());
                }
            }
        });
    }

    if dialog.choose_future(Some(anchor)).await != "send" {
        return None;
    }
    Some(entry.text().trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_is_for_text_in_another_script() {
        assert!(!differs_from_interface_script("Привет, как дела?", "ru_RU.UTF-8"));
        assert!(differs_from_interface_script("See you at nine", "ru_RU.UTF-8"));
        assert!(!differs_from_interface_script("See you at nine", "en_GB.UTF-8"));
        assert!(differs_from_interface_script("Привет", "en"));
        // Mostly one's own script with a foreign word in it.
        assert!(!differs_from_interface_script("Смотри карту маршрута на example.org", "ru"));
        // Nothing to translate in digits and emoji.
        assert!(!differs_from_interface_script("12:30 🙂", "ru"));
        // Scripts that are not told apart keep the row.
        assert!(differs_from_interface_script("こんにちは", "ja_JP"));
    }

    #[test]
    fn locale_names_map_to_translation_codes() {
        assert_eq!(ui_language_code(&["ru_RU.UTF-8", "ru_RU", "ru", "C"]), "ru");
        assert_eq!(ui_language_code(&["en_GB.UTF-8"]), "en");
        assert_eq!(ui_language_code(&["pt_BR.UTF-8"]), "pt-BR");
        assert_eq!(ui_language_code(&["pt_PT"]), "pt");
        assert_eq!(ui_language_code(&["zh_TW"]), "zh-TW");
        assert_eq!(ui_language_code(&["zh_CN.UTF-8"]), "zh-CN");
        assert_eq!(ui_language_code(&["nb_NO"]), "no");
        assert_eq!(ui_language_code(&["sr_RS@latin"]), "sr");
    }

    #[test]
    fn unknown_locales_fall_back_to_english() {
        assert_eq!(ui_language_code(&["C"]), "en");
        assert_eq!(ui_language_code(&["POSIX"]), "en");
        assert_eq!(ui_language_code::<&str>(&[]), "en");
        // An unsupported first choice falls through to the next preference.
        assert_eq!(ui_language_code(&["tlh_KL", "de_DE"]), "de");
    }

    #[test]
    fn only_animations_can_be_saved_as_gifs() {
        let text = tdlib::enums::MessageContent::MessageExpiredPhoto;
        assert_eq!(message_animation_file_id(&text), None);
        assert!(!has_translatable_text(&text));
    }

    #[test]
    fn read_date_is_hidden_unless_read() {
        assert!(read_date_label(&tdlib::enums::MessageReadDate::Unread).is_none());
        assert!(read_date_label(&tdlib::enums::MessageReadDate::TooOld).is_none());
        assert!(read_date_label(&tdlib::enums::MessageReadDate::UserPrivacyRestricted).is_none());
    }
}

/// "Cancel Sending": drops a message that is still in the outbox.
pub(crate) fn cancel_sending(_anchor: &gtk::Widget, message: &model::Message) {
    let chat = message.chat_();
    let (chat_id, message_id) = (chat.id(), message.id());
    let client_id = chat.session_().client_().id();
    utils::spawn(async move {
        if let Err(e) =
            tdlib::functions::delete_messages(chat_id, vec![message_id], true, client_id).await
        {
            log::warn!("Failed to cancel sending a message: {e:?}");
        }
    });
}

/// "Reply" where the user cannot write (a channel post for a subscriber):
/// asks for the chat to answer in.
pub(crate) fn reply_in_another_chat(anchor: &gtk::Widget, message: &model::Message) {
    let Some(session) = utils::ancestor::<_, ui::Session>(anchor) else {
        return;
    };
    let parent = anchor.root().and_downcast::<gtk::Window>();
    ui::ForwardWindow::new_for_reply(
        parent.as_ref(),
        &session,
        message.chat_().id(),
        message.id(),
    )
    .present();
}

/// "View N Replies" / "View Thread": opens the thread the message starts or
/// belongs to.
pub(crate) fn view_thread(anchor: &gtk::Widget, message: &model::Message) {
    let Some(history) = utils::ancestor::<_, ui::ChatHistory>(anchor) else {
        return;
    };
    // The message that has the replies is the head of its thread.
    if message.interaction_info().reply_count() > 0 {
        history.open_thread(message);
        return;
    }
    let chat = message.chat_();
    let (chat_id, message_id) = (chat.id(), message.id());
    let client_id = chat.session_().client_().id();
    utils::spawn(async move {
        match tdlib::functions::get_message_thread(chat_id, message_id, client_id).await {
            Ok(tdlib::enums::MessageThreadInfo::MessageThreadInfo(info)) => {
                // The thread's head is the oldest of the returned messages.
                match info.messages.last() {
                    Some(head) if info.chat_id == chat_id => {
                        history.jump_to_thread(head.id, Some(message_id));
                    }
                    _ => log::warn!("The thread of message {message_id} has no head here"),
                }
            }
            Err(e) => {
                log::warn!("Failed to get a message thread: {e:?}");
                utils::show_toast(&history, e.message);
            }
        }
    });
}

/// "View in Topic": opens the forum topic of a message seen in the forum's
/// one-chat view, at that message.
pub(crate) fn view_in_topic(anchor: &gtk::Widget, message: &model::Message) {
    let Some(history) = utils::ancestor::<_, ui::ChatHistory>(anchor) else {
        return;
    };
    if let Some(forum_topic_id) = message.topic_forum_id() {
        history.open_topic(&message.chat_(), forum_topic_id, Some(message.id()));
    }
}

/// How many reactions `message` has in all (the "N Reactions" row).
pub(crate) fn reactions_total(message: &model::Message) -> u32 {
    let reactions = message.interaction_info().reactions();
    (0..reactions.n_items())
        .filter_map(|position| reactions.item(position).and_downcast::<model::MessageReaction>())
        .map(|reaction| reaction.total_count().max(0) as u32)
        .sum()
}
