//! COL-094 and COL-102 — a failed token-page fetch changes nothing and reaches
//! the caller: the command's error route, the join result, or the blocking
//! call's `Err`, also when a later run superseded it. A panicking loader
//! resumes on the blocking caller (spec 21 §6.2).

use super::support::eventually;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};
use vmx::{
    AsyncRelayCommand, Subscription, TokenPagedComposition, ValueSubscription, VmxError, VmxResult,
};

type Pager = TokenPagedComposition<i32, usize>;

fn offline() -> VmxError {
    VmxError::Other("offline".to_string())
}

/// A pager whose first fetch loads `[1]` with token 1. Its next fetch loads
/// `[2]` with no token. Setting the returned flag makes the next fetch fail.
fn pager_failing_on_demand() -> (Pager, Arc<AtomicBool>) {
    let fail = Arc::new(AtomicBool::new(false));
    let calls = AtomicUsize::new(0);
    let pages = Pager::with_loader(None, {
        let fail = fail.clone();
        move |_token| {
            if fail.swap(false, Ordering::SeqCst) {
                return Err(offline());
            }
            match calls.fetch_add(1, Ordering::SeqCst) {
                0 => Ok((vec![1], Some(1))),
                _ => Ok((vec![2], None)),
            }
        }
    });
    (pages, fail)
}

/// Counts the messages that `pages` publishes on its hub from now on. Keep the
/// returned subscription alive for the count to hold.
fn count_hub_messages(pages: &Pager) -> (Arc<AtomicUsize>, Subscription) {
    let count = Arc::new(AtomicUsize::new(0));
    let sink = count.clone();
    let subscription = pages.hub().subscribe(move |_message| {
        sink.fetch_add(1, Ordering::SeqCst);
    });
    (count, subscription)
}

/// Records each error that `command` sends to its `error_stream()`. Keep the
/// returned subscription alive for the record to hold.
fn record_errors(command: &AsyncRelayCommand) -> (Arc<Mutex<Vec<VmxError>>>, ValueSubscription) {
    let errors = Arc::new(Mutex::new(Vec::new()));
    let sink = errors.clone();
    let subscription = command
        .error_stream()
        .subscribe(move |error| sink.lock().unwrap().push(error));
    (errors, subscription)
}

/// The loaded prefix that a failed fetch must leave in place.
fn assert_loaded_prefix_unchanged(pages: &Pager) {
    assert_eq!(pages.items(), vec![1]);
    assert_eq!(pages.current_token(), Some(1));
    assert!(pages.has_more());
}

/// COL-094 — a failed load through `execute()` changes nothing and sends its error to `error_stream()` once
#[test]
fn failed_load_through_execute_changes_nothing_and_reports_once() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    let (errors, _errors_subscription) = record_errors(&pages.load_more_command());
    fail.store(true, Ordering::SeqCst);

    pages.load_more_command().execute();

    assert!(
        eventually(Duration::from_secs(5), || !errors
            .lock()
            .unwrap()
            .is_empty()),
        "the failed load reached error_stream()"
    );
    thread::sleep(Duration::from_millis(50));
    assert_eq!(*errors.lock().unwrap(), vec![offline()]);
    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

/// COL-094 — a failed refresh through `execute()` changes nothing and sends its error to `error_stream()` once
#[test]
fn failed_refresh_through_execute_changes_nothing_and_reports_once() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    let (errors, _errors_subscription) = record_errors(&pages.refresh_command());
    fail.store(true, Ordering::SeqCst);

    pages.refresh_command().execute();

    assert!(
        eventually(Duration::from_secs(5), || !errors
            .lock()
            .unwrap()
            .is_empty()),
        "the failed refresh reached error_stream()"
    );
    thread::sleep(Duration::from_millis(50));
    assert_eq!(*errors.lock().unwrap(), vec![offline()]);
    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

