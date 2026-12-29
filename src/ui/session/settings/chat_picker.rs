//! A small dialog to pick one chat: a search entry over the loaded chat list.
//! Used for privacy exceptions.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::peer_row;
use crate::model;
use crate::ui;

/// At most this many matches are shown; the search narrows the list down.
const MAX_ROWS: u32 = 100;

/// Which chats the picker offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChatPickerKind {
    /// Private chats with regular users, and groups (not channels).
    UsersAndGroups,
    /// Private chats with regular users only.
    Users,
}

fn accepts(chat: &model::Chat, kind: ChatPickerKind) -> bool {
    if chat.is_own_chat() {
        return false;
    }
    match chat.chat_type() {
        model::ChatType::Private(_) => true,
        model::ChatType::BasicGroup(_) => kind == ChatPickerKind::UsersAndGroups,
        model::ChatType::Supergroup(supergroup) => {
            kind == ChatPickerKind::UsersAndGroups && !supergroup.is_channel()
        }
        model::ChatType::Secret(_) => false,
    }
}

/// Shows the picker over `parent`; `on_picked` gets the chosen chat.
pub(crate) fn pick_chat(
    parent: &impl IsA<gtk::Widget>,
    session: &ui::Session,
    kind: ChatPickerKind,
    title: &str,
    on_picked: impl Fn(model::Chat) + 'static,
) {
    let Some(model) = session.model() else {
        return;
    };

    let lists = gio::ListStore::new::<gio::ListModel>();
    lists.append(&model.main_chat_list());
    lists.append(&model.archive_chat_list());
    let chats = gtk::FlattenListModel::new(Some(lists));

    let query: Rc<RefCell<String>> = Rc::default();
    let filter = gtk::CustomFilter::new(clone!(
        #[strong]
        query,
        move |item| {
            let Some(chat) = item
                .downcast_ref::<model::ChatListItem>()
                .and_then(|item| item.chat())
            else {
                return false;
            };
            if !accepts(&chat, kind) {
                return false;
            }
            let query = query.borrow();
            query.is_empty() || chat.title().to_lowercase().contains(query.as_str())
        }
    ));
    let filtered = gtk::FilterListModel::new(Some(chats), Some(filter.clone()));
    let slice = gtk::SliceListModel::new(Some(filtered), 0, MAX_ROWS);

    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(400)
        .content_height(520)
        .build();

    let on_picked = Rc::new(on_picked);
    let list_box = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .valign(gtk::Align::Start)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .build();
    list_box.add_css_class("boxed-list");
    list_box.set_placeholder(Some(
        &adw::ActionRow::builder()
            .title(gettext("No chats found"))
            .build(),
    ));
    list_box.bind_model(
        Some(&slice),
        clone!(
            #[weak]
            dialog,
            #[upgrade_or_panic]
            move |item| {
                // The filter only lets items with a live chat through; a chat
                // that went away since leaves an inert row.
                let Some(chat) = item
                    .downcast_ref::<model::ChatListItem>()
                    .and_then(|item| item.chat())
                else {
                    return adw::ActionRow::new().upcast();
                };
                let row = peer_row(&chat, &chat.title(), "");
                row.set_activatable(true);
                row.connect_activated(clone!(
                    #[weak]
                    dialog,
                    #[strong]
                    on_picked,
                    move |_| {
                        dialog.close();
                        on_picked(chat.clone());
                    }
                ));
                row.upcast()
            }
        ),
    );

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search"))
        .hexpand(true)
        .build();
    search_entry.connect_search_changed(move |entry| {
        query.replace(entry.text().to_lowercase());
        filter.changed(gtk::FilterChange::Different);
    });

    let search_bar = gtk::Box::builder()
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    search_bar.append(&search_entry);

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&adw::HeaderBar::new());
    toolbar_view.add_top_bar(&search_bar);
    toolbar_view.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list_box)
            .build(),
    ));
    dialog.set_child(Some(&toolbar_view));

    dialog.present(Some(parent));
    search_entry.grab_focus();
}
