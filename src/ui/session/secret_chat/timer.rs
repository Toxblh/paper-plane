//! The self-destruct timer of a secret chat: the options the official
//! clients offer, their labels, and the dialog that sets the timer.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::ui;
use crate::utils;

/// The timer values offered for secret chats, in seconds, in the order of
/// the reference picker (`AlertsCreator.createTTLAlert` on Android): off,
/// 1–15 seconds, 30 seconds, 1 minute, 1 hour, 1 day, 1 week.
pub(crate) const TIMER_OPTIONS: [i32; 21] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 30, 60, 3600, 86400, 604800,
];

/// The option to preselect for a current timer value: the exact option, or
/// the nearest one below for a value another client set outside the list.
pub(crate) fn option_index(seconds: i32) -> usize {
    TIMER_OPTIONS
        .iter()
        .rposition(|option| *option <= seconds)
        .unwrap_or(0)
}

/// The largest whole unit of a duration: `(count, unit)` with the unit as
/// seconds per unit.
fn split_duration(seconds: i32) -> (i32, i32) {
    for unit in [604800, 86400, 3600, 60] {
        if seconds >= unit && seconds % unit == 0 {
            return (seconds / unit, unit);
        }
    }
    (seconds, 1)
}

/// "Off", "5 seconds", "1 minute", "1 week".
pub(crate) fn timer_label(seconds: i32) -> String {
    if seconds <= 0 {
        return gettext("Off");
    }
    let (count, unit) = split_duration(seconds);
    let num = count.to_string();
    let args: &[(&str, &str)] = &[("num", &num)];
    let n = count as u32;
    match unit {
        604800 => ngettext_f("{num} week", "{num} weeks", n, args),
        86400 => ngettext_f("{num} day", "{num} days", n, args),
        3600 => ngettext_f("{num} hour", "{num} hours", n, args),
        60 => ngettext_f("{num} minute", "{num} minutes", n, args),
        _ => ngettext_f("{num} second", "{num} seconds", n, args),
    }
}

/// The timer for a badge: "5s", "1m", "2h", "1d", "1w". Durations that are
/// not a whole number of a unit round up to the next whole smaller unit, so
/// a running countdown never shows less time than is left.
pub(crate) fn short_timer_label(seconds: i32) -> String {
    let seconds = seconds.max(0);
    let (count, suffix) = if seconds < 60 {
        (seconds, "s")
    } else if seconds < 3600 {
        ((seconds + 59) / 60, "m")
    } else if seconds < 86400 {
        ((seconds + 3599) / 3600, "h")
    } else if seconds < 604800 {
        ((seconds + 86399) / 86400, "d")
    } else {
        ((seconds + 604799) / 604800, "w")
    };
    format!("{count}{suffix}")
}

/// The current self-destruct (auto-delete) timer of a chat, in seconds; 0
/// when it is off. Read from TDLib's local chat object.
pub(crate) async fn current_timer(chat: &model::Chat) -> i32 {
    let Some(session) = chat.session() else {
        return 0;
    };
    match tdlib::functions::get_chat(chat.id(), session.client_().id()).await {
        Ok(tdlib::enums::Chat::Chat(td_chat)) => td_chat.message_auto_delete_time,
        Err(e) => {
            log::warn!("Failed to read the self-destruct timer: {e:?}");
            0
        }
    }
}

