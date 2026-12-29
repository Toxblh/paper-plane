//! Member lists of a group or channel (members, administrators, removed and
//! restricted users) with search, and the page of management actions for a
//! single member.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers::AdminRight;
use super::helpers::GroupKind;
use super::user_picker;
use crate::i18n::gettext_f;
use crate::i18n::ngettext_f;
use crate::model;
use crate::model::MemberFilter;
use crate::strings;
use crate::ui;
use crate::utils;

/// Which list a members page opens with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MembersMode {
    Members,
    Administrators,
    /// Removed users, with a switch to the restricted ones.
    Banned,
}

/// The role shown at the end of a member row: the custom title when there
/// is one, otherwise the role name; nothing for ordinary members.
pub(crate) fn role_label(role: model::MemberRole, tag: &str) -> String {
    use model::MemberRole::*;
    if !tag.is_empty() && matches!(role, Owner | Administrator | Member) {
        return tag.to_owned();
    }
    match role {
        Owner => gettext("Owner"),
        Administrator => gettext("Admin"),
        Restricted => gettext("Restricted"),
        Banned => gettext("Removed"),
        Member | Left => String::new(),
    }
}

/// The second line of a member row.
fn member_status_text(member: &model::ChatMember) -> String {
    match member.sender() {
        model::MessageSender::User(user) => {
            if matches!(user.user_type().0, tdlib::enums::UserType::Bot(_)) {
                gettext("bot")
            } else {
                strings::user_status(&user.status().0)
            }
        }
        model::MessageSender::Chat(_) => gettext("channel"),
    }
}

fn member_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();

        let avatar = ui::Avatar::new();
        avatar.set_size(40);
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
        let role = gtk::Label::builder()
            .css_classes(["caption", "accent"])
            .build();

        let row = gtk::Box::builder()
            .spacing(12)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(6)
            .margin_end(6)
            .build();
        row.append(&avatar);
        row.append(&labels);
        row.append(&role);
        item.set_child(Some(&row));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let Some(member) = item.item().and_downcast::<model::ChatMember>() else {
            return;
        };
        let Some(row) = item.child() else {
            return;
        };

        let avatar = row.first_child().and_downcast::<ui::Avatar>();
        let labels = avatar.as_ref().and_then(|avatar| avatar.next_sibling());
        let role = labels
            .as_ref()
            .and_then(|labels| labels.next_sibling())
            .and_downcast::<gtk::Label>();
        let name = labels
            .as_ref()
            .and_then(|labels| labels.first_child())
            .and_downcast::<gtk::Label>();
        let status = name
            .as_ref()
            .and_then(|name| name.next_sibling())
            .and_downcast::<gtk::Label>();
        if let (Some(avatar), Some(name), Some(status), Some(role)) = (avatar, name, status, role)
        {
            avatar.set_item(Some(match member.sender() {
                model::MessageSender::User(user) => user.clone().upcast(),
                model::MessageSender::Chat(chat) => chat.clone().upcast(),
            }));
            name.set_label(&strings::message_sender(member.sender(), true));
            status.set_label(&member_status_text(&member));
            role.set_label(&role_label(member.role(), &member.tag()));
        }
    });
    factory
}

/// Loads the next page of `list` and switches `stack` between the list and
/// the empty placeholder.
fn load_more(nav: &Nav, list: &model::ChatMemberList, stack: &gtk::Stack) {
    if list.is_loading() || !list.has_more() {
        return;
    }
    utils::spawn(clone!(
        #[strong]
        nav,
        #[strong]
        list,
        #[weak]
        stack,
        async move {
            match list.load_more().await {
                Ok(true) => {
                    stack.set_visible_child_name(if list.n_items() == 0 {
                        "empty"
                    } else {
                        "list"
                    });
                }
                // Superseded by a newer filter.
                Ok(false) => {}
                Err(e) => {
                    nav.error(&e);
                    stack.set_visible_child_name("empty");
                }
            }
        }
    ));
}

