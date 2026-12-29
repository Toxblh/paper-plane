//! Saved Messages topics ("View as Chats" in the official clients): the list
//! of topics TDLib groups the saved messages into, and a topic's messages.
//!
//! The view is a dialog opened from the Saved Messages chat header. Picking a
//! message jumps to it in the Saved Messages chat.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;
use gtk::subclass::prelude::*;

use crate::model;
use crate::strings;
use crate::ui;
use crate::ui::session::sidebar::timestamp_text;
use crate::utils;

/// Topics requested per `loadSavedMessagesTopics` call.
const TOPICS_PAGE_SIZE: i32 = 50;
/// Messages requested per page of a topic's history.
const HISTORY_PAGE_SIZE: i32 = 50;

/// The display name of a topic.
fn topic_title(
    session: &model::ClientStateSession,
    topic: &tdlib::types::SavedMessagesTopic,
) -> String {
    use tdlib::enums::SavedMessagesTopicType;
    match &topic.r#type {
        SavedMessagesTopicType::MyNotes => gettext("My Notes"),
        SavedMessagesTopicType::AuthorHidden => gettext("Anonymous Messages"),
        SavedMessagesTopicType::SavedFromChat(data) => match session.try_chat(data.chat_id) {
            Some(chat) if chat.is_own_chat() => gettext("My Notes"),
            Some(chat) => chat.title(),
            None => gettext("Unknown Chat"),
        },
    }
}

/// The chat whose avatar represents a topic, if it has one.
fn topic_avatar_item(
    session: &model::ClientStateSession,
    topic: &tdlib::types::SavedMessagesTopic,
) -> Option<glib::Object> {
    use tdlib::enums::SavedMessagesTopicType;
    match &topic.r#type {
        SavedMessagesTopicType::MyNotes => Some(session.me_().upcast()),
        SavedMessagesTopicType::AuthorHidden => None,
        SavedMessagesTopicType::SavedFromChat(data) => {
            session.try_chat(data.chat_id).map(|chat| chat.upcast())
        }
    }
}

/// One line of plain text for a message, safe for a single-line subtitle.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Shows an error inside the dialog, whose content is a toast overlay.
fn dialog_toast(dialog: &adw::Dialog, text: &str) {
    if let Some(overlay) = dialog.child().and_downcast::<adw::ToastOverlay>() {
        overlay.add_toast(adw::Toast::builder().title(text).use_markup(false).build());
    }
}

impl ui::Session {
    /// Keeps `session.show-saved-topics` enabled exactly while the Saved
    /// Messages chat is open, so the header menu entry shows only there.
    pub(super) fn setup_saved_messages_action(&self) {
        self.action_set_enabled("session.show-saved-topics", false);
        self.imp().content.connect_notify_local(
            Some("chat"),
            clone!(
                #[weak(rename_to = session)]
                self,
                move |content, _| {
                    session.action_set_enabled(
                        "session.show-saved-topics",
                        content.chat().is_some_and(|chat| chat.is_own_chat()),
                    );
                }
            ),
        );
    }

    /// Opens the Saved Messages topics dialog.
    pub(crate) fn show_saved_messages_topics(&self) {
        let Some(session) = self.model() else {
            return;
        };
        let client_id = session.client_().id();
        let topics = session.saved_messages_topics();

        let navigation = adw::NavigationView::new();
        let overlay = adw::ToastOverlay::new();
        overlay.set_child(Some(&navigation));
        let dialog = adw::Dialog::builder()
            .title(gettext("Saved Messages"))
            .content_width(420)
            .content_height(600)
            .child(&overlay)
            .build();

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .valign(gtk::Align::Start)
            .build();
        list.add_css_class("boxed-list");
        let store = topics.store();
        list.bind_model(
            Some(&store),
            clone!(
                #[weak]
                session,
                #[upgrade_or_else]
                || gtk::ListBoxRow::new().upcast(),
                move |item| topic_row(&session, item).upcast()
            ),
        );
        let empty = adw::StatusPage::builder()
            .icon_name("user-bookmarks-symbolic")
            .title(gettext("No Topics"))
            .description(gettext(
                "Messages you save are grouped here by the chat they come from.",
            ))
            .build();
        empty.add_css_class("compact");
        list.set_placeholder(Some(&empty));

        list.connect_row_activated(clone!(
            #[weak(rename_to = session_view)]
            self,
            #[weak]
            navigation,
            #[weak]
            dialog,
            #[weak]
            store,
            move |_, row| {
                let Some(item) = u32::try_from(row.index())
                    .ok()
                    .and_then(|index| store.item(index))
                    .and_downcast::<glib::BoxedAnyObject>()
                else {
                    return;
                };
                let topic = item.borrow::<tdlib::types::SavedMessagesTopic>().clone();
                navigation.push(&topic_history_page(&session_view, &dialog, &topic));
            }
        ));

        // The list is filled by `updateSavedMessagesTopic`; each call asks
        // TDLib for the next batch until it answers 404 (all loaded).
        let all_loaded = Rc::new(Cell::new(false));
        let loading = Rc::new(Cell::new(false));
        let load_more = clone!(
            #[strong]
            all_loaded,
            #[strong]
            loading,
            #[weak]
            dialog,
            move || {
                if all_loaded.get() || loading.replace(true) {
                    return;
                }
                utils::spawn(clone!(
                    #[strong]
                    all_loaded,
                    #[strong]
                    loading,
                    #[weak]
                    dialog,
                    async move {
                        if let Err(e) =
                            tdlib::functions::load_saved_messages_topics(TOPICS_PAGE_SIZE, client_id)
                                .await
                        {
                            all_loaded.set(true);
                            // 404 is TDLib's "nothing more to load".
                            if e.code != 404 {
                                dialog_toast(&dialog, &e.message);
                            }
                        }
                        loading.set(false);
                    }
                ));
            }
        );
        load_more();

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        scroller.connect_edge_reached(move |_, position| {
            if position == gtk::PositionType::Bottom {
                load_more();
            }
        });

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&scroller));
        navigation.add(
            &adw::NavigationPage::builder()
                .title(gettext("Saved Messages"))
                .tag("topics")
                .child(&toolbar)
                .build(),
        );

        dialog.present(Some(self));
    }
}

