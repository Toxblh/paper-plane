use std::cell::Cell;
use std::cell::RefCell;
use std::sync::OnceLock;

use adw::prelude::*;
use adw::subclass::prelude::*;
use glib::clone;
use glib::subclass::Signal;
use gtk::gdk;
use gtk::gio;
use gtk::glib;

use super::sticker_cache;
use crate::model;
use crate::ui::activity;
use crate::ui::playback::GatedMedia;
use crate::ui::playback::Priority;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, glib::Properties)]
    #[properties(wrapper_type = super::Sticker)]
    pub(crate) struct Sticker {
        pub(super) file_id: Cell<i32>,
        pub(super) generation: Cell<u64>,
        pub(super) demand: Cell<bool>,
        pub(super) aspect_ratio: Cell<f64>,
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) sticker: RefCell<Option<tdlib::types::Sticker>>,
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        pub(super) looped: Cell<bool>,
        /// The player of a video (`Webm`) sticker; it decides when a
        /// pipeline exists (see `ui::playback`).
        pub(super) gated: RefCell<Option<GatedMedia>>,

        #[property(get, set = Self::set_longer_side_size)]
        pub(super) longer_side_size: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sticker {
        const NAME: &'static str = "PaplSticker";
        type Type = super::Sticker;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Sticker {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            // Emitted when a non-looped animation plays through to its last frame.
            SIGNALS.get_or_init(|| vec![Signal::builder("animation-finished").build()])
        }

        fn properties() -> &'static [glib::ParamSpec] {
            Self::derived_properties()
        }

        fn set_property(&self, id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            Self::derived_set_property(self, id, value, pspec)
        }

        fn property(&self, id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            Self::derived_property(self, id, pspec)
        }

        fn constructed(&self) {
            self.parent_constructed();
            // Animate only in a window somebody looks at: a covered window
            // or a locked screen leaves the sticker mapped.
            activity::bind_animate(&*self.obj(), |obj, animate| {
                if animate {
                    obj.resume_animation();
                } else {
                    obj.pause_animation();
                }
            });
        }

        fn dispose(&self) {
            self.generation.set(self.generation.get().wrapping_add(1));
            self.gated.take();
            if let Some(child) = self.child.replace(None) {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Sticker {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some(child) = &*self.child.borrow() {
                let _ = child.measure(orientation, for_size);
            }
            let size = self.longer_side_size.get();
            let aspect_ratio = self.aspect_ratio.get();
            let measured = if orientation == gtk::Orientation::Horizontal {
                if aspect_ratio >= 1.0 {
                    size
                } else {
                    (size as f64 * aspect_ratio) as i32
                }
            } else if aspect_ratio >= 1.0 {
                (size as f64 / aspect_ratio) as i32
            } else {
                size
            }
            .max(1);
            (measured, measured, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(child) = &*self.child.borrow() {
                child.allocate(width, height, baseline, None);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            // Playback follows through `activity::bind_animate`.
            self.obj().start_loading();
        }

        fn unmap(&self) {
            self.demand.set(false);
            self.generation.set(self.generation.get().wrapping_add(1));
            self.parent_unmap();
        }
    }

    impl Sticker {
        fn set_longer_side_size(&self, size: i32) {
            self.longer_side_size.set(size);
            self.obj().queue_resize();
        }
    }
}

glib::wrapper! {
    pub(crate) struct Sticker(ObjectSubclass<imp::Sticker>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Sticker {
    /// Connects to the one-shot completion signal, fired when a non-looped animation
    /// reaches its last frame. Never fires for looped or static stickers.
    pub(crate) fn connect_animation_finished<F: Fn(&Self) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("animation-finished", false, move |values| {
            let obj: Self = values[0].get().unwrap();
            f(&obj);
            None
        })
    }

    pub(crate) fn update_sticker(
        &self,
        sticker: tdlib::types::Sticker,
        looped: bool,
        session: model::ClientStateSession,
    ) {
        self.begin_update(&sticker);
        self.imp().sticker.replace(Some(sticker));
        self.imp().session.set(Some(&session));
        // The "loop animated stickers" setting and power saving apply to
        // every sticker and emoji, wherever it is shown.
        self.imp().looped.set(looped && activity::loop_stickers());
        if self.is_mapped() {
            self.imp().demand.set(true);
            self.start_loading();
        }
    }

    fn start_loading(&self) {
        let imp = self.imp();
        if imp.child.borrow().is_some() || !imp.demand.get() {
            return;
        }
        let Some(sticker) = imp.sticker.borrow().clone() else {
            return;
        };
        let Some(session) = imp.session.upgrade() else {
            return;
        };
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let file = sticker.sticker;
        let file_id = file.id;
        let format = sticker.format;
        let generation = imp.generation.get();
        let looped = imp.looped.get();
        // The still of a video sticker, for while it has no turn to play.
        let still = sticker.thumbnail.filter(|thumbnail| {
            matches!(format, tdlib::enums::StickerFormat::Webm)
                && matches!(
                    thumbnail.format,
                    tdlib::enums::ThumbnailFormat::Jpeg
                        | tdlib::enums::ThumbnailFormat::Png
                        | tdlib::enums::ThumbnailFormat::Webp
                )
        });
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                if let Some(path) = sticker_cache::download_sticker_path(file, &session).await {
                    obj.install_full_media(path, file_id, generation, looped, format)
                        .await;
                    if let Some(thumbnail) = still {
                        obj.load_video_still(thumbnail.file, file_id, generation, &session)
                            .await;
                    }
                }
            }
        ));
    }

    fn begin_update(&self, sticker: &tdlib::types::Sticker) {
        let imp = self.imp();
        imp.file_id.set(sticker.sticker.id);
        imp.generation.set(imp.generation.get().wrapping_add(1));
        imp.aspect_ratio
            .set(sticker.width as f64 / sticker.height.max(1) as f64);
        self.set_child(None);
    }

    async fn install_full_media(
        &self,
        path: String,
        file_id: i32,
        generation: u64,
        looped: bool,
        format: tdlib::enums::StickerFormat,
    ) {
        if !self.is_current(file_id, generation) {
            return;
        }
        let widget: gtk::Widget = match format {
            tdlib::enums::StickerFormat::Tgs => {
                let animation = rlt::Animation::from_filename(&path);
                animation.set_loop(looped);
                animation.use_cache(looped);
                // Only animate while on screen in a window somebody looks
                // at; `activity::bind_animate` drives play/pause afterwards.
                if activity::should_animate(self) {
                    animation.play();
                }
                if !looped {
                    // A one-shot: signal when it reaches the last frame. `rlt` pauses
                    // there (emitting notify::playing); `progress == 1.0` distinguishes
                    // that from a pause caused by scrolling off-screen mid-play.
                    animation.connect_notify_local(
                        Some("playing"),
                        clone!(
                            #[weak(rename_to = obj)]
                            self,
                            move |animation, _| {
                                if !animation.is_playing() && animation.progress() >= 1.0 {
                                    obj.emit_by_name::<()>("animation-finished", &[]);
                                }
                            }
                        ),
                    );
                }
                animation.upcast()
            }
            tdlib::enums::StickerFormat::Webp => {
                let target_size = self.longer_side_size().max(1) * self.scale_factor().max(1);
                let Some(session) = self.imp().session.upgrade() else {
                    return;
                };
                let key = sticker_cache::PreviewKey {
                    client_id: session.client_().id(),
                    file_id,
                    size: target_size,
                };
                // Reuse the decoded texture across ListView recycling so scrolling
                // back over a sticker never re-decodes.
                let cached = sticker_cache::cached_texture(sticker_cache::PreviewPool::Stickers, key);
                let texture = if let Some(texture) = cached {
                    texture
                } else {
                    utils::mem_cache::miss(utils::mem_cache::Kind::Stickers);
                    let permit = sticker_cache::acquire_decode().await;
                    if !self.is_current(file_id, generation) {
                        return;
                    }
                    let result = gio::spawn_blocking(move || {
                        utils::decode_image_from_path_at_size(&path, Some(target_size as u32))
                    })
                    .await;
                    drop(permit);
                    match result {
                        Ok(Ok(texture)) => {
                            let texture = texture.upcast::<gdk::Texture>();
                            sticker_cache::cache_texture(
                                sticker_cache::PreviewPool::Stickers,
                                key,
                                texture.clone(),
                            );
                            texture
                        }
                        Ok(Err(error)) => {
                            log::warn!(target: "strizh::sticker", "failed to decode sticker {file_id}: {error}");
                            return;
                        }
                        Err(_) => {
                            log::warn!(target: "strizh::sticker", "sticker decode task failed for {file_id}");
                            return;
                        }
                    }
                };
                let picture = gtk::Picture::new();
                picture.set_paintable(Some(&texture));
                picture.upcast()
            }
            tdlib::enums::StickerFormat::Webm => {
                // A video sticker is a GStreamer pipeline: it plays only
                // when `ui::playback` gives it a turn.
                let picture = gtk::Picture::new();
                picture.set_content_fit(gtk::ContentFit::Contain);
                picture.set_can_shrink(true);
                if self.is_current(file_id, generation) {
                    let gated = GatedMedia::new(self, {
                        let picture = picture.downgrade();
                        move |paintable| {
                            if let Some(picture) = picture.upgrade() {
                                picture.set_paintable(Some(paintable));
                            }
                        }
                    });
                    gated.set_source(&path, looped, Priority::Autoplay);
                    gated.attach();
                    self.imp().gated.replace(Some(gated));
                }
                picture.upcast()
            }
        };
        if self.is_current(file_id, generation) {
            self.set_child(Some(widget));
        }
    }

    fn is_current(&self, file_id: i32, generation: u64) -> bool {
        let imp = self.imp();
        imp.demand.get()
            && self.is_mapped()
            && imp.file_id.get() == file_id
            && imp.generation.get() == generation
    }

    pub(crate) fn play_animation(&self) {
        if !self.is_mapped() {
            return;
        }
        if let Some(animation) = &*self.imp().child.borrow()
            && let Some(animation) = animation.downcast_ref::<rlt::Animation>()
            && !animation.is_playing()
        {
            animation.play();
        }
    }

    /// Shows the thumbnail of a video sticker until (and whenever) the video
    /// itself does not play.
    async fn load_video_still(
        &self,
        thumbnail: tdlib::types::File,
        file_id: i32,
        generation: u64,
        session: &model::ClientStateSession,
    ) {
        let size = self.longer_side_size().max(1) * self.scale_factor().max(1);
        let demand = std::rc::Rc::new(Cell::new(true));
        let Ok(texture) =
            sticker_cache::load_picker_file_preview(thumbnail, size, session, demand).await
        else {
            return;
        };
        if !self.is_current(file_id, generation) {
            return;
        }
        let child = self.imp().child.borrow();
        if let Some(picture) = child.as_ref().and_then(|child| child.downcast_ref::<gtk::Picture>())
            && picture.paintable().is_none()
        {
            picture.set_paintable(Some(&texture));
        }
    }

    /// Resume playback when the sticker is back on screen in a window
    /// somebody looks at.
    fn resume_animation(&self) {
        if let Some(gated) = self.imp().gated.borrow().as_ref() {
            gated.attach();
        }
        let child = self.imp().child.borrow();
        let Some(child) = child.as_ref() else {
            return;
        };
        if let Some(animation) = child.downcast_ref::<rlt::Animation>() {
            // `play()` restarts a one-shot that already ran to its end; scrolling it
            // back into view must not replay it (`play_animation` does that on demand).
            let finished = !animation.is_loop() && animation.progress() >= 1.0;
            if !animation.is_playing() && !finished {
                animation.play();
            }
        }
    }

    /// Pause playback (keeping the last frame on screen) while off-screen or in a
    /// window nobody looks at, so a chat full of animated stickers doesn't keep
    /// every decoder running. A video sticker's pipeline is released after a grace.
    fn pause_animation(&self) {
        if let Some(gated) = self.imp().gated.borrow().as_ref() {
            gated.detach();
        }
        let child = self.imp().child.borrow();
        let Some(child) = child.as_ref() else {
            return;
        };
        if let Some(animation) = child.downcast_ref::<rlt::Animation>() {
            animation.pause();
        }
    }

    fn set_child(&self, child: Option<gtk::Widget>) {
        let imp = self.imp();
        if let Some(ref child) = child {
            child.set_parent(self);
        }
        // The player belongs to the child being replaced; a new video child
        // installs its own right after.
        if child.is_none() {
            imp.gated.take();
        }
        if let Some(old) = imp.child.replace(child) {
            old.unparent();
        }
    }
}
