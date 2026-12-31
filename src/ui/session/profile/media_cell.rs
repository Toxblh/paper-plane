//! One thumbnail of the shared media grid.
//!
//! Following the list rule of `AGENTS.md`, the thumbnail is only requested
//! while the cell is mapped: `map` starts the download and decode, `unmap`
//! withdraws the demand so an off-screen cell does no work.

use std::cell::Cell;
use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use gtk::glib;

use crate::model;
use crate::utils;

/// Edge length of a grid thumbnail, in pixels.
pub(crate) const CELL_SIZE: i32 = 116;

/// The narrowest a cell gets. The grid view makes as many columns as this
/// width allows, so it also sets the column count: three columns from 360 px
/// (three cells and the grid's padding fit) up to a 432 px phone, where 100
/// gave four small ones.
const MIN_CELL_SIZE: i32 = 110;

/// Minimum and natural extent of a cell: its width on its own, or its height
/// for the width `for_size` (as high as it is wide; unknown width: the
/// defaults).
fn cell_extent(vertical: bool, for_size: i32) -> (i32, i32) {
    if vertical && for_size > 0 {
        let side = for_size.max(MIN_CELL_SIZE);
        (side, side)
    } else {
        (MIN_CELL_SIZE, CELL_SIZE)
    }
}

/// The image to show for a message and, for videos, its duration.
pub(crate) struct Thumbnail {
    pub(crate) file: Option<tdlib::types::File>,
    pub(crate) minithumbnail: Option<tdlib::types::Minithumbnail>,
    pub(crate) duration: Option<i32>,
}

/// Whether the image decoder can read a thumbnail of this format.
fn is_still_image(format: &tdlib::enums::ThumbnailFormat) -> bool {
    use tdlib::enums::ThumbnailFormat::*;
    match format {
        Jpeg | Png | Webp => true,
        Gif | Mpeg4 | Tgs | Webm => false,
    }
}

fn still_thumbnail(thumbnail: Option<tdlib::types::Thumbnail>) -> Option<tdlib::types::File> {
    thumbnail
        .filter(|thumbnail| is_still_image(&thumbnail.format))
        .map(|thumbnail| thumbnail.file)
}

/// The smallest photo size that still covers a cell on a HiDPI screen.
fn grid_photo_size(sizes: &[tdlib::types::PhotoSize]) -> Option<&tdlib::types::PhotoSize> {
    let wanted = CELL_SIZE * 2;
    sizes
        .iter()
        .find(|size| size.width >= wanted && size.height >= wanted)
        .or_else(|| sizes.last())
}

/// Picks the thumbnail of a media message; `None` for other content.
pub(crate) fn message_thumbnail(content: &tdlib::enums::MessageContent) -> Option<Thumbnail> {
    use tdlib::enums::MessageContent::*;
    match content {
        MessagePhoto(data) => Some(Thumbnail {
            file: grid_photo_size(&data.photo.sizes).map(|size| size.photo.clone()),
            minithumbnail: data.photo.minithumbnail.clone(),
            duration: None,
        }),
        MessageVideo(data) => Some(Thumbnail {
            file: data
                .cover
                .as_ref()
                .and_then(|cover| grid_photo_size(&cover.sizes))
                .map(|size| size.photo.clone())
                .or_else(|| still_thumbnail(data.video.thumbnail.clone())),
            minithumbnail: data.video.minithumbnail.clone(),
            duration: Some(data.video.duration),
        }),
        MessageAnimation(data) => Some(Thumbnail {
            file: still_thumbnail(data.animation.thumbnail.clone()),
            minithumbnail: data.animation.minithumbnail.clone(),
            duration: Some(data.animation.duration),
        }),
        MessageVideoNote(data) => Some(Thumbnail {
            file: still_thumbnail(data.video_note.thumbnail.clone()),
            minithumbnail: data.video_note.minithumbnail.clone(),
            duration: Some(data.video_note.duration),
        }),
        _ => None,
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct MediaCell {
        pub(super) message: RefCell<Option<model::Message>>,
        pub(super) picture: gtk::Picture,
        pub(super) duration: gtk::Label,
        /// True while the cell is mapped and wants its thumbnail.
        pub(super) demand: Cell<bool>,
        /// Bumped whenever the message changes, to drop stale decodes.
        pub(super) generation: Cell<u64>,
        pub(super) loaded: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaCell {
        const NAME: &'static str = "PaplProfileMediaCell";
        type Type = super::MediaCell;
        type ParentType = adw::Bin;
    }

    impl ObjectImpl for MediaCell {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            self.picture.set_content_fit(gtk::ContentFit::Cover);
            self.picture.set_can_shrink(true);

            self.duration.set_halign(gtk::Align::Start);
            self.duration.set_valign(gtk::Align::End);
            self.duration.set_margin_start(4);
            self.duration.set_margin_bottom(4);
            self.duration.add_css_class("osd");
            self.duration.add_css_class("caption");
            self.duration.set_visible(false);

            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&self.picture));
            overlay.add_overlay(&self.duration);
            overlay.set_overflow(gtk::Overflow::Hidden);

            obj.set_child(Some(&overlay));
            obj.set_overflow(gtk::Overflow::Hidden);
            // With AdwBin's layout manager in place GTK never calls the
            // `measure` below: the cell was then as small as its picture
            // can shrink (about 25 px). Without one the vfuncs of this
            // class measure and allocate.
            obj.set_layout_manager(None::<gtk::LayoutManager>);
        }
    }

    impl WidgetImpl for MediaCell {
        // A square as wide as its grid column. A fixed 116 px request made
        // three columns 366 px wide: cut on a 360 px phone.
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (minimum, natural) = cell_extent(orientation == gtk::Orientation::Vertical, for_size);
            (minimum, natural, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = self.obj().child() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            self.obj().start_loading();
        }

        fn unmap(&self) {
            self.demand.set(false);
            self.parent_unmap();
        }
    }

    impl BinImpl for MediaCell {}
}

