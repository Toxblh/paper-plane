use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use glib::clone;
use glib::closure;
use gtk::CompositeTemplate;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::super::media;
use super::super::media::mosaic_box::MosaicBox;
use super::base::MessageHandler;
use crate::model;
use crate::model::auto_download::MediaKind;
use crate::ui;
use crate::utils;
use crate::utils::mosaic_layout::MosaicLayout;
use crate::utils::mosaic_layout::MosaicPosition;
use crate::utils::mosaic_layout::mosaic_layout;
use crate::utils::texture_cache;
use crate::utils::texture_cache::Pool;
use crate::utils::texture_cache::TextureKey;

/// The box the mosaic is fitted into, in logical pixels (the iOS `maxSize`).
/// Line-packed albums may come out a few pixels wider and up to 4/3 taller.
const MOSAIC_MAX_SIZE: (f64, f64) = (320.0, 320.0);
/// Gap between mosaic cells.
const MOSAIC_SPACING: f64 = 2.0;
/// Size of a media preview row inside a document album.
const FILE_ROW_PREVIEW_SIZE: (i32, i32) = (282, 140);

/// The pixel size of a member's media, which decides its share of the mosaic.
fn member_media_size(content: &tdlib::enums::MessageContent) -> (f64, f64) {
    use tdlib::enums::MessageContent::*;
    let (width, height) = match content {
        MessagePhoto(data) => data
            .photo
            .sizes
            .last()
            .map(|size| (size.width, size.height))
            .unwrap_or_default(),
        MessageVideo(data) => (data.video.width, data.video.height),
        MessageAnimation(data) => (data.animation.width, data.animation.height),
        MessageVideoNote(data) => (data.video_note.length, data.video_note.length),
        _ => (0, 0),
    };
    if width <= 0 || height <= 0 {
        (1.0, 1.0)
    } else {
        (width as f64, height as f64)
    }
}

/// The corner badge of a video cell: its duration, or "GIF".
fn member_badge(content: &tdlib::enums::MessageContent) -> Option<String> {
    use tdlib::enums::MessageContent::*;
    match content {
        MessageVideo(data) => Some(utils::format_duration(data.video.duration)),
        MessageVideoNote(data) => Some(utils::format_duration(data.video_note.duration)),
        MessageAnimation(_) => Some("GIF".to_owned()),
        _ => None,
    }
}

/// The photo file best matching a cell of `target` device pixels: the
/// smallest stored size that still covers it (preferring one already on
/// disk), falling back to the largest one. Videos and animations carry a
/// single thumbnail file instead of a size ladder and are used as-is.
fn cell_photo_file(
    content: &tdlib::enums::MessageContent,
    target: (i32, i32),
) -> Option<tdlib::types::File> {
    use tdlib::enums::MessageContent::*;
    match content {
        MessagePhoto(data) => {
            utils::pick_photo_size(&data.photo.sizes, target).map(|size| size.photo.clone())
        }
        MessageVideo(data) => data.video.thumbnail.as_ref().map(|t| t.file.clone()),
        MessageAnimation(data) => data.animation.thumbnail.as_ref().map(|t| t.file.clone()),
        _ => None,
    }
}

/// A rendered cell waiting for (or resuming) its crisp photo.
#[derive(Clone, Debug)]
struct CellEntry {
    picture: gtk::Picture,
    file: tdlib::types::File,
    /// The cell in device pixels: what the texture is decoded for.
    target: (i32, i32),
    /// The album member the cell shows.
    message: model::Message,
    /// Loads of this cell that ended without a picture since the row was
    /// last mapped (shared by the clones handed to the load tasks).
    failures: Rc<Cell<u8>>,
}

/// How long to wait before a cell whose load ended without a picture is
/// tried again, after `failures` such endings; `None` when it has had its
/// tries until the row is mapped again. A cell with no inline placeholder is
/// an empty rectangle for as long as its load is not repeated: a decode that
/// failed once (a file still being written, a decoder short of memory beside
/// two others) or a download that stopped early must not leave it that way.
fn retry_delay(failures: u8) -> Option<std::time::Duration> {
    const DELAYS_MS: [u64; 4] = [250, 1000, 3000, 8000];
    DELAYS_MS
        .get(usize::from(failures).checked_sub(1)?)
        .map(|ms| std::time::Duration::from_millis(*ms))
}

