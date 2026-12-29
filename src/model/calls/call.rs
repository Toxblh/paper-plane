//! The object a call window binds to.

use std::cell::Cell;
use std::cell::OnceCell;
use std::cell::RefCell;

use glib::Properties;
use glib::prelude::*;
use glib::subclass::prelude::*;
use gtk::glib;

use super::state::ActiveCall;
use super::state::MediaState;
use super::state::Phase;
use super::text;
use crate::model;

mod imp {
    use super::*;

    #[derive(Debug, Default, Properties)]
    #[properties(wrapper_type = super::Call)]
    pub(crate) struct Call {
        /// TDLib's identifier; 0 until `createCall` answered.
        #[property(get)]
        pub(super) id: Cell<i32>,
        #[property(get, set, construct_only)]
        pub(super) user: OnceCell<model::User>,
        #[property(get, set, construct_only)]
        pub(super) is_outgoing: Cell<bool>,
        #[property(get, set, construct_only)]
        pub(super) is_video: Cell<bool>,
        /// The state line; empty while the duration is shown instead.
        #[property(get)]
        pub(super) state_text: RefCell<String>,
        /// The key fingerprint: 4 emoji, space separated; empty until ready.
        #[property(get)]
        pub(super) emojis: RefCell<String>,
        /// An incoming call that waits for Accept / Decline.
        #[property(get)]
        pub(super) is_ringing_incoming: Cell<bool>,
        /// The conversation runs: the duration counts.
        #[property(get)]
        pub(super) is_connected: Cell<bool>,
        /// The call is connected but this build cannot carry media.
        #[property(get)]
        pub(super) is_without_media: Cell<bool>,
        #[property(get)]
        pub(super) is_ended: Cell<bool>,
        /// How the call ended; empty while it runs.
        #[property(get)]
        pub(super) end_text: RefCell<String>,
        #[property(get)]
        pub(super) muted: Cell<bool>,
        #[property(get)]
        pub(super) video_enabled: Cell<bool>,
        /// The engine's identifier of the output device; empty for the default.
        #[property(get)]
        pub(super) audio_output: RefCell<String>,
        /// Somebody already shows this call in a window.
        pub(super) presented: Cell<bool>,
        /// Somebody already asks the user to rate this call.
        pub(super) rating_claimed: Cell<bool>,
        /// Monotonic microseconds at which the conversation started.
        pub(super) connected_at: Cell<Option<i64>>,
        /// The duration once the call is over, in seconds.
        pub(super) final_duration: Cell<Option<i32>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Call {
        const NAME: &'static str = "Call";
        type Type = super::Call;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Call {}
}

glib::wrapper! {
    /// A 1:1 call, kept current by the `CallManager`.
    pub(crate) struct Call(ObjectSubclass<imp::Call>);
}

impl Call {
    pub(super) fn new(user: &model::User, active: &ActiveCall) -> Self {
        let obj: Self = glib::Object::builder()
            .property("user", user)
            .property("is-outgoing", active.is_outgoing)
            .property("is-video", active.is_video)
            .build();
        obj.imp().video_enabled.set(active.is_video);
        obj.sync(active, 0);
        obj
    }

    /// Marks the call as shown. Returns `false` when another window already
    /// shows it, so that several windows of one account present it once.
    pub(crate) fn claim_presentation(&self) -> bool {
        !self.imp().presented.replace(true)
    }

    /// Like [`Self::claim_presentation`], for the rating dialog.
    pub(crate) fn claim_rating(&self) -> bool {
        !self.imp().rating_claimed.replace(true)
    }

    /// Seconds of conversation.
    pub(crate) fn duration(&self) -> i32 {
        let imp = self.imp();
        if let Some(duration) = imp.final_duration.get() {
            return duration;
        }
        imp.connected_at
            .get()
            .map(|start| ((glib::monotonic_time() - start) / 1_000_000) as i32)
            .unwrap_or(0)
    }

    /// Copies the machine's view of the call. `now_ms` is the machine's clock.
    pub(super) fn sync(&self, active: &ActiveCall, now_ms: u64) {
        let imp = self.imp();

        if imp.id.replace(active.id) != active.id {
            self.notify_id();
        }

        let state_text = text::phase_text(
            active.phase,
            active.media,
            active.is_outgoing,
            active.is_video,
        )
        .unwrap_or_default();
        if *imp.state_text.borrow() != state_text {
            imp.state_text.replace(state_text);
            self.notify_state_text();
        }

        let emojis = active.emojis.join(" ");
        if *imp.emojis.borrow() != emojis {
            imp.emojis.replace(emojis);
            self.notify_emojis();
        }

        let ringing = !active.is_outgoing && active.phase == Phase::Ringing;
        if imp.is_ringing_incoming.replace(ringing) != ringing {
            self.notify_is_ringing_incoming();
        }

        if imp.connected_at.get().is_none()
            && let Some(connected_at_ms) = active.connected_at_ms
        {
            let elapsed_us = now_ms.saturating_sub(connected_at_ms) as i64 * 1000;
            imp.connected_at
                .set(Some(glib::monotonic_time() - elapsed_us));
        }
        let connected = active.phase == Phase::Ready && active.connected_at_ms.is_some();
        if imp.is_connected.replace(connected) != connected {
            self.notify_is_connected();
        }

        let without_media = active.phase == Phase::Ready && active.media == MediaState::Unavailable;
        if imp.is_without_media.replace(without_media) != without_media {
            self.notify_is_without_media();
        }
    }

    pub(super) fn set_ended(&self, text: String, duration: i32) {
        let imp = self.imp();
        imp.final_duration.set(Some(duration));
        if imp.is_ringing_incoming.replace(false) {
            self.notify_is_ringing_incoming();
        }
        if imp.is_connected.replace(false) {
            self.notify_is_connected();
        }
        if imp.is_without_media.replace(false) {
            self.notify_is_without_media();
        }
        imp.end_text.replace(text);
        self.notify_end_text();
        if !imp.is_ended.replace(true) {
            self.notify_is_ended();
        }
    }

    pub(super) fn set_muted(&self, muted: bool) {
        if self.imp().muted.replace(muted) != muted {
            self.notify_muted();
        }
    }

    pub(super) fn set_video_enabled(&self, enabled: bool) {
        if self.imp().video_enabled.replace(enabled) != enabled {
            self.notify_video_enabled();
        }
    }

    pub(super) fn set_audio_output(&self, output: String) {
        if *self.imp().audio_output.borrow() != output {
            self.imp().audio_output.replace(output);
            self.notify_audio_output();
        }
    }
}