pub(crate) fn members_page(nav: &Nav, chat: &model::Chat, mode: MembersMode) -> adw::NavigationPage {
    let kind = super::group_kind(chat).unwrap_or(GroupKind::BasicGroup);
    let title = match mode {
        MembersMode::Members if kind == GroupKind::Channel => gettext("Subscribers"),
        MembersMode::Members => gettext("Members"),
        MembersMode::Administrators => gettext("Administrators"),
        MembersMode::Banned => gettext("Removed Users"),
    };
    let base_filter = match mode {
        MembersMode::Members => MemberFilter::Recent,
        MembersMode::Administrators => MemberFilter::Administrators,
        MembersMode::Banned => MemberFilter::Banned(String::new()),
    };

    let list = model::ChatMemberList::new(chat, base_filter.clone());
    let list_view = gtk::ListView::builder()
        .model(&gtk::NoSelection::new(Some(list.clone())))
        .factory(&member_factory())
        .single_click_activate(true)
        .css_classes(["navigation-sidebar"])
        .build();
    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list_view)
        .vexpand(true)
        .build();

    let stack = gtk::Stack::new();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&scrolled, Some("list"));
    stack.add_named(
        &super::placeholder("system-users-symbolic", &gettext("No Users Found")),
        Some("empty"),
    );

    let (page, header) = super::page(&title, &stack);
    let top = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    let search = gtk::SearchEntry::builder()
        .placeholder_text(gettext("Search"))
        .visible(mode != MembersMode::Administrators)
        .build();
    top.append(&search);
    if let Some(toolbar_view) = page.child().and_downcast::<adw::ToolbarView>() {
        toolbar_view.add_top_bar(&top);
    }

    // Reloads the list from the first page for the current kind and query.
    let restricted = Rc::new(Cell::new(false));
    let reload: Rc<dyn Fn()> = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        list,
        #[strong]
        restricted,
        #[weak]
        stack,
        #[weak]
        search,
        move || {
            let base = if restricted.get() {
                MemberFilter::Restricted(String::new())
            } else {
                base_filter.clone()
            };
            list.clear();
            list.set_filter(base.with_query(&search.text()));
            if list.n_items() == 0 {
                stack.set_visible_child_name("loading");
            }
            load_more(&nav, &list, &stack);
        }
    ));
    reload();

    search.connect_search_changed(clone!(
        #[strong]
        reload,
        move |_| reload()
    ));

    if mode == MembersMode::Banned && kind != GroupKind::Channel {
        let removed = gtk::ToggleButton::builder()
            .label(gettext("Removed"))
            .active(true)
            .hexpand(true)
            .build();
        let restricted_button = gtk::ToggleButton::builder()
            .label(gettext("Restricted"))
            .group(&removed)
            .hexpand(true)
            .build();
        let switcher = gtk::Box::builder().css_classes(["linked"]).build();
        switcher.append(&removed);
        switcher.append(&restricted_button);
        top.append(&switcher);
        restricted_button.connect_toggled(clone!(
            #[strong]
            reload,
            #[strong]
            restricted,
            move |button| {
                restricted.set(button.is_active());
                reload();
            }
        ));
    }

    scrolled.vadjustment().connect_value_changed(clone!(
        #[strong]
        nav,
        #[strong]
        list,
        #[weak]
        stack,
        move |adjustment| {
            let remaining = adjustment.upper() - adjustment.value() - adjustment.page_size();
            if remaining < adjustment.page_size() {
                load_more(&nav, &list, &stack);
            }
        }
    ));

    list_view.connect_activate(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[strong]
        reload,
        move |list_view, position| {
            if let Some(member) = list_view
                .model()
                .and_then(|model| model.item(position))
                .and_downcast::<model::ChatMember>()
            {
                nav.push(&member_page(&nav, &chat, &member, reload.clone()));
            }
        }
    ));

    // "+" adds members, or promotes a member on the administrators list.
    let can_add = match mode {
        MembersMode::Members => super::i_can(chat, AdminRight::InviteUsers)
            || matches!(
                super::my_status(chat),
                Some(tdlib::enums::ChatMemberStatus::Member(_))
            ) && chat.permissions().0.can_invite_users,
        MembersMode::Administrators => {
            super::i_can(chat, AdminRight::PromoteMembers) || super::i_am_owner(chat)
        }
        MembersMode::Banned => false,
    };
    if can_add {
        let add = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(if mode == MembersMode::Administrators {
                gettext("Add Admin")
            } else {
                gettext("Add Members")
            })
            .build();
        add.connect_clicked(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            #[strong]
            reload,
            move |_| {
                if mode == MembersMode::Administrators {
                    promote_member(&nav, &chat, reload.clone());
                } else {
                    add_members_then(&nav, &chat, reload.clone());
                }
            }
        ));
        header.pack_end(&add);
    }

    page
}

