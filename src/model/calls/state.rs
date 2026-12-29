//! The state machine of 1:1 calls.
//!
//! It is pure: events go in (TDLib updates, user actions, timer expirations,
//! engine reports), [`Effect`]s come out and the `CallManager` executes them.
//! One call is active at a time; a second incoming call is answered busy.

use std::collections::HashSet;
use std::time::Duration;

use tdlib::enums::CallDiscardReason;
use tdlib::enums::CallState;

use super::engine::CallConfig;
use super::engine::EngineError;
use super::engine::EngineState;

/// `VoIPService.CALL_MIN_LAYER` (Android, `messenger/voip/VoIPService.java`).
pub(crate) const CALL_MIN_LAYER: i32 = 65;
/// `Instance.getConnectionMaxLayer()` (Android, `messenger/voip/Instance.java`);
/// the same value as `InstanceV2ReferenceImpl::GetConnectionMaxLayer`.
pub(crate) const CALL_MAX_LAYER: i32 = 92;
/// What `tgcalls::Meta::Versions()` returns in the reference clients:
/// `InstanceV2Impl::GetVersions` and `InstanceV2ReferenceImpl::GetVersions`
/// (`jni/tgcalls/tgcalls/v2/InstanceV2Impl.cpp`, `InstanceV2ReferenceImpl.cpp`).
pub(crate) const REFERENCE_LIBRARY_VERSIONS: [&str; 7] = [
    "7.0.0", "8.0.0", "9.0.0", "12.0.0", "13.0.0", "10.0.0", "11.0.0",
];

/// An outgoing call that the other side did not receive in this time is
/// given up (`MessagesController.callReceiveTimeout`, default 20000 ms).
pub(crate) const RECEIVE_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a call rings (`MessagesController.callRingTimeout`, 90000 ms).
pub(crate) const RING_TIMEOUT: Duration = Duration::from_secs(90);
/// How long the key exchange and the transport may take
/// (`MessagesController.callConnectTimeout`, 30000 ms).
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
/// A hang up that the server does not confirm in this time ends locally
/// (`VoIPService.declineIncomingCall`, 5000 ms).
pub(crate) const HANG_UP_TIMEOUT: Duration = Duration::from_secs(5);

/// The `callProtocol` to advertise in `createCall` / `acceptCall`.
///
/// The reference clients send `udp_p2p = udp_reflector = true`,
/// `min_layer = CALL_MIN_LAYER`, `max_layer = Instance.getConnectionMaxLayer()`
/// and every tgcalls version they link (`VoIPService.startOutgoingCall` and
/// `VoIPService.acceptIncomingCall`). An engine reports its own versions;
/// without one the reference list is advertised, so that the signalling
/// completes and the call can reach its "no audio in this build" state.
pub(crate) fn call_protocol(engine_versions: &[String]) -> tdlib::types::CallProtocol {
    let library_versions = if engine_versions.is_empty() {
        REFERENCE_LIBRARY_VERSIONS
            .iter()
            .map(|version| version.to_string())
            .collect()
    } else {
        engine_versions.to_vec()
    };
    tdlib::types::CallProtocol {
        udp_p2p: true,
        udp_reflector: true,
        min_layer: CALL_MIN_LAYER,
        max_layer: CALL_MAX_LAYER,
        library_versions,
    }
}

/// Where the signalling of the call is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// `createCall` was sent.
    Requesting,
    /// Outgoing: the server created the call, the other side has not got it.
    Waiting,
    /// Outgoing: it rings on the other side. Incoming: it rings here.
    Ringing,
    ExchangingKeys,
    /// `callStateReady`: the signalling is done, see [`MediaState`].
    Ready,
    HangingUp,
}

/// Where the media transport is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaState {
    /// The call is not ready yet.
    Idle,
    /// The call is ready but this build has no media engine.
    Unavailable,
    Connecting,
    Established,
    Reconnecting,
}

/// How a call ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// One of the parties hung up after the conversation started.
    HungUp,
    /// The outgoing call was cancelled by the user before an answer.
    Cancelled,
    /// The incoming call was not answered.
    Missed,
    /// The outgoing call was not answered.
    NoAnswer,
    /// The incoming call was declined by the user.
    Declined,
    /// The other side declined the outgoing call or is in another call.
    Busy,
    Disconnected,
    /// The other user's privacy settings forbid the call.
    PrivacyRestricted,
    /// The other user's app is too old for calls.
    PeerOutdated,
    /// This app is too old for calls.
    UpdateRequired,
    UpgradedToGroupCall {
        invite_link: String,
    },
    /// Anything else, with the server's message.
    Failed(String),
}

/// The timers of a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Timer {
    Receive,
    Ring,
    Connect,
    HangUp,
}

impl Timer {
    pub(crate) const ALL: [Timer; 4] = [Timer::Receive, Timer::Ring, Timer::Connect, Timer::HangUp];

    pub(crate) fn duration(self) -> Duration {
        match self {
            Timer::Receive => RECEIVE_TIMEOUT,
            Timer::Ring => RING_TIMEOUT,
            Timer::Connect => CONNECT_TIMEOUT,
            Timer::HangUp => HANG_UP_TIMEOUT,
        }
    }
}

/// The call the machine is busy with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ActiveCall {
    /// Distinguishes this call from earlier ones (stale timers).
    pub(crate) seq: u32,
    /// TDLib's call identifier; 0 until `createCall` answered.
    pub(crate) id: i32,
    pub(crate) user_id: i64,
    pub(crate) is_outgoing: bool,
    pub(crate) is_video: bool,
    pub(crate) phase: Phase,
    pub(crate) media: MediaState,
    pub(crate) emojis: Vec<String>,
    /// When the conversation started, on the caller's clock.
    pub(crate) connected_at_ms: Option<u64>,
    outcome: Option<Outcome>,
    hang_up_after_request: bool,
    engine_started: bool,
}