/// COL-094 — a failed load through `execute_async()` joins its error, changes nothing, and sends nothing to `error_stream()`
#[test]
fn failed_load_through_execute_async_joins_the_error() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    let (errors, _errors_subscription) = record_errors(&pages.load_more_command());
    fail.store(true, Ordering::SeqCst);

    let outcome = pages.load_more_command().execute_async().join();

    assert_eq!(outcome.expect("the join does not panic"), Err(offline()));
    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
    assert!(errors.lock().unwrap().is_empty());
}

/// COL-094 — a failed refresh through `execute_async()` joins its error, changes nothing, and sends nothing to `error_stream()`
#[test]
fn failed_refresh_through_execute_async_joins_the_error() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    let (errors, _errors_subscription) = record_errors(&pages.refresh_command());
    fail.store(true, Ordering::SeqCst);

    let outcome = pages.refresh_command().execute_async().join();

    assert_eq!(outcome.expect("the join does not panic"), Err(offline()));
    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
    assert!(errors.lock().unwrap().is_empty());
}

/// COL-094 — a failed `load_more(loader)` returns its error, changes nothing, and publishes nothing
#[test]
fn failed_load_more_returns_its_error_and_changes_nothing() {
    let (pages, _fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);

    let outcome = pages.load_more(|_token| Err(offline()));

    assert_eq!(outcome, Err(offline()));
    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

/// COL-094 — a failed `load_next()` returns its error, changes nothing, and publishes nothing
#[test]
fn failed_load_next_returns_its_error_and_changes_nothing() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    fail.store(true, Ordering::SeqCst);

    assert_eq!(pages.load_next(), Err(offline()));

    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

/// COL-094 — a failed `refresh()` returns its error, changes nothing, and publishes nothing
#[test]
fn failed_refresh_returns_its_error_and_changes_nothing() {
    let (pages, fail) = pager_failing_on_demand();
    pages.load_next().unwrap();
    let (messages, _hub) = count_hub_messages(&pages);
    fail.store(true, Ordering::SeqCst);

    assert_eq!(pages.refresh(), Err(offline()));

    assert_loaded_prefix_unchanged(&pages);
    assert_eq!(messages.load(Ordering::SeqCst), 0);
}

/// COL-094 — a panicking loader resumes on the caller of `refresh()` and of `load_next()`
#[test]
fn panicking_loader_resumes_on_the_refresh_and_load_next_callers() {
    let pages = Pager::with_loader(None, |_token| -> VmxResult<(Vec<i32>, Option<usize>)> {
        panic!("offline")
    });

    let refresh = catch_unwind(AssertUnwindSafe(|| pages.refresh()));
    let payload = refresh.expect_err("refresh() resumed the loader's panic");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"offline"));

    let load = catch_unwind(AssertUnwindSafe(|| pages.load_next()));
    let payload = load.expect_err("load_next() resumed the loader's panic");
    assert_eq!(payload.downcast_ref::<&str>(), Some(&"offline"));

    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
}

/// COL-094 — `Err(VmxError::Cancelled)` from a loader is a failed fetch that publishes nothing on `error_stream()`
#[test]
fn cancelled_loader_error_publishes_nothing_through_execute() {
    let pages = Pager::with_loader(None, |_token| Err(VmxError::Cancelled));
    let (errors, _errors_subscription) = record_errors(&pages.load_more_command());

    pages.load_more_command().execute();
    assert!(
        eventually(Duration::from_secs(5), || !pages
            .load_more_command()
            .is_executing()),
        "the cancelled load finished"
    );
    thread::sleep(Duration::from_millis(50));

    assert!(errors.lock().unwrap().is_empty());
    assert!(pages.items().is_empty());
    assert_eq!(pages.current_token(), None);
    let outcome = pages.load_more_command().execute_async().join();
    assert_eq!(
        outcome.expect("the join does not panic"),
        Err(VmxError::Cancelled)
    );
}

