use std::cell::Cell;
use std::cell::OnceCell;
use std::rc::Rc;

use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::gio;
use gtk::glib;
use adw::prelude::*;
use gtk::subclass::prelude::*;

use super::base::MessageHandler;
use super::transcription::Transcription;
use crate::model;
use crate::model::auto_download::MediaKind;
use crate::ui::session::content::media;
use crate::ui;
use crate::ui::playback::GatedMedia;
use crate::ui::playback::Priority;
use crate::utils;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/video_note.ui")]
    #[properties(wrapper_type = super::MessageVideoNote)]
    pub(crate) struct MessageVideoNote {
        pub(super) handler: MessageHandler,
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        pub(super) generation: Cell<u64>,
        pub(super) demand: Cell<bool>,
        /// The muted, looping player; it decides when a pipeline exists
        /// (see `ui::playback`).
        pub(super) gated: OnceCell<GatedMedia>,
        /// The message whose video the user asked for by clicking it, which
        /// overrides the auto-download settings.
        pub(super) requested_message: Cell<Option<i64>>,
        pub(super) transcription: OnceCell<Rc<Transcription>>,
        #[template_child]
        pub(super) video_overlay: TemplateChild<gtk::Overlay>,
        #[template_child]
        pub(super) transcript_slot: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) picture: TemplateChild<ui::MediaPicture>,
        #[template_child]
        pub(super) indicator: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVideoNote {
        const NAME: &'static str = "PaplMessageVideoNote";
        type Type = super::MessageVideoNote;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageVideoNote {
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
                    move |paintable| obj.picture.set_paintable(Some(paintable))
                ),
            );
            // A pipeline built again starts muted: it is an ordinary
            // autoplaying note again.
            gated.set_on_released(clone!(
                #[weak(rename_to = obj)]
                self,
                move || obj.gated().set_priority(Priority::Autoplay)
            ));
            let _ = self.gated.set(gated);

            // The transcribe button floats on the corner of the circle.
            let transcription = Transcription::new();
            transcription.button.set_halign(gtk::Align::End);
            transcription.button.set_valign(gtk::Align::End);
            transcription.button.remove_css_class("flat");
            transcription.button.add_css_class("osd");
            self.video_overlay.add_overlay(&transcription.button);
            self.transcript_slot.set_child(Some(&transcription.panel));
            let _ = self.transcription.set(transcription);

            // Video notes autoplay muted; a single tap toggles their audio so they can be
            // heard. The n_press guard leaves double-click free for the row's reply gesture.
            let gesture = gtk::GestureClick::new();
            gesture.set_button(1);
            gesture.connect_released(clone!(
                #[weak(rename_to = obj)]
                self,
                move |gesture, n_press, _, _| {
                    if n_press != 1 {
                        return;
                    }
                    let gated = obj.gated();
                    if let Some(media) = gated.media() {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        let muted = !media.is_muted();
                        media.set_muted(muted);
                        // With sound it is the user's: neither the cap on
                        // playing videos nor power saving stops it.
                        gated.set_priority(if muted {
                            Priority::Autoplay
                        } else {
                            Priority::Requested
                        });
                        return;
                    }
                    if gated.has_source() && gated.priority() == Priority::Autoplay {
                        // Downloaded but without a turn to play (the cap,
                        // or power saving): the tap asks for it.
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        gated.set_priority(Priority::Requested);
                        return;
                    }
                    // Not loaded: the auto-download settings held it back,
                    // and the click asks for it.
                    if let Some(message) = obj.message.upgrade()
                        && obj.requested_message.replace(Some(message.id()))
                            != Some(message.id())
                    {
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                        obj.obj()
                            .update_content(message.content().0, &message.chat_().session_());
                    }
                }
            ));
            self.picture.add_controller(gesture);
        }
    }

    impl MessageVideoNote {
        pub(super) fn gated(&self) -> &GatedMedia {
            self.gated.get().expect("the player is set in constructed()")
        }

        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }

    impl WidgetImpl for MessageVideoNote {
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
    impl ui::MessageBaseImpl for MessageVideoNote {}
}

