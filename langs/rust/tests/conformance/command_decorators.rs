use super::support::eventually;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use vmx::{
    AsyncRelayCommand, AsyncValue, Command, CompositeCommand, ConfirmationDecoratorCommand,
    DecoratorCommand, Message, MessageHub, RelayCommand, VmxError,
};

/// A confirmation that stays pending until the test settles `decision`, so
/// a declined decision is observed deterministically on the test thread.
fn decided_by(decision: &AsyncValue<bool>) -> impl Fn() -> AsyncValue<bool> + Send + Sync {
    let decision = decision.clone();
    move || decision.clone()
}

fn recording_command(
    log: Arc<Mutex<Vec<&'static str>>>,
    label: &'static str,
    enabled: bool,
) -> RelayCommand {
    RelayCommand::new(move || log.lock().unwrap().push(label)).with_can_execute(move || enabled)
}

/// CMDD-001 — CompositeCommand.CanExecute is OR over inner commands
#[test]
fn composite_command_can_execute_is_or() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let disabled = recording_command(log.clone(), "disabled", false);
    let enabled = recording_command(log, "enabled", true);

    assert!(CompositeCommand::from_commands(vec![disabled, enabled]).can_execute());

    let log = Arc::new(Mutex::new(Vec::new()));
    let both_disabled = CompositeCommand::from_commands(vec![
        recording_command(log.clone(), "first", false),
        recording_command(log, "second", false),
    ]);
    assert!(!both_disabled.can_execute());
}

/// CMDD-002 — CompositeCommand.Execute invokes only enabled inner commands
#[test]
fn composite_command_execute_invokes_only_enabled() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_command(log.clone(), "a", true);
    let b = recording_command(log.clone(), "b", false);
    let c = recording_command(log.clone(), "c", true);
    let command = CompositeCommand::from_commands(vec![a, b, c]);

    command.execute();

    assert_eq!(*log.lock().unwrap(), vec!["a", "c"]);
}

/// CMDD-020 — CompositeCommand stops at a child whose Execute panics
#[test]
fn composite_command_stops_at_a_child_whose_execute_panics() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_command(log.clone(), "a", true);
    let b = RelayCommand::new(|| panic!("b failed"));
    let c = recording_command(log.clone(), "c", true);
    let command = CompositeCommand::from_commands(vec![a, b, c]);

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| command.execute()));

    assert!(result.is_err());
    assert_eq!(*log.lock().unwrap(), vec!["a"]);
}

/// CMDD-003 — CompositeCommand propagates inner CanExecuteChanged
#[test]
fn composite_command_propagates_inner_can_execute_changed() {
    let trigger = MessageHub::new();
    let inner = RelayCommand::builder().trigger(trigger.clone()).build();
    let composite = CompositeCommand::from_commands(vec![inner]);
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_clone = fired.clone();
    let _subscription = composite.can_execute_changed().subscribe(move |_| {
        fired_clone.fetch_add(1, Ordering::SeqCst);
    });

    assert_eq!(fired.load(Ordering::SeqCst), 0);
    trigger.send(Message::Custom {
        sender_id: 0,
        sender_name: "trigger".into(),
        name: "fire".to_string(),
    });

    assert_eq!(fired.load(Ordering::SeqCst), 1);
}

/// CMDD-004 — DecoratorCommand.CanExecute is inner AND extra-predicate
#[test]
fn decorator_command_can_execute_is_inner_and_extra_predicate() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let inner = recording_command(log, "inner", true);
    let decorated =
        DecoratorCommand::new(inner.clone(), Some(|| false), None::<fn()>, None::<fn()>);
    assert!(!decorated.can_execute());

    let decorated = DecoratorCommand::new(inner, Some(|| true), None::<fn()>, None::<fn()>);
    assert!(decorated.can_execute());

    let log = Arc::new(Mutex::new(Vec::new()));
    for extra in [true, false] {
        let disabled_inner = recording_command(log.clone(), "disabled", false);
        let decorated = DecoratorCommand::new(
            disabled_inner,
            Some(move || extra),
            None::<fn()>,
            None::<fn()>,
        );
        assert!(
            !decorated.can_execute(),
            "disabled inner blocks regardless of extra predicate ({extra})"
        );
    }
}

/// CMDD-005 — DecoratorCommand.Execute invokes pre, inner, post in order
#[test]
fn decorator_command_execute_invokes_pre_inner_post() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let inner = recording_command(log.clone(), "inner", true);
    let pre_log = log.clone();
    let post_log = log.clone();
    let decorated = DecoratorCommand::new(
        inner,
        None::<fn() -> bool>,
        Some(move || pre_log.lock().unwrap().push("pre")),
        Some(move || post_log.lock().unwrap().push("post")),
    );

    decorated.execute();

    assert_eq!(*log.lock().unwrap(), vec!["pre", "inner", "post"]);
}

/// CMDD-006 — DecoratorCommand.Execute is no-op when CanExecute is false
#[test]
fn decorator_command_execute_noop_when_disabled() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let inner = recording_command(log.clone(), "inner", true);
    let decorated = DecoratorCommand::new(
        inner,
        Some(|| false),
        Some({
            let log = log.clone();
            move || log.lock().unwrap().push("pre")
        }),
        Some({
            let log = log.clone();
            move || log.lock().unwrap().push("post")
        }),
    );

    decorated.execute();

    assert!(log.lock().unwrap().is_empty());
}

/// CMDD-007 — ConfirmationDecoratorCommand invokes inner only when confirmed
#[test]
fn confirmation_decorator_invokes_inner_only_when_confirmed() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let yes =
        ConfirmationDecoratorCommand::new(recording_command(log.clone(), "yes", true), || {
            AsyncValue::ready(true)
        });
    let refusal = AsyncValue::pending();
    let no = ConfirmationDecoratorCommand::new(
        recording_command(log.clone(), "no", true),
        decided_by(&refusal),
    );

    let declined = no.execute_async();
    refusal.resolve(false);
    declined.join().unwrap();
    assert!(log.lock().unwrap().is_empty());

    yes.execute_async().join().unwrap();
    assert_eq!(*log.lock().unwrap(), vec!["yes"]);
}