/// Whether the cell's file is the photo itself, which the auto-download
/// settings may hold back. Videos and GIFs show their thumbnail in a cell:
/// that is always fetched, as in the official clients.
fn cell_is_gated(content: &tdlib::enums::MessageContent) -> bool {
    matches!(content, tdlib::enums::MessageContent::MessagePhoto(_))
}

/// The path of the largest size of a photo that is already on disk, for a
/// cell whose preferred size may not be downloaded.
fn local_photo_file(content: &tdlib::enums::MessageContent) -> Option<tdlib::types::File> {
    let tdlib::enums::MessageContent::MessagePhoto(data) = content else {
        return None;
    };
    data.photo
        .sizes
        .iter()
        .filter(|size| {
            size.photo.local.is_downloading_completed && !size.photo.local.path.is_empty()
        })
        .max_by_key(|size| i64::from(size.width) * i64::from(size.height))
        .map(|size| size.photo.clone())
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/album.ui")]
    #[properties(wrapper_type = super::MessageAlbum)]
    pub(crate) struct MessageAlbum {
        pub(super) binding: RefCell<Option<gtk::ExpressionWatch>>,
        pub(super) handler: MessageHandler,
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::ChatHistoryItem>,
        /// Bumped on every rebuild and on unmap; an in-flight cell load whose
        /// generation no longer matches is dropped.
        pub(super) generation: Cell<u64>,
        /// Whether the row is mapped: off-screen cells download nothing
        /// (see the virtualized-list rules in AGENTS.md).
        pub(super) demand: Cell<bool>,
        pub(super) cells: RefCell<Vec<CellEntry>>,
        /// Keep the cells' files wanted while their downloads are in flight;
        /// dropped on unmap and on rebuild, which lets still-queued downloads
        /// be cancelled.
        pub(super) holds: RefCell<Vec<utils::Defer>>,
        /// Top-level cell widgets (grid cells / document rows) paired with the
        /// member they render, so a right-click can be mapped to the specific
        /// album item under the cursor.
        pub(super) member_cells: RefCell<Vec<(gtk::Widget, model::Message)>>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) album_content: TemplateChild<gtk::Box>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageAlbum {
        const NAME: &'static str = "PaplMessageAlbum";
        type Type = super::MessageAlbum;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageAlbum {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }
    }

    impl WidgetImpl for MessageAlbum {
        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            self.generation.set(self.generation.get() + 1);
            let generation = self.generation.get();
            let cells = self.cells.borrow().clone();
            let obj = &*self.obj();
            for cell in cells {
                // A fresh set of tries for a cell that is still empty.
                cell.failures.set(0);
                obj.load_cell(&cell, generation);
            }
        }

        fn unmap(&self) {
            self.demand.set(false);
            // Abandon in-flight loads: the reply would fail the generation
            // check and touch nothing.
            self.generation.set(self.generation.get() + 1);
            let holds = self.holds.take();
            drop(holds);
            self.parent_unmap();
        }
    }

    impl ui::MessageBaseImpl for MessageAlbum {}

    impl MessageAlbum {
        fn set_message(&self, message: Option<model::ChatHistoryItem>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }
}

