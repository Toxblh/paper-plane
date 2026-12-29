//! The media seam of calls.
//!
//! TDLib only does call *signalling*: it negotiates the call, exchanges the
//! encryption key and hands the client a list of relay servers. Capturing,
//! encoding, encrypting and transporting audio and video is the job of
//! `tgcalls` (C++ on top of WebRTC) in every official client. That library is
//! not part of this build, so everything media related goes through the two
//! traits below and the build ships [`NullMediaEngine`] /
//! [`NullGroupMediaEngine`], which answer "not built". The call then stays in
//! the honest state "connected, no audio in this build".
//!
//! # Plugging in a tgcalls binding
//!
//! Implement [`MediaEngine`] and [`GroupMediaEngine`] on top of a C++ shim and
//! install the factories with `CallManager::set_engine_factories`. Nothing
//! else in the model or the UI has to change. The mapping below follows the
//! Android client (`messenger/voip/NativeInstance.java`,
//! `jni/voip/org_telegram_messenger_voip_Instance.cpp`, and the call sites in
//! `messenger/voip/VoIPService.java`).
//!
//! ## 1:1 calls: `tgcalls::Instance` (`tgcalls::Meta::Create(version, Descriptor)`)
//!
//! | [`MediaEngine`]                 | tgcalls / `NativeInstance`                                              |
//! |---------------------------------|--------------------------------------------------------------------------|
//! | `supported_versions`            | `tgcalls::Meta::Versions()` (`NativeInstance.getAllVersions`)            |
//! | `start(config, callbacks)`      | `makeNativeInstance(version, config, persistentStatePath, endpoints, proxy, networkType, encryptionKey, …)` |
//! | `CallConfig::protocol.library_versions[0]` | the `version` argument (the peer's best common version)      |
//! | `CallConfig::servers`           | `Descriptor::rtcServers` (webrtc type: host, port, login, password, isTurn) and `Descriptor::endpoints` (reflector type: id, ip, ipv6, port, peer tag; `isTcp`), see `VoIPService.initiateActualEncryptedCall` |
//! | `CallConfig::encryption_key` + `is_outgoing` | `Descriptor::encryptionKey` (`EncryptionKey(value, isOutgoing)`); 256 bytes |
//! | `CallConfig::allow_p2p`         | `Config::enableP2P`                                                      |
//! | `CallConfig::protocol.max_layer`| `Config::maxApiLayer`                                                    |
//! | `CallConfig::custom_parameters` | `Descriptor::customParameters`                                           |
//! | `CallConfig::config_json`       | `tgcalls::SetLegacyGlobalServerConfig` (`setGlobalServerConfig`)         |
//! | `CallConfig::is_video`          | whether a `VideoCaptureInterface` is passed as `Descriptor::videoCapture` |
//! | `receive_signaling_data`        | `Instance::receiveSignalingData` (`onSignalingDataReceive`)              |
//! | `EngineCallbacks::on_signaling_data` | `Descriptor::signalingDataEmitted` → TDLib `sendCallSignalingData`  |
//! | `EngineCallbacks::on_state`     | `Descriptor::stateUpdated` (`STATE_WAIT_INIT`, `STATE_ESTABLISHED`, `STATE_RECONNECTING`, `STATE_FAILED`) |
//! | `EngineCallbacks::on_audio_level` | `Descriptor::audioLevelsUpdated` (`AudioLevelsCallback`)               |
//! | `set_muted`                     | `Instance::setMuteMicrophone`                                            |
//! | `set_video_enabled`             | `Instance::setVideoCapture` / `VideoCaptureInterface::setState`          |
//! | `set_audio_output` / `audio_outputs` | `Instance::setAudioOutputDevice` and the WebRTC `AudioDeviceModule` playout device list (desktop builds of tgcalls) |
//! | `connection_id`                 | `Instance::getPreferredRelayId` → `discardCall.connection_id`            |
//! | `stop`                          | `Instance::stop(completion)` → `FinalState { debugLog, persistentState, trafficStats }` |
//!
//! ## Video chats and conference calls: `tgcalls::GroupInstanceCustomImpl`
//!
//! | [`GroupMediaEngine`]            | tgcalls / `NativeInstance`                                               |
//! |---------------------------------|--------------------------------------------------------------------------|
//! | `start(config, callbacks)`      | `makeGroupNativeInstance(…, isConference, …)` (`GroupInstanceDescriptor`) |
//! | `join_payload`                  | `GroupInstanceCustomImpl::emitJoinPayload` (`PayloadCallback(ssrc, json)`): the JSON goes to `groupCallJoinParameters.payload`, the ssrc to `audio_source_id` |
//! | `set_join_response`             | `setJoinResponsePayload` with the string returned by `joinVideoChat` / `groupCallInfo.join_payload`; then `setConnectionMode(Rtc)` |
//! | `set_muted`                     | `setIsMuted`                                                             |
//! | `set_participant_volume`        | `setVolume(ssrc, volume)`                                                |
//! | `subscribe_video` / `unsubscribe_video` | `addIncomingVideoOutput(endpointId, ssrcGroups, sink)` + `setRequestedVideoChannels` (`setVideoEndpointQuality`) |
//! | `GroupEngineCallbacks::on_audio_levels` | `GroupInstanceDescriptor::audioLevelsUpdated` → TDLib `setGroupCallParticipantIsSpeaking` |
//! | `GroupEngineCallbacks::on_state`| `GroupInstanceDescriptor::networkStateUpdated`                           |
//! | `screen_sharing_payload`        | a second `GroupInstanceCustomImpl` with `screencast = true`; its payload goes to `startGroupCallScreenSharing` |
//! | [`GroupE2e`]                    | `GroupInstanceDescriptor::e2eEncryptDecrypt`; the official clients call `tde2e` directly, here it goes through TDLib's `encryptGroupCallData` / `decryptGroupCallData` |
//! | live stream playback            | `GroupInstanceDescriptor::requestAudioBroadcastPart` / `requestVideoBroadcastPart` fed from `getGroupCallStreamSegment` |
//! | `stop`                          | `GroupInstanceCustomImpl::stop` (`stopGroupNative`)                      |
//!
//! Engine callbacks fire on tgcalls' own threads. The callback handles here
//! are `Send` and forward into a channel that the `CallManager` drains on the
//! main context, so an engine never touches GObjects.