impl ActiveCall {
    /// Seconds of conversation so far.
    pub(crate) fn duration(&self, now_ms: u64) -> i32 {
        self.connected_at_ms
            .map(|start| (now_ms.saturating_sub(start) / 1000) as i32)
            .unwrap_or(0)
    }
}

/// A call that is over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EndedCall {
    pub(crate) id: i32,
    pub(crate) user_id: i64,
    pub(crate) is_outgoing: bool,
    pub(crate) is_video: bool,
    pub(crate) outcome: Outcome,
    pub(crate) duration: i32,
    pub(crate) need_rating: bool,
    pub(crate) need_debug_information: bool,
    pub(crate) need_log: bool,
}

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Event {
    /// The user calls somebody.
    StartOutgoing {
        user_id: i64,
        is_video: bool,
    },
    /// The answer of `createCall`: the call identifier or `(code, message)`.
    CreateCallResult(Result<i32, (i32, String)>),
    /// `acceptCall` failed with `(code, message)`.
    AcceptFailed(i32, String),
    /// `updateCall`.
    Update(tdlib::types::Call),
    /// The user accepts the ringing incoming call.
    Accept,
    /// The user declines, cancels or hangs up.
    HangUp,
    /// A timer armed for the call with this `seq` fired.
    Timeout {
        timer: Timer,
        seq: u32,
    },
    /// The outcome of [`Effect::StartEngine`].
    EngineStarted(Result<(), EngineError>),
    EngineState(EngineState),
    /// The engine has data for the peer.
    SignalingFromEngine(Vec<u8>),
    /// `updateNewCallSignalingData`.
    SignalingFromPeer {
        call_id: i32,
        data: Vec<u8>,
    },
}

/// What the manager has to do.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    CreateCall {
        user_id: i64,
        is_video: bool,
        protocol: tdlib::types::CallProtocol,
    },
    AcceptCall {
        call_id: i32,
        protocol: tdlib::types::CallProtocol,
    },
    /// `discardCall`; the manager adds the engine's `connection_id`.
    DiscardCall {
        call_id: i32,
        is_disconnected: bool,
        duration: i32,
        is_video: bool,
    },
    SendSignaling {
        call_id: i32,
        data: Vec<u8>,
    },
    StartTimer(Timer),
    CancelTimer(Timer),
    CancelAllTimers,
    StartEngine(Box<CallConfig>),
    ForwardToEngine(Vec<u8>),
    StopEngine,
    /// A call became the active one.
    Started,
    /// The active call is over.
    Ended(EndedCall),
    /// The user tried to call while a call is active.
    AlreadyInCall,
    /// A second incoming call was answered busy.
    AnsweredBusy {
        user_id: i64,
    },
}

/// The machine. See the module documentation.
#[derive(Debug, Default)]
pub(crate) struct CallMachine {
    active: Option<ActiveCall>,
    /// Incoming calls answered busy whose end has not been reported yet.
    rejected: HashSet<i32>,
    library_versions: Vec<String>,
    next_seq: u32,
}

impl CallMachine {
    /// `library_versions` are the tgcalls versions of the engine (empty for
    /// the null engine).
    pub(crate) fn new(library_versions: Vec<String>) -> Self {
        Self {
            library_versions,
            ..Default::default()
        }
    }

    pub(crate) fn active(&self) -> Option<&ActiveCall> {
        self.active.as_ref()
    }

    pub(crate) fn handle(&mut self, event: Event, now_ms: u64) -> Vec<Effect> {
        let mut effects = Vec::new();
        match event {
            Event::StartOutgoing { user_id, is_video } => {
                if self.active.is_some() {
                    effects.push(Effect::AlreadyInCall);
                } else {
                    self.begin(0, user_id, true, is_video, Phase::Requesting);
                    effects.push(Effect::Started);
                    effects.push(Effect::CreateCall {
                        user_id,
                        is_video,
                        protocol: call_protocol(&self.library_versions),
                    });
                }
            }
            Event::CreateCallResult(Ok(id)) => self.adopt_id(id, &mut effects),
            Event::CreateCallResult(Err((code, message))) => {
                if self
                    .active
                    .as_ref()
                    .is_some_and(|call| call.is_outgoing && call.id == 0)
                {
                    self.finish(
                        outcome_from_error(code, &message),
                        None,
                        now_ms,
                        &mut effects,
                    );
                }
            }
            Event::AcceptFailed(code, message) => {
                if self.active.as_ref().is_some_and(|call| !call.is_outgoing) {
                    self.finish(
                        outcome_from_error(code, &message),
                        None,
                        now_ms,
                        &mut effects,
                    );
                }
            }
            Event::Update(call) => self.on_update(call, now_ms, &mut effects),
            Event::Accept => {
                if let Some(call) = &mut self.active
                    && !call.is_outgoing
                    && call.phase == Phase::Ringing
                {
                    call.phase = Phase::ExchangingKeys;
                    effects.push(Effect::CancelTimer(Timer::Ring));
                    effects.push(Effect::AcceptCall {
                        call_id: call.id,
                        protocol: call_protocol(&self.library_versions),
                    });
                    effects.push(Effect::StartTimer(Timer::Connect));
                }
            }
            Event::HangUp => self.hang_up(None, false, now_ms, &mut effects),
            Event::Timeout { timer, seq } => {
                if self.active.as_ref().is_some_and(|call| call.seq == seq) {
                    self.on_timeout(timer, now_ms, &mut effects);
                }
            }
            Event::EngineStarted(result) => {
                let Some(call) = &mut self.active else {
                    return effects;
                };
                if call.phase != Phase::Ready {
                    return effects;
                }
                match result {
                    Ok(()) => {
                        call.engine_started = true;
                        call.media = MediaState::Connecting;
                        effects.push(Effect::StartTimer(Timer::Connect));
                    }
                    Err(EngineError::NotBuilt) => {
                        call.media = MediaState::Unavailable;
                        call.connected_at_ms.get_or_insert(now_ms);
                    }
                    Err(EngineError::Failed(message)) => {
                        self.hang_up(Some(Outcome::Failed(message)), true, now_ms, &mut effects);
                    }
                }
            }
            Event::EngineState(state) => {
                let Some(call) = &mut self.active else {
                    return effects;
                };
                if call.phase != Phase::Ready || !call.engine_started {
                    return effects;
                }
                match state {
                    EngineState::Connecting => call.media = MediaState::Connecting,
                    EngineState::Established => {
                        call.media = MediaState::Established;
                        call.connected_at_ms.get_or_insert(now_ms);
                        effects.push(Effect::CancelTimer(Timer::Connect));
                    }
                    EngineState::Reconnecting => call.media = MediaState::Reconnecting,
                    EngineState::Failed => {
                        self.hang_up(Some(Outcome::Disconnected), true, now_ms, &mut effects);
                    }
                }
            }
            Event::SignalingFromEngine(data) => {
                if let Some(call) = &self.active
                    && call.phase == Phase::Ready
                {
                    effects.push(Effect::SendSignaling {
                        call_id: call.id,
                        data,
                    });
                }
            }
            Event::SignalingFromPeer { call_id, data } => {
                if let Some(call) = &self.active
                    && call.id == call_id
                    && call.engine_started
                {
                    effects.push(Effect::ForwardToEngine(data));
                }
            }
        }
        effects
    }

