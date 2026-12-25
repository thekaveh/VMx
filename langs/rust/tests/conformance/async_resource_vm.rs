use super::support::{eventually, wait_until};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use vmx::{
    AsyncResourceRetention, AsyncResourceState, AsyncResourceStatus, AsyncResourceVm, CompositeVm,
    ConstructionStatus, ManualDispatcher, Message, MessageHub, NullDispatcher, TreeNode,
    ViewModelType, VmNode, VmxError, VmxResult,
};

type ResultChannel = (Sender<VmxResult<i32>>, Receiver<VmxResult<i32>>);

fn channel() -> ResultChannel {
    mpsc::channel()
}

fn controlled_vm(
    receivers: Vec<Receiver<VmxResult<i32>>>,
    retention: AsyncResourceRetention,
    cleaned: Option<Arc<Mutex<Vec<i32>>>>,
) -> (AsyncResourceVm<i32>, Arc<AtomicUsize>) {
    let queue = Arc::new(Mutex::new(VecDeque::from(receivers)));
    let starts = Arc::new(AtomicUsize::new(0));
    let loader_starts = starts.clone();
    let cleanup = cleaned.map(|values| {
        Arc::new(move |value| values.lock().unwrap().push(value)) as Arc<dyn Fn(i32) + Send + Sync>
    });
    (
        AsyncResourceVm::with_options(
            "resource",
            move |_token| {
                let receiver = queue.lock().unwrap().pop_front().unwrap();
                loader_starts.fetch_add(1, Ordering::SeqCst);
                receiver
                    .recv()
                    .unwrap_or_else(|_| Err(VmxError::Other("loader channel closed".into())))
            },
            retention,
            cleanup,
        ),
        starts,
    )
}

type CapturedTokens = Arc<Mutex<Vec<vmx::CancellationToken>>>;

/// Like `controlled_vm`, but records each loader's cancellation token.
fn token_vm(
    receivers: Vec<Receiver<VmxResult<i32>>>,
    cleaned: Option<Arc<Mutex<Vec<i32>>>>,
) -> (AsyncResourceVm<i32>, Arc<AtomicUsize>, CapturedTokens) {
    let queue = Arc::new(Mutex::new(VecDeque::from(receivers)));
    let starts = Arc::new(AtomicUsize::new(0));
    let tokens: CapturedTokens = Arc::new(Mutex::new(Vec::new()));
    let loader_starts = starts.clone();
    let loader_tokens = tokens.clone();
    let cleanup = cleaned.map(|values| {
        Arc::new(move |value| values.lock().unwrap().push(value)) as Arc<dyn Fn(i32) + Send + Sync>
    });
    (
        AsyncResourceVm::with_options(
            "resource",
            move |token| {
                let receiver = queue.lock().unwrap().pop_front().unwrap();
                loader_tokens.lock().unwrap().push(token);
                loader_starts.fetch_add(1, Ordering::SeqCst);
                receiver
                    .recv()
                    .unwrap_or_else(|_| Err(VmxError::Other("loader channel closed".into())))
            },
            AsyncResourceRetention::DiscardPrevious,
            cleanup,
        ),
        starts,
        tokens,
    )
}

/// Counts property and command (`can_execute_changed`) notifications.
struct NotificationCounter {
    count: Arc<AtomicUsize>,
    _property: vmx::PropertyChangedSubscription,
    _commands: Vec<vmx::Subscription>,
}

impl NotificationCounter {
    fn new(vm: &AsyncResourceVm<i32>) -> Self {
        let count = Arc::new(AtomicUsize::new(0));
        let property = count.clone();
        let _property = vm.property_changed().subscribe(move |_| {
            property.fetch_add(1, Ordering::SeqCst);
        });
        let _commands = [
            vm.load_command().can_execute_changed(),
            vm.reload_command().can_execute_changed(),
            vm.cancel_command().can_execute_changed(),
        ]
        .into_iter()
        .map(|hub| {
            let counter = count.clone();
            hub.subscribe(move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect();
        Self {
            count,
            _property,
            _commands,
        }
    }

    fn get(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }
}

/// Asserts the command predicates that the current status allows: load only
/// from `Idle`, reload outside `Idle`, and cancel only in `Loading`.
fn assert_command_predicates(vm: &AsyncResourceVm<i32>) {
    let status = vm.resource_status();
    assert_eq!(
        vm.load_command().can_execute(),
        status == AsyncResourceStatus::Idle
    );
    assert_eq!(
        vm.reload_command().can_execute(),
        status != AsyncResourceStatus::Idle
    );
    assert_eq!(
        vm.cancel_command().can_execute(),
        status == AsyncResourceStatus::Loading
    );
}

/// ARES-001 — Initial state and command eligibility: the construction hint
#[test]
fn async_resource_construction_hint() {
    let plain =
        AsyncResourceVm::with_services("plain", MessageHub::new(), NullDispatcher::new(), |_| {
            Ok(1)
        });
    let hinted = AsyncResourceVm::with_hint(
        "hinted",
        "Orders",
        MessageHub::new(),
        NullDispatcher::new(),
        |_| Ok(1),
        AsyncResourceRetention::DiscardPrevious,
        None,
    );

    assert_eq!(plain.hint(), "");
    assert_eq!(hinted.hint(), "Orders");
}

/// ARES-001 — Initial state and command eligibility
#[test]
fn async_resource_initial_state_and_commands() {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm =
        AsyncResourceVm::with_services("resource", hub.clone(), NullDispatcher::new(), move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        });

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let state_notifications = recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(
                message,
                Message::PropertyChanged(change)
                    if change.sender_id == vm.id() && change.property_name == "state"
            )
        })
        .count();
    assert_eq!(state_notifications, 0);
    assert!(vm.load_command().can_execute());
    assert!(!vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
}

/// Counts the `state` property messages the VM published to its hub.
fn hub_state_count(recorder: &vmx::MessageRecorder, vm: &AsyncResourceVm<i32>) -> usize {
    recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(
                message,
                Message::PropertyChanged(change)
                    if change.sender_id == vm.id() && change.property_name == "state"
            )
        })
        .count()
}

/// ARES-002 — Successful load and ordinary state notification
#[test]
fn async_resource_success_notifies_loading_and_ready() {
    let (send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let recorder = vm.hub().record(1024);
    let changes = Arc::new(Mutex::new(Vec::new()));
    let seen = changes.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        seen.lock().unwrap().push(name.to_string());
    });

    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(
        hub_state_count(&recorder, &vm),
        1,
        "the Loading transition publishes one hub state pair"
    );
    send.send(Ok(42)).unwrap();
    load.join().unwrap().unwrap();

    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 42 });
    assert_eq!(
        hub_state_count(&recorder, &vm),
        2,
        "the Ready transition adds one hub state pair"
    );
    assert_eq!(*changes.lock().unwrap(), vec!["state", "state"]);
    assert!(!vm.load_command().can_execute());
    assert!(vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
}

#[test]
fn async_resource_is_an_ordinary_component_with_injected_services() {
    fn assert_component_contract<T: VmNode + TreeNode>() {}
    assert_component_contract::<AsyncResourceVm<i32>>();

    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm =
        AsyncResourceVm::with_services("resource", hub.clone(), NullDispatcher::new(), |_| Ok(42));

    assert_eq!(vm.name(), "resource");
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Idle);
    vm.construct().unwrap();
    vm.load_async().join().unwrap().unwrap();

    let state_changes = recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(
                message,
                Message::PropertyChanged(change)
                    if change.sender_id == vm.id() && change.property_name == "state"
            )
        })
        .count();
    assert_eq!(state_changes, 2);

    let parent = CompositeVm::<AsyncResourceVm<i32>>::new("parent");
    parent.add(vm.clone()).unwrap();
    assert_eq!(vm.parent_id(), Some(parent.id()));
    parent.select_component(&vm).unwrap();
    assert!(vm.is_current());
    assert_eq!(parent.current(), Some(vm.clone()));

    let successor = CompositeVm::<AsyncResourceVm<i32>>::new("successor");
    successor.add(vm.clone()).unwrap();
    assert!(parent.is_empty());
    assert_eq!(vm.parent_id(), Some(successor.id()));
    assert_eq!(successor.current(), None);
    assert!(!vm.is_current());
}

