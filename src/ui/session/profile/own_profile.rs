//! The current user's own profile: name, bio, username, photo, birthdate
//! and the accent colours.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;

use super::Nav;
use super::helpers;
use crate::model;
use crate::ui;
use crate::utils;

/// Opens the profile editor in its own dialog.
pub(crate) fn present_own_profile(session: &ui::Session) {
    let Some(model) = session.model() else {
        return;
    };
    let (dialog, nav) = super::host_dialog(&model, session, 440, 720);
    nav.push(&own_profile_page(&nav));
    dialog.present(Some(session));
}

/// The edited text fields and birthdate.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProfileForm {
    pub(crate) first_name: String,
    pub(crate) last_name: String,
    pub(crate) bio: String,
    pub(crate) username: String,
    pub(crate) birthdate: Option<tdlib::types::Birthdate>,
}

/// One request needed to bring the profile to the edited state.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ProfileChange {
    Name(String, String),
    Bio(String),
    Username(String),
    Birthdate(Option<tdlib::types::Birthdate>),
}

/// The requests that turn `old` into `new`, in the order they are sent.
pub(crate) fn profile_changes(old: &ProfileForm, new: &ProfileForm) -> Vec<ProfileChange> {
    let mut changes = Vec::new();
    if new.first_name != old.first_name || new.last_name != old.last_name {
        changes.push(ProfileChange::Name(
            new.first_name.clone(),
            new.last_name.clone(),
        ));
    }
    if new.bio != old.bio {
        changes.push(ProfileChange::Bio(new.bio.clone()));
    }
    if new.username != old.username {
        changes.push(ProfileChange::Username(new.username.clone()));
    }
    if new.birthdate != old.birthdate {
        changes.push(ProfileChange::Birthdate(new.birthdate.clone()));
    }
    changes
}

async fn apply(change: ProfileChange, client_id: i32) -> Result<(), tdlib::types::Error> {
    match change {
        ProfileChange::Name(first_name, last_name) => {
            tdlib::functions::set_name(first_name, last_name, client_id).await
        }
        ProfileChange::Bio(bio) => tdlib::functions::set_bio(bio, client_id).await,
        ProfileChange::Username(username) => {
            tdlib::functions::set_username(username, client_id).await
        }
        ProfileChange::Birthdate(birthdate) => {
            tdlib::functions::set_birthdate(birthdate, client_id).await
        }
    }
}