glib::wrapper! {
    pub(crate) struct MessageAlbum(ObjectSubclass<imp::MessageAlbum>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageAlbum {
    type Message = model::ChatHistoryItem;

    fn set_message(&self, item: &Self::Message) {
        let imp = self.imp();

        let old_item = imp.message.upgrade();
        if old_item.as_ref() == Some(item) {
            return;
        }

        let Some(primary) = item.message().cloned() else {
            return;
        };

        if let Some(binding) = imp.binding.borrow_mut().take() {
            binding.unwatch();
        }
        imp.handler.disconnect();
        imp.message.set(Some(item));
        imp.message_bubble.update_from_message(&primary, true);

        // The caption lives on the album's primary (first) member; keep the
        // bubble label in sync with edits.
        let binding = model::Message::this_expression("content")
            .chain_closure::<String>(closure!(
                |_: model::Message, content: model::BoxedMessageContent| {
                    use tdlib::enums::MessageContent::*;
                    match content.0 {
                        MessagePhoto(data) => utils::parse_formatted_text(data.caption),
                        MessageVideo(data) => utils::parse_formatted_text(data.caption),
                        _ => String::new(),
                    }
                }
            ))
            .bind(&*imp.message_bubble, "label", Some(&primary));
        imp.binding.replace(Some(binding));

        // A member's content can change in place (e.g. TTL expiry); repaint the
        // grid from the primary's notification like the photo row does.
        let handler_id = primary.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| obj.rebuild_grid(),
        ));
        imp.handler.set(&primary, handler_id);

        self.rebuild_grid();

        self.notify("message");
    }
}

impl MessageAlbum {
    /// Rebuilds the album body from its current members: a photo/video grid
    /// when every member is displayable media, otherwise a stack of document
    /// rows (like the single-document bubble), so albums sent "as files"
    /// present names and sizes instead of blurry tiles.
    fn rebuild_grid(&self) {
        let imp = self.imp();
        let Some(item) = imp.message.upgrade() else {
            return;
        };
        // Invalidate every in-flight load from the previous content.
        imp.generation.set(imp.generation.get() + 1);
        let holds = imp.holds.take();
        drop(holds);
        imp.cells.borrow_mut().clear();
        imp.member_cells.borrow_mut().clear();

        while let Some(child) = imp.album_content.first_child() {
            imp.album_content.remove(&child);
        }

        let members: Vec<model::Message> = match item.album_members() {
            Some(members) => members.to_vec(),
            // A single-member "album" collapsed in the model; show the one
            // message full-width rather than as a cell.
            None => item.message().into_iter().cloned().collect(),
        };

        let all_media = members.iter().all(|member| {
            matches!(
                member.content().0,
                tdlib::enums::MessageContent::MessagePhoto(_)
                    | tdlib::enums::MessageContent::MessageVideo(_)
                    | tdlib::enums::MessageContent::MessageAnimation(_)
                    | tdlib::enums::MessageContent::MessageVideoNote(_)
            )
        });

        imp.message_bubble.remove_css_class("media");
        imp.message_bubble.remove_css_class("document");
        if all_media {
            imp.message_bubble.add_css_class("media");
        } else {
            imp.message_bubble.add_css_class("document");
        }

        if all_media {
            self.rebuild_media_grid(&members);
        } else {
            self.rebuild_file_rows(&members);
        }
    }

    /// The photo/video mosaic: cover-cropped cells on the frames computed by
    /// [`mosaic_layout`] (the iOS album geometry).
    fn rebuild_media_grid(&self, members: &[model::Message]) {
        let imp = self.imp();
        let sizes: Vec<(f64, f64)> = members
            .iter()
            .map(|member| member_media_size(&member.content().0))
            .collect();
        let layout: MosaicLayout = mosaic_layout(MOSAIC_MAX_SIZE, &sizes, MOSAIC_SPACING, false);

        let generation = imp.generation.get();
        let scale = texture_cache::pixel_scale(self);
        let mut widgets = Vec::with_capacity(members.len());
        for (member, frame) in members.iter().zip(&layout.frames) {
            let target = texture_cache::to_pixels((frame.width, frame.height), scale);
            let cell = self.build_cell(member, target);
            for (flag, class) in [
                (MosaicPosition::TOP, "edge-top"),
                (MosaicPosition::BOTTOM, "edge-bottom"),
                (MosaicPosition::LEFT, "edge-left"),
                (MosaicPosition::RIGHT, "edge-right"),
                (MosaicPosition::INSIDE, "edge-none"),
            ] {
                if frame.position.contains(flag) {
                    cell.widget.add_css_class(class);
                }
            }
            imp.member_cells
                .borrow_mut()
                .push((cell.widget.clone(), member.clone()));
            if let Some(entry) = cell.entry {
                imp.cells.borrow_mut().push(entry.clone());
                if imp.demand.get() {
                    self.load_cell(&entry, generation);
                }
            }
            widgets.push(cell.widget);
        }

        let mosaic = MosaicBox::default();
        mosaic.set_cells(layout, widgets);
        imp.album_content.append(&mosaic);
    }