#[test]
fn async_resource_honors_component_dispatch_and_lifecycle_independence() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let dispatcher = ManualDispatcher::new();
    let starts = Arc::new(AtomicUsize::new(0));
    let observed_starts = starts.clone();
    let vm =
        AsyncResourceVm::with_services("resource", hub.clone(), dispatcher.clone(), move |_| {
            observed_starts.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        });

    vm.construct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Idle);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(dispatcher.queued_len(), 0);

    dispatcher.drain();
    vm.destruct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Idle);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    dispatcher.drain();
    let statuses = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change) => Some(change.status),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
            ConstructionStatus::Destructing,
            ConstructionStatus::Destructed,
        ]
    );
}

/// ARES-003 — Loader failure is error state, not command failure
#[test]
fn async_resource_failure_becomes_state() {
    let vm: AsyncResourceVm<i32> =
        AsyncResourceVm::new("resource", |_| Err(VmxError::Other("offline".into())));
    vm.load_async().join().unwrap().unwrap();
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Error);
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    assert!(vm.reload_command().can_execute());
}

/// ARES-003 — the fire-and-forget load reports the failure only as state.
#[test]
fn async_resource_command_failure_becomes_state_not_command_error() {
    let vm: AsyncResourceVm<i32> =
        AsyncResourceVm::new("resource", |_| Err(VmxError::Other("offline".into())));
    let command_errors = Arc::new(AtomicUsize::new(0));
    let observed = command_errors.clone();
    let _subscription = vm.load_command().error_stream().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    vm.load_command().execute();
    wait_until(Duration::from_secs(2), || {
        vm.resource_status() == AsyncResourceStatus::Error
    });

    match vm.state() {
        AsyncResourceState::Error {
            previous: None,
            error,
        } => assert_eq!(error.to_string(), "offline"),
        other => panic!("expected Error with no value, got {other:?}"),
    }
    wait_until(Duration::from_secs(2), || {
        vm.load_command().can_execute() || vm.reload_command().can_execute()
    });
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
    assert!(vm.reload_command().can_execute());
}

#[test]
fn async_resource_loader_panic_restores_stable_state_and_remains_retryable() {
    let attempt = Arc::new(AtomicUsize::new(0));
    let counter = attempt.clone();
    let vm = AsyncResourceVm::new("resource", move |_| {
        if counter.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("loader panic");
        }
        Ok(17)
    });

    let panic = vm
        .load_async()
        .join()
        .expect_err("the public load handle must preserve the loader panic");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"loader panic"));
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert!(vm.load_command().can_execute());

    vm.load_async().join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 17 });
}

/// ARES-004 — Retry replaces error with ready
#[test]
fn async_resource_retry_replaces_error() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Err(VmxError::Other("first".into()))).unwrap();
    first.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));

    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    assert_eq!(vm.error(), None);
    send2.send(Ok(7)).unwrap();
    reload.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 7 });
    assert_eq!(vm.error(), None);
}

/// ARES-005 — Cancellation restores idle without error
#[test]
fn async_resource_cancel_restores_idle() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let observed = cancelled.clone();
    let loader_started = started.clone();
    let vm: AsyncResourceVm<i32> = AsyncResourceVm::new("resource", move |token| loop {
        loader_started.store(true, Ordering::SeqCst);
        if token.is_cancelled() {
            observed.store(true, Ordering::SeqCst);
            return Err(VmxError::Other("cancelled".into()));
        }
        thread::sleep(Duration::from_millis(1));
    });
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || started.load(Ordering::SeqCst));
    vm.cancel_command().execute();
    load.join().unwrap().unwrap();
    wait_until(Duration::from_secs(2), || cancelled.load(Ordering::SeqCst));
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    vm.cancel();
    assert_eq!(vm.state(), AsyncResourceState::Idle);
}

/// ARES-005 — Cancelling a load started through the load command emits no
/// command error and restores Idle.
#[test]
fn async_resource_cancel_command_load_emits_no_command_error() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let started = Arc::new(AtomicBool::new(false));
    let observed = cancelled.clone();
    let loader_started = started.clone();
    let vm: AsyncResourceVm<i32> = AsyncResourceVm::new("resource", move |token| loop {
        loader_started.store(true, Ordering::SeqCst);
        if token.is_cancelled() {
            observed.store(true, Ordering::SeqCst);
            return Err(VmxError::Other("cancelled".into()));
        }
        thread::sleep(Duration::from_millis(1));
    });
    let command_errors = Arc::new(AtomicUsize::new(0));
    let counter = command_errors.clone();
    let _subscription = vm.load_command().error_stream().subscribe(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
    });

    vm.load_command().execute();
    wait_until(Duration::from_secs(2), || started.load(Ordering::SeqCst));
    vm.cancel_command().execute();
    wait_until(Duration::from_secs(2), || cancelled.load(Ordering::SeqCst));
    wait_until(Duration::from_secs(2), || {
        vm.state() == AsyncResourceState::Idle
    });
    thread::sleep(Duration::from_millis(20));

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
}

/// ARES-006 — Retained reload exposes and restores the previous value
#[test]
fn async_resource_retains_previous_through_cancel_and_failure() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (send3, receive3) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2, receive3],
        AsyncResourceRetention::RetainPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(3)).unwrap();
    first.join().unwrap().unwrap();

    let cancelled = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(
        vm.state(),
        AsyncResourceState::Loading { previous: Some(3) }
    );
    assert_eq!(vm.value(), Some(3));
    vm.cancel();
    cancelled.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 3 });
    assert!(
        cleaned.lock().unwrap().is_empty(),
        "cancellation restores the retained value without cleaning it"
    );

    let failed = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 3
    });
    send3.send(Err(VmxError::Other("refresh".into()))).unwrap();
    failed.join().unwrap().unwrap();
    assert_eq!(
        vm.state(),
        AsyncResourceState::Error {
            previous: Some(3),
            error: VmxError::Other("refresh".into()),
        }
    );
    drop(send2);
}

/// ARES-007 — Discard releases previous before loading
#[test]
fn async_resource_discard_cleans_at_reload_start() {
    let (send1, receive1) = channel();
    let (_send2, receive2) = channel();
    let (send3, receive3) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2, receive3],
        AsyncResourceRetention::DiscardPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(5)).unwrap();
    first.join().unwrap().unwrap();

    // Snapshot the cleanup list at each Loading notification of the reload.
    let observer = vm.clone();
    let loading_snapshots = Arc::new(Mutex::new(Vec::<Vec<i32>>::new()));
    let snapshots = loading_snapshots.clone();
    let seen_cleaned = cleaned.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        if name == "state" && observer.resource_status() == AsyncResourceStatus::Loading {
            snapshots
                .lock()
                .unwrap()
                .push(seen_cleaned.lock().unwrap().clone());
        }
    });

    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(*loading_snapshots.lock().unwrap(), vec![vec![5]]);
    assert_eq!(*cleaned.lock().unwrap(), vec![5]);
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    assert_eq!(vm.value(), None);
    vm.cancel();
    reload.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    let failed = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 3
    });
    send3.send(Err(VmxError::Other("offline".into()))).unwrap();
    failed.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    assert_eq!(vm.value(), None);
    assert_eq!(*cleaned.lock().unwrap(), vec![5]);
}

