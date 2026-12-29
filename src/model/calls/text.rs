//! User-visible texts of calls.

use gettextrs::gettext;
use tdlib::enums::CallProblem;

use super::state::MediaState;
use super::state::Outcome;
use super::state::Phase;
use crate::i18n::gettext_f;
use crate::i18n::gettext_noop;

/// Formats a call duration as `M:SS`, or `H:MM:SS` from one hour on.
pub(crate) fn format_call_duration(seconds: i32) -> String {
    let seconds = seconds.max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// What to tell the user about how a call ended. `name` is the other user.
pub(crate) fn outcome_text(outcome: &Outcome, name: &str) -> String {
    match outcome {
        Outcome::HungUp => gettext("Call ended"),
        Outcome::Cancelled => gettext("Call cancelled"),
        Outcome::Missed => gettext("Missed call"),
        Outcome::NoAnswer => gettext_f("{name} didn't answer", &[("name", name)]),
        Outcome::Declined => gettext("Call declined"),
        Outcome::Busy => gettext_f("{name} is busy", &[("name", name)]),
        Outcome::Disconnected => gettext("Failed to connect"),
        Outcome::PrivacyRestricted => {
            gettext_f("Sorry, {name} doesn't accept calls.", &[("name", name)])
        }
        Outcome::PeerOutdated => gettext_f(
            "{name}'s app does not support calls. They need to update their app before you can call them.",
            &[("name", name)],
        ),
        Outcome::UpdateRequired => {
            gettext("This version of the app is too old for calls. Please update it.")
        }
        Outcome::UpgradedToGroupCall { .. } => gettext("The call was moved to a group call"),
        Outcome::Failed(message) if message.is_empty() => gettext("Call failed"),
        Outcome::Failed(message) => gettext_f("Call failed: {error}", &[("error", message)]),
    }
}

/// Whether the outcome is a problem the user has to be told about (a toast),
/// as opposed to the ordinary end of a call.
pub(crate) fn outcome_is_error(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::HungUp
        | Outcome::Cancelled
        | Outcome::Missed
        | Outcome::Declined
        | Outcome::UpgradedToGroupCall { .. } => false,
        Outcome::NoAnswer
        | Outcome::Busy
        | Outcome::Disconnected
        | Outcome::PrivacyRestricted
        | Outcome::PeerOutdated
        | Outcome::UpdateRequired
        | Outcome::Failed(_) => true,
    }
}

/// The state line of an active call. `None` once the conversation runs and
/// the duration is shown instead.
pub(crate) fn phase_text(
    phase: Phase,
    media: MediaState,
    is_outgoing: bool,
    is_video: bool,
) -> Option<String> {
    Some(match phase {
        Phase::Requesting => gettext("Requesting…"),
        Phase::Waiting => gettext("Waiting…"),
        Phase::Ringing if is_outgoing => gettext("Ringing…"),
        Phase::Ringing if is_video => gettext("Incoming video call"),
        Phase::Ringing => gettext("Incoming call"),
        Phase::ExchangingKeys => gettext("Exchanging encryption keys…"),
        Phase::HangingUp => gettext("Hanging up…"),
        Phase::Ready => match media {
            MediaState::Idle | MediaState::Connecting => gettext("Connecting…"),
            MediaState::Reconnecting => gettext("Reconnecting…"),
            MediaState::Unavailable | MediaState::Established => return None,
        },
    })
}

/// The line of a call in the calls history (`messageCall`).
pub(crate) fn call_message_text(
    is_outgoing: bool,
    is_video: bool,
    reason: &tdlib::enums::CallDiscardReason,
) -> String {
    use tdlib::enums::CallDiscardReason::*;

    match (reason, is_outgoing, is_video) {
        (Missed, true, false) => gettext("Cancelled call"),
        (Missed, true, true) => gettext("Cancelled video call"),
        (Missed, false, false) => gettext("Missed call"),
        (Missed, false, true) => gettext("Missed video call"),
        (Declined, true, _) => gettext("Line busy"),
        (Declined, false, false) => gettext("Declined call"),
        (Declined, false, true) => gettext("Declined video call"),
        (Empty | Disconnected | HungUp | UpgradeToGroupCall(_), true, false) => {
            gettext("Outgoing call")
        }
        (Empty | Disconnected | HungUp | UpgradeToGroupCall(_), true, true) => {
            gettext("Outgoing video call")
        }
        (Empty | Disconnected | HungUp | UpgradeToGroupCall(_), false, false) => {
            gettext("Incoming call")
        }
        (Empty | Disconnected | HungUp | UpgradeToGroupCall(_), false, true) => {
            gettext("Incoming video call")
        }
    }
}

