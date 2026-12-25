use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::{Duration, Instant};
use vmx::{
    AsyncRelayCommand, CancellationToken, CommandOf, CompositeCommand, DecoratorCommand, Message,
    MessageHub, MessageStream, RelayCommand, RelayCommandOf, VmxError, VmxResult, NO_PREDICATE,
};

use super::bounded_wait::within_timeout;

#[derive(serde::Deserialize)]
struct CommandFixture {
    cases: Vec<CommandCase>,
}

#[derive(serde::Deserialize)]
struct CommandCase {
    id: String,
    predicate: Option<bool>,
    task: Option<String>,
    trigger_emits: bool,
    can_execute: bool,
    execute_invokes_task: bool,
    can_execute_changed_fires: bool,
}

/// CMD-001 — execute invokes the configured task
#[test]
fn relay_command_execute_invokes_task() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = calls.clone();
    let command = RelayCommand::new(move || {
        calls_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.execute();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// CMD-002 — can_execute with no predicate returns true
#[test]
fn relay_command_without_predicate_can_execute() {
    assert!(RelayCommand::noop().can_execute());
}

/// CMD-003 — can_execute returns the predicate result
#[test]
fn relay_command_can_execute_returns_predicate_result() {
    assert!(!RelayCommand::noop()
        .with_can_execute(|| false)
        .can_execute());
}

/// CMD-024 — a panicking predicate makes can_execute return false
#[test]
fn command_predicate_panics_map_to_not_executable() {
    let relay = RelayCommand::noop().with_can_execute(|| panic!("relay predicate"));
    let parameterized =
        RelayCommandOf::<i32>::noop().with_can_execute(|_| panic!("parameterized predicate"));
    let asynchronous = AsyncRelayCommand::noop().with_can_execute(|| panic!("async predicate"));
    let decorated = RelayCommand::noop().wrap_with(
        Some(|| panic!("decorator predicate")),
        None::<fn()>,
        None::<fn()>,
    );

    assert!(!relay.can_execute());
    assert!(!parameterized.can_execute(&1));
    assert!(!asynchronous.can_execute());
    assert!(!decorated.can_execute());
}

/// CMD-004 — Trigger emission fires CanExecuteChanged
#[test]
fn relay_command_trigger_can_execute_changed_fires() {
    let trigger = MessageHub::new();
    let command = RelayCommand::builder()
        .action(|| {})
        .trigger(trigger.clone())
        .build();
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger".into(),
        name: "unit".to_string(),
    });

    assert_eq!(fired.load(Ordering::SeqCst), 1);
}

/// CMD-005 — Parameterized variant passes parameter
#[test]
fn relay_command_of_passes_parameter() {
    let values = Arc::new(Mutex::new(Vec::new()));
    let values_clone = values.clone();
    let command = RelayCommandOf::new(move |value: i32| {
        values_clone.lock().unwrap().push(value);
    });

    command.execute(42);

    assert_eq!(*values.lock().unwrap(), vec![42]);
}

#[test]
fn relay_command_of_builder_runs_task_and_predicate() {
    let values = Arc::new(Mutex::new(Vec::new()));
    let sink = values.clone();
    let command = RelayCommandOf::<i32>::builder()
        .task(move |value| sink.lock().unwrap().push(value))
        .predicate(|value: &i32| *value > 0)
        .build();

    command.execute(1);
    command.execute(-1);
    assert_eq!(*values.lock().unwrap(), vec![1]);

    let without_task = RelayCommandOf::<i32>::builder().build();
    without_task.execute(1);
    assert!(without_task.can_execute(&5));
}

#[test]
fn relay_command_of_trigger_raises_once() {
    let trigger = MessageHub::new();
    let command = RelayCommandOf::<i32>::builder()
        .trigger(trigger.clone())
        .build();
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = notifications.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "changed".to_string(),
    });

    assert_eq!(notifications.load(Ordering::SeqCst), 1);
}

#[test]
fn relay_command_of_keeps_every_trigger() {
    let first = MessageHub::new();
    let second = MessageHub::new();
    let command = RelayCommandOf::<i32>::builder()
        .trigger(first.clone())
        .trigger(second.clone())
        .build();
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = notifications.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });
    let changed = || Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "changed".to_string(),
    };

    first.send(changed());
    second.send(changed());

    assert_eq!(notifications.load(Ordering::SeqCst), 2);
}

#[test]
fn command_of_trait_exposes_the_change_hub() {
    let command = RelayCommandOf::new(|_: i32| {});
    let dyn_command: &dyn CommandOf<i32> = &command;
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = notifications.clone();
    let _subscription = dyn_command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    command.raise_can_execute_changed();

    assert_eq!(notifications.load(Ordering::SeqCst), 1);
}

/// CMD-006 — execute with null task is a no-op
#[test]
fn relay_command_without_task_is_noop() {
    RelayCommand::noop().execute();
}

/// CMD-007 — Command truth-table matches fixture
#[test]
fn relay_command_matches_truth_table_fixture() {
    let fixture: CommandFixture =
        serde_json::from_str(include_str!("../../src/fixtures/command-truthtable.json")).unwrap();
    assert!(
        !fixture.cases.is_empty(),
        "command truth-table fixture must contain at least one case"
    );
    for case in fixture.cases {
        assert!(
            case.task.as_deref().is_none_or(|task| task == "noop"),
            "{}",
            case.id
        );
        let calls = Arc::new(AtomicUsize::new(0));
        let observed_calls = calls.clone();
        // Every row gets a real builder trigger; only `trigger_emits` rows emit on it.
        let trigger = MessageHub::new();
        let mut builder = RelayCommand::builder().trigger(trigger.clone());
        if case.task.is_some() {
            builder = builder.action(move || {
                observed_calls.fetch_add(1, Ordering::SeqCst);
            });
        }
        if let Some(predicate) = case.predicate {
            builder = builder.can_execute(move || predicate);
        }
        let command = builder.build();
        let events = Arc::new(AtomicUsize::new(0));
        let observed_events = events.clone();
        let _subscription = command.can_execute_changed().subscribe(move |_| {
            observed_events.fetch_add(1, Ordering::SeqCst);
        });
        if case.trigger_emits {
            trigger.send(Message::Custom {
                sender_id: 0,
                sender_name: "fixture".into(),
                name: "trigger".to_string(),
            });
        }
        assert_eq!(command.can_execute(), case.can_execute, "{}", case.id);
        command.execute();
        assert_eq!(
            calls.load(Ordering::SeqCst) > 0,
            case.execute_invokes_task,
            "{}",
            case.id
        );
        assert_eq!(
            events.load(Ordering::SeqCst) > 0,
            case.can_execute_changed_fires,
            "{}",
            case.id
        );
    }
}

/// CMD-014 — imperative raise emits once without evaluating delegates
#[test]
fn imperative_raise_emits_once_without_evaluating_delegates() {
    let predicate_calls = Arc::new(AtomicUsize::new(0));
    let predicate_calls_clone = predicate_calls.clone();
    let task_calls = Arc::new(AtomicUsize::new(0));
    let task_calls_clone = task_calls.clone();
    let command = RelayCommand::new(move || {
        task_calls_clone.fetch_add(1, Ordering::SeqCst);
    })
    .with_can_execute(move || {
        predicate_calls_clone.fetch_add(1, Ordering::SeqCst);
        true
    });
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.raise_can_execute_changed();

    assert_eq!(fired.load(Ordering::SeqCst), 1);
    assert_eq!(predicate_calls.load(Ordering::SeqCst), 0);
    assert_eq!(task_calls.load(Ordering::SeqCst), 0);
}

/// CMD-015 — repeated imperative and trigger notifications are additive
#[test]
fn repeated_imperative_and_trigger_notifications_are_additive() {
    let trigger = MessageHub::new();
    let command = RelayCommand::builder().trigger(trigger.clone()).build();
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.raise_can_execute_changed();
    command.raise_can_execute_changed();
    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger".into(),
        name: "trigger".to_string(),
    });

    assert_eq!(fired.load(Ordering::SeqCst), 3);
}

/// CMD-016 — imperative raise after disposal is a no-op
#[test]
fn imperative_raise_after_disposal_is_noop() {
    let relay = RelayCommand::noop();
    let parameterized = RelayCommandOf::<i32>::noop();
    let async_command = AsyncRelayCommand::noop();
    // Disposal disposes each eligibility hub, and a disposed hub delivers no
    // later message. So the closed channel alone keeps a later raise from
    // reaching these subscribers, with or without the disposed check.
    // `raise_from_final_disposal_notification_publishes_nothing_more`
    // observes the check itself.
    let fired = Arc::new(AtomicUsize::new(0));
    let subscriptions = [
        relay.can_execute_changed(),
        parameterized.can_execute_changed(),
        async_command.can_execute_changed(),
    ]
    .into_iter()
    .map(|hub| {
        let fired = fired.clone();
        hub.subscribe(move |_| {
            fired.fetch_add(1, Ordering::SeqCst);
        })
    })
    .collect::<Vec<_>>();
    relay.dispose();
    parameterized.dispose();
    async_command.dispose();
    // Disposal itself may emit one final notification; count only later raises.
    fired.store(0, Ordering::SeqCst);

    relay.raise_can_execute_changed();
    parameterized.raise_can_execute_changed();
    async_command.raise_can_execute_changed();

    assert_eq!(fired.load(Ordering::SeqCst), 0);
    drop(subscriptions);
}

