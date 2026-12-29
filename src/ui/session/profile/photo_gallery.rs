//! Profile photo gallery: a carousel over the photos of a user, or over the
//! photo history of a group or channel.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::Nav;
use crate::model;
use crate::ui;
use crate::utils;

/// A page of the carousel: its picture, the photo it shows and whether the
/// full-size image was already requested.
type Entry = (gtk::Picture, tdlib::types::ChatPhoto, Cell<bool>);

/// Number of photos requested; `getUserProfilePhotos` allows up to 100.
const PHOTO_LIMIT: i32 = 100;

/// Adds `photo` unless a photo with the same identifier is already listed.
fn push_unique(photos: &mut Vec<tdlib::types::ChatPhoto>, photo: tdlib::types::ChatPhoto) {
    if !photos.iter().any(|known| known.id == photo.id) {
        photos.push(photo);
    }
}

/// A profile photo as the plain photo the media viewer shows.
pub(crate) fn viewer_photo(photo: &tdlib::types::ChatPhoto) -> tdlib::types::Photo {
    tdlib::types::Photo {
        has_stickers: false,
        minithumbnail: photo.minithumbnail.clone(),
        sizes: photo.sizes.clone(),
    }
}

/// The page to show after the page at `removed` of `len` pages was removed;
/// `None` when it was the last photo.
pub(crate) fn index_after_removal(removed: usize, len: usize) -> Option<usize> {
    (len > 1).then(|| removed.min(len - 2))
}

/// The photos of the chat, newest first.
async fn load_photos(
    nav: &Nav,
    chat: &model::Chat,
) -> Result<Vec<tdlib::types::ChatPhoto>, tdlib::types::Error> {
    let client_id = nav.client_id();
    let mut photos = Vec::new();

    match chat.chat_type() {
        model::ChatType::Private(_) | model::ChatType::Secret(_) => {
            let user = match chat.chat_type() {
                model::ChatType::Secret(secret) => secret.user_(),
                model::ChatType::Private(user) => user,
                model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => unreachable!(),
            };
            // The personal and public photos are not part of the photo list.
            let info = user.load_full_info().await?;
            for photo in [info.personal_photo, info.photo, info.public_photo]
                .into_iter()
                .flatten()
            {
                push_unique(&mut photos, photo);
            }
            let tdlib::enums::ChatPhotos::ChatPhotos(list) =
                tdlib::functions::get_user_profile_photos(user.id(), 0, PHOTO_LIMIT, client_id)
                    .await?;
            for photo in list.photos {
                push_unique(&mut photos, photo);
            }
        }
        model::ChatType::BasicGroup(_) | model::ChatType::Supergroup(_) => {
            let current = match chat.chat_type() {
                model::ChatType::BasicGroup(group) => group.load_full_info(client_id).await?.photo,
                model::ChatType::Supergroup(group) => group.load_full_info(client_id).await?.photo,
                model::ChatType::Private(_) | model::ChatType::Secret(_) => unreachable!(),
            };
            if let Some(photo) = current {
                push_unique(&mut photos, photo);
            }
            // Earlier photos survive as "photo changed" service messages.
            let history = tdlib::functions::search_chat_messages(
                chat.id(),
                None,
                String::new(),
                None,
                0,
                0,
                PHOTO_LIMIT,
                Some(tdlib::enums::SearchMessagesFilter::ChatPhoto),
                client_id,
            )
            .await;
            match history {
                Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => {
                    for message in found.messages {
                        if let tdlib::enums::MessageContent::MessageChatChangePhoto(data) =
                            message.content
                        {
                            push_unique(&mut photos, data.photo);
                        }
                    }
                }
                // The current photo is still worth showing without the history.
                Err(e) => log::warn!("Failed to load the chat photo history: {e:?}"),
            }
        }
    }

    Ok(photos)
}