/// The line of a conference call in the calls history (`messageGroupCall`).
/// `was_missed` covers both a call nobody picked up and a declined one.
pub(crate) fn group_call_message_text(
    is_outgoing: bool,
    is_video: bool,
    is_active: bool,
    was_missed: bool,
) -> String {
    match (is_active, was_missed, is_outgoing, is_video) {
        (true, _, _, false) => gettext("Ongoing group call"),
        (true, _, _, true) => gettext("Ongoing group video call"),
        (false, true, true, false) => gettext("Unanswered group call"),
        (false, true, true, true) => gettext("Unanswered group video call"),
        (false, true, false, false) => gettext("Missed group call"),
        (false, true, false, true) => gettext("Missed group video call"),
        (false, false, true, false) => gettext("Outgoing group call"),
        (false, false, true, true) => gettext("Outgoing group video call"),
        (false, false, false, false) => gettext("Incoming group call"),
        (false, false, false, true) => gettext("Incoming group video call"),
    }
}

/// Whether a call of the history was missed by the current user.
pub(crate) fn call_message_is_missed(
    is_outgoing: bool,
    reason: &tdlib::enums::CallDiscardReason,
) -> bool {
    !is_outgoing && matches!(reason, tdlib::enums::CallDiscardReason::Missed)
}

/// The notice shown while a call runs without a media engine.
pub(crate) fn no_media_notice() -> String {
    gettext(
        "Connected, but there is no audio or video: this build has no media engine. The other side can't hear you.",
    )
}

/// The answer to actions that need a media engine.
pub(crate) fn not_in_this_build() -> String {
    gettext("Not available in this build: it has no media engine")
}