#[test]
fn replacement_cleanup_that_starts_reload_suppresses_superseded_notification() {
    let holder = Arc::new(Mutex::new(None::<AsyncResourceVm<i32>>));
    let next_value = Arc::new(AtomicUsize::new(0));
    let reentered = Arc::new(AtomicBool::new(false));
    let cleanup_holder = holder.clone();
    let cleanup_reentered = reentered.clone();
    let loader_next = next_value.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        move |_| Ok(loader_next.fetch_add(1, Ordering::SeqCst) as i32 + 1),
        AsyncResourceRetention::RetainPrevious,
        Some(Arc::new(move |value| {
            if value == 1 && !cleanup_reentered.swap(true, Ordering::SeqCst) {
                let vm = cleanup_holder.lock().unwrap().clone().unwrap();
                vm.reload_async().join().unwrap().unwrap();
            }
        })),
    );
    *holder.lock().unwrap() = Some(vm.clone());
    let changes = Arc::new(AtomicUsize::new(0));
    let observed = changes.clone();
    let _subscription = vm.property_changed().subscribe(move |_| {
        observed.fetch_add(1, Ordering::SeqCst);
    });

    vm.load_async().join().unwrap().unwrap();
    let baseline = changes.load(Ordering::SeqCst);
    vm.reload_async().join().unwrap().unwrap();

    assert_eq!(changes.load(Ordering::SeqCst) - baseline, 3);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 3 });
    assert_eq!(next_value.load(Ordering::SeqCst), 3);
}

/// ARES-008 — Overlap is latest-start-wins
#[test]
fn async_resource_latest_start_wins() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    let older = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let newer = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    older.join().unwrap().unwrap();
    send1.send(Ok(1)).unwrap();
    thread::sleep(Duration::from_millis(5));
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Loading);
    send2.send(Ok(2)).unwrap();
    newer.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
}

/// ARES-008 — the older loader is cancelled when the newer one is admitted,
/// and in either settle order only the newer outcome is visible; the older
/// completion produces no state or command notification.
#[test]
fn async_resource_older_loader_cancelled_and_its_completion_is_silent() {
    for newer_first in [false, true] {
        let (send1, receive1) = channel();
        let (send2, receive2) = channel();
        let (vm, starts, tokens) = token_vm(vec![receive1, receive2], None);
        let older = vm.load_async();
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 1
        });
        assert!(!tokens.lock().unwrap()[0].is_cancelled());
        let newer = vm.reload_async();
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 2
        });
        assert!(tokens.lock().unwrap()[0].is_cancelled());
        assert!(!tokens.lock().unwrap()[1].is_cancelled());
        older.join().unwrap().unwrap();
        let counter = NotificationCounter::new(&vm);

        if newer_first {
            send2
                .send(Err(VmxError::Other("newer failed".into())))
                .unwrap();
            newer.join().unwrap().unwrap();
            let settled = counter.get();
            send1.send(Ok(1)).unwrap();
            thread::sleep(Duration::from_millis(10));
            assert_eq!(counter.get(), settled);
            assert_eq!(vm.resource_status(), AsyncResourceStatus::Error);
        } else {
            send1
                .send(Err(VmxError::Other("older failed".into())))
                .unwrap();
            thread::sleep(Duration::from_millis(10));
            assert_eq!(counter.get(), 0, "older completion notified");
            assert_eq!(vm.resource_status(), AsyncResourceStatus::Loading);
            send2.send(Ok(2)).unwrap();
            newer.join().unwrap().unwrap();
            assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
        }
    }
}

/// ARES-009 — Stale success is cleaned without notification
#[test]
fn async_resource_stale_success_cleans_silently() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        Some(cleaned.clone()),
    );
    let changes = Arc::new(AtomicUsize::new(0));
    let count = changes.clone();
    let _subscription = vm.property_changed().subscribe(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let older = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let newer = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    older.join().unwrap().unwrap();
    send2.send(Ok(2)).unwrap();
    newer.join().unwrap().unwrap();
    let notifications = changes.load(Ordering::SeqCst);
    send1.send(Ok(1)).unwrap();
    wait_until(Duration::from_secs(2), || {
        cleaned.lock().unwrap().as_slice() == [1]
    });
    assert_eq!(changes.load(Ordering::SeqCst), notifications);
    assert_eq!(vm.value(), Some(2));
}

/// ARES-010 — Replacement and disposal cleanup exactly once
#[test]
fn async_resource_replacement_and_dispose_cleanup_once() {
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let values = Arc::new(AtomicUsize::new(0));
    let next = values.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        move |_| Ok(next.fetch_add(1, Ordering::SeqCst) as i32 + 1),
        AsyncResourceRetention::RetainPrevious,
        Some({
            let cleaned = cleaned.clone();
            Arc::new(move |value| cleaned.lock().unwrap().push(value))
        }),
    );
    vm.load_async().join().unwrap().unwrap();
    vm.reload_async().join().unwrap().unwrap();
    assert_eq!(*cleaned.lock().unwrap(), vec![1]);
    vm.dispose().unwrap();
    vm.dispose().unwrap();
    assert_eq!(*cleaned.lock().unwrap(), vec![1, 2]);
}

/// ARES-010 — without cleanup, neither a replaced nor the final value is
/// implicitly disposed (VM values stay in their own lifecycle state).
#[test]
fn async_resource_without_cleanup_disposes_no_value() {
    let produced = Arc::new(Mutex::new(Vec::<vmx::ComponentVm>::new()));
    let loader_produced = produced.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        move |_| {
            let value = vmx::ComponentVm::new("value");
            value.construct()?;
            loader_produced.lock().unwrap().push(value.clone());
            Ok(value)
        },
        AsyncResourceRetention::RetainPrevious,
        None,
    );
    vm.load_async().join().unwrap().unwrap();
    vm.reload_async().join().unwrap().unwrap();
    vm.dispose().unwrap();
    vm.dispose().unwrap();

    let produced = produced.lock().unwrap();
    assert_eq!(produced.len(), 2);
    for value in produced.iter() {
        assert_eq!(value.status(), ConstructionStatus::Constructed);
    }
}

#[test]
fn async_resource_cleanup_observes_the_terminal_component_boundary() {
    let holder = Arc::new(Mutex::new(None::<AsyncResourceVm<i32>>));
    let observed_status = Arc::new(Mutex::new(None));
    let construct_rejected = Arc::new(AtomicBool::new(false));
    let cleanup_holder = holder.clone();
    let cleanup_status = observed_status.clone();
    let cleanup_rejected = construct_rejected.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        |_| Ok(7),
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(move |_| {
            let vm = cleanup_holder.lock().unwrap().clone().unwrap();
            *cleanup_status.lock().unwrap() = Some(vm.status());
            cleanup_rejected.store(vm.construct().is_err(), Ordering::SeqCst);
        })),
    );
    let vm_hub_record = vm.hub().record(1024);
    *holder.lock().unwrap() = Some(vm.clone());
    vm.load_async().join().unwrap().unwrap();

    vm.dispose().unwrap();

    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(
        *observed_status.lock().unwrap(),
        Some(ConstructionStatus::Disposed)
    );
    assert!(construct_rejected.load(Ordering::SeqCst));
    assert!(
        !vm_hub_record.messages().into_iter().any(|message| matches!(
            message,
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Constructing
        ))
    );
}

#[test]
fn repeated_async_resource_dispose_returns_after_terminal_admission() {
    let (entered_send, entered_receive) = mpsc::channel();
    let (release_send, release_receive) = mpsc::channel();
    let release_receive = Arc::new(Mutex::new(release_receive));
    let cleanup_release = release_receive.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        |_| Ok(7),
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(move |_| {
            entered_send.send(()).unwrap();
            cleanup_release.lock().unwrap().recv().unwrap();
        })),
    );
    vm.load_async().join().unwrap().unwrap();

    let first_vm = vm.clone();
    let first = thread::spawn(move || first_vm.dispose());
    entered_receive
        .recv_timeout(Duration::from_secs(1))
        .expect("the first disposer must reach resource cleanup");

    vm.dispose().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Disposed);

    release_send.send(()).unwrap();
    first.join().unwrap().unwrap();
}

