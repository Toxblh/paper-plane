use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;
use std::rc::Rc;

use gettextrs::gettext;
use glib::clone;
use gtk::CompositeTemplate;
use gtk::glib;
use adw::prelude::*;
use gtk::subclass::prelude::*;

use super::base::MessageHandler;
use super::transcription::Transcription;
use crate::model;
use crate::model::auto_download::MediaKind;
use crate::ui;
use crate::ui::session::content::media;
use crate::utils;
use crate::utils::playlist;
use crate::utils::waveform;

/// Width of one waveform bar and the gap between bars, in pixels (the
/// proportions of Android's `SeekBarWaveform`).
const BAR_WIDTH: f64 = 2.0;
const BAR_GAP: f64 = 1.0;

mod imp {
    use super::*;

    #[derive(Debug, Default, CompositeTemplate, glib::Properties)]
    #[template(resource = "/io/github/toxblh/strizh/ui/session/content/message_row/voice_note.ui")]
    #[properties(wrapper_type = super::MessageVoiceNote)]
    pub(crate) struct MessageVoiceNote {
        #[property(get, set = Self::set_message, explicit_notify)]
        pub(super) message: glib::WeakRef<model::Message>,
        /// Connection to the session's audio player; alive only while mapped.
        pub(super) watch: model::AudioPlayerWatch,
        pub(super) demand: Cell<bool>,
        pub(super) duration: Cell<i32>,
        pub(super) samples: RefCell<Vec<u8>>,
        /// Played fraction painted over the waveform; 0 unless this note is
        /// the one loaded in the player.
        pub(super) progress: Cell<f64>,
        /// TDLib's `is_listened` of an incoming note.
        pub(super) unlistened: Cell<bool>,
        /// Follows `updateMessageContent` for the speech recognition result.
        pub(super) handler: MessageHandler,
        pub(super) transcription: OnceCell<Rc<Transcription>>,
        #[template_child]
        pub(super) voice_note_row: TemplateChild<gtk::Box>,
        #[template_child]
        pub(super) transcript_slot: TemplateChild<adw::Bin>,
        #[template_child]
        pub(super) message_bubble: TemplateChild<ui::MessageBubble>,
        #[template_child]
        pub(super) play_button: TemplateChild<gtk::Button>,
        #[template_child]
        pub(super) waveform: TemplateChild<gtk::DrawingArea>,
        #[template_child]
        pub(super) duration_label: TemplateChild<gtk::Label>,
        #[template_child]
        pub(super) unlistened_dot: TemplateChild<gtk::Box>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MessageVoiceNote {
        const NAME: &'static str = "PaplMessageVoiceNote";
        type Type = super::MessageVoiceNote;
        type ParentType = ui::MessageBase;

        fn class_init(klass: &mut Self::Class) {
            klass.bind_template();
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for MessageVoiceNote {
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

            let transcription = Transcription::new();
            self.voice_note_row.append(&transcription.button);
            self.transcript_slot.set_child(Some(&transcription.panel));
            let _ = self.transcription.set(transcription);

            self.play_button.connect_clicked(clone!(
                #[weak(rename_to = obj)]
                self,
                move |_| {
                    obj.obj().toggle_playback();
                }
            ));

            self.waveform.set_draw_func(clone!(
                #[weak(rename_to = obj)]
                self,
                move |area, cr, width, height| {
                    draw_waveform(
                        &obj.samples.borrow(),
                        obj.progress.get(),
                        area,
                        cr,
                        width,
                        height,
                    );
                }
            ));
            self.waveform.set_cursor_from_name(Some("pointer"));

            // Click or drag on the waveform seeks (and starts the note when
            // it is not the one playing).
            let drag = gtk::GestureDrag::new();
            drag.set_button(1);
            drag.connect_drag_begin(clone!(
                #[weak(rename_to = obj)]
                self,
                move |gesture, x, _| {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    obj.obj().seek_to_x(x, true);
                }
            ));
            drag.connect_drag_update(clone!(
                #[weak(rename_to = obj)]
                self,
                move |gesture, offset_x, _| {
                    if let Some((start_x, _)) = gesture.start_point() {
                        obj.obj().seek_to_x(start_x + offset_x, false);
                    }
                }
            ));
            self.waveform.add_controller(drag);
        }

        fn dispose(&self) {
            self.watch.disconnect();
            self.handler.disconnect();
        }
    }

    impl MessageVoiceNote {
        fn set_message(&self, message: Option<model::Message>) {
            ui::MessageBaseExt::set_message(&*self.obj(), message.as_ref().unwrap());
        }
    }

    impl WidgetImpl for MessageVoiceNote {
        fn map(&self) {
            self.parent_map();
            self.demand.set(true);
            self.obj().connect_player();
            self.obj().prefetch();
        }

        fn unmap(&self) {
            // Playback belongs to the session player and goes on; only this
            // row's mirroring of it stops.
            self.demand.set(false);
            self.watch.disconnect();
            self.parent_unmap();
        }
    }
    impl ui::MessageBaseImpl for MessageVoiceNote {}
}

glib::wrapper! {
    pub(crate) struct MessageVoiceNote(ObjectSubclass<imp::MessageVoiceNote>)
        @extends gtk::Widget, ui::MessageBase,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ui::MessageBaseExt for MessageVoiceNote {
    type Message = model::Message;

    fn set_message(&self, message: &Self::Message) {
        let imp = self.imp();

        if imp.message.upgrade().as_ref() == Some(message) {
            return;
        }

        imp.message_bubble.update_from_message(message, true);
        imp.duration.set(0);
        imp.unlistened.set(false);
        imp.samples.borrow_mut().clear();

        if let tdlib::enums::MessageContent::MessageVoiceNote(data) = message.content().0 {
            imp.message_bubble
                .set_label(utils::parse_formatted_text(data.caption));

            let voice_note = data.voice_note;
            imp.duration.set(voice_note.duration);
            imp.unlistened
                .set(!data.is_listened && !message.is_outgoing());
            imp.samples
                .replace(waveform::decode_waveform(&glib::base64_decode(
                    &voice_note.waveform,
                )));
            if let Some(transcription) = imp.transcription.get() {
                transcription.bind(
                    message,
                    voice_note.duration,
                    voice_note.speech_recognition_result.as_ref(),
                );
            }
        }

        // The recognition result arrives with `updateMessageContent`.
        let handler_id = message.connect_content_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |message| {
                if let tdlib::enums::MessageContent::MessageVoiceNote(data) = message.content().0
                    && let Some(transcription) = obj.imp().transcription.get()
                {
                    transcription.update(data.voice_note.speech_recognition_result.as_ref());
                }
            }
        ));
        imp.handler.set(message, handler_id);

        imp.message.set(Some(message));

        // A row rebound while on screen follows its new message at once.
        if imp.demand.get() {
            self.connect_player();
            self.prefetch();
        } else {
            self.sync(None);
        }

        self.notify("message");
    }
}

impl MessageVoiceNote {
    fn player(&self) -> Option<model::AudioPlayer> {
        self.imp()
            .message
            .upgrade()
            .map(|message| message.chat_().session_().audio_player())
    }

