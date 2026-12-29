//! In-process stand-in for `tdjson`, used by the application's demo mode.
//!
//! Telegram's test data center is not always usable for automated logins, and
//! UI work needs a populated session to look at. With a mock installed no
//! TDLib instance is created at all: every request goes to the handler and
//! whatever it returns is fed back through the normal `receive` path, so the
//! application code above this crate runs unchanged.
use serde_json::Value;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

/// What the handler produces for one request.
pub struct Reply {
    /// The function result. `@extra` is stamped on by this module.
    pub response: Value,
    /// Updates delivered right after the response.
    pub updates: Vec<Value>,
}

impl Reply {
    pub fn new(response: Value) -> Self {
        Self {
            response,
            updates: Vec::new(),
        }
    }

    pub fn ok() -> Self {
        Self::new(serde_json::json!({ "@type": "ok" }))
    }

    pub fn error(code: i32, message: &str) -> Self {
        Self::new(serde_json::json!({ "@type": "error", "code": code, "message": message }))
    }

    pub fn with_updates(mut self, updates: Vec<Value>) -> Self {
        self.updates = updates;
        self
    }
}

type Handler = Box<dyn FnMut(i32, &Value) -> Reply + Send>;

static INSTALLED: AtomicBool = AtomicBool::new(false);
static HANDLER: OnceLock<Mutex<Handler>> = OnceLock::new();
static QUEUE: Mutex<VecDeque<(String, i32)>> = Mutex::new(VecDeque::new());
static QUEUE_SIGNAL: Condvar = Condvar::new();
static NEXT_CLIENT_ID: AtomicI32 = AtomicI32::new(1);
/// Set to make a blocked `receive` return, so its thread can be stopped.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
/// Number of `receive` calls, to show that an idle receiver does not poll.
#[cfg(test)]
pub(crate) static RECEIVE_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Routes every later request to `handler` instead of TDLib. Must be called
/// before the first client is created; a second call is ignored.
pub fn install(handler: impl FnMut(i32, &Value) -> Reply + Send + 'static) {
    if HANDLER.set(Mutex::new(Box::new(handler))).is_ok() {
        INSTALLED.store(true, Ordering::Release);
    }
}

pub fn is_installed() -> bool {
    INSTALLED.load(Ordering::Acquire)
}

/// Delivers an update outside of a request, e.g. a scripted incoming message.
pub fn push_update(client_id: i32, update: Value) {
    enqueue(client_id, update);
}

fn enqueue(client_id: i32, value: Value) {
    enqueue_text(client_id, value.to_string());
}

fn enqueue_text(client_id: i32, text: String) {
    QUEUE.lock().unwrap().push_back((text, client_id));
    QUEUE_SIGNAL.notify_one();
}

pub(crate) fn create_client() -> i32 {
    NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn send(client_id: i32, request: &str) {
    let Ok(request) = serde_json::from_str::<Value>(request) else {
        return;
    };
    let Some(handler) = HANDLER.get() else {
        return;
    };
    let Reply {
        mut response,
        updates,
    } = (handler.lock().unwrap())(client_id, &request);
    // `@extra` goes last, where TDLib puts it.
    let mut text = response.to_string();
    match request.get("@extra") {
        Some(extra) if text.len() > 2 && text.ends_with('}') => {
            text.pop();
            text.push_str(",\"@extra\":");
            text.push_str(&extra.to_string());
            text.push('}');
        }
        Some(extra) => {
            response["@extra"] = extra.clone();
            text = response.to_string();
        }
        None => {}
    }
    enqueue_text(client_id, text);
    for update in updates {
        enqueue(client_id, update);
    }
}

/// Waits for the next message without polling: the thread sleeps on the
/// condition variable until something is queued, `timeout` seconds pass or
/// `set_interrupted(true)` is called.
pub(crate) fn receive(timeout: f64) -> Option<(String, i32)> {
    #[cfg(test)]
    RECEIVE_CALLS.fetch_add(1, Ordering::Relaxed);
    let queue = QUEUE.lock().unwrap();
    let (mut queue, _) = QUEUE_SIGNAL
        .wait_timeout_while(queue, Duration::from_secs_f64(timeout), |q| {
            q.is_empty() && !INTERRUPTED.load(Ordering::Acquire)
        })
        .unwrap();
    if INTERRUPTED.load(Ordering::Acquire) {
        return None;
    }
    queue.pop_front()
}

/// While set, `receive` returns `None` at once, also when it is already
/// blocked. Messages stay queued.
pub(crate) fn set_interrupted(interrupted: bool) {
    // Under the queue lock, so a `receive` that has just checked the flag is
    // already waiting when the notification is sent.
    let _queue = QUEUE.lock().unwrap();
    INTERRUPTED.store(interrupted, Ordering::Release);
    QUEUE_SIGNAL.notify_all();
}