#[test]
fn resource_command_teardown_cannot_reopen_component_lifecycle() {
    let vm = AsyncResourceVm::new("resource", |_| Ok::<_, VmxError>(7));
    let callback_vm = vm.clone();
    let construct_rejected = Arc::new(AtomicBool::new(false));
    let callback_rejected = construct_rejected.clone();
    let _subscription = vm
        .cancel_command()
        .can_execute_changed()
        .subscribe(move |_| {
            callback_rejected.store(callback_vm.construct().is_err(), Ordering::SeqCst);
        });

    vm.dispose().unwrap();

    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert!(construct_rejected.load(Ordering::SeqCst));
}

#[test]
fn disposal_admission_snapshots_the_consumer_hook_before_command_teardown() {
    let vm = AsyncResourceVm::new("resource", |_| Ok::<_, VmxError>(7));
    let original_calls = Arc::new(AtomicUsize::new(0));
    let original_observed = Arc::clone(&original_calls);
    vm.on_dispose(move || {
        original_observed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });

    let replacement_calls = Arc::new(AtomicUsize::new(0));
    let replacement_observed = Arc::clone(&replacement_calls);
    let callback_vm = vm.clone();
    let _subscription = vm
        .cancel_command()
        .can_execute_changed()
        .subscribe(move |_| {
            let replacement_observed = Arc::clone(&replacement_observed);
            callback_vm.on_dispose(move || {
                replacement_observed.fetch_add(1, Ordering::SeqCst);
                Ok(())
            });
        });

    vm.dispose().unwrap();

    assert_eq!(original_calls.load(Ordering::SeqCst), 1);
    assert_eq!(replacement_calls.load(Ordering::SeqCst), 0);
}

/// ARES-011 — Dispose cancels and late work is inert
#[test]
fn async_resource_dispose_cancels_and_late_completion_is_inert() {
    let (send, receive) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive],
        AsyncResourceRetention::DiscardPrevious,
        Some(cleaned.clone()),
    );
    let changes = Arc::new(AtomicUsize::new(0));
    let count = changes.clone();
    let _subscription = vm.property_changed().subscribe(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    vm.dispose().unwrap();
    vm.dispose().unwrap();
    let notifications = changes.load(Ordering::SeqCst);
    assert!(!vm.load_command().can_execute());
    assert!(!vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
    load.join().unwrap().unwrap();
    send.send(Ok(9)).unwrap();
    wait_until(Duration::from_secs(2), || {
        cleaned.lock().unwrap().as_slice() == [9]
    });
    vm.load_async().join().unwrap().unwrap();
    vm.reload_async().join().unwrap().unwrap();
    vm.cancel();
    assert_eq!(changes.load(Ordering::SeqCst), notifications);
}

/// ARES-011 — a load started from an observer of the Disposed publication calls
/// no loader and leaves the state Idle.
#[test]
fn async_resource_load_from_disposed_observer_starts_no_loader() {
    let starts = Arc::new(AtomicUsize::new(0));
    let loader_starts = starts.clone();
    let vm = Arc::new(AsyncResourceVm::with_options(
        "resource",
        move |_token| {
            loader_starts.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        },
        AsyncResourceRetention::DiscardPrevious,
        None,
    ));
    let pending = Arc::new(Mutex::new(Vec::new()));
    let observer_vm = vm.clone();
    let observer_pending = pending.clone();
    let _subscription = vm.hub().subscribe(move |message| {
        if matches!(
            message,
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Disposed
        ) {
            observer_pending
                .lock()
                .unwrap()
                .push(observer_vm.load_async());
        }
    });

    vm.dispose().unwrap();
    let handles: Vec<_> = pending.lock().unwrap().drain(..).collect();
    assert_eq!(handles.len(), 1);
    for handle in handles {
        handle.join().unwrap().unwrap();
    }

    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(vm.state().status(), AsyncResourceStatus::Idle);
}

/// ARES-011 — the current loader's token is cancelled by disposal, and a late
/// success or failure produces no state, property, or command notification;
/// a late success is cleaned exactly once.
#[test]
fn async_resource_dispose_cancels_current_loader_token() {
    for late_success in [true, false] {
        let (send, receive) = channel();
        let cleaned = Arc::new(Mutex::new(Vec::new()));
        let (vm, starts, tokens) = token_vm(vec![receive], Some(cleaned.clone()));
        let load = vm.load_async();
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 1
        });
        let counter = NotificationCounter::new(&vm);
        assert!(!tokens.lock().unwrap()[0].is_cancelled());
        vm.dispose().unwrap();
        vm.dispose().unwrap();
        assert!(tokens.lock().unwrap()[0].is_cancelled());
        let state = vm.state();
        let notifications = counter.get();
        load.join().unwrap().unwrap();
        if late_success {
            send.send(Ok(9)).unwrap();
            wait_until(Duration::from_secs(2), || {
                cleaned.lock().unwrap().as_slice() == [9]
            });
        } else {
            send.send(Err(VmxError::Other("late".into()))).unwrap();
        }
        thread::sleep(Duration::from_millis(10));
        assert_eq!(counter.get(), notifications);
        assert_eq!(vm.state(), state);
        let expected: &[i32] = if late_success { &[9] } else { &[] };
        assert_eq!(cleaned.lock().unwrap().as_slice(), expected);
    }
}

/// Counts the async-command errors that the load and reload commands emit
/// while the returned subscriptions live.
fn reload_command_errors(
    vm: &AsyncResourceVm<i32>,
) -> (Arc<AtomicUsize>, Vec<vmx::ValueSubscription>) {
    let errors = Arc::new(AtomicUsize::new(0));
    let subscriptions = [vm.load_command(), vm.reload_command()]
        .into_iter()
        .map(|command| {
            let observed = errors.clone();
            command.error_stream().subscribe(move |_| {
                observed.fetch_add(1, Ordering::SeqCst);
            })
        })
        .collect();
    (errors, subscriptions)
}

/// ARES-012 — a current loader that returns `Err(VmxError::Cancelled)` on its
/// own ends an initial load in `Idle`, through `load_async` and the load
/// command, with no error state and no command error.
#[test]
fn async_resource_loader_cancellation_restores_idle_after_initial_load() {
    for through_command in [false, true] {
        let (send, receive) = channel();
        let (vm, starts, tokens) = token_vm(vec![receive], None);
        let command_errors = Arc::new(AtomicUsize::new(0));
        let observed = command_errors.clone();
        let _errors = vm.load_command().error_stream().subscribe(move |_| {
            observed.fetch_add(1, Ordering::SeqCst);
        });
        // A slow handler makes the load return only after it publishes the
        // restore, as it does after a loader failure.
        let delivered = Arc::new(AtomicUsize::new(0));
        let slow = delivered.clone();
        let _slow = vm.property_changed().subscribe(move |_| {
            thread::sleep(Duration::from_millis(30));
            slow.fetch_add(1, Ordering::SeqCst);
        });
        let cancel_changes = Arc::new(AtomicUsize::new(0));
        let cancel_observed = cancel_changes.clone();
        let _cancel_changes = vm
            .cancel_command()
            .can_execute_changed()
            .subscribe(move |_| {
                cancel_observed.fetch_add(1, Ordering::SeqCst);
            });

        let load = if through_command {
            vm.load_command().execute();
            None
        } else {
            Some(vm.load_async())
        };
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 1
        });
        assert!(!tokens.lock().unwrap()[0].is_cancelled());
        send.send(Err(VmxError::Cancelled)).unwrap();
        if let Some(load) = load {
            load.join().unwrap().unwrap();
            assert_eq!(
                delivered.load(Ordering::SeqCst),
                2,
                "load returned before the restore was published"
            );
            assert_eq!(cancel_changes.load(Ordering::SeqCst), 2);
        } else {
            wait_until(Duration::from_secs(2), || {
                delivered.load(Ordering::SeqCst) == 2
            });
            wait_until(Duration::from_secs(2), || vm.load_command().can_execute());
        }

        assert_eq!(vm.state(), AsyncResourceState::Idle);
        assert_eq!(vm.error(), None);
        assert_eq!(command_errors.load(Ordering::SeqCst), 0);
        assert!(vm.load_command().can_execute());
        assert!(!vm.reload_command().can_execute());
        assert!(!vm.cancel_command().can_execute());
    }
}

