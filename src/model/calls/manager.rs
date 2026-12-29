//! The per-session owner of calls: it feeds TDLib updates and user actions
//! into the [`CallMachine`], executes its effects, drives the media engines
//! and keeps the group call objects current.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

use gettextrs::gettext;
use glib::Properties;
use glib::clone;
use glib::subclass::Signal;
use glib::subclass::prelude::*;
use gtk::gio::prelude::*;
use gtk::glib;
use tdlib::enums::InputGroupCall;
use tdlib::enums::MessageSender;

use super::Call;
use super::GroupCall;
use super::JoinState;
use super::engine::AudioOutput;
use super::engine::EngineCallbacks;
use super::engine::EngineError;
use super::engine::EngineEvent;
use super::engine::FinalState;
use super::engine::GroupCallConfig;
use super::engine::GroupEngineCallbacks;
use super::engine::GroupEngineEvent;
use super::engine::GroupMediaEngine;
use super::engine::MediaEngine;
use super::engine::NullGroupMediaEngine;
use super::engine::NullMediaEngine;
use super::engine::encode_bytes;
use super::state::CallMachine;
use super::state::Effect;
use super::state::EndedCall;
use super::state::Event;
use super::state::Timer;
use super::text;
use crate::i18n::gettext_f;
use crate::model;
use crate::strings;
use crate::utils;

/// Creates the engine of a 1:1 call.
pub(crate) type EngineFactory = Box<dyn Fn() -> Box<dyn MediaEngine>>;
/// Creates the engine of a group call.
pub(crate) type GroupEngineFactory = Box<dyn Fn() -> Box<dyn GroupMediaEngine>>;

/// How many participants one `loadGroupCallParticipants` asks for (the
/// schema allows up to 100).
const PARTICIPANTS_PAGE: i32 = 100;

/// Why a group call could not be joined.
#[derive(Clone, Debug)]
pub(crate) enum JoinError {
    /// This build has no media engine. The call can still be looked at.
    NotBuilt,
    Engine(String),
    Td(tdlib::types::Error),
}

impl From<tdlib::types::Error> for JoinError {
    fn from(error: tdlib::types::Error) -> Self {
        Self::Td(error)
    }
}

impl From<EngineError> for JoinError {
    fn from(error: EngineError) -> Self {
        match error {
            EngineError::NotBuilt => Self::NotBuilt,
            EngineError::Failed(message) => Self::Engine(message),
        }
    }
}

impl JoinError {
    /// The text for a toast.
    pub(crate) fn text(&self) -> String {
        match self {
            Self::NotBuilt => text::not_in_this_build(),
            Self::Engine(message) => message.clone(),
            Self::Td(error) => error.message.clone(),
        }
    }
}

mod imp {
    use super::*;