#[test]
fn confirmation_decorator_awaits_pending_decision() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let decision = AsyncValue::pending();
    let pending_decision = decision.clone();
    let command = ConfirmationDecoratorCommand::new(
        recording_command(log.clone(), "confirmed", true),
        move || pending_decision.clone(),
    );

    let execution = command.execute_async();
    assert!(!execution.is_finished());
    assert!(log.lock().unwrap().is_empty());
    decision.resolve(true);
    assert!(execution.is_finished());
    execution.join().unwrap();

    assert_eq!(*log.lock().unwrap(), vec!["confirmed"]);
}

#[test]
fn pending_confirmation_uses_a_resolver_thread_continuation() {
    let execution_threads = Arc::new(Mutex::new(Vec::new()));
    let observed_threads = execution_threads.clone();
    let decision = AsyncValue::pending();
    let pending_decision = decision.clone();
    let command = ConfirmationDecoratorCommand::new(
        RelayCommand::new(move || {
            observed_threads
                .lock()
                .unwrap()
                .push(std::thread::current().id());
        }),
        move || pending_decision.clone(),
    );

    command.execute();
    assert_eq!(decision.pending_continuation_count(), 1);
    let resolving_thread = std::thread::current().id();
    decision.resolve(true);

    assert_eq!(*execution_threads.lock().unwrap(), vec![resolving_thread]);
}

#[test]
fn many_pending_confirmations_retain_one_continuation_each() {
    let decisions = (0..128).map(|_| AsyncValue::pending()).collect::<Vec<_>>();
    let command = ConfirmationDecoratorCommand::new(RelayCommand::noop(), {
        let decisions = Arc::new(Mutex::new(decisions.clone()));
        move || decisions.lock().unwrap().pop().unwrap()
    });

    for _ in 0..decisions.len() {
        command.execute();
    }

    assert!(decisions
        .iter()
        .all(|decision| decision.pending_continuation_count() == 1));
}

#[test]
fn confirmation_decorator_async_path_is_gated_before_confirming() {
    let confirms = Arc::new(AtomicUsize::new(0));
    let command = ConfirmationDecoratorCommand::new(
        recording_command(Arc::new(Mutex::new(Vec::new())), "disabled", false),
        {
            let confirms = confirms.clone();
            move || {
                confirms.fetch_add(1, Ordering::SeqCst);
                AsyncValue::ready(true)
            }
        },
    );

    command.execute_async().join().unwrap();

    assert_eq!(confirms.load(Ordering::SeqCst), 0);
}

#[test]
fn confirmation_decorator_async_path_propagates_inner_panic() {
    let command =
        ConfirmationDecoratorCommand::new(RelayCommand::new(|| panic!("inner boom")), || {
            AsyncValue::ready(true)
        });
    let errors = Arc::new(AtomicUsize::new(0));
    let errors_clone = errors.clone();
    let _subscription = command.error_stream().subscribe(move |_| {
        errors_clone.fetch_add(1, Ordering::SeqCst);
    });

    assert!(command.execute_async().join().is_err());
    assert_eq!(errors.load(Ordering::SeqCst), 0);
}

#[derive(Debug, PartialEq)]
struct ConfirmationPanicPayload(u32);

#[test]
fn confirmation_execution_join_preserves_the_original_panic_payload() {
    let command = ConfirmationDecoratorCommand::new(
        RelayCommand::new(|| std::panic::panic_any(ConfirmationPanicPayload(42))),
        || AsyncValue::ready(true),
    );

    let payload = command.execute_async().join().unwrap_err();
    let payload = payload
        .downcast::<ConfirmationPanicPayload>()
        .expect("join should retain the concrete panic payload");

    assert_eq!(*payload, ConfirmationPanicPayload(42));
}

/// CMDD-008 — ConfirmationDecoratorCommand.CanExecute delegates to inner
#[test]
fn confirmation_decorator_can_execute_delegates_to_inner() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let enabled =
        ConfirmationDecoratorCommand::new(recording_command(log.clone(), "x", true), || {
            AsyncValue::ready(true)
        });
    let disabled = ConfirmationDecoratorCommand::new(recording_command(log, "x", false), || {
        AsyncValue::ready(true)
    });

    assert!(enabled.can_execute());
    assert!(!disabled.can_execute());
}

/// CMDD-009 — Decorators compose (decorator of confirmation of relay)
#[test]
fn decorators_compose() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let relay = recording_command(log.clone(), "relay", true);
    let confirmation = ConfirmationDecoratorCommand::new(relay, || AsyncValue::ready(true));
    let decorated = DecoratorCommand::new(
        confirmation,
        None::<fn() -> bool>,
        None::<fn()>,
        None::<fn()>,
    );

    decorated.execute();

    assert!(eventually(SIGNAL_TIMEOUT, || !log
        .lock()
        .unwrap()
        .is_empty()));
    assert_eq!(*log.lock().unwrap(), vec!["relay"]);
}

/// CMDD-010 — ConfirmationDecoratorCommand surfaces fire-and-forget errors on `errors`
#[test]
fn confirmation_decorator_surfaces_fire_and_forget_errors() {
    let throwing = RelayCommand::new(|| panic!("inner boom"));
    let confirming = ConfirmationDecoratorCommand::new(throwing, || AsyncValue::ready(true));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let observed = errors.clone();
    let _subscription = confirming
        .error_stream()
        .subscribe(move |error| observed.lock().unwrap().push(error));

    confirming.execute();

    assert!(eventually(SIGNAL_TIMEOUT, || !errors
        .lock()
        .unwrap()
        .is_empty()));
    assert_eq!(
        *errors.lock().unwrap(),
        vec![VmxError::Other("command panicked: inner boom".to_string())]
    );

    let rejecting =
        ConfirmationDecoratorCommand::new(RelayCommand::noop(), || -> AsyncValue<bool> {
            std::panic::panic_any(String::from("confirm boom"))
        });
    let rejections = Arc::new(Mutex::new(Vec::new()));
    let observed = rejections.clone();
    let _rejections = rejecting
        .error_stream()
        .subscribe(move |error| observed.lock().unwrap().push(error));

    rejecting.execute();

    assert_eq!(
        *rejections.lock().unwrap(),
        vec![VmxError::Other(
            "command panicked: confirm boom".to_string()
        )]
    );
}