glib::wrapper! {
    pub(crate) struct MessageVideoNote(ObjectSubclass<imp::MessageVideoNote>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVideoNote {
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

impl MessageVideoNote {
    fn update_content(
        &self,
        content: tdlib::enums::MessageContent,
        session: &model::ClientStateSession,
    ) {
        let imp = self.imp();
        imp.generation.set(imp.generation.get().wrapping_add(1));
        let generation = imp.generation.get();
        imp.gated().clear();

        let tdlib::enums::MessageContent::MessageVideoNote(data) = content else {
            return;
        };
        let video_note = data.video_note;

        if let (Some(transcription), Some(message)) =
            (imp.transcription.get(), imp.message.upgrade())
        {
            transcription.bind(
                &message,
                video_note.duration,
                video_note.speech_recognition_result.as_ref(),
            );
        }

        // Video notes are square/round.
        imp.picture.set_aspect_ratio(1.0);
        imp.indicator
            .set_label(&utils::format_duration(video_note.duration));

        // The still: what the note shows until it gets its turn to play,
        // and while it has none (see `ui::playback`).
        if imp.demand.get() {
            imp.picture.set_paintable(
                video_note
                    .minithumbnail
                    .and_then(|m| {
                        gdk::Texture::from_bytes(&glib::Bytes::from_owned(glib::base64_decode(
                            &m.data,
                        )))
                        .ok()
                    })
                    .as_ref(),
            );
            if let Some(thumbnail) = video_note.thumbnail.filter(|thumbnail| {
                matches!(
                    thumbnail.format,
                    tdlib::enums::ThumbnailFormat::Jpeg
                        | tdlib::enums::ThumbnailFormat::Png
                        | tdlib::enums::ThumbnailFormat::Webp
                )
            }) {
                self.load_still(thumbnail.file, generation, session);
            }
        }

        if video_note.video.local.is_downloading_completed
            && !video_note.video.local.path.is_empty()
        {
            if imp.demand.get() {
                self.load_video(
                    &video_note.video.local.path,
                    video_note.video.id,
                    generation,
                );
            }
        } else {

            // Video notes are small; download and auto-play them muted on loop.
            if !imp.demand.get() {
                return;
            }
            // The auto-download settings decide, unless the user asked for
            // this one by clicking it.
            let message = imp.message.upgrade();
            let requested = message
                .as_ref()
                .is_some_and(|m| imp.requested_message.get() == Some(m.id()));
            let allowed = message.as_ref().is_none_or(|m| {
                media::may_auto_download(
                    m,
                    MediaKind::Video,
                    media::file_size(&video_note.video),
                )
            });
            if !requested && !allowed {
                return;
            }
            let file_id = video_note.video.id;
            utils::spawn(clone!(
                #[weak(rename_to = obj)]
                self,
                #[weak]
                session,
                async move {
                    match session.download_file(file_id).await {
                        Ok(file) if file.local.is_downloading_completed => {
                            obj.load_video(&file.local.path, file_id, generation)
                        }
                        Ok(_) => log::debug!("Video note {file_id} download did not complete"),
                        Err(e) => log::warn!("Failed to download a video note: {e:?}"),
                    }
                }
            ));
        }
    }

    fn load_video(&self, path: &str, file_id: i32, generation: u64) {
        // A download that stopped early reports no path; a stream of ""
        // would show a blank picture.
        if path.is_empty() {
            return;
        }
        let imp = self.imp();
        if !imp.demand.get()
            || !self.is_mapped()
            || imp.generation.get() != generation
            || !imp.message.upgrade().is_some_and(|message| {
                matches!(message.content().0, tdlib::enums::MessageContent::MessageVideoNote(data) if data.video_note.video.id == file_id)
            })
        {
            return;
        }
        // Muted and looping, when it is this note's turn.
        let gated = imp.gated();
        gated.set_source(path, true, Priority::Autoplay);
        gated.attach();
    }

    /// Downloads (if needed) and decodes the note's thumbnail, the crisp
    /// still shown while the note does not play.
    fn load_still(
        &self,
        file: tdlib::types::File,
        generation: u64,
        session: &model::ClientStateSession,
    ) {
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            #[weak]
            session,
            async move {
                let path = if file.local.is_downloading_completed {
                    file.local.path
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file.local.path,
                        Err(e) => {
                            log::warn!("Failed to download a video note thumbnail: {e:?}");
                            return;
                        }
                    }
                };
                if path.is_empty() || !obj.is_generation_current(generation) {
                    return;
                }
                match gio::spawn_blocking(move || utils::decode_image_from_path(&path)).await {
                    Ok(Ok(texture)) => {
                        // A note that plays already is not covered again.
                        let playing = obj
                            .imp()
                            .gated()
                            .media()
                            .is_some_and(|media| media.is_prepared());
                        if obj.is_generation_current(generation) && !playing {
                            obj.imp().picture.set_paintable(Some(&texture));
                        }
                    }
                    Ok(Err(e)) => log::warn!("Failed to decode a video note thumbnail: {e:?}"),
                    Err(e) => log::warn!("Video note thumbnail decoder task failed: {e:?}"),
                }
            }
        ));
    }

    /// Whether an in-flight load still applies: the row is mapped and its
    /// content has not been rebound since the load started.
    fn is_generation_current(&self, generation: u64) -> bool {
        let imp = self.imp();
        imp.demand.get() && self.is_mapped() && imp.generation.get() == generation
    }
}