glib::wrapper! {
    pub(crate) struct MediaCell(ObjectSubclass<imp::MediaCell>)
        @extends gtk::Widget, adw::Bin,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for MediaCell {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl MediaCell {
    pub(crate) fn set_message(&self, message: Option<&model::Message>) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        imp.loaded.set(false);
        imp.message.replace(message.cloned());
        imp.picture.set_paintable(gtk::gdk::Paintable::NONE);
        imp.duration.set_visible(false);

        let Some(thumbnail) = message.and_then(|message| message_thumbnail(&message.content().0))
        else {
            return;
        };
        if let Some(texture) = thumbnail
            .minithumbnail
            .as_ref()
            .and_then(super::minithumbnail_texture)
        {
            imp.picture.set_paintable(Some(&texture));
        }
        if let Some(duration) = thumbnail.duration {
            imp.duration.set_label(&utils::format_duration(duration));
            imp.duration.set_visible(true);
        }

        if imp.demand.get() {
            self.start_loading();
        }
    }

    /// Requests the thumbnail if the cell is on screen and still lacks it.
    fn start_loading(&self) {
        let imp = self.imp();
        if imp.loaded.get() || !imp.demand.get() {
            return;
        }
        let Some(message) = imp.message.borrow().clone() else {
            return;
        };
        let Some(file) = message_thumbnail(&message.content().0).and_then(|t| t.file) else {
            return;
        };

        let generation = imp.generation.get();
        let session = message.chat_().session_();
        let size = Some(CELL_SIZE as u32 * 2);
        // A cell that scrolls back paints its picture in this call.
        if let Some(texture) = super::cached_texture(&session, &file, size) {
            imp.picture.set_paintable(Some(&texture));
            imp.loaded.set(true);
            return;
        }
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let texture = super::load_texture(&session, &file, size).await;
                let imp = obj.imp();
                // Scrolled away or rebound while the image was loading.
                if imp.generation.get() != generation || !imp.demand.get() {
                    return;
                }
                if let Some(texture) = texture {
                    imp.picture.set_paintable(Some(&texture));
                    imp.loaded.set(true);
                }
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_cells_fit_a_phone() {
        // 18 px of grid padding and spacing around three columns.
        assert!(3 * cell_extent(false, -1).0 + 18 <= 360);
    }

    #[test]
    fn phones_get_three_columns() {
        // The grid view divides its width by the minimum cell width.
        for width in [360, 393, 412, 432] {
            assert_eq!(width / cell_extent(false, -1).0, 3, "{width} px");
        }
    }

    #[test]
    fn cells_are_square_at_their_column_width() {
        assert_eq!(cell_extent(true, 114), (114, 114));
        assert_eq!(cell_extent(true, 200), (200, 200));
        assert_eq!(cell_extent(true, -1), (MIN_CELL_SIZE, CELL_SIZE));
    }

    fn size(width: i32, height: i32, id: i32) -> tdlib::types::PhotoSize {
        tdlib::types::PhotoSize {
            r#type: String::new(),
            photo: tdlib::types::File {
                id,
                ..Default::default()
            },
            width,
            height,
            progressive_sizes: vec![],
        }
    }

    #[test]
    fn grid_uses_the_smallest_sufficient_size() {
        let sizes = [size(90, 90, 1), size(320, 240, 2), size(1280, 960, 3)];
        assert_eq!(grid_photo_size(&sizes).unwrap().photo.id, 2);

        // Nothing is large enough: fall back to the largest.
        let small = [size(90, 90, 1), size(160, 120, 2)];
        assert_eq!(grid_photo_size(&small).unwrap().photo.id, 2);
        assert!(grid_photo_size(&[]).is_none());
    }

    #[test]
    fn animated_thumbnails_are_not_decoded() {
        use tdlib::enums::ThumbnailFormat;
        assert!(is_still_image(&ThumbnailFormat::Jpeg));
        assert!(is_still_image(&ThumbnailFormat::Webp));
        assert!(!is_still_image(&ThumbnailFormat::Mpeg4));
        assert!(!is_still_image(&ThumbnailFormat::Tgs));
    }
}
