//! A grid of story thumbnails: the stories a chat keeps on its profile, or
//! the archive of all stories of a chat.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use super::playback::ChatEntry;
use crate::model;
use crate::ui::session::profile;
use crate::utils;

const PAGE_SIZE: i32 = 30;
/// Thumbnails are decoded no larger than this (cells are about 120 px).
const THUMBNAIL_SIZE: u32 = 320;

/// The narrowest a cell may get, and its width when the grid gives none.
const MIN_CELL_WIDTH: i32 = 48;
const NATURAL_CELL_WIDTH: i32 = 120;

/// The height of a grid cell of `width`: story proportions, 9:16.
pub(crate) fn cell_height(width: i32) -> i32 {
    (width.max(0) * 16 + 8) / 9
}

/// Which stories a grid lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GridSource {
    /// `getChatPostedToChatPageStories`: what everyone sees on the profile.
    Profile,
    /// `getChatArchivedStories`: every story of the chat, for its owner.
    Archive,
}

/// The file to show for a story in a grid cell, smallest sensible first:
/// the photo size closest above the cell size, or the video thumbnail.
pub(crate) fn thumbnail_file(content: &tdlib::enums::StoryContent) -> Option<tdlib::types::File> {
    use tdlib::enums::StoryContent::*;

    match content {
        Photo(data) => data
            .photo
            .sizes
            .iter()
            .find(|size| size.width.max(size.height) >= 200)
            .or(data.photo.sizes.last())
            .map(|size| size.photo.clone()),
        Video(data) => data
            .video
            .thumbnail
            .as_ref()
            // An MPEG4 thumbnail is not an image the decoder can read.
            .filter(|thumbnail| {
                matches!(
                    thumbnail.format,
                    tdlib::enums::ThumbnailFormat::Jpeg
                        | tdlib::enums::ThumbnailFormat::Png
                        | tdlib::enums::ThumbnailFormat::Webp
                )
            })
            .map(|thumbnail| thumbnail.file.clone()),
        Live(_) | Unsupported => None,
    }
}

fn minithumbnail(content: &tdlib::enums::StoryContent) -> Option<&tdlib::types::Minithumbnail> {
    use tdlib::enums::StoryContent::*;

    match content {
        Photo(data) => data.photo.minithumbnail.as_ref(),
        Video(data) => data.video.minithumbnail.as_ref(),
        Live(_) | Unsupported => None,
    }
}

/// The identifier to continue paging from: the oldest story of the page
/// (pages come in decreasing identifier order); `None` ends the paging.
pub(crate) fn next_from_story_id(page: &[i32], previous_from: i32) -> Option<i32> {
    let oldest = page.iter().copied().min()?;
    // A page that does not move the cursor would repeat forever.
    (previous_from == 0 || oldest < previous_from).then_some(oldest)
}

/// The viewer order for a grid: stories ascending by identifier
/// (chronological), and the index of the activated one.
pub(crate) fn viewer_order(story_ids: &[i32], activated: i32) -> (Vec<i32>, usize) {
    let mut ids = story_ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let index = ids.iter().position(|id| *id == activated).unwrap_or(0);
    (ids, index)
}

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub(crate) struct StoryThumb {
        pub(super) session: RefCell<Option<model::ClientStateSession>>,
        pub(super) story: RefCell<Option<Rc<tdlib::types::Story>>>,
        pub(super) overlay: gtk::Overlay,
        pub(super) picture: gtk::Picture,
        pub(super) video_icon: gtk::Image,
        /// True once the full thumbnail of the bound story is shown.
        pub(super) loaded: Cell<bool>,
        /// Bumped on rebind and unmap: a late download is then dropped.
        pub(super) generation: Cell<u64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for StoryThumb {
        const NAME: &'static str = "PaplStoryThumb";
        type Type = super::StoryThumb;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("storythumb");
        }
    }

    impl ObjectImpl for StoryThumb {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();

            self.picture.set_content_fit(gtk::ContentFit::Cover);
            self.picture.set_can_shrink(true);
            self.overlay.set_child(Some(&self.picture));
            self.video_icon
                .set_icon_name(Some("media-playback-start-symbolic"));
            self.video_icon.set_halign(gtk::Align::End);
            self.video_icon.set_valign(gtk::Align::Start);
            self.video_icon.set_margin_top(6);
            self.video_icon.set_margin_end(6);
            self.video_icon.add_css_class("osd");
            self.video_icon.set_visible(false);
            self.overlay.add_overlay(&self.video_icon);

            self.overlay.set_parent(&*obj);
            obj.set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            self.overlay.unparent();
        }
    }

    impl WidgetImpl for StoryThumb {
        // The cell has story proportions (9:16) whatever its picture is: the
        // height follows the column width the grid gives, so a cell whose
        // thumbnail is not loaded yet is as tall as a loaded one.
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Horizontal {
                (MIN_CELL_WIDTH, NATURAL_CELL_WIDTH, -1, -1)
            } else {
                let width = if for_size < 0 {
                    NATURAL_CELL_WIDTH
                } else {
                    for_size
                };
                let height = cell_height(width);
                (height, height, -1, -1)
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.overlay.allocate(width, height, baseline, None);
        }

        // Downloads only run for cells on screen (AGENTS.md).
        fn map(&self) {
            self.parent_map();
            self.obj().load();
        }

        fn unmap(&self) {
            self.generation.set(self.generation.get() + 1);
            self.parent_unmap();
        }
    }
}

