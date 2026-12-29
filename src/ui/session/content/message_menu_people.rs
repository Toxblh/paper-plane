//! The "who reacted" and "who has seen this" lists opened from the message
//! menu and from a secondary click / long press on a reaction chip.
//!
//! Reactors come from `getMessageAddedReactions` (paginated by the opaque
//! `next_offset`, optionally filtered to one reaction — the tabs), viewers from
//! `getMessageViewers` (one unpaginated list, only available in small groups
//! for a week after sending).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gettextrs::ngettext;
use glib::clone;
use gtk::glib;

use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Reactors fetched per `getMessageAddedReactions` page (the server caps at 100).
const PAGE_SIZE: i32 = 50;
const AVATAR_SIZE: i32 = 36;

/// What the pager should do after a page arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NextPage {
    /// More reactors are available from this offset.
    Offset(String),
    /// The list is complete.
    End,
}

/// Decides how to continue from a `getMessageAddedReactions` reply: the list
/// ends when the server returns no continuation offset or an empty page (a
/// guard against looping on a repeated offset).
pub(crate) fn next_page(next_offset: &str, received: usize) -> NextPage {
    if next_offset.is_empty() || received == 0 {
        NextPage::End
    } else {
        NextPage::Offset(next_offset.to_owned())
    }
}

struct ReactorsState {
    message: model::Message,
    list: gtk::ListBox,
    stack: gtk::Stack,
    /// The reaction the list is filtered to; `None` shows every reaction.
    filter: RefCell<Option<tdlib::enums::ReactionType>>,
    /// Where the next page starts; `None` once the list is complete.
    offset: RefCell<Option<String>>,
    loading: Cell<bool>,
    /// Bumped on every filter switch so a late page of the old tab is dropped.
    generation: Cell<u64>,
    /// The session widget the dialog was opened from, to open a reactor's chat.
    ui_session: glib::WeakRef<ui::Session>,
    dialog: glib::WeakRef<adw::Dialog>,
}

/// Opens the list of users who reacted to `message`, optionally starting on
/// the tab of `initial`.
pub(crate) fn show_reactors(
    parent: &impl IsA<gtk::Widget>,
    message: &model::Message,
    initial: Option<tdlib::enums::ReactionType>,
) {
    let session = message.chat_().session_();

    let list = new_list();
    let stack = new_stack(&list, &gettext("No Reactions"));

    let dialog = new_dialog(&gettext("Reactions"));
    let state = Rc::new(ReactorsState {
        message: message.clone(),
        list: list.clone(),
        stack: stack.clone(),
        filter: RefCell::new(initial.clone()),
        offset: RefCell::new(Some(String::new())),
        loading: Cell::new(false),
        generation: Cell::new(0),
        ui_session: Default::default(),
        dialog: dialog.downgrade(),
    });
    state
        .ui_session
        .set(utils::ancestor::<_, ui::Session>(parent).as_ref());

    list.connect_row_activated(clone!(
        #[strong]
        state,
        move |_, row| activate_person(row, &state.ui_session, &state.dialog)
    ));

    // One tab per reaction present on the message, plus "All".
    let tabs = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    tabs.add_css_class("reactors-tabs");
    tabs.set_margin_start(12);
    tabs.set_margin_end(12);
    tabs.set_margin_bottom(6);

    let reactions = message.interaction_info().reactions();
    let total: i32 = reactions
        .iter::<model::MessageReaction>()
        .flatten()
        .map(|reaction| reaction.total_count())
        .sum();

    let all_label = gtk::Label::new(Some(
        &ngettext("{} reaction", "{} reactions", total as u32).replace("{}", &total.to_string()),
    ));
    let all_tab = gtk::ToggleButton::builder().child(&all_label).build();
    all_tab.add_css_class("reaction-chip");
    all_tab.set_active(initial.is_none());
    connect_tab(&all_tab, &state, None);
    tabs.append(&all_tab);

    let initial_key = initial.as_ref().map(model::reaction_type_key);
    for reaction in reactions.iter::<model::MessageReaction>().flatten() {
        let reaction_type = reaction.reaction_type_();
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        content.append(&super::message_row::reaction_icon_widget(
            reaction_type.clone(),
            &session,
            18,
            super::message_row::ReactionPresentation::Static,
        ));
        content.append(&gtk::Label::new(Some(&reaction.total_count().to_string())));
        let tab = gtk::ToggleButton::builder()
            .child(&content)
            .group(&all_tab)
            .build();
        tab.add_css_class("reaction-chip");
        tab.set_active(initial_key.as_deref() == Some(&model::reaction_type_key(&reaction_type)));
        connect_tab(&tab, &state, Some(reaction_type));
        tabs.append(&tab);
    }

    let tabs_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .child(&tabs)
        .build();

    let scrolled = new_scrolled(&stack);
    scrolled.connect_edge_reached(clone!(
        #[strong]
        state,
        move |_, position| {
            if position == gtk::PositionType::Bottom {
                load_reactors(&state);
            }
        }
    ));

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&tabs_scroll);
    content.append(&scrolled);
    present(&dialog, &content, parent);

    load_reactors(&state);
}