/// The problems a user can report with a rating below five stars, in the
/// order of the reference clients, with their msgids.
pub(crate) fn call_problems(is_video: bool) -> Vec<(CallProblem, &'static str)> {
    let mut problems = vec![
        (CallProblem::Echo, gettext_noop("I heard my own voice")),
        (CallProblem::Noise, gettext_noop("I heard background noise")),
        (
            CallProblem::Interruptions,
            gettext_noop("The other side kept disappearing"),
        ),
        (
            CallProblem::DistortedSpeech,
            gettext_noop("Speech was distorted"),
        ),
        (
            CallProblem::SilentLocal,
            gettext_noop("I couldn't hear the other side"),
        ),
        (
            CallProblem::SilentRemote,
            gettext_noop("The other side couldn't hear me"),
        ),
        (
            CallProblem::Dropped,
            gettext_noop("Call ended unexpectedly"),
        ),
    ];
    if is_video {
        problems.push((
            CallProblem::DistortedVideo,
            gettext_noop("Video was distorted"),
        ));
        problems.push((
            CallProblem::PixelatedVideo,
            gettext_noop("Video was pixelated"),
        ));
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(format_call_duration(0), "0:00");
        assert_eq!(format_call_duration(7), "0:07");
        assert_eq!(format_call_duration(65), "1:05");
        assert_eq!(format_call_duration(600), "10:00");
        assert_eq!(format_call_duration(3599), "59:59");
        assert_eq!(format_call_duration(3600), "1:00:00");
        assert_eq!(format_call_duration(3661), "1:01:01");
        assert_eq!(format_call_duration(36_000 + 62), "10:01:02");
        assert_eq!(format_call_duration(-5), "0:00");
    }

    #[test]
    fn group_call_lines() {
        assert_eq!(
            group_call_message_text(false, false, true, false),
            "Ongoing group call"
        );
        // An active call is ongoing whatever the other flags say.
        assert_eq!(
            group_call_message_text(true, true, true, true),
            "Ongoing group video call"
        );
        assert_eq!(
            group_call_message_text(false, false, false, true),
            "Missed group call"
        );
        assert_eq!(
            group_call_message_text(true, true, false, true),
            "Unanswered group video call"
        );
        assert_eq!(
            group_call_message_text(true, false, false, false),
            "Outgoing group call"
        );
        assert_eq!(
            group_call_message_text(false, true, false, false),
            "Incoming group video call"
        );
    }

    #[test]
    fn outcome_texts() {
        let name = "Ann";
        assert_eq!(outcome_text(&Outcome::HungUp, name), "Call ended");
        assert_eq!(outcome_text(&Outcome::Cancelled, name), "Call cancelled");
        assert_eq!(outcome_text(&Outcome::Missed, name), "Missed call");
        assert_eq!(outcome_text(&Outcome::NoAnswer, name), "Ann didn't answer");
        assert_eq!(outcome_text(&Outcome::Declined, name), "Call declined");
        assert_eq!(outcome_text(&Outcome::Busy, name), "Ann is busy");
        assert_eq!(
            outcome_text(&Outcome::Disconnected, name),
            "Failed to connect"
        );
        assert_eq!(
            outcome_text(&Outcome::PrivacyRestricted, name),
            "Sorry, Ann doesn't accept calls."
        );
        assert!(outcome_text(&Outcome::PeerOutdated, name).starts_with("Ann's app does not"));
        assert!(outcome_text(&Outcome::UpdateRequired, name).contains("update"));
        assert_eq!(
            outcome_text(
                &Outcome::UpgradedToGroupCall {
                    invite_link: String::new()
                },
                name
            ),
            "The call was moved to a group call"
        );
        assert_eq!(
            outcome_text(&Outcome::Failed(String::new()), name),
            "Call failed"
        );
        assert_eq!(
            outcome_text(&Outcome::Failed("FLOOD".into()), name),
            "Call failed: FLOOD"
        );
    }

    #[test]
    fn only_problems_are_errors() {
        assert!(!outcome_is_error(&Outcome::HungUp));
        assert!(!outcome_is_error(&Outcome::Missed));
        assert!(!outcome_is_error(&Outcome::Declined));
        assert!(outcome_is_error(&Outcome::PrivacyRestricted));
        assert!(outcome_is_error(&Outcome::Busy));
        assert!(outcome_is_error(&Outcome::Failed(String::new())));
    }

    #[test]
    fn phase_texts() {
        use MediaState::*;
        let text = |phase, media, outgoing, video| phase_text(phase, media, outgoing, video);
        assert_eq!(
            text(Phase::Requesting, Idle, true, false).unwrap(),
            "Requesting…"
        );
        assert_eq!(text(Phase::Waiting, Idle, true, false).unwrap(), "Waiting…");
        assert_eq!(text(Phase::Ringing, Idle, true, false).unwrap(), "Ringing…");
        assert_eq!(
            text(Phase::Ringing, Idle, false, false).unwrap(),
            "Incoming call"
        );
        assert_eq!(
            text(Phase::Ringing, Idle, false, true).unwrap(),
            "Incoming video call"
        );
        assert_eq!(
            text(Phase::Ready, Connecting, true, false).unwrap(),
            "Connecting…"
        );
        assert_eq!(
            text(Phase::Ready, Reconnecting, true, false).unwrap(),
            "Reconnecting…"
        );
        // The duration takes over.
        assert_eq!(text(Phase::Ready, Established, true, false), None);
        assert_eq!(text(Phase::Ready, Unavailable, true, false), None);
    }

    #[test]
    fn history_lines() {
        use tdlib::enums::CallDiscardReason::*;
        assert_eq!(call_message_text(true, false, &HungUp), "Outgoing call");
        assert_eq!(
            call_message_text(false, true, &HungUp),
            "Incoming video call"
        );
        assert_eq!(call_message_text(false, false, &Missed), "Missed call");
        assert_eq!(call_message_text(true, false, &Missed), "Cancelled call");
        assert_eq!(call_message_text(true, true, &Declined), "Line busy");
        assert_eq!(call_message_text(false, false, &Declined), "Declined call");
        assert_eq!(call_message_text(false, false, &Empty), "Incoming call");
        assert!(call_message_is_missed(false, &Missed));
        assert!(!call_message_is_missed(true, &Missed));
        assert!(!call_message_is_missed(false, &Declined));
    }

    #[test]
    fn video_problems_only_for_video_calls() {
        assert_eq!(call_problems(false).len(), 7);
        assert_eq!(call_problems(true).len(), 9);
    }
}