use std::path::PathBuf;

use gtk::glib;

/// Why an engine could not do what was asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EngineError {
    /// There is no media engine in this build.
    NotBuilt,
    /// The engine exists but failed.
    Failed(String),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotBuilt => f.write_str("media engine not built"),
            Self::Failed(message) => write!(f, "media engine failed: {message}"),
        }
    }
}

/// Transport state reported by an engine (`Instance.STATE_*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EngineState {
    Connecting,
    Established,
    Reconnecting,
    Failed,
}

/// Where the peer's audio is played.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum AudioOutput {
    /// The system default output device.
    #[default]
    Default,
    /// A device chosen by its engine specific identifier.
    Device(String),
}

/// `callServerType`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum CallServerKind {
    /// A Telegram reflector (`callServerTypeTelegramReflector`).
    Reflector { peer_tag: Vec<u8>, is_tcp: bool },
    /// A WebRTC STUN/TURN server (`callServerTypeWebrtc`).
    Webrtc {
        username: String,
        password: String,
        supports_turn: bool,
        supports_stun: bool,
    },
}

/// `callServer`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallServer {
    pub(crate) id: i64,
    pub(crate) ip_address: String,
    pub(crate) ipv6_address: String,
    pub(crate) port: i32,
    pub(crate) kind: CallServerKind,
}

/// `callProtocol`, as negotiated (in a [`CallConfig`]) or advertised.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CallProtocol {
    pub(crate) udp_p2p: bool,
    pub(crate) udp_reflector: bool,
    pub(crate) min_layer: i32,
    pub(crate) max_layer: i32,
    pub(crate) library_versions: Vec<String>,
}

impl From<&tdlib::types::CallProtocol> for CallProtocol {
    fn from(protocol: &tdlib::types::CallProtocol) -> Self {
        Self {
            udp_p2p: protocol.udp_p2p,
            udp_reflector: protocol.udp_reflector,
            min_layer: protocol.min_layer,
            max_layer: protocol.max_layer,
            library_versions: protocol.library_versions.clone(),
        }
    }
}

