//! Images and attached files of an Instant View page (also used by the
//! payment form for the product photo).
//!
//! Pictures request their file when they are mapped, never at construction.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gio;
use gtk::glib;

use super::super::profile;
use crate::model;
use crate::utils;

/// Width, in pixels, the reader lays pictures out for.
pub(crate) const CONTENT_WIDTH: i32 = 640;

/// The displayed size of a `width`×`height` image inside `max_width`.
pub(crate) fn fit_size(width: i32, height: i32, max_width: i32) -> (i32, i32) {
    if width <= 0 || height <= 0 {
        return (max_width, max_width * 9 / 16);
    }
    let shown_width = width.min(max_width).max(1);
    let shown_height = (shown_width as i64 * height as i64 / width as i64).max(1) as i32;
    // Very tall images (infographics) would otherwise take several screens.
    (shown_width, shown_height.min(max_width * 3))
}

/// The smallest size that still covers `shown_width` on a HiDPI screen.
pub(crate) fn pick_photo_size(
    sizes: &[tdlib::types::PhotoSize],
    shown_width: i32,
) -> Option<&tdlib::types::PhotoSize> {
    let wanted = shown_width * 2;
    sizes
        .iter()
        .filter(|size| size.width >= wanted)
        .min_by_key(|size| size.width)
        .or_else(|| sizes.iter().max_by_key(|size| size.width))
}

/// A picture showing `file` (downloaded and decoded once mapped), with the
/// minithumbnail as placeholder. `width`/`height` are the image's own size.
pub(crate) fn file_picture(
    session: &model::ClientStateSession,
    file: Option<tdlib::types::File>,
    minithumbnail: Option<&tdlib::types::Minithumbnail>,
    width: i32,
    height: i32,
    max_width: i32,
) -> gtk::Picture {
    let (shown_width, shown_height) = fit_size(width, height, max_width);
    let picture = gtk::Picture::builder()
        .can_shrink(true)
        .content_fit(gtk::ContentFit::Contain)
        .height_request(shown_height)
        .hexpand(true)
        .build();
    picture.add_css_class("iv-picture");
    if let Some(texture) = minithumbnail.and_then(profile::minithumbnail_texture) {
        picture.set_paintable(Some(&texture));
    }
    let Some(file) = file else {
        return picture;
    };

    let started = Rc::new(Cell::new(false));
    let session = session.downgrade();
    picture.connect_map(move |picture| {
        if started.replace(true) {
            return;
        }
        let Some(session) = session.upgrade() else {
            return;
        };
        let file = file.clone();
        let started = started.clone();
        utils::spawn(clone!(
            #[weak]
            picture,
            async move {
                let max_size = Some((shown_width.max(shown_height) as u32) * 2);
                match profile::load_texture(&session, &file, max_size).await {
                    Some(texture) => picture.set_paintable(Some(&texture)),
                    // Let the next map retry a failed download.
                    None => started.set(false),
                }
            }
        ));
    });
    picture
}

/// A picture of a TDLib photo.
pub(crate) fn photo_picture(
    session: &model::ClientStateSession,
    photo: &tdlib::types::Photo,
    max_width: i32,
) -> gtk::Picture {
    let largest = photo.sizes.iter().max_by_key(|size| size.width);
    let (width, height) = largest.map_or((0, 0), |size| (size.width, size.height));
    let (shown_width, _) = fit_size(width, height, max_width);
    let file = pick_photo_size(&photo.sizes, shown_width).map(|size| size.photo.clone());
    file_picture(
        session,
        file,
        photo.minithumbnail.as_ref(),
        width,
        height,
        max_width,
    )
}

/// Whether the image decoder can read a thumbnail of this format.
fn is_still_image(format: &tdlib::enums::ThumbnailFormat) -> bool {
    use tdlib::enums::ThumbnailFormat::*;
    match format {
        Jpeg | Png | Webp => true,
        Gif | Mpeg4 | Tgs | Webm => false,
    }
}

/// The file of a thumbnail the decoder can read.
pub(crate) fn still_thumbnail(
    thumbnail: Option<&tdlib::types::Thumbnail>,
) -> Option<tdlib::types::File> {
    thumbnail
        .filter(|thumbnail| is_still_image(&thumbnail.format))
        .map(|thumbnail| thumbnail.file.clone())
}

/// A button that downloads `file` and opens it with the default application.
pub(crate) fn open_file_button(
    session: &model::ClientStateSession,
    file: &tdlib::types::File,
    label: &str,
    icon_name: &str,
) -> gtk::Button {
    let content = adw::ButtonContent::builder()
        .label(label)
        .icon_name(icon_name)
        .build();
    let button = gtk::Button::builder()
        .child(&content)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .build();
    button.add_css_class("pill");
    let session = session.downgrade();
    let file = file.clone();
    button.connect_clicked(move |button| {
        let Some(session) = session.upgrade() else {
            return;
        };
        let file = file.clone();
        button.set_sensitive(false);
        utils::spawn(clone!(
            #[weak]
            button,
            async move {
                let path = if file.local.is_downloading_completed {
                    Some(file.local.path.clone())
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => Some(file.local.path),
                        Err(e) => {
                            log::warn!("Failed to download a file: {e:?}");
                            utils::show_toast(&button, gettext("Download failed"));
                            None
                        }
                    }
                };
                button.set_sensitive(true);
                let Some(path) = path.filter(|path| !path.is_empty()) else {
                    return;
                };
                let window = button.root().and_downcast::<gtk::Window>();
                gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
                    window.as_ref(),
                    gio::Cancellable::NONE,
                    move |result| {
                        if let Err(e) = result {
                            log::warn!("Failed to open {path}: {e}");
                        }
                    },
                );
            }
        ));
    });
    button
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(width: i32, id: i32) -> tdlib::types::PhotoSize {
        tdlib::types::PhotoSize {
            r#type: String::new(),
            photo: tdlib::types::File {
                id,
                ..Default::default()
            },
            width,
            height: width,
            progressive_sizes: vec![],
        }
    }

    #[test]
    fn images_shrink_to_the_column_and_keep_their_ratio() {
        assert_eq!(fit_size(1280, 640, 640), (640, 320));
        assert_eq!(fit_size(300, 150, 640), (300, 150));
        // Unknown size: a 16:9 placeholder.
        assert_eq!(fit_size(0, 0, 640), (640, 360));
        // Capped height for very tall images.
        assert_eq!(fit_size(640, 64000, 640), (640, 1920));
    }

    #[test]
    fn the_smallest_sufficient_photo_size_is_used() {
        let sizes = [size(90, 1), size(320, 2), size(800, 3), size(1280, 4)];
        assert_eq!(pick_photo_size(&sizes, 320).unwrap().photo.id, 3);
        assert_eq!(pick_photo_size(&sizes, 640).unwrap().photo.id, 4);
        // Nothing is large enough: the largest.
        assert_eq!(pick_photo_size(&sizes, 2000).unwrap().photo.id, 4);
        assert!(pick_photo_size(&[], 100).is_none());
    }
}
