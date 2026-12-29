//! Invite links of a group or channel: the primary link, additional links
//! (create, edit, revoke, delete), a QR code for any link, and the pending
//! join requests.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use super::Nav;
use super::helpers;
use super::helpers::InviteLinkState;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;

/// Rows shown on the links page with the group each one was added to.
type Rows = Vec<(adw::PreferencesGroup, gtk::Widget)>;

/// Reloads the links page after a link was created, changed or removed.
type Reload = Rc<dyn Fn()>;

/// Edge length of the rendered QR code, in pixels.
const QR_SIZE: usize = 360;

/// Renders `link` as a square greyscale QR code texture.
fn qr_texture(link: &str) -> Option<gdk::Texture> {
    let symbol = qrcode_generator::qr::Encoder::new(qrcode_generator::qr::ErrorCorrection::Medium)
        .encode_text(link)
        .ok()?;
    let pixels = qrcode_generator::Renderer::new(&symbol, QR_SIZE)
        .to_luma8()
        .ok()?;
    let side = (pixels.len() as f64).sqrt() as usize;
    if side == 0 || side * side != pixels.len() {
        return None;
    }
    // Expand grey to RGB: every GDK version has an 8-bit RGB memory format.
    let rgb: Vec<u8> = pixels.iter().flat_map(|value| [*value; 3]).collect();
    Some(
        gdk::MemoryTexture::new(
            side as i32,
            side as i32,
            gdk::MemoryFormat::R8g8b8,
            &glib::Bytes::from_owned(rgb),
            side * 3,
        )
        .upcast(),
    )
}

/// A page showing the QR code of a link, to be scanned from another device.
fn qr_page(nav: &Nav, link: &str) -> adw::NavigationPage {
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .valign(gtk::Align::Center)
        .build();

    match qr_texture(link) {
        Some(texture) => {
            let picture = gtk::Picture::builder()
                .paintable(&texture)
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Contain)
                .width_request(200)
                .height_request(200)
                .css_classes(["card"])
                .build();
            content.append(&picture);
        }
        None => content.append(&super::placeholder(
            "dialog-error-symbolic",
            &gettext("Could Not Create the QR Code"),
        )),
    }

    let label = gtk::Label::builder()
        .label(helpers::display_link(link))
        .selectable(true)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::Char)
        .justify(gtk::Justification::Center)
        .build();
    content.append(&label);

    let copy = gtk::Button::builder()
        .label(gettext("Copy Link"))
        .halign(gtk::Align::Center)
        .css_classes(["pill", "suggested-action"])
        .build();
    let link = link.to_owned();
    copy.connect_clicked(clone!(
        #[strong]
        nav,
        move |_| super::copy_to_clipboard(&nav, &link)
    ));
    content.append(&copy);

    super::page(&gettext("QR Code"), &content).0
}

