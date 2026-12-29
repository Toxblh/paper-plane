//! Still-image loader shared by the card-style content widgets (link
//! previews, games, invoices, stories, paid media).
//!
//! The owning widget forwards its `map`/`unmap` to the loader, so an off-screen
//! row decodes and downloads nothing (see `AGENTS.md`).

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;

use crate::model;
use crate::utils;
use crate::utils::texture_cache;
use crate::utils::texture_cache::Pool;
use crate::utils::texture_cache::TextureKey;

/// What a card shows as its picture: an inline blurry placeholder and/or a
/// file to download, with the natural size when TDLib knows it.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct ThumbSource {
    pub(super) minithumbnail: Option<tdlib::types::Minithumbnail>,
    pub(super) file: Option<tdlib::types::File>,
    pub(super) width: i32,
    pub(super) height: i32,
}

impl ThumbSource {
    pub(super) fn is_empty(&self) -> bool {
        self.minithumbnail.is_none() && self.file.is_none()
    }

    /// The smallest size of `photo` that is at least `target` pixels wide (the
    /// largest one when none is).
    pub(super) fn from_photo(photo: &tdlib::types::Photo, target: i32) -> Self {
        Self::from_sizes(photo.minithumbnail.clone(), &photo.sizes, target)
    }

    pub(super) fn from_chat_photo(photo: &tdlib::types::ChatPhoto, target: i32) -> Self {
        Self::from_sizes(photo.minithumbnail.clone(), &photo.sizes, target)
    }

    fn from_sizes(
        minithumbnail: Option<tdlib::types::Minithumbnail>,
        sizes: &[tdlib::types::PhotoSize],
        target: i32,
    ) -> Self {
        let size = pick_photo_size(sizes, target);
        Self {
            minithumbnail,
            file: size.map(|size| size.photo.clone()),
            width: size.map(|size| size.width).unwrap_or_default(),
            height: size.map(|size| size.height).unwrap_or_default(),
        }
    }

    /// A media thumbnail; animated formats (MPEG4, TGS, WEBM) are skipped, the
    /// minithumbnail then stands in.
    pub(super) fn from_thumbnail(
        minithumbnail: Option<tdlib::types::Minithumbnail>,
        thumbnail: Option<&tdlib::types::Thumbnail>,
        width: i32,
        height: i32,
    ) -> Self {
        use tdlib::enums::ThumbnailFormat::*;

        let thumbnail = thumbnail.filter(|thumbnail| match thumbnail.format {
            Jpeg | Png | Webp | Gif => true,
            Mpeg4 | Tgs | Webm => false,
        });
        Self {
            minithumbnail,
            file: thumbnail.map(|thumbnail| thumbnail.file.clone()),
            width: if width > 0 {
                width
            } else {
                thumbnail.map(|t| t.width).unwrap_or_default()
            },
            height: if height > 0 {
                height
            } else {
                thumbnail.map(|t| t.height).unwrap_or_default()
            },
        }
    }
}

/// Index-free size choice, separated from TDLib files for testing: the first
/// (smallest) width that reaches `target`, else the widest.
pub(super) fn pick_size_index(widths: &[i32], target: i32) -> Option<usize> {
    widths
        .iter()
        .enumerate()
        .filter(|(_, width)| **width >= target)
        .min_by_key(|(_, width)| **width)
        .or_else(|| widths.iter().enumerate().max_by_key(|(_, width)| **width))
        .map(|(index, _)| index)
}

fn pick_photo_size(
    sizes: &[tdlib::types::PhotoSize],
    target: i32,
) -> Option<&tdlib::types::PhotoSize> {
    let widths = sizes.iter().map(|size| size.width).collect::<Vec<_>>();
    pick_size_index(&widths, target).map(|index| &sizes[index])
}

pub(super) fn minithumbnail_texture(
    minithumbnail: &tdlib::types::Minithumbnail,
) -> Option<gdk::Texture> {
    texture_cache::minithumbnail(minithumbnail)
}

/// Files up to this size are fetched ahead of full pictures: they are the
/// thumbnails a card cannot do without and cost next to nothing.
const SMALL_FILE_BYTES: i64 = 64 * 1024;

/// The TDLib download priority of a picture a mapped card shows.
pub(super) fn visible_priority(file: &tdlib::types::File) -> i32 {
    let size = if file.size > 0 {
        file.size
    } else {
        file.expected_size
    };
    if size > 0 && size <= SMALL_FILE_BYTES {
        model::ClientStateSession::PRIORITY_THUMBNAIL
    } else {
        model::ClientStateSession::PRIORITY_VISIBLE
    }
}

#[derive(Debug)]
struct Request {
    picture: glib::WeakRef<gtk::Picture>,
    source: ThumbSource,
    session: glib::WeakRef<model::ClientStateSession>,
    /// The full image (not just the placeholder) is in place.
    done: bool,
}

#[derive(Debug, Default)]
struct State {
    generation: Cell<u64>,
    mapped: Cell<bool>,
    request: RefCell<Option<Request>>,
    /// Keeps the file wanted while its download is in flight; dropped on
    /// unmap, which lets a still-queued download be cancelled.
    hold: RefCell<Option<utils::Defer>>,
}

