use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::base::MessageHandler;
use crate::model;
use crate::model::auto_download::MediaKind;
use crate::ui::session::content::media;
use crate::ui;
use crate::ui::playback::GatedMedia;
use crate::ui::playback::Priority;
use crate::utils;
use crate::utils::playlist::format_clock;

/// TDLib download priority (1–32) of a video the user asked to play in the feed.
const INLINE_DOWNLOAD_PRIORITY: i32 = 8;

/// What the inline player of a video bubble is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum InlineState {
    /// The still thumbnail with a play button.
    #[default]
    Idle,
    /// The file is downloading; the button cancels.
    Downloading,
    /// The video plays muted in place; a click opens the viewer.
    Playing,
}

/// The thumbnail badge of a video: its duration and, when known, its size.
fn video_badge(duration: i32, size: i64) -> String {
    let duration = format_clock(f64::from(duration));
    if size > 0 {
        format!("{duration} · {}", glib::format_size(size as u64))
    } else {
        duration
    }
}

/// Download progress as a fraction, when the total size is known.
fn download_fraction(file: &tdlib::types::File) -> Option<f64> {
    let total = if file.size > 0 {
        file.size
    } else {
        file.expected_size
    };
    (total > 0).then(|| (file.local.downloaded_size as f64 / total as f64).clamp(0.0, 1.0))
}

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/video.ui")]
    #[properties(wrapper_type = super::MessageVideo)]
    pub(crate) struct MessageVideo {
        pub(super) handler: MessageHandler,
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) generation: Cell<u64>,
        pub(super) demand: Cell<bool>,
        /// The inline player: a GIF that plays by itself, or a video the
        /// user started. It decides when a pipeline exists (see
        /// `ui::playback`).
        pub(super) gated: OnceCell<GatedMedia>,
        pub(super) inline_state: Cell<InlineState>,
        /// The message whose GIF the user asked for by clicking it, which
        /// overrides the auto-download settings.
        pub(super) requested_message: Cell<Option<i64>>,
        /// The badge text of the idle thumbnail (duration and size).
        pub(super) badge: RefCell<String>,
        /// The message whose file could not be played here (no media
        /// backend, no decoder for the codec, a broken file): it keeps its
        /// still with a play glyph instead of trying again on every update.
        pub(super) unplayable_message: Cell<Option<i64>>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) picture: TemplateChild<ui::MediaPicture>,
        #[template_child]
        pub(super) indicator: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) progress_bar: TemplateChild<gtk::ProgressBar>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideo {
        const NAME: &'static str = "PaplMessageVideo";
        type Type = super::MessageVideo;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageVideo {
        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            self.derived_set_property(id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            self.derived_property(id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();

            let gated = GatedMedia::new(
                &*self.picture,
                clone!(
                    #[weak(rename_to = obj)]
                    self,
                    move |paintable| {
                        // A stream can report itself prepared with nothing
                        // to draw (audio only, or no decoder for the video
                        // track): the still is the better picture then.
                        if paintable
                            .downcast_ref::<gtk::MediaStream>()
                            .is_some_and(|stream| !stream.has_video())
                        {
                            obj.obj().playback_failed_later();
                            return;
                        }
                        obj.picture.set_paintable(Some(paintable))
                    }
                ),
            );
            gated.set_configure(clone!(
                #[weak(rename_to = obj)]
                self,
                move |media| {
                    // GTK without a media module, or GStreamer without the
                    // codec, reports an error and never a frame.
                    media.connect_error_notify(clone!(
                        #[weak]
                        obj,
                        move |media| {
                            if media.error().is_some()
                                && obj.gated().media().as_ref() == Some(media)
                            {
                                obj.obj().playback_failed_later();
                            }
                        }
                    ));
                    obj.obj().follow_inline_video(media)
                }
            ));
            // A video the user started that stayed out of sight (or behind
            // a locked screen) for longer than the grace goes back to its
            // thumbnail; a GIF keeps its last frame and starts over later.
            gated.set_on_released(clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    if obj.inline_state.get() == InlineState::Playing
                        && let Some(message) = obj.message.upgrade()
                    {
                        obj.obj()
                            .update_content(message.content().0, &message.chat_().session_());
                    }
                }
            ));
            let _ = self.gated.set(gated);

            // A single primary click opens the video or GIF in the fullscreen viewer. Full
            // videos are only downloaded on demand — there, or by the play button for
            // muted inline playback — to avoid eagerly fetching every video in view
            // (see issue #410). The `n_press` guard leaves double-click free for the
            // row's reply gesture, matching the photo widget.
            let gesture = gtk::GestureClick::new();
            gesture.set_button(1);
            gesture.connect_released(clone!(
                #[weak(rename_to = obj)]
                self,
                move |gesture, n_press, _, _| {
                    if n_press != 1 {
                        return;
                    }
                    let Some(message) = obj.message.upgrade() else {
                        return;
                    };
                    if let Some(window) = utils::ancestor::<_, ui::Window>(&*obj.obj()) {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        // A GIF the auto-download settings held back is
                        // fetched now that the user asked for it.
                        if matches!(
                            message.content().0,
                            tdlib::enums::MessageContent::MessageAnimation(_)
                        ) && !obj.gated().has_source()
                            && obj.requested_message.replace(Some(message.id()))
                                != Some(message.id())
                        {
                            obj.obj()
                                .update_content(message.content().0, &message.chat_().session_());
                        }
                        // The viewer takes over with sound: stop the muted
                        // inline playback and go back to the thumbnail.
                        if obj.inline_state.get() == InlineState::Playing {
                            obj.obj()
                                .update_content(message.content().0, &message.chat_().session_());
                        }
                        window.open_media_viewer(&message);
                    }
                }
            ));
            self.picture.add_controller(gesture);

            self.play_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| obj.obj().on_play_clicked()
            ));
        }
    }

    impl MessageVideo {
        pub(super) fn gated(&self) -> &GatedMedia {
            self.gated.get().expect("the player is set in constructed()")
        }

        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }

    impl WidgetImpl for MessageVideo {
        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            // Back within the grace: the paused pipeline takes up where it
            // was instead of being built again.
            if self.gated().media().is_some() {
                self.gated().attach();
                return;
            }
            if let Some(message) = self.message.upgrade() {
                self.obj()
                    .update_content(message.content().0, &message.chat_().session_());
            }
        }

        fn unmap(&self) {
            self.demand.set(false);
            self.generation.set(self.generation.get().wrapping_add(1));
            // Pauses now and releases the pipeline after a short grace.
            self.gated().detach();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageVideo {}
}