/// Counts the notifications of `hub` and raises once from the first one.
fn raise_once_from_first_notification(
    hub: &MessageStream,
    raise: impl Fn() + Send + Sync + 'static,
) -> (Arc<AtomicUsize>, vmx::Subscription) {
    let fired = Arc::new(AtomicUsize::new(0));
    let counter = fired.clone();
    let subscription = hub.subscribe(move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            raise();
        }
    });
    (fired, subscription)
}

#[test]
fn raise_from_final_disposal_notification_publishes_nothing_more() {
    // `RelayCommand` and `RelayCommandOf` set the disposed flag, publish one
    // final notification, then dispose the hub. A raise from that
    // notification reaches the open hub, so only the disposed check drops it
    // (#1341). `AsyncRelayCommand` publishes no final notification.
    let relay = RelayCommand::noop();
    let raiser = relay.clone();
    let (relay_fired, relay_subscription) =
        raise_once_from_first_notification(&relay.can_execute_changed(), move || {
            raiser.raise_can_execute_changed()
        });
    relay.dispose();
    assert_eq!(relay_fired.load(Ordering::SeqCst), 1);
    drop(relay_subscription);

    let parameterized = RelayCommandOf::<i32>::noop();
    let raiser = parameterized.clone();
    let (parameterized_fired, parameterized_subscription) =
        raise_once_from_first_notification(&parameterized.can_execute_changed(), move || {
            raiser.raise_can_execute_changed()
        });
    parameterized.dispose();
    assert_eq!(parameterized_fired.load(Ordering::SeqCst), 1);
    drop(parameterized_subscription);
}

#[test]
fn relay_disposal_emits_one_final_can_execute_notification() {
    let relay = RelayCommand::noop();
    let parameterized = RelayCommandOf::<i32>::noop();
    let relay_events = Arc::new(Mutex::new(Vec::new()));
    let parameterized_events = Arc::new(Mutex::new(Vec::new()));
    let relay_values = relay_events.clone();
    let relay_completion = relay_events.clone();
    let parameterized_values = parameterized_events.clone();
    let parameterized_completion = parameterized_events.clone();
    let _relay_subscription = relay.can_execute_changed().subscribe_with_completion(
        move |_| relay_values.lock().unwrap().push("value"),
        move || relay_completion.lock().unwrap().push("completion"),
    );
    let _parameterized_subscription = parameterized
        .can_execute_changed()
        .subscribe_with_completion(
            move |_| parameterized_values.lock().unwrap().push("value"),
            move || {
                parameterized_completion.lock().unwrap().push("completion");
            },
        );

    relay.dispose();
    parameterized.dispose();
    relay.dispose();
    parameterized.dispose();

    assert_eq!(*relay_events.lock().unwrap(), vec!["value", "completion"]);
    assert_eq!(
        *parameterized_events.lock().unwrap(),
        vec!["value", "completion"]
    );
}

/// CMD-017 — parameterized imperative raise emits exactly once
#[test]
fn parameterized_imperative_raise_emits_once() {
    let command = RelayCommandOf::<i32>::noop();
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.raise_can_execute_changed();

    assert_eq!(fired.load(Ordering::SeqCst), 1);
}

/// CMD-018 — async imperative raise while idle emits exactly once and starts no execution
#[test]
fn async_imperative_raise_while_idle_emits_once() {
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_in_task = runs.clone();
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let command = AsyncRelayCommand::new(move |_token| {
        runs_in_task.fetch_add(1, Ordering::SeqCst);
        let _ = started_tx.send(());
        Ok(())
    });
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.raise_can_execute_changed();

    assert_eq!(fired.load(Ordering::SeqCst), 1);
    // Bounded wait: a start that the raise would schedule has time to run.
    assert!(matches!(
        started_rx.recv_timeout(Duration::from_millis(200)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

#[test]
fn taskless_async_command_execution_is_a_noop() {
    let command = AsyncRelayCommand::noop();
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.execute();
    command.execute_async().join().unwrap().unwrap();

    assert!(!command.is_executing());
    assert_eq!(fired.load(Ordering::SeqCst), 0);
}

/// CMD-019 — async imperative raise while in flight is additive with state flips
#[test]
fn async_imperative_raise_while_in_flight_is_additive() {
    let release = Arc::new(AtomicBool::new(false));
    let release_clone = release.clone();
    let command = AsyncRelayCommand::new(move |_| {
        while !release_clone.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        Ok(())
    });
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    let run = command.execute_async();
    while !command.is_executing() {
        std::thread::yield_now();
    }
    assert_eq!(fired.load(Ordering::SeqCst), 1);
    command.raise_can_execute_changed();
    assert_eq!(fired.load(Ordering::SeqCst), 2);
    release.store(true, Ordering::SeqCst);
    run.join().unwrap().unwrap();

    assert_eq!(fired.load(Ordering::SeqCst), 3);
}

/// CMD-020 — a fire-and-forget fault reaches `errors` after the completion notification
#[test]
fn fire_and_forget_fault_reaches_errors_after_the_completion_notification() {
    #[derive(Debug, PartialEq)]
    enum Entry {
        Change,
        Error(VmxError, bool),
    }
    let log = Arc::new(Mutex::new(Vec::new()));
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("task failed".into())));
    let _changes = command.can_execute_changed().subscribe({
        let log = log.clone();
        move |_| log.lock().unwrap().push(Entry::Change)
    });
    let (delivered, deliveries) = mpsc::channel();
    let _errors = command.error_stream().subscribe({
        let log = log.clone();
        let command = command.clone();
        move |error| {
            log.lock()
                .unwrap()
                .push(Entry::Error(error, command.is_executing()));
            let _ = delivered.send(());
        }
    });

    command.execute();

    deliveries
        .recv_timeout(Duration::from_secs(5))
        .expect("the fault reached the error stream");
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            Entry::Change,
            Entry::Change,
            Entry::Error(VmxError::Other("task failed".into()), false),
        ]
    );
}