/// ARES-012 — a discard-mode reload from `Ready(oldValue)` that ends with the
/// loader's own cancellation restores `Idle`; the old value was cleaned once,
/// at reload start.
#[test]
fn async_resource_loader_cancellation_on_discard_reload_restores_idle() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts, tokens) = token_vm(vec![receive1, receive2], Some(cleaned.clone()));
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(5)).unwrap();
    first.join().unwrap().unwrap();

    let (command_errors, _error_subscriptions) = reload_command_errors(&vm);

    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert!(!tokens.lock().unwrap()[1].is_cancelled());
    send2.send(Err(VmxError::Cancelled)).unwrap();
    reload.join().unwrap().unwrap();

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(vm.error(), None);
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
    assert_eq!(*cleaned.lock().unwrap(), vec![5]);
    assert!(vm.load_command().can_execute());
    assert!(!vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
}

/// ARES-012 — a retained reload from `Ready(oldValue)` that ends with the
/// loader's own cancellation restores `Ready(oldValue)` and does not clean it.
#[test]
fn async_resource_loader_cancellation_on_retained_reload_restores_ready() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::RetainPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(3)).unwrap();
    first.join().unwrap().unwrap();

    let (command_errors, _error_subscriptions) = reload_command_errors(&vm);

    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Err(VmxError::Cancelled)).unwrap();
    reload.join().unwrap().unwrap();

    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 3 });
    assert_eq!(vm.error(), None);
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
    assert!(cleaned.lock().unwrap().is_empty());
    assert!(!vm.load_command().can_execute());
    assert!(vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
}

/// ARES-012 — a superseded loader that ends with `Err(VmxError::Cancelled)`
/// after a newer operation became current changes nothing and notifies
/// nothing; the newer operation stays current.
#[test]
fn async_resource_superseded_loader_cancellation_is_stale() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts, _tokens) = token_vm(vec![receive1, receive2], None);
    let older = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let newer = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    older.join().unwrap().unwrap();
    let counter = NotificationCounter::new(&vm);

    send1.send(Err(VmxError::Cancelled)).unwrap();
    thread::sleep(Duration::from_millis(10));
    assert_eq!(counter.get(), 0, "superseded cancellation notified");
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    assert!(vm.cancel_command().can_execute());

    send2.send(Ok(2)).unwrap();
    newer.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
}

#[test]
fn reentrant_disposal_during_loading_notification_prevents_loader_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let loader_calls = Arc::clone(&calls);
    let vm = AsyncResourceVm::new("resource", move |_| {
        loader_calls.fetch_add(1, Ordering::SeqCst);
        Ok(1)
    });
    let owner = Arc::new(Mutex::new(Some(vm.clone())));
    let callback_owner = Arc::clone(&owner);
    let _subscription = vm.property_changed().subscribe(move |name| {
        if name == "state" {
            callback_owner
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .dispose()
                .unwrap();
        }
    });

    vm.load_async().join().unwrap().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!vm.load_command().can_execute());
}

/// ARES-011 — command requery callbacks may dispose the VM without deadlocking.
#[test]
fn reentrant_disposal_during_command_requery_prevents_loader_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let loader_calls = Arc::clone(&calls);
    let vm = AsyncResourceVm::new("resource", move |_| {
        loader_calls.fetch_add(1, Ordering::SeqCst);
        Ok(1)
    });
    let callback_vm = vm.clone();
    let (disposed_send, disposed_receive) = mpsc::channel();
    let _subscription = vm.load_command().can_execute_changed().subscribe(move |_| {
        callback_vm.dispose().unwrap();
        let _ = disposed_send.send(());
    });

    let load = vm.load_async();

    assert!(
        disposed_receive
            .recv_timeout(Duration::from_millis(250))
            .is_ok(),
        "command callback deadlocked while re-entering AsyncResourceVm::dispose"
    );
    load.join().unwrap().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(!vm.load_command().can_execute());
}

#[test]
fn discard_cleanup_disposal_prevents_notification_and_loader_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let loader_calls = Arc::clone(&calls);
    let owner = Arc::new(Mutex::new(None::<AsyncResourceVm<i32>>));
    let cleanup_owner = Arc::clone(&owner);
    let vm = AsyncResourceVm::with_options(
        "resource",
        move |_| {
            loader_calls.fetch_add(1, Ordering::SeqCst);
            Ok(1)
        },
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(move |_| {
            cleanup_owner
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .dispose()
                .unwrap();
        })),
    );
    *owner.lock().unwrap() = Some(vm.clone());
    vm.load_async().join().unwrap().unwrap();
    let changes = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&changes);
    let _subscription = vm.property_changed().subscribe(move |name| {
        observed.lock().unwrap().push(name.to_string());
    });

    vm.reload_async().join().unwrap().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    // Only the disposal's own lifecycle notifications; no resource property.
    assert_eq!(*changes.lock().unwrap(), vec!["status", "is_constructed"]);
    assert!(!vm.load_command().can_execute());
}

#[test]
fn dropping_async_resource_releases_command_captures() {
    let marker = Arc::new(());
    let released = Arc::downgrade(&marker);
    let vm = AsyncResourceVm::new("resource", move |_| {
        let _keep_alive = &marker;
        Ok(1)
    });

    drop(vm);

    assert!(
        released.upgrade().is_none(),
        "cached commands must not strongly retain their owner"
    );
}

/// ARES-013 — A discard retry cancelled from a value-less Error restores Error
#[test]
fn async_resource_discard_retry_cancel_from_error_restores_error() {
    let (send1, receive1) = channel();
    let (_send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Err(VmxError::Other("offline".into()))).unwrap();
    first.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    let (command_errors, _error_subscriptions) = reload_command_errors(&vm);
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let observed_states = recorded.clone();
    let observed_vm = vm.clone();
    let _state_subscription = vm.property_changed().subscribe(move |name| {
        if name == "state" {
            let state = observed_vm.state();
            observed_states.lock().unwrap().push(state);
        }
    });
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    vm.cancel();
    reload.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    assert_eq!(vm.value(), None);
    assert!(cleaned.lock().unwrap().is_empty());
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
    let recorded = recorded.lock().unwrap().clone();
    assert!(
        !recorded.contains(&AsyncResourceState::Idle),
        "cancelled retry published Idle: {recorded:?}"
    );
    assert!(matches!(
        recorded.last(),
        Some(AsyncResourceState::Error { previous: None, .. })
    ));
}

/// ARES-014 — Refresh loads from Idle and reloads from every other state
#[test]
fn async_resource_ares_014_refresh_from_idle_loads_once() {
    let (send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);

    let refresh = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send.send(Ok(7)).unwrap();
    refresh.join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 7 });
    assert_command_predicates(&vm);
}

/// ARES-014 — Refresh in Ready and again in Error starts one reload each, as
/// reload would start it
#[test]
fn async_resource_ares_014_refresh_from_ready_and_error_reloads() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (send3, receive3) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2, receive3],
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    let first = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 1 });

    let in_ready = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send2.send(Err(VmxError::Other("offline".into()))).unwrap();
    in_ready.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    assert_command_predicates(&vm);

    let in_error = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 3
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send3.send(Ok(3)).unwrap();
    in_error.join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 3);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 3 });
    assert_command_predicates(&vm);
}

