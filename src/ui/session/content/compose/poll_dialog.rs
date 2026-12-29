//! "New Poll" dialog → `inputMessagePoll`.

use adw::prelude::*;
use gettextrs::gettext;
use glib::clone;
use gtk::glib;

use super::GrowingRows;
use super::form_dialog;
use super::plain;
use crate::utils;

/// Fewest answer options the dialog accepts (as the official clients do).
pub(crate) const POLL_MIN_OPTIONS: usize = 2;
/// Most answer options the dialog offers.
pub(crate) const POLL_MAX_OPTIONS: usize = 12;
const QUESTION_MAX_LENGTH: i32 = 255;
const OPTION_MAX_LENGTH: i32 = 100;
const EXPLANATION_MAX_LENGTH: i32 = 200;
/// `poll_open_period_max` before the option is known.
const DEFAULT_OPEN_PERIOD_MAX: i64 = 600;

/// What the dialog collected, before validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PollDraft {
    pub(crate) question: String,
    /// Option rows in order, blank ones included.
    pub(crate) options: Vec<String>,
    pub(crate) anonymous: bool,
    pub(crate) multiple_answers: bool,
    pub(crate) quiz: bool,
    /// Index into `options` of the correct quiz answer.
    pub(crate) correct_option: Option<usize>,
    pub(crate) explanation: String,
    /// Seconds the poll stays open; 0 for no limit.
    pub(crate) open_period: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PollError {
    NoQuestion,
    TooFewOptions,
    TooManyOptions,
    NoCorrectOption,
}

impl PollError {
    fn message(self) -> String {
        match self {
            Self::NoQuestion => gettext("Enter a question"),
            Self::TooFewOptions => gettext("Add at least two answer options"),
            Self::TooManyOptions => gettext("Too many answer options"),
            Self::NoCorrectOption => gettext("Choose the correct answer"),
        }
    }
}

/// Validates a draft and builds the message content. Blank option rows are
/// dropped, and the correct answer's index is remapped accordingly.
pub(crate) fn build_poll(draft: &PollDraft) -> Result<tdlib::types::InputMessagePoll, PollError> {
    let question = draft.question.trim();
    if question.is_empty() {
        return Err(PollError::NoQuestion);
    }

    let mut options = Vec::new();
    let mut correct = None;
    for (index, option) in draft.options.iter().enumerate() {
        let option = option.trim();
        if option.is_empty() {
            continue;
        }
        if draft.correct_option == Some(index) {
            correct = Some(options.len() as i32);
        }
        options.push(tdlib::types::InputPollOption {
            text: plain(option),
            media: None,
        });
    }
    if options.len() < POLL_MIN_OPTIONS {
        return Err(PollError::TooFewOptions);
    }
    if options.len() > POLL_MAX_OPTIONS {
        return Err(PollError::TooManyOptions);
    }

    let r#type = if draft.quiz {
        tdlib::enums::InputPollType::Quiz(tdlib::types::InputPollTypeQuiz {
            correct_option_ids: vec![correct.ok_or(PollError::NoCorrectOption)?],
            explanation: plain(draft.explanation.trim()),
            explanation_media: None,
        })
    } else {
        tdlib::enums::InputPollType::Regular(tdlib::types::InputPollTypeRegular {
            allow_adding_options: false,
        })
    };

    Ok(tdlib::types::InputMessagePoll {
        question: plain(question),
        options,
        description: None,
        media: None,
        is_anonymous: draft.anonymous,
        // A quiz has exactly one correct answer and a single attempt.
        allows_multiple_answers: draft.multiple_answers && !draft.quiz,
        allows_revoting: !draft.quiz,
        members_only: false,
        country_codes: Vec::new(),
        shuffle_options: false,
        hide_results_until_closes: false,
        r#type,
        open_period: draft.open_period.max(0),
        close_date: 0,
    })
}

/// The "open for" choices that fit under the server's maximum, in seconds;
/// always starts with 0 ("no limit").
pub(crate) fn open_period_choices(max: i64) -> Vec<i32> {
    [0, 60, 300, 600, 3600, 6 * 3600, 24 * 3600, 3 * 24 * 3600]
        .into_iter()
        .filter(|period| i64::from(*period) <= max)
        .collect()
}