#[test]
fn async_predicate_cannot_reentrantly_admit_a_second_execution() {
    let calls = Arc::new(AtomicUsize::new(0));
    let holder = Arc::new(Mutex::new(None::<AsyncRelayCommand>));
    let reentered = Arc::new(AtomicBool::new(false));
    let command = AsyncRelayCommand::builder()
        .task({
            let calls = calls.clone();
            move |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .predicate({
            let holder = holder.clone();
            let reentered = reentered.clone();
            move || {
                if !reentered.swap(true, Ordering::SeqCst) {
                    let nested = holder.lock().unwrap().as_ref().unwrap().execute_async();
                    nested.join().unwrap().unwrap();
                }
                true
            }
        })
        .build();
    *holder.lock().unwrap() = Some(command.clone());

    command.execute_async().join().unwrap().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn relay_predicate_can_dispose_its_command_without_deadlock() {
    let holder = Arc::new(Mutex::new(None::<RelayCommand>));
    let command = RelayCommand::noop().with_can_execute({
        let holder = holder.clone();
        move || {
            let command = holder.lock().unwrap().as_ref().unwrap().clone();
            command.dispose();
            true
        }
    });
    *holder.lock().unwrap() = Some(command.clone());
    let (sender, receiver) = mpsc::channel();

    std::thread::spawn(move || sender.send(command.can_execute()).unwrap());

    assert!(!receiver.recv_timeout(Duration::from_secs(1)).unwrap());
}

#[test]
fn parameterized_relay_predicate_disposal_invalidates_admission() {
    let holder = Arc::new(Mutex::new(None::<RelayCommandOf<i32>>));
    let invoked = Arc::new(AtomicBool::new(false));
    let command = RelayCommandOf::new({
        let invoked = invoked.clone();
        move |_| invoked.store(true, Ordering::SeqCst)
    })
    .with_can_execute({
        let holder = holder.clone();
        move |_| {
            let command = holder.lock().unwrap().as_ref().unwrap().clone();
            command.dispose();
            true
        }
    });
    *holder.lock().unwrap() = Some(command.clone());

    assert!(!command.can_execute(&1));
    command.execute(1);
    assert!(!invoked.load(Ordering::SeqCst));
}

/// CMD-012 — `AsyncRelayCommand.Cancel()` cancels an in-flight async task, non-throwing by default
#[test]
fn async_relay_command_cancel_cancels_in_flight_task() {
    let observed_cancel = Arc::new(AtomicBool::new(false));
    let observed_cancel_clone = observed_cancel.clone();
    let command = AsyncRelayCommand::new(move |token| {
        while !token.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        observed_cancel_clone.store(true, Ordering::SeqCst);
        // A cancellable task reports cancellation as an error; the default
        // (non-throwing) command must swallow it.
        Err(VmxError::Cancelled)
    });

    assert!(command.can_execute());
    let run = command.execute_async();
    while !command.is_executing() {
        std::thread::yield_now();
    }
    assert!(!command.can_execute());

    command.cancel();
    assert_eq!(
        run.join().unwrap(),
        Ok(()),
        "the swallowed cancellation must not surface from the awaited execution"
    );

    assert!(observed_cancel.load(Ordering::SeqCst));
    assert!(!command.is_executing());
    assert!(command.can_execute());
}

#[test]
fn async_relay_command_immediate_cancel_is_not_lost_during_admission() {
    const RUNS: usize = 4_096;
    // The run must stay executing until the main thread observes it and cancels it.
    // A 250 ms bound let a starved starter thread lose that race on busy runners, so
    // the bound only guards against a hang. A lost cancel still fails the assertion.
    const RUN_TIMEOUT: Duration = Duration::from_secs(30);
    for run_number in 0..RUNS {
        let observed_cancel = Arc::new(AtomicBool::new(false));
        let observed_cancel_clone = observed_cancel.clone();
        let command = AsyncRelayCommand::new(move |token| {
            let deadline = Instant::now() + RUN_TIMEOUT;
            while !token.is_cancelled() && Instant::now() < deadline {
                std::thread::yield_now();
            }
            observed_cancel_clone.store(token.is_cancelled(), Ordering::SeqCst);
            Ok(())
        });

        let (execution_sender, execution_receiver) = mpsc::channel();
        let executing_command = command.clone();
        let starter = std::thread::spawn(move || {
            execution_sender
                .send(executing_command.execute_async())
                .unwrap();
        });
        let observation_deadline = Instant::now() + RUN_TIMEOUT;
        while !command.is_executing() && Instant::now() < observation_deadline {
            std::thread::yield_now();
        }
        assert!(
            command.is_executing(),
            "execution was not observable while admitting run {run_number}"
        );
        command.cancel();
        let execution = execution_receiver
            .recv_timeout(RUN_TIMEOUT)
            .unwrap_or_else(|_| panic!("execution handle was not returned for run {run_number}"));
        starter.join().unwrap();
        execution.join().unwrap().unwrap();

        assert!(
            observed_cancel.load(Ordering::SeqCst),
            "cancel was lost while admitting run {run_number}"
        );
    }
}

#[test]
fn async_relay_command_builder_owns_predicate_and_additive_triggers() {
    let allowed = Arc::new(AtomicBool::new(false));
    let trigger = MessageHub::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::builder()
        .task({
            let calls = calls.clone();
            move |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .predicate({
            let allowed = allowed.clone();
            move || allowed.load(Ordering::SeqCst)
        })
        .trigger(trigger.clone())
        .build();
    let notifications = Arc::new(AtomicUsize::new(0));
    let observed = notifications.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    assert!(!command.can_execute());
    trigger.send(Message::Custom {
        sender_id: 1,
        sender_name: "trigger".into(),
        name: "predicate_changed".to_string(),
    });
    assert_eq!(notifications.load(Ordering::SeqCst), 1);
    allowed.store(true, Ordering::SeqCst);
    command.execute_async().join().unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

const ERROR_TIMEOUT: Duration = Duration::from_secs(5);

/// Waits until the command has released its admission after a run.
fn wait_until_idle(command: &AsyncRelayCommand) {
    let deadline = Instant::now() + ERROR_TIMEOUT;
    while command.is_executing() {
        assert!(Instant::now() < deadline, "command stayed admitted");
        std::thread::yield_now();
    }
}

/// Records every typed failure and signals each delivery.
fn record_errors(
    command: &AsyncRelayCommand,
) -> (
    Arc<Mutex<Vec<VmxError>>>,
    mpsc::Receiver<()>,
    vmx::ValueSubscription,
) {
    let errors = Arc::new(Mutex::new(Vec::new()));
    let (delivered, deliveries) = mpsc::channel();
    let observed = errors.clone();
    let subscription = command.error_stream().subscribe(move |error| {
        observed.lock().unwrap().push(error);
        let _ = delivered.send(());
    });
    (errors, deliveries, subscription)
}

#[test]
fn error_stream_delivers_each_original_fire_and_forget_failure_once() {
    let failures = Arc::new(Mutex::new(vec![
        VmxError::InvalidArgument("second".into()),
        VmxError::Other("first".into()),
    ]));
    let command = AsyncRelayCommand::new({
        let failures = failures.clone();
        move |_| Err(failures.lock().unwrap().pop().expect("a failure per run"))
    });
    let (errors, deliveries, _subscription) = record_errors(&command);

    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);
    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);

    assert_eq!(
        *errors.lock().unwrap(),
        vec![
            VmxError::Other("first".into()),
            VmxError::InvalidArgument("second".into()),
        ]
    );
    assert!(deliveries.recv_timeout(Duration::from_millis(50)).is_err());
}

#[test]
fn awaited_execute_async_returns_the_failure_and_publishes_nothing() {
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("awaited".into())));
    let (errors, _deliveries, _subscription) = record_errors(&command);

    let outcome = command.execute_async().join().unwrap();

    assert_eq!(outcome, Err(VmxError::Other("awaited".into())));
    assert!(errors.lock().unwrap().is_empty());
}

#[test]
fn cancellation_never_reaches_the_error_stream() {
    let command = AsyncRelayCommand::new(|token| {
        while !token.is_cancelled() {
            std::thread::yield_now();
        }
        Err(VmxError::Cancelled)
    });
    let (errors, _deliveries, _subscription) = record_errors(&command);

    command.execute();
    let deadline = Instant::now() + ERROR_TIMEOUT;
    while !command.is_executing() {
        assert!(Instant::now() < deadline, "command never started");
        std::thread::yield_now();
    }
    command.cancel();
    wait_until_idle(&command);

    assert!(errors.lock().unwrap().is_empty());
}

#[test]
fn disposal_before_a_failure_publishes_nothing_and_completes_the_stream() {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let command = AsyncRelayCommand::new(move |_| {
        started_tx.send(()).unwrap();
        release_rx.lock().unwrap().recv().unwrap();
        Err(VmxError::Other("after disposal".into()))
    });
    let errors = Arc::new(Mutex::new(Vec::new()));
    let completions = Arc::new(AtomicUsize::new(0));
    let _subscription = command.error_stream().subscribe_with_completion(
        {
            let errors = errors.clone();
            move |error| errors.lock().unwrap().push(error)
        },
        {
            let completions = completions.clone();
            move || {
                completions.fetch_add(1, Ordering::SeqCst);
            }
        },
    );

    command.execute();
    started.recv_timeout(ERROR_TIMEOUT).unwrap();
    command.dispose();
    release.send(()).unwrap();
    wait_until_idle(&command);

    assert!(errors.lock().unwrap().is_empty());
    assert_eq!(completions.load(Ordering::SeqCst), 1);
}

#[test]
fn late_error_subscribers_receive_only_later_failures() {
    let runs = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::new({
        let runs = runs.clone();
        move |_| {
            let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
            Err(VmxError::Other(format!("run {run}")))
        }
    });
    let (_early, early_deliveries, _early_subscription) = record_errors(&command);

    command.execute();
    early_deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);
    let (late, late_deliveries, _late_subscription) = record_errors(&command);
    assert!(late_deliveries
        .recv_timeout(Duration::from_millis(50))
        .is_err());
    command.execute();
    late_deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);

    assert_eq!(*late.lock().unwrap(), vec![VmxError::Other("run 2".into())]);
}

#[test]
fn a_panicking_error_observer_does_not_stop_other_observers_or_release() {
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("boom".into())));
    let _panicking = command
        .error_stream()
        .subscribe(|_| panic!("observer boom"));
    let (errors, deliveries, _subscription) = record_errors(&command);

    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);

    assert_eq!(
        *errors.lock().unwrap(),
        vec![VmxError::Other("boom".into())]
    );
    assert!(command.can_execute());
}

#[test]
fn an_error_observer_may_unsubscribe_itself_during_delivery() {
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("boom".into())));
    let own = Arc::new(Mutex::new(None::<vmx::ValueSubscription>));
    let deliveries_to_self = Arc::new(AtomicUsize::new(0));
    let subscription = command.error_stream().subscribe({
        let own = own.clone();
        let deliveries_to_self = deliveries_to_self.clone();
        move |_| {
            deliveries_to_self.fetch_add(1, Ordering::SeqCst);
            drop(own.lock().unwrap().take());
        }
    });
    *own.lock().unwrap() = Some(subscription);
    let (errors, deliveries, _subscription) = record_errors(&command);

    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);
    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);

    assert_eq!(deliveries_to_self.load(Ordering::SeqCst), 1);
    assert_eq!(errors.lock().unwrap().len(), 2);
}