/// Picks contacts and adds them to the chat.
pub(crate) fn add_members(nav: &Nav, chat: &model::Chat) {
    add_members_then(nav, chat, Rc::new(|| {}));
}

fn add_members_then(nav: &Nav, chat: &model::Chat, on_done: Rc<dyn Fn()>) {
    let options = user_picker::PickerOptions {
        title: gettext("Add Members"),
        action: gettext("Add"),
        multiple: true,
        allow_empty: false,
        source: user_picker::PickerSource::Contacts,
        exclude: vec![nav.session().me_().id()],
    };
    let chat = chat.clone();
    let picker = user_picker::user_picker_page(nav, options, move |nav, users| {
        let (chat_id, client_id) = (chat.id(), nav.client_id());
        let user_ids: Vec<i64> = users.iter().map(|user| user.id()).collect();
        let (nav, on_done) = (nav.clone(), on_done.clone());
        utils::spawn(async move {
            let result = tdlib::functions::add_chat_members(chat_id, user_ids, client_id).await;
            match result {
                Ok(tdlib::enums::FailedToAddMembers::FailedToAddMembers(failed)) => {
                    let failed = failed.failed_to_add_members.len();
                    if failed > 0 {
                        nav.toast(&ngettext_f(
                            "{num} user could not be added because of their privacy settings.",
                            "{num} users could not be added because of their privacy settings.",
                            failed as u32,
                            &[("num", &failed.to_string())],
                        ));
                    }
                    on_done();
                    nav.pop();
                }
                Err(e) => nav.error(&e),
            }
        });
    });
    nav.push(&picker);
}

/// Picks a member of the chat and opens the rights editor for them.
fn promote_member(nav: &Nav, chat: &model::Chat, on_done: Rc<dyn Fn()>) {
    let options = user_picker::PickerOptions {
        title: gettext("Add Admin"),
        action: String::new(),
        multiple: false,
        allow_empty: false,
        source: user_picker::PickerSource::ChatMembers(chat.clone()),
        exclude: vec![nav.session().me_().id()],
    };
    let chat = chat.clone();
    let picker = user_picker::user_picker_page(nav, options, move |nav, users| {
        let Some(user) = users.into_iter().next() else {
            return;
        };
        // Leave the picker, so saving the rights returns to the list.
        nav.pop();
        let (chat_id, client_id) = (chat.id(), nav.client_id());
        let (nav, chat, on_done) = (nav.clone(), chat.clone(), on_done.clone());
        utils::spawn(async move {
            let member_id = tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser {
                user_id: user.id(),
            });
            // The current status decides which switches start enabled.
            let current = tdlib::functions::get_chat_member(chat_id, member_id, client_id).await;
            let (status, tag) = match current {
                Ok(tdlib::enums::ChatMember::ChatMember(member)) => {
                    (Some(member.status), member.tag)
                }
                Err(_) => (None, String::new()),
            };
            nav.push(&super::admin_rights::admin_rights_page(
                &nav, &chat, &user, status, tag, on_done,
            ));
        });
    });
    nav.push(&picker);
}

