//! The fullscreen media viewer: one photo, video or GIF at a time on a
//! zoomable canvas, with gallery navigation across the chat's photo and video
//! messages, a sender/date header, the caption, download progress and video
//! transport controls.
//!
//! Not implemented: playback speed. `GtkMediaStream` has no rate API and the
//! GStreamer pipeline behind `GtkMediaFile` is private, so 0.5–2× would need
//! a direct GStreamer dependency.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashMap;

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use gtk::graphene;
use gtk::subclass::prelude::*;

use super::media::actions;
use super::media::zoom_picture::ZoomPicture;
use crate::model;
use crate::strings;
use crate::ui;
use crate::utils;
use crate::utils::playlist::format_clock;
use crate::utils::viewer_math;
use crate::utils::viewer_math::Gallery;
use crate::utils::viewer_math::Swipe;

// Peak-memory fallback cap for decoding a full-resolution photo. Telegram caps
// uploaded photos well below this, so the sized path is only ever reached for
// pathological originals that exceed the decoder's allocation budget.
const FALLBACK_MAX_DIMENSION: u32 = 7680;

/// How many neighbours one `searchChatMessages` request asks for.
const GALLERY_PAGE: i32 = 40;
/// Load the next page when this few items are left on one side.
const GALLERY_MARGIN: usize = 3;
/// TDLib download priority of the item on screen (1–32, higher first).
const VIEWER_DOWNLOAD_PRIORITY: i32 = 32;

/// Which neighbours a gallery request fetches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GalleryPage {
    Around,
    Older,
    Newer,
}