    #[derive(Default, Properties)]
    #[properties(wrapper_type = super::CallManager)]
    pub(crate) struct CallManager {
        #[property(get, set, construct_only)]
        pub(super) session: glib::WeakRef<model::ClientStateSession>,
        /// The one 1:1 call in progress.
        #[property(get, nullable)]
        pub(super) active_call: RefCell<Option<Call>>,
        pub(super) machine: RefCell<CallMachine>,
        pub(super) engine_factory: RefCell<Option<EngineFactory>>,
        pub(super) group_engine_factory: RefCell<Option<GroupEngineFactory>>,
        /// The engine of the active call, once it started.
        pub(super) engine: RefCell<Option<Box<dyn MediaEngine>>>,
        /// What the last engine left behind, for the debug information.
        pub(super) final_state: RefCell<Option<FinalState>>,
        pub(super) timers: RefCell<HashMap<Timer, glib::SourceId>>,
        pub(super) group_calls: RefCell<HashMap<i32, GroupCall>>,
        pub(super) group_engines: RefCell<HashMap<i32, Box<dyn GroupMediaEngine>>>,
        pub(super) video_chats: RefCell<HashMap<i64, tdlib::types::VideoChat>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for CallManager {
        const NAME: &'static str = "CallManager";
        type Type = super::CallManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for CallManager {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    // A call became the active one (incoming or outgoing).
                    Signal::builder("call-added")
                        .param_types([Call::static_type()])
                        .build(),
                    // The call is over: the call, the text, whether the text
                    // is a problem to tell the user about.
                    Signal::builder("call-ended")
                        .param_types([
                            Call::static_type(),
                            String::static_type(),
                            bool::static_type(),
                        ])
                        .build(),
                    // The server wants the call rated.
                    Signal::builder("rating-requested")
                        .param_types([Call::static_type()])
                        .build(),
                    // Something to tell the user in passing.
                    Signal::builder("notice")
                        .param_types([String::static_type()])
                        .build(),
                    // The video chat of the chat with this identifier changed.
                    Signal::builder("video-chat-changed")
                        .param_types([i64::static_type()])
                        .build(),
                    // Somebody invited the current user to a conference call:
                    // the chat and the message of the invitation
                    // (`messageGroupCall`), whether it is a video call.
                    Signal::builder("conference-invitation")
                        .param_types([
                            i64::static_type(),
                            i64::static_type(),
                            bool::static_type(),
                        ])
                        .build(),
                ]
            })
        }

        fn dispose(&self) {
            for (_, source) in self.timers.borrow_mut().drain() {
                source.remove();
            }
            if let Some(mut engine) = self.engine.borrow_mut().take() {
                engine.stop();
            }
            for (_, mut engine) in self.group_engines.borrow_mut().drain() {
                engine.stop();
            }
        }
    }
}

glib::wrapper! {
    pub(crate) struct CallManager(ObjectSubclass<imp::CallManager>);
}

fn now_ms() -> u64 {
    (glib::monotonic_time() / 1000) as u64
}

impl CallManager {
    pub(crate) fn new(session: &model::ClientStateSession) -> Self {
        glib::Object::builder().property("session", session).build()
    }

    fn client_id(&self) -> Option<i32> {
        Some(self.session()?.client_().id())
    }

    /// Installs the media engines. Without this call the null engines are
    /// used and calls stay without audio and video.
    #[allow(dead_code)] // the seam: nothing in this build provides an engine
    pub(crate) fn set_engine_factories(&self, call: EngineFactory, group: GroupEngineFactory) {
        let imp = self.imp();
        let versions = call().supported_versions();
        if imp.machine.borrow().active().is_none() {
            imp.machine.replace(CallMachine::new(versions));
        }
        imp.engine_factory.replace(Some(call));
        imp.group_engine_factory.replace(Some(group));
    }

    /// Whether calls can carry audio and video in this build.
    pub(crate) fn has_media_engine(&self) -> bool {
        self.imp().engine_factory.borrow().is_some()
    }

    fn new_engine(&self) -> Box<dyn MediaEngine> {
        match self.imp().engine_factory.borrow().as_ref() {
            Some(factory) => factory(),
            None => Box::new(NullMediaEngine),
        }
    }

    fn new_group_engine(&self) -> Box<dyn GroupMediaEngine> {
        match self.imp().group_engine_factory.borrow().as_ref() {
            Some(factory) => factory(),
            None => Box::new(NullGroupMediaEngine),
        }
    }

    // ---- 1:1 calls: user actions ----

    /// Calls a user. Returns the call, or `None` when another call is active
    /// (the "notice" signal says so).
    pub(crate) fn start_call(&self, user_id: i64, is_video: bool) -> Option<Call> {
        let before = self.active_call();
        self.dispatch(Event::StartOutgoing { user_id, is_video });
        self.active_call()
            .filter(|call| before.as_ref() != Some(call))
    }

    /// Accepts the ringing incoming call.
    pub(crate) fn accept(&self) {
        self.dispatch(Event::Accept);
    }

    /// Declines, cancels or hangs up the active call.
    pub(crate) fn hang_up(&self) {
        self.dispatch(Event::HangUp);
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        if let Some(call) = self.active_call() {
            if let Some(engine) = self.imp().engine.borrow_mut().as_mut() {
                engine.set_muted(muted);
            }
            call.set_muted(muted);
        }
    }

