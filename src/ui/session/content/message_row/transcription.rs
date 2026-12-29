//! Speech recognition of voice and video notes: the "transcribe" button and
//! the panel with the text (`recognizeSpeech`, the `speech_recognition_result`
//! of the note as it arrives with `updateMessageContent`, and
//! `rateSpeechRecognition`). Shared by the voice note and video note rows.

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;

use gettextrs::gettext;
use glib::clone;
use gtk::glib;
use gtk::prelude::*;

use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::utils;

/// What the note's `speech_recognition_result` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    /// Not asked for yet.
    Idle,
    /// Recognition is running; the text so far.
    Pending(String),
    Text(String),
    Error(String),
}

pub(super) fn state_of(result: Option<&tdlib::enums::SpeechRecognitionResult>) -> State {
    use tdlib::enums::SpeechRecognitionResult as R;

    match result {
        None => State::Idle,
        Some(R::Pending(data)) => State::Pending(data.partial_text.clone()),
        Some(R::Text(data)) => State::Text(data.text.clone()),
        Some(R::Error(data)) => State::Error(data.error.message.clone()),
    }
}

/// Whether the user may ask for a transcription.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Availability {
    /// Premium, or a free attempt is left (`Some(left)` for the trial).
    Allowed { trial_left: Option<i32> },
    /// No Premium and no free trial on this account.
    PremiumRequired,
    /// The weekly free attempts are used up; resets at the date (0: unknown).
    TrialExhausted { next_reset_date: i32 },
    /// Longer than the free trial transcribes.
    TooLong { max_duration: i32 },
}

/// Applies the Premium / free trial rules of `updateSpeechRecognitionTrial`.
/// The user's own outgoing notes are not exempt: the server decides those the
/// same way.
pub(super) fn availability(
    is_premium: bool,
    trial: Option<&tdlib::types::UpdateSpeechRecognitionTrial>,
    duration: i32,
) -> Availability {
    if is_premium {
        return Availability::Allowed { trial_left: None };
    }
    let Some(trial) = trial.filter(|trial| trial.weekly_count > 0) else {
        return Availability::PremiumRequired;
    };
    if trial.left_count <= 0 {
        return Availability::TrialExhausted {
            next_reset_date: trial.next_reset_date,
        };
    }
    if trial.max_media_duration > 0 && duration > trial.max_media_duration {
        return Availability::TooLong {
            max_duration: trial.max_media_duration,
        };
    }
    Availability::Allowed {
        trial_left: Some(trial.left_count),
    }
}

/// The message explaining why a transcription is not available. It is shown
/// as a toast, which is one line of about 30 characters on a phone: keep
/// each text that short.
fn refusal_text(availability: Availability) -> Option<String> {
    match availability {
        Availability::Allowed { .. } => None,
        Availability::PremiumRequired => {
            Some(gettext("Transcription needs Premium"))
        }
        Availability::TrialExhausted { next_reset_date } => Some(if next_reset_date > 0 {
            gettext_f(
                "No free transcriptions until {date}",
                &[("date", &strings::format_date_time(next_reset_date))],
            )
        } else {
            gettext("No free transcriptions left this week")
        }),
        Availability::TooLong { max_duration } => Some(gettext_f(
            "Over {duration}: needs Premium",
            &[("duration", &utils::format_duration(max_duration))],
        )),
    }
}

/// The transcription controls of one row.
pub(super) struct Transcription {
    /// The "transcribe" toggle, to be placed next to the player.
    pub(super) button: gtk::Button,
    /// The text panel, to be placed under the player.
    pub(super) panel: gtk::Revealer,
    spinner: adw::Spinner,
    text_label: gtk::Label,
    rate_box: gtk::Box,
    message: glib::WeakRef<model::Message>,
    duration: Cell<i32>,
    state: RefCell<State>,
    /// The user opened the panel (asked for, or re-opened, the text).
    expanded: Cell<bool>,
    /// Messages already rated in this session (one rating per result).
    rated: Cell<bool>,
}

impl std::fmt::Debug for Transcription {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transcription")
            .field("state", &self.state)
            .field("expanded", &self.expanded)
            .finish_non_exhaustive()
    }
}