#[test]
fn confirmation_decorator_isolates_confirm_panics_by_execution_mode() {
    let fire_and_forget =
        ConfirmationDecoratorCommand::new(RelayCommand::noop(), || panic!("confirm boom"));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let observed = errors.clone();
    let _subscription = fire_and_forget
        .error_stream()
        .subscribe(move |error| observed.lock().unwrap().push(error));

    fire_and_forget.execute();

    assert_eq!(
        *errors.lock().unwrap(),
        vec![VmxError::Other(
            "command panicked: confirm boom".to_string()
        )]
    );

    let awaited =
        ConfirmationDecoratorCommand::new(RelayCommand::noop(), || panic!("awaited confirm boom"));
    assert!(awaited.execute_async().join().is_err());
}

#[test]
fn confirmation_decorator_disposal_stops_in_flight_and_late_emissions() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let decision = AsyncValue::pending();
    let pending_decision = decision.clone();
    let confirming = ConfirmationDecoratorCommand::new(
        recording_command(log.clone(), "confirmed", true),
        move || pending_decision.clone(),
    );
    #[allow(deprecated)]
    let errors = confirming.errors();
    let deliveries = Arc::new(AtomicUsize::new(0));
    let deliveries_inner = deliveries.clone();
    let _subscription = errors.subscribe(move |_| {
        deliveries_inner.fetch_add(1, Ordering::SeqCst);
    });

    let execution = confirming.execute_async();
    confirming.dispose();
    confirming.dispose();
    decision.resolve(true);
    execution.join().unwrap();
    errors.send(vmx::Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "late".to_string(),
    });
    confirming.execute();

    assert!(log.lock().unwrap().is_empty());
    assert_eq!(deliveries.load(Ordering::SeqCst), 0);
}

#[test]
fn confirmation_error_value_precedes_disposal_completion() {
    let confirming =
        ConfirmationDecoratorCommand::new(RelayCommand::new(|| panic!("inner boom")), || {
            AsyncValue::ready(true)
        });
    let events = Arc::new(Mutex::new(Vec::new()));
    let values = events.clone();
    let completion = events.clone();
    let _subscription = confirming.error_stream().subscribe_with_completion(
        move |_| values.lock().unwrap().push("value"),
        move || completion.lock().unwrap().push("completion"),
    );

    confirming.execute();
    assert!(eventually(SIGNAL_TIMEOUT, || !events
        .lock()
        .unwrap()
        .is_empty()));
    confirming.dispose();
    confirming.execute();

    assert_eq!(*events.lock().unwrap(), vec!["value", "completion"]);
}

/// CMD-008 — Confirm(delegate) is equivalent to explicit ConfirmationDecoratorCommand
#[test]
fn confirm_fluent_matches_explicit_confirmation_decorator() {
    let called = Arc::new(Mutex::new(0));
    let called_inner = called.clone();
    let command = RelayCommand::new(move || *called_inner.lock().unwrap() += 1);

    let confirmed = command.clone().confirm(|| AsyncValue::ready(true));
    let explicit = ConfirmationDecoratorCommand::new(command, || AsyncValue::ready(true));

    assert_eq!(confirmed.can_execute(), explicit.can_execute());
    confirmed.execute();
    explicit.execute();
    assert!(eventually(SIGNAL_TIMEOUT, || *called.lock().unwrap() == 2));

    let declined = Arc::new(Mutex::new(0));
    let declined_inner = declined.clone();
    let command = RelayCommand::new(move || *declined_inner.lock().unwrap() += 1);
    let refusal = AsyncValue::pending();
    let confirmed = command.clone().confirm(decided_by(&refusal));
    let explicit = ConfirmationDecoratorCommand::new(command, decided_by(&refusal));
    confirmed.execute();
    explicit.execute();
    refusal.resolve(false);
    assert_eq!(
        *declined.lock().unwrap(),
        0,
        "confirm resolving false must not execute the inner command"
    );

    let disabled = RelayCommand::new(|| {}).with_can_execute(|| false);
    let confirmed = disabled.clone().confirm(|| AsyncValue::ready(true));
    let explicit = ConfirmationDecoratorCommand::new(disabled, || AsyncValue::ready(true));
    assert!(!confirmed.can_execute());
    assert_eq!(confirmed.can_execute(), explicit.can_execute());
}

/// CMD-009 — PrecedeWith(other) is equivalent to CompositeCommand(other, receiver)
#[test]
fn precede_with_runs_other_before_receiver() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let left_order = order.clone();
    let right_order = order.clone();
    let receiver = RelayCommand::new(move || right_order.lock().unwrap().push("receiver"));
    let other = RelayCommand::new(move || left_order.lock().unwrap().push("other"));

    receiver.precede_with(other).execute();

    assert_eq!(*order.lock().unwrap(), vec!["other", "receiver"]);
}

/// CMD-010 — SucceedWith(other) is equivalent to CompositeCommand(receiver, other)
#[test]
fn succeed_with_runs_receiver_before_other() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let receiver_order = order.clone();
    let other_order = order.clone();
    let receiver = RelayCommand::new(move || receiver_order.lock().unwrap().push("receiver"));
    let other = RelayCommand::new(move || other_order.lock().unwrap().push("other"));

    receiver.succeed_with(other).execute();

    assert_eq!(*order.lock().unwrap(), vec!["receiver", "other"]);
}

