//! The "rate this call" dialog (`callStateDiscarded.need_rating`).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use crate::model::calls::Call;
use crate::model::calls::CallManager;
use crate::model::calls::text;
use crate::utils;

const RESPONSE_SEND: &str = "send";

/// Asks the user to rate `call` and sends the answer.
pub(super) fn present(parent: &impl IsA<gtk::Widget>, manager: &CallManager, call: &Call) {
    let dialog = adw::AlertDialog::builder()
        .heading(gettext("Rate This Call"))
        .body(gettext("Please rate the quality of your Telegram call"))
        .build();
    dialog.add_responses(&[("cancel", &gettext("Not Now")), (RESPONSE_SEND, &gettext("Send"))]);
    dialog.set_response_appearance(RESPONSE_SEND, adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled(RESPONSE_SEND, false);
    dialog.set_close_response("cancel");

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    let rating = Rc::new(Cell::new(0));

    // What went wrong; only asked below five stars.
    let problems_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    problems_box.set_visible(false);
    let problem_checks: Vec<_> = text::call_problems(call.is_video())
        .into_iter()
        .map(|(problem, msgid)| {
            let check = gtk::CheckButton::with_label(&gettext(msgid));
            problems_box.append(&check);
            (problem, check)
        })
        .collect();
    let comment = gtk::Entry::builder()
        .placeholder_text(gettext("Comment (optional)"))
        .build();
    problems_box.append(&comment);

    let stars = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    stars.set_halign(gtk::Align::Center);
    let star_buttons: Rc<Vec<gtk::Button>> = Rc::new(
        (1..=5)
            .map(|_| {
                gtk::Button::builder()
                    .icon_name("non-starred-symbolic")
                    .css_classes(["flat", "circular"])
                    .build()
            })
            .collect(),
    );
    for (index, button) in star_buttons.iter().enumerate() {
        let value = index as i32 + 1;
        button.set_tooltip_text(Some(&value.to_string()));
        button.connect_clicked(clone!(
            #[weak]
            dialog,
            #[weak]
            problems_box,
            #[strong]
            rating,
            #[strong]
            star_buttons,
            move |_| {
                rating.set(value);
                for (index, button) in star_buttons.iter().enumerate() {
                    button.set_icon_name(if (index as i32) < value {
                        "starred-symbolic"
                    } else {
                        "non-starred-symbolic"
                    });
                }
                problems_box.set_visible(value < 5);
                dialog.set_response_enabled(RESPONSE_SEND, true);
            }
        ));
        stars.append(button);
    }

    content.append(&stars);
    content.append(&problems_box);
    dialog.set_extra_child(Some(&content));

    let call_id = call.id();
    let parent = parent.upcast_ref::<gtk::Widget>().clone();
    dialog.connect_response(
        Some(RESPONSE_SEND),
        clone!(
            #[weak]
            manager,
            #[weak]
            parent,
            move |_, _| {
                let rating = rating.get();
                let (comment, problems) = if rating < 5 {
                    (
                        comment.text().to_string(),
                        problem_checks
                            .iter()
                            .filter(|(_, check)| check.is_active())
                            .map(|(problem, _)| problem.clone())
                            .collect(),
                    )
                } else {
                    (String::new(), Vec::new())
                };
                utils::spawn(async move {
                    if let Err(e) = manager.send_rating(call_id, rating, comment, problems).await {
                        utils::show_toast(&parent, e.message);
                    }
                });
            }
        ),
    );
    dialog.present(Some(&parent));
}
