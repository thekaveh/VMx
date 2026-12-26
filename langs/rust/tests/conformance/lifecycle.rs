use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::{Duration, Instant};
use vmx::{
    AggregateVm2, AsyncRelayCommand, ComponentVm, CompositeVm, ConstructionStatus,
    ConstructionStatusChangedMessage, ExpandableState, GroupVm, ManualDispatcher, Message,
    MessageHub, NullDispatcher, ParentHandle, VmNode, VmxError,
};

#[derive(serde::Deserialize)]
struct LifecycleFixture {
    transitions: Vec<LifecycleRow>,
}

#[derive(serde::Deserialize)]
struct LifecycleRow {
    from: String,
    via: String,
    to_intermediate: Option<String>,
    to_final: Option<String>,
    legal: bool,
}

fn fixture_status(name: &str) -> ConstructionStatus {
    match name {
        "Disposed" => ConstructionStatus::Disposed,
        "Destructing" => ConstructionStatus::Destructing,
        "Destructed" => ConstructionStatus::Destructed,
        "Constructing" => ConstructionStatus::Constructing,
        "Constructed" => ConstructionStatus::Constructed,
        _ => panic!("unknown lifecycle state: {name}"),
    }
}

fn apply_fixture_operation(vm: &ComponentVm, operation: &str) -> vmx::VmxResult<()> {
    match operation {
        "construct" => vm.construct(),
        "destruct" => vm.destruct(),
        "reconstruct" => vm.reconstruct(),
        "dispose" => vm.dispose(),
        _ => panic!("unknown lifecycle operation: {operation}"),
    }
}

/// LIFE-015 — disposal waits for an admitted lifecycle hook before cleanup.
#[test]
fn foreign_disposal_waits_for_an_admitted_lifecycle_hook() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let disposed = Arc::new(AtomicUsize::new(0));
    let observed_disposed = Arc::clone(&disposed);
    let vm = ComponentVm::new("hook-wait");
    vm.on_construct(move || {
        entered_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        Ok(())
    });
    vm.on_dispose(move || {
        observed_disposed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let constructor = {
        let vm = vm.clone();
        std::thread::spawn(move || vm.construct())
    };
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    let disposer = {
        let vm = vm.clone();
        std::thread::spawn(move || done_tx.send(vm.dispose()).unwrap())
    };

    let early = done_rx.recv_timeout(Duration::from_millis(50));
    assert!(
        early.is_err(),
        "disposal completed before hook release: {early:?}"
    );
    assert_eq!(disposed.load(Ordering::SeqCst), 0);
    release_tx.send(()).unwrap();
    assert_eq!(
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        Ok(())
    );
    assert_eq!(constructor.join().unwrap(), Ok(()));
    disposer.join().unwrap();
    assert_eq!(
        disposed.load(Ordering::SeqCst),
        1,
        "terminal cleanup must run exactly once after the hook releases"
    );
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
}

/// LIFE-015 — a disposal deferred behind the caller's own admitted hook keeps
/// the commands live until the hook returns (spec/02 §2.4, §7).
#[test]
fn deferred_self_disposal_tears_down_commands_after_the_hook() {
    let vm = ComponentVm::new("self-dispose");
    let teardowns = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&teardowns);
    let _subscription = vm
        .reconstruct_command()
        .can_execute_changed()
        .subscribe_with_completion(
            |_| {},
            move || {
                observed.fetch_add(1, Ordering::SeqCst);
            },
        );
    let during_hook = Arc::new(AtomicUsize::new(usize::MAX));
    {
        let vm_in_hook = vm.clone();
        let teardowns = Arc::clone(&teardowns);
        let during_hook = Arc::clone(&during_hook);
        vm.on_construct(move || {
            vm_in_hook.dispose()?;
            during_hook.store(teardowns.load(Ordering::SeqCst), Ordering::SeqCst);
            Ok(())
        });
    }

    vm.construct().unwrap();

    assert_eq!(
        during_hook.load(Ordering::SeqCst),
        0,
        "commands were torn down while the admitted hook still ran"
    );
    assert_eq!(teardowns.load(Ordering::SeqCst), 1);
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
}

/// LIFE-015 — a second, concurrent disposer leaves the commands live until the
/// first disposer's dispose hook finishes (spec/02 §7).
#[test]
fn concurrent_disposer_tears_down_commands_after_the_running_dispose_hook() {
    let vm = ComponentVm::new("concurrent-dispose");
    let teardowns = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&teardowns);
    let _subscription = vm
        .reconstruct_command()
        .can_execute_changed()
        .subscribe_with_completion(
            |_| {},
            move || {
                observed.fetch_add(1, Ordering::SeqCst);
            },
        );
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let during_hook = Arc::new(AtomicUsize::new(usize::MAX));
    {
        let teardowns = Arc::clone(&teardowns);
        let during_hook = Arc::clone(&during_hook);
        vm.on_dispose(move || {
            entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
            during_hook.store(teardowns.load(Ordering::SeqCst), Ordering::SeqCst);
            Ok(())
        });
    }
    let first = {
        let vm = vm.clone();
        std::thread::spawn(move || vm.dispose())
    };
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let second = vm.dispose();
    release_tx.send(()).unwrap();

    assert_eq!(second, Ok(()));
    assert_eq!(first.join().unwrap(), Ok(()));
    assert_eq!(
        during_hook.load(Ordering::SeqCst),
        0,
        "commands were torn down while the first disposer's hook still ran"
    );
    assert_eq!(teardowns.load(Ordering::SeqCst), 1);
}

