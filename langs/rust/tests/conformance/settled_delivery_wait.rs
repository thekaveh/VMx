//! Lifecycle calls while a transition publishes its settled status (spec/02
//! §2.4, #3162).
//!
//! In that window a call on the delivering thread is refused, or is a no-op
//! (spec/02 §4). A call on another thread waits until the transition ended, and
//! the state it then finds decides it. A wait that would close a wait-for cycle
//! is refused. While the hook or the child walk still runs, and between the
//! phases of a `reconstruct`, every call is refused at once (`LIFE-008`).
//!
//! A status reaches the hub first and then the local property stream. The
//! delivering thread holds the hub only during the first delivery, so the
//! tests act in either one.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::Duration;

use super::support::{eventually, join_bounded, wait_until};
use vmx::{
    wait_registered_for_testing, ComponentVm, CompositeVm, ConstructionStatus, ManualDispatcher,
    Message, MessageHub, NullDispatcher, PropertyChangedSubscription, Subscription, VmxError,
    VmxResult,
};
use ConstructionStatus::{Constructed, Constructing, Destructed, Destructing, Disposed};

const BOUND: Duration = Duration::from_secs(30);
const CONSTRUCT: [ConstructionStatus; 2] = [Constructing, Constructed];
const DESTRUCT: [ConstructionStatus; 2] = [Destructing, Destructed];

type Leaf = ComponentVm<(), ManualDispatcher>;
type Composite = CompositeVm<Leaf, ManualDispatcher>;

/// How the transitions of the view model under test end.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Inline,
    Background,
    /// A composite whose child settles inline.
    Container,
    /// A composite that waits for a background child.
    Deferred,
}

const KINDS: [Kind; 4] = [
    Kind::Inline,
    Kind::Background,
    Kind::Container,
    Kind::Deferred,
];

/// The delivery of the settled status in which a test acts.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Channel {
    Hub,
    Local,
}

const CHANNELS: [Channel; 2] = [Channel::Hub, Channel::Local];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Operation {
    Construct,
    Destruct,
    Reconstruct,
}

#[derive(Clone)]
enum Vm {
    Leaf(Leaf),
    Composite(Box<Composite>),
}

impl Vm {
    fn run(&self, operation: Operation) -> VmxResult<()> {
        match (self, operation) {
            (Self::Leaf(vm), Operation::Construct) => vm.construct(),
            (Self::Leaf(vm), Operation::Destruct) => vm.destruct(),
            (Self::Leaf(vm), Operation::Reconstruct) => vm.reconstruct(),
            (Self::Composite(vm), Operation::Construct) => vm.construct(),
            (Self::Composite(vm), Operation::Destruct) => vm.destruct(),
            (Self::Composite(vm), Operation::Reconstruct) => vm.reconstruct(),
        }
    }

    fn status(&self) -> ConstructionStatus {
        match self {
            Self::Leaf(vm) => vm.status(),
            Self::Composite(vm) => vm.status(),
        }
    }

    fn id(&self) -> usize {
        match self {
            Self::Leaf(vm) => vm.id(),
            Self::Composite(vm) => vm.id(),
        }
    }

    fn dispose(&self) -> VmxResult<()> {
        match self {
            Self::Leaf(vm) => vm.dispose(),
            Self::Composite(vm) => vm.dispose(),
        }
    }
}

type Action = Box<dyn FnOnce() + Send>;

struct Subject {
    vm: Vm,
    manual: ManualDispatcher,
    statuses: Arc<Mutex<Vec<ConstructionStatus>>>,
    action: Arc<Mutex<Option<(Channel, Action)>>>,
    _subscriptions: (Subscription, PropertyChangedSubscription),
}

fn leaf(name: &str, hub: &MessageHub, manual: &ManualDispatcher, background: bool) -> Leaf {
    ComponentVm::builder()
        .name(name)
        .services(hub.clone(), manual.clone())
        .background(background)
        .build()
        .unwrap()
}

/// Takes the action that waits for `channel`, and runs it outside its lock.
fn act(action: &Mutex<Option<(Channel, Action)>>, channel: Channel) {
    let taken = action
        .lock()
        .unwrap()
        .take_if(|(waits_for, _)| *waits_for == channel);
    if let Some((_, action)) = taken {
        action();
    }
}

