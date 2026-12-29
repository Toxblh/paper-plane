//! The close friends list (`getCloseFriends` / `setCloseFriends`): the
//! contacts who may see the stories posted for close friends only.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::peer_row;
use super::show_error;
use crate::i18n::ngettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// The contacts in display order: close friends first, then by name;
/// each `(user_id, name, is_close_friend)`.
pub(crate) fn ordered_contacts(
    mut contacts: Vec<(i64, String)>,
    close_friends: &BTreeSet<i64>,
) -> Vec<(i64, String, bool)> {
    contacts.sort_by_cached_key(|(id, name)| {
        (!close_friends.contains(id), name.to_lowercase(), *id)
    });
    contacts
        .into_iter()
        .map(|(id, name)| {
            let is_close_friend = close_friends.contains(&id);
            (id, name, is_close_friend)
        })
        .collect()
}

/// Whether a contact row matches the search text.
pub(crate) fn matches_query(name: &str, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || name.to_lowercase().contains(&query)
}

fn count_text(count: usize) -> String {
    if count == 0 {
        gettext("Nobody")
    } else {
        ngettext_f(
            "{num} contact",
            "{num} contacts",
            count as u32,
            &[("num", &count.to_string())],
        )
    }
}

async fn load(
    session: &model::ClientStateSession,
) -> Result<(Vec<model::User>, BTreeSet<i64>), tdlib::types::Error> {
    let contacts = session.fetch_contacts().await?;
    let tdlib::enums::Users::Users(friends) =
        tdlib::functions::get_close_friends(session.client_().id()).await?;
    Ok((contacts, friends.user_ids.into_iter().collect()))
}