/// CMD-011 — WrapWith(predicate?, pre?, post?) is equivalent to explicit DecoratorCommand
#[test]
fn wrap_with_runs_pre_inner_post_with_predicate() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let inner_order = order.clone();
    let pre_order = order.clone();
    let post_order = order.clone();
    let command = RelayCommand::new(move || inner_order.lock().unwrap().push("inner"));

    command
        .wrap_with(
            Some(|| true),
            Some(move || pre_order.lock().unwrap().push("pre")),
            Some(move || post_order.lock().unwrap().push("post")),
        )
        .execute();

    assert_eq!(*order.lock().unwrap(), vec!["pre", "inner", "post"]);

    let blocked_order = Arc::new(Mutex::new(Vec::new()));
    let (inner_order, pre_order, post_order) = (
        blocked_order.clone(),
        blocked_order.clone(),
        blocked_order.clone(),
    );
    let blocked = RelayCommand::new(move || inner_order.lock().unwrap().push("inner")).wrap_with(
        Some(|| false),
        Some(move || pre_order.lock().unwrap().push("pre")),
        Some(move || post_order.lock().unwrap().push("post")),
    );
    assert!(!blocked.can_execute());
    blocked.execute();
    assert!(
        blocked_order.lock().unwrap().is_empty(),
        "a false predicate blocks pre, inner, and post"
    );

    let transparent_order = Arc::new(Mutex::new(Vec::new()));
    for enabled in [true, false] {
        let inner_order = transparent_order.clone();
        let inner = RelayCommand::new(move || inner_order.lock().unwrap().push("inner"))
            .with_can_execute(move || enabled);
        let transparent = inner
            .clone()
            .wrap_with(None::<fn() -> bool>, None::<fn()>, None::<fn()>);
        let explicit =
            DecoratorCommand::new(inner, None::<fn() -> bool>, None::<fn()>, None::<fn()>);
        assert_eq!(transparent.can_execute(), enabled);
        assert_eq!(transparent.can_execute(), explicit.can_execute());
        transparent.execute();
    }
    assert_eq!(
        *transparent_order.lock().unwrap(),
        vec!["inner"],
        "an all-absent wrap is a transparent decorator"
    );
}

/// CMDD-011 — Disposed composite and decorator commands are inert
#[test]
fn disposed_composite_and_decorator_commands_are_inert() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let a = recording_command(log.clone(), "a", true);
    let composite =
        CompositeCommand::from_commands(vec![a.clone(), recording_command(log.clone(), "b", true)]);
    let composite_clone = composite.clone();
    composite.dispose();
    composite.dispose();

    assert!(
        !composite_clone.can_execute(),
        "clones share disposal state"
    );
    composite_clone.execute();

    let inner = recording_command(log.clone(), "inner", true);
    let (pre_log, post_log, predicate_log) = (log.clone(), log.clone(), log.clone());
    let decorator = DecoratorCommand::new(
        inner.clone(),
        Some(move || {
            predicate_log.lock().unwrap().push("predicate");
            true
        }),
        Some(move || pre_log.lock().unwrap().push("pre")),
        Some(move || post_log.lock().unwrap().push("post")),
    );
    let decorator_clone = decorator.clone();
    decorator.dispose();
    decorator.dispose();

    assert!(!decorator_clone.can_execute());
    decorator_clone.execute();
    assert!(log.lock().unwrap().is_empty());

    a.execute();
    inner.execute();
    assert_eq!(*log.lock().unwrap(), vec!["a", "inner"]);
}

/// Disposing a composite releases its child subscriptions and completes its
/// own change hub after one notification; the children's hubs stay open.
#[test]
fn composite_disposal_completes_only_its_own_change_hub() {
    let child = RelayCommand::noop();
    let composite = CompositeCommand::from_commands(vec![child.clone()]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let (values, completions) = (events.clone(), events.clone());
    let _subscription = composite.can_execute_changed().subscribe_with_completion(
        move |_| values.lock().unwrap().push("value"),
        move || completions.lock().unwrap().push("completion"),
    );
    let child_events = Arc::new(AtomicUsize::new(0));
    let child_events_inner = child_events.clone();
    let _child_subscription = child.can_execute_changed().subscribe(move |_| {
        child_events_inner.fetch_add(1, Ordering::SeqCst);
    });

    composite.dispose();
    child.raise_can_execute_changed();

    assert_eq!(*events.lock().unwrap(), vec!["value", "completion"]);
    assert_eq!(child_events.load(Ordering::SeqCst), 1);
}

/// CMDD-012 — Disposed confirmation decorators are inert, including a pending confirmation
#[test]
fn disposed_confirmation_decorator_is_inert_including_pending_confirmations() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let confirms = Arc::new(AtomicUsize::new(0));
    let confirms_inner = confirms.clone();
    let disposed_first = ConfirmationDecoratorCommand::new(
        recording_command(log.clone(), "never", true),
        move || {
            confirms_inner.fetch_add(1, Ordering::SeqCst);
            AsyncValue::ready(true)
        },
    );
    disposed_first.dispose();
    assert!(!disposed_first.can_execute());
    disposed_first.execute();
    disposed_first.execute_async().join().unwrap();
    assert_eq!(confirms.load(Ordering::SeqCst), 0);

    // A Rust confirmation settles faulted when the mapper producing it
    // panics (ADR-0138); `None` below drives that faulted case.
    for outcome in [Some(true), Some(false), None] {
        let inner = recording_command(log.clone(), "inner", true);
        let gate = AsyncValue::<()>::pending();
        let decision: AsyncValue<bool> = gate.map(move |()| match outcome {
            Some(confirmed) => confirmed,
            None => panic!("confirm faulted"),
        });
        let pending = decision.clone();
        let confirming = ConfirmationDecoratorCommand::new(inner.clone(), move || pending.clone());
        let deliveries = Arc::new(AtomicUsize::new(0));
        let deliveries_inner = deliveries.clone();
        let _subscription = confirming.error_stream().subscribe(move |_| {
            deliveries_inner.fetch_add(1, Ordering::SeqCst);
        });

        confirming.execute();
        confirming.clone().dispose();
        // Resolve on another thread after dispose() has returned.
        std::thread::spawn(move || {
            gate.resolve(());
        })
        .join()
        .unwrap();
        if outcome.is_none() {
            assert!(
                decision.try_result().is_some_and(|result| result.is_err()),
                "the faulted case settled as panicked"
            );
        }

        assert!(log.lock().unwrap().is_empty(), "outcome = {outcome:?}");
        assert_eq!(
            deliveries.load(Ordering::SeqCst),
            0,
            "outcome = {outcome:?}"
        );
        // The inner command was not disposed.
        assert!(inner.can_execute(), "outcome = {outcome:?}");
        inner.execute();
        assert_eq!(
            log.lock().unwrap().drain(..).collect::<Vec<_>>(),
            vec!["inner"]
        );
    }
}