    /// The document variant: one shared [`ui::DocumentRow`] per member, so
    /// files sent "as file" show thumbnail, name and size just like a lone
    /// document message.
    fn rebuild_file_rows(&self, members: &[model::Message]) {
        let imp = self.imp();
        let generation = imp.generation.get();
        for member in members {
            if matches!(
                member.content().0,
                tdlib::enums::MessageContent::MessageDocument(_)
            ) {
                let row = ui::DocumentRow::new();
                row.set_message(member);
                imp.album_content.append(&row);
                imp.member_cells
                    .borrow_mut()
                    .push((row.upcast(), member.clone()));
            } else {
                // A media member inside a file album still gets a tappable
                // preview row rather than a grid cell.
                let (width, height) = FILE_ROW_PREVIEW_SIZE;
                let target = texture_cache::to_pixels(
                    (f64::from(width), f64::from(height)),
                    texture_cache::pixel_scale(self),
                );
                let cell = self.build_cell(member, target);
                cell.widget.set_size_request(width, height);
                imp.album_content.append(&cell.widget);
                imp.member_cells
                    .borrow_mut()
                    .push((cell.widget.clone(), member.clone()));
                if let Some(entry) = cell.entry {
                    imp.cells.borrow_mut().push(entry.clone());
                    if imp.demand.get() {
                        self.load_cell(&entry, generation);
                    }
                }
            }
        }
    }

    /// The album member rendered under the point (in this widget's
    /// coordinates), if the point lands on a cell. Used by the context menu to
    /// offer per-item deletion: right-click a photo and only that photo is
    /// targeted, matching tdesktop.
    pub(crate) fn member_at(&self, x: f64, y: f64) -> Option<model::Message> {
        let picked = self.pick(x, y, gtk::PickFlags::DEFAULT)?;
        let cells = self.imp().member_cells.borrow();
        let mut widget = Some(picked);
        while let Some(current) = widget {
            for (cell, message) in cells.iter() {
                if current.as_ptr() == cell.as_ptr() {
                    return Some(message.clone());
                }
            }
            widget = current.parent();
        }
        None
    }

    /// One cell: the minithumbnail as an instant placeholder, upgraded to a
    /// downloaded crisp photo by `load_cell`; a play badge and a duration
    /// label on video cells, and a click that opens the full media. The
    /// picture cover-crops into whatever frame the mosaic allocates.
    fn build_cell(&self, message: &model::Message, target: (i32, i32)) -> BuiltCell {
        let picture = gtk::Picture::new();
        picture.set_content_fit(gtk::ContentFit::Cover);
        picture.set_can_shrink(true);
        picture.set_hexpand(true);
        picture.set_vexpand(true);

        let content = message.content().0;
        let file = cell_photo_file(&content, target);
        // A cell whose texture is still cached (the album scrolled back, or
        // was rebuilt) is crisp from its first frame; otherwise the blurry
        // inline placeholder stands in.
        let cached = file.as_ref().and_then(|file| {
            let session = message.chat_().session_();
            let key = TextureKey::new(session.client_().id(), file.id, target);
            texture_cache::cached(Pool::Media, &key)
        });
        let placeholder = cached.or_else(|| {
            utils::content_minithumbnail(&content).and_then(texture_cache::minithumbnail)
        });
        if let Some(texture) = placeholder.as_ref() {
            picture.set_paintable(Some(texture));
        }

        let overlay = gtk::Overlay::new();
        overlay.set_overflow(gtk::Overflow::Hidden);
        overlay.add_css_class("album-cell");
        overlay.set_child(Some(&picture));
        if let Some(text) = member_badge(&content) {
            let is_gif = matches!(content, tdlib::enums::MessageContent::MessageAnimation(_));
            if !is_gif {
                let play = gtk::Image::from_icon_name("media-playback-start-symbolic");
                play.set_halign(gtk::Align::Center);
                play.set_valign(gtk::Align::Center);
                play.set_pixel_size(32);
                play.add_css_class("osd");
                play.add_css_class("album-cell-play");
                overlay.add_overlay(&play);
            }
            let badge = gtk::Label::new(Some(&text));
            badge.set_halign(gtk::Align::Start);
            badge.set_valign(gtk::Align::Start);
            badge.set_margin_start(4);
            badge.set_margin_top(4);
            badge.add_css_class("osd-indicator");
            overlay.add_overlay(&badge);
        }
        let widget: gtk::Widget = overlay.upcast();
        widget.set_cursor_from_name(Some("pointer"));

        let member = message.clone();
        let message = message.clone();
        let gesture = gtk::GestureClick::new();
        gesture.set_button(1);
        gesture.connect_released(clone!(
            #[weak]
            widget,
            move |gesture, n_press, _, _| {
                if n_press != 1 {
                    return;
                }
                if let Some(window) = utils::ancestor::<_, ui::Window>(&widget) {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    window.open_media_viewer(&message);
                }
            }
        ));
        widget.add_controller(gesture);

        BuiltCell {
            widget,
            entry: file.map(|file| CellEntry {
                picture,
                file,
                target,
                message: member,
                failures: Rc::default(),
            }),
        }
    }