/// A row of the topic list.
fn topic_row(session: &model::ClientStateSession, item: &glib::Object) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .activatable(true)
        .title_lines(1)
        .subtitle_lines(1)
        .build();
    let Some(item) = item.downcast_ref::<glib::BoxedAnyObject>() else {
        return row;
    };
    let topic = item.borrow::<tdlib::types::SavedMessagesTopic>();

    row.set_title(&topic_title(session, &topic));
    let avatar = ui::Avatar::new();
    avatar.set_size(40);
    match topic_avatar_item(session, &topic) {
        Some(item) => avatar.set_item(Some(item)),
        None => avatar.set_custom_text(Some(&topic_title(session, &topic))),
    }
    row.add_prefix(&avatar);

    if let Some(message) = &topic.last_message {
        // The topic's messages live in the Saved Messages chat.
        if let Some(chat) = session.try_chat(message.chat_id) {
            let message = chat.upsert_message(message.clone());
            row.set_subtitle(&one_line(&strings::message_content(&message)));
        }
        let date = gtk::Label::new(Some(&timestamp_text(message.date as i64)));
        date.add_css_class("caption");
        date.add_css_class("dim-label");
        date.add_css_class("numeric");
        row.add_suffix(&date);
    }
    if topic.is_pinned {
        let pin = gtk::Image::from_icon_name("view-pin-symbolic");
        pin.add_css_class("dim-label");
        row.add_suffix(&pin);
    }
    row
}

/// The page listing a topic's messages, newest first, paged on scroll.
fn topic_history_page(
    session_view: &ui::Session,
    dialog: &adw::Dialog,
    topic: &tdlib::types::SavedMessagesTopic,
) -> adw::NavigationPage {
    let title = session_view
        .model()
        .map(|session| topic_title(&session, topic))
        .unwrap_or_default();
    let topic_id = topic.id;

    let store = gio::ListStore::new::<model::Message>();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .valign(gtk::Align::Start)
        .build();
    list.add_css_class("boxed-list");
    list.bind_model(Some(&store), |item| {
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .activatable(true)
            .title_lines(2)
            .subtitle_lines(1)
            .build();
        if let Some(message) = item.downcast_ref::<model::Message>() {
            row.set_title(&one_line(&strings::message_content(message)));
            row.set_subtitle(&format!(
                "{} · {}",
                strings::message_sender(&message.sender(), true),
                timestamp_text(message.date() as i64)
            ));
        }
        row.upcast()
    });
    list.connect_row_activated(clone!(
        #[weak]
        session_view,
        #[weak]
        dialog,
        #[weak]
        store,
        move |_, row| {
            let Some(message) = u32::try_from(row.index())
                .ok()
                .and_then(|index| store.item(index))
                .and_downcast::<model::Message>()
            else {
                return;
            };
            dialog.close();
            session_view.reveal_message_in_chat(message.chat_().id(), message.id());
        }
    ));

    // `from_message_id` of the next page (0 = newest) and whether the end
    // was reached.
    let next_from = Rc::new(Cell::new(0i64));
    let finished = Rc::new(Cell::new(false));
    let loading = Rc::new(Cell::new(false));
    let load_more = clone!(
        #[weak]
        session_view,
        #[weak]
        dialog,
        #[weak]
        store,
        move || {
            let Some(session) = session_view.model() else {
                return;
            };
            if finished.get() || loading.replace(true) {
                return;
            }
            let client_id = session.client_().id();
            utils::spawn(clone!(
                #[strong]
                next_from,
                #[strong]
                finished,
                #[strong]
                loading,
                #[weak]
                dialog,
                #[weak]
                store,
                async move {
                    let result = tdlib::functions::get_saved_messages_topic_history(
                        topic_id,
                        next_from.get(),
                        0,
                        HISTORY_PAGE_SIZE,
                        client_id,
                    )
                    .await;
                    loading.set(false);
                    let messages = match result {
                        Ok(tdlib::enums::Messages::Messages(data)) => {
                            data.messages.into_iter().flatten().collect::<Vec<_>>()
                        }
                        Err(e) => {
                            finished.set(true);
                            dialog_toast(&dialog, &e.message);
                            return;
                        }
                    };
                    let Some(last) = messages.last() else {
                        finished.set(true);
                        return;
                    };
                    next_from.set(last.id);
                    session.ensure_sender_chats(messages.iter()).await;
                    for message in messages {
                        if let Some(chat) = session.chat_or_fetch(message.chat_id).await {
                            store.append(&chat.upsert_message(message));
                        }
                    }
                }
            ));
        }
    );
    load_more();

    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    scroller.connect_edge_reached(move |_, position| {
        if position == gtk::PositionType::Bottom {
            load_more();
        }
    });

    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scroller));
    adw::NavigationPage::builder()
        .title(title)
        .child(&toolbar)
        .build()
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn line_breaks_and_runs_of_spaces_collapse() {
        assert_eq!(one_line("a\n\nb   c\t d "), "a b c d");
        assert_eq!(one_line(""), "");
    }
}