/// CMDD-012 — Disposal while an awaited confirmation is pending starts no inner work
///
/// `execute_async()` re-checks disposal after the confirmation resolves,
/// separately from the fire-and-forget `execute()` path above (#1077).
#[test]
fn disposal_during_a_pending_awaited_confirmation_runs_no_inner_command() {
    let log = Arc::new(Mutex::new(Vec::new()));
    // `None` drives the faulted confirmation, as in the test above.
    for outcome in [Some(true), Some(false), None] {
        let inner = recording_command(log.clone(), "inner", true);
        let gate = AsyncValue::<()>::pending();
        let decision: AsyncValue<bool> = gate.map(move |()| match outcome {
            Some(confirmed) => confirmed,
            None => panic!("confirm faulted"),
        });
        let pending = decision.clone();
        let confirming = ConfirmationDecoratorCommand::new(inner.clone(), move || pending.clone());
        let deliveries = Arc::new(AtomicUsize::new(0));
        let deliveries_inner = deliveries.clone();
        let _subscription = confirming.error_stream().subscribe(move |_| {
            deliveries_inner.fetch_add(1, Ordering::SeqCst);
        });

        let execution = confirming.execute_async();
        assert!(!execution.is_finished(), "outcome = {outcome:?}");
        confirming.clone().dispose();
        // Resolve on another thread after dispose() has returned.
        std::thread::spawn(move || {
            gate.resolve(());
        })
        .join()
        .unwrap();

        let result = execution.join();
        match outcome {
            Some(_) => assert!(result.is_ok(), "outcome = {outcome:?}"),
            // The awaiter receives the confirmation's panic (ADR-0138).
            None => assert!(result.is_err(), "the faulted case settled as panicked"),
        }
        assert!(log.lock().unwrap().is_empty(), "outcome = {outcome:?}");
        assert_eq!(
            deliveries.load(Ordering::SeqCst),
            0,
            "outcome = {outcome:?}"
        );
        // The inner command was not disposed.
        assert!(inner.can_execute(), "outcome = {outcome:?}");
    }
}

/// CMDD-012 — A confirmation resolving on another thread while the decorator is
/// being disposed runs the inner command at most once.
///
/// Stress coverage only: it passes without the post-confirmation disposal
/// re-checks. `disposed_confirmation_decorator_is_inert_including_pending_confirmations`
/// guards the `execute()` re-check, and
/// `disposal_during_a_pending_awaited_confirmation_runs_no_inner_command`
/// guards the `execute_async()` re-check.
#[test]
fn confirmation_resolving_while_disposing_runs_the_inner_command_at_most_once() {
    for _ in 0..200 {
        let runs = Arc::new(AtomicUsize::new(0));
        let runs_inner = runs.clone();
        let inner = RelayCommand::new(move || {
            runs_inner.fetch_add(1, Ordering::SeqCst);
        });
        let decision = AsyncValue::pending();
        let pending = decision.clone();
        let confirming = ConfirmationDecoratorCommand::new(inner, move || pending.clone());
        confirming.execute();

        let start = Arc::new(std::sync::Barrier::new(2));
        let resolver = {
            let start = start.clone();
            std::thread::spawn(move || {
                start.wait();
                decision.resolve(true);
            })
        };
        start.wait();
        confirming.dispose();
        resolver.join().unwrap();

        assert!(runs.load(Ordering::SeqCst) <= 1);
        assert!(!confirming.can_execute());
    }
}

/// CMDD-011 — Disposing a decorator or confirmation decorator leaves the inner
/// command's change hub open and sends its subscribers nothing
#[test]
fn decorator_disposal_leaves_the_inner_change_hub_open() {
    let inner = RelayCommand::noop();
    let events = Arc::new(Mutex::new(Vec::new()));
    let (values, completions) = (events.clone(), events.clone());
    let _subscription = inner.can_execute_changed().subscribe_with_completion(
        move |_| values.lock().unwrap().push("value"),
        move || completions.lock().unwrap().push("completion"),
    );
    let decorator = DecoratorCommand::new(
        inner.clone(),
        None::<fn() -> bool>,
        None::<fn()>,
        None::<fn()>,
    );
    let confirming = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));

    decorator.dispose();
    confirming.dispose();
    inner.raise_can_execute_changed();

    assert_eq!(*events.lock().unwrap(), vec!["value"]);
}