/// Everything `callStateReady` provides, plus the direction and kind of the
/// call. This is the whole input of a 1:1 media engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CallConfig {
    pub(crate) call_id: i32,
    pub(crate) is_outgoing: bool,
    pub(crate) is_video: bool,
    /// The protocol supported by the other party; `library_versions[0]` is
    /// the tgcalls version to instantiate.
    pub(crate) protocol: CallProtocol,
    pub(crate) servers: Vec<CallServer>,
    /// `callStateReady.config`: JSON for `SetLegacyGlobalServerConfig`.
    pub(crate) config_json: String,
    pub(crate) encryption_key: Vec<u8>,
    /// The key fingerprint as 4 emoji.
    pub(crate) emojis: Vec<String>,
    pub(crate) allow_p2p: bool,
    /// `callStateReady.custom_parameters`: JSON passed through to tgcalls.
    pub(crate) custom_parameters: String,
}

impl CallConfig {
    /// Builds the config from a call whose state is `callStateReady`.
    pub(crate) fn from_ready(
        call_id: i32,
        is_outgoing: bool,
        is_video: bool,
        ready: &tdlib::types::CallStateReady,
    ) -> Self {
        use tdlib::enums::CallServerType;

        let servers = ready
            .servers
            .iter()
            .map(|server| CallServer {
                id: server.id,
                ip_address: server.ip_address.clone(),
                ipv6_address: server.ipv6_address.clone(),
                port: server.port,
                kind: match &server.r#type {
                    CallServerType::TelegramReflector(data) => CallServerKind::Reflector {
                        peer_tag: decode_bytes(&data.peer_tag),
                        is_tcp: data.is_tcp,
                    },
                    CallServerType::Webrtc(data) => CallServerKind::Webrtc {
                        username: data.username.clone(),
                        password: data.password.clone(),
                        supports_turn: data.supports_turn,
                        supports_stun: data.supports_stun,
                    },
                },
            })
            .collect();

        Self {
            call_id,
            is_outgoing,
            is_video,
            protocol: CallProtocol::from(&ready.protocol),
            servers,
            config_json: ready.config.clone(),
            encryption_key: decode_bytes(&ready.encryption_key),
            emojis: ready.emojis.clone(),
            allow_p2p: ready.allow_p2p,
            custom_parameters: ready.custom_parameters.clone(),
        }
    }
}

/// TDLib's JSON interface carries `bytes` fields as base64 strings.
pub(crate) fn decode_bytes(base64: &str) -> Vec<u8> {
    if base64.is_empty() {
        return Vec::new();
    }
    glib::base64_decode(base64)
}

/// The inverse of [`decode_bytes`].
pub(crate) fn encode_bytes(bytes: &[u8]) -> String {
    glib::base64_encode(bytes).to_string()
}

/// What an engine leaves behind when it stops (`Instance.FinalState`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FinalState {
    /// Text for `sendCallDebugInformation`.
    pub(crate) debug_log: String,
    /// A log file for `sendCallLog`, if the engine wrote one.
    pub(crate) log_path: Option<PathBuf>,
    /// Opaque state to feed into the next call (`persistentState`).
    pub(crate) persistent_state: Vec<u8>,
    pub(crate) bytes_sent: u64,
    pub(crate) bytes_received: u64,
}

/// What an engine tells the client. Sent from engine threads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum EngineEvent {
    /// Data to pass to the peer through `sendCallSignalingData`.
    SignalingData(Vec<u8>),
    State(EngineState),
    /// Levels in `0.0..=1.0`: the microphone and the peer.
    AudioLevel {
        mine: f32,
        peer: f32,
    },
}

/// The callbacks handed to [`MediaEngine::start`].
#[derive(Clone, Debug)]
pub(crate) struct EngineCallbacks {
    sender: async_channel::Sender<EngineEvent>,
}

impl EngineCallbacks {
    pub(crate) fn new() -> (Self, async_channel::Receiver<EngineEvent>) {
        let (sender, receiver) = async_channel::unbounded();
        (Self { sender }, receiver)
    }

    /// The engine produced signalling data for the peer.
    pub(crate) fn on_signaling_data(&self, data: Vec<u8>) {
        self.send(EngineEvent::SignalingData(data));
    }

    /// The transport state changed.
    pub(crate) fn on_state(&self, state: EngineState) {
        self.send(EngineEvent::State(state));
    }

    /// New audio levels were measured.
    pub(crate) fn on_audio_level(&self, mine: f32, peer: f32) {
        self.send(EngineEvent::AudioLevel { mine, peer });
    }