/// Creates a new link (`existing` is `None`) or edits one.
fn link_editor_page(
    nav: &Nav,
    chat: &model::Chat,
    existing: Option<&tdlib::types::ChatInviteLink>,
    on_done: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&if existing.is_some() {
        gettext("Edit Link")
    } else {
        gettext("New Link")
    });

    let group = super::group(&prefs, "");
    let name = adw::EntryRow::builder()
        .title(gettext("Link Name (Optional)"))
        .text(existing.map(|link| link.name.as_str()).unwrap_or_default())
        .max_length(32)
        .build();
    group.add(&name);

    // An existing expiry date is kept unless a new lifetime is chosen.
    let limits = super::group(&prefs, "");
    let lifetime_labels: Vec<String> = helpers::LINK_LIFETIMES
        .iter()
        .map(|seconds| match seconds {
            0 => gettext("No limit"),
            seconds => helpers::duration_option_label(*seconds),
        })
        .collect();
    let mut lifetime_labels: Vec<&str> = lifetime_labels.iter().map(String::as_str).collect();
    let keep_label = gettext("Keep current");
    let keeps_expiry = existing.is_some_and(|link| link.expiration_date != 0);
    if keeps_expiry {
        lifetime_labels.push(&keep_label);
    }
    let lifetime = adw::ComboRow::builder()
        .title(gettext("Expires After"))
        .model(&gtk::StringList::new(&lifetime_labels))
        .build();
    if keeps_expiry {
        lifetime.set_selected(helpers::LINK_LIFETIMES.len() as u32);
    }
    limits.add(&lifetime);

    let limit_labels: Vec<String> = helpers::LINK_MEMBER_LIMITS
        .iter()
        .map(|limit| match limit {
            0 => gettext("No limit"),
            limit => limit.to_string(),
        })
        .collect();
    let limit_labels: Vec<&str> = limit_labels.iter().map(String::as_str).collect();
    let member_limit = adw::ComboRow::builder()
        .title(gettext("Number of Uses"))
        .model(&gtk::StringList::new(&limit_labels))
        .build();
    member_limit.set_selected(helpers::option_index(
        &helpers::LINK_MEMBER_LIMITS,
        existing.map(|link| link.member_limit).unwrap_or_default(),
    ));
    limits.add(&member_limit);

    let approval = adw::SwitchRow::builder()
        .title(gettext("Request Admin Approval"))
        .subtitle(gettext("New members join only after an admin approves them"))
        .active(existing.is_some_and(|link| link.creates_join_request))
        .build();
    limits.add(&approval);
    // A link with approval can not also limit the number of uses.
    approval
        .bind_property("active", &member_limit, "sensitive")
        .invert_boolean()
        .sync_create()
        .build();

    let save = super::header_action_button(&if existing.is_some() {
        gettext("Save")
    } else {
        gettext("Create")
    });
    header.pack_end(&save);

    let existing = existing.cloned();
    save.connect_clicked(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |save| {
            let creates_join_request = approval.is_active();
            let expiration_date = match helpers::LINK_LIFETIMES.get(lifetime.selected() as usize) {
                Some(0) => 0,
                Some(seconds) => (super::unix_now() + i64::from(*seconds)) as i32,
                // "Keep current".
                None => existing.as_ref().map_or(0, |link| link.expiration_date),
            };
            let limit = if creates_join_request {
                0
            } else {
                super::selected_option(&member_limit, &helpers::LINK_MEMBER_LIMITS)
            };
            let link_name: String = name.text().trim().to_owned();

            let (chat_id, client_id) = (chat.id(), nav.client_id());
            let (nav, on_done, existing) = (nav.clone(), on_done.clone(), existing.clone());
            save.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                save,
                async move {
                    let result = match existing {
                        Some(link) => {
                            tdlib::functions::edit_chat_invite_link(
                                chat_id,
                                link.invite_link,
                                link_name,
                                expiration_date,
                                limit,
                                creates_join_request,
                                client_id,
                            )
                            .await
                        }
                        None => {
                            tdlib::functions::create_chat_invite_link(
                                chat_id,
                                link_name,
                                expiration_date,
                                limit,
                                creates_join_request,
                                client_id,
                            )
                            .await
                        }
                    };
                    save.set_sensitive(true);
                    match result {
                        Ok(_) => {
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

/// Details and actions of one link.
fn link_page(
    nav: &Nav,
    chat: &model::Chat,
    link: &tdlib::types::ChatInviteLink,
    on_changed: Rc<dyn Fn()>,
) -> adw::NavigationPage {
    let title = if link.name.is_empty() {
        gettext("Invite Link")
    } else {
        link.name.clone()
    };
    let (page, _header, prefs) = super::prefs_page(&title);

    let info = super::group(&prefs, "");
    let link_row = super::property_row(&gettext("Link"), helpers::display_link(&link.invite_link));
    super::make_copyable(&link_row, nav, &link.invite_link);
    link_row.add_suffix(&gtk::Image::from_icon_name("edit-copy-symbolic"));
    info.add(&link_row);
    info.add(&super::property_row(
        &gettext("Status"),
        &helpers::invite_link_subtitle(link, super::unix_now()),
    ));
    info.add(&super::property_row(
        &gettext("Created"),
        &super::date_time_text(link.date),
    ));

    let actions = super::group(&prefs, "");
    let after_change: Rc<dyn Fn()> = Rc::new(clone!(
        #[strong]
        nav,
        move || {
            on_changed();
            nav.pop();
        }
    ));

    if !link.is_revoked {
        let qr = super::link_row(&gettext("Show QR Code"), "", None);
        let invite_link = link.invite_link.clone();
        qr.connect_activated(clone!(
            #[strong]
            nav,
            move |_| nav.push(&qr_page(&nav, &invite_link))
        ));
        actions.add(&qr);

        if !link.is_primary {
            let edit = super::link_row(&gettext("Edit Link"), "", None);
            let link_ = link.clone();
            edit.connect_activated(clone!(
                #[strong]
                nav,
                #[strong]
                chat,
                #[strong]
                after_change,
                move |_| {
                    nav.push(&link_editor_page(
                        &nav,
                        &chat,
                        Some(&link_),
                        after_change.clone(),
                    ))
                }
            ));
            actions.add(&edit);
        }
    }

    let danger = super::group(&prefs, "");
    let (label, heading, body) = if link.is_revoked {
        (
            gettext("Delete Link"),
            gettext("Delete Link?"),
            gettext("The revoked link will be removed from the list."),
        )
    } else {
        (
            gettext("Revoke Link"),
            gettext("Revoke Link?"),
            gettext("Nobody will be able to join with this link any more."),
        )
    };
    let row = super::button_row(&label, true);
    let (is_revoked, invite_link) = (link.is_revoked, link.invite_link.clone());
    row.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| {
            let (nav, after_change) = (nav.clone(), after_change.clone());
            let (chat_id, invite_link) = (chat.id(), invite_link.clone());
            let (heading, body) = (heading.clone(), body.clone());
            utils::spawn(async move {
                let action = if is_revoked {
                    gettext("_Delete")
                } else {
                    gettext("_Revoke")
                };
                if !super::confirm(&nav, &heading, &body, &action).await {
                    return;
                }
                let client_id = nav.client_id();
                let result = if is_revoked {
                    tdlib::functions::delete_revoked_chat_invite_link(
                        chat_id,
                        invite_link,
                        client_id,
                    )
                    .await
                } else {
                    tdlib::functions::revoke_chat_invite_link(chat_id, invite_link, client_id)
                        .await
                        .map(|_| ())
                };
                match result {
                    Ok(()) => after_change(),
                    Err(e) => nav.error(&e),
                }
            });
        }
    ));
    danger.add(&row);

    page
}

/// Pending requests to join, each with approve and decline buttons.
fn join_requests_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Join Requests"));
    let group = adw::PreferencesGroup::new();
    prefs.add(&group);

    let chat_id = chat.id();
    utils::spawn(clone!(
        #[strong]
        nav,
        #[weak]
        group,
        async move {
            let client_id = nav.client_id();
            let result = tdlib::functions::get_chat_join_requests(
                chat_id,
                String::new(),
                String::new(),
                None,
                100,
                client_id,
            )
            .await;
            let requests = match result {
                Ok(tdlib::enums::ChatJoinRequests::ChatJoinRequests(requests)) => requests.requests,
                Err(e) => {
                    nav.error(&e);
                    return;
                }
            };
            if requests.is_empty() {
                group.set_description(Some(&gettext("There are no pending join requests.")));
            }

            for request in requests {
                let user = nav.session().user_or_fetch(request.user_id);
                let avatar = ui::Avatar::new();
                avatar.set_size(36);
                avatar.set_item(Some(user.clone().upcast()));
                let subtitle = if request.bio.is_empty() {
                    super::date_time_text(request.date)
                } else {
                    format!("{}\n{}", request.bio, super::date_time_text(request.date))
                };
                let row = adw::ActionRow::builder()
                    .title(strings::user_display_name(&user, true))
                    .subtitle(subtitle)
                    .use_markup(false)
                    .build();
                row.add_prefix(&avatar);

                for (approve, icon, tooltip) in [
                    (false, "window-close-symbolic", gettext("Decline")),
                    (true, "object-select-symbolic", gettext("Approve")),
                ] {
                    let button = gtk::Button::builder()
                        .icon_name(icon)
                        .tooltip_text(tooltip)
                        .valign(gtk::Align::Center)
                        .css_classes(if approve {
                            ["circular", "suggested-action", "row-action"]
                        } else {
                            ["circular", "flat", "row-action"]
                        })
                        .build();
                    let user_id = request.user_id;
                    button.connect_clicked(clone!(
                        #[strong]
                        nav,
                        #[weak]
                        row,
                        #[weak]
                        group,
                        move |_| {
                            utils::spawn(clone!(
                                #[strong]
                                nav,
                                async move {
                                    let result = tdlib::functions::process_chat_join_request(
                                        chat_id,
                                        user_id,
                                        approve,
                                        nav.client_id(),
                                    )
                                    .await;
                                    match result {
                                        Ok(()) => group.remove(&row),
                                        Err(e) => nav.error(&e),
                                    }
                                }
                            ));
                        }
                    ));
                    row.add_suffix(&button);
                }
                group.add(&row);
            }
        }
    ));

    page
}

/// A list row for an additional or revoked link.
fn link_list_row(link: &tdlib::types::ChatInviteLink) -> adw::ActionRow {
    let title = if link.name.is_empty() {
        helpers::display_link(&link.invite_link).to_owned()
    } else {
        link.name.clone()
    };
    let now = super::unix_now();
    let row = super::link_row(
        &title,
        &helpers::invite_link_subtitle(link, now),
        Some("chain-link-symbolic"),
    );
    if helpers::invite_link_state(link, now) != InviteLinkState::Active {
        row.add_css_class("dim-label");
    }
    row
}

pub(crate) fn invite_links_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let (page, _header, prefs) = super::prefs_page(&gettext("Invite Links"));

    let primary = adw::PreferencesGroup::builder()
        .title(gettext("Primary Link"))
        .description(gettext("Anyone with this link can join the chat."))
        .build();
    prefs.add(&primary);
    let requests_group = adw::PreferencesGroup::new();
    prefs.add(&requests_group);
    let requests = super::link_row(
        &gettext("Join Requests"),
        "",
        Some("system-users-symbolic"),
    );
    requests.connect_activated(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        move |_| nav.push(&join_requests_page(&nav, &chat))
    ));
    requests_group.add(&requests);

    let links = adw::PreferencesGroup::builder()
        .title(gettext("Additional Links"))
        .build();
    prefs.add(&links);
    let revoked = adw::PreferencesGroup::builder()
        .title(gettext("Revoked Links"))
        .visible(false)
        .build();
    prefs.add(&revoked);

    // Rows currently shown, so a reload can replace them.
    let rows: Rc<RefCell<Rows>> = Default::default();
    // The reload closure hands itself to the pages it opens; it is reached
    // through a weak reference so it does not keep itself alive.
    let reload_slot: Rc<RefCell<Option<Reload>>> = Default::default();
    let shown_rows = rows.clone();
    let reload: Reload = Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        chat,
        #[weak]
        primary,
        #[weak]
        links,
        #[weak]
        revoked,
        #[weak]
        reload_slot,
        move || {
            let Some(reload) = reload_slot.borrow().clone() else {
                return;
            };
            let (nav, chat, rows) = (nav.clone(), chat.clone(), rows.clone());
            utils::spawn(async move {
                let client_id = nav.client_id();
                let chat_id = chat.id();
                let my_id = nav.session().me_().id();

                let active =
                    tdlib::functions::get_chat_invite_links(chat_id, my_id, false, 0, String::new(), 100, client_id)
                        .await;
                let active = match active {
                    Ok(tdlib::enums::ChatInviteLinks::ChatInviteLinks(links)) => links.invite_links,
                    Err(e) => {
                        nav.error(&e);
                        return;
                    }
                };
                let old =
                    tdlib::functions::get_chat_invite_links(chat_id, my_id, true, 0, String::new(), 100, client_id)
                        .await
                        .map(|tdlib::enums::ChatInviteLinks::ChatInviteLinks(links)| links.invite_links)
                        .unwrap_or_default();

                for (group, row) in rows.take() {
                    group.remove(&row);
                }
                let mut added: Rows = Vec::new();
                let mut add = |group: &adw::PreferencesGroup, row: gtk::Widget| {
                    group.add(&row);
                    added.push((group.clone(), row));
                };

                let open = |link: &tdlib::types::ChatInviteLink, row: &adw::ActionRow| {
                    let link = link.clone();
                    row.connect_activated(clone!(
                        #[strong]
                        nav,
                        #[strong]
                        chat,
                        #[strong]
                        reload,
                        move |_| nav.push(&link_page(&nav, &chat, &link, reload.clone()))
                    ));
                };

                for link in &active {
                    if link.is_primary {
                        let row = super::link_row(
                            helpers::display_link(&link.invite_link),
                            &helpers::invite_link_subtitle(link, super::unix_now()),
                            Some("chain-link-symbolic"),
                        );
                        open(link, &row);
                        add(&primary, row.upcast());

                        let copy = super::button_row(&gettext("Copy Link"), false);
                        let invite_link = link.invite_link.clone();
                        copy.connect_activated(clone!(
                            #[strong]
                            nav,
                            move |_| super::copy_to_clipboard(&nav, &invite_link)
                        ));
                        add(&primary, copy.upcast());

                        let reset = super::button_row(&gettext("Reset Link"), true);
                        reset.connect_activated(clone!(
                            #[strong]
                            nav,
                            #[strong]
                            reload,
                            move |_| {
                                let (nav, reload) = (nav.clone(), reload.clone());
                                utils::spawn(async move {
                                    let heading = gettext("Reset Primary Link?");
                                    let body = gettext(
                                        "The current link will stop working and a new one will be created.",
                                    );
                                    if !super::confirm(&nav, &heading, &body, &gettext("_Reset"))
                                        .await
                                    {
                                        return;
                                    }
                                    let result = tdlib::functions::replace_primary_chat_invite_link(
                                        chat_id,
                                        nav.client_id(),
                                    )
                                    .await;
                                    match result {
                                        Ok(_) => reload(),
                                        Err(e) => nav.error(&e),
                                    }
                                });
                            }
                        ));
                        add(&primary, reset.upcast());
                    } else {
                        let row = link_list_row(link);
                        open(link, &row);
                        add(&links, row.upcast());
                    }
                }

                let create = super::button_row(&gettext("Create a New Link"), false);
                create.connect_activated(clone!(
                    #[strong]
                    nav,
                    #[strong]
                    chat,
                    #[strong]
                    reload,
                    move |_| nav.push(&link_editor_page(&nav, &chat, None, reload.clone()))
                ));
                add(&links, create.upcast());

                revoked.set_visible(!old.is_empty());
                for link in &old {
                    let row = link_list_row(link);
                    open(link, &row);
                    add(&revoked, row.upcast());
                }
                if !old.is_empty() {
                    let delete_all = super::button_row(&gettext("Delete All Revoked Links"), true);
                    delete_all.connect_activated(clone!(
                        #[strong]
                        nav,
                        #[strong]
                        reload,
                        move |_| {
                            let (nav, reload) = (nav.clone(), reload.clone());
                            utils::spawn(async move {
                                let result = tdlib::functions::delete_all_revoked_chat_invite_links(
                                    chat_id,
                                    my_id,
                                    nav.client_id(),
                                )
                                .await;
                                match result {
                                    Ok(()) => reload(),
                                    Err(e) => nav.error(&e),
                                }
                            });
                        }
                    ));
                    add(&revoked, delete_all.upcast());
                }

                rows.replace(added);
            });
        }
    ));
    reload_slot.replace(Some(reload.clone()));
    // The page owns the closure for as long as it exists. The rows hold the
    // closure and the closure holds the rows, so both are released together.
    page.connect_destroy(move |_| {
        reload_slot.take();
        shown_rows.take();
    });
    reload();

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_codes_are_square_rgb_textures() {
        // Texture creation needs no display.
        let texture = qr_texture("https://t.me/+AbCdEfGh").expect("a QR code");
        assert_eq!(texture.width(), texture.height());
        assert!(texture.width() > 0);
    }
}
