//! The session-wide audio player: one playing item at a time for music files
//! and voice notes, shared by every message row and by the compact player bar.
//!
//! Obtain it with [`model::ClientStateSession::audio_player`]. Rows call
//! [`AudioPlayer::play`] and mirror the `message` / `playing` / `position`
//! properties while they are mapped; `ui::AudioPlayerBar` drives the transport
//! (previous / next / speed / close).
//!
//! The playlist is the chat the current item belongs to, restricted to the
//! same kind (music or voice notes), loaded page by page with
//! `searchChatMessages` around the current message.

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::HashSet;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use crate::model;
use crate::strings;
use crate::utils;
use crate::utils::playlist::Playlist;
use crate::utils::playlist::PlaylistKind;

/// How many messages one playlist page asks for (half newer, half older).
const PLAYLIST_PAGE: i32 = 100;

/// Whether the playback speed can actually be applied.
///
/// `GtkMediaStream` (GTK 4.16–4.20) has no playback-rate API and the
/// GStreamer pipeline behind `GtkMediaFile` is private, so the `rate` property
/// is stored and cycled but has no audible effect yet. UI should hide its speed
/// control while this is `false`; flipping it (once a backend with a rate
/// exists) needs only [`AudioPlayer::apply_rate`] to be filled in.
pub(crate) const RATE_SUPPORTED: bool = false;

/// The playable audio of a message: its file, kind and duration in seconds.
pub(crate) fn audio_of(
    content: &tdlib::enums::MessageContent,
) -> Option<(tdlib::types::File, PlaylistKind, i32)> {
    match content {
        tdlib::enums::MessageContent::MessageAudio(data) => Some((
            data.audio.audio.clone(),
            PlaylistKind::Music,
            data.audio.duration,
        )),
        tdlib::enums::MessageContent::MessageVoiceNote(data) => Some((
            data.voice_note.voice.clone(),
            PlaylistKind::Voice,
            data.voice_note.duration,
        )),
        _ => None,
    }
}

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::AudioPlayer)]
    pub(crate) struct AudioPlayer {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// The loaded item; `None` while the player is closed.
        #[property(get, nullable)]
        pub(super) message: RefCell<Option<model::Message>>,
        #[property(get)]
        pub(super) playing: Cell<bool>,
        /// The file of the current item is still being downloaded.
        #[property(get)]
        pub(super) loading: Cell<bool>,
        /// Playback position in seconds.
        #[property(get)]
        pub(super) position: Cell<f64>,
        /// Duration in seconds (TDLib's value until the stream reports its own).
        #[property(get)]
        pub(super) duration: Cell<f64>,
        /// Playback speed, `1.0` by default. See [`RATE_SUPPORTED`].
        #[property(get, set = Self::set_rate, explicit_notify)]
        pub(super) rate: Cell<f64>,
        /// Track title, or the sender's name for a voice note.
        #[property(get)]
        pub(super) title: RefCell<String>,
        /// Performer, or "Voice message".
        #[property(get)]
        pub(super) subtitle: RefCell<String>,
        #[property(get)]
        pub(super) is_voice: Cell<bool>,
        #[property(get)]
        pub(super) has_next: Cell<bool>,
        #[property(get)]
        pub(super) has_previous: Cell<bool>,

        pub(super) media: RefCell<Option<gtk::MediaFile>>,
        pub(super) playlist: RefCell<Playlist>,
        pub(super) playlist_chat_id: Cell<i64>,
        /// Bumped whenever the current item changes; in-flight downloads and
        /// playlist requests of an earlier item compare against it.
        pub(super) generation: Cell<u64>,
        /// `(chat_id, message_id)` of voice notes opened in this session, so
        /// rows can drop their "not listened" dot without waiting for TDLib.
        pub(super) listened: RefCell<HashSet<(i64, i64)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AudioPlayer {
        const NAME: &'static str = "AudioPlayer";
        type Type = super::AudioPlayer;
    }

    #[glib::derived_properties]
    impl ObjectImpl for AudioPlayer {
        fn constructed(&self) {
            self.parent_constructed();
            self.rate.set(1.0);
        }

        fn dispose(&self) {
            if let Some(media) = self.media.take() {
                utils::retire_media(&media);
            }
        }
    }

    impl AudioPlayer {
        fn set_rate(&self, rate: f64) {
            let rate = if rate.is_finite() {
                rate.clamp(0.5, 2.0)
            } else {
                1.0
            };
            if (self.rate.get() - rate).abs() < f64::EPSILON {
                return;
            }
            self.rate.set(rate);
            self.obj().apply_rate();
            self.obj().notify_rate();
        }
    }
}