    fn begin(&mut self, id: i32, user_id: i64, is_outgoing: bool, is_video: bool, phase: Phase) {
        self.next_seq += 1;
        self.active = Some(ActiveCall {
            seq: self.next_seq,
            id,
            user_id,
            is_outgoing,
            is_video,
            phase,
            media: MediaState::Idle,
            emojis: Vec::new(),
            connected_at_ms: None,
            outcome: None,
            hang_up_after_request: false,
            engine_started: false,
        });
    }

    /// The identifier of the outgoing call became known.
    fn adopt_id(&mut self, id: i32, effects: &mut Vec<Effect>) {
        let Some(call) = &mut self.active else {
            return;
        };
        if !call.is_outgoing || call.id != 0 {
            return;
        }
        call.id = id;
        if call.hang_up_after_request {
            // The user gave up while `createCall` was on its way.
            call.hang_up_after_request = false;
            effects.push(Effect::DiscardCall {
                call_id: id,
                is_disconnected: false,
                duration: 0,
                is_video: call.is_video,
            });
        }
    }

    fn on_update(&mut self, td_call: tdlib::types::Call, now_ms: u64, effects: &mut Vec<Effect>) {
        // `updateCall` can overtake the answer of `createCall`.
        if let Some(call) = &self.active
            && call.id == 0
            && call.is_outgoing
            && td_call.is_outgoing
            && td_call.user_id == call.user_id
        {
            self.adopt_id(td_call.id, effects);
        }

        let is_active = self
            .active
            .as_ref()
            .is_some_and(|call| call.id == td_call.id);
        if !is_active {
            self.on_other_call(td_call, effects);
            return;
        }
        let call = self.active.as_mut().unwrap();

        match td_call.state {
            CallState::Pending(pending) => {
                if !call.is_outgoing || call.phase == Phase::HangingUp {
                    return;
                }
                if call.phase == Phase::Requesting && pending.is_created {
                    call.phase = Phase::Waiting;
                    effects.push(Effect::StartTimer(Timer::Receive));
                }
                if call.phase == Phase::Waiting && pending.is_received {
                    call.phase = Phase::Ringing;
                    effects.push(Effect::CancelTimer(Timer::Receive));
                    effects.push(Effect::StartTimer(Timer::Ring));
                }
            }
            CallState::ExchangingKeys => {
                if matches!(call.phase, Phase::HangingUp | Phase::Ready) {
                    return;
                }
                if call.phase != Phase::ExchangingKeys {
                    call.phase = Phase::ExchangingKeys;
                    effects.push(Effect::CancelTimer(Timer::Receive));
                    effects.push(Effect::CancelTimer(Timer::Ring));
                    effects.push(Effect::StartTimer(Timer::Connect));
                }
            }
            CallState::Ready(ready) => {
                if matches!(call.phase, Phase::HangingUp | Phase::Ready) {
                    return;
                }
                call.phase = Phase::Ready;
                call.emojis = ready.emojis.clone();
                effects.push(Effect::CancelTimer(Timer::Receive));
                effects.push(Effect::CancelTimer(Timer::Ring));
                effects.push(Effect::CancelTimer(Timer::Connect));
                effects.push(Effect::StartEngine(Box::new(CallConfig::from_ready(
                    call.id,
                    call.is_outgoing,
                    call.is_video,
                    &ready,
                ))));
            }
            CallState::HangingUp => {
                if call.phase != Phase::HangingUp {
                    call.phase = Phase::HangingUp;
                    effects.push(Effect::CancelAllTimers);
                    effects.push(Effect::StartTimer(Timer::HangUp));
                }
            }
            CallState::Discarded(discarded) => {
                let outcome = outcome_from_reason(&discarded.reason, call.is_outgoing);
                self.finish(
                    outcome,
                    Some((
                        discarded.need_rating,
                        discarded.need_debug_information,
                        discarded.need_log,
                    )),
                    now_ms,
                    effects,
                );
            }
            CallState::Error(error) => {
                self.finish(
                    outcome_from_error(error.error.code, &error.error.message),
                    None,
                    now_ms,
                    effects,
                );
            }
        }
    }