glib::wrapper! {
    pub(crate) struct StoryThumb(ObjectSubclass<imp::StoryThumb>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for StoryThumb {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl StoryThumb {
    fn set_story(
        &self,
        session: Option<&model::ClientStateSession>,
        story: Option<Rc<tdlib::types::Story>>,
    ) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get() + 1);
        imp.loaded.set(false);
        imp.session.replace(session.cloned());

        // The inline preview costs nothing and shows at once.
        let preview = story
            .as_ref()
            .and_then(|story| minithumbnail(&story.content))
            .and_then(profile::minithumbnail_texture);
        imp.picture
            .set_paintable(preview.as_ref().map(|texture| texture.upcast_ref::<gdk::Paintable>()));
        imp.video_icon.set_visible(story.as_ref().is_some_and(|story| {
            matches!(story.content, tdlib::enums::StoryContent::Video(_))
        }));
        imp.story.replace(story);

        if self.is_mapped() {
            self.load();
        }
    }

    fn load(&self) {
        let imp = self.imp();
        if imp.loaded.get() {
            return;
        }
        let Some(session) = imp.session.borrow().clone() else {
            return;
        };
        let Some(file) = imp
            .story
            .borrow()
            .as_ref()
            .and_then(|story| thumbnail_file(&story.content))
        else {
            return;
        };
        let generation = imp.generation.get() + 1;
        imp.generation.set(generation);
        // A cell that scrolls back paints its picture in this call.
        if let Some(texture) = profile::cached_texture(&session, &file, Some(THUMBNAIL_SIZE)) {
            imp.picture.set_paintable(Some(&texture));
            imp.loaded.set(true);
            return;
        }
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let texture = profile::load_texture(&session, &file, Some(THUMBNAIL_SIZE)).await;
                let imp = obj.imp();
                if imp.generation.get() != generation {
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

struct GridState {
    chat: model::Chat,
    source: GridSource,
    store: gio::ListStore,
    // Weak: the stack owns the grid, whose factory owns this state.
    stack: glib::WeakRef<gtk::Stack>,
    status: glib::WeakRef<adw::StatusPage>,
    from_story_id: Cell<i32>,
    loading: Cell<bool>,
    finished: Cell<bool>,
}

impl GridState {
    fn story_ids(&self) -> Vec<i32> {
        (0..self.store.n_items())
            .filter_map(|i| self.store.item(i).and_downcast::<glib::BoxedAnyObject>())
            .map(|item| item.borrow::<Rc<tdlib::types::Story>>().id)
            .collect()
    }

    fn load_more(self: &Rc<Self>) {
        if self.loading.get() || self.finished.get() {
            return;
        }
        let Some(session) = self.chat.session() else {
            return;
        };
        self.loading.set(true);
        let state = self.clone();
        utils::spawn(async move {
            let client_id = session.client_().id();
            let from = state.from_story_id.get();
            let chat_id = state.chat.id();
            let result = match state.source {
                GridSource::Profile => {
                    tdlib::functions::get_chat_posted_to_chat_page_stories(
                        chat_id, from, PAGE_SIZE, client_id,
                    )
                    .await
                }
                GridSource::Archive => {
                    tdlib::functions::get_chat_archived_stories(
                        chat_id, from, PAGE_SIZE, client_id,
                    )
                    .await
                }
            };
            state.loading.set(false);

            let (Some(stack), Some(status)) = (state.stack.upgrade(), state.status.upgrade())
            else {
                return;
            };
            match result {
                Ok(tdlib::enums::Stories::Stories(data)) => {
                    let page_ids: Vec<i32> = data.stories.iter().map(|story| story.id).collect();
                    let known = state.story_ids();
                    let store = session.story_store();
                    for story in data.stories {
                        // Pinned stories come first and again in their
                        // chronological place: list each story once.
                        if known.contains(&story.id) {
                            continue;
                        }
                        let story = store.cache_story(story);
                        state.store.append(&glib::BoxedAnyObject::new(story));
                    }
                    match next_from_story_id(&page_ids, from) {
                        Some(next) => state.from_story_id.set(next),
                        None => state.finished.set(true),
                    }
                }
                Err(e) => {
                    log::warn!("Failed to load stories: {e:?}");
                    state.finished.set(true);
                    if state.store.n_items() == 0 {
                        status.set_description(Some(&e.message));
                    }
                }
            }

            if state.store.n_items() == 0 {
                status.set_title(&match state.source {
                    GridSource::Profile => gettext("No Stories"),
                    GridSource::Archive => gettext("No Archived Stories"),
                });
                stack.set_visible_child_name("empty");
            } else {
                stack.set_visible_child_name("grid");
            }
        });
    }
}

/// A scrolling grid of the stories of `chat`. The first page is requested
/// when the grid is first mapped, further pages when its end is reached.
/// Activating a cell opens the story viewer on the listed stories.
pub(crate) fn story_grid(chat: &model::Chat, source: GridSource) -> gtk::Widget {
    let store = gio::ListStore::new::<glib::BoxedAnyObject>();
    let stack = gtk::Stack::new();
    let status = adw::StatusPage::builder()
        .icon_name("image-x-generic-symbolic")
        .title(gettext("Loading…"))
        .build();
    status.add_css_class("compact");

    let state = Rc::new(GridState {
        chat: chat.clone(),
        source,
        store: store.clone(),
        stack: stack.downgrade(),
        status: status.downgrade(),
        from_story_id: Cell::new(0),
        loading: Cell::new(false),
        finished: Cell::new(false),
    });

    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&StoryThumb::default()));
    });
    factory.connect_bind(clone!(
        #[strong]
        state,
        move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(thumb) = item.child().and_downcast::<StoryThumb>() else {
                return;
            };
            let story = item
                .item()
                .and_downcast::<glib::BoxedAnyObject>()
                .map(|object| object.borrow::<Rc<tdlib::types::Story>>().clone());
            thumb.set_story(state.chat.session().as_ref(), story);
        }
    ));
    factory.connect_unbind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        if let Some(thumb) = item.child().and_downcast::<StoryThumb>() {
            thumb.set_story(None, None);
        }
    });

    let grid = gtk::GridView::builder()
        .model(&gtk::NoSelection::new(Some(store)))
        .factory(&factory)
        .min_columns(3)
        .max_columns(3)
        .single_click_activate(true)
        .build();
    grid.add_css_class("story-grid");
    grid.connect_activate(clone!(
        #[strong]
        state,
        move |grid, position| {
            let Some(session) = state.chat.session() else {
                return;
            };
            let ids = state.story_ids();
            let Some(activated) = ids.get(position as usize).copied() else {
                return;
            };
            let (ids, index) = viewer_order(&ids, activated);
            if let Some(entry) = ChatEntry::new(state.chat.id(), ids, index) {
                super::StoryViewer::present_sequence(grid, &session, vec![entry], 0);
            }
        }
    ));

    let scrolled = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&grid)
        .build();
    scrolled.connect_edge_reached(clone!(
        #[strong]
        state,
        move |_, position| {
            if position == gtk::PositionType::Bottom {
                state.load_more();
            }
        }
    ));

    stack.add_named(&status, Some("empty"));
    stack.add_named(&scrolled, Some("grid"));
    stack.set_visible_child_name("empty");
    // The request waits until the grid is really shown (a profile tab that
    // is never opened costs nothing). The handler only borrows the state:
    // the factory and the grid own it.
    stack.connect_map(clone!(
        #[weak]
        state,
        move |_| {
            if state.store.n_items() == 0 {
                state.load_more();
            }
        }
    ));

    stack.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_keep_story_proportions() {
        assert_eq!(cell_height(90), 160);
        assert_eq!(cell_height(153), 272);
        assert_eq!(cell_height(0), 0);
        assert_eq!(cell_height(-1), 0);
    }

    #[test]
    fn paging_continues_from_the_oldest_story() {
        assert_eq!(next_from_story_id(&[9, 8, 5], 0), Some(5));
        assert_eq!(next_from_story_id(&[4, 3], 5), Some(3));
        // Pinned stories first: the cursor is still the oldest of the page.
        assert_eq!(next_from_story_id(&[2, 9, 8], 0), Some(2));
        // An empty page, or one that does not advance, ends the paging.
        assert_eq!(next_from_story_id(&[], 5), None);
        assert_eq!(next_from_story_id(&[5], 5), None);
        assert_eq!(next_from_story_id(&[7], 5), None);
    }

    #[test]
    fn viewer_plays_chronologically_from_the_activated_story() {
        // Grid order: pinned 3 first, then newest to oldest.
        let (ids, index) = viewer_order(&[3, 9, 8, 5], 8);
        assert_eq!(ids, [3, 5, 8, 9]);
        assert_eq!(index, 2);
        let (ids, index) = viewer_order(&[3, 9, 3], 3);
        assert_eq!(ids, [3, 9]);
        assert_eq!(index, 0);
        assert_eq!(viewer_order(&[4, 2], 77), (vec![2, 4], 0));
    }

    #[test]
    fn stories_without_an_image_have_no_thumbnail() {
        use tdlib::enums::StoryContent;

        assert_eq!(thumbnail_file(&StoryContent::Unsupported), None);
        assert_eq!(thumbnail_file(&StoryContent::Live(Default::default())), None);
        assert_eq!(thumbnail_file(&StoryContent::Photo(Default::default())), None);
    }
}