/// LIFE-015 — terminal supersession during an admitted construct hook prevents
/// any post-hook container lifecycle work (no child construction).
#[test]
fn disposed_parent_skips_post_hook_child_construction() {
    let child_constructs = Arc::new(AtomicUsize::new(0));
    let observed_constructs = Arc::clone(&child_constructs);
    let child = ComponentVm::new("child");
    child.on_construct(move || {
        observed_constructs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let parent = CompositeVm::new("parent");
    parent.add(child.clone()).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    parent.on_construct(move || {
        entered_tx.send(()).unwrap();
        release_rx.recv().unwrap();
        Ok(())
    });
    let constructor = {
        let parent = parent.clone();
        std::thread::spawn(move || parent.construct())
    };
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    let disposer = {
        let parent = parent.clone();
        std::thread::spawn(move || parent.dispose())
    };

    let deadline = Instant::now() + Duration::from_secs(2);
    while parent.status() != ConstructionStatus::Disposed && Instant::now() < deadline {
        std::thread::yield_now();
    }
    assert_eq!(parent.status(), ConstructionStatus::Disposed);
    release_tx.send(()).unwrap();
    assert_eq!(constructor.join().unwrap(), Ok(()));
    assert_eq!(disposer.join().unwrap(), Ok(()));
    assert_eq!(parent.status(), ConstructionStatus::Disposed);
    assert_eq!(child.status(), ConstructionStatus::Disposed);
    assert_eq!(child_constructs.load(Ordering::SeqCst), 0);
}

/// LIFE-015 — opposing foreign hook waits (each admitted construct hook disposes
/// the other VM) cannot deadlock.
#[test]
fn opposing_active_lifecycle_hooks_cross_dispose_without_deadlock() {
    let rendezvous = Arc::new(Barrier::new(2));
    let targets: Arc<Mutex<Vec<ComponentVm>>> = Arc::new(Mutex::new(Vec::new()));
    let vms = (0..2)
        .map(|index| {
            let rendezvous = Arc::clone(&rendezvous);
            let targets = Arc::clone(&targets);
            let vm = ComponentVm::new(format!("hook-{index}"));
            vm.on_construct(move || {
                rendezvous.wait();
                let target = targets.lock().unwrap()[1 - index].clone();
                target.dispose().unwrap();
                Ok(())
            });
            vm
        })
        .collect::<Vec<_>>();
    *targets.lock().unwrap() = vms.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let threads = vms
        .clone()
        .into_iter()
        .map(|vm| {
            let done_tx = done_tx.clone();
            std::thread::spawn(move || done_tx.send(vm.construct()).unwrap())
        })
        .collect::<Vec<_>>();

    for _ in 0..2 {
        assert_eq!(
            done_rx.recv_timeout(Duration::from_secs(3)).unwrap(),
            Ok(())
        );
    }
    for thread in threads {
        thread.join().unwrap();
    }
    assert!(vms
        .iter()
        .all(|vm| vm.status() == ConstructionStatus::Disposed));
}

/// Regression for #1297 (ADR-0200 §2.2): each container's admitted construct
/// hook disposes the other container. The wait cycle defers one terminal
/// cleanup to its hook's thread. That thread's `construct()` returns the
/// deferred child failure, and the cycle-broken `dispose()` returns `Ok`.
/// Each child failure is reported exactly once, whichever container defers.
#[test]
fn cycle_deferred_disposal_failure_is_returned_from_hook_threads_construct() {
    let rendezvous = Arc::new(Barrier::new(2));
    let containers: Arc<Mutex<Vec<CompositeVm<ComponentVm>>>> = Arc::new(Mutex::new(Vec::new()));
    let caught = Arc::new(Mutex::new(Vec::<(usize, vmx::VmxResult<()>)>::new()));
    let child_disposals = Arc::new([AtomicUsize::new(0), AtomicUsize::new(0)]);
    let children = (0..2)
        .map(|index| {
            let child = ComponentVm::new(format!("child-{index}"));
            let disposals = Arc::clone(&child_disposals);
            child.on_dispose(move || {
                disposals[index].fetch_add(1, Ordering::SeqCst);
                Err(VmxError::Other(format!("child-{index} failed")))
            });
            child
        })
        .collect::<Vec<_>>();
    let vms = (0..2)
        .map(|index| {
            let container = CompositeVm::<ComponentVm>::new(format!("container-{index}"));
            container.add(children[index].clone()).unwrap();
            let rendezvous = Arc::clone(&rendezvous);
            let containers = Arc::clone(&containers);
            let caught = Arc::clone(&caught);
            container.on_construct(move || {
                rendezvous.wait();
                let other = containers.lock().unwrap()[1 - index].clone();
                let result = other.dispose();
                caught.lock().unwrap().push((index, result));
                Ok(())
            });
            container
        })
        .collect::<Vec<_>>();
    *containers.lock().unwrap() = vms.clone();

    let (done_tx, done_rx) = mpsc::channel();
    let threads = vms
        .clone()
        .into_iter()
        .enumerate()
        .map(|(index, vm)| {
            let done_tx = done_tx.clone();
            std::thread::spawn(move || done_tx.send((index, vm.construct())).unwrap())
        })
        .collect::<Vec<_>>();
    let mut constructs = (0..2)
        .map(|_| done_rx.recv_timeout(Duration::from_secs(3)).unwrap())
        .collect::<Vec<_>>();
    for thread in threads {
        thread.join().unwrap();
    }
    constructs.sort_by_key(|(index, _)| *index);

    let failing = constructs
        .iter()
        .filter(|(_, result)| result.is_err())
        .collect::<Vec<_>>();
    assert_eq!(
        failing.len(),
        1,
        "exactly one construct reports: {constructs:?}"
    );
    let deferred = failing[0].0;
    assert_eq!(
        failing[0].1,
        Err(VmxError::Other(format!("child-{deferred} failed"))),
        "the construct failure belongs to the container whose disposal deferred"
    );

    let caught = caught.lock().unwrap();
    assert_eq!(caught.len(), 2);
    let mut reported = constructs
        .iter()
        .filter_map(|(_, result)| result.clone().err())
        .chain(caught.iter().filter_map(|(_, result)| result.clone().err()))
        .map(|error| error.to_string())
        .collect::<Vec<_>>();
    reported.sort();
    assert_eq!(reported, vec!["child-0 failed", "child-1 failed"]);
    // The hook on the deferring container's thread broke the cycle, so the
    // other container's dispose() call returned normally.
    assert!(caught
        .iter()
        .any(|(index, result)| *index == 1 - deferred && result.is_ok()));

    for (index, child) in children.iter().enumerate() {
        assert_eq!(child.status(), ConstructionStatus::Disposed);
        assert_eq!(child_disposals[index].load(Ordering::SeqCst), 1);
    }
    assert!(vms
        .iter()
        .all(|vm| vm.status() == ConstructionStatus::Disposed));
}

#[derive(Clone)]
struct BlockingAdmissionNode {
    inner: ComponentVm,
    block_once: Arc<AtomicBool>,
    entered: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl PartialEq for BlockingAdmissionNode {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl VmNode for BlockingAdmissionNode {
    fn id(&self) -> usize {
        self.inner.id()
    }
    fn construct(&self) -> vmx::VmxResult<()> {
        self.inner.construct()
    }
    fn destruct(&self) -> vmx::VmxResult<()> {
        self.inner.destruct()
    }
    fn dispose(&self) -> vmx::VmxResult<()> {
        self.inner.dispose()
    }
    fn status(&self) -> ConstructionStatus {
        self.inner.status()
    }
    fn set_parent_id(&self, parent_id: Option<usize>) {
        self.inner.set_parent_id(parent_id);
    }
    fn parent_id(&self) -> Option<usize> {
        self.inner.parent_id()
    }
    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        self.inner.set_parent_handle(parent);
    }
    fn parent_handle(&self) -> Option<ParentHandle> {
        if self.block_once.swap(false, Ordering::AcqRel) {
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
        }
        self.inner.parent_handle()
    }
}

fn blocking_admission_node() -> (BlockingAdmissionNode, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered_send, entered_receive) = mpsc::channel();
    let (release_send, release_receive) = mpsc::channel();
    (
        BlockingAdmissionNode {
            inner: ComponentVm::new("late"),
            block_once: Arc::new(AtomicBool::new(true)),
            entered: entered_send,
            release: Arc::new(Mutex::new(release_receive)),
        },
        entered_receive,
        release_send,
    )
}

fn statuses(hub: &MessageHub) -> Arc<Mutex<Vec<ConstructionStatus>>> {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let observed_clone = observed.clone();
    let _subscription = hub.subscribe(move |message| {
        if let Message::ConstructionStatusChanged(ConstructionStatusChangedMessage {
            status, ..
        }) = message
        {
            observed_clone.lock().unwrap().push(*status);
        }
    });
    std::mem::forget(_subscription);
    observed
}

/// LIFE-001 — construct from Destructed transitions through Constructing to Constructed
#[test]
fn construct_from_destructed_transitions_to_constructed() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    let observed = statuses(&hub);

    vm.construct().unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed
        ]
    );
    assert!(vm.is_constructed());
}

