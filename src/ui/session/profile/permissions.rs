//! Permission editors: the default permissions of a group and the
//! restrictions of a single member.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::helpers::GroupKind;
use super::helpers::Permission;
use super::helpers::RestrictDuration;
use crate::model;
use crate::strings;
use crate::utils;

/// One switch per permission that exists in this kind of chat.
fn permission_switches(
    group: &adw::PreferencesGroup,
    permissions: &tdlib::types::ChatPermissions,
    kind: GroupKind,
) -> Vec<(Permission, adw::SwitchRow)> {
    Permission::ALL
        .into_iter()
        .filter(|permission| permission.applies_to(kind))
        .map(|permission| {
            let row = adw::SwitchRow::builder()
                .title(permission.label())
                .active(permission.get(permissions))
                .build();
            group.add(&row);
            (permission, row)
        })
        .collect()
}

/// The permissions currently set on the switches; fields without a switch
/// keep their value from `base`.
fn collect_permissions(
    base: &tdlib::types::ChatPermissions,
    switches: &[(Permission, adw::SwitchRow)],
) -> tdlib::types::ChatPermissions {
    let mut permissions = base.clone();
    for (permission, row) in switches {
        permission.set(&mut permissions, row.is_active());
    }
    permissions
}

/// What every member without a personal restriction may do.
pub(crate) fn default_permissions_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Permissions"));
    let Some(kind) = super::group_kind(chat) else {
        return page;
    };

    let base = chat.permissions().0;
    let group = super::group(&prefs, &gettext("What Can Members of This Group Do?"));
    let switches = permission_switches(&group, &base, kind);

    let save = super::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |save| {
            let permissions = collect_permissions(&base, &switches);
            let (chat_id, client_id) = (chat.id(), nav.client_id());
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[strong]
                nav,
                #[weak]
                save,
                async move {
                    let result =
                        tdlib::functions::set_chat_permissions(chat_id, permissions, client_id)
                            .await;
                    save.set_sensitive(true);
                    match result {
                        Ok(()) => nav.pop(),
                        Err(e) => nav.error(&e),
                    }
                }
            ));
        }
    ));

    page
}

/// Restricts one member: which permissions are taken away and for how long.
pub(crate) fn member_restrictions_page(
    nav: &Nav,
    chat: &model::Chat,
    member: &model::ChatMember,
    on_done: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Restrictions"));
    let Some(kind) = super::group_kind(chat) else {
        return page;
    };

    // Start from the member's current restrictions, or from what the group
    // allows by default.
    let status = member.status();
    let (base, is_member) = match &status {
        tdlib::enums::ChatMemberStatus::Restricted(restricted) => {
            (restricted.permissions.clone(), restricted.is_member)
        }
        tdlib::enums::ChatMemberStatus::Left | tdlib::enums::ChatMemberStatus::Banned(_) => {
            (chat.permissions().0, false)
        }
        tdlib::enums::ChatMemberStatus::Creator(_)
        | tdlib::enums::ChatMemberStatus::Administrator(_)
        | tdlib::enums::ChatMemberStatus::Member(_) => (chat.permissions().0, true),
    };

    let group = super::group(
        &prefs,
        &crate::i18n::gettext_f(
            "What Can {name} Do?",
            &[("name", &strings::message_sender(member.sender(), false))],
        ),
    );
    let switches = permission_switches(&group, &base, kind);

    let duration_group = super::group(&prefs, "");
    let labels: Vec<String> = RestrictDuration::ALL
        .iter()
        .map(|duration| duration.label())
        .collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let duration = adw::ComboRow::builder()
        .title(gettext("Duration"))
        .model(&gtk::StringList::new(&labels))
        .build();
    duration_group.add(&duration);

    let save = super::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    let member_id = member.td_sender();
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        duration,
        move |save| {
            let permissions = collect_permissions(&base, &switches);
            let until_date = RestrictDuration::ALL
                .get(duration.selected() as usize)
                .copied()
                .unwrap_or(RestrictDuration::Forever)
                .until_date(super::unix_now());
            let status = helpers::restricted_status(&permissions, until_date, is_member, kind);

            let (chat_id, client_id) = (chat.id(), nav.client_id());
            let member_id = member_id.clone();
            let on_done = on_done.clone();
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[strong]
                nav,
                #[weak]
                save,
                async move {
                    let result = tdlib::functions::set_chat_member_status(
                        chat_id, member_id, status, client_id,
                    )
                    .await;
                    save.set_sensitive(true);
                    match result {
                        Ok(()) => {
                            on_done();
                            nav.pop();
                        }
                        Err(e) => nav.error(&e),
                    }
                }
            ));
        }
    ));

    page
}