/// Asks for a new self-destruct timer, with the current value preselected,
/// and applies it with `setChatMessageAutoDeleteTime`.
pub(crate) fn present_timer_dialog(session: &ui::Session, chat: &model::Chat) {
    let session = session.clone();
    let chat = chat.clone();
    utils::spawn(async move {
        let Some(model) = session.model() else {
            return;
        };
        let current = current_timer(&chat).await;

        let labels: Vec<String> = TIMER_OPTIONS.iter().map(|s| timer_label(*s)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let drop_down = gtk::DropDown::from_strings(&labels);
        drop_down.set_selected(option_index(current) as u32);
        drop_down.set_halign(gtk::Align::Center);

        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Self-Destruct Timer"))
            .body(gettext_f(
                "New messages in this chat disappear this long after they were read. Current value: {value}.",
                &[("value", &timer_label(current))],
            ))
            .extra_child(&drop_down)
            .build();
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("set", &gettext("_Set"))]);
        dialog.set_response_appearance("set", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("set"));
        dialog.set_close_response("cancel");

        if dialog.choose_future(Some(&session)).await != "set" {
            return;
        }
        let seconds = TIMER_OPTIONS
            .get(drop_down.selected() as usize)
            .copied()
            .unwrap_or(0);
        if seconds == current {
            return;
        }
        if let Err(e) = tdlib::functions::set_chat_message_auto_delete_time(
            chat.id(),
            seconds,
            model.client_().id(),
        )
        .await
        {
            log::warn!("Failed to set the self-destruct timer: {e:?}");
            utils::show_toast(&session, e.message);
        }
    });
}

/// A button for a secret chat's header: its label is the current timer
/// value and a click opens the timer dialog. The value is re-read every time
/// the button is mapped.
pub(crate) fn timer_button(chat: &model::Chat) -> gtk::Button {
    let label = gtk::Label::new(Some(&timer_label(0)));
    let content = gtk::Box::builder().spacing(6).build();
    content.append(&gtk::Image::from_icon_name("alarm-symbolic"));
    content.append(&label);
    let button = gtk::Button::builder()
        .child(&content)
        .tooltip_text(gettext("Self-Destruct Timer"))
        .action_name("session.set-self-destruct-timer")
        .action_target(&chat.id().to_variant())
        .build();
    button.add_css_class("flat");

    let chat = chat.downgrade();
    button.connect_map(glib::clone!(
        #[weak]
        label,
        move |_| {
            let Some(chat) = chat.upgrade() else {
                return;
            };
            utils::spawn(async move {
                label.set_label(&timer_label(current_timer(&chat).await));
            });
        }
    ));
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_match_the_reference_picker() {
        assert_eq!(TIMER_OPTIONS.len(), 21);
        assert_eq!(TIMER_OPTIONS[0], 0);
        assert_eq!(TIMER_OPTIONS[15], 15);
        assert_eq!(TIMER_OPTIONS[16], 30);
        assert_eq!(TIMER_OPTIONS[17], 60);
        assert_eq!(TIMER_OPTIONS[18], 60 * 60);
        assert_eq!(TIMER_OPTIONS[19], 60 * 60 * 24);
        assert_eq!(TIMER_OPTIONS[20], 60 * 60 * 24 * 7);
        assert!(TIMER_OPTIONS.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn preselects_the_current_value() {
        assert_eq!(option_index(0), 0);
        assert_eq!(option_index(7), 7);
        assert_eq!(option_index(30), 16);
        assert_eq!(option_index(604800), 20);
        // Values outside the list fall to the nearest option below.
        assert_eq!(option_index(20), 15);
        assert_eq!(option_index(7200), 18);
        assert_eq!(option_index(-5), 0);
        assert_eq!(option_index(i32::MAX), 20);
    }

    #[test]
    fn splits_into_the_largest_whole_unit() {
        assert_eq!(split_duration(5), (5, 1));
        assert_eq!(split_duration(60), (1, 60));
        assert_eq!(split_duration(90), (90, 1));
        assert_eq!(split_duration(3600), (1, 3600));
        assert_eq!(split_duration(86400), (1, 86400));
        assert_eq!(split_duration(604800), (1, 604800));
        assert_eq!(split_duration(1209600), (2, 604800));
    }

    #[test]
    fn short_labels() {
        assert_eq!(short_timer_label(0), "0s");
        assert_eq!(short_timer_label(5), "5s");
        assert_eq!(short_timer_label(59), "59s");
        assert_eq!(short_timer_label(60), "1m");
        assert_eq!(short_timer_label(61), "2m");
        assert_eq!(short_timer_label(3600), "1h");
        assert_eq!(short_timer_label(86400), "1d");
        assert_eq!(short_timer_label(604800), "1w");
        assert_eq!(short_timer_label(-3), "0s");
    }
}