/// Loads one picture for one `gtk::Picture`, gated on the owner being mapped.
#[derive(Debug, Default)]
pub(super) struct ThumbLoader(Rc<State>);

impl ThumbLoader {
    /// Retargets the loader. A source equal to the current one keeps what is
    /// already shown, so content updates that leave the picture alone do not
    /// flicker.
    pub(super) fn set(
        &self,
        picture: &gtk::Picture,
        source: ThumbSource,
        session: &model::ClientStateSession,
    ) {
        let state = &self.0;
        {
            let request = state.request.borrow();
            if let Some(request) = request.as_ref()
                && request.source == source
                && request.picture.upgrade().as_ref() == Some(picture)
            {
                return;
            }
        }
        state.generation.set(state.generation.get().wrapping_add(1));
        state.hold.take();
        picture.set_paintable(gdk::Paintable::NONE);
        state.request.replace(Some(Request {
            picture: picture.downgrade(),
            source,
            session: session.downgrade(),
            done: false,
        }));
        self.start();
    }

    pub(super) fn clear(&self) {
        let state = &self.0;
        state.generation.set(state.generation.get().wrapping_add(1));
        state.hold.take();
        if let Some(request) = state.request.take()
            && let Some(picture) = request.picture.upgrade()
        {
            picture.set_paintable(gdk::Paintable::NONE);
        }
    }

    pub(super) fn map(&self) {
        self.0.mapped.set(true);
        self.start();
    }

    pub(super) fn unmap(&self) {
        let state = &self.0;
        state.mapped.set(false);
        // Invalidates whatever is in flight; `map` starts over.
        state.generation.set(state.generation.get().wrapping_add(1));
        state.hold.take();
    }

    fn start(&self) {
        let state = &self.0;
        if !state.mapped.get() {
            return;
        }
        let (picture, source, session) = {
            let request = state.request.borrow();
            let Some(request) = request.as_ref().filter(|request| !request.done) else {
                return;
            };
            let (Some(picture), Some(session)) =
                (request.picture.upgrade(), request.session.upgrade())
            else {
                return;
            };
            (picture, request.source.clone(), session)
        };

        let Some(file) = source.file else {
            if picture.paintable().is_none()
                && let Some(texture) = source
                    .minithumbnail
                    .as_ref()
                    .and_then(minithumbnail_texture)
            {
                picture.set_paintable(Some(&texture));
            }
            return;
        };

        // Decoded for the most the window can show of it, never the whole
        // file: a 1280 px preview on a 720 px wide screen is a 720 px texture.
        let target = texture_cache::fit_in_viewport(&picture, (source.width, source.height));
        let key = TextureKey::new(session.client_().id(), file.id, target);
        if let Some(texture) = texture_cache::cached(Pool::Media, &key) {
            // Decoded before: no placeholder frame, no decode.
            if let Some(request) = state.request.borrow_mut().as_mut() {
                request.done = true;
            }
            picture.set_paintable(Some(&texture));
            return;
        }

        if picture.paintable().is_none()
            && let Some(texture) = source
                .minithumbnail
                .as_ref()
                .and_then(minithumbnail_texture)
        {
            picture.set_paintable(Some(&texture));
        }

        let generation = state.generation.get();
        let weak_state = Rc::downgrade(state);
        let needs_download = !file.local.is_downloading_completed;
        // Taken before the task starts, so an unmap that comes first drops it.
        state
            .hold
            .replace(needs_download.then(|| session.hold_download(file.id)));
        utils::spawn(async move {
            let is_current = || {
                weak_state
                    .upgrade()
                    .filter(|state| state.mapped.get() && state.generation.get() == generation)
            };
            let path = if needs_download {
                let result = session
                    .download_held_file(file.id, visible_priority(&file))
                    .await;
                let Some(state) = is_current() else {
                    // Unmapped or retargeted meanwhile; the request may have
                    // been cancelled on purpose.
                    return;
                };
                state.hold.take();
                match result {
                    Ok(file) if file.local.is_downloading_completed => file.local.path,
                    Ok(_) => return,
                    Err(e) => {
                        log::warn!("Failed to download a preview image: {e:?}");
                        return;
                    }
                }
            } else {
                file.local.path
            };
            if is_current().is_none() {
                return;
            }
            let Some(texture) = texture_cache::load(Pool::Media, key, path).await else {
                return;
            };
            let Some(state) = is_current() else {
                return;
            };
            // The borrow ends before the picture is touched.
            let picture = state.request.borrow_mut().as_mut().and_then(|request| {
                request.done = true;
                request.picture.upgrade()
            });
            if let Some(picture) = picture {
                picture.set_paintable(Some(&texture));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::pick_size_index;

    #[test]
    fn picks_the_smallest_size_that_fits() {
        assert_eq!(pick_size_index(&[90, 320, 800, 1280], 300), Some(1));
        assert_eq!(pick_size_index(&[90, 320, 800, 1280], 320), Some(1));
        assert_eq!(pick_size_index(&[90, 320], 600), Some(1));
        assert_eq!(pick_size_index(&[1280, 90, 320], 100), Some(2));
        assert_eq!(pick_size_index(&[], 100), None);
    }
}