pub(crate) fn photo_gallery_page(nav: &Nav, chat: &model::Chat) -> adw::NavigationPage {
    let carousel = adw::Carousel::builder().vexpand(true).hexpand(true).build();
    let dots = adw::CarouselIndicatorDots::builder()
        .carousel(&carousel)
        .build();
    let counter = gtk::Label::builder().css_classes(["dim-label"]).build();

    let gallery = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    gallery.append(&carousel);
    gallery.append(&dots);

    let stack = gtk::Stack::new();
    let spinner = adw::Spinner::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(32)
        .height_request(32)
        .build();
    stack.add_named(&spinner, Some("loading"));
    stack.add_named(&gallery, Some("gallery"));
    stack.add_named(
        &super::placeholder("camera-photo-symbolic", &gettext("No Photos")),
        Some("empty"),
    );

    let (page, header) = super::page(&gettext("Photos"), &stack);
    header.set_title_widget(Some(&counter));

    // Pictures and the photo each one shows; a photo is only downloaded once
    // its page is the current one or a neighbour.
    let entries: Rc<RefCell<Vec<Entry>>> = Default::default();
    let load_around = Rc::new(clone!(
        #[strong]
        entries,
        #[strong]
        nav,
        #[weak]
        counter,
        move |index: u32| {
            let entries = entries.borrow();
            counter.set_label(&format!("{} / {}", index + 1, entries.len()));
            let first = index.saturating_sub(1) as usize;
            for (picture, photo, requested) in entries.iter().skip(first).take(3) {
                if requested.replace(true) {
                    continue;
                }
                let Some(size) = photo.sizes.last() else {
                    continue;
                };
                let file = size.photo.clone();
                let session = nav.session().clone();
                utils::spawn(clone!(
                    #[weak]
                    picture,
                    async move {
                        if let Some(texture) = super::load_texture(&session, &file, None).await {
                            picture.set_paintable(Some(&texture));
                        }
                    }
                ));
            }
        }
    ));
    carousel.connect_page_changed(clone!(
        #[strong]
        load_around,
        move |_, index| load_around(index)
    ));

    // The full viewer (zoom, save, copy) lives in the main window, below
    // the profile, so opening it closes the profile.
    let open_viewer = Rc::new(clone!(
        #[strong]
        entries,
        #[strong]
        nav,
        #[weak]
        carousel,
        move || {
            let photos: Vec<_> = entries
                .borrow()
                .iter()
                .map(|(_, photo, _)| viewer_photo(photo))
                .collect();
            if photos.is_empty() {
                return;
            }
            let index = carousel.position().round() as usize;
            let window = nav
                .ui_session()
                .and_then(|session| session.root())
                .and_downcast::<ui::Window>();
            let Some(window) = window else {
                return;
            };
            nav.close();
            window.open_photo_viewer(photos, index);
        }
    ));
    let view_button = gtk::Button::builder()
        .icon_name("view-fullscreen-symbolic")
        .tooltip_text(gettext("Open in Viewer"))
        .visible(false)
        .build();
    view_button.connect_clicked(clone!(
        #[strong]
        open_viewer,
        move |_| open_viewer()
    ));
    header.pack_end(&view_button);

    // Only the own profile photos can be deleted (`deleteProfilePhoto`).
    let is_own_profile = matches!(chat.chat_type(), model::ChatType::Private(user)
        if user.id() == nav.session().me_().id());
    let delete_button = gtk::Button::builder()
        .icon_name("user-trash-symbolic")
        .tooltip_text(gettext("Delete Photo"))
        .visible(false)
        .build();
    header.pack_end(&delete_button);
    delete_button.connect_clicked(clone!(
        #[strong]
        entries,
        #[strong]
        nav,
        #[strong]
        load_around,
        #[weak]
        carousel,
        #[weak]
        stack,
        #[weak]
        view_button,
        move |delete_button| {
            let index = carousel.position().round() as usize;
            let Some(photo_id) = entries.borrow().get(index).map(|(_, photo, _)| photo.id) else {
                return;
            };
            let (entries, nav, load_around) = (entries.clone(), nav.clone(), load_around.clone());
            delete_button.set_sensitive(false);
            utils::spawn(clone!(
                #[weak]
                delete_button,
                async move {
                    let confirmed = super::confirm(
                        &nav,
                        &gettext("Delete This Photo?"),
                        &gettext("The photo is removed from your profile."),
                        &gettext("_Delete"),
                    )
                    .await;
                    if confirmed {
                        match tdlib::functions::delete_profile_photo(photo_id, nav.client_id())
                            .await
                        {
                            Ok(()) => {
                                // The pages may have changed while waiting.
                                let position = entries
                                    .borrow()
                                    .iter()
                                    .position(|(_, photo, _)| photo.id == photo_id);
                                if let Some(position) = position {
                                    let len = entries.borrow().len();
                                    let (picture, _, _) = entries.borrow_mut().remove(position);
                                    carousel.remove(&picture);
                                    match index_after_removal(position, len) {
                                        Some(next) => load_around(next as u32),
                                        None => {
                                            stack.set_visible_child_name("empty");
                                            delete_button.set_visible(false);
                                            view_button.set_visible(false);
                                        }
                                    }
                                }
                                nav.toast(&gettext("Photo deleted"));
                            }
                            Err(e) => nav.error(&e),
                        }
                    }
                    delete_button.set_sensitive(true);
                }
            ));
        }
    ));

    let chat = chat.clone();
    let nav = nav.clone();
    utils::spawn(clone!(
        #[weak]
        stack,
        #[weak]
        carousel,
        #[weak]
        view_button,
        #[weak]
        delete_button,
        async move {
            let photos = match load_photos(&nav, &chat).await {
                Ok(photos) => photos,
                Err(e) => {
                    nav.error(&e);
                    Vec::new()
                }
            };
            if photos.is_empty() {
                stack.set_visible_child_name("empty");
                return;
            }

            view_button.set_visible(true);
            delete_button.set_visible(is_own_profile);

            for photo in photos {
                let picture = gtk::Picture::builder()
                    .content_fit(gtk::ContentFit::Contain)
                    .hexpand(true)
                    .vexpand(true)
                    .build();
                // A tap opens the photo in the viewer; the carousel keeps
                // its own swipe.
                let click = gtk::GestureClick::new();
                click.connect_released(clone!(
                    #[strong]
                    open_viewer,
                    move |gesture, _, _, _| {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        open_viewer();
                    }
                ));
                picture.add_controller(click);
                if let Some(texture) = photo
                    .minithumbnail
                    .as_ref()
                    .and_then(super::minithumbnail_texture)
                {
                    picture.set_paintable(Some(&texture));
                }
                carousel.append(&picture);
                entries
                    .borrow_mut()
                    .push((picture, photo, Cell::new(false)));
            }
            stack.set_visible_child_name("gallery");
            load_around(0);
        }
    ));

    page
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(id: i64) -> tdlib::types::ChatPhoto {
        tdlib::types::ChatPhoto {
            id,
            added_date: 0,
            minithumbnail: None,
            sizes: vec![],
            animation: None,
            small_animation: None,
            sticker: None,
        }
    }

    #[test]
    fn removal_keeps_a_valid_page() {
        // Removing the last of three shows the new last one.
        assert_eq!(index_after_removal(2, 3), Some(1));
        // Removing the first shows what moved into its place.
        assert_eq!(index_after_removal(0, 3), Some(0));
        assert_eq!(index_after_removal(1, 3), Some(1));
        // Nothing is left after the only photo.
        assert_eq!(index_after_removal(0, 1), None);
    }

    #[test]
    fn a_profile_photo_becomes_a_viewer_photo() {
        let mut chat_photo = photo(7);
        chat_photo.minithumbnail = Some(tdlib::types::Minithumbnail {
            width: 8,
            height: 8,
            data: "AQID".into(),
        });
        let viewer = viewer_photo(&chat_photo);
        assert!(!viewer.has_stickers);
        assert_eq!(viewer.minithumbnail, chat_photo.minithumbnail);
        assert!(viewer.sizes.is_empty());
    }

    #[test]
    fn photos_are_listed_once() {
        let mut photos = Vec::new();
        push_unique(&mut photos, photo(1));
        push_unique(&mut photos, photo(2));
        push_unique(&mut photos, photo(1));
        assert_eq!(photos.iter().map(|p| p.id).collect::<Vec<_>>(), [1, 2]);
    }
}