fn connect_tab(
    tab: &gtk::ToggleButton,
    state: &Rc<ReactorsState>,
    reaction_type: Option<tdlib::enums::ReactionType>,
) {
    tab.connect_toggled(clone!(
        #[strong]
        state,
        move |tab| {
            if !tab.is_active() {
                return;
            }
            state.filter.replace(reaction_type.clone());
            state.offset.replace(Some(String::new()));
            state.generation.set(state.generation.get() + 1);
            state.loading.set(false);
            state.list.remove_all();
            state.stack.set_visible_child_name("loading");
            load_reactors(&state);
        }
    ));
}

/// Fetches the next page of reactors for the current tab, if there is one and
/// no request is already in flight.
fn load_reactors(state: &Rc<ReactorsState>) {
    if state.loading.get() {
        return;
    }
    let Some(offset) = state.offset.borrow().clone() else {
        return;
    };
    state.loading.set(true);

    let generation = state.generation.get();
    let filter = state.filter.borrow().clone();
    let chat = state.message.chat_();
    let session = chat.session_();
    let client_id = session.client_().id();
    let chat_id = chat.id();
    let message_id = state.message.id();
    // A row repeats its reaction icon only on the "All" tab.
    let show_reaction = filter.is_none();

    utils::spawn(clone!(
        #[strong]
        state,
        async move {
            let result = tdlib::functions::get_message_added_reactions(
                chat_id, message_id, filter, offset, PAGE_SIZE, client_id,
            )
            .await;
            if state.generation.get() != generation {
                return;
            }
            state.loading.set(false);

            match result {
                Ok(tdlib::enums::AddedReactions::AddedReactions(data)) => {
                    let next = next_page(&data.next_offset, data.reactions.len());
                    for added in data.reactions {
                        let trailing = show_reaction.then(|| {
                            super::message_row::reaction_icon_widget(
                                added.r#type,
                                &session,
                                22,
                                super::message_row::ReactionPresentation::Static,
                            )
                        });
                        state.list.append(&person_row(
                            &session,
                            &added.sender_id,
                            added.date,
                            trailing,
                        ));
                    }
                    state.offset.replace(match next {
                        NextPage::Offset(offset) => Some(offset),
                        NextPage::End => None,
                    });
                }
                Err(e) => {
                    log::warn!("Failed to get added reactions: {}", e.message);
                    state.offset.replace(None);
                }
            }

            let page = if state.list.first_child().is_some() {
                "list"
            } else {
                "empty"
            };
            state.stack.set_visible_child_name(page);
        }
    ));
}

/// Opens the chat with the activated person and closes the dialog.
fn activate_person(
    row: &gtk::ListBoxRow,
    ui_session: &glib::WeakRef<ui::Session>,
    dialog: &glib::WeakRef<adw::Dialog>,
) {
    let Ok(chat_id) = row.widget_name().parse::<i64>() else {
        return;
    };
    if let Some(dialog) = dialog.upgrade() {
        dialog.close();
    }
    if let Some(ui_session) = ui_session.upgrade() {
        ui_session.select_chat(chat_id);
    }
}