impl Subject {
    fn new(kind: Kind) -> Self {
        Self::with_hook(kind, || Ok(()))
    }

    fn with_hook(kind: Kind, on_construct: impl FnMut() -> VmxResult<()> + Send + 'static) -> Self {
        let hub = MessageHub::new();
        let manual = ManualDispatcher::new();
        let background = matches!(kind, Kind::Background | Kind::Deferred);
        let leaf = leaf("leaf", &hub, &manual, background);
        leaf.on_construct(on_construct);
        let (vm, local) = match kind {
            Kind::Inline | Kind::Background => (Vm::Leaf(leaf.clone()), leaf.property_changed()),
            Kind::Container | Kind::Deferred => {
                let composite = Composite::with_services("composite", hub.clone(), manual.clone());
                composite.add(leaf).unwrap();
                (
                    Vm::Composite(Box::new(composite.clone())),
                    composite.property_changed(),
                )
            }
        };
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let action: Arc<Mutex<Option<(Channel, Action)>>> = Arc::default();
        let on_hub = hub.subscribe({
            let (id, statuses, action) = (vm.id(), Arc::clone(&statuses), Arc::clone(&action));
            move |message| {
                let Message::ConstructionStatusChanged(change) = message else {
                    return;
                };
                if change.sender_id != id {
                    return;
                }
                statuses.lock().unwrap().push(change.status);
                if matches!(change.status, Constructed | Destructed) {
                    act(&action, Channel::Hub);
                }
            }
        });
        let on_local = local.subscribe({
            let (vm, action) = (vm.clone(), Arc::clone(&action));
            move |name| {
                if name == "status" && matches!(vm.status(), Constructed | Destructed) {
                    act(&action, Channel::Local);
                }
            }
        });
        Self {
            vm,
            manual,
            statuses,
            action,
            _subscriptions: (on_hub, on_local),
        }
    }

    /// Runs `operation` to its end.
    fn settle(&self, operation: Operation) -> VmxResult<()> {
        let result = self.vm.run(operation);
        self.manual.drain();
        result
    }

    /// Runs `operation` to its end, and `action` with the view model while its
    /// settled status is delivered on `channel`. Returns the results of both.
    fn settle_with<T: Send + 'static>(
        &self,
        operation: Operation,
        channel: Channel,
        action: impl FnOnce(&Vm) -> T + Send + 'static,
    ) -> (VmxResult<()>, T) {
        let acted = Arc::new(Mutex::new(None));
        *self.action.lock().unwrap() = Some((channel, {
            let (vm, acted) = (self.vm.clone(), Arc::clone(&acted));
            Box::new(move || {
                let value = action(&vm);
                *acted.lock().unwrap() = Some(value);
            })
        }));
        let result = self.settle(operation);
        let value = acted.lock().unwrap().take();
        (result, value.expect("the action ran to its end"))
    }

    fn statuses(&self) -> Vec<ConstructionStatus> {
        self.statuses.lock().unwrap().clone()
    }

    fn finish(&self, call: ForeignCall) -> VmxResult<()> {
        let result = call.join();
        self.manual.drain();
        result
    }
}

/// One call on its own thread.
struct ForeignCall(JoinHandle<VmxResult<()>>);

impl ForeignCall {
    fn new(call: impl FnOnce() -> VmxResult<()> + Send + 'static) -> Self {
        Self(thread::spawn(call))
    }

    fn of(vm: &Vm, operation: Operation) -> Self {
        let vm = vm.clone();
        Self::new(move || vm.run(operation))
    }

    fn id(&self) -> ThreadId {
        self.0.thread().id()
    }

    /// `true` once the call waits, or `false` once it returned.
    fn waits(&self) -> bool {
        let id = self.id();
        let decided = eventually(BOUND, || {
            wait_registered_for_testing(id) || self.0.is_finished()
        });
        decided && !self.0.is_finished()
    }

    fn join(self) -> VmxResult<()> {
        join_bounded(self.0, BOUND, "the call")
    }
}

fn refused_from(result: &VmxResult<()>, state: ConstructionStatus) -> bool {
    matches!(result, Err(VmxError::InvalidLifecycleTransition { from, .. }) if *from == state)
}