    fn send(&self, event: EngineEvent) {
        // The receiver goes away when the call ends; late events are dropped.
        let _ = self.sender.try_send(event);
    }
}

/// The media engine of one 1:1 call.
pub(crate) trait MediaEngine {
    /// Whether this engine can carry media at all.
    fn is_available(&self) -> bool;

    /// The tgcalls versions this engine implements, to advertise in
    /// `callProtocol.library_versions`.
    fn supported_versions(&self) -> Vec<String>;

    /// Starts the transport for a call that reached `callStateReady`.
    fn start(&mut self, config: CallConfig, callbacks: EngineCallbacks) -> Result<(), EngineError>;

    /// Data from the peer (`updateNewCallSignalingData`).
    fn receive_signaling_data(&mut self, data: &[u8]);

    fn set_muted(&mut self, muted: bool);

    fn set_video_enabled(&mut self, enabled: bool);

    fn set_audio_output(&mut self, output: AudioOutput);

    /// The output devices to choose from: `(identifier, name)`.
    fn audio_outputs(&self) -> Vec<(String, String)>;

    /// The relay used by the transport, for `discardCall.connection_id`.
    fn connection_id(&self) -> i64;

    /// Stops the transport and returns its statistics and debug log.
    fn stop(&mut self) -> FinalState;
}

/// The engine of a build without tgcalls: every call stays without media.
#[derive(Debug, Default)]
pub(crate) struct NullMediaEngine;

impl MediaEngine for NullMediaEngine {
    fn is_available(&self) -> bool {
        false
    }

    fn supported_versions(&self) -> Vec<String> {
        Vec::new()
    }

    fn start(
        &mut self,
        _config: CallConfig,
        _callbacks: EngineCallbacks,
    ) -> Result<(), EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn receive_signaling_data(&mut self, _data: &[u8]) {}

    fn set_muted(&mut self, _muted: bool) {}

    fn set_video_enabled(&mut self, _enabled: bool) {}

    fn set_audio_output(&mut self, _output: AudioOutput) {}

    fn audio_outputs(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    fn connection_id(&self) -> i64 {
        0
    }

    fn stop(&mut self) -> FinalState {
        FinalState {
            debug_log: EngineError::NotBuilt.to_string(),
            ..Default::default()
        }
    }
}

/// What a group engine is created for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GroupCallConfig {
    pub(crate) group_call_id: i32,
    /// A group call that is not bound to a chat: end-to-end encrypted.
    pub(crate) is_conference: bool,
    /// An RTMP stream: playback only, through broadcast parts.
    pub(crate) is_rtmp_stream: bool,
}

/// The engine's half of `groupCallJoinParameters`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct JoinPayload {
    /// The synchronization source of the own audio channel.
    pub(crate) audio_source_id: i32,
    /// The JSON that TDLib passes through to the server.
    pub(crate) payload: String,
}

/// `groupCallVideoQuality`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoQuality {
    Thumbnail,
    Medium,
    Full,
}

/// One synchronization source group of a participant's video
/// (`groupCallVideoSourceGroup`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct VideoSourceGroup {
    pub(crate) semantics: String,
    pub(crate) source_ids: Vec<i32>,
}

/// What a group engine tells the client. Sent from engine threads.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GroupEngineEvent {
    State(EngineState),
    /// `(audio source, level, is voice)`; source 0 is the current user.
    AudioLevels(Vec<(i32, f32, bool)>),
}

/// The callbacks handed to [`GroupMediaEngine::start`].
#[derive(Clone, Debug)]
pub(crate) struct GroupEngineCallbacks {
    sender: async_channel::Sender<GroupEngineEvent>,
}

impl GroupEngineCallbacks {
    pub(crate) fn new() -> (Self, async_channel::Receiver<GroupEngineEvent>) {
        let (sender, receiver) = async_channel::unbounded();
        (Self { sender }, receiver)
    }

    pub(crate) fn on_state(&self, state: EngineState) {
        let _ = self.sender.try_send(GroupEngineEvent::State(state));
    }

    /// Speaking levels by audio source.
    pub(crate) fn on_audio_levels(&self, levels: Vec<(i32, f32, bool)>) {
        let _ = self.sender.try_send(GroupEngineEvent::AudioLevels(levels));
    }
}

/// The media engine of one video chat or conference call.
pub(crate) trait GroupMediaEngine {
    fn is_available(&self) -> bool;