glib::wrapper! {
    pub(crate) struct MessageVideo(ObjectSubclass<imp::MessageVideo>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVideo {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        let old_message = imp.message.upgrade();
        if old_message.as_ref() == Some(message) {
            return;
        }

        imp.handler.disconnect();

        imp.message_bubble.update_from_message(message, true);

        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                obj.update_content(message.content().0, &message.chat_().session_());
            }
        ));
        imp.handler.set(message, handler_id);

        imp.message.set(Some(message));
        self.update_content(message.content().0, &message.chat_().session_());

        self.notify("message");
    }
}

impl MessageVideo {
    fn update_content(
        &self,
        content: tdlib::enums::MessageContent,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let generation = imp.generation.get();
        imp.gated().clear();

        match content {
            tdlib::enums::MessageContent::MessageAnimation(data) => {
                imp.indicator.set_label("GIF");
                imp.play_button.set_visible(false);
                imp.progress_bar.set_visible(false);
                imp.inline_state.set(InlineState::Idle);
                imp.message_bubble
                    .set_label(utils::parse_formatted_text(data.caption));
                imp.picture
                    .set_aspect_ratio(data.animation.width as f64 / data.animation.height as f64);

                if !imp.demand.get() {
                    return;
                }

                // The still: what a GIF shows until it gets its turn to
                // play, and while it has none (see `ui::playback`).
                imp.picture
                    .set_paintable(minithumbnail_texture(data.animation.minithumbnail).as_ref());
                if let Some(thumbnail) = data.animation.thumbnail.filter(|thumbnail| {
                    matches!(
                        thumbnail.format,
                        tdlib::enums::ThumbnailFormat::Jpeg
                            | tdlib::enums::ThumbnailFormat::Png
                            | tdlib::enums::ThumbnailFormat::Webp
                    )
                }) {
                    self.load_thumbnail(thumbnail.file, generation, session);
                }

                // A GIF that cannot be played here stays a still with a
                // play glyph; a click opens it in the viewer.
                if self.is_unplayable() {
                    imp.play_button
                        .set_icon_name("media-playback-start-symbolic");
                    imp.play_button.set_tooltip_text(Some(&gettext("Open")));
                    imp.play_button.set_visible(true);
                    return;
                }

                // GIFs are small; keep auto-playing them inline (muted, looping).
                let file = data.animation.animation;
                if file.local.is_downloading_completed && !file.local.path.is_empty() {
                    self.load_animation(&file.local.path, file.id, generation);
                } else {

                    // The auto-download settings decide, unless the user
                    // asked for this GIF by clicking it.
                    let message = imp.message.upgrade();
                    let requested = message
                        .as_ref()
                        .is_some_and(|m| imp.requested_message.get() == Some(m.id()));
                    let allowed = message.as_ref().is_none_or(|m| {
                        media::may_auto_download(m, MediaKind::Video, media::file_size(&file))
                    });
                    if !requested && !allowed {
                        return;
                    }

                    let file_id = file.id;
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        #[weak]
                        session,
                        async move {
                            match session.download_file(file_id).await {
                                Ok(file) if file.local.is_downloading_completed => {
                                    obj.load_animation(&file.local.path, file_id, generation)
                                }
                                Ok(_) => log::debug!("GIF {file_id} download did not complete"),
                                Err(e) => log::warn!("Failed to download a GIF: {e:?}"),
                            }
                        }
                    ));
                }
            }
            tdlib::enums::MessageContent::MessageVideo(data) => {
                let size = if data.video.video.size > 0 {
                    data.video.video.size
                } else {
                    data.video.video.expected_size
                };
                imp.badge.replace(video_badge(data.video.duration, size));
                self.set_inline_state(InlineState::Idle);
                imp.message_bubble
                    .set_label(utils::parse_formatted_text(data.caption));
                imp.picture
                    .set_aspect_ratio(data.video.width as f64 / data.video.height as f64);

                if !imp.demand.get() {
                    return;
                }

                // Videos play inline only on request (the play button); a click on
                // the picture opens the fullscreen viewer. Show the blurred
                // minithumbnail instantly, then the crisp thumbnail.
                imp.picture
                    .set_paintable(minithumbnail_texture(data.video.minithumbnail).as_ref());
                if let Some(thumbnail) = data.video.thumbnail {
                    self.load_thumbnail(thumbnail.file, generation, session);
                }
            }
            // Content can change in place (e.g. a TTL video becoming
            // `MessageExpiredVideo`); the row is rebound elsewhere, so just skip.
            _ => {}
        }
    }

    fn load_animation(&self, path: &str, file_id: i32, generation: u64) {
        // A download that stopped early reports no path; a stream of ""
        // would show a blank picture.
        if path.is_empty() {
            return;
        }
        if !self.is_current(file_id, generation) {
            return;
        }

        // Muted and looping, when it is this GIF's turn.
        let gated = self.imp().gated();
        gated.set_source(path, true, Priority::Autoplay);
        gated.attach();
    }

    /// Downloads (if needed) and decodes a video's static thumbnail, replacing the
    /// blurred minithumbnail with a crisp still. Videos no longer play inline, so this
    /// is what the bubble shows.
    fn load_thumbnail(
        &self,
        file: tdlib::types::File,
        generation: u64,
        session: &model::ClientStateSession,
    ) {
        // The still is decoded once for every row that shows this file; a
        // row that comes back paints it in this call, without the blur.
        let key = utils::texture_cache::TextureKey::fitted(session.client_().id(), file.id, None);
        if let Some(texture) = utils::texture_cache::cached(STILL_POOL, &key) {
            self.imp().picture.set_paintable(Some(&texture));
            return;
        }
        if file.local.is_downloading_completed {
            self.decode_thumbnail(key, file.local.path, generation);
        } else {
            let file_id = file.id;
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                async move {
                    match session.download_file(file_id).await {
                        Ok(file) => obj.decode_thumbnail(key, file.local.path, generation),
                        Err(e) => log::warn!("Failed to download a video thumbnail: {e:?}"),
                    }
                }
            ));
        }
    }

    fn decode_thumbnail(
        &self,
        key: utils::texture_cache::TextureKey,
        path: String,
        generation: u64,
    ) {
        if !self.is_generation_current(generation) {
            return;
        }
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                if let Some(texture) = utils::texture_cache::load(STILL_POOL, key, path).await {
                    // A video that plays already is not covered again.
                    let playing = obj
                        .imp()
                        .gated()
                        .media()
                        .is_some_and(|media| media.is_prepared());
                    if obj.is_generation_current(generation) && !playing {
                        obj.imp().picture.set_paintable(Some(&texture));
                    }
                }
            }
        ));
    }

    fn is_unplayable(&self) -> bool {
        let imp = self.imp();
        let unplayable = imp.unplayable_message.get();
        unplayable.is_some() && unplayable == imp.message.upgrade().map(|message| message.id())
    }

    /// The pipeline of the current message gave up. Goes back to the still
    /// (and, for a GIF, shows the play glyph) from an idle callback: this is
    /// called from the stream's own signal, and the way back releases it.
    fn playback_failed_later(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let message_id = message.id();
        if imp.unplayable_message.replace(Some(message_id)) == Some(message_id) {
            return;
        }
        log::warn!(
            "Message {message_id}: the video cannot be played here, showing its still"
        );
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                let Some(message) = obj.imp().message.upgrade() else {
                    return;
                };
                if message.id() == message_id {
                    obj.update_content(message.content().0, &message.chat_().session_());
                }
            }
        ));
    }

    /// Whether an in-flight load still applies: the row is mapped, on-demand, and its
    /// content has not been rebound (generation unchanged) since the load started.
    fn is_generation_current(&self, generation: u64) -> bool {
        let imp = self.imp();
        imp.demand.get() && self.is_mapped() && imp.generation.get() == generation
    }

    fn is_current(&self, file_id: i32, generation: u64) -> bool {
        if !self.is_generation_current(generation) {
            return false;
        }
        self.imp()
            .message
            .upgrade()
            .is_some_and(|message| match message.content().0 {
                tdlib::enums::MessageContent::MessageAnimation(data) => {
                    data.animation.animation.id == file_id
                }
                tdlib::enums::MessageContent::MessageVideo(data) => data.video.video.id == file_id,
                _ => false,
            })
    }

    /// Switches the overlay controls to `state`.
    fn set_inline_state(&self, state: InlineState) {
        let imp = self.imp();
        imp.inline_state.set(state);
        match state {
            InlineState::Idle => {
                imp.indicator.set_label(&imp.badge.borrow());
                imp.play_button
                    .set_icon_name("media-playback-start-symbolic");
                imp.play_button.set_tooltip_text(Some(&gettext("Play")));
                imp.play_button.set_visible(true);
                imp.progress_bar.set_visible(false);
            }
            InlineState::Downloading => {
                imp.play_button.set_icon_name("process-stop-symbolic");
                imp.play_button
                    .set_tooltip_text(Some(&gettext("Cancel Download")));
                imp.play_button.set_visible(true);
                imp.progress_bar.set_fraction(0.0);
                imp.progress_bar.set_visible(true);
            }
            InlineState::Playing => {
                imp.play_button.set_visible(false);
                imp.progress_bar.set_fraction(0.0);
                imp.progress_bar.set_visible(true);
            }
        }
    }

    /// The play button: starts muted inline playback (downloading the file
    /// first, with progress), or cancels a running download.
    fn on_play_clicked(&self) {
        let imp = self.imp();
        if !imp.demand.get() || !self.is_mapped() {
            return;
        }
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let data = match message.content().0 {
            tdlib::enums::MessageContent::MessageVideo(data) => data,
            // The glyph of a GIF that does not play inline.
            tdlib::enums::MessageContent::MessageAnimation(_) => {
                if let Some(window) = utils::ancestor::<_, ui::Window>(self) {
                    window.open_media_viewer(&message);
                }
                return;
            }
            _ => return,
        };
        let file = data.video.video;
        let session = message.chat_().session_();

        match imp.inline_state.get() {
            InlineState::Downloading => {
                // The download callback sees the stop and returns to idle.
                session.cancel_download_file(file.id);
                return;
            }
            InlineState::Playing => return,
            InlineState::Idle => {}
        }

        let generation = imp.generation.get();
        if file.local.is_downloading_completed && !file.local.path.is_empty() {
            self.play_inline(&file.local.path, file.id, generation);
            return;
        }

        self.set_inline_state(InlineState::Downloading);
        self.show_download_progress(&file);
        // Non-blocking download of the whole file (offset 0); every
        // `updateFile` lands in the closure until the download stops.
        session.download_file_with_priority_updates(
            file.id,
            INLINE_DOWNLOAD_PRIORITY,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |file| {
                    if !obj.is_current(file.id, generation)
                        || obj.imp().inline_state.get() != InlineState::Downloading
                    {
                        return;
                    }
                    if file.local.is_downloading_completed {
                        obj.play_inline(&file.local.path, file.id, generation);
                    } else if file.local.is_downloading_active {
                        obj.show_download_progress(&file);
                    } else {
                        obj.set_inline_state(InlineState::Idle);
                    }
                }
            ),
        );
    }

    fn show_download_progress(&self, file: &tdlib::types::File) {
        let imp = self.imp();
        match download_fraction(file) {
            Some(fraction) => {
                imp.progress_bar.set_fraction(fraction);
                imp.indicator.set_label(&format!(
                    "{}% · {}",
                    (fraction * 100.0).round() as i32,
                    imp.badge.borrow()
                ));
            }
            None => imp.progress_bar.pulse(),
        }
    }

    /// Plays the downloaded video muted inside the bubble, with a position
    /// bar and the remaining time in the badge; at the end the thumbnail
    /// comes back.
    fn play_inline(&self, path: &str, file_id: i32, generation: u64) {
        // A download that stopped early reports no path; a stream of ""
        // would show a blank picture.
        if path.is_empty() {
            return;
        }
        let imp = self.imp();
        if !self.is_current(file_id, generation) {
            return;
        }

        self.set_inline_state(InlineState::Playing);
        let gated = imp.gated();
        gated.set_source(path, false, Priority::Requested);
        gated.attach();
    }

    /// Connects the position bar and the end of playback to a pipeline built
    /// for a video the user started. GIFs loop and show neither.
    fn follow_inline_video(&self, media: &gtk::MediaFile) {
        if self.imp().inline_state.get() != InlineState::Playing {
            return;
        }
        media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if imp.gated().media().as_ref() != Some(media) {
                    return;
                }
                let duration = media.duration();
                if duration > 0 {
                    let position = media.timestamp().clamp(0, duration);
                    imp.progress_bar
                        .set_fraction(position as f64 / duration as f64);
                    imp.indicator
                        .set_label(&format_clock((duration - position) as f64 / 1_000_000.0));
                }
            }
        ));
        media.connect_ended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                let imp = obj.imp();
                if !media.is_ended() || imp.gated().media().as_ref() != Some(media) {
                    return;
                }
                if let Some(message) = imp.message.upgrade() {
                    obj.update_content(message.content().0, &message.chat_().session_());
                }
            }
        ));
    }
}

const STILL_POOL: utils::texture_cache::Pool = utils::texture_cache::Pool::Media;

fn minithumbnail_texture(
    minithumbnail: Option<tdlib::types::Minithumbnail>,
) -> Option<gdk::Texture> {
    minithumbnail
        .as_ref()
        .and_then(utils::texture_cache::minithumbnail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badge_shows_duration_and_size() {
        assert_eq!(video_badge(75, 0), "1:15");
        assert_eq!(video_badge(3725, 0), "1:02:05");
        let badge = video_badge(75, 5_000_000);
        assert!(badge.starts_with("1:15 · "), "{badge}");
        assert!(badge.contains("MB"), "{badge}");
    }

    #[test]
    fn download_fraction_needs_a_total() {
        let mut file = tdlib::types::File::default();
        assert_eq!(download_fraction(&file), None);
        file.expected_size = 200;
        file.local.downloaded_size = 50;
        assert_eq!(download_fraction(&file), Some(0.25));
        file.size = 100;
        assert_eq!(download_fraction(&file), Some(0.5));
        file.local.downloaded_size = 500;
        assert_eq!(download_fraction(&file), Some(1.0));
    }
}
