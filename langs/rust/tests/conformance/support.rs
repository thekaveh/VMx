//! Bounded waits and joins shared by the conformance tests.
//!
//! Each helper takes its bound as an argument, so a test keeps its own
//! constant. A joined worker's panic fails the test with the worker's own
//! panic message, as in [`super::bounded_wait`].

use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::bounded_wait::panic_message;

/// Polls `condition` every millisecond until it holds or `bound` passes, and
/// reports whether it held. It never panics, so a callback inside the library
/// can call it.
pub(super) fn eventually(bound: Duration, condition: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + bound;
    while !condition() {
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
    true
}

/// Polls `predicate` every millisecond and fails the test when it does not
/// hold within `bound`.
#[track_caller]
pub(super) fn wait_until(bound: Duration, mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + bound;
    while !predicate() {
        assert!(
            Instant::now() < deadline,
            "condition did not settle within {bound:?}"
        );
        thread::sleep(Duration::from_millis(1));
    }
}

/// Joins `handle`, failing instead of hanging when it does not return by
/// `deadline`. A worker panic fails the test with the worker's message.
#[track_caller]
pub(super) fn join_by<T>(handle: JoinHandle<T>, deadline: Instant, what: &str) -> T {
    while !handle.is_finished() {
        assert!(Instant::now() < deadline, "{what} did not return: deadlock");
        thread::sleep(Duration::from_millis(1));
    }
    match handle.join() {
        Ok(value) => value,
        Err(payload) => panic!("{what} panicked: {}", panic_message(payload.as_ref())),
    }
}

/// Joins `handle`, failing instead of hanging when it does not return within
/// `bound`.
#[track_caller]
pub(super) fn join_bounded<T>(handle: JoinHandle<T>, bound: Duration, what: &str) -> T {
    join_by(handle, Instant::now() + bound, what)
}

#[cfg(test)]
mod tests {
    use super::{eventually, join_bounded, panic_message};
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn a_worker_panic_fails_the_join_with_the_worker_message() {
        let worker = thread::spawn(|| panic!("the worker broke"));
        let payload = catch_unwind(AssertUnwindSafe(|| {
            join_bounded(worker, Duration::from_secs(5), "the worker")
        }))
        .expect_err("the join did not fail");
        let message = panic_message(payload.as_ref());
        assert!(
            message.contains("the worker panicked: the worker broke"),
            "unexpected message: {message}"
        );
    }

    #[test]
    fn eventually_reports_a_condition_that_never_holds() {
        assert!(!eventually(Duration::from_millis(20), || false));
        assert!(eventually(Duration::from_millis(20), || true));
    }
}
