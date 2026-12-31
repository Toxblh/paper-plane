//! The popup listing inline bot results above the entry: articles and other
//! textual results as rows, photos / GIFs / stickers / videos as a grid.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use tdlib::enums::InlineQueryResult;

use crate::model;
use crate::utils;

/// Edge of a grid cell, in logical pixels.
const GRID_CELL: i32 = 96;
/// Edge of a row thumbnail.
const ROW_THUMB: i32 = 40;

/// What the popup shows for one result.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResultView {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) description: String,
    /// A still image to show, when the result has one in a decodable format.
    pub(crate) thumbnail: Option<tdlib::types::File>,
    /// Visual results go to the grid, the rest are rows.
    pub(crate) is_media: bool,
}

fn still(thumbnail: &Option<tdlib::types::Thumbnail>) -> Option<tdlib::types::File> {
    use tdlib::enums::ThumbnailFormat::*;
    thumbnail
        .as_ref()
        .filter(|thumbnail| match thumbnail.format {
            Jpeg | Png | Webp => true,
            Gif | Mpeg4 | Tgs | Webm => false,
        })
        .map(|thumbnail| thumbnail.file.clone())
}

/// The smallest photo size that still fills a grid cell on a HiDPI screen.
fn photo_file(photo: &tdlib::types::Photo) -> Option<tdlib::types::File> {
    photo
        .sizes
        .iter()
        .find(|size| size.width.min(size.height) >= GRID_CELL * 2)
        .or(photo.sizes.last())
        .map(|size| size.photo.clone())
}

pub(crate) fn result_view(result: &InlineQueryResult) -> ResultView {
    let (id, title, description, thumbnail, is_media) = match result {
        InlineQueryResult::Article(data) => (
            &data.id,
            data.title.clone(),
            data.description.clone(),
            still(&data.thumbnail),
            false,
        ),
        InlineQueryResult::Contact(data) => (
            &data.id,
            crate::strings::contact_name(&data.contact.first_name, &data.contact.last_name),
            data.contact.phone_number.clone(),
            still(&data.thumbnail),
            false,
        ),
        InlineQueryResult::Location(data) => (
            &data.id,
            data.title.clone(),
            format!(
                "{:.5}, {:.5}",
                data.location.latitude, data.location.longitude
            ),
            still(&data.thumbnail),
            false,
        ),
        InlineQueryResult::Venue(data) => (
            &data.id,
            data.venue.title.clone(),
            data.venue.address.clone(),
            still(&data.thumbnail),
            false,
        ),
        InlineQueryResult::Game(data) => (
            &data.id,
            data.game.title.clone(),
            data.game.description.clone(),
            photo_file(&data.game.photo),
            false,
        ),
        InlineQueryResult::Animation(data) => (
            &data.id,
            data.title.clone(),
            String::new(),
            still(&data.animation.thumbnail),
            true,
        ),
        InlineQueryResult::Audio(data) => (
            &data.id,
            data.audio.title.clone(),
            data.audio.performer.clone(),
            still(&data.audio.album_cover_thumbnail),
            false,
        ),
        InlineQueryResult::Document(data) => (
            &data.id,
            if data.title.is_empty() {
                data.document.file_name.clone()
            } else {
                data.title.clone()
            },
            data.description.clone(),
            still(&data.document.thumbnail),
            false,
        ),
        InlineQueryResult::Photo(data) => (
            &data.id,
            data.title.clone(),
            data.description.clone(),
            photo_file(&data.photo),
            true,
        ),
        InlineQueryResult::Sticker(data) => (
            &data.id,
            data.sticker.emoji.clone(),
            String::new(),
            still(&data.sticker.thumbnail),
            true,
        ),
        InlineQueryResult::Video(data) => (
            &data.id,
            data.title.clone(),
            data.description.clone(),
            still(&data.video.thumbnail),
            true,
        ),
        InlineQueryResult::VoiceNote(data) => (
            &data.id,
            data.title.clone(),
            utils::format_duration(data.voice_note.duration),
            None,
            false,
        ),
    };
    ResultView {
        id: id.clone(),
        title,
        description,
        thumbnail,
        is_media,
    }
}

/// A page of results is shown as a grid only when every result is visual; a
/// mixed page reads better as rows.
pub(crate) fn is_media_grid(views: &[ResultView]) -> bool {
    !views.is_empty() && views.iter().all(|view| view.is_media)
}

type Callback<T> = RefCell<Option<Box<dyn Fn(T)>>>;

