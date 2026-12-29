// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` and `tdlib-rs` projects.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
pub mod build;
mod generated;
pub mod mock;
mod observer;
mod tdjson;
#[cfg(test)]
mod tests;

pub use generated::{enums, functions, types};

use enums::Update;
use once_cell::sync::Lazy;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

static EXTRA_COUNTER: AtomicU32 = AtomicU32::new(0);
static OBSERVER: Lazy<observer::Observer> = Lazy::new(observer::Observer::new);

/// `@extra` of the request that only exists to make a blocked receiver
/// thread return; its response is dropped.
pub(crate) const WAKE_EXTRA: &str = "tdlib-rs-wake";

type UpdateHandler = Box<dyn Fn(Update, i32) + Send>;

enum UpdateSink {
    /// No handler yet: updates are kept, in order, for the first one.
    Pending(Vec<(Update, i32)>),
    Handler(UpdateHandler),
}

static UPDATE_SINK: Mutex<UpdateSink> = Mutex::new(UpdateSink::Pending(Vec::new()));

/// Create a TdLib client returning its id. Its receiver thread starts right
/// away, so updates for it may reach the update handler before this function
/// returns.
pub fn create_client() -> i32 {
    tdjson::create_client()
}

/// Retire a client created by [`create_client`]: it stops receiving updates
/// and responses, and requests sent to it are dropped. The underlying TDLib
/// instance is destroyed by [`shutdown`].
pub fn destroy_client(client_id: i32) {
    tdjson::destroy_client(client_id)
}

/// Stops every receiver thread and destroys the TDLib instances of all
/// clients, live and retired, blocking until each is fully released. Call it
/// once, before the process exits, while libtdjson is still fully alive.
pub fn shutdown() {
    tdjson::shutdown()
}

/// Sets the function that receives every update, together with the id of the
/// client it belongs to.
///
/// The handler runs on a receiver thread, with the update already decoded, so
/// it should only hand the update over (for example into a channel that wakes
/// the main loop). For one client, updates arrive in the order TDLib produced
/// them, and a response is delivered to its request before any update that
/// followed it. Updates that arrived before the first handler was set are
/// passed to it first.
pub fn set_update_handler(handler: impl Fn(Update, i32) + Send + 'static) {
    let mut sink = UPDATE_SINK.lock().unwrap_or_else(|e| e.into_inner());
    if let UpdateSink::Pending(pending) = &mut *sink {
        for (update, client_id) in pending.drain(..) {
            handler(update, client_id);
        }
    }
    *sink = UpdateSink::Handler(Box::new(handler));
}

fn deliver_update(update: Update, client_id: i32) {
    match &mut *UPDATE_SINK.lock().unwrap_or_else(|e| e.into_inner()) {
        UpdateSink::Pending(pending) => pending.push((update, client_id)),
        UpdateSink::Handler(handler) => handler(update, client_id),
    }
}

/// What the `@extra` field of a message from TDLib says about it.
#[derive(Debug, PartialEq)]
enum Extra {
    /// No `@extra`: an update.
    None,
    /// The response to the request this crate sent with this number.
    Request(u32),
    /// The response to a request that nobody waits for.
    Other,
}

/// The fields that decide where a message goes, for the texts the fast paths
/// do not recognise. Everything else is skipped without being built.
#[derive(Deserialize)]
struct Head {
    #[serde(rename = "@type")]
    ty: Option<String>,
    #[serde(rename = "@extra")]
    extra: Option<Value>,
}

/// Finds the `@extra` of a message.
///
/// TDLib writes it as the last field (`ClientJson.cpp`, `from_response`), and
/// this crate only ever sends numbers, so a response ends in
/// `,"@extra":<digits>}`. That tail cannot occur in an update: field names are
/// never `@extra`, and inside a string the quotes would be escaped. Texts
/// with another layout are scanned once, building nothing but the head.
fn extra_of(text: &str) -> Extra {
    const KEY: &str = "\"@extra\":";

    if let Some(body) = text.strip_suffix('}') {
        let digits = body.len() - body.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (before, number) = body.split_at(body.len() - digits);
        if digits > 0
            && before.ends_with(KEY)
            && let Ok(extra) = number.parse()
        {
            return Extra::Request(extra);
        }
    }
    if !text.contains("\"@extra\"") {
        return Extra::None;
    }
    match serde_json::from_str::<Head>(text) {
        Ok(Head { extra: None, .. }) => Extra::None,
        Ok(Head {
            extra: Some(extra), ..
        }) => extra
            .as_u64()
            .and_then(|extra| u32::try_from(extra).ok())
            .map_or(Extra::Other, Extra::Request),
        Err(e) => {
            log::warn!("Received a malformed message: {text}\nReason: {e}");
            Extra::Other
        }
    }
}

/// Whether a response is a TDLib `error` object. TDLib writes `@type` first.
fn is_error(text: &str) -> bool {
    match text.strip_prefix("{\"@type\":\"") {
        Some(rest) => rest.starts_with("error\""),
        None => {
            serde_json::from_str::<Head>(text).is_ok_and(|head| head.ty.as_deref() == Some("error"))
        }
    }
}

/// Routes one message from TDLib. Runs on a receiver thread: updates are
/// decoded here and responses by the decoder their request registered, so the
/// thread that consumes them gets typed values.
pub(crate) fn dispatch(text: &str, client_id: i32) {
    match extra_of(text) {
        Extra::Request(extra) => OBSERVER.notify(extra, text),
        Extra::Other => {
            if !text.contains(WAKE_EXTRA) {
                log::warn!("Got a response of an unknown request");
            }
        }
        Extra::None => match serde_json::from_str::<Update>(text) {
            Ok(update) => deliver_update(update, client_id),
            Err(e) => log::warn!("Received an unknown response: {text}\nReason: {e}"),
        },
    }
}

/// The outcome of a request as decoded on the receiver thread; the outer
/// error is a response that does not have the shape the schema promises.
type Decoded<T> = Result<Result<T, types::Error>, String>;

fn decode_error<T>(text: &str) -> Option<Decoded<T>> {
    is_error(text).then(|| {
        serde_json::from_str(text)
            .map(Err)
            .map_err(|e| format!("{e} in {text}"))
    })
}

async fn request<T: Send + 'static>(
    client_id: i32,
    mut request: Value,
    decode: fn(&str) -> Decoded<T>,
) -> Result<T, types::Error> {
    let extra = EXTRA_COUNTER.fetch_add(1, Ordering::Relaxed);
    request["@extra"] = Value::from(extra);

    let receiver = OBSERVER.subscribe(extra, decode);
    tdjson::send(client_id, request.to_string());

    match receiver.await.unwrap() {
        Ok(result) => result,
        // The generated code used to unwrap the same failure here.
        Err(e) => panic!("TDLib sent a response that does not match the schema: {e}"),
    }
}

/// Sends a request and returns its result, decoded on the receiver thread.
pub(crate) async fn send_request<T: DeserializeOwned + Send + 'static>(
    client_id: i32,
    request: Value,
) -> Result<T, types::Error> {
    self::request(client_id, request, |text| {
        decode_error(text).unwrap_or_else(|| {
            serde_json::from_str(text)
                .map(Ok)
                .map_err(|e| e.to_string())
        })
    })
    .await
}

/// Like [`send_request`], for the functions whose only result is `ok`.
pub(crate) async fn send_request_unit(client_id: i32, request: Value) -> Result<(), types::Error> {
    self::request(client_id, request, |text| {
        decode_error(text).unwrap_or(Ok(Ok(())))
    })
    .await
}