/// CMDD-013 — Disposal during execution admits no later inner work
#[test]
fn disposal_during_execution_admits_no_later_inner_work() {
    // A composite whose first child disposes it runs no later child.
    let log = Arc::new(Mutex::new(Vec::new()));
    let holder: Arc<Mutex<Option<CompositeCommand>>> = Arc::new(Mutex::new(None));
    let first = RelayCommand::new({
        let (log, holder) = (log.clone(), holder.clone());
        move || {
            log.lock().unwrap().push("first");
            if let Some(composite) = holder.lock().unwrap().as_ref() {
                composite.dispose();
            }
        }
    });
    let composite = CompositeCommand::from_commands(vec![
        first,
        recording_command(log.clone(), "second", true),
    ]);
    *holder.lock().unwrap() = Some(composite.clone());
    composite.execute();
    assert_eq!(*log.lock().unwrap(), vec!["first"]);

    // A decorator disposed by its extra predicate runs neither hook nor inner.
    let log = Arc::new(Mutex::new(Vec::new()));
    let slot: Arc<Mutex<Option<DecoratorCommand<RelayCommand>>>> = Arc::new(Mutex::new(None));
    let decorator = DecoratorCommand::new(
        recording_command(log.clone(), "inner", true),
        Some({
            let slot = slot.clone();
            move || {
                if let Some(decorator) = slot.lock().unwrap().as_ref() {
                    decorator.dispose();
                }
                true
            }
        }),
        Some({
            let log = log.clone();
            move || log.lock().unwrap().push("pre")
        }),
        Some({
            let log = log.clone();
            move || log.lock().unwrap().push("post")
        }),
    );
    *slot.lock().unwrap() = Some(decorator.clone());
    decorator.execute();
    assert!(log.lock().unwrap().is_empty());

    // A decorator disposed by its pre-action skips the inner but runs post once.
    let log = Arc::new(Mutex::new(Vec::new()));
    let slot: Arc<Mutex<Option<DecoratorCommand<RelayCommand>>>> = Arc::new(Mutex::new(None));
    let decorator = DecoratorCommand::new(
        recording_command(log.clone(), "inner", true),
        None::<fn() -> bool>,
        Some({
            let (log, slot) = (log.clone(), slot.clone());
            move || {
                log.lock().unwrap().push("pre");
                if let Some(decorator) = slot.lock().unwrap().as_ref() {
                    decorator.dispose();
                }
            }
        }),
        Some({
            let log = log.clone();
            move || log.lock().unwrap().push("post")
        }),
    );
    *slot.lock().unwrap() = Some(decorator.clone());
    decorator.execute();
    decorator.execute();
    assert_eq!(*log.lock().unwrap(), vec!["pre", "post"]);
}

// ---------------------------------------------------------------------------
// AsyncRelayCommand participates in the base Command contract (#344): spec
// chapter 4 declares IAsyncCommand : ICommand; no new conformance ID. Waits use
// channels; the timeout is only a hang guard.
// ---------------------------------------------------------------------------

const SIGNAL_TIMEOUT: Duration = Duration::from_secs(10);

/// An async command whose body reports start, waits for release, then reports done.
struct GatedAsync {
    command: AsyncRelayCommand,
    started: mpsc::Receiver<()>,
    release: mpsc::Sender<()>,
    done: mpsc::Receiver<()>,
}

fn gated_async(result: fn() -> vmx::VmxResult<()>) -> GatedAsync {
    let (started_tx, started) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let (done_tx, done) = mpsc::channel();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let done_tx = Mutex::new(done_tx);
    let command = AsyncRelayCommand::new(move |_token| {
        started_tx.lock().unwrap().send(()).unwrap();
        release_rx
            .lock()
            .unwrap()
            .recv_timeout(SIGNAL_TIMEOUT)
            .unwrap();
        done_tx.lock().unwrap().send(()).unwrap();
        result()
    });
    GatedAsync {
        command,
        started,
        release,
        done,
    }
}

/// Signals every eligibility change; execution end is announced after the
/// admission epoch resets, so it is a deterministic "finished" marker.
fn eligibility_signal(command: &AsyncRelayCommand) -> (mpsc::Receiver<()>, vmx::Subscription) {
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let subscription = command
        .can_execute_changed()
        .subscribe(move |_| tx.lock().unwrap().send(()).unwrap());
    (rx, subscription)
}

fn run_to_completion(command: &AsyncRelayCommand, dispatch: impl FnOnce()) {
    let (changed, _subscription) = eligibility_signal(command);
    dispatch();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap(); // admission
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap(); // completion
}