/// LIFE-002 — destruct from Constructed transitions through Destructing to Destructed
#[test]
fn destruct_from_constructed_transitions_to_destructed() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    vm.construct().unwrap();
    let observed = statuses(&hub);

    vm.destruct().unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Destructing,
            ConstructionStatus::Destructed
        ]
    );
    assert!(!vm.is_constructed());
}

/// LIFE-003 — reconstruct emits the full Destruct then Construct sequence
#[test]
fn reconstruct_emits_destruct_then_construct_sequence() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    vm.construct().unwrap();
    let observed = statuses(&hub);

    vm.reconstruct().unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Destructing,
            ConstructionStatus::Destructed,
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
        ]
    );
}

/// LIFE-004 — dispose transitions to Disposed from any state
#[test]
fn dispose_transitions_to_disposed_from_destructed_and_constructed() {
    for construct_first in [false, true] {
        let hub = MessageHub::new();
        let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
        if construct_first {
            vm.construct().unwrap();
        }
        let observed = statuses(&hub);

        vm.dispose().unwrap();

        assert_eq!(vm.status(), ConstructionStatus::Disposed);
        assert!(observed
            .lock()
            .unwrap()
            .contains(&ConstructionStatus::Disposed));
    }
}

/// Asserts that `result` is the lifecycle transition error naming `from`
/// and `operation` in its fields and in its message (spec/02 §2.1,
/// ADR-0203).
fn assert_names_state_and_operation(
    result: vmx::VmxResult<()>,
    from: ConstructionStatus,
    operation: &str,
) {
    let error = result.expect_err("the illegal lifecycle call must fail");
    assert!(
        matches!(
            &error,
            VmxError::InvalidLifecycleTransition { from: state, operation: name }
                if *state == from && *name == operation
        ),
        "expected {from:?} via {operation}, got {error:?}"
    );
    let message = error.to_string();
    assert!(
        message.contains(&format!("{from:?}")) && message.contains(operation),
        "the message must name {from:?} and {operation}: {message}"
    );
}

/// LIFE-005 — construct from Disposed raises
#[test]
fn construct_from_disposed_raises() {
    let vm = ComponentVm::new("vm");
    vm.dispose().unwrap();

    assert_names_state_and_operation(vm.construct(), ConstructionStatus::Disposed, "construct");
}

/// LIFE-006 — destruct from Disposed raises
#[test]
fn destruct_from_disposed_raises() {
    let vm = ComponentVm::new("vm");
    vm.dispose().unwrap();

    assert_names_state_and_operation(vm.destruct(), ConstructionStatus::Disposed, "destruct");
}

/// LIFE-005, LIFE-006 — every lifecycle call on a disposed component names
/// `Disposed` and the operation, with background work off and on (spec/02
/// §2.1, ADR-0203).
#[test]
fn lifecycle_calls_from_disposed_name_the_state_and_operation() {
    for background in [false, true] {
        let dispatcher = ManualDispatcher::new();
        let vm: ComponentVm<i32, ManualDispatcher> = ComponentVm::builder()
            .name("vm")
            .model(0)
            .background(background)
            .services(MessageHub::new(), dispatcher.clone())
            .build()
            .unwrap();
        vm.dispose().unwrap();

        for (operation, result) in [
            ("construct", vm.construct()),
            ("destruct", vm.destruct()),
            ("reconstruct", vm.reconstruct()),
        ] {
            assert_names_state_and_operation(result, ConstructionStatus::Disposed, operation);
        }
        assert_eq!(dispatcher.queued_len(), 0, "background: {background}");
        assert_eq!(vm.status(), ConstructionStatus::Disposed);
    }
}

/// LIFE-007 — IsConstructed equals Status == Constructed
#[test]
fn is_constructed_matches_constructed_status() {
    let vm = ComponentVm::new("vm");
    assert_eq!(
        vm.is_constructed(),
        vm.status() == ConstructionStatus::Constructed
    );
    vm.construct().unwrap();
    assert_eq!(
        vm.is_constructed(),
        vm.status() == ConstructionStatus::Constructed
    );
    vm.destruct().unwrap();
    assert_eq!(
        vm.is_constructed(),
        vm.status() == ConstructionStatus::Constructed
    );
    vm.dispose().unwrap();
    assert_eq!(
        vm.is_constructed(),
        vm.status() == ConstructionStatus::Constructed
    );
}