/// The actions available on one member.
fn member_page(
    nav: &Nav,
    chat: &model::Chat,
    member: &model::ChatMember,
    on_changed: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    use model::MemberRole;

    let name = strings::message_sender(member.sender(), true);
    let (page, _header, prefs) = super::prefs_page(&name);
    let kind = super::group_kind(chat).unwrap_or(GroupKind::BasicGroup);
    let role = member.role();
    let status = member.status();
    let is_me = member.user().is_some_and(|user| user.id() == nav.session().me_().id());

    // Header: who this is and their role.
    let avatar = ui::Avatar::new();
    avatar.set_size(80);
    avatar.set_item(Some(match member.sender() {
        model::MessageSender::User(user) => user.clone().upcast(),
        model::MessageSender::Chat(chat) => chat.clone().upcast(),
    }));
    avatar.set_halign(gtk::Align::Center);
    let title = gtk::Label::builder()
        .label(&name)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .css_classes(["title-2"])
        .build();
    let subtitle = gtk::Label::builder()
        .label(role_label(role, &member.tag()))
        .css_classes(["dim-label"])
        .build();
    subtitle.set_visible(!subtitle.label().is_empty());
    let header_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    header_box.append(&avatar);
    header_box.append(&title);
    header_box.append(&subtitle);
    if member.joined_date() > 0 {
        let joined = gtk::Label::builder()
            .label(gettext_f(
                "Joined {date}",
                &[("date", &super::date_time_text(member.joined_date()))],
            ))
            .css_classes(["caption", "dim-label"])
            .build();
        header_box.append(&joined);
    }
    let header_group = adw::PreferencesGroup::new();
    header_group.add(&header_box);
    prefs.add(&header_group);

    let actions = super::group(&prefs, "");
    let profile = super::link_row(&gettext("Open Profile"), "", Some("avatar-default-symbolic"));
    profile.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        member,
        move |_| match member.sender() {
            model::MessageSender::User(user) => nav.push_user_profile(user.id()),
            model::MessageSender::Chat(chat) => nav.push_chat_profile(chat),
        }
    ));
    actions.add(&profile);

    let can_promote = super::i_am_owner(chat) || super::i_can(chat, AdminRight::PromoteMembers);
    let can_restrict = super::i_am_owner(chat) || super::i_can(chat, AdminRight::RestrictMembers);
    let editable_admin = match &status {
        tdlib::enums::ChatMemberStatus::Administrator(admin) => {
            admin.can_be_edited || super::i_am_owner(chat)
        }
        _ => false,
    };

    // Promote, or edit the rights of an administrator.
    if let Some(user) = member.user()
        && !is_me
        && can_promote
        && (matches!(role, MemberRole::Member | MemberRole::Restricted) || editable_admin)
    {
        let row = super::link_row(
            &if role == MemberRole::Administrator {
                gettext("Edit Admin Rights")
            } else {
                gettext("Promote to Admin")
            },
            "",
            Some("security-high-symbolic"),
        );
        let (status, tag) = (status.clone(), member.tag());
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            #[strong]
            on_changed,
            move |_| {
                // After saving, also leave this (now stale) member page.
                let on_done: Rc<dyn Fn()> = Rc::new(clone!(
                    #[strong]
                    nav,
                    #[strong]
                    on_changed,
                    move || {
                        on_changed();
                        nav.pop();
                    }
                ));
                nav.push(&super::admin_rights::admin_rights_page(
                    &nav,
                    &chat,
                    &user,
                    Some(status.clone()),
                    tag.clone(),
                    on_done,
                ));
            }
        ));
        actions.add(&row);
    }

    let manageable = !is_me
        && can_restrict
        && match role {
            MemberRole::Owner => false,
            MemberRole::Administrator => editable_admin,
            MemberRole::Member | MemberRole::Restricted | MemberRole::Left | MemberRole::Banned => {
                true
            }
        };

    // Restrictions exist in supergroups only.
    if manageable
        && matches!(kind, GroupKind::Supergroup { .. })
        && matches!(role, MemberRole::Member | MemberRole::Restricted)
    {
        let row = super::link_row(
            &if role == MemberRole::Restricted {
                gettext("Edit Restrictions")
            } else {
                gettext("Restrict")
            },
            "",
            Some("action-unavailable-symbolic"),
        );
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            #[strong]
            member,
            #[strong]
            on_changed,
            move |_| {
                let on_done: Rc<dyn Fn()> = Rc::new(clone!(
                    #[strong]
                    nav,
                    #[strong]
                    on_changed,
                    move || {
                        on_changed();
                        nav.pop();
                    }
                ));
                nav.push(&super::permissions::member_restrictions_page(
                    &nav, &chat, &member, on_done,
                ));
            }
        ));
        actions.add(&row);
    }

    if manageable {
        let danger = super::group(&prefs, "");
        let (label, new_status, confirm_body) = match role {
            MemberRole::Banned => (
                gettext("Unban"),
                tdlib::enums::ChatMemberStatus::Left,
                None,
            ),
            MemberRole::Restricted | MemberRole::Member | MemberRole::Administrator
            | MemberRole::Left | MemberRole::Owner => {
                // Basic groups have no ban list: removing is all there is.
                let status = if kind == GroupKind::BasicGroup {
                    tdlib::enums::ChatMemberStatus::Left
                } else {
                    tdlib::enums::ChatMemberStatus::Banned(Default::default())
                };
                let (label, body) = if kind == GroupKind::BasicGroup {
                    (
                        gettext("Remove from Group"),
                        gettext_f("Remove {name} from the group?", &[("name", &name)]),
                    )
                } else {
                    (
                        gettext("Ban and Remove"),
                        gettext_f(
                            "{name} will be removed and will not be able to join again until unbanned.",
                            &[("name", &name)],
                        ),
                    )
                };
                (label, status, Some(body))
            }
        };

        let row = super::button_row(&label, confirm_body.is_some());
        let member_id = member.td_sender();
        row.connect_activated(clone!(
            #[strong]
            nav,
            #[strong]
            chat,
            #[strong]
            on_changed,
            move |_| {
                let (nav, on_changed) = (nav.clone(), on_changed.clone());
                let (chat_id, client_id) = (chat.id(), nav.client_id());
                let (member_id, new_status) = (member_id.clone(), new_status.clone());
                let (label, confirm_body) = (label.clone(), confirm_body.clone());
                utils::spawn(async move {
                    if let Some(body) = confirm_body
                        && !super::confirm(&nav, &label, &body, &gettext("_Remove")).await
                    {
                        return;
                    }
                    let result = tdlib::functions::set_chat_member_status(
                        chat_id, member_id, new_status, client_id,
                    )
                    .await;
                    match result {
                        Ok(()) => {
                            on_changed();
                            nav.pop();
                        }
                        Err(e) => nav.error(&e),
                    }
                });
            }
        ));
        danger.add(&row);
    }

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_titles_replace_the_role_name() {
        use model::MemberRole::*;
        assert_eq!(role_label(Owner, ""), "Owner");
        assert_eq!(role_label(Owner, "Founder"), "Founder");
        assert_eq!(role_label(Administrator, ""), "Admin");
        assert_eq!(role_label(Member, ""), "");
        assert_eq!(role_label(Member, "Designer"), "Designer");
        // A tag never hides that somebody is restricted or removed.
        assert_eq!(role_label(Restricted, "Designer"), "Restricted");
        assert_eq!(role_label(Banned, ""), "Removed");
    }
}