/// ARES-014 — Refresh while Loading supersedes the current operation: the older
/// loader is cancelled, and only the newer completion sets the final state
#[test]
fn async_resource_ares_014_refresh_while_loading_supersedes_current() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts, tokens) = token_vm(vec![receive1, receive2], None);
    let older = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let newer = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert!(tokens.lock().unwrap()[0].is_cancelled());
    assert!(!tokens.lock().unwrap()[1].is_cancelled());

    older.join().unwrap().unwrap();
    send1.send(Ok(1)).unwrap();
    thread::sleep(Duration::from_millis(10));
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Loading);
    assert_command_predicates(&vm);

    send2.send(Ok(2)).unwrap();
    newer.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
    assert_command_predicates(&vm);
}

/// ARES-014 — Refresh after disposal calls no loader and publishes no
/// notification
#[test]
fn async_resource_ares_014_refresh_after_dispose_is_inert() {
    let (_send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let counter = NotificationCounter::new(&vm);
    vm.dispose().unwrap();
    let notifications = counter.get();

    vm.refresh_async().join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(counter.get(), notifications);
}

/// ARES-015 — EnsureLoaded loads only when no value is current: from Idle it
/// starts one load, as load does
#[test]
fn async_resource_ares_015_ensure_loaded_from_idle_loads_once() {
    let (send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);

    let ensure = vm.ensure_loaded_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send.send(Ok(4)).unwrap();
    ensure.join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 4 });
    assert_command_predicates(&vm);
}

/// ARES-015 — EnsureLoaded from Error starts one reload, as a retry
#[test]
fn async_resource_ares_015_ensure_loaded_from_error_retries_once() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Err(VmxError::Other("offline".into()))).unwrap();
    first.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));

    let retry = vm.ensure_loaded_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send2.send(Ok(5)).unwrap();
    retry.join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 2);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 5 });
    assert_command_predicates(&vm);
}

/// ARES-015 — EnsureLoaded in Ready calls no loader and publishes no state or
/// command notification
#[test]
fn async_resource_ares_015_ensure_loaded_in_ready_is_silent() {
    let (send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send.send(Ok(6)).unwrap();
    load.join().unwrap().unwrap();
    let counter = NotificationCounter::new(&vm);

    vm.ensure_loaded_async().join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert_eq!(counter.get(), 0);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 6 });
    assert_command_predicates(&vm);
}

/// ARES-015 — EnsureLoaded while Loading calls no loader, leaves the current
/// operation current, and completes before that operation settles
#[test]
fn async_resource_ares_015_ensure_loaded_while_loading_completes_before_settle() {
    let (send, receive) = channel();
    let (vm, starts, tokens) = token_vm(vec![receive], None);
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let counter = NotificationCounter::new(&vm);

    let ensure = vm.ensure_loaded_async();
    // Bounded wait: a call that joined the load would never finish here.
    wait_until(Duration::from_secs(2), || ensure.is_finished());
    ensure.join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 1);
    assert!(!tokens.lock().unwrap()[0].is_cancelled());
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Loading);
    assert_eq!(counter.get(), 0);
    assert_command_predicates(&vm);

    send.send(Ok(8)).unwrap();
    load.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 8 });
    assert_command_predicates(&vm);
}

/// ARES-015 — EnsureLoaded after disposal calls no loader and publishes no
/// notification
#[test]
fn async_resource_ares_015_ensure_loaded_after_dispose_is_inert() {
    let (_send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let counter = NotificationCounter::new(&vm);
    vm.dispose().unwrap();
    let notifications = counter.get();

    vm.ensure_loaded_async().join().unwrap().unwrap();

    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(counter.get(), notifications);
}

/// ARES-016 — Reset from Ready returns the resource to Idle, publishes one
/// `state` change, and leaves only the load command executable, under each
/// retention policy
#[test]
fn async_resource_ares_016_reset_from_ready_publishes_one_idle_state() {
    for retention in [
        AsyncResourceRetention::DiscardPrevious,
        AsyncResourceRetention::RetainPrevious,
    ] {
        let (send, receive) = channel();
        let (vm, starts) = controlled_vm(vec![receive], retention, None);
        let load = vm.load_async();
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 1
        });
        send.send(Ok(1)).unwrap();
        load.join().unwrap().unwrap();
        let recorder = vm.hub().record(1024);

        vm.reset();

        assert_eq!(vm.state(), AsyncResourceState::Idle);
        assert_eq!(hub_state_count(&recorder, &vm), 1);
        assert_command_predicates(&vm);
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }
}

/// ARES-016 — Reset from Error, with or without a retained value, returns the
/// resource to Idle with one `state` change
#[test]
fn async_resource_ares_016_reset_from_error_publishes_one_idle_state() {
    // A value-less Error from a discard-mode load.
    let (send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send.send(Err(VmxError::Other("offline".into()))).unwrap();
    load.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error { previous: None, .. }
    ));
    let recorder = vm.hub().record(1024);

    vm.reset();

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(hub_state_count(&recorder, &vm), 1);
    assert_command_predicates(&vm);

    // A value-bearing Error from a failed retained reload.
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::RetainPrevious,
        None,
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Err(VmxError::Other("offline".into()))).unwrap();
    reload.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error {
            previous: Some(1),
            ..
        }
    ));
    let recorder = vm.hub().record(1024);

    vm.reset();

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(hub_state_count(&recorder, &vm), 1);
    assert_command_predicates(&vm);
}

/// ARES-016 — Reset while Loading cancels the loader's token, publishes one
/// `state` change, and lets the awaited load complete before the loader returns
#[test]
fn async_resource_ares_016_reset_while_loading_publishes_one_idle_state() {
    let (send, receive) = channel();
    let (vm, starts, tokens) = token_vm(vec![receive], None);
    let load = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    let recorder = vm.hub().record(1024);

    vm.reset();

    assert!(tokens.lock().unwrap()[0].is_cancelled());
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(hub_state_count(&recorder, &vm), 1);
    assert_command_predicates(&vm);
    // Bounded wait: the awaited load returns while its loader is still blocked.
    wait_until(Duration::from_secs(2), || load.is_finished());
    load.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Idle);

    send.send(Err(VmxError::Cancelled)).unwrap();
    thread::sleep(Duration::from_millis(10));
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(hub_state_count(&recorder, &vm), 1);
}

/// ARES-016 — Reset from Idle, and reset after disposal, publish nothing and
/// never call the loader
#[test]
fn async_resource_ares_016_reset_from_idle_and_after_dispose_is_silent() {
    let (_send, receive) = channel();
    let (vm, starts) = controlled_vm(vec![receive], AsyncResourceRetention::DiscardPrevious, None);
    let counter = NotificationCounter::new(&vm);

    vm.reset();

    assert_eq!(counter.get(), 0);
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(starts.load(Ordering::SeqCst), 0);

    vm.dispose().unwrap();
    let notifications = counter.get();
    vm.reset();

    assert_eq!(counter.get(), notifications);
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(starts.load(Ordering::SeqCst), 0);
}

/// ARES-016 — After a reset a load runs the loader again, and a cancel from
/// Idle changes nothing
#[test]
fn async_resource_ares_016_load_after_reset_runs_the_loader_again() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();

    vm.reset();
    vm.cancel();
    assert_eq!(vm.state(), AsyncResourceState::Idle);

    let second = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Ok(2)).unwrap();
    second.join().unwrap().unwrap();

    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
    assert_command_predicates(&vm);
}