    /// Upgrade one cell from placeholder to its real photo: decode straight
    /// from the local file when TDLib already has it, otherwise download
    /// first. The generation check (plus the demand flag) makes every reply
    /// that raced a rebuild or an unmap a no-op.
    fn load_cell(&self, cell: &CellEntry, generation: u64) {
        let imp = self.imp();
        if !imp.demand.get() || imp.generation.get() != generation {
            return;
        }
        let session = cell.message.chat_().session_();
        let file = cell.file.clone();
        let key = TextureKey::new(session.client_().id(), file.id, cell.target);
        if let Some(texture) = texture_cache::cached(Pool::Media, &key) {
            cell.picture.set_paintable(Some(&texture));
            return;
        }
        if file.local.is_downloading_completed && !file.local.path.is_empty() {
            self.decode_cell(cell, key, file.local.path, generation);
            return;
        }
        // The auto-download settings decide whether a photo is fetched
        // unasked; a held-back cell keeps its blurred placeholder (opening it
        // in the viewer downloads it), or shows whatever size is on disk.
        let content = cell.message.content().0;
        if cell_is_gated(&content)
            && !media::may_auto_download(&cell.message, MediaKind::Photo, media::file_size(&file))
        {
            if let Some(local) = local_photo_file(&content) {
                let key = TextureKey::new(key.client_id, local.id, cell.target);
                self.decode_cell(cell, key, local.local.path, generation);
            }
            return;
        }
        // Taken before the task starts, so an unmap that comes first drops it.
        imp.holds.borrow_mut().push(session.hold_download(file.id));
        let cell = cell.clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = session
                    .download_held_file(file.id, super::thumb::visible_priority(&file))
                    .await;
                let imp = obj.imp();
                match result {
                    // The file is here: show it even if the row left the
                    // screen meanwhile (`decode_cell` checks that the cell
                    // still exists), so it is not empty when it comes back.
                    Ok(file)
                        if file.local.is_downloading_completed && !file.local.path.is_empty() =>
                    {
                        obj.decode_cell(&cell, key, file.local.path, generation)
                    }
                    // Scrolled away or rebuilt meanwhile: the request was
                    // cancelled on purpose.
                    _ if !imp.demand.get() || imp.generation.get() != generation => {}
                    Ok(_) => {
                        log::warn!("album cell {}: the download stopped early", file.id);
                        obj.retry_cell(&cell);
                    }
                    Err(e) => {
                        log::warn!("album cell {} failed to download: {}", file.id, e.message);
                        obj.retry_cell(&cell);
                    }
                }
            }
        ));
    }

    /// Decodes on a worker thread, at the size of the cell and once for
    /// everyone asking for this file, then paints the cell if it is still the
    /// one the request was made for.
    fn decode_cell(&self, cell: &CellEntry, key: TextureKey, path: String, _generation: u64) {
        if path.is_empty() {
            return;
        }
        let picture = cell.picture.clone();
        let file_id = cell.file.id;
        let cell = cell.clone();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let Some(decoded) = texture_cache::load(Pool::Media, key, path).await else {
                    // Failed, or shared with a decode that was given up.
                    // Without another try the cell stays empty for good.
                    obj.retry_cell(&cell);
                    return;
                };
                let imp = obj.imp();
                // The decode is done and cached: whether the row was unmapped
                // or mapped again meanwhile (a list relayout does both within
                // a frame) does not matter for showing it. Dropping the result
                // here left cells empty until the next map. Only the exact
                // picture widget must still be the one showing this file (the
                // grid may have been rebuilt in the meantime).
                let current = imp
                    .cells
                    .borrow()
                    .iter()
                    .any(|entry| entry.picture == picture && entry.file.id == file_id);
                if !current {
                    return;
                }
                picture.set_paintable(Some(&decoded));
            }
        ));
    }
}