    pub(crate) fn set_video_enabled(&self, enabled: bool) {
        if let Some(call) = self.active_call() {
            if let Some(engine) = self.imp().engine.borrow_mut().as_mut() {
                engine.set_video_enabled(enabled);
            }
            call.set_video_enabled(enabled);
        }
    }

    /// Chooses the output device; an empty identifier is the default one.
    pub(crate) fn set_audio_output(&self, device: &str) {
        if let Some(call) = self.active_call() {
            if let Some(engine) = self.imp().engine.borrow_mut().as_mut() {
                engine.set_audio_output(if device.is_empty() {
                    AudioOutput::Default
                } else {
                    AudioOutput::Device(device.to_owned())
                });
            }
            call.set_audio_output(device.to_owned());
        }
    }

    /// The output devices of the running engine: `(identifier, name)`.
    pub(crate) fn audio_outputs(&self) -> Vec<(String, String)> {
        self.imp()
            .engine
            .borrow()
            .as_ref()
            .map(|engine| engine.audio_outputs())
            .unwrap_or_default()
    }

    /// `sendCallRating` for a call that just ended.
    pub(crate) async fn send_rating(
        &self,
        call_id: i32,
        rating: i32,
        comment: String,
        problems: Vec<tdlib::enums::CallProblem>,
    ) -> Result<(), tdlib::types::Error> {
        let Some(client_id) = self.client_id() else {
            return Ok(());
        };
        tdlib::functions::send_call_rating(
            discarded_call(call_id),
            rating.clamp(1, 5),
            comment,
            problems,
            client_id,
        )
        .await
    }

    // ---- updates ----

    /// Remembers the video chat a chat was announced with (`updateNewChat`).
    pub(crate) fn set_chat_video_chat(&self, chat_id: i64, video_chat: &tdlib::types::VideoChat) {
        let changed = {
            let mut video_chats = self.imp().video_chats.borrow_mut();
            let known = video_chats.get(&chat_id);
            // Most chats never had a video chat: do not keep an entry for them.
            if known == Some(video_chat) || (known.is_none() && video_chat.group_call_id == 0) {
                false
            } else {
                video_chats.insert(chat_id, video_chat.clone());
                true
            }
        };
        if changed {
            self.emit_by_name::<()>("video-chat-changed", &[&chat_id]);
        }
    }

    /// The video chat of a chat, as far as updates told.
    pub(crate) fn video_chat(&self, chat_id: i64) -> Option<tdlib::types::VideoChat> {
        self.imp().video_chats.borrow().get(&chat_id).cloned()
    }

    pub(crate) fn handle_update(&self, update: tdlib::enums::Update) {
        use tdlib::enums::Update;

        match update {
            Update::Call(data) => self.dispatch(Event::Update(data.call)),
            Update::NewCallSignalingData(data) => self.dispatch(Event::SignalingFromPeer {
                call_id: data.call_id,
                data: super::engine::decode_bytes(&data.data),
            }),
            Update::ChatVideoChat(data) => self.set_chat_video_chat(data.chat_id, &data.video_chat),
            Update::GroupCall(data) => {
                let id = data.group_call.id;
                let is_active = data.group_call.is_active;
                let is_joined = data.group_call.is_joined;
                let group_call = self.group_call(id);
                group_call.update(data.group_call);
                if !is_active || (!is_joined && group_call.join_state() == JoinState::Joined) {
                    // Ended, or the server dropped the current user.
                    self.stop_group_engine(id);
                    group_call.set_join_state(JoinState::NotJoined);
                    if !is_active {
                        group_call.participants().clear();
                    }
                }
            }
            Update::GroupCallParticipant(data) => {
                self.group_call(data.group_call_id)
                    .participants()
                    .apply(data.participant);
            }
            Update::GroupCallParticipants(data) => {
                self.group_call(data.group_call_id)
                    .participants()
                    .set_known_user_ids(&data.participant_user_ids);
            }
            Update::GroupCallVerificationState(data) => {
                self.group_call(data.group_call_id)
                    .set_verification_emojis(&data.emojis);
            }
            // Messages, paid reactions and donors belong to live stories,
            // which have no interface here yet.
            Update::NewGroupCallMessage(_)
            | Update::NewGroupCallPaidReaction(_)
            | Update::GroupCallMessageSendFailed(_)
            | Update::GroupCallMessagesDeleted(_)
            | Update::GroupCallMessageLevels(_)
            | Update::LiveStoryTopDonors(_) => {}
            other => log::warn!("CallManager got an update it does not handle: {other:?}"),
        }
    }

