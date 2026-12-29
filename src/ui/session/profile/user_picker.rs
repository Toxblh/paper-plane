//! A page for choosing one or several users, either from the contact list or
//! from the members of a chat. Used for adding members, promoting
//! administrators and creating groups and secret chats.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::Nav;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Where the candidates of a picker come from.
#[derive(Clone, Debug)]
pub(crate) enum PickerSource {
    /// The user's contacts, filtered locally.
    Contacts,
    /// The members of a chat, searched on the server.
    ChatMembers(model::Chat),
}

pub(crate) struct PickerOptions {
    pub(crate) title: String,
    /// Label of the confirming header button of a multiple-choice picker.
    pub(crate) action: String,
    pub(crate) multiple: bool,
    /// Whether confirming with nobody selected is allowed.
    pub(crate) allow_empty: bool,
    pub(crate) source: PickerSource,
    /// Users that are not offered (e.g. the current user).
    pub(crate) exclude: Vec<i64>,
}

/// One candidate and whether it is ticked.
struct Entry {
    user: model::User,
    selected: Cell<bool>,
}

/// Whether a user matches a (lowercased) search query by name or username.
pub(crate) fn user_matches(name: &str, username: &str, query: &str) -> bool {
    let query = query.trim().trim_start_matches('@').to_lowercase();
    query.is_empty()
        || name.to_lowercase().contains(&query)
        || username.to_lowercase().contains(&query)
}

/// The header button label with the number of selected users.
fn action_label(action: &str, count: usize) -> String {
    if count == 0 {
        action.to_owned()
    } else {
        gettext_f(
            "{action} ({count})",
            &[("action", action), ("count", &count.to_string())],
        )
    }
}

fn row_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();

        let avatar = ui::Avatar::new();
        avatar.set_size(36);
        let name = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build();
        let status = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build();
        let labels = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .build();
        labels.append(&name);
        labels.append(&status);
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("accent");

        let row = gtk::Box::builder()
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        row.append(&avatar);
        row.append(&labels);
        row.append(&check);
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(object) = item.item().and_downcast::<glib::BoxedAnyObject>() else {
            return;
        };
        let entry = object.borrow::<Entry>();
        let Some(row) = item.child() else {
            return;
        };

        let avatar = row.first_child().and_downcast::<ui::Avatar>();
        let labels = avatar.as_ref().and_then(|avatar| avatar.next_sibling());
        let check = labels.as_ref().and_then(|labels| labels.next_sibling());
        let name = labels
            .as_ref()
            .and_then(|labels| labels.first_child())
            .and_downcast::<gtk::Label>();
        let status = name
            .as_ref()
            .and_then(|name| name.next_sibling())
            .and_downcast::<gtk::Label>();
        if let (Some(avatar), Some(name), Some(status), Some(check)) =
            (avatar, name, status, check)
        {
            avatar.set_item(Some(entry.user.clone().upcast()));
            name.set_label(&strings::user_display_name(&entry.user, true));
            status.set_label(&strings::user_status(&entry.user.status().0));
            check.set_visible(entry.selected.get());
        }
    });
    factory
}