/// Opens the list of users who have seen `message` (`getMessageViewers`).
pub(crate) fn show_viewers(
    parent: &impl IsA<gtk::Widget>,
    message: &model::Message,
    viewers: Vec<tdlib::types::MessageViewer>,
) {
    let session = message.chat_().session_();
    let list = new_list();
    for viewer in &viewers {
        let sender = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
            user_id: viewer.user_id,
        });
        list.append(&person_row(&session, &sender, viewer.view_date, None));
    }
    let stack = new_stack(&list, &gettext("Nobody Has Seen This Yet"));
    stack.set_visible_child_name(if viewers.is_empty() { "empty" } else { "list" });

    let dialog = new_dialog(&gettext("Seen By"));
    let ui_session = glib::WeakRef::new();
    ui_session.set(utils::ancestor::<_, ui::Session>(parent).as_ref());
    let dialog_weak = dialog.downgrade();
    list.connect_row_activated(move |_, row| activate_person(row, &ui_session, &dialog_weak));

    present(&dialog, &new_scrolled(&stack), parent);
}

fn new_dialog(title: &str) -> adw::Dialog {
    adw::Dialog::builder()
        .title(title)
        .content_width(360)
        .content_height(480)
        .build()
}

fn present(dialog: &adw::Dialog, content: &impl IsA<gtk::Widget>, parent: &impl IsA<gtk::Widget>) {
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(content));
    dialog.set_child(Some(&toolbar));
    dialog.present(Some(parent));
}

fn new_list() -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .build();
    list.add_css_class("navigation-sidebar");
    list
}

/// A three-page stack: a spinner until the first reply, the list, or an empty
/// state with `empty_title`.
fn new_stack(list: &gtk::ListBox, empty_title: &str) -> gtk::Stack {
    let stack = gtk::Stack::new();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(list, Some("list"));
    let empty = adw::StatusPage::builder()
        .title(empty_title)
        .icon_name("emoji-people-symbolic")
        .build();
    empty.add_css_class("compact");
    stack.add_named(&empty, Some("empty"));
    stack.set_visible_child_name("loading");
    stack
}

fn new_scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(child)
        .build()
}

/// One person of a list: avatar, name, when they reacted / saw the message
/// and an optional trailing widget (the reaction they left). The row's widget
/// name carries the chat id to open on activation.
fn person_row(
    session: &model::ClientStateSession,
    sender: &tdlib::enums::MessageSender,
    date: i32,
    trailing: Option<gtk::Widget>,
) -> gtk::ListBoxRow {
    let (item, name, chat_id) = resolve_sender(session, sender);

    let avatar = ui::Avatar::new();
    avatar.set_size(AVATAR_SIZE);
    avatar.set_item(item);

    let name_label = gtk::Label::builder()
        .label(&name)
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 0);
    texts.set_valign(gtk::Align::Center);
    texts.set_hexpand(true);
    texts.append(&name_label);
    if date > 0 {
        let date_label = gtk::Label::builder()
            .label(strings::format_date_time(date))
            .xalign(0.0)
            .build();
        date_label.add_css_class("caption");
        date_label.add_css_class("dim-label");
        texts.append(&date_label);
    }

    let content = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    content.set_margin_top(6);
    content.set_margin_bottom(6);
    content.append(&avatar);
    content.append(&texts);
    if let Some(trailing) = trailing {
        trailing.set_valign(gtk::Align::Center);
        content.append(&trailing);
    }

    let row = gtk::ListBoxRow::builder().child(&content).build();
    row.set_widget_name(&chat_id.to_string());
    row
}

/// The avatar item, display name and chat id of a message sender.
pub(crate) fn resolve_sender(
    session: &model::ClientStateSession,
    sender: &tdlib::enums::MessageSender,
) -> (Option<glib::Object>, String, i64) {
    match sender {
        tdlib::enums::MessageSender::User(data) => {
            let user = session.user_or_fetch(data.user_id);
            let name = strings::user_display_name(&user, true);
            (Some(user.upcast()), name, data.user_id)
        }
        tdlib::enums::MessageSender::Chat(data) => match session.try_chat(data.chat_id) {
            Some(chat) => {
                let title = chat.title();
                (Some(chat.upcast()), title, data.chat_id)
            }
            None => (None, String::new(), data.chat_id),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_stops_without_an_offset_or_on_an_empty_page() {
        assert_eq!(next_page("", 50), NextPage::End);
        assert_eq!(next_page("abc", 0), NextPage::End);
        assert_eq!(next_page("abc", 50), NextPage::Offset("abc".into()));
    }
}