/// Constraints the chat (or a bot keyboard button) puts on the poll.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PollDialogOptions {
    /// Channels only accept anonymous polls.
    pub(crate) force_anonymous: bool,
    pub(crate) force_quiz: bool,
    pub(crate) force_regular: bool,
}

pub(crate) fn present(
    parent: &impl IsA<gtk::Widget>,
    client_id: i32,
    options: PollDialogOptions,
    on_send: impl Fn(tdlib::enums::InputMessageContent) + 'static,
) {
    let form = form_dialog(&gettext("New Poll"), &gettext("_Send"));

    let question_group = adw::PreferencesGroup::new();
    let question = adw::EntryRow::builder()
        .title(gettext("Question"))
        .max_length(QUESTION_MAX_LENGTH)
        .build();
    question_group.add(&question);
    form.page.add(&question_group);

    let options_group = adw::PreferencesGroup::builder()
        .title(gettext("Answer Options"))
        .build();
    let rows = GrowingRows::new(
        &options_group,
        &gettext("Option"),
        POLL_MIN_OPTIONS,
        POLL_MAX_OPTIONS,
        OPTION_MAX_LENGTH,
    );
    form.page.add(&options_group);

    let settings = adw::PreferencesGroup::builder()
        .title(gettext("Settings"))
        .build();
    let anonymous = adw::SwitchRow::builder()
        .title(gettext("Anonymous Voting"))
        .active(true)
        .sensitive(!options.force_anonymous)
        .build();
    let multiple = adw::SwitchRow::builder()
        .title(gettext("Multiple Answers"))
        .sensitive(!options.force_quiz)
        .build();
    let quiz = adw::SwitchRow::builder()
        .title(gettext("Quiz Mode"))
        .subtitle(gettext("One answer is correct; votes can't be changed"))
        .active(options.force_quiz)
        .sensitive(!options.force_quiz && !options.force_regular)
        .build();
    let explanation = adw::EntryRow::builder()
        .title(gettext("Explanation"))
        .max_length(EXPLANATION_MAX_LENGTH)
        .visible(options.force_quiz)
        .build();
    let periods = std::rc::Rc::new(std::cell::RefCell::new(open_period_choices(
        DEFAULT_OPEN_PERIOD_MAX,
    )));
    let duration = adw::ComboRow::builder()
        .title(gettext("Open For"))
        .model(&period_model(&periods.borrow()))
        .build();
    settings.add(&anonymous);
    settings.add(&multiple);
    settings.add(&quiz);
    settings.add(&explanation);
    settings.add(&duration);
    form.page.add(&settings);
    rows.set_checks_visible(options.force_quiz);

    quiz.connect_active_notify(clone!(
        #[weak]
        multiple,
        #[weak]
        explanation,
        #[weak]
        rows,
        move |quiz| {
            let on = quiz.is_active();
            rows.set_checks_visible(on);
            explanation.set_visible(on);
            multiple.set_sensitive(!on);
            if on {
                multiple.set_active(false);
            }
        }
    ));

    // The longest period the server accepts is an option; widen or narrow
    // the choices once it is known.
    utils::spawn(clone!(
        #[weak]
        duration,
        #[strong]
        periods,
        async move {
            let max = match tdlib::functions::get_option(
                String::from("poll_open_period_max"),
                client_id,
            )
            .await
            {
                Ok(tdlib::enums::OptionValue::Integer(value)) => value.value,
                _ => return,
            };
            let choices = open_period_choices(max);
            if *periods.borrow() != choices {
                duration.set_model(Some(&period_model(&choices)));
                periods.replace(choices);
            }
        }
    ));

    let dialog = form.dialog.clone();
    let toasts = form.toasts.clone();
    form.accept.connect_clicked(clone!(
        #[weak]
        dialog,
        #[weak]
        question,
        #[weak]
        anonymous,
        #[weak]
        multiple,
        #[weak]
        quiz,
        #[weak]
        explanation,
        #[weak]
        duration,
        #[strong]
        rows,
        #[strong]
        periods,
        move |_| {
            let draft = PollDraft {
                question: question.text().into(),
                options: rows.texts(),
                anonymous: anonymous.is_active(),
                multiple_answers: multiple.is_active(),
                quiz: quiz.is_active(),
                correct_option: rows.checked(),
                explanation: explanation.text().into(),
                open_period: periods
                    .borrow()
                    .get(duration.selected() as usize)
                    .copied()
                    .unwrap_or(0),
            };
            match build_poll(&draft) {
                Ok(poll) => {
                    on_send(tdlib::enums::InputMessageContent::InputMessagePoll(poll));
                    dialog.close();
                }
                Err(error) => toasts.add_toast(adw::Toast::new(&error.message())),
            }
        }
    ));

    form.dialog.present(Some(parent));
    question.grab_focus();
}