#[test]
fn a_panicking_fire_and_forget_run_reaches_the_error_stream() {
    let command = AsyncRelayCommand::new(|_| panic!("relay boom"));
    let (errors, deliveries, _subscription) = record_errors(&command);

    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    wait_until_idle(&command);

    assert_eq!(
        *errors.lock().unwrap(),
        vec![VmxError::Other("command panicked: relay boom".into())]
    );
    assert!(command.can_execute());
}

#[test]
fn a_failed_fire_and_forget_run_releases_admission_and_signals_eligibility() {
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("boom".into())));
    let (signalled, signals) = mpsc::channel();
    let _signals = command.can_execute_changed().subscribe(move |_| {
        let _ = signalled.send(());
    });
    let (_errors, deliveries, _subscription) = record_errors(&command);

    command.execute();
    deliveries.recv_timeout(ERROR_TIMEOUT).unwrap();
    // One signal when the run is admitted and one when admission is released;
    // the release signal follows the admission reset, so wait for it.
    signals.recv_timeout(ERROR_TIMEOUT).unwrap();
    signals.recv_timeout(ERROR_TIMEOUT).unwrap();

    assert!(!command.is_executing());
    assert!(command.can_execute());
    assert!(signals.recv_timeout(Duration::from_millis(50)).is_err());
}

#[test]
#[allow(deprecated)]
fn deprecated_errors_hub_still_announces_fire_and_forget_faults() {
    let command = AsyncRelayCommand::new(|_| Err(VmxError::Other("boom".into())));
    let errors = Arc::new(AtomicUsize::new(0));
    let observed = errors.clone();
    let _subscription = command.errors().subscribe(move |message| {
        if matches!(message, Message::Custom { name, .. } if name == "error") {
            observed.fetch_add(1, Ordering::SeqCst);
        }
    });

    command.execute();
    // The fault follows the end of the execution (CMD-020), so wait for it.
    let deadline = Instant::now() + ERROR_TIMEOUT;
    while errors.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::yield_now();
    }

    assert_eq!(errors.load(Ordering::SeqCst), 1);
    assert!(!command.is_executing());
}

#[test]
fn async_relay_command_supports_default_and_throwing_cancellation_modes() {
    fn cancellable(token: CancellationToken) -> VmxResult<()> {
        while !token.is_cancelled() {
            std::thread::yield_now();
        }
        Err(VmxError::Cancelled)
    }

    let default = AsyncRelayCommand::new(cancellable);
    let run = default.execute_async();
    while !default.is_executing() {
        std::thread::yield_now();
    }
    default.cancel();
    assert_eq!(run.join().unwrap(), Ok(()));

    let throwing = AsyncRelayCommand::builder()
        .task(cancellable)
        .throw_on_cancel()
        .build();
    let run = throwing.execute_async();
    while !throwing.is_executing() {
        std::thread::yield_now();
    }
    throwing.cancel();
    assert_eq!(run.join().unwrap(), Err(VmxError::Cancelled));

    let faulting = AsyncRelayCommand::new(|token| {
        while !token.is_cancelled() {
            std::thread::yield_now();
        }
        Err(VmxError::Other("fault after cancel".into()))
    });
    let run = faulting.execute_async();
    while !faulting.is_executing() {
        std::thread::yield_now();
    }
    faulting.cancel();
    assert_eq!(
        run.join().unwrap(),
        Err(VmxError::Other("fault after cancel".into()))
    );
}

#[test]
fn async_relay_command_admits_only_one_concurrent_execution() {
    const CALLERS: usize = 8;
    let predicate_barrier = Arc::new(Barrier::new(CALLERS));
    let calls = Arc::new(AtomicUsize::new(0));
    let release = Arc::new(AtomicBool::new(false));
    let command = AsyncRelayCommand::new({
        let calls = calls.clone();
        let release = release.clone();
        move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            while !release.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            Ok(())
        }
    })
    .with_can_execute({
        let predicate_barrier = predicate_barrier.clone();
        move || {
            predicate_barrier.wait();
            true
        }
    });

    let callers = (0..CALLERS)
        .map(|_| {
            let command = command.clone();
            std::thread::spawn(move || command.execute_async())
        })
        .collect::<Vec<_>>();
    let runs = callers
        .into_iter()
        .map(|caller| caller.join().unwrap())
        .collect::<Vec<_>>();

    release.store(true, Ordering::SeqCst);
    for run in runs {
        run.join().unwrap().unwrap();
    }

    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn async_relay_command_clears_execution_state_after_action_panic() {
    let command = AsyncRelayCommand::new(|_| -> vmx::VmxResult<()> {
        panic!("action panic");
    });

    let result = command.execute_async().join();

    assert!(result.is_err());
    assert!(!command.is_executing());
    assert!(command.can_execute());
}