/// Builds the picker. `on_done` receives the chosen users: immediately on
/// activation for a single choice, on the header button otherwise.
pub(crate) fn user_picker_page(
    nav: &Nav,
    options: PickerOptions,
    on_done: impl Fn(&Nav, Vec<model::User>) + 'static,
) -> adw::NavigationPage {
    let PickerOptions {
        title,
        action,
        multiple,
        allow_empty,
        source,
        exclude,
    } = options;
    let on_done = Rc::new(on_done);

    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let query: Rc<RefCell<String>> = Default::default();
    let filter = gtk::CustomFilter::new(clone!(
        #[strong]
        query,
        move |object| {
            let Some(object) = object.downcast_ref::<glib::BoxedAnyObject>() else {
                return false;
            };
            let entry = object.borrow::<Entry>();
            user_matches(
                &strings::user_display_name(&entry.user, true),
                &entry.user.username(),
                &query.borrow(),
            )
        }
    ));
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let list_view = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(filtered)))
        .factory(&row_factory())
        .single_click_activate(true)
        .css_classes(["navigation-sidebar"])
        .build();

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list_view)
        .vexpand(true)
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&scrolled, Some("list"));
    stack.add_named(
        &super::placeholder("system-users-symbolic", &gettext("No Users Found")),
        Some("empty"),
    );

    let (page, header) = super::page(&title, &stack);
    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search"))
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    if let Some(toolbar_view) = page.child().and_downcast::<adw::ToolbarView>() {
        toolbar_view.add_top_bar(&search);
    }

    let confirm = super::header_action_button(&action);
    confirm.set_visible(multiple);
    confirm.set_sensitive(allow_empty);
    header.pack_end(&confirm);

    let selected = {
        let store = store.clone();
        move || -> Vec<model::User> {
            (0..store.n_items())
                .filter_map(|position| store.item(position).and_downcast::<glib::BoxedAnyObject>())
                .filter_map(|object| {
                    let entry = object.borrow::<Entry>();
                    entry.selected.get().then(|| entry.user.clone())
                })
                .collect()
        }
    };
    confirm.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        on_done,
        #[strong]
        selected,
        move |_| on_done(&nav, selected())
    ));

    list_view.connect_activate(clone!(
        #[strong]
        nav,
        #[strong]
        store,
        #[weak]
        confirm,
        move |list_view, position| {
            let Some(object) = list_view
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<glib::BoxedAnyObject>()
            else {
                return;
            };
            if !multiple {
                let user = object.borrow::<Entry>().user.clone();
                on_done(&nav, vec![user]);
                return;
            }

            {
                let entry = object.borrow::<Entry>();
                entry.selected.set(!entry.selected.get());
            }
            // Rebind the row so its check mark follows the new state.
            if let Some(position) = store.find(&object) {
                store.items_changed(position, 1, 1);
            }
            let count = selected().len();
            confirm.set_label(&action_label(&action, count));
            confirm.set_sensitive(allow_empty || count > 0);
        }
    ));

    // Fills the store; chat members are searched on the server, contacts are
    // loaded once and filtered locally.
    let generation = Rc::new(Cell::new(0u64));
    let load = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        store,
        #[strong]
        source,
        #[strong]
        generation,
        #[weak]
        stack,
        move |text: String| {
            let this = generation.get() + 1;
            generation.set(this);
            let (nav, store, source, generation, exclude) = (
                nav.clone(),
                store.clone(),
                source.clone(),
                generation.clone(),
                exclude.clone(),
            );
            utils::spawn(async move {
                let session = nav.session().clone();
                let client_id = nav.client_id();
                let result = match &source {
                    PickerSource::Contacts => session.fetch_contacts().await,
                    PickerSource::ChatMembers(chat) => tdlib::functions::search_chat_members(
                        chat.id(),
                        text,
                        100,
                        None,
                        client_id,
                    )
                    .await
                    .map(|tdlib::enums::ChatMembers::ChatMembers(members)| {
                        members
                            .members
                            .into_iter()
                            .filter_map(|member| match member.member_id {
                                tdlib::enums::MessageSender::User(sender) => {
                                    Some(session.user_or_fetch(sender.user_id))
                                }
                                tdlib::enums::MessageSender::Chat(_) => None,
                            })
                            .collect()
                    }),
                };
                if generation.get() != this {
                    return;
                }
                let users = match result {
                    Ok(users) => users,
                    Err(e) => {
                        nav.error(&e);
                        Vec::new()
                    }
                };
                let entries: Vec<glib::BoxedAnyObject> = users
                    .into_iter()
                    .filter(|user| !exclude.contains(&user.id()))
                    .map(|user| {
                        glib::BoxedAnyObject::new(Entry {
                            user,
                            selected: Cell::new(false),
                        })
                    })
                    .collect();
                store.splice(0, store.n_items(), &entries);
                stack.set_visible_child_name(if entries.is_empty() { "empty" } else { "list" });
            });
        }
    ));
    load(String::new());

    let server_search = matches!(source, PickerSource::ChatMembers(_));
    search.connect_search_changed(clone!(
        #[strong]
        load,
        move |entry| {
            if server_search {
                load(entry.text().into());
            } else {
                query.replace(entry.text().into());
                filter.changed(gtk::FilterChange::Different);
            }
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_ignores_case_and_the_at_sign() {
        assert!(user_matches("Ann Lee", "annlee", ""));
        assert!(user_matches("Ann Lee", "annlee", "LEE"));
        assert!(user_matches("Ann Lee", "annlee", "@annl"));
        assert!(!user_matches("Ann Lee", "annlee", "bob"));
    }

    #[test]
    fn action_label_counts_the_selection() {
        assert_eq!(action_label("Add", 0), "Add");
        assert_eq!(action_label("Add", 3), "Add (3)");
    }
}