    // ---- the machine ----

    fn dispatch(&self, event: Event) {
        let effects = self.imp().machine.borrow_mut().handle(event, now_ms());
        for effect in effects {
            self.run(effect);
        }
        self.sync_call();
    }

    /// Copies the machine's state into the call object.
    fn sync_call(&self) {
        let Some(call) = self.active_call() else {
            return;
        };
        let active = self.imp().machine.borrow().active().cloned();
        if let Some(active) = active {
            call.sync(&active, now_ms());
        }
    }

    fn run(&self, effect: Effect) {
        let imp = self.imp();
        match effect {
            Effect::Started => self.on_started(),
            Effect::Ended(ended) => self.on_ended(ended),
            Effect::CreateCall {
                user_id,
                is_video,
                protocol,
            } => {
                let Some(client_id) = self.client_id() else {
                    return;
                };
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        let result =
                            tdlib::functions::create_call(user_id, protocol, is_video, client_id)
                                .await
                                .map(|tdlib::enums::CallId::CallId(id)| id.id)
                                .map_err(|e| (e.code, e.message));
                        obj.dispatch(Event::CreateCallResult(result));
                    }
                ));
            }
            Effect::AcceptCall { call_id, protocol } => {
                let Some(client_id) = self.client_id() else {
                    return;
                };
                utils::spawn(clone!(
                    #[weak(rename_to = obj)]
                    self,
                    async move {
                        if let Err(e) =
                            tdlib::functions::accept_call(call_id, protocol, client_id).await
                        {
                            obj.dispatch(Event::AcceptFailed(e.code, e.message));
                        }
                    }
                ));
            }
            Effect::DiscardCall {
                call_id,
                is_disconnected,
                duration,
                is_video,
            } => {
                let Some(client_id) = self.client_id() else {
                    return;
                };
                // The relay has to be read before the engine stops.
                let connection_id = imp
                    .engine
                    .borrow()
                    .as_ref()
                    .map(|engine| engine.connection_id())
                    .unwrap_or(0);
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::discard_call(
                        call_id,
                        is_disconnected,
                        String::new(),
                        duration,
                        is_video,
                        connection_id,
                        client_id,
                    )
                    .await
                    {
                        log::warn!("Failed to discard call {call_id}: {e:?}");
                    }
                });
            }
            Effect::SendSignaling { call_id, data } => {
                let Some(client_id) = self.client_id() else {
                    return;
                };
                utils::spawn(async move {
                    if let Err(e) = tdlib::functions::send_call_signaling_data(
                        call_id,
                        encode_bytes(&data),
                        client_id,
                    )
                    .await
                    {
                        log::warn!("Failed to send call signaling data: {e:?}");
                    }
                });
            }
            Effect::StartTimer(timer) => self.start_timer(timer),
            Effect::CancelTimer(timer) => self.cancel_timer(timer),
            Effect::CancelAllTimers => {
                for timer in Timer::ALL {
                    self.cancel_timer(timer);
                }
            }
            Effect::StartEngine(config) => {
                let mut engine = self.new_engine();
                let (callbacks, receiver) = EngineCallbacks::new();
                let result = engine.start(*config, callbacks);
                if result.is_ok() {
                    if let Some(call) = self.active_call() {
                        engine.set_muted(call.muted());
                        engine.set_video_enabled(call.video_enabled());
                    }
                    imp.engine.replace(Some(engine));
                    // The loop ends when the engine, and with it the sending
                    // half of the channel, is dropped.
                    utils::spawn(clone!(
                        #[weak(rename_to = obj)]
                        self,
                        async move {
                            while let Ok(event) = receiver.recv().await {
                                obj.on_engine_event(event);
                            }
                        }
                    ));
                } else {
                    imp.final_state.replace(Some(engine.stop()));
                }
                self.dispatch(Event::EngineStarted(result));
            }
            Effect::ForwardToEngine(data) => {
                if let Some(engine) = imp.engine.borrow_mut().as_mut() {
                    engine.receive_signaling_data(&data);
                }
            }
            Effect::StopEngine => {
                let engine = imp.engine.borrow_mut().take();
                if let Some(mut engine) = engine {
                    imp.final_state.replace(Some(engine.stop()));
                }
            }
            Effect::AlreadyInCall => {
                self.emit_by_name::<()>("notice", &[&gettext("You are already in a call")]);
            }
            Effect::AnsweredBusy { user_id } => {
                if let Some(session) = self.session() {
                    let name = strings::user_display_name(&session.user_or_fetch(user_id), true);
                    self.emit_by_name::<()>(
                        "notice",
                        &[&gettext_f(
                            "{name} tried to call you during this call",
                            &[("name", &name)],
                        )],
                    );
                }
            }
        }
    }

    fn on_engine_event(&self, event: EngineEvent) {
        match event {
            EngineEvent::SignalingData(data) => self.dispatch(Event::SignalingFromEngine(data)),
            EngineEvent::State(state) => self.dispatch(Event::EngineState(state)),
            // Levels would animate the avatar; the window has no such
            // animation yet, so they stop here.
            EngineEvent::AudioLevel { .. } => {}
        }
    }

    fn start_timer(&self, timer: Timer) {
        self.cancel_timer(timer);
        let Some(seq) = self.imp().machine.borrow().active().map(|call| call.seq) else {
            return;
        };
        let source = glib::timeout_add_local_once(
            timer.duration(),
            clone!(
                #[weak(rename_to = obj)]
                self,
                move || {
                    // The source is gone once it fired: only forget it.
                    obj.imp().timers.borrow_mut().remove(&timer);
                    obj.dispatch(Event::Timeout { timer, seq });
                }
            ),
        );
        self.imp().timers.borrow_mut().insert(timer, source);
    }

    fn cancel_timer(&self, timer: Timer) {
        let source = self.imp().timers.borrow_mut().remove(&timer);
        if let Some(source) = source {
            source.remove();
        }
    }

    fn on_started(&self) {
        let Some(session) = self.session() else {
            return;
        };
        let Some(active) = self.imp().machine.borrow().active().cloned() else {
            return;
        };
        self.imp().final_state.take();
        let call = Call::new(&session.user_or_fetch(active.user_id), &active);
        self.imp().active_call.replace(Some(call.clone()));
        self.notify_active_call();
        self.emit_by_name::<()>("call-added", &[&call]);
    }

    fn on_ended(&self, ended: EndedCall) {
        let Some(call) = self.imp().active_call.take() else {
            return;
        };
        let name = strings::user_display_name(&call.user(), false);
        let text = text::outcome_text(&ended.outcome, &name);
        let is_error = text::outcome_is_error(&ended.outcome);
        call.set_ended(text.clone(), ended.duration);
        self.notify_active_call();
        self.emit_by_name::<()>("call-ended", &[&call, &text, &is_error]);

        let final_state = self.imp().final_state.take();
        if let Some(client_id) = self.client_id()
            && (ended.need_debug_information || ended.need_log)
        {
            let call_id = ended.id;
            utils::spawn(async move {
                let final_state = final_state.unwrap_or_default();
                if ended.need_debug_information {
                    let debug_information = if final_state.debug_log.is_empty() {
                        EngineError::NotBuilt.to_string()
                    } else {
                        final_state.debug_log
                    };
                    if let Err(e) = tdlib::functions::send_call_debug_information(
                        discarded_call(call_id),
                        debug_information,
                        client_id,
                    )
                    .await
                    {
                        log::warn!("Failed to send call debug information: {e:?}");
                    }
                }
                if ended.need_log {
                    // Only an engine writes a log; without one there is
                    // nothing to upload.
                    match final_state.log_path {
                        Some(path) => {
                            let log_file =
                                tdlib::enums::InputFile::Local(tdlib::types::InputFileLocal {
                                    path: path.to_string_lossy().into_owned(),
                                });
                            if let Err(e) = tdlib::functions::send_call_log(
                                discarded_call(call_id),
                                log_file,
                                client_id,
                            )
                            .await
                            {
                                log::warn!("Failed to send the call log: {e:?}");
                            }
                        }
                        None => log::info!("Call {call_id}: a log was requested, none exists"),
                    }
                }
            });
        }

        if ended.need_rating {
            self.emit_by_name::<()>("rating-requested", &[&call]);
        }
    }

    // ---- video chats and group calls ----

    /// The object of a group call, created on first use.
    pub(crate) fn group_call(&self, id: i32) -> GroupCall {
        self.imp()
            .group_calls
            .borrow_mut()
            .entry(id)
            .or_insert_with(|| GroupCall::new(id))
            .clone()
    }

    /// `getGroupCall`: loads the call. TDLib sends its updates from then on.
    pub(crate) async fn fetch_group_call(&self, id: i32) -> Result<GroupCall, tdlib::types::Error> {
        let group_call = self.group_call(id);
        let Some(client_id) = self.client_id() else {
            return Ok(group_call);
        };
        let tdlib::enums::GroupCall::GroupCall(td) =
            tdlib::functions::get_group_call(id, client_id).await?;
        group_call.update(td);
        Ok(group_call)
    }

    /// Joins a video chat (`joinVideoChat`).
    ///
    /// Without a media engine this fails with [`JoinError::NotBuilt`] and the
    /// call is left in [`JoinState::Viewing`]: its title, participant count
    /// and recent speakers are loaded, but the participant list is not, since
    /// TDLib only delivers it to joined users.
    pub(crate) async fn join_video_chat(
        &self,
        group_call: &GroupCall,
        participant_id: Option<MessageSender>,
        invite_hash: String,
    ) -> Result<(), JoinError> {
        let Some(client_id) = self.client_id() else {
            return Ok(());
        };
        let id = group_call.id();
        self.fetch_group_call(id).await?;
        let td = group_call.td();

        let mut engine = self.new_group_engine();
        let (callbacks, receiver) = GroupEngineCallbacks::new();
        let started = engine
            .start(
                GroupCallConfig {
                    group_call_id: id,
                    is_conference: false,
                    is_rtmp_stream: td.as_ref().is_some_and(|td| td.is_rtmp_stream),
                },
                callbacks,
            )
            .and_then(|()| engine.join_payload());
        let payload = match started {
            Ok(payload) => payload,
            Err(error) => {
                if error == EngineError::NotBuilt {
                    group_call.set_join_state(JoinState::Viewing);
                }
                return Err(error.into());
            }
        };

        group_call.set_join_state(JoinState::Joining);
        let result = tdlib::functions::join_video_chat(
            id,
            participant_id,
            tdlib::types::GroupCallJoinParameters {
                audio_source_id: payload.audio_source_id,
                payload: payload.payload,
                // Like the reference clients: join silent, unmute on demand.
                is_muted: true,
                is_my_video_enabled: false,
            },
            invite_hash,
            client_id,
        )
        .await;
        let tdlib::enums::Text::Text(response) = match result {
            Ok(response) => response,
            Err(e) => {
                engine.stop();
                group_call.set_join_state(JoinState::NotJoined);
                return Err(e.into());
            }
        };

        engine.set_join_response(&response.text);
        engine.set_muted(true);
        self.adopt_group_engine(id, engine, receiver);
        group_call.set_join_state(JoinState::Joined);
        self.load_participants(id).await;
        Ok(())
    }

    /// Joins a group call that is not bound to a chat (`joinGroupCall`).
    pub(crate) async fn join_group_call(
        &self,
        input: InputGroupCall,
    ) -> Result<GroupCall, JoinError> {
        let Some(client_id) = self.client_id() else {
            return Err(JoinError::NotBuilt);
        };
        let mut engine = self.new_group_engine();
        let (callbacks, receiver) = GroupEngineCallbacks::new();
        // The identifier is only known after joining: the engine starts
        // with 0 and the manager files it under the real one.
        engine.start(
            GroupCallConfig {
                group_call_id: 0,
                is_conference: true,
                is_rtmp_stream: false,
            },
            callbacks,
        )?;
        let payload = engine.join_payload()?;

        let result = tdlib::functions::join_group_call(
            input,
            tdlib::types::GroupCallJoinParameters {
                audio_source_id: payload.audio_source_id,
                payload: payload.payload,
                is_muted: true,
                is_my_video_enabled: false,
            },
            client_id,
        )
        .await;
        let tdlib::enums::GroupCallInfo::GroupCallInfo(info) = match result {
            Ok(info) => info,
            Err(e) => {
                engine.stop();
                return Err(e.into());
            }
        };

        engine.set_join_response(&info.join_payload);
        engine.set_muted(true);
        let group_call = self.fetch_group_call(info.group_call_id).await?;
        self.adopt_group_engine(info.group_call_id, engine, receiver);
        group_call.set_join_state(JoinState::Joined);
        self.load_participants(info.group_call_id).await;
        Ok(group_call)
    }

    /// The participants of a group call that is not bound to a chat, without
    /// joining it (`getGroupCallParticipants`). This is what a build without
    /// a media engine can show of a conference call.
    pub(crate) async fn conference_participants(
        &self,
        input: InputGroupCall,
    ) -> Result<Vec<MessageSender>, tdlib::types::Error> {
        let Some(client_id) = self.client_id() else {
            return Ok(Vec::new());
        };
        let tdlib::enums::GroupCallParticipants::GroupCallParticipants(participants) =
            tdlib::functions::get_group_call_participants(input, PARTICIPANTS_PAGE, client_id)
                .await?;
        Ok(participants.participant_ids)
    }

    /// `loadGroupCallParticipants`; the participants arrive as updates.
    pub(crate) async fn load_participants(&self, id: i32) {
        let Some(client_id) = self.client_id() else {
            return;
        };
        if let Err(e) =
            tdlib::functions::load_group_call_participants(id, PARTICIPANTS_PAGE, client_id).await
        {
            log::warn!("Failed to load the participants of group call {id}: {e:?}");
        }
    }

    /// Leaves a joined call, or stops looking at one.
    pub(crate) async fn leave_group_call(&self, group_call: &GroupCall) {
        let id = group_call.id();
        let was_joined = group_call.join_state() == JoinState::Joined;
        self.stop_group_engine(id);
        group_call.set_join_state(JoinState::NotJoined);
        if was_joined && let Some(client_id) = self.client_id() {
            if let Err(e) = tdlib::functions::leave_group_call(id, client_id).await {
                log::warn!("Failed to leave group call {id}: {e:?}");
            }
            group_call.participants().clear();
        }
    }

    /// Mutes or unmutes the own microphone in a joined call.
    pub(crate) fn set_group_muted(&self, id: i32, muted: bool) {
        if let Some(engine) = self.imp().group_engines.borrow_mut().get_mut(&id) {
            engine.set_muted(muted);
        }
    }

    /// The payload for `startGroupCallScreenSharing`; fails without engine.
    pub(crate) fn screen_sharing_payload(&self, id: i32) -> Result<(), JoinError> {
        match self.imp().group_engines.borrow_mut().get_mut(&id) {
            // A binding passes the payload on to TDLib here.
            Some(engine) => engine
                .screen_sharing_payload()
                .map(|_| ())
                .map_err(Into::into),
            None => Err(JoinError::NotBuilt),
        }
    }

    /// Plays the stream of an RTMP video chat; fails without engine.
    pub(crate) fn start_stream_playback(&self, id: i32) -> Result<(), JoinError> {
        match self.imp().group_engines.borrow_mut().get_mut(&id) {
            Some(engine) => engine.start_stream_playback().map_err(Into::into),
            None => Err(JoinError::NotBuilt),
        }
    }

    fn adopt_group_engine(
        &self,
        id: i32,
        engine: Box<dyn GroupMediaEngine>,
        receiver: async_channel::Receiver<GroupEngineEvent>,
    ) {
        self.imp().group_engines.borrow_mut().insert(id, engine);
        utils::spawn(clone!(
            #[weak(rename_to = obj)]
            self,
            async move {
                while let Ok(event) = receiver.recv().await {
                    obj.on_group_engine_event(id, event);
                }
            }
        ));
    }

    fn stop_group_engine(&self, id: i32) {
        let engine = self.imp().group_engines.borrow_mut().remove(&id);
        if let Some(mut engine) = engine {
            engine.stop();
        }
    }

    fn on_group_engine_event(&self, id: i32, event: GroupEngineEvent) {
        let GroupEngineEvent::AudioLevels(levels) = event else {
            // Transport state changes have no indicator in the panel yet.
            return;
        };
        let group_call = self.group_call(id);
        let participants = group_call.participants();
        for (source, level, is_voice) in levels {
            let participant = if source == 0 {
                (0..participants.n_items())
                    .filter_map(|position| {
                        participants
                            .item(position)
                            .and_downcast::<super::GroupCallParticipant>()
                    })
                    .find(|participant| participant.is_current_user())
            } else {
                participants.participant_by_audio_source(source)
            };
            let Some(participant) = participant else {
                continue;
            };
            participant.update_audio_level(level);
            if participant.is_speaking() != is_voice
                && let Some(client_id) = self.client_id()
            {
                // TDLib reorders the list and echoes `is_speaking` back.
                utils::spawn(async move {
                    let _ = tdlib::functions::set_group_call_participant_is_speaking(
                        id, source, is_voice, client_id,
                    )
                    .await;
                });
            }
        }
    }

    pub(crate) fn connect_call_added<F: Fn(&Self, &Call) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("call-added", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let call = values[1].get::<Call>().unwrap();
            f(&obj, &call);
            None
        })
    }

    pub(crate) fn connect_call_ended<F: Fn(&Self, &Call, &str, bool) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("call-ended", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let call = values[1].get::<Call>().unwrap();
            let text = values[2].get::<String>().unwrap();
            let is_error = values[3].get::<bool>().unwrap();
            f(&obj, &call, &text, is_error);
            None
        })
    }

    pub(crate) fn connect_rating_requested<F: Fn(&Self, &Call) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("rating-requested", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let call = values[1].get::<Call>().unwrap();
            f(&obj, &call);
            None
        })
    }

    pub(crate) fn connect_notice<F: Fn(&Self, &str) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("notice", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let text = values[1].get::<String>().unwrap();
            f(&obj, &text);
            None
        })
    }

    /// Announces an incoming `messageGroupCall` that is still ringing.
    pub(crate) fn announce_conference_invitation(
        &self,
        chat_id: i64,
        message_id: i64,
        is_video: bool,
    ) {
        self.emit_by_name::<()>("conference-invitation", &[&chat_id, &message_id, &is_video]);
    }

    pub(crate) fn connect_conference_invitation<F: Fn(&Self, i64, i64, bool) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("conference-invitation", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            f(
                &obj,
                values[1].get().unwrap(),
                values[2].get().unwrap(),
                values[3].get().unwrap(),
            );
            None
        })
    }

    pub(crate) fn connect_video_chat_changed<F: Fn(&Self, i64) + 'static>(
        &self,
        f: F,
    ) -> glib::SignalHandlerId {
        self.connect_local("video-chat-changed", true, move |values| {
            let obj = values[0].get::<Self>().unwrap();
            let chat_id = values[1].get::<i64>().unwrap();
            f(&obj, chat_id);
            None
        })
    }
}

/// The `InputCall` of a call that just ended.
fn discarded_call(call_id: i32) -> tdlib::enums::InputCall {
    tdlib::enums::InputCall::Discarded(tdlib::types::InputCallDiscarded { call_id })
}