#[test]
fn async_relay_command_is_usable_as_dyn_command_and_in_wrappers() {
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = {
        let runs = runs.clone();
        move || {
            let runs = runs.clone();
            AsyncRelayCommand::new(move |_token| {
                runs.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        }
    };

    let as_dyn: Arc<dyn Command> = Arc::new(counted());
    assert!(as_dyn.can_execute());

    let inner = counted();
    let composite = CompositeCommand::new(vec![Arc::new(inner.clone()) as Arc<dyn Command>]);
    run_to_completion(&inner, || composite.execute());

    let inner = counted();
    let pre_post = Arc::new(Mutex::new(Vec::new()));
    let (pre_log, post_log) = (pre_post.clone(), pre_post.clone());
    let decorated = DecoratorCommand::new(
        inner.clone(),
        Some(|| true),
        Some(move || pre_log.lock().unwrap().push("pre")),
        Some(move || post_log.lock().unwrap().push("post")),
    );
    run_to_completion(&inner, || decorated.execute());
    assert_eq!(*pre_post.lock().unwrap(), vec!["pre", "post"]);

    let inner = counted();
    let confirmed = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    run_to_completion(&inner, || confirmed.execute());

    assert_eq!(runs.load(Ordering::SeqCst), 3);
}

#[test]
fn trait_execute_returns_while_async_body_is_pending() {
    let gated = gated_async(|| Ok(()));
    let (changed, _subscription) = eligibility_signal(&gated.command);

    Command::execute(&gated.command);

    gated.started.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert!(
        gated.command.is_executing(),
        "execute returned while the body is pending"
    );
    gated.release.send(()).unwrap();
    gated.done.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert!(!gated.command.is_executing());
}

#[test]
fn trait_eligibility_matches_inherent_before_during_and_after_execution() {
    let gated = gated_async(|| Ok(()));
    let command = &gated.command;
    let as_trait: &dyn Command = command;
    let (changed, _subscription) = eligibility_signal(command);

    assert_eq!(
        as_trait.can_execute(),
        AsyncRelayCommand::can_execute(command)
    );
    assert!(as_trait.can_execute());
    // Same hub identity: a message sent on the inherent hub reaches a
    // subscriber of the trait hub.
    let (probe_tx, probe) = mpsc::channel();
    let probe_tx = Mutex::new(probe_tx);
    let _probe = as_trait.can_execute_changed().subscribe(move |message| {
        if let Message::Custom { name, .. } = message {
            if name == "identity-probe" {
                probe_tx.lock().unwrap().send(()).unwrap();
            }
        }
    });
    AsyncRelayCommand::can_execute_changed(command).send(Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: "identity-probe".to_string(),
    });
    probe.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap(); // the probe itself

    as_trait.execute();
    gated.started.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert_eq!(
        as_trait.can_execute(),
        AsyncRelayCommand::can_execute(command)
    );
    assert!(!as_trait.can_execute());

    gated.release.send(()).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert_eq!(
        as_trait.can_execute(),
        AsyncRelayCommand::can_execute(command)
    );
    assert!(as_trait.can_execute());
}

#[test]
fn trait_execute_reports_a_fault_once_on_the_error_stream() {
    let gated = gated_async(|| Err(VmxError::Other("boom".to_string())));
    let faults = Arc::new(Mutex::new(Vec::new()));
    let counted = faults.clone();
    let _faults = gated
        .command
        .error_stream()
        .subscribe(move |error| counted.lock().unwrap().push(error));
    let (changed, _subscription) = eligibility_signal(&gated.command);

    Command::execute(&gated.command);
    gated.started.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    gated.release.send(()).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    // The fault follows the completion notification (CMD-020).
    assert!(eventually(SIGNAL_TIMEOUT, || !faults
        .lock()
        .unwrap()
        .is_empty()));

    assert_eq!(
        *faults.lock().unwrap(),
        vec![VmxError::Other("boom".to_string())]
    );
}

#[test]
fn trait_calls_on_a_clone_share_in_flight_state() {
    let gated = gated_async(|| Ok(()));
    let clone: Arc<dyn Command> = Arc::new(gated.command.clone());
    let (changed, _subscription) = eligibility_signal(&gated.command);

    clone.execute();
    gated.started.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert!(gated.command.is_executing());
    assert!(!clone.can_execute());
    clone.execute(); // rejected: the shared execution is still admitted

    gated.release.send(()).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    changed.recv_timeout(SIGNAL_TIMEOUT).unwrap();
    assert!(
        gated.started.try_recv().is_err(),
        "the second execute was not admitted"
    );
    assert!(clone.can_execute());
}

/// CMDD-013 — a panicking inner command still runs the post-action once
#[test]
fn panicking_inner_command_still_runs_the_post_action_once() {
    let posts = Arc::new(AtomicUsize::new(0));
    let decorator = DecoratorCommand::new(
        RelayCommand::new(|| panic!("inner failed")),
        None::<fn() -> bool>,
        None::<fn()>,
        Some({
            let posts = posts.clone();
            move || {
                posts.fetch_add(1, Ordering::SeqCst);
            }
        }),
    );

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decorator.execute()));

    assert!(result.is_err(), "the inner panic propagates");
    assert_eq!(posts.load(Ordering::SeqCst), 1);
}

/// CMDD-023 — the inner panic wins when the post-action also panics, and post runs once
#[test]
fn inner_failure_wins_when_post_also_fails() {
    let posts = Arc::new(AtomicUsize::new(0));
    let decorator = DecoratorCommand::new(
        RelayCommand::new(|| std::panic::panic_any(1_u8)),
        None::<fn() -> bool>,
        None::<fn()>,
        Some({
            let posts = posts.clone();
            move || {
                posts.fetch_add(1, Ordering::SeqCst);
                std::panic::panic_any(2_u8);
            }
        }),
    );

    let payload =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decorator.execute())).unwrap_err();

    assert_eq!(payload.downcast_ref::<u8>(), Some(&1));
    assert_eq!(posts.load(Ordering::SeqCst), 1);
}

/// CMDD-023 — the post-action's panic propagates when the inner command succeeds
#[test]
fn post_failure_propagates_when_inner_succeeds() {
    let decorator = DecoratorCommand::new(
        RelayCommand::new(|| {}),
        None::<fn() -> bool>,
        None::<fn()>,
        Some(|| std::panic::panic_any(2_u8)),
    );

    let payload =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| decorator.execute())).unwrap_err();

    assert_eq!(payload.downcast_ref::<u8>(), Some(&2));
}