pub(crate) struct InlineResultsPopup {
    popover: gtk::Popover,
    switch_button: gtk::Button,
    rows: gtk::Box,
    grid: gtk::FlowBox,
    /// Bumped whenever the content is replaced, so late thumbnails of a
    /// previous query are dropped.
    generation: Cell<u64>,
    on_selected: Callback<String>,
    on_load_more: Callback<()>,
    on_switch: Callback<()>,
}

impl InlineResultsPopup {
    pub(crate) fn new(parent: &impl IsA<gtk::Widget>) -> Rc<Self> {
        let switch_button = gtk::Button::builder()
            .css_classes(["flat", "accent"])
            .visible(false)
            .build();
        let rows = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .build();
        let grid = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(3)
            .max_children_per_line(6)
            .row_spacing(2)
            .column_spacing(2)
            .visible(false)
            .build();

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .build();
        content.append(&switch_button);
        content.append(&rows);
        content.append(&grid);

        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(320)
            .width_request(360)
            .child(&content)
            .build();

        // Not modal: the user keeps typing the query while results show.
        let popover = gtk::Popover::builder()
            .autohide(false)
            .has_arrow(false)
            .can_focus(false)
            .position(gtk::PositionType::Top)
            .css_classes(["command-popup"])
            .child(&scroller)
            .build();
        popover.set_parent(parent);

        let popup = Rc::new(Self {
            popover,
            switch_button,
            rows,
            grid,
            generation: Cell::new(0),
            on_selected: RefCell::new(None),
            on_load_more: RefCell::new(None),
            on_switch: RefCell::new(None),
        });

        scroller.connect_edge_reached(clone!(
            #[weak]
            popup,
            move |_, position| {
                if position == gtk::PositionType::Bottom
                    && let Some(callback) = popup.on_load_more.borrow().as_ref()
                {
                    callback(());
                }
            }
        ));
        popup.switch_button.connect_clicked(clone!(
            #[weak]
            popup,
            move |_| {
                if let Some(callback) = popup.on_switch.borrow().as_ref() {
                    callback(());
                }
            }
        ));

        popup
    }

    pub(crate) fn connect_selected(&self, f: impl Fn(String) + 'static) {
        self.on_selected.replace(Some(Box::new(f)));
    }

    pub(crate) fn connect_load_more(&self, f: impl Fn(()) + 'static) {
        self.on_load_more.replace(Some(Box::new(f)));
    }

    pub(crate) fn connect_switch_clicked(&self, f: impl Fn(()) + 'static) {
        self.on_switch.replace(Some(Box::new(f)));
    }

    pub(crate) fn is_visible(&self) -> bool {
        self.popover.is_visible()
    }

    pub(crate) fn popdown(&self) {
        self.generation.set(self.generation.get().wrapping_add(1));
        self.popover.popdown();
    }

    pub(crate) fn unparent(&self) {
        self.popover.unparent();
    }

    /// Shows a page of results. With `append` the page is added below what is
    /// already listed (paging); otherwise it replaces it. `switch_label` is
    /// the text of the bot's "switch to private chat" button, if it has one.
    pub(crate) fn show_results(
        self: &Rc<Self>,
        session: &model::ClientStateSession,
        results: &[InlineQueryResult],
        switch_label: Option<&str>,
        append: bool,
    ) {
        let views: Vec<ResultView> = results.iter().map(result_view).collect();

        if !append {
            self.generation.set(self.generation.get().wrapping_add(1));
            while let Some(child) = self.rows.first_child() {
                self.rows.remove(&child);
            }
            self.grid.remove_all();

            let as_grid = is_media_grid(&views);
            self.grid.set_visible(as_grid);
            self.rows.set_visible(!as_grid);

            self.switch_button.set_visible(switch_label.is_some());
            if let Some(label) = switch_label {
                self.switch_button.set_label(label);
            }
        }

        // A page appended to a grid stays a grid even if it is mixed.
        let as_grid = self.grid.is_visible();
        for view in views {
            let button = if as_grid {
                self.grid_cell(session, &view)
            } else {
                self.row(session, &view)
            };
            let id = view.id.clone();
            button.connect_clicked(clone!(
                #[weak(rename_to = popup)]
                self,
                move |_| {
                    if let Some(callback) = popup.on_selected.borrow().as_ref() {
                        callback(id.clone());
                    }
                }
            ));
            if as_grid {
                self.grid.insert(&button, -1);
            } else {
                self.rows.append(&button);
            }
        }

        let has_content = self.rows.first_child().is_some()
            || self.grid.first_child().is_some()
            || switch_label.is_some();
        if has_content {
            self.popover.popup();
        } else if !append {
            self.popover.popdown();
        }
    }