/// DISP-002 — command disposal is idempotent and cancels in-flight work
#[test]
fn repeated_async_command_dispose_cancels_one_in_flight_execution() {
    let observed_cancel = Arc::new(AtomicUsize::new(0));
    let observed_cancel_clone = observed_cancel.clone();
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_clone = runs.clone();
    let command = AsyncRelayCommand::new(move |token| {
        runs_clone.fetch_add(1, Ordering::SeqCst);
        while !token.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        observed_cancel_clone.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let can_execute_completions = Arc::new(AtomicUsize::new(0));
    let can_execute_completed = can_execute_completions.clone();
    let _can_execute_subscription = command.can_execute_changed().subscribe_with_completion(
        |_| {},
        move || {
            can_execute_completed.fetch_add(1, Ordering::SeqCst);
        },
    );
    let error_completions = Arc::new(AtomicUsize::new(0));
    let errors_completed = error_completions.clone();
    let error_values = Arc::new(AtomicUsize::new(0));
    let errors_seen = error_values.clone();
    let _error_subscription = command.error_stream().subscribe_with_completion(
        move |_| {
            errors_seen.fetch_add(1, Ordering::SeqCst);
        },
        move || {
            errors_completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    let run = command.execute_async();
    while !command.is_executing() {
        std::thread::yield_now();
    }
    command.dispose();
    command.dispose();
    run.join().unwrap().unwrap();

    assert_eq!(observed_cancel.load(Ordering::SeqCst), 1);
    assert!(!command.is_executing());
    assert!(!command.can_execute());

    // Later execution attempts are inert.
    command.execute();
    let _ = command.execute_async().join().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(!command.is_executing());

    // Terminal channels complete exactly once (never twice) and publish no error.
    assert_eq!(can_execute_completions.load(Ordering::SeqCst), 1);
    assert_eq!(error_completions.load(Ordering::SeqCst), 1);
    assert_eq!(error_values.load(Ordering::SeqCst), 0);
}

/// CMD-013 — disposed relay commands are inert
#[test]
fn disposed_relay_commands_are_inert() {
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_clone = calls.clone();
    let command = RelayCommand::new(move || {
        calls_clone.fetch_add(1, Ordering::SeqCst);
    });

    command.dispose();
    command.execute();

    assert!(!command.can_execute());
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // The parameterized variant, RelayCommandOf<T>, follows the same clause.
    let parameterized_calls = Arc::new(AtomicUsize::new(0));
    let parameterized_clone = parameterized_calls.clone();
    let parameterized = RelayCommandOf::<u32>::new(move |_value| {
        parameterized_clone.fetch_add(1, Ordering::SeqCst);
    });

    parameterized.dispose();
    parameterized.execute(7);

    assert!(!parameterized.can_execute(&7));
    assert_eq!(parameterized_calls.load(Ordering::SeqCst), 0);
}

// Nested execution. The other flavors hold no lock while a relay command's
// action runs, so an `execute` made from inside the action evaluates
// `can_execute` and, when admitted, runs. Rust cannot call an `FnMut` action
// again while it runs, so an admitted nested call is deferred until the
// running action returns; it must never deadlock. Each scenario runs on a
// worker thread with a bounded wait, so a deadlock fails the test instead of
// hanging it.

const NESTED_TIMEOUT: Duration = Duration::from_secs(5);

type Log = Arc<Mutex<Vec<String>>>;

fn entries(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

fn note(log: &Log, entry: impl Into<String>) {
    log.lock().unwrap().push(entry.into());
}

fn slot_command(slot: &Arc<Mutex<Option<RelayCommand>>>) -> RelayCommand {
    slot.lock().unwrap().clone().expect("the command is stored")
}

#[test]
fn an_action_that_executes_its_own_command_runs_the_nested_execution() {
    let (log, predicate_calls) = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let log = Log::default();
        let runs = Arc::new(AtomicUsize::new(0));
        let predicate_calls = Arc::new(AtomicUsize::new(0));
        let slot = Arc::new(Mutex::new(None::<RelayCommand>));
        let command = RelayCommand::new({
            let (log, runs, slot) = (log.clone(), runs.clone(), slot.clone());
            move || {
                let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
                note(&log, format!("start {run}"));
                slot_command(&slot).execute();
                note(&log, format!("end {run}"));
            }
        })
        .with_can_execute({
            let (runs, predicate_calls) = (runs.clone(), predicate_calls.clone());
            move || {
                predicate_calls.fetch_add(1, Ordering::SeqCst);
                runs.load(Ordering::SeqCst) < 3
            }
        });
        *slot.lock().unwrap() = Some(command.clone());

        command.execute();
        (entries(&log), predicate_calls.load(Ordering::SeqCst))
    });

    // As in the other flavors, every nested call re-evaluates `can_execute`
    // once: three runs, and the third run's call is refused. The `FnMut`
    // action runs each nested call after the run that made it returns.
    assert_eq!(
        log,
        ["start 1", "end 1", "start 2", "end 2", "start 3", "end 3"]
    );
    assert_eq!(predicate_calls, 4);
}

#[test]
fn nested_parameterized_executions_run_in_call_order_with_their_parameters() {
    let visited = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let visited = Arc::new(Mutex::new(Vec::new()));
        let slot = Arc::new(Mutex::new(None::<RelayCommandOf<u32>>));
        let command = RelayCommandOf::new({
            let (visited, slot) = (visited.clone(), slot.clone());
            move |node: u32| {
                visited.lock().unwrap().push(node);
                let command = slot.lock().unwrap().clone().unwrap();
                for child in [2 * node, 2 * node + 1] {
                    if child < 8 {
                        command.execute(child);
                    }
                }
            }
        })
        .with_can_execute(|node| *node != 6);
        *slot.lock().unwrap() = Some(command.clone());

        command.execute(1);
        let visited = visited.lock().unwrap().clone();
        visited
    });

    // The pre-order an inline recursive walk starts in; node 6 is refused.
    assert_eq!(visited, [1, 2, 4, 5, 3, 7]);
}

#[test]
fn a_can_execute_changed_handler_may_execute_the_running_command() {
    // The action raises the change imperatively, or through a builder trigger.
    for through_trigger in [false, true] {
        let (runs, log) = within_timeout("nested execute", NESTED_TIMEOUT, move || {
            let log = Log::default();
            let runs = Arc::new(AtomicUsize::new(0));
            let trigger = MessageHub::new();
            let slot = Arc::new(Mutex::new(None::<RelayCommand>));
            let command = RelayCommand::builder()
                .action({
                    let (log, runs, trigger, slot) =
                        (log.clone(), runs.clone(), trigger.clone(), slot.clone());
                    move || {
                        let run = runs.fetch_add(1, Ordering::SeqCst) + 1;
                        note(&log, format!("start {run}"));
                        if through_trigger {
                            trigger.send(Message::Custom {
                                sender_id: 0,
                                sender_name: "test".into(),
                                name: "changed".to_string(),
                            });
                        } else {
                            slot_command(&slot).raise_can_execute_changed();
                        }
                        note(&log, format!("end {run}"));
                    }
                })
                .trigger(trigger.clone())
                .build();
            *slot.lock().unwrap() = Some(command.clone());
            let armed = Arc::new(AtomicBool::new(true));
            let _handler = command.can_execute_changed().subscribe({
                let (log, slot) = (log.clone(), slot.clone());
                move |_| {
                    if armed.swap(false, Ordering::SeqCst) {
                        let command = slot_command(&slot);
                        assert!(command.can_execute());
                        command.execute();
                        note(&log, "handler returned");
                    }
                }
            });

            command.execute();
            (runs.load(Ordering::SeqCst), entries(&log))
        });

        assert_eq!(runs, 2, "trigger: {through_trigger}");
        assert_eq!(
            log,
            ["start 1", "handler returned", "end 1", "start 2", "end 2"],
            "trigger: {through_trigger}"
        );
    }
}

#[test]
fn a_nested_execution_is_admitted_when_it_is_made() {
    let (runs, predicate_calls) = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let runs = Arc::new(AtomicUsize::new(0));
        let busy = Arc::new(AtomicBool::new(false));
        let predicate_calls = Arc::new(AtomicUsize::new(0));
        let slot = Arc::new(Mutex::new(None::<RelayCommand>));
        let command = RelayCommand::new({
            let (runs, busy, slot) = (runs.clone(), busy.clone(), slot.clone());
            move || {
                if runs.fetch_add(1, Ordering::SeqCst) == 0 {
                    let command = slot_command(&slot);
                    // Admitted now, so it runs even though the command is
                    // busy by its turn, as it would have run inline.
                    command.execute();
                    busy.store(true, Ordering::SeqCst);
                    // Refused now, and never run, as inline.
                    command.execute();
                }
            }
        })
        .with_can_execute({
            let (busy, predicate_calls) = (busy.clone(), predicate_calls.clone());
            move || {
                predicate_calls.fetch_add(1, Ordering::SeqCst);
                !busy.load(Ordering::SeqCst)
            }
        });
        *slot.lock().unwrap() = Some(command.clone());

        command.execute();
        (
            runs.load(Ordering::SeqCst),
            predicate_calls.load(Ordering::SeqCst),
        )
    });

    assert_eq!(runs, 2);
    assert_eq!(predicate_calls, 3);
}

#[test]
fn a_deferred_execution_does_not_run_once_its_command_is_disposed() {
    let (runs, can_execute) = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let runs = Arc::new(AtomicUsize::new(0));
        let slot = Arc::new(Mutex::new(None::<RelayCommand>));
        let command = RelayCommand::new({
            let (runs, slot) = (runs.clone(), slot.clone());
            move || {
                runs.fetch_add(1, Ordering::SeqCst);
                let command = slot_command(&slot);
                command.execute();
                // Disposed before the deferred call's turn: it stays inert.
                command.dispose();
            }
        });
        *slot.lock().unwrap() = Some(command.clone());

        command.execute();
        command.execute();
        (runs.load(Ordering::SeqCst), command.can_execute())
    });

    assert_eq!(runs, 1);
    assert!(!can_execute);
}

#[test]
fn a_panicking_action_discards_its_nested_executions_and_stays_usable() {
    let (panicked, runs_after_panic, runs) =
        within_timeout("nested execute", NESTED_TIMEOUT, || {
            let runs = Arc::new(AtomicUsize::new(0));
            let slot = Arc::new(Mutex::new(None::<RelayCommand>));
            let command = RelayCommand::new({
                let (runs, slot) = (runs.clone(), slot.clone());
                move || {
                    if runs.fetch_add(1, Ordering::SeqCst) == 0 {
                        slot_command(&slot).execute();
                        panic!("action failed after a nested execute");
                    }
                }
            });
            *slot.lock().unwrap() = Some(command.clone());

            let panicked = catch_unwind(AssertUnwindSafe(|| command.execute())).is_err();
            let runs_after_panic = runs.load(Ordering::SeqCst);
            command.execute();
            (panicked, runs_after_panic, runs.load(Ordering::SeqCst))
        });

    // The panic propagates to the caller (spec §3) and drops the nested call.
    assert!(panicked);
    assert_eq!(runs_after_panic, 1);
    assert_eq!(runs, 2);
}

#[test]
fn an_execute_from_another_thread_waits_for_the_running_action() {
    let log = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let log = Log::default();
        let (entered_tx, entered) = mpsc::channel::<()>();
        let (release, released) = mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(Some((entered_tx, released))));
        let command = RelayCommand::new({
            let log = log.clone();
            move || {
                let thread = std::thread::current().name().unwrap_or("?").to_string();
                let gate = gate.lock().unwrap().take();
                note(&log, format!("start {thread}"));
                if let Some((entered, released)) = gate {
                    entered.send(()).unwrap();
                    released.recv_timeout(NESTED_TIMEOUT).unwrap();
                }
                note(&log, format!("end {thread}"));
            }
        });
        let execute_on = |name: &str| {
            let command = command.clone();
            std::thread::Builder::new()
                .name(name.to_string())
                .spawn(move || command.execute())
                .unwrap()
        };

        let first = execute_on("first");
        entered.recv_timeout(NESTED_TIMEOUT).unwrap();
        let second = execute_on("second");
        // Give the second caller time to reach the busy action.
        std::thread::sleep(Duration::from_millis(50));
        note(&log, "released");
        release.send(()).unwrap();
        first.join().unwrap();
        second.join().unwrap();
        entries(&log)
    });

    // The second call runs on its own thread, not deferred into the first.
    assert_eq!(
        log,
        [
            "start first",
            "released",
            "end first",
            "start second",
            "end second"
        ]
    );
}