    /// An update about a call that is not the active one.
    fn on_other_call(&mut self, td_call: tdlib::types::Call, effects: &mut Vec<Effect>) {
        match td_call.state {
            CallState::Pending(_) if !td_call.is_outgoing => {
                if self.active.is_none() {
                    self.begin(
                        td_call.id,
                        td_call.user_id,
                        false,
                        td_call.is_video,
                        Phase::Ringing,
                    );
                    effects.push(Effect::Started);
                    effects.push(Effect::StartTimer(Timer::Ring));
                } else if self.rejected.insert(td_call.id) {
                    // One call at a time: the newcomer gets busy. This also
                    // settles glare (both sides calling each other): the own
                    // outgoing call stays, the mirrored incoming one is refused.
                    effects.push(Effect::DiscardCall {
                        call_id: td_call.id,
                        is_disconnected: false,
                        duration: 0,
                        is_video: td_call.is_video,
                    });
                    effects.push(Effect::AnsweredBusy {
                        user_id: td_call.user_id,
                    });
                }
            }
            CallState::Discarded(_) | CallState::Error(_) => {
                self.rejected.remove(&td_call.id);
            }
            CallState::Pending(_)
            | CallState::ExchangingKeys
            | CallState::Ready(_)
            | CallState::HangingUp => {}
        }
    }

    fn on_timeout(&mut self, timer: Timer, now_ms: u64, effects: &mut Vec<Effect>) {
        let Some(call) = &self.active else {
            return;
        };
        match timer {
            Timer::Receive => {
                if call.is_outgoing && call.phase == Phase::Waiting {
                    self.hang_up(Some(Outcome::NoAnswer), false, now_ms, effects);
                }
            }
            Timer::Ring => {
                if call.phase == Phase::Ringing {
                    let outcome = if call.is_outgoing {
                        Outcome::NoAnswer
                    } else {
                        Outcome::Missed
                    };
                    self.hang_up(Some(outcome), false, now_ms, effects);
                }
            }
            Timer::Connect => {
                let connecting = call.phase == Phase::ExchangingKeys
                    || (call.phase == Phase::Ready && call.media == MediaState::Connecting);
                if connecting {
                    self.hang_up(Some(Outcome::Disconnected), true, now_ms, effects);
                }
            }
            Timer::HangUp => {
                if call.phase == Phase::HangingUp {
                    let outcome = call.outcome.clone().unwrap_or(Outcome::HungUp);
                    self.finish(outcome, None, now_ms, effects);
                }
            }
        }
    }

    /// Discards the active call. `outcome` overrides what the phase implies.
    fn hang_up(
        &mut self,
        outcome: Option<Outcome>,
        is_disconnected: bool,
        now_ms: u64,
        effects: &mut Vec<Effect>,
    ) {
        let Some(call) = &mut self.active else {
            return;
        };
        if call.phase == Phase::HangingUp {
            return;
        }

        let implied = match (call.phase, call.is_outgoing) {
            (Phase::Requesting | Phase::Waiting | Phase::Ringing, true) => Some(Outcome::Cancelled),
            (Phase::Ringing, false) => Some(Outcome::Declined),
            _ => None,
        };
        call.outcome = outcome.or(implied);

        let duration = call.duration(now_ms);
        effects.push(Effect::CancelAllTimers);
        if call.id == 0 {
            // `createCall` has not answered: discard as soon as it does.
            call.hang_up_after_request = true;
        } else {
            effects.push(Effect::DiscardCall {
                call_id: call.id,
                is_disconnected,
                duration,
                is_video: call.is_video,
            });
        }
        if call.engine_started {
            call.engine_started = false;
            effects.push(Effect::StopEngine);
        }
        call.phase = Phase::HangingUp;
        effects.push(Effect::StartTimer(Timer::HangUp));
    }

    /// Ends the active call. `flags` are `need_rating`,
    /// `need_debug_information` and `need_log` of `callStateDiscarded`.
    fn finish(
        &mut self,
        server_outcome: Outcome,
        flags: Option<(bool, bool, bool)>,
        now_ms: u64,
        effects: &mut Vec<Effect>,
    ) {
        let Some(call) = self.active.take() else {
            return;
        };
        effects.push(Effect::CancelAllTimers);
        if call.engine_started {
            effects.push(Effect::StopEngine);
        }
        let duration = call.duration(now_ms);
        let (need_rating, need_debug_information, need_log) = flags.unwrap_or_default();
        effects.push(Effect::Ended(EndedCall {
            id: call.id,
            user_id: call.user_id,
            is_outgoing: call.is_outgoing,
            is_video: call.is_video,
            // What the client decided locally (a timeout, a cancel) says more
            // than the reason the server echoes back.
            outcome: call.outcome.unwrap_or(server_outcome),
            duration,
            need_rating,
            need_debug_information,
            need_log,
        }));
    }
}

/// Maps `callStateDiscarded.reason` to an outcome.
///
/// TDLib's `callDiscardReasonDeclined` is the server's "busy" reason: the
/// reference clients send it both for a declined call and for a call that
/// arrives during another one, so a caller sees the two the same way.
pub(crate) fn outcome_from_reason(reason: &CallDiscardReason, is_outgoing: bool) -> Outcome {
    match reason {
        CallDiscardReason::Empty | CallDiscardReason::HungUp => Outcome::HungUp,
        CallDiscardReason::Missed => {
            if is_outgoing {
                Outcome::NoAnswer
            } else {
                Outcome::Missed
            }
        }
        CallDiscardReason::Declined => {
            if is_outgoing {
                Outcome::Busy
            } else {
                Outcome::Declined
            }
        }
        CallDiscardReason::Disconnected => Outcome::Disconnected,
        CallDiscardReason::UpgradeToGroupCall(data) => Outcome::UpgradedToGroupCall {
            invite_link: data.invite_link.clone(),
        },
    }
}

