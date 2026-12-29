//! Voice message recording in the composer: the microphone button, the
//! recording strip with its timer and level meter, cancel and send.
//!
//! Recording is hands-free ("locked" in the mobile apps' terms): one click
//! starts it, the same button — now a send button — finishes and sends, the
//! bin button or Escape discards.

use std::time::Duration;

use gettextrs::gettext;
use glib::clone;
use gtk::gdk;
use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

use super::ChatActionBar;
use super::compose::voice_recorder;
use super::compose::voice_recorder::VoiceRecorder;
use crate::utils;

/// A recording in progress.
pub(super) struct RecordingSession {
    recorder: Box<dyn VoiceRecorder>,
    timer: glib::SourceId,
}

impl RecordingSession {
    /// Stops the timer and throws the recording away.
    pub(super) fn discard(self) {
        self.timer.remove();
        self.recorder.cancel();
    }
}

/// `M:SS,T` — minutes, seconds and tenths, as the mobile apps show it.
pub(super) fn format_recording_time(milliseconds: u64) -> String {
    let tenths = milliseconds / 100;
    format!(
        "{}:{:02},{}",
        tenths / 600,
        tenths / 10 % 60,
        tenths % 10
    )
}

impl ChatActionBar {
    pub(super) fn is_recording(&self) -> bool {
        self.imp().recording.borrow().is_some()
    }

    pub(super) fn setup_recording(&self) {
        let imp = self.imp();
        imp.record_button.connect_clicked(clone!(
            #[weak(rename_to = obj)]
            self,
            move |_| {
                if obj.is_recording() {
                    obj.finish_recording();
                } else {
                    obj.start_recording();
                }
            }
        ));

        // Escape discards a recording from anywhere in the bar.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(clone!(
            #[weak(rename_to = obj)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, _| {
                if key == gdk::Key::Escape && obj.is_recording() {
                    obj.cancel_recording();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        ));
        self.add_controller(keys);
    }

    fn start_recording(&self) {
        let imp = self.imp();
        let Some(directory) = utils::temp_dir() else {
            utils::show_toast(self, gettext("The temporary directory doesn't exist"));
            return;
        };
        let stamp = glib::real_time();
        let path = directory.join(format!("voice-{stamp}.oga"));

        let recorder = match voice_recorder::start(&path) {
            Ok(recorder) => recorder,
            Err(error) => {
                utils::show_toast(self, error.message());
                return;
            }
        };

        let timer = glib::timeout_add_local(
            Duration::from_millis(100),
            clone!(
                #[weak(rename_to = obj)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    obj.recording_tick();
                    glib::ControlFlow::Continue
                }
            ),
        );
        imp.recording
            .replace(Some(RecordingSession { recorder, timer }));

        imp.recording_time_label
            .set_label(&format_recording_time(0));
        imp.recording_level.set_value(0.0);
        imp.recording_hint_label
            .set_label(&gettext("Recording… Esc to discard"));
        self.update_stack_page();
        self.update_send_button();
    }

    fn recording_tick(&self) {
        let imp = self.imp();
        let Some((duration, level)) = imp
            .recording
            .borrow()
            .as_ref()
            .map(|session| (session.recorder.duration_ms(), session.recorder.level()))
        else {
            return;
        };
        imp.recording_time_label
            .set_label(&format_recording_time(duration));
        imp.recording_level.set_value(f64::from(level));

        // Shares the typing cooldown: TDLib keeps an action alive for five
        // seconds, so one request per cooldown window is enough.
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                obj.send_chat_action(tdlib::enums::ChatAction::RecordingVoiceNote)
                    .await;
            }
        ));
    }

    /// Takes the session out and restores the entry.
    fn take_recording(&self) -> Option<Box<dyn VoiceRecorder>> {
        let session = self.imp().recording.take()?;
        session.timer.remove();
        self.update_stack_page();
        self.update_send_button();
        Some(session.recorder)
    }

    pub(super) fn cancel_recording(&self) {
        if let Some(recorder) = self.take_recording() {
            recorder.cancel();
            self.clear_chat_action();
        }
    }

    fn finish_recording(&self) {
        let Some(recorder) = self.take_recording() else {
            return;
        };
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                let recording = recorder.stop().await;
                obj.clear_chat_action();
                let recording = match recording {
                    Ok(recording) => recording,
                    Err(error) => {
                        utils::show_toast(&obj, error.message());
                        return;
                    }
                };
                if recording.duration_ms < voice_recorder::MIN_DURATION_MS {
                    _ = std::fs::remove_file(&recording.path);
                    utils::show_toast(&obj, gettext("The recording is too short"));
                    return;
                }
                let Some(path) = recording.path.to_str().map(str::to_owned) else {
                    return;
                };
                let content = tdlib::enums::InputMessageContent::InputMessageVoiceNote(
                    tdlib::types::InputMessageVoiceNote {
                        voice_note: tdlib::types::InputVoiceNote {
                            voice_note: tdlib::enums::InputFile::Local(
                                tdlib::types::InputFileLocal { path },
                            ),
                            // Rounded up, so a 0.9 s note is not sent as 0:00.
                            duration: recording.duration_ms.div_ceil(1000) as i32,
                            waveform: recording.waveform,
                        },
                        caption: None,
                        self_destruct_type: None,
                    },
                );
                obj.send_content(content, None).await;
            }
        ));
    }

    /// Tells the chat the recording indicator can go away now.
    fn clear_chat_action(&self) {
        let Some(chat) = self.chat() else {
            return;
        };
        let client_id = chat.session_().client_().id();
        let chat_id = chat.id();
        let topic = utils::ancestor::<_, crate::ui::ChatHistory>(self).and_then(|h| h.send_topic());
        self.imp().chat_action_in_cooldown.set(false);
        utils::spawn(async move {
            _ = tdlib::functions::send_chat_action(
                chat_id,
                topic,
                Some(tdlib::enums::ChatAction::Cancel),
                client_id,
            )
            .await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::format_recording_time;

    #[test]
    fn recording_time_has_minutes_seconds_and_tenths() {
        assert_eq!(format_recording_time(0), "0:00,0");
        assert_eq!(format_recording_time(950), "0:00,9");
        assert_eq!(format_recording_time(7_340), "0:07,3");
        assert_eq!(format_recording_time(61_000), "1:01,0");
        assert_eq!(format_recording_time(600_000), "10:00,0");
    }
}