    fn start(
        &mut self,
        config: GroupCallConfig,
        callbacks: GroupEngineCallbacks,
    ) -> Result<(), EngineError>;

    /// The payload for `groupCallJoinParameters`.
    fn join_payload(&mut self) -> Result<JoinPayload, EngineError>;

    /// The answer of `joinVideoChat` / `joinGroupCall`.
    fn set_join_response(&mut self, payload: &str);

    fn set_muted(&mut self, muted: bool);

    fn set_video_enabled(&mut self, enabled: bool);

    fn set_audio_output(&mut self, output: AudioOutput);

    /// Local playback volume of one participant, `0.0..=2.0`.
    fn set_participant_volume(&mut self, audio_source_id: i32, volume: f64);

    /// Starts receiving a participant's video channel.
    fn subscribe_video(
        &mut self,
        endpoint_id: &str,
        source_groups: &[VideoSourceGroup],
        quality: VideoQuality,
    ) -> Result<(), EngineError>;

    fn unsubscribe_video(&mut self, endpoint_id: &str);

    /// The payload for `startGroupCallScreenSharing`.
    fn screen_sharing_payload(&mut self) -> Result<JoinPayload, EngineError>;

    /// Plays an RTMP stream / broadcast through `getGroupCallStreamSegment`.
    fn start_stream_playback(&mut self) -> Result<(), EngineError>;

    fn stop(&mut self) -> FinalState;
}

/// The group engine of a build without tgcalls.
#[derive(Debug, Default)]
pub(crate) struct NullGroupMediaEngine;

impl GroupMediaEngine for NullGroupMediaEngine {
    fn is_available(&self) -> bool {
        false
    }

    fn start(
        &mut self,
        _config: GroupCallConfig,
        _callbacks: GroupEngineCallbacks,
    ) -> Result<(), EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn join_payload(&mut self) -> Result<JoinPayload, EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn set_join_response(&mut self, _payload: &str) {}

    fn set_muted(&mut self, _muted: bool) {}

    fn set_video_enabled(&mut self, _enabled: bool) {}

    fn set_audio_output(&mut self, _output: AudioOutput) {}

    fn set_participant_volume(&mut self, _audio_source_id: i32, _volume: f64) {}

    fn subscribe_video(
        &mut self,
        _endpoint_id: &str,
        _source_groups: &[VideoSourceGroup],
        _quality: VideoQuality,
    ) -> Result<(), EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn unsubscribe_video(&mut self, _endpoint_id: &str) {}

    fn screen_sharing_payload(&mut self) -> Result<JoinPayload, EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn start_stream_playback(&mut self) -> Result<(), EngineError> {
        Err(EngineError::NotBuilt)
    }

    fn stop(&mut self) -> FinalState {
        FinalState {
            debug_log: EngineError::NotBuilt.to_string(),
            ..Default::default()
        }
    }
}

/// `groupCallDataChannel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GroupDataChannel {
    Main,
    ScreenSharing,
}

impl From<GroupDataChannel> for tdlib::enums::GroupCallDataChannel {
    fn from(channel: GroupDataChannel) -> Self {
        match channel {
            GroupDataChannel::Main => Self::Main,
            GroupDataChannel::ScreenSharing => Self::ScreenSharing,
        }
    }
}

/// The end-to-end encryption hooks of a conference call, backed by TDLib.
///
/// tgcalls calls its `e2eEncryptDecrypt` hook synchronously on a media
/// thread, while TDLib answers asynchronously: a binding has to bridge the
/// two (a blocking channel per packet, or `tde2e` linked directly as the
/// official clients do). The functions here are the TDLib side of it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GroupE2e {
    pub(crate) client_id: i32,
    pub(crate) group_call_id: i32,
}

impl GroupE2e {
    /// `encryptGroupCallData`.
    pub(crate) async fn encrypt(
        &self,
        channel: GroupDataChannel,
        data: &[u8],
        unencrypted_prefix_size: i32,
    ) -> Result<Vec<u8>, tdlib::types::Error> {
        let tdlib::enums::Data::Data(data) = tdlib::functions::encrypt_group_call_data(
            self.group_call_id,
            channel.into(),
            encode_bytes(data),
            unencrypted_prefix_size,
            self.client_id,
        )
        .await?;
        Ok(decode_bytes(&data.data))
    }