glib::wrapper! {
    pub(crate) struct AudioPlayer(ObjectSubclass<imp::AudioPlayer>);
}

impl AudioPlayer {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    /// Whether `message` is the loaded item (playing or paused).
    pub(crate) fn is_current(&self, message: &model::Message) -> bool {
        self.imp().message.borrow().as_ref() == Some(message)
    }

    /// Whether the voice note was played through this player in this session.
    pub(crate) fn was_listened(&self, message: &model::Message) -> bool {
        self.imp()
            .listened
            .borrow()
            .contains(&(message.chat_().id(), message.id()))
    }

    /// Plays `message` (an audio or voice-note message). Asking for the loaded
    /// item toggles play/pause instead of restarting it.
    pub(crate) fn play(&self, message: &model::Message) {
        if self.is_current(message) {
            self.toggle();
            return;
        }
        self.load(message, true);
    }

    /// Toggles play/pause of the loaded item. A finished item restarts.
    pub(crate) fn toggle(&self) {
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

    #[allow(dead_code)] // transport API for hosts of the player bar (media keys, MPRIS)
    pub(crate) fn pause(&self) {
        if let Some(media) = self.imp().media.borrow().as_ref() {
            media.pause();
        }
    }

    /// Seeks to `seconds` from the start.
    pub(crate) fn seek(&self, seconds: f64) {
        let imp = self.imp();
        let Some(media) = imp.media.borrow().clone() else {
            return;
        };
        if !media.is_seekable() {
            return;
        }
        let seconds = seconds.clamp(0.0, imp.duration.get().max(0.0));
        media.seek((seconds * 1_000_000.0) as i64);
        // The stream reports the new timestamp only after the seek settles;
        // move the indicators right away.
        self.set_position(seconds);
    }

    /// Seeks to a fraction (`0.0..=1.0`) of the duration.
    pub(crate) fn seek_fraction(&self, fraction: f64) {
        self.seek(fraction.clamp(0.0, 1.0) * self.duration());
    }

    /// Plays the next item of the chat's playlist. Returns whether there was one.
    pub(crate) fn next(&self) -> bool {
        self.step(true)
    }

    /// Plays the previous item of the chat's playlist. More than three seconds
    /// into an item it restarts that item instead, like every media player.
    pub(crate) fn previous(&self) -> bool {
        if self.position() > 3.0 {
            self.seek(0.0);
            return true;
        }
        self.step(false)
    }

    /// Moves to the next speed of the voice-note ladder (1× → 1.5× → 2×).
    pub(crate) fn cycle_rate(&self) {
        self.set_rate(utils::playlist::next_rate(self.rate()));
    }

    /// Stops playback and unloads the current item.
    pub(crate) fn close(&self) {
        let imp = self.imp();
        if imp.message.borrow().is_none() {
            return;
        }
        imp.generation.set(imp.generation.get().wrapping_add(1));
        if let Some(media) = imp.media.take() {
            utils::retire_media(&media);
        }
        imp.message.replace(None);
        imp.playlist.replace(Playlist::default());
        imp.playlist_chat_id.set(0);
        self.set_loading(false);
        self.set_playing(false);
        self.set_position(0.0);
        self.set_duration(0.0);
        self.update_neighbours();
        self.notify_message();
    }

    fn step(&self, forward: bool) -> bool {
        match self.neighbour(forward) {
            Some(message) => {
                self.load(&message, true);
                true
            }
            None => false,
        }
    }

    /// The playlist neighbour of the current item that is still in the chat's
    /// message cache (deleted messages are skipped).
    fn neighbour(&self, forward: bool) -> Option<model::Message> {
        let imp = self.imp();
        let current = imp.message.borrow().clone()?;
        let chat = current.chat_();
        let playlist = imp.playlist.borrow();
        let mut id = current.id();
        loop {
            id = if forward {
                playlist.next(id)?
            } else {
                playlist.previous(id)?
            };
            if let Some(message) = chat
                .message(id)
                .filter(|message| audio_of(&message.content().0).is_some())
            {
                return Some(message);
            }
        }
    }

    fn load(&self, message: &model::Message, autoplay: bool) {
        let imp = self.imp();
        let content = message.content().0;
        let Some((file, kind, td_duration)) = audio_of(&content) else {
            return;
        };

        let generation = imp.generation.get().wrapping_add(1);
        imp.generation.set(generation);
        if let Some(media) = imp.media.take() {
            utils::retire_media(&media);
        }

        let chat = message.chat_();
        {
            let mut playlist = imp.playlist.borrow_mut();
            if imp.playlist_chat_id.get() != chat.id() || playlist.kind() != kind {
                *playlist = Playlist::new(kind);
                imp.playlist_chat_id.set(chat.id());
            }
            playlist.merge([message.id()]);
        }

        let (title, subtitle) = describe(message, &content);
        imp.title.replace(title);
        imp.subtitle.replace(subtitle);
        imp.is_voice.set(kind == PlaylistKind::Voice);
        imp.message.replace(Some(message.clone()));

        self.set_playing(false);
        self.set_position(0.0);
        self.set_duration(td_duration as f64);
        self.set_loading(true);
        self.update_neighbours();
        self.notify_title();
        self.notify_subtitle();
        self.notify_is_voice();
        self.notify_message();

        self.load_playlist_around(message, kind, generation);

        let session = chat.session_();
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let path = if file.local.is_downloading_completed && !file.local.path.is_empty() {
                    file.local.path
                } else {
                    match session.download_file(file.id).await {
                        Ok(file) => file.local.path,
                        Err(e) => {
                            log::warn!("Failed to download an audio file: {}", e.message);
                            String::new()
                        }
                    }
                };
                if obj.imp().generation.get() != generation {
                    return;
                }
                obj.set_loading(false);
                if !path.is_empty() {
                    obj.start(&path, generation, autoplay);
                }
            }
        ));
    }

    fn start(&self, path: &str, generation: u64, autoplay: bool) {
        let imp = self.imp();
        let media = gtk::MediaFile::for_filename(path);

        media.connect_playing_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if obj.imp().generation.get() == generation {
                    obj.set_playing(media.is_playing());
                }
            }
        ));
        media.connect_timestamp_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if obj.imp().generation.get() == generation {
                    obj.set_position(media.timestamp() as f64 / 1_000_000.0);
                }
            }
        ));
        media.connect_duration_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                // Keep TDLib's duration when the stream cannot tell its own.
                if obj.imp().generation.get() == generation && media.duration() > 0 {
                    obj.set_duration(media.duration() as f64 / 1_000_000.0);
                }
            }
        ));
        media.connect_ended_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if media.is_ended() && obj.imp().generation.get() == generation {
                    obj.on_ended();
                }
            }
        ));
        media.connect_error_notify(clone!(
            #[weak(rename_to = obj)]
            self,
            move |media| {
                if let Some(error) = media.error()
                    && obj.imp().generation.get() == generation
                {
                    log::warn!("Audio playback failed: {error}");
                    obj.set_playing(false);
                }
            }
        ));

        imp.media.replace(Some(media.clone()));
        self.apply_rate();
        if autoplay {
            media.play();
            self.mark_opened();
        }
    }

    /// The current item played to its end: auto-advance within the playlist.
    /// A voice note without a successor closes the player (as the official
    /// clients do); music stays loaded at the end of the last track.
    fn on_ended(&self) {
        // Leave the notify emission of the stream before replacing it.
        glib::idle_add_local_once(clone!(
            #[weak(rename_to = obj)]
            self,
            move || {
                let ended = obj
                    .imp()
                    .media
                    .borrow()
                    .as_ref()
                    .is_some_and(|media| media.is_ended());
                if !ended || obj.next() {
                    return;
                }
                if obj.is_voice() {
                    obj.close();
                } else {
                    obj.set_playing(false);
                    obj.set_position(0.0);
                }
            }
        ));
    }

    /// `openMessageContent`: marks a voice note as listened (and counts a
    /// music play), once per message and session.
    fn mark_opened(&self) {
        let imp = self.imp();
        let Some(message) = imp.message.borrow().clone() else {
            return;
        };
        let chat = message.chat_();
        let key = (chat.id(), message.id());
        if !imp.listened.borrow_mut().insert(key) {
            return;
        }
        let client_id = chat.session_().client_().id();
        utils::spawn(async move {
            if let Err(e) = tdlib::functions::open_message_content(key.0, key.1, client_id).await {
                log::debug!("openMessageContent failed: {}", e.message);
            }
        });
    }

    /// Fetches the playlist page around `message` and merges it.
    fn load_playlist_around(&self, message: &model::Message, kind: PlaylistKind, generation: u64) {
        let chat = message.chat_();
        let session = chat.session_();
        let client_id = session.client_().id();
        let chat_id = chat.id();
        let message_id = message.id();
        let filter = match kind {
            PlaylistKind::Music => tdlib::enums::SearchMessagesFilter::Audio,
            PlaylistKind::Voice => tdlib::enums::SearchMessagesFilter::VoiceNote,
        };

        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                // A negative offset returns the message itself plus newer
                // ones; the rest of the page is older messages.
                let result = tdlib::functions::search_chat_messages(
                    chat_id,
                    None,
                    String::new(),
                    None,
                    message_id,
                    -PLAYLIST_PAGE / 2,
                    PLAYLIST_PAGE,
                    Some(filter),
                    client_id,
                )
                .await;
                let found = match result {
                    Ok(tdlib::enums::FoundChatMessages::FoundChatMessages(found)) => found,
                    Err(e) => {
                        log::debug!("Failed to load the audio playlist: {}", e.message);
                        return;
                    }
                };
                // Sender chats must exist before the messages enter the model.
                session.ensure_sender_chats(found.messages.iter()).await;

                let imp = obj.imp();
                if imp.generation.get() != generation || imp.playlist_chat_id.get() != chat_id {
                    return;
                }
                let ids: Vec<i64> = found
                    .messages
                    .into_iter()
                    .filter(|message| audio_of(&message.content).is_some())
                    .map(|message| chat.upsert_message(message).id())
                    .collect();
                imp.playlist.borrow_mut().merge(ids);
                obj.update_neighbours();
            }
        ));
    }

    fn update_neighbours(&self) {
        let imp = self.imp();
        let (has_next, has_previous) = (
            self.neighbour(true).is_some(),
            self.neighbour(false).is_some(),
        );
        if imp.has_next.replace(has_next) != has_next {
            self.notify_has_next();
        }
        if imp.has_previous.replace(has_previous) != has_previous {
            self.notify_has_previous();
        }
    }

    /// Applies the `rate` property to the stream. A no-op until GTK grows a
    /// playback-rate API; see [`RATE_SUPPORTED`].
    fn apply_rate(&self) {}

    fn set_playing(&self, playing: bool) {
        if self.imp().playing.replace(playing) != playing {
            self.notify_playing();
        }
    }

    fn set_loading(&self, loading: bool) {
        if self.imp().loading.replace(loading) != loading {
            self.notify_loading();
        }
    }

    fn set_position(&self, position: f64) {
        if (self.imp().position.replace(position) - position).abs() > f64::EPSILON {
            self.notify_position();
        }
    }

    fn set_duration(&self, duration: f64) {
        if (self.imp().duration.replace(duration) - duration).abs() > f64::EPSILON {
            self.notify_duration();
        }
    }
}