/// LIFE-007 — every published status change raises the local `status` and
/// `is_constructed` notifications after its hub `ConstructionStatusChanged`,
/// including a rollback and the terminal Disposed publication.
#[test]
fn status_changes_raise_local_status_and_is_constructed_after_hub() {
    fn trace_of(
        hub: &MessageHub,
        local: vmx::PropertyChangedStream,
        sender_id: usize,
    ) -> (Arc<Mutex<Vec<String>>>, impl Sized) {
        let trace = Arc::new(Mutex::new(Vec::new()));
        let hub_trace = trace.clone();
        let hub_subscription = hub.subscribe(move |message| {
            if let Message::ConstructionStatusChanged(change) = message {
                if change.sender_id == sender_id {
                    hub_trace
                        .lock()
                        .unwrap()
                        .push(format!("hub:{:?}", change.status));
                }
            }
        });
        let local_trace = trace.clone();
        let local_subscription =
            local.subscribe(move |name| local_trace.lock().unwrap().push(name.to_string()));
        (trace, (hub_subscription, local_subscription))
    }
    fn step(status: &str) -> Vec<String> {
        vec![
            format!("hub:{status}"),
            "status".to_string(),
            "is_constructed".to_string(),
        ]
    }

    let vm = ComponentVm::new("vm");
    let (trace, _subscriptions) = trace_of(&vm.hub(), vm.property_changed(), vm.id());
    let fail = Arc::new(AtomicBool::new(false));
    let hook_fail = fail.clone();
    vm.on_construct(move || {
        if hook_fail.load(Ordering::SeqCst) {
            Err(VmxError::Other("boom".to_string()))
        } else {
            Ok(())
        }
    });

    vm.construct().unwrap();
    vm.reconstruct().unwrap();
    vm.destruct().unwrap();
    fail.store(true, Ordering::SeqCst);
    assert!(vm.construct().is_err());
    vm.dispose().unwrap();

    let expected = [
        "Constructing",
        "Constructed",
        "Destructing",
        "Destructed",
        "Constructing",
        "Constructed",
        "Destructing",
        "Destructed",
        "Constructing",
        "Destructed",
        "Disposed",
    ]
    .iter()
    .flat_map(|status| step(status))
    .collect::<Vec<_>>();
    assert_eq!(*trace.lock().unwrap(), expected);

    let composite = CompositeVm::<ComponentVm>::new("composite");
    let (composite_trace, _composite_subscriptions) = trace_of(
        &composite.hub(),
        composite.property_changed(),
        composite.id(),
    );
    composite.construct().unwrap();
    assert_eq!(
        *composite_trace.lock().unwrap(),
        ["Constructing", "Constructed"]
            .iter()
            .flat_map(|status| step(status))
            .collect::<Vec<_>>()
    );
}

/// LIFE-008 — Concurrent operation while transitioning raises
///
/// The same operation called again during `Constructing` and during
/// `Destructing` names that transient status and the operation (ADR-0203).
#[test]
fn concurrent_operation_while_transitioning_raises() {
    let vm = ComponentVm::new("vm");
    let inner_results = Arc::new(Mutex::new(Vec::new()));
    {
        let (vm_clone, results) = (vm.clone(), Arc::clone(&inner_results));
        vm.on_construct(move || {
            results.lock().unwrap().push((
                ConstructionStatus::Constructing,
                "construct",
                vm_clone.construct(),
            ));
            Ok(())
        });
    }
    {
        let (vm_clone, results) = (vm.clone(), Arc::clone(&inner_results));
        vm.on_destruct(move || {
            results.lock().unwrap().push((
                ConstructionStatus::Destructing,
                "destruct",
                vm_clone.destruct(),
            ));
            Ok(())
        });
    }

    vm.construct().unwrap();
    vm.destruct().unwrap();

    let results = std::mem::take(&mut *inner_results.lock().unwrap());
    assert_eq!(results.len(), 2);
    for (from, operation, result) in results {
        assert_names_state_and_operation(result, from, operation);
    }
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

/// LIFE-026 — a lifecycle call from inside the delivery of a settled status is
/// refused, and a repeated construct is a no-op
///
/// `settled_delivery_wait` tests the call from another thread.
#[test]
fn an_observer_of_a_settled_status_cannot_start_the_next_transition() {
    type Call = fn(&ComponentVm) -> vmx::VmxResult<()>;
    let calls: [(&str, Call); 3] = [
        ("destruct", |vm| vm.destruct()),
        ("reconstruct", |vm| vm.reconstruct()),
        ("construct", |vm| vm.construct()),
    ];
    for (operation, call) in calls {
        let hub = MessageHub::new();
        let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
        let observed = statuses(&hub);
        let result = Arc::new(Mutex::new(None));
        let _observer = hub.subscribe({
            let (vm, result) = (vm.clone(), Arc::clone(&result));
            move |message| {
                if matches!(message, Message::ConstructionStatusChanged(change)
                    if change.status == ConstructionStatus::Constructed)
                {
                    *result.lock().unwrap() = Some(call(&vm));
                }
            }
        });

        vm.construct().unwrap();

        let result = result.lock().unwrap().take().expect("the call returned");
        if operation == "construct" {
            assert_eq!(result, Ok(()));
        } else {
            assert_names_state_and_operation(result, ConstructionStatus::Constructed, operation);
        }
        let constructed = [
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
        ];
        assert_eq!(*observed.lock().unwrap(), constructed, "{operation}");
        vm.destruct().unwrap();
        assert_eq!(vm.status(), ConstructionStatus::Destructed);
    }
}

/// LIFE-004 — dispose from Constructing (inside the construct hook) reaches Disposed and publishes it
#[test]
fn dispose_supersedes_constructing_without_resurrection() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    let observed = statuses(&hub);
    let hook_vm = vm.clone();
    vm.on_construct(move || hook_vm.dispose());

    vm.construct().unwrap();

    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Disposed
        ]
    );
}

#[test]
fn deferred_disposal_runs_after_an_admitted_hook_failure_without_replacing_it() {
    let dispose_runs = Arc::new(AtomicUsize::new(0));
    let observed_dispose_runs = Arc::clone(&dispose_runs);
    let vm = ComponentVm::new("deferred-error");
    vm.on_dispose(move || {
        observed_dispose_runs.fetch_add(1, Ordering::SeqCst);
        Err(VmxError::Other("dispose failure".to_string()))
    });
    let hook_vm = vm.clone();
    vm.on_construct(move || {
        hook_vm.dispose()?;
        Err(VmxError::Other("hook failure".to_string()))
    });

    assert_eq!(
        vm.construct(),
        Err(VmxError::Other("hook failure".to_string()))
    );
    assert_eq!(dispose_runs.load(Ordering::SeqCst), 1);
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
}

