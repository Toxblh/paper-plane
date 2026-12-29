//! The list of a chat's scheduled messages: send now, reschedule, delete.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::schedule_dialog;
use crate::model;
use crate::strings;
use crate::utils;

/// When a scheduled message goes out, for the row subtitle.
fn schedule_text(state: Option<&tdlib::enums::MessageSchedulingState>) -> String {
    use tdlib::enums::MessageSchedulingState::*;
    match state {
        Some(SendAtDate(data)) => strings::format_date_time(data.send_date),
        Some(SendWhenOnline) => gettext("When online"),
        Some(SendWhenVideoProcessed(data)) => strings::format_date_time(data.send_date),
        None => String::new(),
    }
}

struct View {
    chat: model::Chat,
    dialog: adw::Dialog,
    stack: gtk::Stack,
    list: gtk::ListBox,
    toasts: adw::ToastOverlay,
}

pub(crate) fn present(parent: &impl IsA<gtk::Widget>, chat: &model::Chat) {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .valign(gtk::Align::Start)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&adw::Clamp::builder().child(&list).build())
        .build();

    let stack = gtk::Stack::new();
    stack.add_named(&adw::Spinner::new(), Some("loading"));
    stack.add_named(
        &adw::StatusPage::builder()
            .icon_name("alarm-symbolic")
            .title(gettext("No Scheduled Messages"))
            .build(),
        Some("empty"),
    );
    stack.add_named(&scroller, Some("list"));

    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&stack));
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&toasts));

    let dialog = adw::Dialog::builder()
        .title(gettext("Scheduled Messages"))
        .content_width(460)
        .content_height(480)
        .child(&toolbar)
        .build();

    let view = std::rc::Rc::new(View {
        chat: chat.clone(),
        dialog,
        stack,
        list,
        toasts,
    });
    // The row buttons hold the view; dropping the rows on close breaks that
    // cycle so the dialog is freed.
    view.dialog.connect_closed(clone!(
        #[weak(rename_to = list)]
        view.list,
        move |_| list.remove_all()
    ));
    View::reload(&view);
    view.dialog.present(Some(parent));
}

impl View {
    fn reload(this: &std::rc::Rc<Self>) {
        let chat_id = this.chat.id();
        let client_id = this.chat.session_().client_().id();
        utils::spawn(clone!(
            #[strong]
            this,
            async move {
                let result =
                    tdlib::functions::get_chat_scheduled_messages(chat_id, client_id).await;
                match result {
                    Ok(tdlib::enums::Messages::Messages(data)) => {
                        Self::fill(&this, data.messages.into_iter().flatten().collect());
                    }
                    Err(e) => {
                        this.toasts.add_toast(adw::Toast::new(&e.message));
                        this.stack.set_visible_child_name("empty");
                    }
                }
            }
        ));
    }

    fn fill(this: &std::rc::Rc<Self>, messages: Vec<tdlib::types::Message>) {
        this.list.remove_all();
        if messages.is_empty() {
            this.stack.set_visible_child_name("empty");
            return;
        }

        for message in messages {
            let message_id = message.id;
            let send_date = match &message.scheduling_state {
                Some(tdlib::enums::MessageSchedulingState::SendAtDate(data)) => {
                    Some(data.send_date)
                }
                _ => None,
            };
            let subtitle = schedule_text(message.scheduling_state.as_ref());
            // A detached model object: enough for the text summary, and it
            // never enters the chat's message cache.
            let summary = strings::message_content(&model::Message::new(&this.chat, message));

            let row = adw::ActionRow::builder()
                .title(summary)
                .subtitle(subtitle)
                .use_markup(false)
                .title_lines(2)
                .build();

            let send_now = Self::row_button("go-up-symbolic", &gettext("Send Now"));
            send_now.connect_clicked(clone!(
                #[strong]
                this,
                move |_| Self::set_schedule(&this, message_id, None)
            ));
            let reschedule = Self::row_button("alarm-symbolic", &gettext("Reschedule"));
            reschedule.connect_clicked(clone!(
                #[strong]
                this,
                move |button| {
                    let view = this.clone();
                    schedule_dialog::present(button, send_date, move |date| {
                        let state = tdlib::enums::MessageSchedulingState::SendAtDate(
                            tdlib::types::MessageSchedulingStateSendAtDate {
                                send_date: date,
                                repeat_period: 0,
                            },
                        );
                        Self::set_schedule(&view, message_id, Some(state));
                    });
                }
            ));
            let delete = Self::row_button("user-trash-symbolic", &gettext("Delete"));
            delete.add_css_class("error");
            delete.connect_clicked(clone!(
                #[strong]
                this,
                move |_| Self::delete(&this, message_id)
            ));

            row.add_suffix(&send_now);
            row.add_suffix(&reschedule);
            row.add_suffix(&delete);
            this.list.append(&row);
        }
        this.stack.set_visible_child_name("list");
    }

    fn row_button(icon: &str, tooltip: &str) -> gtk::Button {
        gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build()
    }

    /// `None` sends the message right away; a state moves it.
    fn set_schedule(
        this: &std::rc::Rc<Self>,
        message_id: i64,
        state: Option<tdlib::enums::MessageSchedulingState>,
    ) {
        let chat_id = this.chat.id();
        let client_id = this.chat.session_().client_().id();
        utils::spawn(clone!(
            #[strong]
            this,
            async move {
                if let Err(e) = tdlib::functions::edit_message_scheduling_state(
                    chat_id, message_id, state, client_id,
                )
                .await
                {
                    this.toasts.add_toast(adw::Toast::new(&e.message));
                }
                Self::reload(&this);
            }
        ));
    }

    fn delete(this: &std::rc::Rc<Self>, message_id: i64) {
        let chat_id = this.chat.id();
        let client_id = this.chat.session_().client_().id();
        utils::spawn(clone!(
            #[strong]
            this,
            async move {
                if let Err(e) =
                    tdlib::functions::delete_messages(chat_id, vec![message_id], true, client_id)
                        .await
                {
                    this.toasts.add_toast(adw::Toast::new(&e.message));
                }
                Self::reload(&this);
            }
        ));
    }
}