#[test]
fn wrappers_re_entered_from_their_inner_action_do_not_deadlock() {
    let (composite_runs, decorator_log) = within_timeout("nested execute", NESTED_TIMEOUT, || {
        let runs = Arc::new(AtomicUsize::new(0));
        let composite_slot = Arc::new(Mutex::new(None::<CompositeCommand>));
        let inner = RelayCommand::new({
            let (runs, composite_slot) = (runs.clone(), composite_slot.clone());
            move || {
                if runs.fetch_add(1, Ordering::SeqCst) == 0 {
                    composite_slot.lock().unwrap().clone().unwrap().execute();
                }
            }
        });
        let composite = CompositeCommand::from_commands(vec![inner]);
        *composite_slot.lock().unwrap() = Some(composite.clone());
        composite.execute();

        let log = Log::default();
        let decorator_slot = Arc::new(Mutex::new(None::<DecoratorCommand<RelayCommand>>));
        let armed = Arc::new(AtomicBool::new(true));
        let inner = RelayCommand::new({
            let (log, decorator_slot) = (log.clone(), decorator_slot.clone());
            move || {
                note(&log, "run");
                if armed.swap(false, Ordering::SeqCst) {
                    decorator_slot.lock().unwrap().clone().unwrap().execute();
                }
            }
        });
        let decorator = inner.wrap_with(
            NO_PREDICATE,
            Some({
                let log = log.clone();
                move || note(&log, "pre")
            }),
            Some({
                let log = log.clone();
                move || note(&log, "post")
            }),
        );
        *decorator_slot.lock().unwrap() = Some(decorator.clone());
        decorator.execute();

        (runs.load(Ordering::SeqCst), entries(&log))
    });

    assert_eq!(composite_runs, 2);
    // Each admitted pre/post pair stays balanced around its inner execute.
    assert_eq!(decorator_log, ["pre", "run", "pre", "post", "run", "post"]);
}

#[test]
fn a_dropped_async_command_with_a_trigger_is_released() {
    let trigger = MessageHub::new();
    let marker = Arc::new(());
    let captured = marker.clone();
    let command = AsyncRelayCommand::builder()
        .task(move |_| {
            let _ = &captured;
            Ok(())
        })
        .trigger(trigger.clone())
        .build();

    drop(command);
    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "changed".to_string(),
    });

    assert_eq!(Arc::strong_count(&marker), 1, "the command was freed");
}

#[test]
fn a_dropped_relay_command_of_with_a_trigger_is_released() {
    let trigger = MessageHub::new();
    let marker = Arc::new(());
    let captured = marker.clone();
    let command = RelayCommandOf::<i32>::builder()
        .task(move |_| {
            let _ = &captured;
        })
        .trigger(trigger.clone())
        .build();

    drop(command);
    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "changed".to_string(),
    });

    assert_eq!(Arc::strong_count(&marker), 1, "the command was freed");
}

fn custom(name: &str) -> Message {
    Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: name.to_string(),
    }
}

#[test]
fn trigger_when_async_raises_once_per_matching_message() {
    let trigger = MessageHub::new();
    let command = AsyncRelayCommand::builder()
        .task(|_| Ok(()))
        .trigger_when(
            trigger.clone(),
            |message| matches!(message, Message::Custom { name, .. } if name == "credits"),
        )
        .build();
    let raised = Arc::new(AtomicUsize::new(0));
    let observed = raised.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    trigger.send(custom("credits"));
    trigger.send(custom("other"));

    assert_eq!(raised.load(Ordering::SeqCst), 1);
}

#[test]
fn trigger_when_relay_raises_once_per_matching_message() {
    let trigger = MessageHub::new();
    let command = RelayCommand::builder()
        .action(|| {})
        .trigger_when(
            trigger.clone(),
            |message| matches!(message, Message::Custom { name, .. } if name == "credits"),
        )
        .build();
    let raised = Arc::new(AtomicUsize::new(0));
    let observed = raised.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    trigger.send(custom("other"));
    trigger.send(custom("credits"));

    assert_eq!(raised.load(Ordering::SeqCst), 1);
}

#[test]
fn trigger_when_panicking_filter_raises_nothing_then_next_match_raises() {
    let trigger = MessageHub::new();
    let command = RelayCommand::builder()
        .trigger_when(trigger.clone(), |message| match message {
            Message::Custom { name, .. } if name == "boom" => panic!("filter failure"),
            Message::Custom { name, .. } => name == "ok",
            _ => false,
        })
        .build();
    let raised = Arc::new(AtomicUsize::new(0));
    let observed = raised.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    trigger.send(custom("boom"));
    assert_eq!(
        raised.load(Ordering::SeqCst),
        0,
        "a panicking filter admits nothing"
    );
    trigger.send(custom("ok"));
    assert_eq!(raised.load(Ordering::SeqCst), 1);
}

#[test]
fn trigger_when_trigger_count_counts_both_steps() {
    let hub = MessageHub::new();
    let builder = RelayCommand::builder()
        .trigger(hub.clone())
        .trigger_when(hub.clone(), |_| true);

    assert_eq!(builder.trigger_count(), 2);
}

#[test]
fn trigger_when_dropped_async_command_is_released() {
    let trigger = MessageHub::new();
    let marker = Arc::new(());
    let captured = marker.clone();
    let command = AsyncRelayCommand::builder()
        .task(move |_| {
            let _ = &captured;
            Ok(())
        })
        .trigger_when(trigger.clone(), |_| true)
        .build();

    drop(command);
    trigger.send(custom("changed"));

    assert_eq!(Arc::strong_count(&marker), 1, "the command was freed");
}

#[test]
fn a_dropped_token_pager_is_released() {
    let marker = Arc::new(());
    let captured = marker.clone();
    let pager = vmx::TokenPagedComposition::<vmx::ComponentVm, String>::with_loader(
        None,
        move |_token: Option<String>| {
            let _ = &captured;
            Ok((Vec::new(), None))
        },
    );

    drop(pager);

    assert_eq!(Arc::strong_count(&marker), 1, "the pager was freed");
}

/// The commands the shared action reaches; `take` it to break the cycle.
type CommandSlot = Arc<Mutex<Option<(RelayCommand, RelayCommand)>>>;

/// #739 — commands built from clones of one builder share the action; each
/// deferred nested call keeps its own command's disposal state.
fn cloned_builder_commands(
    nested: impl Fn(&RelayCommand, &RelayCommand) + Send + Sync + 'static,
) -> (
    RelayCommand,
    RelayCommand,
    Arc<Mutex<Vec<&'static str>>>,
    CommandSlot,
) {
    let slot: CommandSlot = Arc::default();
    let log = Arc::new(Mutex::new(Vec::new()));
    let runs = Arc::clone(&log);
    let commands = Arc::clone(&slot);
    let builder = RelayCommand::builder().action(move || {
        let first = runs.lock().unwrap().is_empty();
        runs.lock().unwrap().push("run");
        if first {
            let (x, y) = commands.lock().unwrap().clone().unwrap();
            nested(&x, &y);
            runs.lock().unwrap().push("first run returns");
        }
    });
    let x = builder.clone().build();
    let y = builder.build();
    *slot.lock().unwrap() = Some((x.clone(), y.clone()));
    (x, y, log, slot)
}

#[test]
fn deferred_call_of_a_disposed_cloned_builder_command_does_not_run() {
    let (x, _y, log, slot) = cloned_builder_commands(|_, y| {
        y.execute();
        y.dispose();
    });

    x.execute();

    assert_eq!(*log.lock().unwrap(), vec!["run", "first run returns"]);
    slot.lock().unwrap().take();
}

#[test]
fn deferred_call_survives_disposal_of_the_outer_cloned_builder_command() {
    let (x, _y, log, slot) = cloned_builder_commands(|x, y| {
        y.execute();
        x.dispose();
    });

    x.execute();

    assert_eq!(
        *log.lock().unwrap(),
        vec!["run", "first run returns", "run"],
        "y's admitted call runs once, after the first run returns"
    );
    slot.lock().unwrap().take();
}

/// Asserts CMD-021 for one command: A panics on every notification, B counts.
/// Rust triggers are hubs, so the trigger has no operator form. When `dispose`
/// is given, it disposes the command after the imperative raise, and the
/// helper asserts that disposal returns normally, sends one final notification
/// to each handler, and that a later trigger pulse adds nothing.
fn assert_failing_handler_isolated(
    trigger: &MessageHub,
    can_execute_changed: MessageStream,
    raise: impl Fn(),
    dispose: Option<&dyn Fn()>,
) {
    let counts = Arc::new(Mutex::new([0_usize; 2]));
    let (a_seen, b_seen) = (counts.clone(), counts.clone());
    let _a = can_execute_changed.subscribe(move |_| {
        a_seen.lock().unwrap()[0] += 1;
        panic!("handler A failed");
    });
    let _b = can_execute_changed.subscribe(move |_| b_seen.lock().unwrap()[1] += 1);
    let pulse = || {
        trigger.send(Message::Custom {
            sender_id: 0,
            sender_name: "trigger".into(),
            name: "trigger".to_string(),
        });
    };

    // Each panic is caught per handler, so the trigger send returns normally.
    pulse();
    pulse();
    assert_eq!(*counts.lock().unwrap(), [2, 2]);

    raise();
    assert_eq!(*counts.lock().unwrap(), [3, 3]);

    if let Some(dispose) = dispose {
        let disposed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(dispose));
        assert!(
            disposed.is_ok(),
            "disposal returns normally although handler A fails"
        );
        assert_eq!(*counts.lock().unwrap(), [4, 4]);

        pulse();
        assert_eq!(
            *counts.lock().unwrap(),
            [4, 4],
            "a trigger pulse after disposal adds nothing"
        );
    }
}