/// LIFE-004 — dispose from Destructing (inside the destruct hook) reaches Disposed and publishes it
#[test]
fn dispose_supersedes_destructing_without_resurrection() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    vm.construct().unwrap();
    let observed = statuses(&hub);
    let hook_vm = vm.clone();
    vm.on_destruct(move || hook_vm.dispose());

    vm.destruct().unwrap();

    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Destructing,
            ConstructionStatus::Disposed
        ]
    );
}

#[test]
fn synchronous_terminal_publication_completes_before_return() {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), dispatcher.clone());
    let observed = statuses(&hub);

    vm.construct().unwrap();
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed
        ]
    );

    vm.dispose().unwrap();
    assert_eq!(dispatcher.queued_len(), 0);

    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
            ConstructionStatus::Disposed
        ]
    );
}

/// LIFE-015 — opposing foreign disposals from lifecycle callbacks cannot deadlock.
#[test]
fn opposing_lifecycle_callbacks_do_not_deadlock() {
    let left_hub = MessageHub::new();
    let right_hub = MessageHub::new();
    let left = ComponentVm::with_services("left", left_hub.clone(), NullDispatcher::new());
    let right = ComponentVm::with_services("right", right_hub.clone(), NullDispatcher::new());
    let callbacks_entered = Arc::new(Barrier::new(2));

    let _left_subscription = left_hub.subscribe({
        let right = right.clone();
        let callbacks_entered = Arc::clone(&callbacks_entered);
        move |message| {
            if matches!(
                message,
                Message::ConstructionStatusChanged(ConstructionStatusChangedMessage {
                    status: ConstructionStatus::Constructing,
                    ..
                })
            ) {
                callbacks_entered.wait();
                right.dispose().unwrap();
            }
        }
    });
    let _right_subscription = right_hub.subscribe({
        let left = left.clone();
        let callbacks_entered = Arc::clone(&callbacks_entered);
        move |message| {
            if matches!(
                message,
                Message::ConstructionStatusChanged(ConstructionStatusChangedMessage {
                    status: ConstructionStatus::Constructing,
                    ..
                })
            ) {
                callbacks_entered.wait();
                left.dispose().unwrap();
            }
        }
    });

    let (returned_tx, returned_rx) = mpsc::channel();
    let left_worker = std::thread::spawn({
        let left = left.clone();
        let returned_tx = returned_tx.clone();
        move || {
            left.construct().unwrap();
            returned_tx.send(()).unwrap();
        }
    });
    let right_worker = std::thread::spawn(move || {
        right.construct().unwrap();
        returned_tx.send(()).unwrap();
    });

    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    left_worker.join().unwrap();
    right_worker.join().unwrap();
    assert_eq!(left.status(), ConstructionStatus::Disposed);
}

/// LIFE-009 — construct from Constructed is idempotent (no-op)
#[test]
fn construct_from_constructed_is_noop() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    vm.construct().unwrap();
    let observed = statuses(&hub);

    vm.construct().unwrap();

    assert!(observed.lock().unwrap().is_empty());
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
}

/// LIFE-010 — destruct from Destructed is idempotent (no-op)
#[test]
fn destruct_from_destructed_is_noop() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    let observed = statuses(&hub);

    vm.destruct().unwrap();

    assert!(observed.lock().unwrap().is_empty());
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

/// Legal rows must succeed; every illegal row, including one from `Disposed`
/// or during another transition, must fail with the Rust
/// `StatusTransitionError` equivalent, `InvalidLifecycleTransition`, naming
/// the row's state and operation (spec/02 §2.1, ADR-0203).
fn assert_fixture_result(result: &vmx::VmxResult<()>, row: &LifecycleRow) {
    if row.legal {
        assert!(result.is_ok(), "{} via {}: {result:?}", row.from, row.via);
        return;
    }
    match result {
        Err(error @ VmxError::InvalidLifecycleTransition { from, operation }) => {
            let message = error.to_string();
            assert!(
                message.contains(row.from.as_str()) && message.contains(row.via.as_str()),
                "{} via {}: the message must name both: {message}",
                row.from,
                row.via
            );
            assert_eq!(
                *from,
                fixture_status(&row.from),
                "{} via {}",
                row.from,
                row.via
            );
            assert_eq!(*operation, row.via, "{} via {}", row.from, row.via);
        }
        other => panic!(
            "{} via {} must raise the lifecycle transition error, got {other:?}",
            row.from, row.via
        ),
    }
}

/// LIFE-011 — Lifecycle transition table matches fixture
#[test]
fn lifecycle_transition_fixture_contains_required_transitions() {
    let fixture: LifecycleFixture =
        serde_json::from_str(vmx::lifecycle_transition_fixture()).unwrap();
    assert!(
        !fixture.transitions.is_empty(),
        "lifecycle fixture must contain at least one transition"
    );
    for row in fixture.transitions {
        let hub = MessageHub::new();
        let vm = ComponentVm::with_services("fixture", hub.clone(), NullDispatcher::new());
        if row.from == "Constructed" || row.from == "Destructing" {
            vm.construct().unwrap();
        } else if row.from == "Disposed" {
            vm.dispose().unwrap();
        }

        if row.from == "Constructing" || row.from == "Destructing" {
            let (entered_send, entered_receive) = mpsc::channel();
            let (release_send, release_receive) = mpsc::channel();
            let release = Arc::new(Mutex::new(release_receive));
            if row.from == "Constructing" {
                vm.on_construct(move || {
                    entered_send.send(()).unwrap();
                    release.lock().unwrap().recv().unwrap();
                    Ok(())
                });
            } else {
                vm.on_destruct(move || {
                    entered_send.send(()).unwrap();
                    release.lock().unwrap().recv().unwrap();
                    Ok(())
                });
            }
            let active = vm.clone();
            let from = row.from.clone();
            let worker = std::thread::spawn(move || {
                if from == "Constructing" {
                    active.construct()
                } else {
                    active.destruct()
                }
            });
            entered_receive
                .recv_timeout(Duration::from_secs(1))
                .unwrap();
            assert_eq!(vm.status(), fixture_status(&row.from));
            if row.via == "dispose" {
                let active = vm.clone();
                let operation = std::thread::spawn(move || active.dispose());
                let deadline = Instant::now() + Duration::from_secs(1);
                while vm.status() != ConstructionStatus::Disposed && Instant::now() < deadline {
                    std::thread::yield_now();
                }
                assert_eq!(vm.status(), ConstructionStatus::Disposed);
                release_send.send(()).unwrap();
                let result = operation.join().unwrap();
                assert_fixture_result(&result, &row);
                let _ = worker.join().unwrap();
                continue;
            }
            let result = apply_fixture_operation(&vm, &row.via);
            assert_fixture_result(&result, &row);
            if let Some(final_state) = &row.to_final {
                assert_eq!(vm.status(), fixture_status(final_state));
            }
            release_send.send(()).unwrap();
            let _ = worker.join().unwrap();
            continue;
        }

        let observed = statuses(&hub);
        let result = apply_fixture_operation(&vm, &row.via);
        assert_fixture_result(&result, &row);
        if let Some(intermediate) = &row.to_intermediate {
            assert_eq!(
                observed.lock().unwrap().first(),
                Some(&fixture_status(intermediate))
            );
        }
        if let Some(final_state) = &row.to_final {
            assert_eq!(vm.status(), fixture_status(final_state));
        }
    }
}

