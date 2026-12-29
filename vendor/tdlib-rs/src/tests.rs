//! Tests of the receive path, run against the mock.
//!
//! The mock, the update handler and the receiver thread are process-wide, so
//! every test that uses them holds `SERIAL`.
use crate::enums::{OptionValue, Update};
use crate::{Extra, extra_of, is_error, mock, tdjson};
use serde::Deserialize;
use serde_json::{Value, json};
use std::future::Future;
use std::pin::pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, Once};
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};

static SERIAL: Mutex<()> = Mutex::new(());
/// What the receiver thread handed over, in the order it did.
static LOG: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct ThreadWaker(thread::Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut context = Context::from_waker(&waker);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        assert!(Instant::now() < deadline, "no response from the mock");
        thread::park_timeout(Duration::from_millis(100));
    }
}

/// A response type that records, when it is decoded, where that happened.
#[derive(Debug)]
struct Probe {
    n: i64,
}

impl<'de> Deserialize<'de> for Probe {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Fields {
            n: i64,
        }
        let Fields { n } = Fields::deserialize(deserializer)?;
        LOG.lock().unwrap().push(format!(
            "response {n} on {}",
            thread::current().name().unwrap_or("?")
        ));
        Ok(Probe { n })
    }
}

fn option_update(n: i64) -> Value {
    json!({
        "@type": "updateOption",
        "name": "seq",
        "value": { "@type": "optionValueInteger", "value": n.to_string() },
    })
}

/// Installs the mock and a handler that logs updates; returns the guard that
/// keeps other tests out.
fn setup() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        mock::install(|_, request| match request["@type"].as_str() {
            // Answers with `n`, followed by the updates `n + 1` and `n + 2`.
            Some("probe") => {
                let n = request["n"].as_i64().unwrap();
                mock::Reply::new(json!({ "@type": "probe", "n": n }))
                    .with_updates(vec![option_update(n + 1), option_update(n + 2)])
            }
            Some("fail") => mock::Reply::error(404, "Not Found"),
            _ => mock::Reply::ok(),
        });
    });
    LOG.lock().unwrap().clear();
    crate::set_update_handler(|update, client_id| {
        let Update::Option(option) = update else {
            panic!("unexpected update {update:?}");
        };
        let OptionValue::Integer(value) = option.value else {
            panic!("unexpected option value {:?}", option.value);
        };
        LOG.lock().unwrap().push(format!(
            "update {} for {client_id} on {}",
            value.value,
            thread::current().name().unwrap_or("?")
        ));
    });
    guard
}

