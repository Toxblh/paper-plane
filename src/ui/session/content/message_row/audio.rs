use std::cell::Cell;
use std::cell::RefCell;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::ui;
use crate::utils;
use crate::utils::playlist;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/audio.ui")]
    #[properties(wrapper_type = super::MessageAudio)]
    pub(crate) struct MessageAudio {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        /// Connection to the session's audio player; alive only while mapped.
        pub(super) watch: model::AudioPlayerWatch,
        /// Bumped on rebind and unmap; an in-flight cover load whose
        /// generation no longer matches is dropped.
        pub(super) generation: Cell<u64>,
        pub(super) demand: Cell<bool>,
        /// The track duration from TDLib, in seconds.
        pub(super) duration: Cell<i32>,
        /// The album cover still to be shown for the bound message.
        pub(super) cover_file: RefCell<Option<tdlib::types::File>>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) cover: TemplateChild<gtk::Picture>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) title_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) subtitle_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) seek_scale: TemplateChild<gtk::Scale>,
        #[template_child]
        pub(super) time_label: TemplateChild<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageAudio {
        const NAME: &'static str = "PaplMessageAudio";
        type Type = super::MessageAudio;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageAudio {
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

            self.play_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.obj().toggle_playback();
                }
            ));

            // `change-value` only fires for user input, so syncing the scale
            // from the player never loops back into a seek.
            self.seek_scale.connect_change_value(clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::Propagation::Proceed,
                move |_, _, value| {
                    obj.obj().seek_to(value);
                    glib::Propagation::Proceed
                }
            ));
        }

        fn dispose(&self) {
            self.watch.disconnect();
        }
    }

    impl MessageAudio {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }

    impl WidgetImpl for MessageAudio {
        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            let obj = self.obj();
            obj.connect_player();
            obj.load_cover();
        }

        fn unmap(&self) {
            // Playback belongs to the session player and goes on; only this
            // row's mirroring of it stops.
            self.demand.set(false);
            self.generation.set(self.generation.get().wrapping_add(1));
            self.watch.disconnect();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageAudio {}
}

glib::wrapper! {
    pub(crate) struct MessageAudio(ObjectSubclass<imp::MessageAudio>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageAudio {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }
        imp.generation.set(imp.generation.get().wrapping_add(1));
        imp.cover.set_paintable(gdk::Paintable::NONE);
        imp.cover_file.replace(None);
        imp.duration.set(0);

        imp.message_bubble.update_from_message(message, true);

        if let tdlib::enums::MessageContent::MessageAudio(data) = message.content().0 {
            imp.message_bubble
                .set_label(utils::parse_formatted_text(data.caption));

            let audio = data.audio;
            imp.duration.set(audio.duration);

            let title = if audio.title.is_empty() {
                audio.file_name.clone()
            } else {
                audio.title.clone()
            };
            imp.title_label.set_label(&title);

            let subtitle = if audio.performer.is_empty() {
                gettext("Unknown Artist")
            } else {
                audio.performer.clone()
            };
            imp.subtitle_label.set_label(&subtitle);

            // The blurred mini cover is inline data: show it right away.
            if let Some(texture) = audio
                .album_cover_minithumbnail
                .as_ref()
                .and_then(utils::texture_cache::minithumbnail)
            {
                imp.cover.set_paintable(Some(&texture));
            }
            imp.cover_file.replace(
                audio
                    .album_cover_thumbnail
                    .filter(|thumbnail| {
                        matches!(
                            thumbnail.format,
                            tdlib::enums::ThumbnailFormat::Jpeg
                                | tdlib::enums::ThumbnailFormat::Png
                                | tdlib::enums::ThumbnailFormat::Webp
                        )
                    })
                    .map(|thumbnail| thumbnail.file),
            );
        }

        imp.message.set(Some(message));

        // A row rebound while on screen follows its new message at once.
        if imp.demand.get() {
            self.connect_player();
            self.load_cover();
        } else {
            self.sync(None);
        }

        self.notify("message");
    }
}

impl MessageAudio {
    fn player(&self) -> Option<model::AudioPlayer> {
        self.imp()
            .message
            .upgrade()
            .map(|message| message.chat_().session_().audio_player())
    }

    fn connect_player(&self) {
        let imp = self.imp();
        let Some(player) = self.player() else {
            imp.watch.disconnect();
            return;
        };
        imp.watch.connect(
            &player,
            clone!(
                #[weak(rename_to = obj)]
                self,
                move |player| obj.sync(Some(player))
            ),
        );
        self.sync(Some(&player));
    }

    /// Mirrors the player: the play/pause icon, the seek bar (only for the
    /// item being played) and the elapsed/total time.
    fn sync(&self, player: Option<&model::AudioPlayer>) {
        let imp = self.imp();
        let message = imp.message.upgrade();
        let current = player.filter(|player| {
            message
                .as_ref()
                .is_some_and(|message| player.is_current(message))
        });

        let playing = current.is_some_and(|player| player.playing());
        let (icon, tooltip) = if playing {
            ("media-playback-pause-symbolic", gettext("Pause"))
        } else {
            ("media-playback-start-symbolic", gettext("Play"))
        };
        if imp.play_button.icon_name().as_deref() != Some(icon) {
            imp.play_button.set_icon_name(icon);
            imp.play_button.set_tooltip_text(Some(&tooltip));
        }

        imp.seek_scale.set_visible(current.is_some());
        match current {
            Some(player) => {
                let (position, duration) = (player.position(), player.duration());
                imp.seek_scale
                    .set_value(playlist::progress_fraction(position, duration));
                imp.time_label
                    .set_label(&playlist::format_progress(position, duration));
            }
            None => imp
                .time_label
                .set_label(&playlist::format_clock(imp.duration.get() as f64)),
        }
    }

    fn toggle_playback(&self) {
        if let (Some(player), Some(message)) = (self.player(), self.imp().message.upgrade()) {
            player.play(&message);
        }
    }

    fn seek_to(&self, fraction: f64) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        if let Some(player) = self.player().filter(|player| player.is_current(&message)) {
            player.seek_fraction(fraction);
        }
    }

    /// Downloads (if needed) and decodes the album cover. Runs only while the
    /// row is mapped; the generation check drops replies that raced a rebind
    /// or an unmap.
    fn load_cover(&self) {
        let imp = self.imp();
        if !imp.demand.get() {
            return;
        }
        let Some(file) = imp.cover_file.borrow().clone() else {
            return;
        };
        let Some(message) = imp.message.upgrade() else {
            return;
        };
        let session = message.chat_().session_();
        let generation = imp.generation.get();

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                // One decoded cover per file, for every row of the album.
                let key = utils::texture_cache::TextureKey::fitted(
                    session.client_().id(),
                    file.id,
                    Some(176),
                );
                let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
                    file.local.path
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file.local.path,
                        Err(e) => {
                            log::debug!("Failed to download an album cover: {}", e.message);
                            return;
                        }
                    }
                };
                if path.is_empty() || !obj.is_cover_current(generation) {
                    return;
                }
                let decoded =
                    utils::texture_cache::load(utils::texture_cache::Pool::Media, key, path).await;
                if let Some(texture) = decoded
                    && obj.is_cover_current(generation)
                {
                    obj.imp().cover.set_paintable(Some(&texture));
                    // Decoded once per binding; a remap keeps the texture.
                    obj.imp().cover_file.replace(None);
                }
            }
        ));
    }

    fn is_cover_current(&self, generation: u64) -> bool {
        let imp = self.imp();
        imp.demand.get() && self.is_mapped() && imp.generation.get() == generation
    }
}
