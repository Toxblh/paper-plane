//! Reporting a chat to the Telegram moderators.
//!
//! `reportChat` is a dialogue with the server: the first request has no
//! option, and each answer either finishes the report or asks for one more
//! step – a choice from a list of options (which may open a further list),
//! or a free-text comment.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use crate::model;

/// Longest comment `reportChat` accepts.
const TEXT_MAX_LENGTH: i32 = 1024;

/// Starts the report flow for `chat`.
pub(crate) fn report_chat(nav: &Nav, chat: &model::Chat) {
    send(nav, chat.id(), String::new(), String::new(), 0);
}

/// Sends one step of the report and shows whatever the server asks next.
/// `depth` counts the pages this flow has pushed, to leave them at the end.
fn send(nav: &Nav, chat_id: i64, option_id: String, text: String, depth: u32) {
    let client_id = nav.client_id();
    let nav_ = nav.clone();
    nav.run(async move {
        let nav = nav_;
        use tdlib::enums::ReportChatResult::*;
        match tdlib::functions::report_chat(chat_id, option_id, vec![], text, client_id).await? {
            Ok => {
                for _ in 0..depth {
                    nav.pop();
                }
                nav.toast(&gettext("Report sent. Thank you!"));
            }
            OptionRequired(data) => {
                nav.push(&options_page(&nav, chat_id, data, depth));
            }
            TextRequired(data) => {
                nav.push(&text_page(&nav, chat_id, data, depth));
            }
            MessagesRequired => {
                for _ in 0..depth {
                    nav.pop();
                }
                nav.toast(&gettext(
                    "This kind of report needs specific messages: select them in the chat and report from there.",
                ));
            }
        }
        std::result::Result::Ok(())
    });
}

/// One level of the option tree.
fn options_page(
    nav: &Nav,
    chat_id: i64,
    data: tdlib::types::ReportChatResultOptionRequired,
    depth: u32,
) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Report"));
    let group = super::group(&prefs, &data.title);
    for option in data.options {
        let row = super::link_row(&option.text, "", None);
        row.connect_activated(clone!(
            #[strong]
            nav,
            move |_| send(&nav, chat_id, option.id.clone(), String::new(), depth + 1)
        ));
        group.add(&row);
    }
    page
}

/// The optional or required comment that completes a report.
fn text_page(
    nav: &Nav,
    chat_id: i64,
    data: tdlib::types::ReportChatResultTextRequired,
    depth: u32,
) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Report"));
    let group = super::group(&prefs, "");
    let entry = adw::EntryRow::builder()
        .title(if data.is_optional {
            gettext("Additional Details (Optional)")
        } else {
            gettext("Additional Details")
        })
        .max_length(TEXT_MAX_LENGTH)
        .build();
    group.add(&entry);

    let submit = super::header_action_button(&gettext("Send"));
    header.pack_end(&submit);
    let (option_id, is_optional) = (data.option_id, data.is_optional);
    submit.connect_clicked(clone!(
        #[strong]
        nav,
        #[weak]
        entry,
        move |_| {
            let text: String = entry.text().trim().to_owned();
            if text.is_empty() && !is_optional {
                nav.toast(&gettext("Describe the problem."));
                return;
            }
            send(&nav, chat_id, option_id.clone(), text, depth + 1);
        }
    ));

    page
}