mod imp {
    use super::*;

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/media_viewer.ui")]
    pub(crate) struct MediaViewer {
        pub(super) message: RefCell<Option<model::Message>>,
        /// A gallery of plain photos (profile photos) shown instead of a
        /// message, the index of the one on screen, and the session whose
        /// files they are. Empty while a message is shown.
        pub(super) photos: RefCell<Vec<tdlib::types::Photo>>,
        pub(super) photo_index: Cell<usize>,
        pub(super) photo_session: RefCell<Option<model::ClientStateSession>>,
        /// Ordered ids of the chat's photo/video messages around `message`,
        /// and the message objects behind them.
        pub(super) gallery: RefCell<Gallery>,
        pub(super) items: RefCell<HashMap<i64, model::Message>>,
        pub(super) loading_older: Cell<bool>,
        pub(super) loading_newer: Cell<bool>,
        /// Bumped on every open and close: a gallery page that arrives for a
        /// previous session of the viewer is dropped.
        pub(super) epoch: Cell<u64>,
        /// Bumped on every shown item: downloads and decodes of a previous
        /// item are dropped.
        pub(super) generation: Cell<u64>,
        pub(super) media: RefCell<Option<gtk::MediaFile>>,
        /// The video was playing when the window stopped being looked at
        /// (covered, locked, blanked) and was paused for that: it goes on
        /// when the window is back (`ui::activity`).
        pub(super) gate_paused: Cell<bool>,
        /// Whether the current item has transport controls (a video, not a GIF).
        pub(super) is_video: Cell<bool>,
        /// Duration from the message, used until the stream reports its own.
        pub(super) fallback_duration: Cell<f64>,
        /// Volume chosen in the viewer; kept across items.
        pub(super) volume: Cell<f64>,
        /// The viewer put the window into fullscreen and must undo it.
        pub(super) fullscreened: Cell<bool>,
        pub(super) open_animation: RefCell<Option<adw::SpringAnimation>>,
        // Open-animation progress: 0 at the start of the reveal, settling at 1 (the spring
        // overshoots slightly past 1 for the springy feel). 1 means "not animating", so the
        // snapshot override takes its cheap early-out path.
        pub(super) progress: Cell<f64>,
        #[template_child]
        pub(super) canvas: TemplateChild<ZoomPicture>,
        #[template_child]
        pub(super) sender_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) date_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) previous_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) next_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) progress_box: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) progress_bar: TemplateChild<gtk::ProgressBar>,
        #[template_child]
        pub(super) progress_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) caption_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) video_controls: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) position_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) duration_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) seek_adjustment: TemplateChild<gtk::Adjustment>,
        #[template_child]
        pub(super) volume_button: TemplateChild<gtk::ScaleButton>,
        #[template_child]
        pub(super) fullscreen_button: TemplateChild<gtk::Button>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaViewer {
        const NAME: &'static str = "PaplMediaViewer";
        type Type = super::MediaViewer;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            ZoomPicture::ensure_type();
            klass.bind_template();
            klass.bind_template_callbacks();
            klass.set_css_name("mediaviewer");

            klass.install_action("media-viewer.previous", None, |obj, _, _| obj.navigate(-1));
            klass.install_action("media-viewer.next", None, |obj, _, _| obj.navigate(1));
            klass.install_action("media-viewer.zoom-in", None, |obj, _, _| {
                obj.imp().canvas.zoom_by(viewer_math::ZOOM_STEP)
            });
            klass.install_action("media-viewer.zoom-out", None, |obj, _, _| {
                obj.imp().canvas.zoom_by(1.0 / viewer_math::ZOOM_STEP)
            });
            klass.install_action("media-viewer.rotate", None, |obj, _, _| {
                obj.imp().canvas.rotate(1)
            });
            klass.install_action("media-viewer.toggle-playback", None, |obj, _, _| {
                obj.toggle_playback()
            });
            klass.install_action("media-viewer.fullscreen", None, |obj, _, _| {
                obj.toggle_fullscreen()
            });
            klass.install_action("media-viewer.save-as", None, |obj, _, _| {
                let canvas = &*obj.imp().canvas;
                if let Some(message) = obj.current_message() {
                    actions::save_as(canvas, &message);
                } else if let Some((session, file, name)) = obj.current_photo_file() {
                    actions::save_file_as(canvas, &session, file, name);
                }
            });
            klass.install_action("media-viewer.copy-image", None, |obj, _, _| {
                let canvas = &*obj.imp().canvas;
                if let Some(message) = obj.current_message() {
                    actions::copy_image(canvas, &message);
                } else if let Some((session, file, _)) = obj.current_photo_file() {
                    actions::copy_file_image(canvas, &session, file);
                }
            });
            klass.install_action("media-viewer.open-external", None, |obj, _, _| {
                let canvas = &*obj.imp().canvas;
                if let Some(message) = obj.current_message() {
                    actions::open_external(canvas, &message);
                } else if let Some((session, file, _)) = obj.current_photo_file() {
                    actions::open_file_external(canvas, &session, file);
                }
            });
            klass.install_action("media-viewer.show-in-chat", None, |obj, _, _| {
                obj.show_in_chat()
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MediaViewer {
        fn constructed(&self) {
            self.parent_constructed();
            // A decoder runs on its own threads whether or not a frame is
            // shown: no playback in a window nobody looks at.
            ui::activity::bind_animate(&*self.obj(), |obj, animate| {
                let imp = obj.imp();
                let Some(media) = imp.media.borrow().clone() else {
                    imp.gate_paused.set(false);
                    return;
                };
                if !animate {
                    if media.is_playing() {
                        media.pause();
                        imp.gate_paused.set(true);
                    }
                } else if imp.gate_paused.replace(false) && !media.is_ended() {
                    media.play();
                }
            });
            self.progress.set(1.0);
            self.volume.set(1.0);
            self.volume_button.set_icons(&[
                "audio-volume-muted-symbolic",
                "audio-volume-high-symbolic",
                "audio-volume-low-symbolic",
                "audio-volume-medium-symbolic",
            ]);

            let obj = self.obj();
            self.canvas.connect_clicked(clone!(
                #[weak]
                obj,
                move |on_image| {
                    if !on_image {
                        obj.close();
                    } else if obj.imp().is_video.get() {
                        obj.toggle_playback();
                    }
                }
            ));
            self.canvas.connect_swipe(clone!(
                #[weak]
                obj,
                move |swipe| match swipe {
                    Swipe::Previous => obj.navigate(-1),
                    Swipe::Next => obj.navigate(1),
                    Swipe::Dismiss => obj.close(),
                }
            ));
        }

        fn dispose(&self) {
            let mut child = self.obj().first_child();
            while let Some(child_) = child {
                child = child_.next_sibling();
                child_.unparent();
            }
        }
    }

    impl WidgetImpl for MediaViewer {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let progress = self.progress.get();
            if progress >= 1.0 {
                self.parent_snapshot(snapshot);
                return;
            }

            let obj = self.obj();
            let width = obj.width() as f32;
            let height = obj.height() as f32;

            // Subtle "grow from the bottom": scale up from 96% about the bottom-centre
            // anchor while fading in. Driven by a spring, so it overshoots 1.0 a touch and
            // settles — a gentle pop rather than a bold zoom.
            //
            // Only the picture is scaled (by the canvas itself): labels drawn at a new
            // scale in every frame get a new font and new glyphs each time, which was
            // most of the paint of each frame. The header just fades in.
            snapshot.push_opacity(progress.clamp(0.0, 1.0));
            if scale_all() {
                let scale = reveal_scale(progress);
                snapshot.save();
                snapshot.translate(&graphene::Point::new(width / 2.0, height));
                snapshot.scale(scale, scale);
                snapshot.translate(&graphene::Point::new(-width / 2.0, -height));
                self.parent_snapshot(snapshot);
                snapshot.restore();
            } else {
                self.parent_snapshot(snapshot);
            }
            snapshot.pop();
        }
    }

    #[gtk::template_callbacks]
    impl MediaViewer {
        #[template_callback]
        fn on_key_pressed(
            &self,
            key: gdk::Key,
            _: u32,
            modifier: gdk::ModifierType,
            _: &gtk::EventControllerKey,
        ) -> glib::Propagation {
            let obj = self.obj();
            let control = modifier.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                gdk::Key::Escape => obj.close(),
                gdk::Key::Left | gdk::Key::KP_Left | gdk::Key::Page_Up => obj.navigate(-1),
                gdk::Key::Right | gdk::Key::KP_Right | gdk::Key::Page_Down => obj.navigate(1),
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => {
                    self.canvas.zoom_by(viewer_math::ZOOM_STEP)
                }
                gdk::Key::minus | gdk::Key::KP_Subtract => {
                    self.canvas.zoom_by(1.0 / viewer_math::ZOOM_STEP)
                }
                gdk::Key::_0 | gdk::Key::KP_0 => self.canvas.reset_zoom(),
                gdk::Key::r | gdk::Key::R if !control => self.canvas.rotate(1),
                gdk::Key::f | gdk::Key::F | gdk::Key::F11 if !control => obj.toggle_fullscreen(),
                gdk::Key::space if self.is_video.get() => obj.toggle_playback(),
                gdk::Key::c | gdk::Key::C if control => {
                    let _ = obj.activate_action("media-viewer.copy-image", None);
                }
                gdk::Key::s | gdk::Key::S if control => {
                    let _ = obj.activate_action("media-viewer.save-as", None);
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        }

        #[template_callback]
        fn on_close_clicked(&self) {
            self.obj().close();
        }

        /// The user moved the seek bar (`change-value` fires only for user
        /// input, never for our own position updates).
        #[template_callback]
        fn on_seek_change_value(
            &self,
            _: gtk::ScrollType,
            value: f64,
            _: &gtk::Scale,
        ) -> glib::Propagation {
            if let Some(media) = self.media.borrow().as_ref() {
                let seconds = value.clamp(0.0, self.seek_adjustment.upper());
                media.seek((seconds * 1_000_000.0) as i64);
                self.position_label.set_label(&format_clock(seconds));
            }
            glib::Propagation::Proceed
        }

        #[template_callback]
        fn on_volume_changed(&self, value: f64, _: &gtk::ScaleButton) {
            self.volume.set(value);
            if let Some(media) = self.media.borrow().as_ref() {
                media.set_volume(value);
                media.set_muted(value <= 0.0);
            }
        }
    }
}

/// Scale of the reveal at `progress` of the open animation: from 96% to 100%,
/// and no more once the spring has passed its end.
fn reveal_scale(progress: f64) -> f32 {
    if progress >= 1.0 {
        1.0
    } else {
        0.96 + 0.04 * progress as f32
    }
}

/// `PAPER_PLANE_VIEWER_SCALE_ALL=1`: the reveal scales the header too, as it
/// did before, for comparing the two on one build.
fn scale_all() -> bool {
    thread_local! {
        static ALL: bool = std::env::var_os("PAPER_PLANE_VIEWER_SCALE_ALL").is_some_and(|v| v == "1");
    }
    ALL.with(|all| *all)
}

glib::wrapper! {
    pub(crate) struct MediaViewer(ObjectSubclass<imp::MediaViewer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl MediaViewer {
    /// Opens the viewer on `message`, replacing whatever was showing. Only photo,
    /// video, and animation messages are supported; anything else closes the viewer.
    /// Photos and videos get the chat's other photos and videos as a gallery.
    pub(crate) fn open(&self, message: &model::Message) {
        self.teardown();

        let imp = self.imp();
        imp.epoch.set(imp.epoch.get().wrapping_add(1));
        imp.gallery.replace(Gallery::new(message.id()));
        imp.items.borrow_mut().insert(message.id(), message.clone());
        self.set_visible(true);
        self.grab_focus();

        if !self.show_item(message) {
            self.close();
            return;
        }

        self.animate_open();

        match message.content().0 {
            tdlib::enums::MessageContent::MessagePhoto(_)
            | tdlib::enums::MessageContent::MessageVideo(_) => {
                self.load_gallery(GalleryPage::Around);
            }
            // GIFs are not part of the photo/video search filter: no gallery.
            _ => {
                let mut gallery = imp.gallery.borrow_mut();
                gallery.reached_start = true;
                gallery.reached_end = true;
            }
        }
    }

    /// Opens the viewer on a gallery of plain photos that belong to no
    /// message (profile and chat photos), starting at `index`; `photos` are
    /// in the order the arrows walk them. The files are fetched through the
    /// session shown in the window.
    pub(crate) fn open_photos(&self, photos: Vec<tdlib::types::Photo>, index: usize) {
        self.teardown();

        let session = self
            .root()
            .and_downcast::<ui::Window>()
            .and_then(|window| utils::descendant::<_, ui::Session>(window.client_manager_view()))
            .and_then(|session| session.model());
        let Some(session) = session else {
            log::warn!("No session to open a photo gallery with");
            return;
        };
        if photos.is_empty() {
            return;
        }

        let imp = self.imp();
        imp.epoch.set(imp.epoch.get().wrapping_add(1));
        let index = index.min(photos.len() - 1);
        imp.photos.replace(photos);
        imp.photo_session.replace(Some(session));
        self.set_visible(true);
        self.grab_focus();

        self.show_plain_photo(index);
        self.animate_open();
    }

    /// Puts photo `index` of the plain gallery on screen.
    fn show_plain_photo(&self, index: usize) {
        let imp = self.imp();
        let Some(photo) = imp.photos.borrow().get(index).cloned() else {
            return;
        };
        let Some(session) = imp.photo_session.borrow().clone() else {
            return;
        };
        self.release_item();
        imp.photo_index.set(index);

        let count = imp.photos.borrow().len();
        imp.sender_label.set_label(&if count > 1 {
            // Translators: the position in a photo gallery, e.g. "2 of 7".
            utils::freplace(
                gettext("{index} of {count}"),
                &[
                    ("index", &(index + 1).to_string()),
                    ("count", &count.to_string()),
                ],
            )
        } else {
            gettext("Photo")
        });
        imp.date_label.set_label("");
        super::passive_links::install(&imp.caption_label);
        imp.caption_label.set_visible(false);

        self.action_set_enabled("media-viewer.save-as", true);
        self.action_set_enabled("media-viewer.copy-image", true);
        self.action_set_enabled("media-viewer.show-in-chat", false);

        self.show_photo(&session, photo);
        self.update_navigation();
    }

    /// The largest file of the plain photo on screen, with its session and a
    /// file name to export it under.
    fn current_photo_file(
        &self,
    ) -> Option<(model::ClientStateSession, tdlib::types::File, String)> {
        let imp = self.imp();
        let session = imp.photo_session.borrow().clone()?;
        let photos = imp.photos.borrow();
        let file = photos
            .get(imp.photo_index.get())?
            .sizes
            .last()?
            .photo
            .clone();
        let name = format!("photo_{}.jpg", file.id);
        Some((session, file, name))
    }

    /// Plays the subtle spring reveal (grow-from-bottom + fade). Driven per-frame through
    /// `progress`, which the `snapshot` override reads.
    fn animate_open(&self) {
        let imp = self.imp();
        if let Some(animation) = imp.open_animation.take() {
            animation.pause();
        }
        imp.progress.set(0.0);
        if !scale_all() {
            imp.canvas.set_reveal_scale(reveal_scale(0.0));
        }
        self.queue_draw();

        let target = adw::CallbackAnimationTarget::new(clone!(
            #[weak(rename_to = obj)]
            self,
            move |value| {
                let imp = obj.imp();
                imp.progress.set(value);
                if !scale_all() {
                    imp.canvas.set_reveal_scale(reveal_scale(value));
                }
                obj.queue_draw();
            }
        ));
        let animation = adw::SpringAnimation::new(
            self,
            0.0,
            1.0,
            adw::SpringParams::new(0.82, 1.0, 260.0),
            target,
        );
        animation.set_epsilon(0.001);
        animation.play();

        imp.open_animation.replace(Some(animation));
    }

    pub(crate) fn close(&self) {
        let imp = self.imp();
        self.teardown();
        imp.epoch.set(imp.epoch.get().wrapping_add(1));
        if imp.fullscreened.replace(false)
            && let Some(window) = self.root().and_downcast::<gtk::Window>()
        {
            window.unfullscreen();
        }
        self.set_visible(false);
    }

    /// Stops playback and releases the current stream, texture, gallery and message.
    /// Runs on close and at the start of every `open`, so nothing from a previous
    /// item leaks into the next.
    fn teardown(&self) {
        let imp = self.imp();
        if let Some(animation) = imp.open_animation.take() {
            animation.pause();
        }
        imp.progress.set(1.0);
        imp.canvas.set_reveal_scale(1.0);
        self.release_item();
        imp.message.replace(None);
        imp.photos.borrow_mut().clear();
        imp.photo_session.replace(None);
        imp.photo_index.set(0);
        imp.items.borrow_mut().clear();
        imp.gallery.replace(Gallery::default());
        imp.loading_older.set(false);
        imp.loading_newer.set(false);
    }

    /// Drops the stream and picture of the item on screen and invalidates its
    /// in-flight downloads and decodes.
    fn release_item(&self) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        if let Some(media) = imp.media.take() {
            utils::retire_media(&media);
        }
        imp.canvas.set_paintable(gdk::Paintable::NONE);
        imp.canvas.reset_view();
        imp.progress_box.set_visible(false);
        imp.video_controls.set_visible(false);
        imp.is_video.set(false);
    }

    fn current_message(&self) -> Option<model::Message> {
        self.imp().message.borrow().clone()
    }

    /// Puts `message` on screen. Returns `false` when its content is not
    /// something the viewer can show.
    fn show_item(&self, message: &model::Message) -> bool {
        let imp = self.imp();
        self.release_item();
        imp.message.replace(Some(message.clone()));

        imp.sender_label
            .set_label(&strings::message_sender(&message.sender(), true));
        imp.date_label
            .set_label(&strings::format_date_time(message.date()));

        let content = message.content().0;
        let caption = super::captioned_media_caption(&content)
            .cloned()
            .filter(|caption| !caption.text.is_empty());
        imp.caption_label.set_visible(caption.is_some());
        imp.caption_label
            .set_markup(&caption.map(utils::parse_formatted_text).unwrap_or_default());

        // Tell TDLib the media was opened: this is what starts the timer of
        // a self-destructing photo or video (`updateMessageContentOpened`).
        if matches!(
            content,
            tdlib::enums::MessageContent::MessagePhoto(_)
                | tdlib::enums::MessageContent::MessageVideo(_)
                | tdlib::enums::MessageContent::MessageAnimation(_)
        ) {
            let chat = message.chat_();
            let (chat_id, message_id) = (chat.id(), message.id());
            let client_id = chat.session_().client_().id();
            utils::spawn(async move {
                if let Err(e) =
                    tdlib::functions::open_message_content(chat_id, message_id, client_id).await
                {
                    log::debug!("openMessageContent failed: {}", e.message);
                }
            });
        }

        self.action_set_enabled("media-viewer.show-in-chat", true);
        // Protected content can be neither saved nor copied.
        let can_be_saved = message.can_be_saved();
        self.action_set_enabled("media-viewer.save-as", can_be_saved);
        self.action_set_enabled(
            "media-viewer.copy-image",
            can_be_saved && actions::has_copyable_image(&content),
        );

        match content {
            tdlib::enums::MessageContent::MessagePhoto(data) => {
                self.show_photo(&message.chat_().session_(), data.photo);
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                imp.is_video.set(true);
                imp.fallback_duration.set(f64::from(data.video.duration));
                self.show_video(
                    message,
                    data.video.video,
                    data.video.minithumbnail.as_ref(),
                    data.video.thumbnail.map(|thumbnail| thumbnail.file),
                    false,
                );
            }
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                self.show_video(
                    message,
                    data.animation.animation,
                    data.animation.minithumbnail.as_ref(),
                    data.animation
                        .thumbnail
                        .filter(|thumbnail| {
                            matches!(
                                thumbnail.format,
                                tdlib::enums::ThumbnailFormat::Jpeg
                                    | tdlib::enums::ThumbnailFormat::Png
                                    | tdlib::enums::ThumbnailFormat::Webp
                            )
                        })
                        .map(|thumbnail| thumbnail.file),
                    true,
                );
            }
            _ => return false,
        }

        self.update_navigation();
        true
    }

    // --- Gallery ---

    /// Moves to the older (`-1`) or newer (`1`) neighbour, if there is one.
    fn navigate(&self, direction: i32) {
        let imp = self.imp();
        let photo_count = imp.photos.borrow().len();
        if photo_count > 0 {
            let index = imp.photo_index.get();
            let target = if direction < 0 {
                index.checked_sub(1)
            } else {
                Some(index + 1).filter(|next| *next < photo_count)
            };
            if let Some(target) = target {
                self.show_plain_photo(target);
                self.grab_focus();
            }
            return;
        }
        let Some(current) = self.current_message() else {
            return;
        };
        let target = {
            let gallery = imp.gallery.borrow();
            if direction < 0 {
                gallery.previous(current.id())
            } else {
                gallery.next(current.id())
            }
        };
        let target = target.and_then(|id| imp.items.borrow().get(&id).cloned());
        if let Some(target) = target {
            if !self.show_item(&target) {
                // The neighbour stopped being viewable (expired, edited):
                // stay where we were.
                self.show_item(&current);
            }
            self.grab_focus();
        }
        self.load_gallery_if_near_edge();
    }

    fn update_navigation(&self) {
        let imp = self.imp();
        let (has_previous, has_next) = match self.current_message() {
            Some(message) => {
                let gallery = imp.gallery.borrow();
                (
                    gallery.previous(message.id()).is_some(),
                    gallery.next(message.id()).is_some(),
                )
            }
            None => {
                let count = imp.photos.borrow().len();
                let index = imp.photo_index.get();
                (count > 0 && index > 0, index + 1 < count)
            }
        };
        imp.previous_button.set_visible(has_previous);
        imp.next_button.set_visible(has_next);
        self.action_set_enabled("media-viewer.previous", has_previous);
        self.action_set_enabled("media-viewer.next", has_next);
    }

    fn load_gallery_if_near_edge(&self) {
        let imp = self.imp();
        let Some(current) = self.current_message() else {
            return;
        };
        let (before, after, reached_start, reached_end) = {
            let gallery = imp.gallery.borrow();
            let (before, after) = gallery.distance_to_edges(current.id());
            (before, after, gallery.reached_start, gallery.reached_end)
        };
        if before <= GALLERY_MARGIN && !reached_start {
            self.load_gallery(GalleryPage::Older);
        }
        if after <= GALLERY_MARGIN && !reached_end {
            self.load_gallery(GalleryPage::Newer);
        }
    }

    /// Fetches one page of the chat's photo and video messages with
    /// `searchChatMessages` (`searchMessagesFilterPhotoAndVideo`) and merges
    /// it into the gallery. The search covers the whole chat, also when the
    /// viewer was opened from a topic or a thread.
    fn load_gallery(&self, page: GalleryPage) {
        let imp = self.imp();
        let Some(current) = self.current_message() else {
            return;
        };
        let (from_message_id, offset) = {
            let gallery = imp.gallery.borrow();
            match page {
                GalleryPage::Around => (current.id(), -GALLERY_PAGE / 2),
                GalleryPage::Older => (gallery.first().unwrap_or(current.id()), 0),
                // A negative offset returns `from_message_id` and newer messages.
                GalleryPage::Newer => (gallery.last().unwrap_or(current.id()), -(GALLERY_PAGE - 1)),
            }
        };
        let (older, newer) = match page {
            GalleryPage::Around => (true, true),
            GalleryPage::Older => (true, false),
            GalleryPage::Newer => (false, true),
        };
        if (older && imp.loading_older.get()) || (newer && imp.loading_newer.get()) {
            return;
        }
        if older {
            imp.loading_older.set(true);
        }
        if newer {
            imp.loading_newer.set(true);
        }

        let chat = current.chat_();
        let session = chat.session_();
        let epoch = imp.epoch.get();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let result = tdlib::functions::search_chat_messages(
                    chat.id(),
                    None,
                    String::new(),
                    None,
                    from_message_id,
                    offset,
                    GALLERY_PAGE,
                    Some(tdlib::enums::SearchMessagesFilter::PhotoAndVideo),
                    session.client_().id(),
                )
                .await;

                let imp = obj.imp();
                if imp.epoch.get() != epoch {
                    return;
                }
                let found = match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => found,
                    Err(e) => {
                        log::warn!("Failed to load the media gallery: {}", e.message);
                        // Do not retry on every arrow press.
                        let mut gallery = imp.gallery.borrow_mut();
                        gallery.reached_start |= older;
                        gallery.reached_end |= newer;
                        drop(gallery);
                        imp.loading_older.set(imp.loading_older.get() && !older);
                        imp.loading_newer.set(imp.loading_newer.get() && !newer);
                        return;
                    }
                };

                // Sender chats must exist before the messages enter the model.
                session.ensure_sender_chats(found.messages.iter()).await;
                if imp.epoch.get() != epoch {
                    return;
                }

                let messages: Vec<model::Message> = found
                    .messages
                    .into_iter()
                    .map(|message| chat.upsert_message(message))
                    .collect();
                let (added_older, added_newer) = {
                    let mut items = imp.items.borrow_mut();
                    for message in &messages {
                        items.entry(message.id()).or_insert_with(|| message.clone());
                    }
                    let mut gallery = imp.gallery.borrow_mut();
                    let added = gallery.merge(messages.iter().map(|message| message.id()));
                    if older && added.0 == 0 {
                        gallery.reached_start = true;
                    }
                    if newer && added.1 == 0 {
                        gallery.reached_end = true;
                    }
                    added
                };
                log::debug!("media gallery {page:?}: +{added_older} older, +{added_newer} newer");
                if older {
                    imp.loading_older.set(false);
                }
                if newer {
                    imp.loading_newer.set(false);
                }
                obj.update_navigation();
            }
        ));
    }

    // --- Actions ---

    fn show_in_chat(&self) {
        let Some(message) = self.current_message() else {
            return;
        };
        let window = self.root().and_downcast::<ui::Window>();
        self.close();
        let session = window
            .and_then(|window| utils::descendant::<_, ui::Session>(window.client_manager_view()));
        if let Some(session) = session {
            session.select_chat_and_reveal(message.chat_().id(), message.id());
        }
    }

    fn toggle_fullscreen(&self) {
        let imp = self.imp();
        let Some(window) = self.root().and_downcast::<gtk::Window>() else {
            return;
        };
        if window.is_fullscreen() {
            window.unfullscreen();
            imp.fullscreened.set(false);
            imp.fullscreen_button
                .set_icon_name("view-fullscreen-symbolic");
        } else {
            window.fullscreen();
            imp.fullscreened.set(true);
            imp.fullscreen_button.set_icon_name("view-restore-symbolic");
        }
    }

    fn toggle_playback(&self) {
        let Some(media) = self.imp().media.borrow().clone() else {
            return;
        };
        if media.is_playing() {
            media.pause();
        } else {
            if media.is_ended() {
                media.seek(0);
            }
            media.play();
        }
    }

    // --- Download progress ---

    /// Whether work started for generation `generation` still applies.
    fn is_generation(&self, generation: u64) -> bool {
        self.is_visible() && self.imp().generation.get() == generation
    }

    fn set_download_progress(&self, file: &tdlib::types::File) {
        let imp = self.imp();
        let total = if file.size > 0 {
            file.size
        } else {
            file.expected_size
        };
        let downloaded = file.local.downloaded_size.max(0);
        if total > 0 {
            imp.progress_bar
                .set_fraction((downloaded as f64 / total as f64).clamp(0.0, 1.0));
            imp.progress_label.set_label(&format!(
                "{} / {}",
                glib::format_size(downloaded as u64),
                glib::format_size(total as u64)
            ));
        } else {
            imp.progress_bar.pulse();
            imp.progress_label
                .set_label(&glib::format_size(downloaded as u64));
        }
        imp.progress_box.set_visible(true);
    }

    /// Downloads `file` at the viewer's priority, showing progress, and calls
    /// `ready` with the local path once it is complete — unless the viewer
    /// has moved on to another item by then.
    fn with_local_file(
        &self,
        session: &model::ClientStateSession,
        file: tdlib::types::File,
        ready: impl Fn(&Self, String) + 'static,
    ) {
        if file.local.is_downloading_completed && !file.local.path.is_empty() {
            ready(self, file.local.path);
            return;
        }

        let generation = self.imp().generation.get();
        self.set_download_progress(&file);
        session.download_file_with_priority_updates(
            file.id,
            VIEWER_DOWNLOAD_PRIORITY,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |file| {
                    if !obj.is_generation(generation) {
                        return;
                    }
                    let imp = obj.imp();
                    if file.local.is_downloading_completed {
                        imp.progress_box.set_visible(false);
                        ready(&obj, file.local.path);
                    } else if file.local.is_downloading_active {
                        obj.set_download_progress(&file);
                    } else {
                        // Stopped without completing: cancelled or failed.
                        imp.progress_box.set_visible(false);
                        utils::show_toast(&*imp.canvas, gettext("Could not download the media"));
                    }
                }
            ),
        );
    }

    // --- Photo ---

    fn show_photo(&self, session: &model::ClientStateSession, photo: tdlib::types::Photo) {
        let imp = self.imp();

        // The largest size is last (TDLib returns them ascending); fullscreen wants it.
        let Some(size) = photo.sizes.last() else {
            log::warn!("A photo for the viewer has no available sizes");
            return;
        };
        let client_id = session.client_().id();
        let key = (client_id, size.photo.id);

        // Seen in the viewer a moment ago: there it is, nothing to wait for.
        if let Some(texture) = viewed_photo(key) {
            imp.canvas.set_paintable(Some(&texture));
            return;
        }

        // Until the full picture is decoded, show what the chat already
        // holds of this photo, sharp if smaller; the blurred minithumbnail
        // only when the chat has shown none of its sizes.
        let placeholder = photo
            .sizes
            .iter()
            .rev()
            .find_map(|size| {
                utils::texture_cache::cached_any_size(
                    utils::texture_cache::Pool::Media,
                    client_id,
                    size.photo.id,
                )
            })
            .or_else(|| photo.minithumbnail.as_ref().and_then(minithumbnail_texture));
        if let Some(texture) = placeholder {
            imp.canvas.set_paintable(Some(&texture));
        }

        let generation = imp.generation.get();
        self.with_local_file(session, size.photo.clone(), move |obj, path| {
            obj.decode_and_show(key, path, generation);
        });
    }

    fn decode_and_show(&self, key: (i32, i32), path: String, generation: u64) {
        if !self.is_generation(generation) {
            return;
        }
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                utils::mem_cache::miss(utils::mem_cache::Kind::Viewer);
                let result = gio::spawn_blocking(move || {
                    utils::decode_image_from_path(&path).or_else(|_| {
                        utils::decode_image_from_path_at_size(&path, Some(FALLBACK_MAX_DIMENSION))
                    })
                })
                .await;

                match result {
                    Ok(Ok(texture)) => {
                        let texture = texture.upcast::<gdk::Texture>();
                        keep_viewed_photo(key, &texture);
                        if obj.is_generation(generation) {
                            obj.imp().canvas.set_paintable(Some(&texture));
                        }
                    }
                    Ok(Err(e)) => log::warn!("Failed to decode a photo for the viewer: {e:?}"),
                    Err(e) => log::warn!("Photo decoder task failed: {e:?}"),
                }
            }
        ));
    }

    // --- Video ---

    /// Shows a video (with transport controls) or a GIF (`animation`: muted,
    /// looping, no controls). The whole file is downloaded first; playing
    /// while downloading is not supported.
    fn show_video(
        &self,
        message: &model::Message,
        file: tdlib::types::File,
        minithumbnail: Option<&tdlib::types::Minithumbnail>,
        thumbnail: Option<tdlib::types::File>,
        animation: bool,
    ) {
        let imp = self.imp();
        if let Some(texture) = minithumbnail.and_then(minithumbnail_texture) {
            imp.canvas.set_paintable(Some(&texture));
        }
        // The still the chat already shows (so it is on disk) stands in
        // until the stream has a frame, and for good when it never has one.
        if let Some((still_key, path)) = thumbnail
            .filter(|file| file.local.is_downloading_completed && !file.local.path.is_empty())
            .map(|file| {
                let key = utils::texture_cache::TextureKey::fitted(
                    message.chat_().session_().client_().id(),
                    file.id,
                    None,
                );
                (key, file.local.path)
            })
        {
            let generation = imp.generation.get();
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                async move {
                    // The chat row decoded this still under the same key.
                    let Some(texture) = utils::texture_cache::load(
                        utils::texture_cache::Pool::Media,
                        still_key,
                        path,
                    )
                    .await
                    else {
                        return;
                    };
                    let imp = obj.imp();
                    let playing = imp
                        .media
                        .borrow()
                        .as_ref()
                        .is_some_and(|media| media.is_prepared() && media.has_video());
                    if obj.is_generation(generation) && !playing {
                        imp.canvas.set_paintable(Some(&texture));
                    }
                }
            ));
        }

        if !animation {
            let duration = imp.fallback_duration.get();
            imp.seek_adjustment.set_upper(duration.max(1.0));
            imp.seek_adjustment.set_value(0.0);
            imp.position_label.set_label(&format_clock(0.0));
            imp.duration_label.set_label(&format_clock(duration));
            imp.play_button
                .set_icon_name("media-playback-start-symbolic");
            imp.video_controls.set_visible(true);
        }

        let generation = imp.generation.get();
        self.with_local_file(&message.chat_().session_(), file, move |obj, path| {
            obj.play_file(&path, generation, animation);
        });
    }

    fn play_file(&self, path: &str, generation: u64, animation: bool) {
        if !self.is_generation(generation) {
            return;
        }
        let imp = self.imp();

        let media = gtk::MediaFile::for_filename(path);
        if animation {
            media.set_muted(true);
            media.set_loop(true);
        } else {
            let volume = imp.volume.get();
            media.set_volume(volume);
            media.set_muted(volume <= 0.0);
        }

        // Keep the placeholder until the stream has a picture; an
        // unprepared stream, and one without a video track it can decode,
        // paints nothing.
        if media.is_prepared() && media.has_video() {
            imp.canvas.set_paintable(Some(&media));
        } else {
            media.connect_prepared_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    if media.is_prepared() && media.has_video() && obj.is_current_media(media) {
                        obj.imp().canvas.set_paintable(Some(media));
                    }
                }
            ));
        }
        // No media module, no decoder for the codec, a broken file: say so
        // instead of leaving a black stage with dead controls.
        media.connect_error_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if let Some(error) = media.error()
                    && obj.is_current_media(media)
                {
                    log::warn!("The viewer cannot play the media: {error}");
                    utils::show_toast(
                        &*obj.imp().canvas,
                        gettext("This video cannot be played here"),
                    );
                }
            }
        ));

        if !animation {
            media.connect_playing_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    if obj.is_current_media(media) {
                        obj.imp().play_button.set_icon_name(if media.is_playing() {
                            "media-playback-pause-symbolic"
                        } else {
                            "media-playback-start-symbolic"
                        });
                    }
                }
            ));
            media.connect_timestamp_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    if obj.is_current_media(media) {
                        let seconds = media.timestamp() as f64 / 1_000_000.0;
                        let imp = obj.imp();
                        imp.seek_adjustment.set_value(seconds);
                        imp.position_label.set_label(&format_clock(seconds));
                    }
                }
            ));
            media.connect_duration_notify(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    let seconds = media.duration() as f64 / 1_000_000.0;
                    if seconds > 0.0 && obj.is_current_media(media) {
                        let imp = obj.imp();
                        imp.seek_adjustment.set_upper(seconds);
                        imp.duration_label.set_label(&format_clock(seconds));
                    }
                }
            ));
        }

        imp.media.replace(Some(media.clone()));
        if ui::activity::should_animate(self) {
            imp.gate_paused.set(false);
            media.play();
        } else {
            // Opened behind something: starts when the window is looked at.
            imp.gate_paused.set(true);
        }
    }

    /// A retired stream can still notify for a moment; only the stream on
    /// screen may touch the controls.
    fn is_current_media(&self, media: &gtk::MediaFile) -> bool {
        self.imp().media.borrow().as_ref() == Some(media)
    }
}