/// LIFE-012 — dispose from Disposed emits no message
#[test]
fn dispose_from_disposed_emits_no_message() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    vm.dispose().unwrap();
    let observed = statuses(&hub);

    vm.dispose().unwrap();

    assert!(observed.lock().unwrap().is_empty());
}

/// LIFE-013 — dispose on a parent disposes every child depth-first
#[test]
fn dispose_on_parent_disposes_children_before_parent() {
    let hub = MessageHub::new();
    let services = || (hub.clone(), NullDispatcher::new());
    let parent = {
        let (h, d) = services();
        CompositeVm::with_services("parent", h, d)
    };
    let mut children = Vec::new();
    let mut grandchildren = Vec::new();
    for child_name in ["a", "b"] {
        let (h, d) = services();
        let child = CompositeVm::with_services(child_name, h, d);
        for grandchild_name in ["1", "2"] {
            let (h, d) = services();
            let grandchild =
                ComponentVm::with_services(format!("{child_name}{grandchild_name}"), h, d);
            child.add(grandchild.clone()).unwrap();
            grandchildren.push(grandchild);
        }
        parent.add(child.clone()).unwrap();
        children.push(child);
    }
    parent.construct().unwrap();
    assert_eq!(parent.status(), ConstructionStatus::Constructed);
    assert!(children
        .iter()
        .all(|child| child.status() == ConstructionStatus::Constructed));
    assert!(grandchildren
        .iter()
        .all(|grandchild| grandchild.status() == ConstructionStatus::Constructed));
    let recorder = hub.record(1024);

    parent.dispose().unwrap();

    assert!(children
        .iter()
        .all(|child| child.status() == ConstructionStatus::Disposed));
    assert!(grandchildren
        .iter()
        .all(|grandchild| grandchild.status() == ConstructionStatus::Disposed));
    assert_eq!(parent.status(), ConstructionStatus::Disposed);
    let disposed_order = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Disposed =>
            {
                Some(change.sender_id)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let expected = vec![
        grandchildren[0].id(),
        grandchildren[1].id(),
        children[0].id(),
        grandchildren[2].id(),
        grandchildren[3].id(),
        children[1].id(),
        parent.id(),
    ];
    assert_eq!(disposed_order, expected, "disposal must be depth-first");
}

#[test]
fn disposal_closes_child_admission_before_taking_the_cascade_snapshot() {
    let parent = CompositeVm::new("parent");
    let child = ComponentVm::new("child");
    let late = ComponentVm::new("late");
    let callback_parent = parent.clone();
    let callback_late = late.clone();
    child.on_dispose(move || {
        assert_eq!(
            callback_parent.add(callback_late.clone()),
            Err(VmxError::Disposed)
        );
        Ok(())
    });
    parent.add(child).unwrap();

    parent.dispose().unwrap();

    assert_eq!(late.parent_id(), None);
    assert_eq!(parent.len(), 1);
}

#[test]
fn concurrent_admission_cannot_escape_disposal_snapshot() {
    let composite = CompositeVm::new("composite");
    let (late, entered, release) = blocking_admission_node();
    let add_parent = composite.clone();
    let add_late = late.clone();
    let admission = std::thread::spawn(move || add_parent.add(add_late));
    entered.recv_timeout(Duration::from_secs(2)).unwrap();
    let dispose_parent = composite.clone();
    let (dispose_started_tx, dispose_started_rx) = mpsc::channel();
    let (dispose_done_tx, dispose_done_rx) = mpsc::channel();
    let disposal = std::thread::spawn(move || {
        dispose_started_tx.send(()).unwrap();
        dispose_done_tx.send(dispose_parent.dispose()).unwrap();
    });
    dispose_started_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(dispose_done_rx
        .recv_timeout(Duration::from_millis(50))
        .is_err());
    release.send(()).unwrap();
    admission.join().unwrap().unwrap();
    dispose_done_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    disposal.join().unwrap();
    assert_eq!(composite.len(), 1);
    assert_eq!(late.status(), ConstructionStatus::Disposed);

    let group = GroupVm::new("group");
    let (late, entered, release) = blocking_admission_node();
    let add_parent = group.clone();
    let add_late = late.clone();
    let admission = std::thread::spawn(move || add_parent.add(add_late));
    entered.recv_timeout(Duration::from_secs(2)).unwrap();
    let dispose_parent = group.clone();
    let (dispose_started_tx, dispose_started_rx) = mpsc::channel();
    let (dispose_done_tx, dispose_done_rx) = mpsc::channel();
    let disposal = std::thread::spawn(move || {
        dispose_started_tx.send(()).unwrap();
        dispose_done_tx.send(dispose_parent.dispose()).unwrap();
    });
    dispose_started_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(dispose_done_rx
        .recv_timeout(Duration::from_millis(50))
        .is_err());
    release.send(()).unwrap();
    admission.join().unwrap().unwrap();
    dispose_done_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    disposal.join().unwrap();
    assert_eq!(group.len(), 1);
    assert_eq!(late.status(), ConstructionStatus::Disposed);
}

/// LIFE-013 — one disposal failure cannot strand later siblings or the parent
#[test]
fn disposal_cascades_finish_before_returning_the_first_error() {
    fn failing_child(name: &'static str, error: &'static str) -> ComponentVm {
        let child = ComponentVm::new(name);
        child.on_dispose(move || Err(VmxError::Other(error.to_string())));
        child
    }

    let first = failing_child("first", "first dispose failure");
    let second = failing_child("second", "second dispose failure");
    let composite = CompositeVm::new("composite");
    composite.add(first.clone()).unwrap();
    composite.add(second.clone()).unwrap();
    assert_eq!(composite.len(), 2);
    assert_eq!(
        composite.dispose(),
        Err(VmxError::Other("first dispose failure".to_string()))
    );
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.status(), ConstructionStatus::Disposed);
    assert_eq!(composite.status(), ConstructionStatus::Disposed);

    let first = failing_child("first", "first dispose failure");
    let second = failing_child("second", "second dispose failure");
    let group = GroupVm::new("group");
    group.add(first.clone()).unwrap();
    group.add(second.clone()).unwrap();
    assert_eq!(
        group.dispose(),
        Err(VmxError::Other("first dispose failure".to_string()))
    );
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.status(), ConstructionStatus::Disposed);
    assert_eq!(group.status(), ConstructionStatus::Disposed);

    let first = failing_child("first", "first dispose failure");
    let second = failing_child("second", "second dispose failure");
    let aggregate = AggregateVm2::try_new("aggregate", first.clone(), second.clone()).unwrap();
    assert_eq!(
        aggregate.dispose(),
        Err(VmxError::Other("first dispose failure".to_string()))
    );
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.status(), ConstructionStatus::Disposed);
    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
}