/// Title and subtitle of an item, for the player bar.
fn describe(message: &model::Message, content: &tdlib::enums::MessageContent) -> (String, String) {
    match content {
        tdlib::enums::MessageContent::MessageAudio(data) => {
            let audio = &data.audio;
            let title = if audio.title.is_empty() {
                audio.file_name.clone()
            } else {
                audio.title.clone()
            };
            (title, audio.performer.clone())
        }
        _ => {
            let sender = match message.sender() {
                model::MessageSender::User(user) => strings::user_display_name(&user, true),
                model::MessageSender::Chat(chat) => chat.title(),
            };
            (sender, gettext("Voice message"))
        }
    }
}

/// An observer's connection to the player: one callback for every state
/// change, dropped as a whole. Rows connect on `map` and disconnect on `unmap`
/// so that off-screen rows do no work while something plays.
#[derive(Debug, Default)]
pub(crate) struct AudioPlayerWatch {
    inner: RefCell<Option<(AudioPlayer, Vec<glib::SignalHandlerId>)>>,
}

impl AudioPlayerWatch {
    /// Calls `f` whenever the loaded item, the play state, the position, the
    /// duration, the speed or the neighbours of `player` change. Replaces a
    /// previous connection.
    pub(crate) fn connect<F: Fn(&AudioPlayer) + Clone + 'static>(
        &self,
        player: &AudioPlayer,
        f: F,
    ) {
        self.disconnect();
        let handlers = [
            "message",
            "playing",
            "loading",
            "position",
            "duration",
            "rate",
            "has-next",
            "has-previous",
        ]
        .into_iter()
        .map(|property| {
            let f = f.clone();
            player.connect_notify_local(Some(property), move |player, _| f(player))
        })
        .collect();
        self.inner.replace(Some((player.clone(), handlers)));
    }

    /// The watched player, while connected.
    pub(crate) fn player(&self) -> Option<AudioPlayer> {
        self.inner
            .borrow()
            .as_ref()
            .map(|(player, _)| player.clone())
    }

    pub(crate) fn disconnect(&self) {
        if let Some((player, handlers)) = self.inner.take() {
            for handler in handlers {
                player.disconnect(handler);
            }
        }
    }
}
