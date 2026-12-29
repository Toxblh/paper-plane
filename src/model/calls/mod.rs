//! Calls: 1:1 calls, video chats and conference calls.
//!
//! TDLib does the signalling, a media engine does the rest. This build has
//! no engine: see [`engine`] for the seam and for how a tgcalls binding plugs
//! in. Everything else is here: the 1:1 state machine ([`state`]), the texts
//! ([`text`]), the objects the interface binds to ([`Call`], [`GroupCall`]
//! and its participant list) and the per-session [`CallManager`].

mod call;
// allow(dead_code): the engine-facing half of the seam (callbacks, states,
// video subscription) is only exercised by a media engine, and this build
// has none.
#[allow(dead_code)]
pub(crate) mod engine;
mod group_call;
mod manager;
pub(crate) mod state;
pub(crate) mod text;

pub(crate) use self::call::Call;
pub(crate) use self::group_call::GroupCall;
pub(crate) use self::group_call::GroupCallParticipant;
pub(crate) use self::group_call::JoinState;
pub(crate) use self::group_call::sender_id;
pub(crate) use self::manager::CallManager;
pub(crate) use self::manager::JoinError;