fn joined(parts: &[&[ConstructionStatus]]) -> Vec<ConstructionStatus> {
    parts.concat()
}

/// The subject after `settles_by` can start, and the statuses it published.
fn before(kind: Kind, settles_by: Operation) -> (Subject, Vec<ConstructionStatus>) {
    let subject = Subject::new(kind);
    if settles_by == Operation::Destruct {
        subject.settle(Operation::Construct).unwrap();
        return (subject, joined(&[&CONSTRUCT, &DESTRUCT]));
    }
    (subject, CONSTRUCT.to_vec())
}

fn settled_by(operation: Operation) -> ConstructionStatus {
    match operation {
        Operation::Destruct => Destructed,
        _ => Constructed,
    }
}

// The delivering thread.

#[test]
fn a_reentrant_call_during_the_settled_delivery_is_refused() {
    use Operation::{Construct, Destruct, Reconstruct};
    for kind in KINDS {
        for channel in CHANNELS {
            for (settles_by, operation) in [
                (Construct, Destruct),
                (Construct, Reconstruct),
                (Destruct, Construct),
            ] {
                let case = format!("{kind:?} {channel:?} {settles_by:?} {operation:?}");
                let (subject, expected) = before(kind, settles_by);

                let (result, reentrant) =
                    subject.settle_with(settles_by, channel, move |vm| vm.run(operation));

                result.unwrap();
                assert!(
                    refused_from(&reentrant, settled_by(settles_by)),
                    "{case}: {reentrant:?}"
                );
                assert_eq!(subject.statuses(), expected, "{case}");
                // The guard is clear once the call returned.
                subject.settle(operation).unwrap();
                assert!(subject.statuses().len() > expected.len(), "{case}");
            }
        }
    }
}

#[test]
fn a_reentrant_repeat_of_the_settled_operation_changes_nothing() {
    for kind in KINDS {
        for channel in CHANNELS {
            for operation in [Operation::Construct, Operation::Destruct] {
                let (subject, expected) = before(kind, operation);

                let (result, repeated) =
                    subject.settle_with(operation, channel, move |vm| vm.run(operation));

                assert_eq!((result, repeated), (Ok(()), Ok(())), "{kind:?} {channel:?}");
                assert_eq!(subject.statuses(), expected, "{kind:?} {channel:?}");
            }
        }
    }
}

// Another thread.