/// CMDD-018 — `execute()` never runs the inner command inside its own call
#[test]
fn execute_never_runs_the_inner_command_inside_its_own_call() {
    thread_local! {
        static INSIDE_EXECUTE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    let (seen_sender, seen) = mpsc::channel();
    let inner = RelayCommand::new(move || {
        let _ = seen_sender.send(INSIDE_EXECUTE.with(std::cell::Cell::get));
    });
    let decorator = ConfirmationDecoratorCommand::new(inner, || AsyncValue::ready(true));

    INSIDE_EXECUTE.with(|inside| inside.set(true));
    decorator.execute();
    INSIDE_EXECUTE.with(|inside| inside.set(false));

    let inside = seen
        .recv_timeout(SIGNAL_TIMEOUT)
        .expect("the inner command ran");
    assert!(!inside, "the inner command ran inside the execute() call");
    assert!(
        seen.recv_timeout(Duration::from_millis(50)).is_err(),
        "the inner command ran exactly once"
    );
}

/// CMDD-019 — Disposing a live wrapper notifies the wrapper's change-hub
/// subscribers once; a second dispose and the inner subscribers get nothing
/// (#1459, ADR-0222)
#[test]
fn wrapper_disposal_notifies_wrapper_subscribers_once() {
    fn assert_once(wrapper: &dyn Command, inner: &RelayCommand, dispose: &dyn Fn()) {
        let wrapper_seen = Arc::new(Mutex::new(0usize));
        let inner_seen = Arc::new(Mutex::new(0usize));
        let (w, i) = (wrapper_seen.clone(), inner_seen.clone());
        let _wrapper_subscription = wrapper
            .can_execute_changed()
            .subscribe(move |_| *w.lock().unwrap() += 1);
        let _inner_subscription = inner
            .can_execute_changed()
            .subscribe(move |_| *i.lock().unwrap() += 1);

        dispose();
        dispose();

        assert_eq!(*wrapper_seen.lock().unwrap(), 1);
        assert_eq!(*inner_seen.lock().unwrap(), 0);
        assert!(!wrapper.can_execute());
    }

    let inner = RelayCommand::noop();
    let composite = CompositeCommand::from_commands(vec![inner.clone()]);
    assert_once(&composite, &inner, &|| composite.dispose());

    let inner = RelayCommand::noop();
    let decorator = DecoratorCommand::new(
        inner.clone(),
        None::<fn() -> bool>,
        None::<fn()>,
        None::<fn()>,
    );
    assert_once(&decorator, &inner, &|| decorator.dispose());

    let inner = RelayCommand::noop();
    let confirming = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    assert_once(&confirming, &inner, &|| confirming.dispose());
}

/// CMDD-019 — Disposing the inner command completes a decorator's change hub,
/// so a decorator subscriber still receives the inner completion (#1459,
/// ADR-0222)
#[test]
fn inner_disposal_completes_the_decorator_change_hub() {
    fn assert_completes(wrapper: &dyn Command, inner: &RelayCommand) {
        let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
        let (values, completions) = (events.clone(), events.clone());
        let _subscription = wrapper.can_execute_changed().subscribe_with_completion(
            move |_| values.lock().unwrap().push("value"),
            move || completions.lock().unwrap().push("completion"),
        );

        inner.dispose();

        assert_eq!(*events.lock().unwrap(), vec!["value", "completion"]);
    }

    let inner = RelayCommand::noop();
    let decorator = DecoratorCommand::new(
        inner.clone(),
        None::<fn() -> bool>,
        None::<fn()>,
        None::<fn()>,
    );
    assert_completes(&decorator, &inner);
    decorator.dispose();

    let inner = RelayCommand::noop();
    let confirming = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    assert_completes(&confirming, &inner);
    confirming.dispose();
}

/// CMDD-019 — Disposing an inner `AsyncRelayCommand` completes a decorator's
/// change hub once, so a decorator subscriber receives the inner completion
/// (spec/04 §8.4, Rust clause). Composite completion is not asserted for Rust,
/// because the Rust clause names only the decorator's change hub.
#[test]
fn inner_async_disposal_completes_the_decorator_change_hub_once() {
    fn assert_completes_once(wrapper: &dyn Command, dispose_inner: &dyn Fn()) {
        let completions = Arc::new(Mutex::new(0usize));
        let seen = completions.clone();
        let _subscription = wrapper
            .can_execute_changed()
            .subscribe_with_completion(|_| {}, move || *seen.lock().unwrap() += 1);

        dispose_inner();

        assert_eq!(*completions.lock().unwrap(), 1);
    }

    let inner = Arc::new(AsyncRelayCommand::noop());
    let decorator = DecoratorCommand::new(
        inner.clone(),
        None::<fn() -> bool>,
        None::<fn()>,
        None::<fn()>,
    );
    assert_completes_once(&decorator, &|| inner.dispose());
    decorator.dispose();

    let inner = Arc::new(AsyncRelayCommand::noop());
    let confirming = ConfirmationDecoratorCommand::new(inner.clone(), || AsyncValue::ready(true));
    assert_completes_once(&confirming, &|| inner.dispose());
    confirming.dispose();
}

/// CMDD-021 — A decorator reports its inner command's blocked reason
#[test]
fn decorator_reports_its_inner_blocked_reason() {
    let locked = || RelayCommand::noop().with_blocked_reason(|| Some("locked".to_string()));

    let decorated =
        DecoratorCommand::new(locked(), None::<fn() -> bool>, None::<fn()>, None::<fn()>);
    assert_eq!(decorated.blocked_reason().as_deref(), Some("locked"));
    decorated.dispose();
    assert_eq!(decorated.blocked_reason(), None);

    let confirming = ConfirmationDecoratorCommand::new(locked(), || AsyncValue::ready(true));
    assert_eq!(confirming.blocked_reason().as_deref(), Some("locked"));
    confirming.dispose();
    assert_eq!(confirming.blocked_reason(), None);
}

/// CMDD-022 — A composite reports a blocked reason only when every child is blocked
#[test]
fn composite_reports_a_reason_only_when_every_child_is_blocked() {
    let second_reason = Arc::new(Mutex::new(Some("b".to_string())));
    let first = RelayCommand::noop().with_blocked_reason(|| Some("a".to_string()));
    let second = RelayCommand::noop().with_blocked_reason({
        let second_reason = Arc::clone(&second_reason);
        move || second_reason.lock().unwrap().clone()
    });
    let composite = CompositeCommand::from_commands(vec![first, second.clone()]);

    assert!(!composite.can_execute());
    assert_eq!(composite.blocked_reason().as_deref(), Some("a"));

    *second_reason.lock().unwrap() = None;
    second.raise_can_execute_changed();

    assert!(composite.can_execute());
    assert_eq!(composite.blocked_reason(), None);
}

/// CMDD-022 — a child reason read that disposes the composite ends the read.
#[test]
fn composite_reads_no_later_child_reason_after_a_child_reason_disposes_it() {
    let slot = Arc::new(Mutex::new(std::sync::Weak::<CompositeCommand>::new()));
    let later_reads = Arc::new(AtomicUsize::new(0));
    let first = RelayCommand::noop()
        .with_can_execute(|| false)
        .with_blocked_reason({
            let slot = Arc::clone(&slot);
            move || {
                let composite = slot.lock().unwrap().upgrade();
                if let Some(composite) = composite {
                    composite.dispose();
                }
                None
            }
        });
    let second = RelayCommand::noop()
        .with_can_execute(|| false)
        .with_blocked_reason({
            let later_reads = Arc::clone(&later_reads);
            move || {
                later_reads.fetch_add(1, Ordering::SeqCst);
                Some("b".to_string())
            }
        });
    let composite = Arc::new(CompositeCommand::from_commands(vec![first, second]));
    *slot.lock().unwrap() = Arc::downgrade(&composite);

    assert_eq!(composite.blocked_reason(), None);
    assert_eq!(later_reads.load(Ordering::SeqCst), 0);
}
