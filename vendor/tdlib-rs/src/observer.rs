// Copyright 2020 - developers of the `grammers` project.
// Copyright 2021 - developers of the `tdlib-rs` project.
// Copyright 2024 - developers of the `tgt` project.
//
// Licensed under the Apache License, Version 2.0 <LICENSE-APACHE or
// https://www.apache.org/licenses/LICENSE-2.0> or the MIT license
// <LICENSE-MIT or https://opensource.org/licenses/MIT>, at your
// option. This file may not be copied, modified, or distributed
// except according to those terms.
use futures_channel::oneshot;
use std::collections::HashMap;
use std::sync::Mutex;

/// Decodes the text of one response and hands the result to whoever waits
/// for it. Runs on the receiver thread.
type Responder = Box<dyn FnOnce(&str) + Send>;

pub(super) struct Observer {
    requests: Mutex<HashMap<u32, Responder>>,
}

impl Observer {
    pub fn new() -> Self {
        Observer {
            requests: Mutex::default(),
        }
    }

    /// Registers the request `extra`. Its response is passed through `decode`
    /// on the receiver thread; the returned receiver yields the result.
    pub fn subscribe<T: Send + 'static>(
        &self,
        extra: u32,
        decode: fn(&str) -> T,
    ) -> oneshot::Receiver<T> {
        let (sender, receiver) = oneshot::channel();
        let responder: Responder = Box::new(move |text| {
            // Nobody waits any more: do not decode for nothing.
            if sender.is_canceled() || sender.send(decode(text)).is_err() {
                log::warn!("Got a response of an unaccessible request");
            }
        });
        self.requests.lock().unwrap().insert(extra, responder);
        receiver
    }

    pub fn notify(&self, extra: u32, response: &str) {
        // Taken out first, so that decoding does not hold the lock.
        let responder = self.requests.lock().unwrap().remove(&extra);
        match responder {
            Some(responder) => responder(response),
            None => log::warn!("Got a response of an unknown request"),
        }
    }
}