/// LIFE-026 — another thread's call waits until the transition ended, and then
/// runs from the state it finds.
#[test]
fn another_threads_call_waits_for_the_end_of_the_transition() {
    use Operation::{Construct, Destruct, Reconstruct};
    for kind in KINDS {
        for channel in CHANNELS {
            for (settles_by, operation, published) in [
                (Construct, Construct, vec![]),
                (Construct, Destruct, DESTRUCT.to_vec()),
                (Construct, Reconstruct, joined(&[&DESTRUCT, &CONSTRUCT])),
                (Destruct, Construct, CONSTRUCT.to_vec()),
                (Destruct, Destruct, vec![]),
            ] {
                let case = format!("{kind:?} {channel:?} {settles_by:?} {operation:?}");
                let (subject, expected) = before(kind, settles_by);

                let (result, (call, waited, meanwhile)) =
                    subject.settle_with(settles_by, channel, move |vm| {
                        let call = ForeignCall::of(vm, operation);
                        let waited = call.waits();
                        (call, waited, vm.status())
                    });

                result.unwrap();
                assert!(waited, "{case}");
                assert_eq!(meanwhile, settled_by(settles_by), "{case}");
                assert_eq!(subject.finish(call), Ok(()), "{case}");
                assert_eq!(
                    subject.statuses(),
                    joined(&[&expected, &published]),
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn the_state_after_the_wait_refuses_an_illegal_call() {
    for kind in KINDS {
        for channel in CHANNELS {
            let (subject, expected) = before(kind, Operation::Destruct);

            let (result, (call, waited)) =
                subject.settle_with(Operation::Destruct, channel, |vm| {
                    let call = ForeignCall::of(vm, Operation::Reconstruct);
                    let waited = call.waits();
                    (call, waited)
                });

            result.unwrap();
            assert!(waited, "{kind:?} {channel:?}");
            assert!(
                refused_from(&subject.finish(call), Destructed),
                "{kind:?} {channel:?}"
            );
            assert_eq!(subject.statuses(), expected, "{kind:?} {channel:?}");
        }
    }
}

#[test]
fn another_thread_can_retry_after_a_rollback() {
    for kind in KINDS {
        let runs = AtomicUsize::new(0);
        let subject = Subject::with_hook(kind, move || match runs.fetch_add(1, Ordering::SeqCst) {
            0 => Err(VmxError::Other("first construct".to_string())),
            _ => Ok(()),
        });

        let (result, (call, waited)) =
            subject.settle_with(Operation::Construct, Channel::Local, |vm| {
                let call = ForeignCall::of(vm, Operation::Construct);
                let waited = call.waits();
                (call, waited)
            });

        let inline = matches!(kind, Kind::Inline | Kind::Container);
        assert_eq!(result.is_err(), inline, "{kind:?}");
        assert!(waited, "{kind:?}");
        assert_eq!(subject.finish(call), Ok(()), "{kind:?}");
        assert_eq!(
            subject.statuses(),
            joined(&[&[Constructing, Destructed], &CONSTRUCT]),
            "{kind:?}"
        );
    }
}

#[test]
fn a_waiting_call_fails_after_a_disposal_inside_the_delivery() {
    for kind in KINDS {
        for channel in CHANNELS {
            let subject = Subject::new(kind);

            let (result, (call, waited, disposal)) =
                subject.settle_with(Operation::Construct, channel, |vm| {
                    let call = ForeignCall::of(vm, Operation::Destruct);
                    let waited = call.waits();
                    (call, waited, vm.dispose())
                });

            result.unwrap();
            assert!(waited, "{kind:?} {channel:?}");
            assert_eq!(disposal, Ok(()), "{kind:?} {channel:?}");
            assert!(
                refused_from(&subject.finish(call), Disposed),
                "{kind:?} {channel:?}"
            );
        }
    }
}

/// The walk of a parent that joined the transition resumes on the parent's
/// foreground, here after the waiting call destructed the child. The walk uses
/// the status at which the child settled.
#[test]
fn a_parent_that_joined_the_transition_does_not_fail_for_the_waiting_call() {
    let hub = MessageHub::new();
    let (parent_work, child_work) = (ManualDispatcher::new(), ManualDispatcher::new());
    let child = leaf("child", &hub, &child_work, true);
    let parent = Composite::with_services("parent", hub, parent_work.clone());
    parent.add(child.clone()).unwrap();
    let call = Arc::new(Mutex::new(None));
    let _settled = child.property_changed().subscribe({
        let (child, call) = (child.clone(), Arc::clone(&call));
        move |name| {
            let mut call = call.lock().unwrap();
            if name == "status" && child.status() == Constructed && call.is_none() {
                let child = child.clone();
                let destruct = ForeignCall::new(move || child.destruct());
                let waited = destruct.waits();
                *call = Some((destruct, waited));
            }
        }
    });

    parent.construct().unwrap();
    child_work.drain();
    let (destruct, waited) = call.lock().unwrap().take().expect("the child settled");
    assert_eq!(destruct.join(), Ok(()));
    child_work.drain();
    assert_eq!(parent.status(), Constructing);
    parent_work.drain();

    assert!(waited);
    assert_eq!(child.status(), Destructed);
    assert_eq!(parent.status(), Constructed);
}

#[test]
fn another_threads_walk_waits_for_a_child_that_publishes_its_settled_status() {
    // On its own hub, the parent publishes while the child's hub delivers.
    let manual = ManualDispatcher::new();
    let child = leaf("child", &MessageHub::new(), &manual, false);
    let parent = Composite::with_services("parent", MessageHub::new(), manual);
    parent.add(child.clone()).unwrap();
    parent.construct().unwrap();
    child.destruct().unwrap();
    let call = Arc::new(Mutex::new(None));
    let _settled = child.property_changed().subscribe({
        let (child, parent, call) = (child.clone(), parent.clone(), Arc::clone(&call));
        move |name| {
            let mut call = call.lock().unwrap();
            if name == "status" && child.status() == Constructed && call.is_none() {
                let parent = parent.clone();
                let destruct = ForeignCall::new(move || parent.destruct());
                let waited = destruct.waits();
                *call = Some((destruct, waited));
            }
        }
    });

    child.construct().unwrap();
    let (destruct, waited) = call.lock().unwrap().take().expect("the child settled");

    assert!(waited);
    assert_eq!(destruct.join(), Ok(()));
    assert_eq!(child.status(), Destructed);
    assert_eq!(parent.status(), Destructed);
}

// A transition that still runs.

#[test]
fn another_threads_call_is_refused_at_once_while_the_transition_runs() {
    for kind in KINDS {
        for operation in [
            Operation::Construct,
            Operation::Destruct,
            Operation::Reconstruct,
        ] {
            let vm: Arc<Mutex<Option<Vm>>> = Arc::default();
            let outcome = Arc::new(Mutex::new(None));
            // The hook of the view model, or of the child that it waits for.
            let subject = Subject::with_hook(kind, {
                let (vm, outcome) = (Arc::clone(&vm), Arc::clone(&outcome));
                move || {
                    let vm = vm.lock().unwrap().clone().expect("the view model is set");
                    let call = ForeignCall::of(&vm, operation);
                    let waited = call.waits();
                    *outcome.lock().unwrap() = Some((waited, call.join()));
                    Ok(())
                }
            });
            *vm.lock().unwrap() = Some(subject.vm.clone());

            subject.settle(Operation::Construct).unwrap();

            let (waited, result) = outcome.lock().unwrap().take().expect("the hook ran");
            assert!(!waited, "{kind:?} {operation:?}");
            assert!(
                refused_from(&result, Constructing),
                "{kind:?} {operation:?}: {result:?}"
            );
            assert_eq!(subject.statuses(), CONSTRUCT, "{kind:?} {operation:?}");
        }
    }
}

#[test]
fn a_construct_is_refused_at_once_between_the_reconstruct_phases() {
    for kind in KINDS {
        for foreign in [false, true] {
            let subject = Subject::new(kind);
            subject.settle(Operation::Construct).unwrap();

            let (result, (waited, construct)) =
                subject.settle_with(Operation::Reconstruct, Channel::Local, move |vm| {
                    if !foreign {
                        return (false, vm.run(Operation::Construct));
                    }
                    let call = ForeignCall::of(vm, Operation::Construct);
                    (call.waits(), call.join())
                });

            assert_eq!(result, Ok(()), "{kind:?} foreign={foreign}");
            assert!(!waited, "{kind:?} foreign={foreign}");
            assert!(
                refused_from(&construct, Destructed),
                "{kind:?} foreign={foreign}"
            );
            assert_eq!(
                subject.statuses(),
                joined(&[&CONSTRUCT, &DESTRUCT, &CONSTRUCT]),
                "{kind:?} foreign={foreign}"
            );
        }
    }
}

/// A `reconstruct` whose destruct phase fails, and one whose construct phase
/// fails, keep no later call out.
#[test]
fn a_failed_reconstruct_keeps_no_later_call_out() {
    for kind in [Kind::Inline, Kind::Container] {
        for construct_fails in [false, true] {
            let fail = Arc::new(Mutex::new(false));
            let hook = |fails: bool| {
                let fail = Arc::clone(&fail);
                move || match std::mem::take(&mut *fail.lock().unwrap()) && fails {
                    true => Err(VmxError::Other("hook failed".to_string())),
                    false => Ok(()),
                }
            };
            let subject = Subject::with_hook(kind, hook(construct_fails));
            if !construct_fails {
                match &subject.vm {
                    Vm::Leaf(vm) => vm.on_destruct(hook(true)),
                    Vm::Composite(vm) => vm.on_destruct(hook(true)),
                }
            }
            subject.settle(Operation::Construct).unwrap();
            *fail.lock().unwrap() = true;

            assert!(subject.settle(Operation::Reconstruct).is_err());

            let rolled_back = if construct_fails {
                Destructed
            } else {
                Constructed
            };
            assert_eq!(subject.vm.status(), rolled_back);
            subject.settle(Operation::Construct).unwrap();
            subject.settle(Operation::Reconstruct).unwrap();
            assert_eq!(subject.vm.status(), Constructed);
        }
    }
}

// Wait-for cycles and failures.

fn custom(name: &str) -> Message {
    Message::Custom {
        sender_id: 0,
        sender_name: "test".into(),
        name: name.into(),
    }
}

/// The delivering thread sends on a hub that the calling thread drains. When
/// the send waits first, the call is refused. When the call waits first, the
/// send is refused and queues its message for the calling thread's drain.
#[test]
fn a_wait_that_closes_a_cycle_is_refused() {
    for kind in KINDS {
        for call_waits_first in [false, true] {
            let subject = Subject::new(kind);
            let other_hub = MessageHub::new();
            let delivering = Arc::new(Mutex::new(None::<ThreadId>));
            let draining = Arc::new(AtomicUsize::new(0));
            let pings = Arc::new(AtomicUsize::new(0));
            let outcome = Arc::new(Mutex::new(None));
            let _drain = other_hub.subscribe({
                let vm = subject.vm.clone();
                let (delivering, draining) = (Arc::clone(&delivering), Arc::clone(&draining));
                let (pings, outcome) = (Arc::clone(&pings), Arc::clone(&outcome));
                move |message| {
                    if matches!(message, Message::Custom { name, .. } if &**name == "ping") {
                        pings.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                    draining.store(1, Ordering::SeqCst);
                    if !call_waits_first {
                        let id = delivering.lock().unwrap().expect("the delivery started");
                        wait_until(BOUND, || wait_registered_for_testing(id));
                    }
                    *outcome.lock().unwrap() = Some(vm.run(Operation::Destruct));
                }
            });

            let (result, (call, waited)) =
                subject.settle_with(Operation::Construct, Channel::Local, {
                    let (hub, delivering) = (other_hub.clone(), Arc::clone(&delivering));
                    move |_| {
                        *delivering.lock().unwrap() = Some(thread::current().id());
                        let call = ForeignCall::new({
                            let hub = hub.clone();
                            move || {
                                hub.send(custom("call"));
                                Ok(())
                            }
                        });
                        wait_until(BOUND, || draining.load(Ordering::SeqCst) == 1);
                        let waited = call_waits_first && call.waits();
                        hub.send(custom("ping"));
                        (call, waited)
                    }
                });

            result.unwrap();
            assert_eq!(waited, call_waits_first, "{kind:?}");
            assert_eq!(subject.finish(call), Ok(()), "{kind:?}");
            assert_eq!(pings.load(Ordering::SeqCst), 1, "{kind:?}");
            let outcome = outcome.lock().unwrap().take().expect("the call returned");
            if call_waits_first {
                assert_eq!(outcome, Ok(()), "{kind:?}");
                assert_eq!(
                    subject.statuses(),
                    joined(&[&CONSTRUCT, &DESTRUCT]),
                    "{kind:?}"
                );
            } else {
                assert!(refused_from(&outcome, Constructed), "{kind:?}: {outcome:?}");
                assert_eq!(subject.statuses(), CONSTRUCT, "{kind:?}");
            }
        }
    }
}

/// A publication that panics ends the transition: a waiting call wakes, and a
/// later call is admitted.
#[test]
fn a_publication_that_unwinds_ends_the_transition() {
    let hub = MessageHub::with_development_diagnostics(true);
    let vm = ComponentVm::<()>::with_services("vm", hub.clone(), NullDispatcher::new());
    let call = Arc::new(Mutex::new(None));
    let _endless = hub.subscribe({
        let (hub, vm, call) = (hub.clone(), vm.clone(), Arc::clone(&call));
        move |message| match message {
            Message::ConstructionStatusChanged(change) if change.status == Constructed => {
                let mut call = call.lock().unwrap();
                if call.is_none() {
                    let vm = vm.clone();
                    let destruct = ForeignCall::new(move || vm.destruct());
                    let waited = destruct.waits();
                    *call = Some((destruct, waited));
                    hub.send(custom("again"));
                }
            }
            Message::Custom { .. } => hub.send(custom("again")),
            _ => {}
        }
    });

    let publication = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| vm.construct()));

    assert!(publication.is_err(), "the drain bound panics");
    let (destruct, waited) = call
        .lock()
        .unwrap()
        .take()
        .expect("the status was delivered");
    assert!(waited);
    assert_eq!(destruct.join(), Ok(()));
    assert_eq!(vm.status(), Destructed);
}