/// DISP-001 — VM disposal and owned child cascades are observably idempotent
#[test]
fn repeated_parent_dispose_emits_one_terminal_transition_per_node() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let parent = CompositeVm::with_services("parent", hub.clone(), NullDispatcher::new());
    let child = ComponentVm::with_services("child", hub.clone(), NullDispatcher::new());
    let parent_id = parent.id();
    let child_id = child.id();
    let hook_runs = Arc::new(AtomicUsize::new(0));
    let owned_runs = Arc::new(AtomicUsize::new(0));
    let counted = |counter: &Arc<AtomicUsize>| {
        let counter = Arc::clone(counter);
        move || {
            counter.fetch_add(1, Ordering::SeqCst);
        }
    };
    let parent_hook = counted(&hook_runs);
    parent.on_dispose(move || {
        parent_hook();
        Ok(())
    });
    let child_hook = counted(&hook_runs);
    child.on_dispose(move || {
        child_hook();
        Ok(())
    });
    parent.own(counted(&owned_runs));
    child.own(counted(&owned_runs));
    parent.add(child.clone()).unwrap();

    parent.dispose().unwrap();
    parent.dispose().unwrap();

    assert_eq!(parent.status(), ConstructionStatus::Disposed);
    assert_eq!(child.status(), ConstructionStatus::Disposed);
    assert_eq!(
        hook_runs.load(Ordering::SeqCst),
        2,
        "each dispose hook runs at most once"
    );
    assert_eq!(
        owned_runs.load(Ordering::SeqCst),
        2,
        "each owned cleanup runs at most once"
    );

    let disposed = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change)
                if change.status == ConstructionStatus::Disposed =>
            {
                Some(change.sender_id)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(disposed.iter().filter(|id| **id == child_id).count(), 1);
    assert_eq!(disposed.iter().filter(|id| **id == parent_id).count(), 1);
}

/// LIFE-014 — A throwing construct/destruct hook rolls Status back (transactional)
#[test]
fn throwing_lifecycle_hook_rolls_status_back() {
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("vm", hub.clone(), NullDispatcher::new());
    let observed = statuses(&hub);
    vm.on_construct(|| Err(VmxError::Other("construct boom".to_string())));

    assert_eq!(
        vm.construct(),
        Err(VmxError::Other("construct boom".to_string())),
        "construct propagates the hook's own error"
    );

    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Constructing,
            ConstructionStatus::Destructed
        ]
    );

    vm.on_construct(|| Ok(()));
    vm.construct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Constructed);

    observed.lock().unwrap().clear();
    vm.on_destruct(|| Err(VmxError::Other("destruct boom".to_string())));
    assert_eq!(
        vm.destruct(),
        Err(VmxError::Other("destruct boom".to_string())),
        "destruct propagates the hook's own error"
    );
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(
        *observed.lock().unwrap(),
        vec![
            ConstructionStatus::Destructing,
            ConstructionStatus::Constructed
        ]
    );

    vm.on_destruct(|| Ok(()));
    vm.destruct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

#[test]
fn panicking_lifecycle_hooks_roll_back_and_allow_retry() {
    let construct_once = Arc::new(AtomicBool::new(true));
    let construct_flag = Arc::clone(&construct_once);
    let destruct_once = Arc::new(AtomicBool::new(true));
    let destruct_flag = Arc::clone(&destruct_once);
    let vm = ComponentVm::new("panic-retry");
    vm.on_construct(move || {
        if construct_flag.swap(false, Ordering::SeqCst) {
            panic!("construct panic");
        }
        Ok(())
    });
    vm.on_destruct(move || {
        if destruct_flag.swap(false, Ordering::SeqCst) {
            panic!("destruct panic");
        }
        Ok(())
    });

    assert!(catch_unwind(AssertUnwindSafe(|| vm.construct())).is_err());
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    vm.construct().unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| vm.destruct())).is_err());
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    vm.destruct().unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

#[test]
fn panicking_child_action_rolls_parent_back_and_allows_retry() {
    let panic_once = Arc::new(AtomicBool::new(true));
    let panic_flag = Arc::clone(&panic_once);
    let child = ComponentVm::new("child");
    child.on_construct(move || {
        if panic_flag.swap(false, Ordering::SeqCst) {
            panic!("child panic");
        }
        Ok(())
    });
    let parent = CompositeVm::new("parent");
    parent.add(child.clone()).unwrap();

    assert!(catch_unwind(AssertUnwindSafe(|| parent.construct())).is_err());
    assert_eq!(child.status(), ConstructionStatus::Destructed);
    assert_eq!(parent.status(), ConstructionStatus::Destructed);
    parent.construct().unwrap();
    assert_eq!(child.status(), ConstructionStatus::Constructed);
    assert_eq!(parent.status(), ConstructionStatus::Constructed);
}