impl MessageAlbum {
    /// Loads `cell` again after a pause (see [`retry_delay`]), as long as the
    /// row is on screen and the cell is still part of its grid.
    fn retry_cell(&self, cell: &CellEntry) {
        let failures = cell.failures.get().saturating_add(1);
        cell.failures.set(failures);
        let Some(delay) = retry_delay(failures) else {
            log::warn!(
                "album cell {}: no picture after {failures} tries",
                cell.file.id
            );
            return;
        };
        let cell = cell.clone();
        glib::timeout_add_local_once(
            delay,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    let imp = obj.imp();
                    let current = imp
                        .cells
                        .borrow()
                        .iter()
                        .any(|entry| entry.picture == cell.picture && entry.file.id == cell.file.id);
                    if current && imp.demand.get() {
                        obj.load_cell(&cell, imp.generation.get());
                    }
                }
            ),
        );
    }
}

struct BuiltCell {
    widget: gtk::Widget,
    entry: Option<CellEntry>,
}

#[cfg(test)]
mod tests {
    use super::super::super::album_placements;
    use super::*;

    #[test]
    fn placements_cover_the_grid_without_overlap() {
        for n in 1..=10usize {
            let cells = album_placements(n);
            assert_eq!(
                cells.len(),
                n,
                "one placement per member of a {n}-cell album"
            );

            let mut occupied = vec![vec![false; 2]; 6];
            for (col, row, w, h) in cells {
                for r in row..row + h {
                    for c in col..col + w {
                        assert!(!occupied[r as usize][c as usize], "overlap in {n}");
                        occupied[r as usize][c as usize] = true;
                    }
                }
            }
        }
    }

    #[test]
    fn odd_albums_start_with_the_tall_cell() {
        assert_eq!(album_placements(3)[0], (0, 0, 1, 2));
        assert_eq!(album_placements(5)[0], (0, 0, 1, 2));
        // Even albums are a plain grid.
        assert_eq!(album_placements(2), [(0, 0, 1, 1), (1, 0, 1, 1)]);
        assert_eq!(album_placements(4)[0], (0, 0, 1, 1));
    }

    #[test]
    fn empty_album_has_no_placements() {
        assert!(album_placements(0).is_empty());
    }

    #[test]
    fn a_failed_cell_is_tried_again_a_few_times() {
        // Nothing failed yet: nothing to wait for.
        assert_eq!(retry_delay(0), None);
        let delays: Vec<_> = (1..=4).map(|n| retry_delay(n).unwrap()).collect();
        assert!(delays.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(retry_delay(5), None);
        assert_eq!(retry_delay(u8::MAX), None);
    }

    #[test]
    fn unknown_media_size_falls_back_to_square() {
        let content = tdlib::enums::MessageContent::MessageUnsupported;
        assert_eq!(member_media_size(&content), (1.0, 1.0));
        assert_eq!(member_badge(&content), None);
    }
}