fn period_model(periods: &[i32]) -> gtk::StringList {
    let labels: Vec<String> = periods
        .iter()
        .map(|period| match period {
            0 => gettext("No Limit"),
            seconds => utils::human_friendly_duration(*seconds),
        })
        .collect();
    gtk::StringList::new(&labels.iter().map(String::as_str).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> PollDraft {
        PollDraft {
            question: String::from(" Tea or coffee? "),
            options: vec![
                String::from("Tea"),
                String::new(),
                String::from(" Coffee "),
                String::from("   "),
            ],
            anonymous: true,
            ..Default::default()
        }
    }

    #[test]
    fn regular_poll_drops_blank_options_and_trims() {
        let poll = build_poll(&draft()).unwrap();
        assert_eq!(poll.question.text, "Tea or coffee?");
        let texts: Vec<&str> = poll.options.iter().map(|o| o.text.text.as_str()).collect();
        assert_eq!(texts, ["Tea", "Coffee"]);
        assert!(poll.is_anonymous);
        assert!(!poll.allows_multiple_answers);
        assert!(poll.allows_revoting);
        assert_eq!(poll.open_period, 0);
        assert!(matches!(
            poll.r#type,
            tdlib::enums::InputPollType::Regular(_)
        ));
    }

    #[test]
    fn quiz_remaps_the_correct_option_past_blank_rows() {
        let quiz = PollDraft {
            quiz: true,
            multiple_answers: true,
            correct_option: Some(2),
            explanation: String::from(" Because. "),
            ..draft()
        };
        let poll = build_poll(&quiz).unwrap();
        let tdlib::enums::InputPollType::Quiz(data) = poll.r#type else {
            panic!("not a quiz");
        };
        // Row 2 ("Coffee") is the second non-blank option.
        assert_eq!(data.correct_option_ids, vec![1]);
        assert_eq!(data.explanation.text, "Because.");
        assert!(!poll.allows_multiple_answers);
        assert!(!poll.allows_revoting);
    }

    #[test]
    fn validation_errors() {
        let no_question = PollDraft {
            question: String::from("  "),
            ..draft()
        };
        assert_eq!(build_poll(&no_question), Err(PollError::NoQuestion));

        let one_option = PollDraft {
            options: vec![String::from("Only"), String::new()],
            ..draft()
        };
        assert_eq!(build_poll(&one_option), Err(PollError::TooFewOptions));

        let too_many = PollDraft {
            options: (0..13).map(|i| i.to_string()).collect(),
            ..draft()
        };
        assert_eq!(build_poll(&too_many), Err(PollError::TooManyOptions));

        let no_answer = PollDraft {
            quiz: true,
            correct_option: None,
            ..draft()
        };
        assert_eq!(build_poll(&no_answer), Err(PollError::NoCorrectOption));

        // The marked row is blank, so it is not an option at all.
        let blank_answer = PollDraft {
            quiz: true,
            correct_option: Some(1),
            ..draft()
        };
        assert_eq!(build_poll(&blank_answer), Err(PollError::NoCorrectOption));
    }

    #[test]
    fn open_period_choices_respect_the_maximum() {
        assert_eq!(open_period_choices(600), vec![0, 60, 300, 600]);
        assert_eq!(open_period_choices(30), vec![0]);
        assert_eq!(open_period_choices(i64::MAX).len(), 8);
    }
}