/// A round colour button; `rgb` is `None` for the "no colour" choice.
fn swatch_button(rgb: Option<u32>, selected: bool) -> gtk::Button {
    let child: gtk::Widget = match rgb {
        Some(rgb) => {
            let pixel = [(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8];
            let texture = gdk::MemoryTexture::new(
                1,
                1,
                gdk::MemoryFormat::R8g8b8,
                &glib::Bytes::from_owned(pixel),
                3,
            );
            let picture = gtk::Picture::builder()
                .paintable(&texture)
                .content_fit(gtk::ContentFit::Fill)
                .width_request(36)
                .height_request(36)
                .build();
            let overlay = gtk::Overlay::builder().child(&picture).build();
            if selected {
                let check = gtk::Image::from_icon_name("object-select-symbolic");
                check.add_css_class("osd");
                check.set_halign(gtk::Align::Center);
                check.set_valign(gtk::Align::Center);
                overlay.add_overlay(&check);
            }
            overlay.upcast()
        }
        None => gtk::Image::builder()
            .icon_name(if selected {
                "object-select-symbolic"
            } else {
                "edit-clear-symbolic"
            })
            .width_request(36)
            .height_request(36)
            .build()
            .upcast(),
    };

    gtk::Button::builder()
        .child(&child)
        .css_classes(["circular", "flat"])
        .overflow(gtk::Overflow::Hidden)
        .build()
}

/// Fills `flow` with one button per swatch; `on_pick` gets the chosen id.
fn fill_swatches(
    flow: &gtk::FlowBox,
    swatches: &[model::ColorSwatch],
    none_id: Option<i32>,
    selected: i32,
    on_pick: impl Fn(i32) + Clone + 'static,
) {
    flow.remove_all();
    let add = |rgb: Option<u32>, id: i32| {
        let button = swatch_button(rgb, id == selected);
        let on_pick = on_pick.clone();
        button.connect_clicked(move |_| on_pick(id));
        flow.append(&button);
    };
    if let Some(none_id) = none_id {
        add(None, none_id);
    }
    for swatch in swatches {
        add(Some(swatch.rgb), swatch.id);
    }
}

fn swatch_flow() -> gtk::FlowBox {
    gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(12)
        .min_children_per_line(4)
        .column_spacing(6)
        .row_spacing(6)
        .margin_top(6)
        .margin_bottom(6)
        .build()
}

pub(crate) fn own_profile_page(nav: &Nav) -> adw::NavigationPage {
    let (page, header, prefs) = super::prefs_page(&gettext("Edit Profile"));
    let me = nav.session().me_();
    let client_id = nav.client_id();

    // Photo.
    let photo_group = adw::PreferencesGroup::new();
    let avatar = ui::Avatar::new();
    avatar.set_size(96);
    avatar.set_item(Some(me.clone().upcast()));
    avatar.set_halign(gtk::Align::Center);
    let set_photo = gtk::Button::builder()
        .label(gettext("Set New Photo"))
        .halign(gtk::Align::Center)
        .css_classes(["pill"])
        .build();
    let photo_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    photo_box.append(&avatar);
    photo_box.append(&super::status_badge_for_user(&me, &page));
    photo_box.append(&set_photo);
    photo_group.add(&photo_box);
    prefs.add(&photo_group);
    prefs.add(&super::own_account_group(nav, &page));
    set_photo.connect_clicked(clone!(
        #[strong]
        nav,
        move |_| {
            let nav = nav.clone();
            utils::spawn(async move {
                let Some(path) = super::choose_image(&nav).await else {
                    return;
                };
                let result =
                    tdlib::functions::set_profile_photo(super::input_photo(path), false, client_id)
                        .await;
                match result {
                    Ok(()) => nav.toast(&gettext("Photo updated")),
                    Err(e) => nav.error(&e),
                }
            });
        }
    ));

    // Name, bio and username.
    let about = super::group(&prefs, "");
    let first_name = adw::EntryRow::builder()
        .title(gettext("First Name"))
        .text(me.first_name())
        .max_length(64)
        .build();
    let last_name = adw::EntryRow::builder()
        .title(gettext("Last Name"))
        .text(me.last_name())
        .max_length(64)
        .build();
    let bio = adw::EntryRow::builder()
        .title(gettext("Bio"))
        .max_length(140)
        .build();
    let username = adw::EntryRow::builder()
        .title(gettext("Username"))
        .text(me.username())
        .max_length(32)
        .build();
    about.add(&first_name);
    about.add(&last_name);
    about.add(&bio);
    about.add(&username);

    // Birthdate; the year is optional.
    let birthday_group = super::group(&prefs, "");
    let birthday = adw::ExpanderRow::builder()
        .title(gettext("Birthday"))
        .show_enable_switch(true)
        .enable_expansion(false)
        .build();
    let day = adw::SpinRow::with_range(1.0, 31.0, 1.0);
    day.set_title(&gettext("Day"));
    let months = helpers::month_names();
    let month_names: Vec<&str> = months.iter().map(String::as_str).collect();
    let month = adw::ComboRow::builder()
        .title(gettext("Month"))
        .model(&gtk::StringList::new(&month_names))
        .build();
    let show_year = adw::SwitchRow::builder().title(gettext("Show Year")).build();
    let year = adw::SpinRow::with_range(1900.0, 2100.0, 1.0);
    year.set_title(&gettext("Year"));
    year.set_value(2000.0);
    show_year
        .bind_property("active", &year, "sensitive")
        .sync_create()
        .build();
    birthday.add_row(&day);
    birthday.add_row(&month);
    birthday.add_row(&show_year);
    birthday.add_row(&year);
    birthday_group.add(&birthday);

    // Colours. Applying one is a request of its own (Telegram Premium only),
    // and the swatches follow `updateUser`.
    let colors = super::group(&prefs, &gettext("Colours"));
    colors.set_description(Some(&gettext(
        "Changing colours requires Telegram Premium.",
    )));
    let name_color = adw::PreferencesRow::builder()
        .title(gettext("Name Colour"))
        .activatable(false)
        .build();
    let name_flow = swatch_flow();
    let name_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(9)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    name_box.append(
        &gtk::Label::builder()
            .label(gettext("Name Colour"))
            .xalign(0.0)
            .build(),
    );
    name_box.append(&name_flow);
    name_color.set_child(Some(&name_box));
    colors.add(&name_color);

    let profile_color = adw::PreferencesRow::builder()
        .title(gettext("Profile Colour"))
        .activatable(false)
        .build();
    let profile_flow = swatch_flow();
    let profile_box = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_top(9)
        .margin_bottom(6)
        .margin_start(12)
        .margin_end(12)
        .build();
    profile_box.append(
        &gtk::Label::builder()
            .label(gettext("Profile Colour"))
            .xalign(0.0)
            .build(),
    );
    profile_box.append(&profile_flow);
    profile_color.set_child(Some(&profile_box));
    colors.add(&profile_color);

    let refresh_colors = std::rc::Rc::new(clone!(
        #[strong]
        nav,
        #[strong]
        me,
        #[weak]
        name_flow,
        #[weak]
        profile_flow,
        move || {
            let dark = adw::StyleManager::default().is_dark();
            let (accent, profile) = {
                let table = nav.session().accent_colors();
                (table.accent_swatches(dark), table.profile_swatches(dark))
            };
            fill_swatches(
                &name_flow,
                &accent,
                None,
                me.accent_color_id(),
                clone!(
                    #[strong]
                    nav,
                    move |id| {
                        let client_id = nav.client_id();
                        nav.run(async move {
                            tdlib::functions::set_accent_color(id, 0, client_id).await
                        });
                    }
                ),
            );
            fill_swatches(
                &profile_flow,
                &profile,
                Some(-1),
                me.profile_accent_color_id(),
                clone!(
                    #[strong]
                    nav,
                    move |id| {
                        let client_id = nav.client_id();
                        nav.run(async move {
                            tdlib::functions::set_profile_accent_color(id, 0, client_id).await
                        });
                    }
                ),
            );
        }
    ));
    refresh_colors();
    for property in ["accent-color-id", "profile-accent-color-id"] {
        let refresh = refresh_colors.clone();
        super::watch_property(&page, &me, property, move || refresh());
    }

    // Bio and birthdate come with the full info; saving is enabled once the
    // starting state is known.
    let save = super::header_action_button(&gettext("Save"));
    save.set_sensitive(false);
    header.pack_end(&save);

    let read_form = clone!(
        #[strong]
        first_name,
        #[strong]
        last_name,
        #[strong]
        bio,
        #[strong]
        username,
        #[strong]
        birthday,
        #[strong]
        day,
        #[strong]
        month,
        #[strong]
        show_year,
        #[strong]
        year,
        move || {
            ProfileForm {
                first_name: first_name.text().trim().to_owned(),
                last_name: last_name.text().trim().to_owned(),
                bio: bio.text().trim().to_owned(),
                username: username.text().trim().trim_start_matches('@').to_owned(),
                birthdate: birthday
                    .enables_expansion()
                    .then(|| tdlib::types::Birthdate {
                        day: day.value() as i32,
                        month: month.selected() as i32 + 1,
                        year: if show_year.is_active() {
                            year.value() as i32
                        } else {
                            0
                        },
                    }),
            }
        }
    );

    utils::spawn(clone!(
        #[strong]
        nav,
        #[strong]
        me,
        #[weak]
        save,
        async move {
            let info = match me.load_full_info().await {
                Ok(info) => info,
                Err(e) => {
                    nav.error(&e);
                    return;
                }
            };
            bio.set_text(&info.bio.map(|bio| bio.text).unwrap_or_default());
            if let Some(birthdate) = info.birthdate {
                birthday.set_enable_expansion(true);
                day.set_value(f64::from(birthdate.day));
                month.set_selected((birthdate.month - 1).clamp(0, 11) as u32);
                show_year.set_active(birthdate.year > 0);
                if birthdate.year > 0 {
                    year.set_value(f64::from(birthdate.year));
                }
            }

            let initial = read_form();
            save.set_sensitive(true);
            save.connect_clicked(clone!(
                #[strong]
                nav,
                move |save| {
                    let form = read_form();
                    if form.first_name.is_empty() {
                        nav.toast(&gettext("Enter a first name."));
                        return;
                    }
                    if let Err(error) = helpers::validate_username(&form.username) {
                        nav.toast(&error.message());
                        return;
                    }
                    if let Some(birthdate) = &form.birthdate
                        && !helpers::is_valid_birthdate(
                            birthdate.day,
                            birthdate.month,
                            birthdate.year,
                        )
                    {
                        nav.toast(&gettext("This date does not exist."));
                        return;
                    }

                    let changes = profile_changes(&initial, &form);
                    let nav = nav.clone();
                    save.set_sensitive(false);
                    utils::spawn(clone!(
                        #[weak]
                        save,
                        async move {
                            let client_id = nav.client_id();
                            for change in changes {
                                if let Err(e) = apply(change, client_id).await {
                                    nav.error(&e);
                                    save.set_sensitive(true);
                                    return;
                                }
                            }
                            nav.toast(&gettext("Profile saved"));
                            save.set_sensitive(true);
                            nav.pop_or_close();
                        }
                    ));
                }
            ));
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> ProfileForm {
        ProfileForm {
            first_name: "Ann".into(),
            last_name: "Lee".into(),
            bio: String::new(),
            username: "annlee".into(),
            birthdate: None,
        }
    }

    #[test]
    fn unchanged_profile_sends_nothing() {
        assert!(profile_changes(&form(), &form()).is_empty());
    }

    #[test]
    fn name_parts_are_sent_together() {
        let mut new = form();
        new.last_name = "Li".into();
        assert_eq!(
            profile_changes(&form(), &new),
            vec![ProfileChange::Name("Ann".into(), "Li".into())]
        );
    }

    #[test]
    fn birthdate_can_be_set_and_removed() {
        let date = tdlib::types::Birthdate {
            day: 14,
            month: 3,
            year: 0,
        };
        let mut with_date = form();
        with_date.birthdate = Some(date.clone());
        assert_eq!(
            profile_changes(&form(), &with_date),
            vec![ProfileChange::Birthdate(Some(date))]
        );
        assert_eq!(
            profile_changes(&with_date, &form()),
            vec![ProfileChange::Birthdate(None)]
        );
    }
}