/// Starts a load that blocks in its loader, runs `failing` while that load is
/// in flight, and then releases the load. The failed operation supersedes the
/// load, so the load's page commits nothing, and a later load commits `[3]`.
fn failure_supersedes_the_load_in_flight(
    failing: impl FnOnce(&Pager, &AtomicBool) -> VmxResult<()>,
) {
    let fail = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let pages = Pager::with_loader(None, {
        let (fail, calls) = (fail.clone(), calls.clone());
        move |_token| {
            if fail.swap(false, Ordering::SeqCst) {
                return Err(offline());
            }
            match calls.fetch_add(1, Ordering::SeqCst) {
                0 => Ok((vec![1], Some(1))),
                1 => {
                    started_tx.send(()).unwrap();
                    release_rx.lock().unwrap().recv().unwrap();
                    Ok((vec![2], None))
                }
                _ => Ok((vec![3], None)),
            }
        }
    });
    pages.load_next().unwrap();
    let loading = pages.clone();
    let in_flight = thread::spawn(move || loading.load_next());
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the in-flight load reached its loader");

    assert_eq!(failing(&pages, &fail), Err(offline()));
    release_tx.send(()).unwrap();
    in_flight.join().unwrap().unwrap();

    assert_eq!(pages.items(), vec![1]);
    assert_eq!(pages.current_token(), Some(1));
    pages.load_next().unwrap();
    assert_eq!(pages.items(), vec![1, 3]);
    assert_eq!(pages.current_token(), None);
}

/// COL-094 — a failed load supersedes an older operation in flight, which commits nothing, and a later load commits
#[test]
fn failed_load_supersedes_an_operation_in_flight_and_a_later_load_commits() {
    failure_supersedes_the_load_in_flight(|pages, _fail| pages.load_more(|_token| Err(offline())));
}

/// COL-094 — a failed refresh supersedes an older operation in flight, which commits nothing, and a later load commits
#[test]
fn failed_refresh_supersedes_an_operation_in_flight_and_a_later_load_commits() {
    failure_supersedes_the_load_in_flight(|pages, fail| {
        fail.store(true, Ordering::SeqCst);
        pages.refresh()
    });
}

/// COL-102 — a superseded load or refresh that fails reaches its own command
#[test]
fn failed_superseded_run_reaches_its_own_command() {
    let load: fn(&Pager) -> AsyncRelayCommand = Pager::load_more_command;
    let refresh: fn(&Pager) -> AsyncRelayCommand = Pager::refresh_command;
    for (older, newer, items, token) in [
        (load, refresh, vec![7], Some(7)),
        (refresh, load, vec![1, 2], Some(2)),
    ] {
        let calls = AtomicUsize::new(0);
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let release_rx = Mutex::new(release_rx);
        // The first fetch waits and then fails. The next one succeeds at once.
        let pages = Pager::with_loader(None, move |token| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                started_tx.send(()).unwrap();
                release_rx.lock().unwrap().recv().unwrap();
                return Err(offline());
            }
            Ok(match token {
                None => (vec![7], Some(7)),
                Some(_) => (vec![2], Some(2)),
            })
        });
        pages.restore(vec![1], Some(1));
        let (older, newer) = (older(&pages), newer(&pages));
        let (errors, _errors_subscription) = record_errors(&older);
        let (newer_errors, _newer_errors_subscription) = record_errors(&newer);
        older.execute();
        started_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the older run reached its loader");
        newer.execute_async().join().unwrap().unwrap();
        // VMx does not cancel the superseded run.
        assert!(older.is_executing());
        let (messages, _hub) = count_hub_messages(&pages);

        release_tx.send(()).unwrap();
        assert!(
            eventually(Duration::from_secs(5), || !older.is_executing()
                && !errors.lock().unwrap().is_empty()),
            "the superseded run reached error_stream()"
        );
        thread::sleep(Duration::from_millis(50));

        assert_eq!(*errors.lock().unwrap(), vec![offline()]);
        assert!(newer_errors.lock().unwrap().is_empty());
        assert_eq!(pages.items(), items);
        assert_eq!(pages.current_token(), token);
        assert!(pages.has_more());
        assert_eq!(messages.load(Ordering::SeqCst), 0);
    }
}