/// ARES-017 — Reset releases a Ready value exactly once under each retention
/// policy, and neither a second reset nor a later dispose releases it again
#[test]
fn async_resource_ares_017_reset_releases_ready_value_once() {
    for retention in [
        AsyncResourceRetention::DiscardPrevious,
        AsyncResourceRetention::RetainPrevious,
    ] {
        let (send, receive) = channel();
        let cleaned = Arc::new(Mutex::new(Vec::new()));
        let (vm, starts) = controlled_vm(vec![receive], retention, Some(cleaned.clone()));
        let load = vm.load_async();
        wait_until(Duration::from_secs(2), || {
            starts.load(Ordering::SeqCst) == 1
        });
        send.send(Ok(1)).unwrap();
        load.join().unwrap().unwrap();

        vm.reset();
        assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
        vm.reset();
        vm.dispose().unwrap();

        assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    }
}

/// ARES-017 — Reset releases the value that a failed retained reload kept,
/// exactly once, and a later dispose does not release it again
#[test]
fn async_resource_ares_017_reset_releases_retained_value_of_error_once() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::RetainPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Err(VmxError::Other("offline".into()))).unwrap();
    reload.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error {
            previous: Some(1),
            ..
        }
    ));
    assert!(cleaned.lock().unwrap().is_empty());

    vm.reset();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    vm.dispose().unwrap();

    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
}

/// ARES-017 — Reset during a retained reload: the retained value and the late
/// result are each cleaned exactly once, the late result is never installed,
/// no further `state` change is published, and the awaited command completes
/// without a command error
#[test]
fn async_resource_ares_017_reset_makes_in_flight_reload_stale() {
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = controlled_vm(
        vec![receive1, receive2],
        AsyncResourceRetention::RetainPrevious,
        Some(cleaned.clone()),
    );
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();
    let (command_errors, _error_subscriptions) = reload_command_errors(&vm);
    let reload = vm.reload_command().execute_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    assert_eq!(
        vm.state(),
        AsyncResourceState::Loading { previous: Some(1) }
    );
    let recorder = vm.hub().record(1024);

    vm.reset();

    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    assert_eq!(hub_state_count(&recorder, &vm), 1);

    send2.send(Ok(2)).unwrap();
    reload.join().unwrap().unwrap();
    wait_until(Duration::from_secs(2), || {
        cleaned.lock().unwrap().as_slice() == [1, 2]
    });
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(hub_state_count(&recorder, &vm), 1);
    assert_eq!(command_errors.load(Ordering::SeqCst), 0);
    assert_command_predicates(&vm);
}

/// ARES-021 — A reset whose cleanup callback starts a load publishes one
/// `state` change, the load's own, and the state reads `Loading`
#[test]
fn async_resource_ares_021_reset_whose_cleanup_starts_a_load_publishes_one_state_change() {
    type StartedLoad = Arc<Mutex<Option<thread::JoinHandle<VmxResult<()>>>>>;
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let queue = Arc::new(Mutex::new(VecDeque::from(vec![receive1, receive2])));
    let starts = Arc::new(AtomicUsize::new(0));
    let holder = Arc::new(Mutex::new(None::<AsyncResourceVm<i32>>));
    let started: StartedLoad = Arc::new(Mutex::new(None));
    let changes = Arc::new(AtomicUsize::new(0));
    let loader_starts = starts.clone();
    let cleanup_holder = holder.clone();
    let cleanup_started = started.clone();
    let cleanup_changes = changes.clone();
    let vm = AsyncResourceVm::with_options(
        "resource",
        move |_token| {
            let receiver = queue.lock().unwrap().pop_front().unwrap();
            loader_starts.fetch_add(1, Ordering::SeqCst);
            receiver
                .recv()
                .unwrap_or_else(|_| Err(VmxError::Other("loader channel closed".into())))
        },
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(move |value| {
            let mut started = cleanup_started.lock().unwrap();
            if value != 1 || started.is_some() {
                return;
            }
            let vm = cleanup_holder.lock().unwrap().clone().unwrap();
            // The load runs on its own thread and publishes `Loading` there.
            *started = Some(vm.load_async());
            drop(started);
            eventually(Duration::from_secs(5), || {
                cleanup_changes.load(Ordering::SeqCst) == 1
            });
        }) as Arc<dyn Fn(i32) + Send + Sync>),
    );
    *holder.lock().unwrap() = Some(vm.clone());
    let first = vm.load_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send1.send(Ok(1)).unwrap();
    first.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 1 });
    let observed = changes.clone();
    let _subscription = vm.property_changed().subscribe(move |name| {
        if name == "state" {
            observed.fetch_add(1, Ordering::SeqCst);
        }
    });

    vm.reset();

    assert_eq!(changes.load(Ordering::SeqCst), 1);
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });

    let load = started
        .lock()
        .unwrap()
        .take()
        .expect("the cleanup started a load");
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Ok(2)).unwrap();
    load.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
    // Break the cycle through the cleanup callback before disposal.
    *holder.lock().unwrap() = None;
    vm.dispose().unwrap();
}

/// ARES-021 — A reset whose cleanup callback disposes the resource publishes
/// no `state` change after the callback returns
#[test]
fn async_resource_ares_021_reset_whose_cleanup_disposes_publishes_nothing_further() {
    let hub = MessageHub::new();
    // The disposal drops the subscribers of `property_changed`, so only the hub
    // can show a later change.
    let recorder = Arc::new(hub.record(64));
    let holder = Arc::new(Mutex::new(None::<AsyncResourceVm<i32>>));
    let at_cleanup_end = Arc::new(Mutex::new(None::<usize>));
    let cleanup_recorder = recorder.clone();
    let cleanup_holder = holder.clone();
    let cleanup_end = at_cleanup_end.clone();
    let vm = AsyncResourceVm::with_services_and_options(
        "resource",
        hub,
        NullDispatcher::new(),
        |_token| Ok(1),
        AsyncResourceRetention::DiscardPrevious,
        Some(Arc::new(move |_value| {
            let vm = cleanup_holder.lock().unwrap().clone().unwrap();
            vm.dispose().unwrap();
            *cleanup_end.lock().unwrap() = Some(hub_state_count(&cleanup_recorder, &vm));
        }) as Arc<dyn Fn(i32) + Send + Sync>),
    );
    *holder.lock().unwrap() = Some(vm.clone());
    vm.load_async().join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 1 });

    vm.reset();

    let end = at_cleanup_end.lock().unwrap().expect("the cleanup ran");
    assert_eq!(hub_state_count(&recorder, &vm), end);
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    // Break the cycle through the cleanup callback.
    *holder.lock().unwrap() = None;
}

/// Builds a VM seeded with `seed` on `hub` that loads through `receivers`, as
/// `controlled_vm` does, and records each released value in `cleaned`.
fn seeded_vm(
    hub: MessageHub,
    seed: i32,
    receivers: Vec<Receiver<VmxResult<i32>>>,
    retention: AsyncResourceRetention,
    cleaned: Arc<Mutex<Vec<i32>>>,
) -> (AsyncResourceVm<i32>, Arc<AtomicUsize>) {
    let queue = Arc::new(Mutex::new(VecDeque::from(receivers)));
    let starts = Arc::new(AtomicUsize::new(0));
    let loader_starts = starts.clone();
    let cleanup = Arc::new(move |value| cleaned.lock().unwrap().push(value))
        as Arc<dyn Fn(i32) + Send + Sync>;
    (
        AsyncResourceVm::with_initial_value(
            "resource",
            "",
            hub,
            NullDispatcher::new(),
            move |_token| {
                let receiver = queue.lock().unwrap().pop_front().unwrap();
                loader_starts.fetch_add(1, Ordering::SeqCst);
                receiver
                    .recv()
                    .unwrap_or_else(|_| Err(VmxError::Other("loader channel closed".into())))
            },
            seed,
            retention,
            Some(cleanup),
        ),
        starts,
    )
}

