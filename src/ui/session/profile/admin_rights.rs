//! Administrator rights editor: promotes a member, changes the rights and
//! custom title of an administrator, or dismisses them.

use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::helpers::AdminRight;
use super::helpers::GroupKind;
use crate::model;
use crate::strings;
use crate::utils;

/// Longest member tag TDLib accepts (`setChatMemberTag`).
const TAG_MAX_LENGTH: i32 = 16;

pub(crate) fn admin_rights_page(
    nav: &Nav,
    chat: &model::Chat,
    user: &model::User,
    current: Option<tdlib::enums::ChatMemberStatus>,
    current_tag: String,
    on_done: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Admin Rights"));
    let (Some(kind), Some(my_status)) = (super::group_kind(chat), super::my_status(chat)) else {
        return page;
    };

    let is_admin = matches!(
        current,
        Some(tdlib::enums::ChatMemberStatus::Administrator(_))
    );
    let rights = current
        .as_ref()
        .and_then(|status| helpers::rights_of_status(status, kind))
        .unwrap_or_else(|| helpers::default_admin_rights(kind));

    let group = super::group(
        &prefs,
        &crate::i18n::gettext_f(
            "What Can {name} Do?",
            &[("name", &strings::user_display_name(user, false))],
        ),
    );
    if kind == GroupKind::BasicGroup {
        group.set_description(Some(&gettext(
            "Administrators of a basic group have all rights.",
        )));
    }

    let switches: Vec<(AdminRight, adw::SwitchRow)> = AdminRight::ALL
        .into_iter()
        .filter(|right| right.applies_to(kind))
        .map(|right| {
            // Only rights the current user holds can be passed on, and a
            // basic group has no per-right choice at all.
            let grantable =
                kind != GroupKind::BasicGroup && helpers::status_allows(&my_status, right, kind);
            let row = adw::SwitchRow::builder()
                .title(right.label(kind))
                .active(right.get(&rights) || kind == GroupKind::BasicGroup)
                .sensitive(grantable)
                .build();
            group.add(&row);
            (right, row)
        })
        .collect();

    let tag_group = super::group(&prefs, "");
    let tag = adw::EntryRow::builder()
        .title(gettext("Custom Title"))
        .text(current_tag.as_str())
        .max_length(TAG_MAX_LENGTH)
        .visible(kind != GroupKind::Channel)
        .build();
    tag_group.add(&tag);
    tag_group.set_visible(kind != GroupKind::Channel);

    let set_status = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[strong]
        user,
        move |status: tdlib::enums::ChatMemberStatus, new_tag: Option<String>| {
            let (chat_id, user_id, client_id) = (chat.id(), user.id(), nav.client_id());
            let (nav, on_done) = (nav.clone(), on_done.clone());
            utils::spawn(async move {
                let member_id =
                    tdlib::enums::MessageSender::User(tdlib::types::MessageSenderUser { user_id });
                let mut result =
                    tdlib::functions::set_chat_member_status(chat_id, member_id, status, client_id)
                        .await;
                if let (Ok(()), Some(tag)) = (&result, new_tag) {
                    result =
                        tdlib::functions::set_chat_member_tag(chat_id, user_id, tag, client_id)
                            .await;
                }
                match result {
                    Ok(()) => {
                        on_done();
                        nav.pop();
                    }
                    Err(e) => nav.error(&e),
                }
            });
        }
    ));

    let save = super::header_action_button(&gettext("Save"));
    header.pack_end(&save);
    save.connect_clicked(clone!(
        #[strong]
        set_status,
        #[weak]
        tag,
        move |_| {
            let mut edited = rights.clone();
            for (right, row) in &switches {
                right.set(&mut edited, row.is_active());
            }
            let new_tag = tag.text().trim().to_owned();
            let new_tag = (kind != GroupKind::Channel && new_tag != current_tag).then_some(new_tag);
            set_status(helpers::admin_status(&edited, kind), new_tag);
        }
    ));

    if is_admin {
        let dismiss_group = super::group(&prefs, "");
        let dismiss = super::button_row(&gettext("Dismiss Admin"), true);
        dismiss.connect_activated(move |_| {
            set_status(tdlib::enums::ChatMemberStatus::Member(Default::default()), None)
        });
        dismiss_group.add(&dismiss);
    }

    page
}
