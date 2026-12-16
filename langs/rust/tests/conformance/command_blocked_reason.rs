//! Blocked reasons beside `CanExecute` (spec `04-commands.md` §5.1, ADR-0330).
//!
//! Integration tests compile as an external crate, so this one uses only the
//! public `vmx::` surface.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use vmx::{AsyncRelayCommand, RelayCommand, RelayCommandOf};

/// CMD-027 — a reason function gates CanExecute and reports the reason
#[test]
fn blocked_reason_gates_can_execute_and_reports_the_reason() {
    let reason = Arc::new(Mutex::new(Some("busy".to_string())));
    let runs = Arc::new(AtomicUsize::new(0));
    let command = RelayCommand::new({
        let runs = Arc::clone(&runs);
        move || {
            runs.fetch_add(1, Ordering::SeqCst);
        }
    })
    .with_blocked_reason({
        let reason = Arc::clone(&reason);
        move || reason.lock().unwrap().clone()
    });
    let notified = Arc::new(AtomicUsize::new(0));
    let _subscription = command.can_execute_changed().subscribe({
        let notified = Arc::clone(&notified);
        move |_| {
            notified.fetch_add(1, Ordering::SeqCst);
        }
    });

    assert!(!command.can_execute());
    assert_eq!(command.blocked_reason().as_deref(), Some("busy"));
    command.execute();
    assert_eq!(runs.load(Ordering::SeqCst), 0, "the reason blocks the task");

    *reason.lock().unwrap() = None;
    command.raise_can_execute_changed();
    assert_eq!(notified.load(Ordering::SeqCst), 1, "one notification");
    assert!(command.can_execute());
    assert_eq!(command.blocked_reason(), None);
    command.execute();
    assert_eq!(runs.load(Ordering::SeqCst), 1);

    let predicate_only = RelayCommand::noop()
        .with_can_execute(|| false)
        .with_blocked_reason(|| None);
    assert!(!predicate_only.can_execute());
    assert_eq!(predicate_only.blocked_reason(), None);
}

/// CMD-027 — the parameterized form passes the parameter to the reason function
#[test]
fn parameterized_blocked_reason_receives_the_parameter() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let command = RelayCommandOf::new({
        let received = Arc::clone(&received);
        move |amount: i32| received.lock().unwrap().push(amount)
    })
    .with_blocked_reason(|amount| (*amount > 10).then(|| "Not enough credits".to_string()));

    assert!(!command.can_execute(&20));
    assert_eq!(
        command.blocked_reason(&20).as_deref(),
        Some("Not enough credits")
    );
    assert!(command.can_execute(&5));
    assert_eq!(command.blocked_reason(&5), None);

    command.execute(20);
    command.execute(5);
    assert_eq!(
        *received.lock().unwrap(),
        [5],
        "only the admitted parameter runs"
    );
}

/// CMD-028 — disposed commands report no reason and do not call the function
#[test]
fn disposed_commands_report_no_reason_and_skip_the_function() {
    let calls = Arc::new(AtomicUsize::new(0));
    let relay = RelayCommand::noop().with_blocked_reason({
        let calls = Arc::clone(&calls);
        move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Some("busy".to_string())
        }
    });
    assert_eq!(relay.blocked_reason().as_deref(), Some("busy"));

    relay.dispose();
    let calls_before = calls.load(Ordering::SeqCst);
    assert_eq!(relay.blocked_reason(), None);
    assert!(!relay.can_execute());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        calls_before,
        "a disposed command does not call the reason function"
    );

    let parameterized =
        RelayCommandOf::<i32>::noop().with_blocked_reason(|_| Some("busy".to_string()));
    parameterized.dispose();
    assert_eq!(parameterized.blocked_reason(&1), None);
}

/// CMD-028 — an in-flight async command reports no reason, and the text after completion
#[test]
fn in_flight_async_command_reports_no_reason() {
    // The reason function reports nothing until the task is waiting for its
    // release: a reason before the start would refuse admission, and the task
    // would never run. The task sets the flag itself, before it signals start.
    let busy = Arc::new(AtomicBool::new(false));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let body_busy = Arc::clone(&busy);
    let body_gate = Arc::clone(&gate);
    let command = AsyncRelayCommand::new(move |_token| {
        body_busy.store(true, Ordering::SeqCst);
        let _ = started_tx.lock().unwrap().send(());
        let (lock, released) = &*body_gate;
        let mut done = lock.lock().unwrap();
        while !*done {
            done = released.wait(done).unwrap();
        }
        Ok(())
    })
    .with_blocked_reason({
        let busy = Arc::clone(&busy);
        move || busy.load(Ordering::SeqCst).then(|| "busy".to_string())
    });

    drop(command.execute_async());
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the body must start");
    assert!(command.is_executing(), "the execution is in flight");
    assert!(
        busy.load(Ordering::SeqCst),
        "the reason function reports text while the task waits"
    );
    assert_eq!(
        command.blocked_reason(),
        None,
        "an in-flight command reports no reason while its function returns text"
    );

    {
        let (lock, released) = &*gate;
        *lock.lock().unwrap() = true;
        released.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while command.is_executing() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!command.is_executing(), "the body has ended");
    assert_eq!(
        command.blocked_reason().as_deref(),
        Some("busy"),
        "after completion the function's text is reported"
    );
}