/// CMD-021 — a failing CanExecuteChanged handler stops neither other handlers nor a trigger (RelayCommand)
#[test]
fn relay_failing_can_execute_changed_handler_is_isolated() {
    let trigger = MessageHub::new();
    let command = RelayCommand::builder().trigger(trigger.clone()).build();
    let dispose = || command.dispose();
    assert_failing_handler_isolated(
        &trigger,
        command.can_execute_changed(),
        || {
            command.raise_can_execute_changed();
        },
        Some(&dispose),
    );
}

/// CMD-021 — a failing CanExecuteChanged handler stops neither other handlers nor a trigger (AsyncRelayCommand)
#[test]
fn async_relay_failing_can_execute_changed_handler_is_isolated() {
    let trigger = MessageHub::new();
    let command = AsyncRelayCommand::builder()
        .task(|_| Ok(()))
        .trigger(trigger.clone())
        .build();
    let dispose = || command.dispose();
    assert_failing_handler_isolated(
        &trigger,
        command.can_execute_changed(),
        || {
            command.raise_can_execute_changed();
        },
        Some(&dispose),
    );
}

/// CMD-022 — An externally cancelled async execution stays in flight until its body ends.
/// Rust has no external cancellation, so this test drops the `JoinHandle` that `execute_async`
/// returns and checks the same in-flight conditions until the body ends (ADR-0267).
#[test]
fn async_execution_stays_in_flight_until_body_ends_after_handle_drop() {
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let runs = Arc::new(AtomicUsize::new(0));
    let body_runs = runs.clone();
    let body_gate = gate.clone();
    let command = AsyncRelayCommand::new(move |_token| {
        body_runs.fetch_add(1, Ordering::SeqCst);
        let _ = started_tx.lock().unwrap().send(());
        let (lock, released) = &*body_gate;
        let mut done = lock.lock().unwrap();
        while !*done {
            done = released.wait(done).unwrap();
        }
        Ok(())
    });
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_in_subscriber = fired.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        fired_in_subscriber.fetch_add(1, Ordering::SeqCst);
    });

    drop(command.execute_async());
    started_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the body must start");

    assert!(command.is_executing(), "in flight while the body runs");
    assert!(
        !command.can_execute(),
        "a second execution is gated while in flight"
    );
    command.execute_async().join().unwrap().unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "a second execution starts no body"
    );

    {
        let (lock, released) = &*gate;
        *lock.lock().unwrap() = true;
        released.notify_all();
    }
    // Admission ends with its completion notification, but the flag clear and
    // the notification are separate steps, so wait for both before reading the
    // count. Without this, a Windows run read the count between the two steps
    // (develop run 49211451213).
    let deadline = Instant::now() + Duration::from_secs(5);
    while (command.is_executing() || fired.load(Ordering::SeqCst) < 2) && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(1));
    }

    assert!(
        !command.is_executing(),
        "the flag clears after the body has ended"
    );
    assert!(
        command.can_execute(),
        "a further execution is admitted after the body ends"
    );
    assert_eq!(
        fired.load(Ordering::SeqCst),
        2,
        "one notification at start and one at completion"
    );
}

/// CMD-023 — a failing start observer does not cancel the run (AsyncRelayCommand).
/// The first start notification panics; the hub isolates that handler, so the task runs once,
/// the handle joins without error, and the second handler sees both notifications (ADR-0276).
#[test]
fn async_relay_failing_start_observer_does_not_cancel_the_run() {
    let runs = Arc::new(AtomicUsize::new(0));
    let task_runs = runs.clone();
    let command = AsyncRelayCommand::builder()
        .task(move |_| {
            task_runs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .build();
    let failing = Arc::new(AtomicBool::new(true));
    let notified = Arc::new(AtomicUsize::new(0));
    let failing_handler = failing.clone();
    let _a = command.can_execute_changed().subscribe(move |_| {
        if failing_handler.swap(false, Ordering::SeqCst) {
            panic!("start observer failed");
        }
    });
    let counted = notified.clone();
    let _b = command.can_execute_changed().subscribe(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
    });

    command.execute_async().join().unwrap().unwrap();

    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(!command.is_executing());
    assert_eq!(notified.load(Ordering::SeqCst), 2);
}

/// CMD-025 — disposing an idle concrete command sends one `can_execute_changed` message, read as
/// not executable, and a repeated disposal sends nothing.
#[test]
fn disposing_an_idle_concrete_command_notifies_once_reading_inert() {
    let relay = Arc::new(RelayCommand::noop());
    let parameterized = Arc::new(RelayCommandOf::<i32>::noop());
    let asynchronous = Arc::new(AsyncRelayCommand::noop());
    let seen = Arc::new(Mutex::new(Vec::new()));

    let relay_probe = Arc::downgrade(&relay);
    let relay_seen = seen.clone();
    let _relay_subscription = relay.can_execute_changed().subscribe(move |_| {
        let executable = relay_probe.upgrade().map(|command| command.can_execute());
        relay_seen.lock().unwrap().push(("relay", executable));
    });
    let parameterized_probe = Arc::downgrade(&parameterized);
    let parameterized_seen = seen.clone();
    let _parameterized_subscription = parameterized.can_execute_changed().subscribe(move |_| {
        let executable = parameterized_probe
            .upgrade()
            .map(|command| command.can_execute(&0));
        parameterized_seen
            .lock()
            .unwrap()
            .push(("parameterized", executable));
    });
    let async_probe = Arc::downgrade(&asynchronous);
    let async_seen = seen.clone();
    let _async_subscription = asynchronous.can_execute_changed().subscribe(move |_| {
        let executable = async_probe.upgrade().map(|command| command.can_execute());
        async_seen.lock().unwrap().push(("async", executable));
    });

    relay.dispose();
    relay.dispose();
    parameterized.dispose();
    parameterized.dispose();
    asynchronous.dispose();
    asynchronous.dispose();

    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("relay", Some(false)),
            ("parameterized", Some(false)),
            ("async", Some(false)),
        ]
    );
}

/// CMD-025 — disposing an in-flight async command sends one `can_execute_changed` message after its
/// start, read as not executable, and none when the cancelled run ends.
#[test]
fn disposing_an_in_flight_async_command_notifies_once_after_its_start() {
    let body_started = Arc::new(AtomicBool::new(false));
    let body_started_flag = body_started.clone();
    let command = Arc::new(AsyncRelayCommand::new(move |token| {
        body_started_flag.store(true, Ordering::SeqCst);
        while !token.is_cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let probe = Arc::downgrade(&command);
    let recorded = seen.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        let executable = probe.upgrade().map(|command| command.can_execute());
        recorded.lock().unwrap().push(executable);
    });

    let run = command.execute_async();
    while !body_started.load(Ordering::SeqCst) {
        std::thread::yield_now();
    }
    command.dispose();
    command.dispose();
    // The start message, then the one disposal message, before the run ends.
    assert_eq!(*seen.lock().unwrap(), vec![Some(false), Some(false)]);

    run.join().unwrap().unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![Some(false), Some(false)]);
}

