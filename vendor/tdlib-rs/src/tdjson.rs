// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` and `tdlib-rs` projects.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may be copied, modified, or distributed
// except according to those terms.
//
// Switched from the deprecated global `td_create_client_id`/`td_send`/`td_receive`
// API to the per-instance `td_json_client_*` API: the global instance is destroyed
// by static destructors at process exit, which aborts inside TDLib when any
// connection was still alive. Per-instance clients can be destroyed cleanly while
// the process is running. TDLib assigns no cross-instance client ids, so this
// crate mints its own and stamps them onto responses as `@client_id`.
//
// Receiving: every client has one thread that blocks in
// `td_json_client_receive`. TDLib waits there in the kernel (a `poll` on the
// event fd of its output queue), so an idle client costs one wakeup per
// `RECEIVE_TIMEOUT` instead of a poll round every 50 ms. A thread is told to
// stop by a flag plus a cheap request whose response makes the blocked call
// return at once.
use std::collections::BTreeMap;
use std::ffi::CStr;
use std::ffi::CString;
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn td_json_client_create() -> *mut c_void;
    fn td_json_client_destroy(client: *mut c_void);
    fn td_json_client_send(client: *mut c_void, request: *const c_char);
    fn td_json_client_receive(client: *mut c_void, timeout: c_double) -> *const c_char;
}

/// Opaque `TdJson` handle. `td_json_client_send` may be called from any
/// thread. `td_json_client_receive` must never run on two threads at once for
/// one handle (TDLib aborts), and `td_json_client_destroy` receives on the
/// handle itself, so a handle is only received on by its own thread and only
/// destroyed after that thread has ended.
#[derive(Copy, Clone)]
struct Handle(*mut c_void);

unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

struct Client {
    handle: Handle,
    /// Tells the receiver thread to end without delivering anything more.
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
}

/// Live clients, keyed by a crate-assigned id. `send` uses a handle under the
/// read lock; `destroy_client` takes the write lock to retire it.
static CLIENTS: RwLock<BTreeMap<c_int, Client>> = RwLock::new(BTreeMap::new());

/// Retired clients. Their threads are ending or have ended; the handles are
/// destroyed by `shutdown`.
static RETIRED: Mutex<Vec<Client>> = Mutex::new(Vec::new());

/// The thread that receives from the mock, which has one queue for all of
/// its clients.
static MOCK_RECEIVER: Mutex<Option<(Arc<AtomicBool>, thread::JoinHandle<()>)>> = Mutex::new(None);

static NEXT_CLIENT_ID: AtomicI32 = AtomicI32::new(1);

/// How long a receiver thread blocks before it calls into TDLib again when
/// nothing arrives: the only wakeup an idle client costs. Shutdown does not
/// wait for it (see `Client::stop`); it only bounds how long a thread could
/// outlive a wake-up request that got no response.
pub(crate) const RECEIVE_TIMEOUT: f64 = 30.0;

/// How long `shutdown` waits for the receiver threads. They normally end
/// within milliseconds of the wake-up request.
const JOIN_TIMEOUT: Duration = Duration::from_secs(5);

impl Client {
    /// Makes the receiver thread end soon: it checks the flag after every
    /// return from TDLib, and the request makes TDLib return. Any request
    /// does, because TDLib answers every request in every state of a client
    /// that has not been destroyed, if only with an error.
    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        let request = CString::new(format!(
            r#"{{"@type":"getOption","name":"version","@extra":"{}"}}"#,
            crate::WAKE_EXTRA
        ))
        .unwrap();
        unsafe { td_json_client_send(self.handle.0, request.as_ptr()) };
    }
}

fn receive_loop(client_id: i32, handle: Handle, stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        let response = unsafe { td_json_client_receive(handle.0, RECEIVE_TIMEOUT) };
        if response.is_null() {
            continue;
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        // The text lives until this thread's next call to
        // `td_json_client_receive`, so it is decoded in place.
        let text = unsafe { CStr::from_ptr(response) }.to_string_lossy();
        crate::dispatch(&text, client_id);
    }
}

fn mock_receive_loop(stop: &AtomicBool) {
    while !stop.load(Ordering::Acquire) {
        if let Some((text, client_id)) = crate::mock::receive(RECEIVE_TIMEOUT) {
            crate::dispatch(&text, client_id);
        }
    }
}

pub(crate) fn create_client() -> i32 {
    if crate::mock::is_installed() {
        let mut receiver = MOCK_RECEIVER.lock().unwrap();
        if receiver.is_none() {
            crate::mock::set_interrupted(false);
            let stop = Arc::new(AtomicBool::new(false));
            let thread = thread::Builder::new()
                .name("tdlib-receive-mock".to_owned())
                .spawn({
                    let stop = stop.clone();
                    move || mock_receive_loop(&stop)
                })
                .expect("failed to start the TDLib receiver thread");
            *receiver = Some((stop, thread));
        }
        return crate::mock::create_client();
    }
    let handle = Handle(unsafe { td_json_client_create() });
    let id = NEXT_CLIENT_ID.fetch_add(1, Ordering::Relaxed);
    let stop = Arc::new(AtomicBool::new(false));
    let thread = thread::Builder::new()
        .name(format!("tdlib-receive-{id}"))
        .spawn({
            let stop = stop.clone();
            move || receive_loop(id, handle, &stop)
        })
        .expect("failed to start the TDLib receiver thread");
    CLIENTS.write().unwrap().insert(
        id,
        Client {
            handle,
            stop,
            thread,
        },
    );
    id
}

/// Retires a client: its thread is told to end and nothing more is delivered
/// for it. The handle is destroyed later by `shutdown`.
pub(crate) fn destroy_client(client_id: i32) {
    if let Some(client) = CLIENTS.write().unwrap().remove(&client_id) {
        client.stop();
        RETIRED.lock().unwrap().push(client);
    }
}

/// Ends every receiver thread, then destroys every handle.
pub(crate) fn shutdown() {
    if let Some((stop, thread)) = MOCK_RECEIVER.lock().unwrap().take() {
        stop.store(true, Ordering::Release);
        crate::mock::set_interrupted(true);
        let _ = thread.join();
    }

    let mut clients = std::mem::take(&mut *RETIRED.lock().unwrap());
    for (_, client) in std::mem::take(&mut *CLIENTS.write().unwrap()) {
        client.stop();
        clients.push(client);
    }

    let deadline = Instant::now() + JOIN_TIMEOUT;
    for client in clients {
        while !client.thread.is_finished() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        if client.thread.is_finished() {
            let _ = client.thread.join();
            // Closes the instance and blocks until TDLib has released it.
            unsafe { td_json_client_destroy(client.handle.0) };
        } else {
            // Destroying a handle that is still being received on aborts
            // inside TDLib, so the instance is left alone instead.
            log::error!("A TDLib receiver thread did not stop; its client is not destroyed");
        }
    }
}

pub(crate) fn send(client_id: i32, request: String) {
    if crate::mock::is_installed() {
        crate::mock::send(client_id, &request);
        return;
    }
    let guard = CLIENTS.read().unwrap();
    let Some(client) = guard.get(&client_id) else {
        log::warn!("Dropping request sent to unknown client id {client_id}");
        return;
    };
    let cstring = CString::new(request).unwrap();
    unsafe { td_json_client_send(client.handle.0, cstring.as_ptr()) };
}