/// Maps an error of `createCall` / `acceptCall` / `callStateError`.
///
/// The cases follow `VoIPService.startOutgoingCall` (Android): 403 is a
/// privacy restriction, `PARTICIPANT_VERSION_OUTDATED` an old app on the
/// other side. 4005000 is TDLib's code for an outgoing call that timed out.
pub(crate) fn outcome_from_error(code: i32, message: &str) -> Outcome {
    if code == 4005000 {
        Outcome::NoAnswer
    } else if message == "PARTICIPANT_VERSION_OUTDATED" {
        Outcome::PeerOutdated
    } else if code == 403 || message.contains("USER_PRIVACY_RESTRICTED") {
        Outcome::PrivacyRestricted
    } else if message.starts_with("CALL_PROTOCOL") {
        Outcome::UpdateRequired
    } else {
        Outcome::Failed(message.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types;

    use super::*;

    const PEER: i64 = 42;

    fn pending(id: i32, outgoing: bool, created: bool, received: bool) -> Event {
        update(
            id,
            PEER,
            outgoing,
            CallState::Pending(types::CallStatePending {
                is_created: created,
                is_received: received,
            }),
        )
    }

    fn update(id: i32, user_id: i64, is_outgoing: bool, state: CallState) -> Event {
        Event::Update(types::Call {
            id,
            unique_id: 0,
            user_id,
            is_outgoing,
            is_video: false,
            state,
        })
    }

    fn ready(id: i32, outgoing: bool) -> Event {
        update(
            id,
            PEER,
            outgoing,
            CallState::Ready(types::CallStateReady {
                emojis: vec!["a".into(), "b".into(), "c".into(), "d".into()],
                ..Default::default()
            }),
        )
    }

    fn discarded(id: i32, outgoing: bool, reason: CallDiscardReason, rating: bool) -> Event {
        update(
            id,
            PEER,
            outgoing,
            CallState::Discarded(types::CallStateDiscarded {
                reason,
                need_rating: rating,
                need_debug_information: false,
                need_log: false,
            }),
        )
    }

    fn ended(effects: &[Effect]) -> EndedCall {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Ended(call) => Some(call.clone()),
                _ => None,
            })
            .expect("the call ended")
    }

    fn phase(machine: &CallMachine) -> Phase {
        machine.active().expect("a call is active").phase
    }

    /// An outgoing call that reached the server as call 7.
    fn outgoing() -> CallMachine {
        let mut machine = CallMachine::new(Vec::new());
        machine.handle(
            Event::StartOutgoing {
                user_id: PEER,
                is_video: false,
            },
            0,
        );
        machine.handle(Event::CreateCallResult(Ok(7)), 0);
        machine
    }

    /// An incoming call 9 that rings.
    fn incoming() -> CallMachine {
        let mut machine = CallMachine::new(Vec::new());
        let effects = machine.handle(pending(9, false, true, true), 0);
        assert_eq!(effects, [Effect::Started, Effect::StartTimer(Timer::Ring)]);
        machine
    }

    #[test]
    fn protocol_matches_the_reference_clients() {
        let protocol = call_protocol(&[]);
        assert!(protocol.udp_p2p);
        assert!(protocol.udp_reflector);
        assert_eq!(protocol.min_layer, 65);
        assert_eq!(protocol.max_layer, 92);
        assert_eq!(protocol.library_versions, REFERENCE_LIBRARY_VERSIONS);

        let protocol = call_protocol(&["13.0.0".to_owned()]);
        assert_eq!(protocol.library_versions, ["13.0.0"]);
    }

    #[test]
    fn outgoing_call_is_created_with_the_protocol() {
        let mut machine = CallMachine::new(Vec::new());
        let effects = machine.handle(
            Event::StartOutgoing {
                user_id: PEER,
                is_video: true,
            },
            0,
        );
        assert_eq!(
            effects,
            [
                Effect::Started,
                Effect::CreateCall {
                    user_id: PEER,
                    is_video: true,
                    protocol: call_protocol(&[]),
                }
            ]
        );
        assert_eq!(phase(&machine), Phase::Requesting);
        assert!(machine.active().unwrap().is_video);
    }

    #[test]
    fn outgoing_call_walks_through_every_phase() {
        let mut machine = outgoing();
        assert_eq!(phase(&machine), Phase::Requesting);

        let effects = machine.handle(pending(7, true, true, false), 0);
        assert_eq!(effects, [Effect::StartTimer(Timer::Receive)]);
        assert_eq!(phase(&machine), Phase::Waiting);

        let effects = machine.handle(pending(7, true, true, true), 0);
        assert_eq!(
            effects,
            [
                Effect::CancelTimer(Timer::Receive),
                Effect::StartTimer(Timer::Ring)
            ]
        );
        assert_eq!(phase(&machine), Phase::Ringing);

        let effects = machine.handle(update(7, PEER, true, CallState::ExchangingKeys), 0);
        assert!(effects.contains(&Effect::CancelTimer(Timer::Ring)));
        assert!(effects.contains(&Effect::StartTimer(Timer::Connect)));
        assert_eq!(phase(&machine), Phase::ExchangingKeys);

        let effects = machine.handle(ready(7, true), 1_000);
        assert!(effects.contains(&Effect::CancelTimer(Timer::Connect)));
        let config = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::StartEngine(config) => Some(config.clone()),
                _ => None,
            })
            .expect("the engine is started");
        assert_eq!(config.call_id, 7);
        assert!(config.is_outgoing);
        assert_eq!(phase(&machine), Phase::Ready);
        assert_eq!(machine.active().unwrap().emojis.len(), 4);
    }

    #[test]
    fn update_before_create_result_adopts_the_identifier() {
        let mut machine = CallMachine::new(Vec::new());
        machine.handle(
            Event::StartOutgoing {
                user_id: PEER,
                is_video: false,
            },
            0,
        );
        machine.handle(pending(7, true, true, false), 0);
        assert_eq!(machine.active().unwrap().id, 7);
        assert_eq!(phase(&machine), Phase::Waiting);
        // The late answer changes nothing.
        assert!(machine.handle(Event::CreateCallResult(Ok(7)), 0).is_empty());
    }

    #[test]
    fn null_engine_leaves_the_call_connected_without_media() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 1_000);
        let effects = machine.handle(Event::EngineStarted(Err(EngineError::NotBuilt)), 2_000);
        assert!(effects.is_empty());
        let call = machine.active().unwrap();
        assert_eq!(call.phase, Phase::Ready);
        assert_eq!(call.media, MediaState::Unavailable);
        assert_eq!(call.duration(12_000), 10);

        // Signalling for the engine has nowhere to go.
        let effects = machine.handle(
            Event::SignalingFromPeer {
                call_id: 7,
                data: vec![1],
            },
            0,
        );
        assert!(effects.is_empty());
    }

    #[test]
    fn real_engine_connects_and_relays_signalling() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        let effects = machine.handle(Event::EngineStarted(Ok(())), 0);
        assert_eq!(effects, [Effect::StartTimer(Timer::Connect)]);
        assert_eq!(machine.active().unwrap().media, MediaState::Connecting);
        assert_eq!(machine.active().unwrap().duration(50_000), 0);

        let effects = machine.handle(Event::SignalingFromEngine(vec![1, 2]), 0);
        assert_eq!(
            effects,
            [Effect::SendSignaling {
                call_id: 7,
                data: vec![1, 2]
            }]
        );
        let effects = machine.handle(
            Event::SignalingFromPeer {
                call_id: 7,
                data: vec![3],
            },
            0,
        );
        assert_eq!(effects, [Effect::ForwardToEngine(vec![3])]);
        // Data of another call is not for this engine.
        let effects = machine.handle(
            Event::SignalingFromPeer {
                call_id: 8,
                data: vec![3],
            },
            0,
        );
        assert!(effects.is_empty());

        let effects = machine.handle(Event::EngineState(EngineState::Established), 5_000);
        assert_eq!(effects, [Effect::CancelTimer(Timer::Connect)]);
        assert_eq!(machine.active().unwrap().media, MediaState::Established);

        machine.handle(Event::EngineState(EngineState::Reconnecting), 6_000);
        assert_eq!(machine.active().unwrap().media, MediaState::Reconnecting);
        machine.handle(Event::EngineState(EngineState::Established), 7_000);
        // The duration counts from the first connection.
        assert_eq!(machine.active().unwrap().duration(65_000), 60);

        let effects = machine.handle(Event::HangUp, 65_000);
        assert_eq!(
            effects,
            [
                Effect::CancelAllTimers,
                Effect::DiscardCall {
                    call_id: 7,
                    is_disconnected: false,
                    duration: 60,
                    is_video: false
                },
                Effect::StopEngine,
                Effect::StartTimer(Timer::HangUp),
            ]
        );
        assert_eq!(phase(&machine), Phase::HangingUp);

        let effects = machine.handle(discarded(7, true, CallDiscardReason::HungUp, true), 66_000);
        let call = ended(&effects);
        assert_eq!(call.outcome, Outcome::HungUp);
        assert_eq!(call.duration, 61);
        assert!(call.need_rating);
        // The engine was stopped by the hang up already.
        assert!(!effects.contains(&Effect::StopEngine));
        assert!(machine.active().is_none());
    }

    #[test]
    fn engine_failure_disconnects() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        machine.handle(Event::EngineStarted(Ok(())), 0);
        let effects = machine.handle(Event::EngineState(EngineState::Failed), 3_000);
        assert!(effects.contains(&Effect::DiscardCall {
            call_id: 7,
            is_disconnected: true,
            duration: 0,
            is_video: false
        }));
        assert!(effects.contains(&Effect::StopEngine));
        let effects = machine.handle(
            discarded(7, true, CallDiscardReason::Disconnected, false),
            0,
        );
        assert_eq!(ended(&effects).outcome, Outcome::Disconnected);
    }

    #[test]
    fn engine_start_failure_ends_the_call() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        let effects = machine.handle(
            Event::EngineStarted(Err(EngineError::Failed("no microphone".into()))),
            0,
        );
        assert!(effects.contains(&Effect::DiscardCall {
            call_id: 7,
            is_disconnected: true,
            duration: 0,
            is_video: false
        }));
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::HangUp,
                seq: 1,
            },
            0,
        );
        assert_eq!(
            ended(&effects).outcome,
            Outcome::Failed("no microphone".into())
        );
    }

    #[test]
    fn remote_hang_up_stops_the_engine() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        machine.handle(Event::EngineStarted(Ok(())), 0);
        machine.handle(Event::EngineState(EngineState::Established), 0);
        let effects = machine.handle(discarded(7, true, CallDiscardReason::HungUp, false), 9_000);
        assert!(effects.contains(&Effect::StopEngine));
        assert!(effects.contains(&Effect::CancelAllTimers));
        assert_eq!(ended(&effects).duration, 9);
    }

    #[test]
    fn create_call_errors_map_to_outcomes() {
        for (code, message, outcome) in [
            (403, "USER_PRIVACY_RESTRICTED", Outcome::PrivacyRestricted),
            (400, "PARTICIPANT_VERSION_OUTDATED", Outcome::PeerOutdated),
            (400, "CALL_PROTOCOL_LAYER_INVALID", Outcome::UpdateRequired),
            (4005000, "Call timeout", Outcome::NoAnswer),
            (500, "Oops", Outcome::Failed("Oops".into())),
        ] {
            let mut machine = CallMachine::new(Vec::new());
            machine.handle(
                Event::StartOutgoing {
                    user_id: PEER,
                    is_video: false,
                },
                0,
            );
            let effects =
                machine.handle(Event::CreateCallResult(Err((code, message.to_owned()))), 0);
            assert_eq!(ended(&effects).outcome, outcome, "{message}");
            assert!(machine.active().is_none());
        }
    }

    #[test]
    fn call_state_error_ends_the_call() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, false), 0);
        let effects = machine.handle(
            update(
                7,
                PEER,
                true,
                CallState::Error(types::CallStateError {
                    error: types::Error {
                        code: 4005000,
                        message: "Call timeout".into(),
                    },
                }),
            ),
            0,
        );
        assert_eq!(ended(&effects).outcome, Outcome::NoAnswer);
    }

    #[test]
    fn cancel_before_create_answers_discards_afterwards() {
        let mut machine = CallMachine::new(Vec::new());
        machine.handle(
            Event::StartOutgoing {
                user_id: PEER,
                is_video: false,
            },
            0,
        );
        let effects = machine.handle(Event::HangUp, 0);
        assert_eq!(
            effects,
            [Effect::CancelAllTimers, Effect::StartTimer(Timer::HangUp)]
        );
        assert_eq!(phase(&machine), Phase::HangingUp);

        let effects = machine.handle(Event::CreateCallResult(Ok(7)), 0);
        assert_eq!(
            effects,
            [Effect::DiscardCall {
                call_id: 7,
                is_disconnected: false,
                duration: 0,
                is_video: false
            }]
        );
        // Late progress of the cancelled call is ignored.
        assert!(machine.handle(pending(7, true, true, true), 0).is_empty());
        assert_eq!(phase(&machine), Phase::HangingUp);

        let effects = machine.handle(discarded(7, true, CallDiscardReason::Missed, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::Cancelled);
    }

    #[test]
    fn cancel_while_ringing() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, true), 0);
        let effects = machine.handle(Event::HangUp, 0);
        assert!(effects.contains(&Effect::DiscardCall {
            call_id: 7,
            is_disconnected: false,
            duration: 0,
            is_video: false
        }));
        // A second hang up does nothing.
        assert!(machine.handle(Event::HangUp, 0).is_empty());
        let effects = machine.handle(discarded(7, true, CallDiscardReason::Missed, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::Cancelled);
    }

    #[test]
    fn receive_timeout_gives_up() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, false), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Receive,
                seq: 1,
            },
            20_000,
        );
        assert!(effects.contains(&Effect::DiscardCall {
            call_id: 7,
            is_disconnected: false,
            duration: 0,
            is_video: false
        }));
        let effects = machine.handle(discarded(7, true, CallDiscardReason::Missed, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::NoAnswer);
    }

    #[test]
    fn receive_timeout_after_delivery_is_ignored() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, true), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Receive,
                seq: 1,
            },
            20_000,
        );
        assert!(effects.is_empty());
        assert_eq!(phase(&machine), Phase::Ringing);
    }

    #[test]
    fn outgoing_ring_timeout_is_no_answer() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, true), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Ring,
                seq: 1,
            },
            90_000,
        );
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::DiscardCall { .. }))
        );
        // The server never confirms: the hang up timer ends the call.
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::HangUp,
                seq: 1,
            },
            95_000,
        );
        assert_eq!(ended(&effects).outcome, Outcome::NoAnswer);
        assert!(machine.active().is_none());
    }

    #[test]
    fn stale_timers_are_ignored() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, true), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Ring,
                seq: 0,
            },
            90_000,
        );
        assert!(effects.is_empty());
        assert_eq!(phase(&machine), Phase::Ringing);

        let mut idle = CallMachine::new(Vec::new());
        assert!(
            idle.handle(
                Event::Timeout {
                    timer: Timer::Ring,
                    seq: 1
                },
                0
            )
            .is_empty()
        );
    }

    #[test]
    fn connect_timeout_disconnects() {
        let mut machine = outgoing();
        machine.handle(update(7, PEER, true, CallState::ExchangingKeys), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Connect,
                seq: 1,
            },
            30_000,
        );
        assert!(effects.contains(&Effect::DiscardCall {
            call_id: 7,
            is_disconnected: true,
            duration: 0,
            is_video: false
        }));
        let effects = machine.handle(
            discarded(7, true, CallDiscardReason::Disconnected, false),
            0,
        );
        assert_eq!(ended(&effects).outcome, Outcome::Disconnected);
    }

    #[test]
    fn connect_timeout_does_not_end_a_call_without_engine() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        machine.handle(Event::EngineStarted(Err(EngineError::NotBuilt)), 0);
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Connect,
                seq: 1,
            },
            30_000,
        );
        assert!(effects.is_empty());
        assert_eq!(phase(&machine), Phase::Ready);
    }

    #[test]
    fn remote_decline_is_busy() {
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, true), 0);
        let effects = machine.handle(discarded(7, true, CallDiscardReason::Declined, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::Busy);
    }

    #[test]
    fn incoming_call_is_accepted() {
        let mut machine = incoming();
        assert_eq!(phase(&machine), Phase::Ringing);
        assert!(!machine.active().unwrap().is_outgoing);

        let effects = machine.handle(Event::Accept, 1_000);
        assert_eq!(
            effects,
            [
                Effect::CancelTimer(Timer::Ring),
                Effect::AcceptCall {
                    call_id: 9,
                    protocol: call_protocol(&[]),
                },
                Effect::StartTimer(Timer::Connect),
            ]
        );
        assert_eq!(phase(&machine), Phase::ExchangingKeys);
        // Accepting twice sends nothing.
        assert!(machine.handle(Event::Accept, 1_000).is_empty());
        // TDLib's own report of the phase changes nothing.
        assert!(
            machine
                .handle(update(9, PEER, false, CallState::ExchangingKeys), 0)
                .is_empty()
        );

        let effects = machine.handle(ready(9, false), 2_000);
        let config = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::StartEngine(config) => Some(config.clone()),
                _ => None,
            })
            .unwrap();
        assert!(!config.is_outgoing);
        assert_eq!(phase(&machine), Phase::Ready);
    }

    #[test]
    fn accept_failure_ends_the_call() {
        let mut machine = incoming();
        machine.handle(Event::Accept, 0);
        let effects = machine.handle(Event::AcceptFailed(400, "CALL_ALREADY_DECLINED".into()), 0);
        assert_eq!(
            ended(&effects).outcome,
            Outcome::Failed("CALL_ALREADY_DECLINED".into())
        );
    }

    #[test]
    fn incoming_call_is_declined() {
        let mut machine = incoming();
        let effects = machine.handle(Event::HangUp, 0);
        assert_eq!(
            effects,
            [
                Effect::CancelAllTimers,
                Effect::DiscardCall {
                    call_id: 9,
                    is_disconnected: false,
                    duration: 0,
                    is_video: false
                },
                Effect::StartTimer(Timer::HangUp),
            ]
        );
        let effects = machine.handle(discarded(9, false, CallDiscardReason::Declined, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::Declined);
    }

    #[test]
    fn incoming_ring_timeout_is_missed() {
        let mut machine = incoming();
        let effects = machine.handle(
            Event::Timeout {
                timer: Timer::Ring,
                seq: 1,
            },
            90_000,
        );
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::DiscardCall { .. }))
        );
        let effects = machine.handle(discarded(9, false, CallDiscardReason::Declined, false), 0);
        assert_eq!(ended(&effects).outcome, Outcome::Missed);
    }

    #[test]
    fn caller_giving_up_is_missed() {
        let mut machine = incoming();
        let effects = machine.handle(discarded(9, false, CallDiscardReason::Missed, false), 0);
        let call = ended(&effects);
        assert_eq!(call.outcome, Outcome::Missed);
        assert_eq!(call.duration, 0);
        assert!(effects.contains(&Effect::CancelAllTimers));
    }

    #[test]
    fn second_incoming_call_is_answered_busy() {
        let mut machine = incoming();
        let effects = machine.handle(
            update(
                10,
                77,
                false,
                CallState::Pending(types::CallStatePending {
                    is_created: true,
                    is_received: true,
                }),
            ),
            0,
        );
        assert_eq!(
            effects,
            [
                Effect::DiscardCall {
                    call_id: 10,
                    is_disconnected: false,
                    duration: 0,
                    is_video: false
                },
                Effect::AnsweredBusy { user_id: 77 },
            ]
        );
        // It is refused once, and its end does not touch the active call.
        assert!(
            machine
                .handle(
                    update(
                        10,
                        77,
                        false,
                        CallState::Pending(types::CallStatePending::default())
                    ),
                    0
                )
                .is_empty()
        );
        let effects = machine.handle(
            update(
                10,
                77,
                false,
                CallState::Discarded(types::CallStateDiscarded {
                    reason: CallDiscardReason::Declined,
                    need_rating: false,
                    need_debug_information: false,
                    need_log: false,
                }),
            ),
            0,
        );
        assert!(effects.is_empty());
        assert_eq!(machine.active().unwrap().id, 9);
    }

    #[test]
    fn glare_keeps_the_outgoing_call() {
        // Both sides call each other at the same time.
        let mut machine = outgoing();
        machine.handle(pending(7, true, true, false), 0);
        let effects = machine.handle(pending(8, false, true, true), 0);
        assert_eq!(
            effects,
            [
                Effect::DiscardCall {
                    call_id: 8,
                    is_disconnected: false,
                    duration: 0,
                    is_video: false
                },
                Effect::AnsweredBusy { user_id: PEER },
            ]
        );
        let call = machine.active().unwrap();
        assert_eq!(call.id, 7);
        assert!(call.is_outgoing);
        assert_eq!(call.phase, Phase::Waiting);
    }

    #[test]
    fn incoming_call_during_request_is_not_adopted() {
        let mut machine = CallMachine::new(Vec::new());
        machine.handle(
            Event::StartOutgoing {
                user_id: PEER,
                is_video: false,
            },
            0,
        );
        // The identifier is unknown yet, but an incoming call is never ours.
        let effects = machine.handle(pending(8, false, true, true), 0);
        assert!(
            effects
                .iter()
                .any(|e| matches!(e, Effect::AnsweredBusy { .. }))
        );
        assert_eq!(machine.active().unwrap().id, 0);
    }

    #[test]
    fn second_outgoing_call_is_refused() {
        let mut machine = incoming();
        let effects = machine.handle(
            Event::StartOutgoing {
                user_id: 5,
                is_video: false,
            },
            0,
        );
        assert_eq!(effects, [Effect::AlreadyInCall]);
        assert_eq!(machine.active().unwrap().id, 9);
    }

    #[test]
    fn unknown_calls_are_ignored_when_idle() {
        let mut machine = CallMachine::new(Vec::new());
        assert!(machine.handle(ready(3, false), 0).is_empty());
        assert!(
            machine
                .handle(discarded(3, false, CallDiscardReason::Missed, true), 0)
                .is_empty()
        );
        assert!(machine.handle(pending(3, true, true, false), 0).is_empty());
        assert!(machine.handle(Event::HangUp, 0).is_empty());
        assert!(machine.handle(Event::Accept, 0).is_empty());
        assert!(machine.active().is_none());
    }

    #[test]
    fn server_side_hanging_up_arms_the_fallback() {
        let mut machine = outgoing();
        machine.handle(ready(7, true), 0);
        let effects = machine.handle(update(7, PEER, true, CallState::HangingUp), 0);
        assert_eq!(
            effects,
            [Effect::CancelAllTimers, Effect::StartTimer(Timer::HangUp)]
        );
        assert_eq!(phase(&machine), Phase::HangingUp);
    }

    #[test]
    fn a_new_call_gets_a_new_seq() {
        let mut machine = incoming();
        machine.handle(discarded(9, false, CallDiscardReason::Missed, false), 0);
        machine.handle(pending(11, false, true, true), 0);
        assert_eq!(machine.active().unwrap().seq, 2);
    }

    #[test]
    fn discard_reasons_map_to_outcomes() {
        use CallDiscardReason::*;
        assert_eq!(outcome_from_reason(&Empty, true), Outcome::HungUp);
        assert_eq!(outcome_from_reason(&HungUp, false), Outcome::HungUp);
        assert_eq!(outcome_from_reason(&Missed, true), Outcome::NoAnswer);
        assert_eq!(outcome_from_reason(&Missed, false), Outcome::Missed);
        assert_eq!(outcome_from_reason(&Declined, true), Outcome::Busy);
        assert_eq!(outcome_from_reason(&Declined, false), Outcome::Declined);
        assert_eq!(
            outcome_from_reason(&Disconnected, true),
            Outcome::Disconnected
        );
        assert_eq!(
            outcome_from_reason(
                &UpgradeToGroupCall(types::CallDiscardReasonUpgradeToGroupCall {
                    invite_link: "https://t.me/call/x".into()
                }),
                true
            ),
            Outcome::UpgradedToGroupCall {
                invite_link: "https://t.me/call/x".into()
            }
        );
    }
}