/// The "Close Friends" settings page.
pub(crate) fn close_friends_page(session: &ui::Session) -> adw::NavigationPage {
    let save = gtk::Button::builder()
        .label(gettext("Save"))
        .sensitive(false)
        .css_classes(["suggested-action"])
        .build();
    // The number of chosen contacts is the subtitle: appended to the title
    // it was cut at 360 px ("Close Friends · 2 c…").
    let title = adw::WindowTitle::new(&gettext("Close Friends"), "");
    let header = adw::HeaderBar::new();
    header.set_title_widget(Some(&title));
    header.pack_end(&save);

    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search contacts"))
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .margin_top(6)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .valign(gtk::Align::Start)
        .build();
    let clamp = adw::Clamp::builder().child(&list).build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();

    let status = adw::StatusPage::builder()
        .icon_name("starred-symbolic")
        .title(gettext("No Contacts"))
        .description(gettext("Close friends are chosen from your contacts."))
        .build();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&scrolled, Some("list"));
    stack.add_named(&status, Some("empty"));

    let toolbar_view = adw::ToolbarView::new();
    toolbar_view.add_top_bar(&header);
    toolbar_view.add_top_bar(&search);
    toolbar_view.set_content(Some(&stack));
    let page = adw::NavigationPage::builder()
        .title(gettext("Close Friends"))
        .tag("close-friends")
        .child(&toolbar_view)
        .build();

    // The chosen users; rows toggle membership.
    let chosen: Rc<RefCell<BTreeSet<i64>>> = Default::default();
    let update_title = clone!(
        #[weak]
        title,
        #[strong]
        chosen,
        move || title.set_subtitle(&count_text(chosen.borrow().len()))
    );

    // The names of the rows, for the search filter.
    let names: Rc<RefCell<Vec<(gtk::ListBoxRow, String)>>> = Default::default();
    list.set_filter_func(clone!(
        #[weak]
        search,
        #[strong]
        names,
        #[upgrade_or]
        true,
        move |row| {
            names
                .borrow()
                .iter()
                .find(|(known, _)| known == row)
                .is_none_or(|(_, name)| matches_query(name, &search.text()))
        }
    ));
    // The rows are in the list the filter belongs to: drop them with it.
    list.connect_destroy(clone!(
        #[strong]
        names,
        move |_| names.borrow_mut().clear()
    ));
    search.connect_search_changed(clone!(
        #[weak]
        list,
        move |_| list.invalidate_filter()
    ));

    let Some(model) = session.model() else {
        return page;
    };
    let client_id = model.client_().id();

    utils::spawn(clone!(
        #[weak]
        list,
        #[weak]
        stack,
        #[weak]
        save,
        #[strong]
        chosen,
        #[strong]
        update_title,
        #[strong]
        names,
        async move {
            let (contacts, close_friends) = match load(&model).await {
                Ok(loaded) => loaded,
                Err(e) => {
                    show_error(&stack, &gettext("Failed to load the close friends"), &e);
                    stack.set_visible_child_name("empty");
                    return;
                }
            };
            if contacts.is_empty() {
                stack.set_visible_child_name("empty");
                return;
            }

            let contact_names: Vec<(i64, String)> = contacts
                .iter()
                .map(|user| (user.id(), strings::user_display_name(user, true)))
                .collect();
            for (user_id, name, is_close_friend) in
                ordered_contacts(contact_names, &close_friends)
            {
                let Some(user) = contacts.iter().find(|user| user.id() == user_id) else {
                    continue;
                };
                let check = gtk::CheckButton::builder()
                    .valign(gtk::Align::Center)
                    .active(is_close_friend)
                    .build();
                let row = peer_row(user, &name, "");
                row.add_suffix(&check);
                row.set_activatable_widget(Some(&check));
                names.borrow_mut().push((row.clone().upcast(), name));
                check.connect_active_notify(clone!(
                    #[strong]
                    chosen,
                    #[strong]
                    update_title,
                    #[weak]
                    save,
                    move |check| {
                        if check.is_active() {
                            chosen.borrow_mut().insert(user_id);
                        } else {
                            chosen.borrow_mut().remove(&user_id);
                        }
                        save.set_sensitive(true);
                        update_title();
                    }
                ));
                list.append(&row);
            }
            // Close friends who are no longer contacts stay untouched only
            // if they are sent back; TDLib requires contacts, so they go.
            chosen.replace(
                close_friends
                    .into_iter()
                    .filter(|id| contacts.iter().any(|user| user.id() == *id))
                    .collect(),
            );
            update_title();
            stack.set_visible_child_name("list");
        }
    ));

    save.connect_clicked(clone!(
        #[weak]
        page,
        move |save| {
            let user_ids: Vec<i64> = chosen.borrow().iter().copied().collect();
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                save,
                async move {
                    match tdlib::functions::set_close_friends(user_ids, client_id).await {
                        Ok(()) => utils::show_toast(&page, gettext("Close friends saved")),
                        Err(e) => {
                            show_error(&page, &gettext("Failed to save the close friends"), &e);
                            save.set_sensitive(true);
                        }
                    }
                }
            ));
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_friends_come_first_then_names() {
        let contacts = vec![
            (1, "Zoe".to_owned()),
            (2, "adam".to_owned()),
            (3, "Bob".to_owned()),
            (4, "Carl".to_owned()),
        ];
        let close_friends = BTreeSet::from([4, 1]);
        let ordered = ordered_contacts(contacts, &close_friends);
        assert_eq!(
            ordered
                .iter()
                .map(|(id, _, close)| (*id, *close))
                .collect::<Vec<_>>(),
            [(4, true), (1, true), (2, false), (3, false)]
        );
    }

    #[test]
    fn search_ignores_case_and_blank_queries() {
        assert!(matches_query("Ada Lovelace", ""));
        assert!(matches_query("Ada Lovelace", "  "));
        assert!(matches_query("Ada Lovelace", "love"));
        assert!(matches_query("Ada Lovelace", " ADA "));
        assert!(!matches_query("Ada Lovelace", "bob"));
    }
}