thread_local! {
    /// The full-size pictures the viewer showed last, by client and file:
    /// going back and forth between neighbours, or opening the same photo
    /// again, decodes nothing. Apart from the chat's own pool, whose many
    /// small pictures a few of these would push out.
    static VIEWED: RefCell<utils::texture_cache::LruBytes<(i32, i32), gdk::Texture>> = {
        use utils::mem_cache;
        mem_cache::register(mem_cache::Pool {
            kind: mem_cache::Kind::Viewer,
            used: Box::new(|| VIEWED.with_borrow(|viewed| viewed.used())),
            set_budget: Box::new(|budget| {
                VIEWED.with_borrow_mut(|viewed| viewed.set_budget(budget))
            }),
            clear: Box::new(|| VIEWED.with_borrow_mut(|viewed| viewed.clear())),
        });
        // The last one is kept however large: closing and opening it again
        // is the common case.
        RefCell::new(
            utils::texture_cache::LruBytes::new(mem_cache::budget(mem_cache::Kind::Viewer))
                .with_min_entries(1),
        )
    };
}

fn viewed_photo(key: (i32, i32)) -> Option<gdk::Texture> {
    let texture = VIEWED.with_borrow_mut(|viewed| viewed.get(&key));
    if texture.is_some() {
        utils::mem_cache::hit(utils::mem_cache::Kind::Viewer);
    }
    texture
}

fn keep_viewed_photo(key: (i32, i32), texture: &gdk::Texture) {
    let cost = utils::texture_cache::texture_cost(texture.width(), texture.height());
    VIEWED.with_borrow_mut(|viewed| viewed.insert(key, texture.clone(), cost));
}

fn minithumbnail_texture(minithumbnail: &tdlib::types::Minithumbnail) -> Option<gdk::Texture> {
    utils::texture_cache::minithumbnail(minithumbnail)
}