    fn row(self: &Rc<Self>, session: &model::ClientStateSession, view: &ResultView) -> gtk::Button {
        let content = gtk::Box::builder().spacing(8).build();
        if view.thumbnail.is_some() {
            let picture = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .width_request(ROW_THUMB)
                .height_request(ROW_THUMB)
                .can_shrink(true)
                .overflow(gtk::Overflow::Hidden)
                .css_classes(["card"])
                .build();
            self.load_thumbnail(session, view, &picture, ROW_THUMB);
            content.append(&picture);
        }

        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .valign(gtk::Align::Center)
            .hexpand(true)
            .build();
        text.append(
            &gtk::Label::builder()
                .label(&view.title)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["heading"])
                .build(),
        );
        if !view.description.is_empty() {
            text.append(
                &gtk::Label::builder()
                    .label(&view.description)
                    .xalign(0.0)
                    .lines(2)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["dim-label", "caption"])
                    .build(),
            );
        }
        content.append(&text);

        gtk::Button::builder()
            .css_classes(["flat", "menu-cmd-row"])
            .child(&content)
            .build()
    }

    fn grid_cell(
        self: &Rc<Self>,
        session: &model::ClientStateSession,
        view: &ResultView,
    ) -> gtk::Button {
        let button = gtk::Button::builder()
            .css_classes(["flat"])
            .width_request(GRID_CELL)
            .height_request(GRID_CELL)
            .tooltip_text(&view.title)
            .build();
        if view.thumbnail.is_some() {
            let picture = gtk::Picture::builder()
                .content_fit(gtk::ContentFit::Cover)
                .can_shrink(true)
                .build();
            self.load_thumbnail(session, view, &picture, GRID_CELL);
            button.set_child(Some(&picture));
        } else {
            button.set_label(&view.title);
        }
        button
    }

    /// Downloads and decodes the result's still image; a reply that arrives
    /// after the content was replaced is dropped.
    fn load_thumbnail(
        self: &Rc<Self>,
        session: &model::ClientStateSession,
        view: &ResultView,
        picture: &gtk::Picture,
        size: i32,
    ) {
        let Some(file) = view.thumbnail.clone() else {
            return;
        };
        let generation = self.generation.get();
        let pixels = (size * picture.scale_factor().max(1)) as u32;
        utils::spawn(clone!(
            #[weak(rename_to = popup)]
            self,
            #[weak]
            session,
            #[weak]
            picture,
            async move {
                // The same results come back while a query is typed and
                // corrected: each thumbnail is decoded once.
                let key = utils::texture_cache::TextureKey::fitted(
                    session.client_().id(),
                    file.id,
                    Some(pixels),
                );
                let path = if file.local.is_downloading_completed {
                    file.local.path
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file.local.path,
                        Err(e) => {
                            log::debug!("Inline result thumbnail failed: {}", e.message);
                            return;
                        }
                    }
                };
                if popup.generation.get() != generation {
                    return;
                }
                let decoded =
                    utils::texture_cache::load(utils::texture_cache::Pool::Media, key, path).await;
                if let Some(texture) = decoded
                    && popup.generation.get() == generation
                {
                    picture.set_paintable(Some(&texture));
                }
            }
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(is_media: bool) -> ResultView {
        ResultView {
            id: String::from("1"),
            title: String::new(),
            description: String::new(),
            thumbnail: None,
            is_media,
        }
    }

    #[test]
    fn grid_needs_only_media_results() {
        assert!(is_media_grid(&[view(true), view(true)]));
        assert!(!is_media_grid(&[view(true), view(false)]));
        assert!(!is_media_grid(&[view(false)]));
        assert!(!is_media_grid(&[]));
    }

    #[test]
    fn article_is_a_row_with_title_and_description() {
        let result = InlineQueryResult::Article(tdlib::types::InlineQueryResultArticle {
            id: String::from("a1"),
            url: String::new(),
            title: String::from("Title"),
            description: String::from("About"),
            thumbnail: None,
        });
        let view = result_view(&result);
        assert_eq!(view.id, "a1");
        assert_eq!(view.title, "Title");
        assert_eq!(view.description, "About");
        assert!(!view.is_media);
        assert!(view.thumbnail.is_none());
    }
}
