//! The receive path against the real TDLib, without a network: clients are
//! never given their parameters, so they stay in
//! `authorizationStateWaitTdlibParameters` and touch no files.
//!
//! This is what the mock cannot show: that a request makes a receiver thread
//! blocked inside TDLib return, in every state a client can be in when the
//! application quits, so `shutdown` does not wait for the receive timeout.
use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::mpsc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;
use std::time::{Duration, Instant};
use tdlib_rs::enums::{AuthorizationState, Update};
use tdlib_rs::functions;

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
        assert!(Instant::now() < deadline, "no response from TDLib");
        thread::park_timeout(Duration::from_millis(100));
    }
}

/// Waits until `client_id` has reported an authorization state that
/// `wanted` accepts. Updates of all clients are kept in `seen`, because they
/// arrive interleaved.
fn wait_for_state(
    updates: &mpsc::Receiver<(Update, i32)>,
    seen: &mut Vec<(Update, i32)>,
    client_id: i32,
    wanted: fn(&AuthorizationState) -> bool,
) {
    let reported = |seen: &[(Update, i32)]| {
        seen.iter().any(|(update, id)| {
            matches!(update, Update::AuthorizationState(state)
                if *id == client_id && wanted(&state.authorization_state))
        })
    };
    while !reported(seen) {
        seen.push(
            updates
                .recv_timeout(Duration::from_secs(10))
                .expect("no authorization state update from TDLib"),
        );
    }
}

#[test]
fn clients_answer_and_shut_down_promptly() {
    let (sender, updates) = mpsc::channel();
    tdlib_rs::set_update_handler(move |update, client_id| {
        _ = sender.send((update, client_id));
    });

    let mut seen = Vec::new();

    let live = tdlib_rs::create_client();
    let closed = tdlib_rs::create_client();
    let retired = tdlib_rs::create_client();
    for client_id in [live, closed, retired] {
        block_on(functions::set_log_verbosity_level(0, client_id)).unwrap();
        // A typed result, decoded on the receiver thread.
        let tdlib_rs::enums::OptionValue::String(version) =
            block_on(functions::get_option("version".to_owned(), client_id)).unwrap()
        else {
            panic!("the version option is not a string");
        };
        assert!(version.value.starts_with("1.8."), "{}", version.value);
        wait_for_state(&updates, &mut seen, client_id, |state| {
            matches!(state, AuthorizationState::WaitTdlibParameters)
        });
    }

    // A typed error.
    let error = block_on(functions::get_me(live)).unwrap_err();
    assert_ne!(error.code, 0);

    // A closed client still answers, so the wake-up request works on it too.
    block_on(functions::close(closed)).unwrap();
    wait_for_state(&updates, &mut seen, closed, |state| {
        matches!(state, AuthorizationState::Closed)
    });
    let error = block_on(functions::get_me(closed)).unwrap_err();
    assert_ne!(error.code, 0);

    // Retiring ends the thread of a client that is still open.
    tdlib_rs::destroy_client(retired);

    // All receivers are blocked in a 30 s receive by now.
    thread::sleep(Duration::from_millis(300));
    let started = Instant::now();
    tdlib_rs::shutdown();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(3),
        "shutdown took {elapsed:?}"
    );
}