    /// Fetches the note ahead of the tap on play when the auto-download
    /// settings allow it (small notes, on any network), so that playback
    /// starts at once. Only for rows on screen.
    fn prefetch(&self) {
        let Some(message) = self.imp().message.upgrade() else {
            return;
        };
        let tdlib::enums::MessageContent::MessageVoiceNote(data) = message.content().0 else {
            return;
        };
        let file = data.voice_note.voice;
        if file.local.is_downloading_completed
            || file.local.is_downloading_active
            || !file.local.can_be_downloaded
            || !media::may_auto_download(&message, MediaKind::VoiceNote, media::file_size(&file))
        {
            return;
        }
        let session = message.chat_().session_();
        utils::spawn(async move {
            if let Err(e) = session.download_file(file.id).await {
                log::debug!("Failed to fetch a voice note ahead: {}", e.message);
            }
        });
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

    /// Mirrors the player: play/pause icon, played part of the waveform,
    /// elapsed time and the "not listened yet" dot.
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

        let (progress, seconds) = match current {
            Some(player) => (
                playlist::progress_fraction(player.position(), player.duration()),
                player.position(),
            ),
            None => (0.0, imp.duration.get() as f64),
        };
        if (imp.progress.replace(progress) - progress).abs() > f64::EPSILON {
            imp.waveform.queue_draw();
        }
        let text = playlist::format_clock(seconds);
        if imp.duration_label.label() != text {
            imp.duration_label.set_label(&text);
        }

        let listened = match (player, message.as_ref()) {
            (Some(player), Some(message)) => player.was_listened(message),
            _ => false,
        };
        imp.unlistened_dot
            .set_visible(imp.unlistened.get() && !listened);
    }

    fn toggle_playback(&self) {
        if let (Some(player), Some(message)) = (self.player(), self.imp().message.upgrade()) {
            player.play(&message);
        }
    }

    /// Seeks to the pointer position `x` inside the waveform. `start` is true
    /// for the press that begins a drag: only that one may start playback of
    /// a note that is not loaded yet.
    fn seek_to_x(&self, x: f64, start: bool) {
        let imp = self.imp();
        let (Some(player), Some(message)) = (self.player(), imp.message.upgrade()) else {
            return;
        };
        if player.is_current(&message) {
            player.seek_fraction(playlist::seek_fraction(x, imp.waveform.width() as f64));
        } else if start {
            player.play(&message);
        }
    }
}

/// Paints the waveform as rounded-off bars: the played part in the full
/// foreground colour, the rest dimmed.
fn draw_waveform(
    samples: &[u8],
    progress: f64,
    area: &gtk::DrawingArea,
    cr: &gtk::cairo::Context,
    width: i32,
    height: i32,
) {
    let bars = waveform::resample_waveform(
        samples,
        waveform::bar_count(width as f64, BAR_WIDTH, BAR_GAP),
    );
    if bars.is_empty() {
        return;
    }

    let color = area.color();
    let (r, g, b) = (
        color.red() as f64,
        color.green() as f64,
        color.blue() as f64,
    );
    let h = height as f64;
    let played_until = progress.clamp(0.0, 1.0) * width as f64;

    for played in [true, false] {
        cr.set_source_rgba(r, g, b, if played { 0.95 } else { 0.4 });
        for (i, &sample) in bars.iter().enumerate() {
            let x = i as f64 * (BAR_WIDTH + BAR_GAP);
            if (x + BAR_WIDTH / 2.0 < played_until) != played {
                continue;
            }
            let bar_height = ((sample as f64 / 31.0) * h).max(2.0);
            cr.rectangle(x, (h - bar_height) / 2.0, BAR_WIDTH, bar_height);
        }
        let _ = cr.fill();
    }
}