    /// `decryptGroupCallData`.
    pub(crate) async fn decrypt(
        &self,
        participant_id: tdlib::enums::MessageSender,
        channel: Option<GroupDataChannel>,
        data: &[u8],
    ) -> Result<Vec<u8>, tdlib::types::Error> {
        let tdlib::enums::Data::Data(data) = tdlib::functions::decrypt_group_call_data(
            self.group_call_id,
            participant_id,
            channel.map(Into::into),
            encode_bytes(data),
            self.client_id,
        )
        .await?;
        Ok(decode_bytes(&data.data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_engine_reports_not_built() {
        let mut engine = NullMediaEngine;
        assert!(!engine.is_available());
        let (callbacks, _receiver) = EngineCallbacks::new();
        let config = CallConfig::from_ready(1, true, false, &Default::default());
        assert_eq!(engine.start(config, callbacks), Err(EngineError::NotBuilt));
        assert_eq!(engine.stop().debug_log, "media engine not built");

        let mut group = NullGroupMediaEngine;
        assert_eq!(group.join_payload(), Err(EngineError::NotBuilt));
        assert_eq!(group.screen_sharing_payload(), Err(EngineError::NotBuilt));
        assert_eq!(group.start_stream_playback(), Err(EngineError::NotBuilt));
    }

    #[test]
    fn config_carries_what_ready_provides() {
        use tdlib::enums::CallServerType;
        use tdlib::types;

        let ready = types::CallStateReady {
            protocol: types::CallProtocol {
                udp_p2p: true,
                udp_reflector: true,
                min_layer: 65,
                max_layer: 92,
                library_versions: vec!["13.0.0".into()],
            },
            servers: vec![
                types::CallServer {
                    id: 7,
                    ip_address: "1.2.3.4".into(),
                    ipv6_address: "::1".into(),
                    port: 596,
                    r#type: CallServerType::TelegramReflector(
                        types::CallServerTypeTelegramReflector {
                            peer_tag: encode_bytes(&[1, 2, 3]),
                            is_tcp: true,
                        },
                    ),
                },
                types::CallServer {
                    id: 8,
                    ip_address: "5.6.7.8".into(),
                    ipv6_address: String::new(),
                    port: 3478,
                    r#type: CallServerType::Webrtc(types::CallServerTypeWebrtc {
                        username: "u".into(),
                        password: "p".into(),
                        supports_turn: true,
                        supports_stun: false,
                    }),
                },
            ],
            config: "{\"a\":1}".into(),
            encryption_key: encode_bytes(&[9; 256]),
            emojis: vec!["a".into(), "b".into(), "c".into(), "d".into()],
            allow_p2p: true,
            is_group_call_supported: false,
            custom_parameters: "{}".into(),
        };

        let config = CallConfig::from_ready(5, false, true, &ready);
        assert_eq!(config.call_id, 5);
        assert!(!config.is_outgoing);
        assert!(config.is_video);
        assert_eq!(config.encryption_key, vec![9; 256]);
        assert_eq!(config.protocol.library_versions, ["13.0.0"]);
        assert_eq!(config.protocol.max_layer, 92);
        assert_eq!(config.config_json, "{\"a\":1}");
        assert_eq!(config.custom_parameters, "{}");
        assert!(config.allow_p2p);
        assert_eq!(config.emojis.len(), 4);
        assert_eq!(
            config.servers[0].kind,
            CallServerKind::Reflector {
                peer_tag: vec![1, 2, 3],
                is_tcp: true
            }
        );
        assert_eq!(
            config.servers[1].kind,
            CallServerKind::Webrtc {
                username: "u".into(),
                password: "p".into(),
                supports_turn: true,
                supports_stun: false
            }
        );
    }

    #[test]
    fn callbacks_reach_the_receiver() {
        let (callbacks, receiver) = EngineCallbacks::new();
        callbacks.on_signaling_data(vec![1]);
        callbacks.on_state(EngineState::Established);
        callbacks.on_audio_level(0.5, 0.25);
        assert_eq!(
            receiver.try_recv().unwrap(),
            EngineEvent::SignalingData(vec![1])
        );
        assert_eq!(
            receiver.try_recv().unwrap(),
            EngineEvent::State(EngineState::Established)
        );
        assert_eq!(
            receiver.try_recv().unwrap(),
            EngineEvent::AudioLevel {
                mine: 0.5,
                peer: 0.25
            }
        );
    }
}