/// ARES-018 — A seeded VM starts in Ready without loading: construction publishes
/// nothing and calls no loader, load is disabled, reload enabled, cancel disabled,
/// ensure-loaded starts nothing, and a reload installs the value it loads; a `None`
/// seed of an optional type is accepted too
#[test]
fn async_resource_ares_018_seeded_vm_starts_ready_without_loading() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let (send, receive) = channel();
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, starts) = seeded_vm(
        hub.clone(),
        7,
        vec![receive],
        AsyncResourceRetention::DiscardPrevious,
        cleaned.clone(),
    );

    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 7 });
    assert_eq!(vm.resource_status(), AsyncResourceStatus::Ready);
    assert_eq!(vm.value(), Some(7));
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert!(recorder.messages().is_empty());
    assert!(!vm.load_command().can_execute());
    assert!(vm.reload_command().can_execute());
    assert!(!vm.cancel_command().can_execute());
    assert_command_predicates(&vm);

    vm.load_async().join().unwrap().unwrap();
    vm.ensure_loaded_async().join().unwrap().unwrap();
    assert_eq!(starts.load(Ordering::SeqCst), 0);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 7 });
    assert!(recorder.messages().is_empty());

    let refresh = vm.refresh_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    send.send(Ok(8)).unwrap();
    refresh.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 8 });
    assert!(hub_state_count(&recorder, &vm) > 0);

    let nullable = AsyncResourceVm::<Option<u32>, NullDispatcher>::with_initial_value(
        "nullable",
        "",
        MessageHub::new(),
        NullDispatcher::new(),
        |_| Ok(Some(1)),
        None,
        AsyncResourceRetention::DiscardPrevious,
        None,
    );
    assert_eq!(nullable.state(), AsyncResourceState::Ready { value: None });
    assert_eq!(nullable.resource_status(), AsyncResourceStatus::Ready);
    assert_eq!(nullable.value(), Some(None));
    assert!(!nullable.load_command().can_execute());
    assert!(nullable.reload_command().can_execute());
}

/// A seed whose `Clone` panics, so that constructing a VM with it panics.
#[derive(Debug)]
struct PanickingSeed;

impl Clone for PanickingSeed {
    fn clone(&self) -> Self {
        panic!("the seed refuses to clone")
    }
}

/// ARES-019 — A seed is an accepted value for retention and cleanup: a discard-mode
/// reload releases it when the reload starts, a retained reload keeps it through
/// Loading and Error, a replacing success, a reset and a disposal each release it
/// exactly once, and a construction that panics releases nothing
#[test]
fn async_resource_ares_019_seed_is_an_accepted_value() {
    // DiscardPrevious: the reload releases the seed at its start; a cancel
    // restores Idle, and the released seed is not released again.
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (send, receive) = channel();
    let (vm, starts) = seeded_vm(
        MessageHub::new(),
        1,
        vec![receive],
        AsyncResourceRetention::DiscardPrevious,
        cleaned.clone(),
    );
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(vm.state(), AsyncResourceState::Loading { previous: None });
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    vm.cancel();
    reload.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    drop(send);
    vm.dispose().unwrap();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);

    // RetainPrevious: the seed stays through Loading; a cancel restores Ready(seed)
    // with no release, and a failed reload keeps it as Error's previous value.
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (send1, receive1) = channel();
    let (send2, receive2) = channel();
    let (vm, starts) = seeded_vm(
        MessageHub::new(),
        1,
        vec![receive1, receive2],
        AsyncResourceRetention::RetainPrevious,
        cleaned.clone(),
    );
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    assert_eq!(
        vm.state(),
        AsyncResourceState::Loading { previous: Some(1) }
    );
    vm.cancel();
    reload.join().unwrap().unwrap();
    drop(send1);
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 1 });
    assert!(cleaned.lock().unwrap().is_empty());

    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 2
    });
    send2.send(Err(VmxError::Other("offline".into()))).unwrap();
    reload.join().unwrap().unwrap();
    assert!(matches!(
        vm.state(),
        AsyncResourceState::Error {
            previous: Some(1),
            ..
        }
    ));
    assert!(cleaned.lock().unwrap().is_empty());
    vm.reset();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    vm.dispose().unwrap();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);

    // RetainPrevious with a replacing success: the success releases the seed once;
    // the reset then releases the new value once.
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (send, receive) = channel();
    let (vm, starts) = seeded_vm(
        MessageHub::new(),
        1,
        vec![receive],
        AsyncResourceRetention::RetainPrevious,
        cleaned.clone(),
    );
    let reload = vm.reload_async();
    wait_until(Duration::from_secs(2), || {
        starts.load(Ordering::SeqCst) == 1
    });
    send.send(Ok(2)).unwrap();
    reload.join().unwrap().unwrap();
    assert_eq!(vm.state(), AsyncResourceState::Ready { value: 2 });
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    vm.reset();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1, 2]);
    vm.dispose().unwrap();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1, 2]);

    // A reset of a seeded VM releases the seed once, and a second reset or the
    // disposals that follow release nothing more.
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, _) = seeded_vm(
        MessageHub::new(),
        1,
        Vec::new(),
        AsyncResourceRetention::DiscardPrevious,
        cleaned.clone(),
    );
    vm.reset();
    assert_eq!(vm.state(), AsyncResourceState::Idle);
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);
    vm.reset();
    vm.dispose().unwrap();
    vm.dispose().unwrap();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);

    // Two disposals of a seeded VM release the seed once.
    let cleaned = Arc::new(Mutex::new(Vec::new()));
    let (vm, _) = seeded_vm(
        MessageHub::new(),
        1,
        Vec::new(),
        AsyncResourceRetention::RetainPrevious,
        cleaned.clone(),
    );
    vm.dispose().unwrap();
    vm.dispose().unwrap();
    assert_eq!(cleaned.lock().unwrap().as_slice(), &[1]);

    // A construction that panics while it takes the seed releases nothing.
    let released = Arc::new(AtomicUsize::new(0));
    let counter = released.clone();
    let cleanup = Arc::new(move |_seed: PanickingSeed| {
        counter.fetch_add(1, Ordering::SeqCst);
    }) as Arc<dyn Fn(PanickingSeed) + Send + Sync>;
    let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        AsyncResourceVm::<PanickingSeed, NullDispatcher>::with_initial_value(
            "panicking",
            "",
            MessageHub::new(),
            NullDispatcher::new(),
            |_| Ok(PanickingSeed),
            PanickingSeed,
            AsyncResourceRetention::DiscardPrevious,
            Some(cleanup),
        )
    }));
    assert!(built.is_err());
    assert_eq!(released.load(Ordering::SeqCst), 0);
}

/// ARES-020 — The value-or accessor follows the state shape
#[test]
fn async_resource_value_or_follows_the_state_shape() {
    type State = AsyncResourceState<Option<&'static str>>;
    let read = |state: State| state.value().cloned().unwrap_or(Some("fallback"));
    let error = |previous| State::Error {
        previous,
        error: VmxError::Other("offline".into()),
    };
    assert_eq!(read(State::Idle), Some("fallback"));
    assert_eq!(read(State::Loading { previous: None }), Some("fallback"));
    let kept = State::Loading {
        previous: Some(Some("kept")),
    };
    assert_eq!(read(kept), Some("kept"));
    assert_eq!(
        read(State::Ready {
            value: Some("ready")
        }),
        Some("ready")
    );
    assert_eq!(read(State::Ready { value: None }), None);
    assert_eq!(read(error(None)), Some("fallback"));
    assert_eq!(read(error(Some(Some("kept")))), Some("kept"));
    assert_eq!(read(error(Some(None))), None);
}

/// ARES-022 — An async resource reports the Component view-model type
#[test]
fn an_async_resource_reports_the_component_view_model_type() {
    let vm = AsyncResourceVm::new("resource", |_| Ok::<_, VmxError>(1));
    assert_eq!(vm.view_model_type(), ViewModelType::Component);
    vm.dispose().unwrap();
}