impl Transcription {
    pub(super) fn new() -> Rc<Self> {
        let button = gtk::Button::builder()
            .child(
                &gtk::Label::builder()
                    .label("A\u{2192}")
                    .css_classes(["caption-heading"])
                    .build(),
            )
            .valign(gtk::Align::Center)
            .tooltip_text(gettext("Transcribe"))
            .css_classes(["flat", "circular", "transcribe-button"])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(&gettext("Transcribe"))]);

        let spinner = adw::Spinner::builder()
            .halign(gtk::Align::Start)
            .width_request(16)
            .height_request(16)
            .visible(false)
            .build();
        let text_label = gtk::Label::builder()
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .xalign(0.0)
            .selectable(false)
            .css_classes([super::label::SELECTABLE_TEXT_CLASS])
            .max_width_chars(36)
            .build();

        let good = gtk::Button::builder()
            .label("\u{1F44D}")
            .tooltip_text(gettext("The transcription is good"))
            .css_classes(["flat", "circular"])
            .build();
        let bad = gtk::Button::builder()
            .label("\u{1F44E}")
            .tooltip_text(gettext("The transcription is bad"))
            .css_classes(["flat", "circular"])
            .build();
        // At the start of the line with room under it: the bubble draws the
        // message time over its bottom end corner, where the thumbs used to
        // sit.
        let rate_box = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::Start)
            .margin_bottom(12)
            .visible(false)
            .build();
        rate_box.append(
            &gtk::Label::builder()
                .label(gettext("Rate transcription"))
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        rate_box.append(&good);
        rate_box.append(&bad);

        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .css_classes(["transcription"])
            .build();
        content.append(&spinner);
        content.append(&text_label);
        content.append(&rate_box);
        let panel = gtk::Revealer::builder()
            .child(&content)
            .reveal_child(false)
            .build();

        let this = Rc::new(Self {
            button,
            panel,
            spinner,
            text_label,
            rate_box,
            message: glib::WeakRef::new(),
            duration: Cell::new(0),
            state: RefCell::new(State::Idle),
            expanded: Cell::new(false),
            rated: Cell::new(false),
        });

        this.button.connect_clicked(clone!(
            #[weak]
            this,
            move |_| this.toggle()
        ));
        good.connect_clicked(clone!(
            #[weak]
            this,
            move |_| this.rate(true)
        ));
        bad.connect_clicked(clone!(
            #[weak]
            this,
            move |_| this.rate(false)
        ));
        this
    }

    /// Binds the controls to `message`, whose note lasts `duration` seconds
    /// and currently carries `result`.
    pub(super) fn bind(
        &self,
        message: &model::Message,
        duration: i32,
        result: Option<&tdlib::enums::SpeechRecognitionResult>,
    ) {
        let same = self.message.upgrade().as_ref() == Some(message);
        if !same {
            self.message.set(Some(message));
            self.expanded.set(false);
            self.rated.set(false);
        }
        self.duration.set(duration);
        // Speech recognition does not exist in secret chats.
        self.button.set_visible(!matches!(
            message.chat_().chat_type(),
            model::ChatType::Secret(_)
        ));
        self.update(result);
    }

    /// Applies a new `speech_recognition_result` of the bound message.
    pub(super) fn update(&self, result: Option<&tdlib::enums::SpeechRecognitionResult>) {
        let state = state_of(result);
        self.state.replace(state.clone());

        match &state {
            State::Idle => {
                self.spinner.set_visible(false);
                self.text_label.set_label("");
                self.rate_box.set_visible(false);
            }
            State::Pending(partial) => {
                self.spinner.set_visible(true);
                self.text_label.set_label(partial);
                self.text_label.set_visible(!partial.is_empty());
                self.text_label.remove_css_class("error");
                self.rate_box.set_visible(false);
            }
            State::Text(text) => {
                self.spinner.set_visible(false);
                self.text_label.set_visible(true);
                self.text_label.remove_css_class("error");
                if text.trim().is_empty() {
                    self.text_label.set_label(&gettext("No speech recognised"));
                    self.rate_box.set_visible(false);
                } else {
                    self.text_label.set_label(text);
                    self.rate_box.set_visible(!self.rated.get());
                }
            }
            State::Error(error) => {
                self.spinner.set_visible(false);
                self.text_label.set_visible(true);
                self.text_label.add_css_class("error");
                self.text_label.set_label(&if error.is_empty() {
                    gettext("The message could not be transcribed")
                } else {
                    gettext_f(
                        "The message could not be transcribed: {error}",
                        &[("error", error)],
                    )
                });
                self.rate_box.set_visible(false);
            }
        }

        let revealed = self.expanded.get() && state != State::Idle;
        self.panel.set_reveal_child(revealed);
        if revealed {
            self.button.add_css_class("accent");
        } else {
            self.button.remove_css_class("accent");
        }
    }

    /// The button: asks for the transcription the first time, shows or hides
    /// the text afterwards.
    fn toggle(self: &Rc<Self>) {
        let Some(message) = self.message.upgrade() else {
            return;
        };
        let state = self.state.borrow().clone();
        match state {
            State::Pending(_) | State::Text(_) => {
                self.expanded.set(!self.expanded.get());
                self.refresh_reveal();
            }
            State::Idle | State::Error(_) => {
                let session = message.chat_().session_();
                let availability = availability(
                    session.me_().is_premium(),
                    session.speech_recognition_trial().as_ref(),
                    self.duration.get(),
                );
                if let Some(text) = refusal_text(availability) {
                    utils::show_toast(&self.button, text);
                    return;
                }
                self.expanded.set(true);
                // Show progress at once; the real state follows by update.
                self.spinner.set_visible(true);
                self.text_label.set_visible(false);
                self.rate_box.set_visible(false);
                self.panel.set_reveal_child(true);
                self.button.add_css_class("accent");

                let chat = message.chat_();
                let (chat_id, message_id) = (chat.id(), message.id());
                let client_id = session.client_().id();
                utils::spawn(clone!(
                    #[weak(rename_to = this)]
                    self,
                    async move {
                        if let Err(e) =
                            tdlib::functions::recognize_speech(chat_id, message_id, client_id).await
                        {
                            log::warn!("recognizeSpeech failed: {e:?}");
                            // Still on the same message and nothing arrived.
                            let unchanged = this
                                .message
                                .upgrade()
                                .is_some_and(|message| message.id() == message_id)
                                && matches!(*this.state.borrow(), State::Idle | State::Error(_));
                            if unchanged {
                                this.expanded.set(false);
                                this.refresh_reveal();
                                this.spinner.set_visible(false);
                            }
                            utils::show_toast(&this.button, e.message);
                        }
                    }
                ));
            }
        }
    }

    fn refresh_reveal(&self) {
        let revealed = self.expanded.get() && *self.state.borrow() != State::Idle;
        self.panel.set_reveal_child(revealed);
        if revealed {
            self.button.add_css_class("accent");
        } else {
            self.button.remove_css_class("accent");
        }
    }

    fn rate(self: &Rc<Self>, is_good: bool) {
        let Some(message) = self.message.upgrade() else {
            return;
        };
        self.rated.set(true);
        self.rate_box.set_visible(false);
        let chat = message.chat_();
        let (chat_id, message_id) = (chat.id(), message.id());
        let client_id = chat.session_().client_().id();
        let anchor = self.button.clone();
        utils::spawn(async move {
            match tdlib::functions::rate_speech_recognition(
                chat_id, message_id, is_good, client_id,
            )
            .await
            {
                Ok(()) => utils::show_toast(&anchor, gettext("Thank you for the feedback")),
                Err(e) => log::warn!("rateSpeechRecognition failed: {e:?}"),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use tdlib::enums::SpeechRecognitionResult as R;
    use tdlib::types::UpdateSpeechRecognitionTrial;

    use super::*;

    fn trial(max: i32, weekly: i32, left: i32) -> UpdateSpeechRecognitionTrial {
        UpdateSpeechRecognitionTrial {
            max_media_duration: max,
            weekly_count: weekly,
            left_count: left,
            next_reset_date: 1_700_000_000,
        }
    }

    #[test]
    fn every_result_kind_has_a_state() {
        assert_eq!(state_of(None), State::Idle);
        assert_eq!(
            state_of(Some(&R::Pending(
                tdlib::types::SpeechRecognitionResultPending {
                    partial_text: "hel".into()
                }
            ))),
            State::Pending("hel".into())
        );
        assert_eq!(
            state_of(Some(&R::Text(tdlib::types::SpeechRecognitionResultText {
                text: "hello".into()
            }))),
            State::Text("hello".into())
        );
        assert_eq!(
            state_of(Some(&R::Error(tdlib::types::SpeechRecognitionResultError {
                error: tdlib::types::Error {
                    code: 400,
                    message: "MSG_VOICE_TOO_LONG".into()
                }
            }))),
            State::Error("MSG_VOICE_TOO_LONG".into())
        );
    }

    #[test]
    fn premium_is_always_allowed() {
        assert_eq!(
            availability(true, None, 10_000),
            Availability::Allowed { trial_left: None }
        );
        assert_eq!(
            availability(true, Some(&trial(60, 2, 0)), 10_000),
            Availability::Allowed { trial_left: None }
        );
    }

    #[test]
    fn trial_rules_without_premium() {
        assert_eq!(availability(false, None, 5), Availability::PremiumRequired);
        assert_eq!(
            availability(false, Some(&trial(60, 0, 0)), 5),
            Availability::PremiumRequired
        );
        assert_eq!(
            availability(false, Some(&trial(60, 2, 0)), 5),
            Availability::TrialExhausted {
                next_reset_date: 1_700_000_000
            }
        );
        assert_eq!(
            availability(false, Some(&trial(60, 2, 1)), 61),
            Availability::TooLong { max_duration: 60 }
        );
        assert_eq!(
            availability(false, Some(&trial(60, 2, 1)), 60),
            Availability::Allowed {
                trial_left: Some(1)
            }
        );
    }
}