fn wait_for_log(len: usize) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let log = LOG.lock().unwrap().clone();
        if log.len() >= len {
            return log;
        }
        assert!(Instant::now() < deadline, "only got {log:?}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn extra_is_found_wherever_it_is() {
    // The layout TDLib writes.
    assert_eq!(
        extra_of(r#"{"@type":"ok","@extra":17}"#),
        Extra::Request(17)
    );
    assert_eq!(
        extra_of(r#"{"@type":"text","text":"a","@extra":4294967295}"#),
        Extra::Request(u32::MAX)
    );
    // Other layouts.
    assert_eq!(
        extra_of(r#"{"@extra":17,"@type":"ok"}"#),
        Extra::Request(17)
    );
    assert_eq!(
        extra_of(r#"{"@type":"ok", "@extra" : 17 }"#),
        Extra::Request(17)
    );
    // Not a request of this crate.
    assert_eq!(
        extra_of(r#"{"@type":"ok","@extra":"tdlib-rs-wake"}"#),
        Extra::Other
    );
    assert_eq!(
        extra_of(r#"{"@type":"ok","@extra":4294967296}"#),
        Extra::Other
    );
    // Updates, also ones that only mention the field.
    assert_eq!(extra_of(r#"{"@type":"updateOption"}"#), Extra::None);
    assert_eq!(
        extra_of(r#"{"@type":"text","text":",\"@extra\":17}"}"#),
        Extra::None
    );
    assert_eq!(
        extra_of(r#"{"@type":"a","b":{"@type":"c","@extra":17}}"#),
        Extra::None
    );
    assert_eq!(
        extra_of(r#"{"@type":"a","b":[{"@extra":17}],"c":17}"#),
        Extra::None
    );
}

#[test]
fn errors_are_told_from_results() {
    assert!(is_error(
        r#"{"@type":"error","code":404,"message":"Not Found","@extra":1}"#
    ));
    assert!(is_error(
        r#"{"@extra":1,"code":404,"message":"Not Found","@type":"error"}"#
    ));
    assert!(!is_error(r#"{"@type":"errorCode","@extra":1}"#));
    assert!(!is_error(r#"{"@type":"ok","@extra":1}"#));
    assert!(!is_error(
        r#"{"@extra":1,"text":{"@type":"error"},"@type":"ok"}"#
    ));
}

#[test]
fn responses_and_updates_keep_their_order() {
    let _guard = setup();
    let first = crate::create_client();
    let second = crate::create_client();

    let mut expected = Vec::new();
    for round in 0..200i64 {
        let n = round * 10;
        let client_id = if round % 2 == 0 { first } else { second };

        // An update that precedes the request, then the response and the two
        // updates behind it.
        mock::push_update(client_id, option_update(n));
        let probe: Probe = block_on(crate::send_request(
            client_id,
            json!({ "@type": "probe", "n": n }),
        ))
        .unwrap();
        assert_eq!(probe.n, n);

        expected.push(format!("update {n} for {client_id} on tdlib-receive-mock"));
        expected.push(format!("response {n} on tdlib-receive-mock"));
        for update in [n + 1, n + 2] {
            expected.push(format!(
                "update {update} for {client_id} on tdlib-receive-mock"
            ));
        }
    }

    // The log also shows that updates and responses were decoded on the
    // receiver thread, not on this one.
    assert_eq!(wait_for_log(expected.len()), expected);
    crate::shutdown();
}

#[test]
fn a_burst_is_delivered_in_order() {
    let _guard = setup();
    let client_id = crate::create_client();

    // Everything is sent before the first response is awaited, so the
    // receiver works through a backlog.
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let requests: Vec<_> = (0..300i64)
        .map(|round| {
            let n = round * 10;
            let mut request = Box::pin(crate::send_request::<Probe>(
                client_id,
                json!({ "@type": "probe", "n": n }),
            ));
            // The first poll sends the request; the mock queues the response
            // and its two updates at once, so the receiver may already have
            // answered.
            let ready = request.as_mut().poll(&mut Context::from_waker(&waker));
            mock::push_update(client_id, option_update(n + 3));
            (request, ready)
        })
        .collect();

    let mut expected = Vec::new();
    for (round, (request, ready)) in requests.into_iter().enumerate() {
        let n = round as i64 * 10;
        let probe = match ready {
            Poll::Ready(probe) => probe,
            Poll::Pending => block_on(request),
        };
        assert_eq!(probe.unwrap().n, n);

        expected.push(format!("response {n} on tdlib-receive-mock"));
        for update in [n + 1, n + 2, n + 3] {
            expected.push(format!(
                "update {update} for {client_id} on tdlib-receive-mock"
            ));
        }
    }

    assert_eq!(wait_for_log(expected.len()), expected);
    crate::shutdown();
}

#[test]
fn results_and_errors_are_typed() {
    let _guard = setup();
    let client_id = crate::create_client();

    assert_eq!(
        block_on(crate::functions::set_log_verbosity_level(1, client_id)),
        Ok(())
    );
    let error = crate::types::Error {
        code: 404,
        message: "Not Found".to_owned(),
    };
    assert_eq!(
        block_on(crate::send_request_unit(
            client_id,
            json!({ "@type": "fail" })
        )),
        Err(error.clone())
    );
    assert_eq!(
        block_on(crate::send_request::<Probe>(
            client_id,
            json!({ "@type": "fail" })
        ))
        .map(|probe| probe.n),
        Err(error)
    );
    crate::shutdown();
}

#[test]
fn updates_wait_for_the_first_handler() {
    let _guard = setup();
    // As at start-up: no handler yet.
    *crate::UPDATE_SINK.lock().unwrap() = crate::UpdateSink::Pending(Vec::new());
    crate::dispatch(&option_update(1).to_string(), 7);
    crate::dispatch(&option_update(2).to_string(), 7);

    let seen = Arc::new(Mutex::new(Vec::new()));
    crate::set_update_handler({
        let seen = seen.clone();
        move |update, client_id| seen.lock().unwrap().push((update, client_id))
    });
    crate::dispatch(&option_update(3).to_string(), 8);

    let seen: Vec<_> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|(update, client_id)| match update {
            Update::Option(option) => match &option.value {
                OptionValue::Integer(value) => (value.value, *client_id),
                other => panic!("unexpected option value {other:?}"),
            },
            other => panic!("unexpected update {other:?}"),
        })
        .collect();
    assert_eq!(seen, [(1, 7), (2, 7), (3, 8)]);
}

#[test]
fn an_idle_receiver_does_not_poll() {
    let _guard = setup();
    let client_id = crate::create_client();
    // A round trip, so the receiver has certainly started and gone back to
    // waiting.
    block_on(crate::send_request_unit(
        client_id,
        json!({ "@type": "ok" }),
    ))
    .unwrap();
    thread::sleep(Duration::from_millis(50));

    let before = mock::RECEIVE_CALLS.load(Ordering::Relaxed);
    thread::sleep(Duration::from_millis(300));
    let calls = mock::RECEIVE_CALLS.load(Ordering::Relaxed) - before;
    // The old loop made six calls in this time; the blocked one makes none.
    assert_eq!(calls, 0, "the idle receiver called receive {calls} times");

    crate::shutdown();
}

#[test]
fn shutdown_does_not_wait_for_the_receive_timeout() {
    let _guard = setup();
    for _ in 0..3 {
        let client_id = crate::create_client();
        block_on(crate::send_request_unit(
            client_id,
            json!({ "@type": "ok" }),
        ))
        .unwrap();
        // Let the receiver block again, for `RECEIVE_TIMEOUT` seconds.
        thread::sleep(Duration::from_millis(20));

        let started = Instant::now();
        crate::shutdown();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs_f64(tdjson::RECEIVE_TIMEOUT / 30.0),
            "shutdown took {elapsed:?}"
        );
        // And once more, with nothing running.
        crate::shutdown();
    }

    // A client created after a shutdown gets a receiver again.
    let client_id = crate::create_client();
    block_on(crate::send_request_unit(
        client_id,
        json!({ "@type": "ok" }),
    ))
    .unwrap();
    crate::shutdown();
}