/// Waits until `condition` holds and fails the test when it does not.
fn eventually(label: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + NESTED_TIMEOUT;
    while !condition() {
        assert!(Instant::now() < deadline, "{label} did not happen in time");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A command whose action ignores cancellation until the returned flag is true.
fn gated_async_command() -> (AsyncRelayCommand, Arc<AtomicBool>) {
    let release = Arc::new(AtomicBool::new(false));
    let released = release.clone();
    let command = AsyncRelayCommand::new(move |_token| {
        while !released.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    });
    (command, release)
}

/// CMD-029 — the wait completes after the cancelled run has settled
#[test]
fn when_idle_resolves_after_the_cancelled_execution_has_settled() {
    let in_handler = Arc::new(AtomicBool::new(false));
    let release = Arc::new(AtomicBool::new(false));
    let handler_finished = Arc::new(AtomicBool::new(false));
    let command = AsyncRelayCommand::new({
        let (in_handler, release) = (in_handler.clone(), release.clone());
        let handler_finished = handler_finished.clone();
        move |token: CancellationToken| {
            while !token.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            in_handler.store(true, Ordering::SeqCst);
            while !release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            handler_finished.store(true, Ordering::SeqCst);
            Err(VmxError::Cancelled)
        }
    });
    let wait = Arc::new(Mutex::new(None::<vmx::AsyncValue<()>>));
    let completions = Arc::new(Mutex::new(Vec::new()));
    let _subscription = command.can_execute_changed().subscribe({
        let (command, wait, completions) = (command.clone(), wait.clone(), completions.clone());
        move |_| {
            if !command.is_executing() {
                let settled = wait.lock().unwrap().as_ref().unwrap().try_get().is_some();
                let finished = handler_finished.load(Ordering::SeqCst);
                completions.lock().unwrap().push((finished, settled));
            }
        }
    });

    command.execute();
    command.cancel();
    *wait.lock().unwrap() = Some(command.when_idle());
    eventually("the handler", || in_handler.load(Ordering::SeqCst));
    assert!(command.is_executing());
    assert_eq!(command.when_idle().try_get(), None);

    release.store(true, Ordering::SeqCst);
    let settled = command.when_idle();
    within_timeout("when_idle", NESTED_TIMEOUT, move || settled.wait());
    assert!(!command.is_executing());
    // The completion message comes before the wait resolves.
    assert_eq!(*completions.lock().unwrap(), [(true, false)]);
    command.dispose();
}

/// CMD-030 — the wait completes at once on an idle command, also after disposal
#[test]
fn when_idle_is_resolved_on_an_idle_command() {
    let used = AsyncRelayCommand::new(|_| Ok(()));
    used.execute_async().join().unwrap().unwrap();
    for command in [AsyncRelayCommand::new(|_| Ok(())), used] {
        let notifications = Arc::new(AtomicUsize::new(0));
        let counted = notifications.clone();
        let _subscription = command.can_execute_changed().subscribe(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });

        assert_eq!(command.when_idle().try_get(), Some(()));
        assert_eq!(notifications.load(Ordering::SeqCst), 0);

        command.dispose();
        assert_eq!(notifications.load(Ordering::SeqCst), 1);
        assert_eq!(command.when_idle().try_get(), Some(()));
        assert_eq!(notifications.load(Ordering::SeqCst), 1);
    }
}

#[test]
fn when_idle_carries_no_failure_and_no_panic_of_the_action() {
    let failing = AsyncRelayCommand::new(|_| Err(VmxError::Other("boom".into())));
    let errors = Arc::new(AtomicUsize::new(0));
    let seen = errors.clone();
    let _subscription = failing.error_stream().subscribe(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    failing.execute();
    let settled = failing.when_idle();
    within_timeout("a failing action", NESTED_TIMEOUT, move || settled.wait());
    assert!(!failing.is_executing());
    eventually("the error", || errors.load(Ordering::SeqCst) == 1);

    let release = Arc::new(Barrier::new(2));
    let released = release.clone();
    let panicking = AsyncRelayCommand::new(move |_| {
        released.wait();
        panic!("the action panics")
    });
    let run = panicking.execute_async();
    let settled = panicking.when_idle();
    release.wait();
    within_timeout("a panicking action", NESTED_TIMEOUT, move || settled.wait());
    assert!(!panicking.is_executing());
    assert!(run.join().is_err());
}

#[test]
fn when_idle_does_not_cover_an_execution_that_the_completion_message_starts() {
    let releases = Arc::new([AtomicBool::new(false), AtomicBool::new(false)]);
    let runs = Arc::new(AtomicUsize::new(0));
    let command = AsyncRelayCommand::new({
        let (releases, runs) = (releases.clone(), runs.clone());
        move |_| {
            let run = runs.fetch_add(1, Ordering::SeqCst);
            while !releases[run].load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        }
    });
    let restarted = Arc::new(AtomicBool::new(false));
    let inside = Arc::new(Mutex::new(None));
    let _subscription = command.can_execute_changed().subscribe({
        let (command, inside) = (command.clone(), inside.clone());
        move |_| {
            if !command.is_executing() && !restarted.swap(true, Ordering::SeqCst) {
                *inside.lock().unwrap() = command.when_idle().try_get();
                command.execute();
            }
        }
    });
    command.execute();
    let first = command.when_idle();

    releases[0].store(true, Ordering::SeqCst);
    within_timeout("the first execution", NESTED_TIMEOUT, move || first.wait());
    assert!(command.is_executing(), "the second execution is in flight");
    // A call from the completion message still covers the first execution.
    assert_eq!(*inside.lock().unwrap(), None);

    let second = command.when_idle();
    assert_eq!(second.try_get(), None);
    releases[1].store(true, Ordering::SeqCst);
    within_timeout("the second execution", NESTED_TIMEOUT, move || {
        second.wait()
    });
    assert!(!command.is_executing());
}

#[test]
fn when_idle_after_dispose_covers_the_execution_and_each_caller_has_its_own_handle() {
    let (command, release) = gated_async_command();
    command.execute();
    let before = command.when_idle();
    drop(command.when_idle());
    // `resolve` is public. It settles one caller's handle and no other.
    assert!(command.when_idle().resolve(()));
    command.dispose();
    let after = command.when_idle();

    assert!(command.is_executing());
    assert_eq!(before.try_get(), None);
    assert_eq!(after.try_get(), None);

    release.store(true, Ordering::SeqCst);
    within_timeout("a disposed command", NESTED_TIMEOUT, move || {
        before.wait();
        after.wait();
    });
    assert!(!command.is_executing());
}

#[test]
fn when_idle_covers_every_execution_that_is_executing_reported() {
    // Another thread that reads `is_executing` as true must find the settlement
    // of that execution, not the one before it.
    let (runs, ends) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let command = AsyncRelayCommand::new({
        let runs = runs.clone();
        move |_| {
            runs.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });
    let _subscription = command.can_execute_changed().subscribe({
        let (command, ends) = (command.clone(), ends.clone());
        move |_| {
            if !command.is_executing() {
                ends.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let stop = Arc::new(AtomicBool::new(false));
    let observer = std::thread::spawn({
        let (command, ends, stop) = (command.clone(), ends.clone(), stop.clone());
        move || {
            let mut early = 0;
            while !stop.load(Ordering::SeqCst) {
                let ended = ends.load(Ordering::SeqCst);
                if command.is_executing() {
                    command.when_idle().wait();
                    early += usize::from(ends.load(Ordering::SeqCst) == ended);
                }
            }
            early
        }
    });
    for _ in 0..2_000 {
        command.execute();
        command.when_idle().wait();
    }
    stop.store(true, Ordering::SeqCst);
    assert_eq!(observer.join().unwrap(), 0);
    assert_eq!(runs.load(Ordering::SeqCst), 2_000);
}

#[test]
fn when_idle_resolves_although_a_can_execute_changed_subscriber_panics() {
    let command = AsyncRelayCommand::new(|_| Ok(()));
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let _subscription = command.can_execute_changed().subscribe(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        panic!("the subscriber panics");
    });
    command.execute();
    let settled = command.when_idle();
    within_timeout("a panicking subscriber", NESTED_TIMEOUT, move || {
        settled.wait()
    });
    assert!(!command.is_executing());
    assert_eq!(calls.load(Ordering::SeqCst), 2, "start and completion");
}

/// Starts an execution of `command` whose first `when_idle` handle has a
/// continuation that waits until `holds` is false. Returns a second handle.
fn hold_a_continuation(
    command: &AsyncRelayCommand,
    release: &AtomicBool,
    holds: impl Fn() -> bool + Send + 'static,
) -> vmx::AsyncValue<()> {
    let first = command.when_idle().map(move |()| {
        while holds() {
            std::thread::sleep(Duration::from_millis(1));
        }
    });
    drop(first);
    let second = command.when_idle();
    release.store(true, Ordering::SeqCst);
    second
}

#[test]
fn a_when_idle_continuation_runs_after_every_handle_has_resolved() {
    let (command, release) = gated_async_command();
    command.execute();
    let third = command.when_idle();
    let second = hold_a_continuation(&command, &release, move || third.try_get().is_none());
    within_timeout(
        "a continuation that waits for another handle",
        NESTED_TIMEOUT,
        move || second.wait(),
    );
}

#[test]
fn a_when_idle_continuation_does_not_hold_back_the_result_of_the_execution() {
    // The error stream of a fire-and-forget execution.
    let (release, failed) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let released = release.clone();
    let failing = AsyncRelayCommand::new(move |_| {
        while !released.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(VmxError::Other("boom".into()))
    });
    let seen = failed.clone();
    let _subscription = failing.error_stream().subscribe(move |_| {
        seen.store(true, Ordering::SeqCst);
    });
    failing.execute();
    let held = failed.clone();
    hold_a_continuation(&failing, &release, move || !held.load(Ordering::SeqCst));
    eventually("the error", || failed.load(Ordering::SeqCst));

    // The awaitable entry point.
    let (command, release) = gated_async_command();
    let start = vmx::Command::as_async(&command).expect("an async command has an entry point");
    let result = start();
    let held = result.clone();
    hold_a_continuation(&command, &release, move || held.try_get().is_none());
    let settled = within_timeout("the awaitable result", NESTED_TIMEOUT, move || {
        result.wait()
    });
    assert_eq!(settled, Ok(()));
}