#[test]
fn failed_dispose_emits_one_terminal_status() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let vm = ComponentVm::with_services("failed-dispose", hub.clone(), NullDispatcher::new());
    let id = vm.id();
    vm.on_dispose(|| Err(VmxError::Other("dispose failure".to_string())));

    assert_eq!(
        vm.dispose(),
        Err(VmxError::Other("dispose failure".to_string()))
    );
    let disposed = recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(message, Message::ConstructionStatusChanged(change)
                if change.sender_id == id && change.status == ConstructionStatus::Disposed)
        })
        .count();
    assert_eq!(disposed, 1);
}

#[test]
fn panicking_dispose_hook_finishes_owned_and_stream_cleanup() {
    let cleaned = Arc::new(AtomicBool::new(false));
    let cleaned_observer = Arc::clone(&cleaned);
    let completed = Arc::new(AtomicBool::new(false));
    let completion_observer = Arc::clone(&completed);
    let vm = ComponentVm::new("panic-dispose");
    vm.own(move || cleaned_observer.store(true, Ordering::SeqCst));
    let _subscription = vm.background_errors().subscribe_with_completion(
        |_| {},
        move || completion_observer.store(true, Ordering::SeqCst),
    );
    vm.on_dispose(|| panic!("dispose panic"));

    assert!(catch_unwind(AssertUnwindSafe(|| vm.dispose())).is_err());
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert!(cleaned.load(Ordering::SeqCst));
    assert!(completed.load(Ordering::SeqCst));
}

#[test]
fn deferred_panicking_dispose_hook_still_finishes_cleanup() {
    let cleaned = Arc::new(AtomicBool::new(false));
    let cleaned_observer = Arc::clone(&cleaned);
    let completed = Arc::new(AtomicBool::new(false));
    let completion_observer = Arc::clone(&completed);
    let vm = ComponentVm::new("deferred-panic-dispose");
    vm.own(move || cleaned_observer.store(true, Ordering::SeqCst));
    let _subscription = vm.background_errors().subscribe_with_completion(
        |_| {},
        move || completion_observer.store(true, Ordering::SeqCst),
    );
    vm.on_dispose(|| panic!("deferred dispose panic"));
    let disposing_vm = vm.clone();
    vm.on_construct(move || disposing_vm.dispose());

    assert!(catch_unwind(AssertUnwindSafe(|| vm.construct())).is_err());
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
    assert!(cleaned.load(Ordering::SeqCst));
    assert!(completed.load(Ordering::SeqCst));
}

#[test]
fn panicking_child_disposal_does_not_abort_container_cascades() {
    fn panicking_child(name: &'static str) -> ComponentVm {
        let child = ComponentVm::new(name);
        child.on_dispose(|| panic!("child dispose panic"));
        child
    }

    fn observed_child(name: &'static str, disposed: Arc<AtomicBool>) -> ComponentVm {
        let child = ComponentVm::new(name);
        child.on_dispose(move || {
            disposed.store(true, Ordering::SeqCst);
            Ok(())
        });
        child
    }

    let later = Arc::new(AtomicBool::new(false));
    let first = panicking_child("first");
    let second = observed_child("second", Arc::clone(&later));
    let composite = CompositeVm::new("composite");
    composite.add(first.clone()).unwrap();
    composite.add(second.clone()).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| composite.dispose())).is_err());
    assert!(later.load(Ordering::SeqCst));
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.status(), ConstructionStatus::Disposed);
    assert_eq!(composite.status(), ConstructionStatus::Disposed);

    let later = Arc::new(AtomicBool::new(false));
    let first = panicking_child("first");
    let second = observed_child("second", Arc::clone(&later));
    let group = GroupVm::new("group");
    group.add(first.clone()).unwrap();
    group.add(second.clone()).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| group.dispose())).is_err());
    assert!(later.load(Ordering::SeqCst));
    assert_eq!(group.status(), ConstructionStatus::Disposed);

    let later = Arc::new(AtomicBool::new(false));
    let first = panicking_child("first");
    let second = observed_child("second", Arc::clone(&later));
    let aggregate = AggregateVm2::try_new("aggregate", first, second).unwrap();
    assert!(catch_unwind(AssertUnwindSafe(|| aggregate.dispose())).is_err());
    assert!(later.load(Ordering::SeqCst));
    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
}

/// Records the events one late subscriber to a disposed stream observes.
#[derive(Clone, Default)]
struct LateSubscriberLog(Arc<Mutex<Vec<&'static str>>>);

impl LateSubscriberLog {
    fn push(&self, event: &'static str) {
        self.0.lock().unwrap().push(event);
    }

    fn events(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }

    fn completion(&self) -> impl Fn() + Send + Sync + 'static {
        let log = self.clone();
        move || log.push("completed")
    }

    fn value_of<T>(&self) -> impl Fn(T) + Send + Sync + 'static {
        let log = self.clone();
        move |_| log.push("value")
    }

    fn message(&self) -> impl Fn(&Message) + Send + Sync + 'static {
        let log = self.clone();
        move |_| log.push("value")
    }
}

/// DISP-015 — a subscription made after disposal receives completion only
#[test]
#[allow(deprecated)]
fn disp_015_late_subscription_to_disposed_streams_receives_completion_only() {
    let hub = MessageHub::new();
    let expansion = ExpandableState::new();
    let command = AsyncRelayCommand::new(|_| Ok(()));
    hub.dispose();
    expansion.dispose();
    command.dispose();

    let messages = LateSubscriberLog::default();
    let _ = hub.subscribe_with_completion(messages.message(), messages.completion());

    let expanded_changed = LateSubscriberLog::default();
    let _ = expansion
        .expanded_changed()
        .subscribe_with_completion(expanded_changed.message(), expanded_changed.completion());

    let expansion_changes = LateSubscriberLog::default();
    let _ = expansion.expansion_changes().subscribe_with_completion(
        expansion_changes.value_of::<bool>(),
        expansion_changes.completion(),
    );

    let error_stream = LateSubscriberLog::default();
    let _ = command.error_stream().subscribe_with_completion(
        error_stream.value_of::<VmxError>(),
        error_stream.completion(),
    );

    let errors = LateSubscriberLog::default();
    let _ = command
        .errors()
        .subscribe_with_completion(errors.message(), errors.completion());

    assert_eq!(messages.events(), ["completed"]);
    assert_eq!(expanded_changed.events(), ["completed"]);
    assert_eq!(expansion_changes.events(), ["completed"]);
    assert_eq!(error_stream.events(), ["completed"]);
    assert_eq!(errors.events(), ["completed"]);
}
