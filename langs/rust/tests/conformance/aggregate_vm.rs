use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::Duration;

use vmx::{
    ConstructionStatus, ForwardingComponentVm, Message, MessageHub, NullDispatcher, ParentHandle,
    VmNode, VmxError,
};

type TextVm = vmx::ComponentVm<&'static str>;
type NumberVm = vmx::ComponentVm<i32>;

fn text(name: &'static str) -> TextVm {
    TextVm::with_model(name, name, MessageHub::new(), NullDispatcher::new())
}

fn number(name: &'static str, value: i32) -> NumberVm {
    NumberVm::with_model(name, value, MessageHub::new(), NullDispatcher::new())
}

fn traced_text(name: &'static str, trace: Arc<Mutex<Vec<String>>>) -> TextVm {
    let component = text(name);
    component.on_construct(move || {
        trace.lock().unwrap().push(format!("construct:{name}"));
        Ok(())
    });
    component
}

fn failing_traced_text(name: &'static str, trace: Arc<Mutex<Vec<String>>>) -> TextVm {
    let component = text(name);
    component.on_construct(move || {
        trace.lock().unwrap().push(format!("construct:{name}"));
        Err(VmxError::Other("first child failed".to_string()))
    });
    component
}

macro_rules! assert_slot_notifications_precede_construction {
    ($builder:expr, $( $slot:ident => $name:literal ),+ $(,)?) => {{
        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let builder = $builder;
        $(
            let component = traced_text($name, trace.clone());
            let builder = builder.$slot(move || component.clone());
        )+
        let aggregate = builder.build().unwrap();
        let property_trace = trace.clone();
        let _subscription = aggregate.property_changed().subscribe(move |property_name| {
            if property_name.starts_with("component_") {
                property_trace
                    .lock()
                    .unwrap()
                    .push(property_name.to_string());
            }
        });

        aggregate.construct().unwrap();

        assert_eq!(
            *trace.lock().unwrap(),
            vec![
                $(stringify!($slot).to_string()),+,
                $(format!("construct:{}", $name)),+
            ]
        );
    }};
}

macro_rules! assert_slot_notifications_precede_first_child_failure {
    ($builder:expr, $first_slot:ident => $first_name:literal $(, $slot:ident => $name:literal)* $(,)?) => {{
        let trace = Arc::new(Mutex::new(Vec::<String>::new()));
        let first = failing_traced_text($first_name, trace.clone());
        let builder = $builder.$first_slot(move || first.clone());
        $(
            let component = traced_text($name, trace.clone());
            let builder = builder.$slot(move || component.clone());
        )*
        let aggregate = builder.build().unwrap();
        let property_trace = trace.clone();
        let _subscription = aggregate.property_changed().subscribe(move |property_name| {
            if property_name.starts_with("component_") {
                property_trace
                    .lock()
                    .unwrap()
                    .push(property_name.to_string());
            }
        });

        assert_eq!(
            aggregate.construct(),
            Err(VmxError::Other("first child failed".to_string()))
        );
        let mut expected = vec![stringify!($first_slot).to_string()];
        $(expected.push(stringify!($slot).to_string());)*
        expected.push(format!("construct:{}", $first_name));
        assert_eq!(*trace.lock().unwrap(), expected);
    }};
}

#[test]
fn slot_notifications_precede_child_construction_for_arities_one_through_six() {
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm1::builder()
            .name("aggregate-1")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
    );
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm2::builder()
            .name("aggregate-2")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
    );
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm3::builder()
            .name("aggregate-3")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
    );
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm4::builder()
            .name("aggregate-4")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
    );
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm5::builder()
            .name("aggregate-5")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
        component_5 => "5",
    );
    assert_slot_notifications_precede_construction!(
        vmx::AggregateVm6::builder()
            .name("aggregate-6")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
        component_5 => "5",
        component_6 => "6",
    );
}

#[test]
fn all_slot_notifications_precede_first_child_failure_for_arities_one_through_six() {
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm1::builder()
            .name("aggregate-1")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
    );
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm2::builder()
            .name("aggregate-2")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
    );
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm3::builder()
            .name("aggregate-3")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
    );
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm4::builder()
            .name("aggregate-4")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
    );
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm5::builder()
            .name("aggregate-5")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
        component_5 => "5",
    );
    assert_slot_notifications_precede_first_child_failure!(
        vmx::AggregateVm6::builder()
            .name("aggregate-6")
            .services(MessageHub::new(), NullDispatcher::new()),
        component_1 => "1",
        component_2 => "2",
        component_3 => "3",
        component_4 => "4",
        component_5 => "5",
        component_6 => "6",
    );
}

#[derive(Clone)]
struct BlockingOwnershipNode {
    inner: vmx::ComponentVm,
    block_once: Arc<AtomicBool>,
    entered: mpsc::Sender<()>,
    release: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl PartialEq for BlockingOwnershipNode {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl VmNode for BlockingOwnershipNode {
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
        let parent_id = self.inner.parent_id();
        if self.block_once.swap(false, Ordering::AcqRel) {
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
        }
        parent_id
    }

    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        self.inner.set_parent_handle(parent);
    }

    fn parent_handle(&self) -> Option<ParentHandle> {
        self.inner.parent_handle()
    }
}

fn blocking_ownership_node() -> (BlockingOwnershipNode, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered_send, entered_receive) = mpsc::channel();
    let (release_send, release_receive) = mpsc::channel();
    (
        BlockingOwnershipNode {
            inner: vmx::ComponentVm::new("shared"),
            block_once: Arc::new(AtomicBool::new(true)),
            entered: entered_send,
            release: Arc::new(Mutex::new(release_receive)),
        },
        entered_receive,
        release_send,
    )
}

#[test]
fn fixed_aggregate_exposes_parent_delegating_disposable_baseline_commands() {
    let aggregate = vmx::AggregateVm1::new("aggregate", text("member"));
    let parent = vmx::CompositeVm::new("parent");
    parent.add(aggregate.clone()).unwrap();
    parent.construct().unwrap();
    let commands = [
        aggregate.select_command(),
        aggregate.deselect_command(),
        aggregate.select_next_command(),
        aggregate.select_previous_command(),
        aggregate.reconstruct_command(),
    ];

    commands[0].execute();
    assert!(parent.current() == Some(aggregate.clone()));
    commands[1].execute();
    assert!(parent.current().is_none());
    commands[4].execute();
    assert!(aggregate.is_constructed());

    aggregate.dispose().unwrap();
    assert!(commands.iter().all(|command| !command.can_execute()));
}

/// AGG-001 — Arity-1 ComponentN factory invoked on construct
#[test]
fn arity1_constructs_component1() {
    let component = text("one");
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let expected = component.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            observed.fetch_add(1, Ordering::SeqCst);
            expected.clone()
        })
        .build()
        .unwrap();

    assert_eq!(aggregate.component_1(), None);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    aggregate.construct().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(component.status(), ConstructionStatus::Constructed);
    assert_eq!(aggregate.component_1(), Some(component));
}

/// AGG-002 — Arity-2 both components reach Constructed
#[test]
fn arity2_constructs_heterogeneous_components() {
    let first = text("one");
    let second = number("two", 2);
    let first_factory = first.clone();
    let second_factory = second.clone();
    let aggregate = vmx::AggregateVm2::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || first_factory.clone())
        .component_2(move || second_factory.clone())
        .build()
        .unwrap();

    assert_eq!(aggregate.component_1(), None);
    assert_eq!(aggregate.component_2(), None);

    aggregate.construct().unwrap();

    assert_eq!(aggregate.component_1(), Some(first.clone()));
    assert_eq!(aggregate.component_2(), Some(second.clone()));
    assert_eq!(first.status(), ConstructionStatus::Constructed);
    assert_eq!(second.status(), ConstructionStatus::Constructed);
    assert_eq!(aggregate.status(), ConstructionStatus::Constructed);
}

/// AGG-010 — construct after destruct disposes the slot instances it replaces
#[test]
fn construct_after_destruct_disposes_replaced_lazy_slots() {
    let aggregate = vmx::AggregateVm2::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(|| text("one"))
        .component_2(|| number("two", 2))
        .build()
        .unwrap();
    aggregate.construct().unwrap();
    let old_1 = aggregate.component_1().unwrap();

    aggregate.destruct().unwrap();
    aggregate.construct().unwrap();

    let new_1 = aggregate.component_1().unwrap();
    assert_eq!(old_1.status(), ConstructionStatus::Disposed);
    assert_ne!(new_1, old_1);
    assert_eq!(new_1.status(), ConstructionStatus::Constructed);
}

/// AGG-003 — Arity-5 all five components reach Constructed before parent
#[test]
fn arity5_constructs_all_components() {
    let hub = MessageHub::new();
    let child =
        |name: &'static str| TextVm::with_model(name, name, hub.clone(), NullDispatcher::new());
    let (a, b, c, d, e) = (child("a"), child("b"), child("c"), child("d"), child("e"));
    let children = [a.clone(), b.clone(), c.clone(), d.clone(), e.clone()];
    let (fa, fb, fc, fd, fe) = (a.clone(), b.clone(), c.clone(), d.clone(), e.clone());
    let aggregate = vmx::AggregateVm5::builder()
        .name("aggregate")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(move || fa.clone())
        .component_2(move || fb.clone())
        .component_3(move || fc.clone())
        .component_4(move || fd.clone())
        .component_5(move || fe.clone())
        .build()
        .unwrap();
    let aggregate_id = aggregate.id();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let observed_inner = observed.clone();
    let _subscription = hub.subscribe(move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.sender_id == aggregate_id && change.status == ConstructionStatus::Constructed
            {
                // Snapshot every component's status at the moment the
                // aggregate's Constructed message is observed.
                observed_inner.lock().unwrap().push(
                    children
                        .iter()
                        .map(|child| child.status())
                        .collect::<Vec<_>>(),
                );
            }
        }
    });

    aggregate.construct().unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![vec![ConstructionStatus::Constructed; 5]],
        "exactly one aggregate Constructed message, after all five components"
    );
    assert_eq!(aggregate.component_5(), Some(e));
}

/// AGG-004 — ComponentN property change fires on construct
#[test]
fn component_property_changes_fire_on_construct() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let aggregate = vmx::AggregateVm3::with_services(
        "aggregate",
        hub.clone(),
        NullDispatcher::new(),
        text("one"),
        number("two", 2),
        text("three"),
    );

    aggregate.construct().unwrap();

    let aggregate_id = aggregate.id();
    let mut property_names = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change)
                if change.sender_id == aggregate_id
                    && change.property_name.starts_with("component_") =>
            {
                Some(change.property_name)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    property_names.sort();
    assert_eq!(
        property_names,
        vec!["component_1", "component_2", "component_3"]
    );
}

/// AGG-005 — Destruction waits for all children Destructed
#[test]
fn arity2_destructs_all_components() {
    let first = text("one");
    let second = number("two", 2);
    let aggregate = vmx::AggregateVm2::new("aggregate", first.clone(), second.clone());
    aggregate.construct().unwrap();

    aggregate.destruct().unwrap();

    assert_eq!(first.status(), ConstructionStatus::Destructed);
    assert_eq!(second.status(), ConstructionStatus::Destructed);
    assert_eq!(aggregate.status(), ConstructionStatus::Destructed);
}

/// AGG-006 — Arity-6 all six components reach Constructed; destruction waits for all
#[test]
fn arity6_constructs_and_destructs_all_components() {
    let a = text("a");
    let b = text("b");
    let c = text("c");
    let d = text("d");
    let e = text("e");
    let f = text("f");
    let (fa, fb, fc, fd, fe, ff) = (
        a.clone(),
        b.clone(),
        c.clone(),
        d.clone(),
        e.clone(),
        f.clone(),
    );
    let aggregate = vmx::AggregateVm6::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || fa.clone())
        .component_2(move || fb.clone())
        .component_3(move || fc.clone())
        .component_4(move || fd.clone())
        .component_5(move || fe.clone())
        .component_6(move || ff.clone())
        .build()
        .unwrap();

    let components = [&a, &b, &c, &d, &e, &f];
    assert_eq!(aggregate.status(), ConstructionStatus::Destructed);

    aggregate.construct().unwrap();
    for (index, component) in components.iter().enumerate() {
        assert_eq!(
            component.status(),
            ConstructionStatus::Constructed,
            "component_{}",
            index + 1
        );
    }
    assert_eq!(aggregate.status(), ConstructionStatus::Constructed);
    assert_eq!(aggregate.component_1(), Some(a.clone()));
    assert_eq!(aggregate.component_6(), Some(f.clone()));

    aggregate.destruct().unwrap();
    for (index, component) in components.iter().enumerate() {
        assert_eq!(
            component.status(),
            ConstructionStatus::Destructed,
            "component_{}",
            index + 1
        );
    }
    assert_eq!(aggregate.status(), ConstructionStatus::Destructed);
}

#[test]
fn arities3_through6_expose_every_slot_and_implement_vm_node() {
    fn assert_vm_node<T: VmNode>(_: &T) {}

    let a = text("a");
    let b = text("b");
    let c = text("c");
    let d = text("d");
    let e = text("e");
    let f = text("f");

    let (a3, b3, c3) = (a.clone(), b.clone(), c.clone());
    let aggregate3 = vmx::AggregateVm3::builder()
        .name("three")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || a3.clone())
        .component_2(move || b3.clone())
        .component_3(move || c3.clone())
        .build()
        .unwrap();
    assert_vm_node(&aggregate3);
    assert_eq!(aggregate3.component_1(), None);
    aggregate3.construct().unwrap();
    assert_eq!(aggregate3.component_1(), Some(a));
    assert_eq!(aggregate3.component_2(), Some(b));
    assert_eq!(aggregate3.component_3(), Some(c));
    aggregate3.destruct().unwrap();
    aggregate3.dispose().unwrap();
    assert_eq!(aggregate3.status(), ConstructionStatus::Disposed);

    let (a4, b4, c4, d4) = (text("a4"), text("b4"), text("c4"), d.clone());
    let (fa4, fb4, fc4, fd4) = (a4.clone(), b4.clone(), c4.clone(), d4.clone());
    let aggregate4 = vmx::AggregateVm4::builder()
        .name("four")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || fa4.clone())
        .component_2(move || fb4.clone())
        .component_3(move || fc4.clone())
        .component_4(move || fd4.clone())
        .build()
        .unwrap();
    assert_vm_node(&aggregate4);
    assert_eq!(aggregate4.component_4(), None);
    aggregate4.construct().unwrap();
    assert_eq!(aggregate4.component_4(), Some(d4));
    aggregate4.destruct().unwrap();
    aggregate4.dispose().unwrap();
    assert_eq!(aggregate4.status(), ConstructionStatus::Disposed);

    let aggregate5 = vmx::AggregateVm5::new(
        "five",
        text("a5"),
        text("b5"),
        text("c5"),
        text("d5"),
        e.clone(),
    );
    assert_vm_node(&aggregate5);
    assert_eq!(aggregate5.component_5(), Some(e));
    aggregate5.dispose().unwrap();
    assert_eq!(aggregate5.status(), ConstructionStatus::Disposed);

    let aggregate6 = vmx::AggregateVm6::new(
        "six",
        text("a6"),
        text("b6"),
        text("c6"),
        text("d6"),
        text("e6"),
        f.clone(),
    );
    assert_vm_node(&aggregate6);
    assert_eq!(aggregate6.component_6(), Some(f));
    aggregate6.dispose().unwrap();
    assert_eq!(aggregate6.status(), ConstructionStatus::Disposed);
}

#[test]
fn fixed_aggregate_rejects_owned_and_duplicate_components() {
    let child = text("child");
    let old_parent = vmx::CompositeVm::new("old");
    old_parent.add(child.clone()).unwrap();

    assert!(matches!(
        vmx::AggregateVm1::try_new("aggregate", child.clone()),
        Err(VmxError::InconsistentParent)
    ));
    assert_eq!(old_parent.items(), vec![child.clone()]);

    let duplicate = text("duplicate");
    assert!(matches!(
        vmx::AggregateVm2::try_new("aggregate", duplicate.clone(), duplicate),
        Err(VmxError::DuplicateChild)
    ));

    let inner = text("forwarded-duplicate");
    let first_alias = ForwardingComponentVm::new(inner.clone());
    let second_alias = ForwardingComponentVm::new(inner.clone());
    assert!(matches!(
        vmx::AggregateVm2::try_new("aggregate", first_alias, second_alias),
        Err(VmxError::DuplicateChild)
    ));

    let old_parent = vmx::CompositeVm::new("forwarded-old-parent");
    old_parent.add(inner.clone()).unwrap();
    assert!(matches!(
        vmx::AggregateVm1::try_new("aggregate", ForwardingComponentVm::new(inner.clone())),
        Err(VmxError::InconsistentParent)
    ));
    assert_eq!(old_parent.items(), vec![inner]);
}

#[test]
fn fixed_aggregate_reconstruct_rejects_its_current_slot_without_disposing_it() {
    let child = text("child");
    let candidate = child.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || candidate.clone())
        .build()
        .unwrap();
    aggregate.construct().unwrap();

    assert_eq!(aggregate.reconstruct(), Err(VmxError::InconsistentParent));
    assert_eq!(aggregate.component_1(), Some(child.clone()));
    assert_eq!(child.status(), ConstructionStatus::Destructed);
    assert_eq!(child.parent_id(), Some(aggregate.id()));
}

/// A lazy slot factory runs on every construct, so a held child fails (#1904, ADR-0445).
#[test]
fn held_lazy_slot_factory_fails_the_second_construct() {
    let child = text("child");
    let candidate = child.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || candidate.clone())
        .build()
        .unwrap();
    aggregate.construct().unwrap();
    aggregate.destruct().unwrap();

    assert_eq!(aggregate.construct(), Err(VmxError::InconsistentParent));
    assert_eq!(aggregate.component_1(), Some(child.clone()));
    assert_eq!(child.status(), ConstructionStatus::Destructed);
}

#[test]
fn concurrent_fixed_aggregates_cannot_both_claim_one_child() {
    let (child, entered, release) = blocking_ownership_node();
    let (first_send, first_receive) = mpsc::channel();
    let first_child = child.clone();
    let first = std::thread::spawn(move || {
        first_send
            .send(vmx::AggregateVm1::try_new("first", first_child))
            .unwrap();
    });
    entered.recv_timeout(Duration::from_secs(1)).unwrap();

    let (second_send, second_receive) = mpsc::channel();
    let second_child = child.clone();
    let second = std::thread::spawn(move || {
        second_send
            .send(vmx::AggregateVm1::try_new("second", second_child))
            .unwrap();
    });
    let second_result = second_receive.recv_timeout(Duration::from_secs(1)).unwrap();
    release.send(()).unwrap();
    let first_result = first_receive.recv_timeout(Duration::from_secs(1)).unwrap();
    first.join().unwrap();
    second.join().unwrap();

    let successes = usize::from(first_result.is_ok()) + usize::from(second_result.is_ok());
    assert_eq!(successes, 1);
    assert!(matches!(
        first_result.as_ref().err().or(second_result.as_ref().err()),
        Some(VmxError::OwnershipTransactionInProgress | VmxError::InconsistentParent)
    ));
}

fn assert_disposal_failure_keeps_reconstructed_slots_consistent(failing_slot: usize) {
    let first = text("first");
    let second = text("second");
    if failing_slot == 1 {
        first.on_dispose(|| Err(VmxError::Other("first disposal failed".to_string())));
    } else {
        second.on_dispose(|| Err(VmxError::Other("second disposal failed".to_string())));
    }
    let replacement1 = text("replacement-1");
    let replacement2 = text("replacement-2");
    let calls1 = Arc::new(AtomicUsize::new(0));
    let calls2 = Arc::new(AtomicUsize::new(0));
    let observed1 = Arc::clone(&calls1);
    let observed2 = Arc::clone(&calls2);
    let original1 = first.clone();
    let original2 = second.clone();
    let next1 = replacement1.clone();
    let next2 = replacement2.clone();
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let aggregate = vmx::AggregateVm2::builder()
        .name("aggregate")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(move || {
            if observed1.fetch_add(1, Ordering::SeqCst) == 0 {
                original1.clone()
            } else {
                next1.clone()
            }
        })
        .component_2(move || {
            if observed2.fetch_add(1, Ordering::SeqCst) == 0 {
                original2.clone()
            } else {
                next2.clone()
            }
        })
        .build()
        .unwrap();
    aggregate.construct().unwrap();
    let local_names = Arc::new(Mutex::new(Vec::new()));
    let observed_names = Arc::clone(&local_names);
    let _subscription = aggregate.property_changed().subscribe(move |name| {
        if name.starts_with("component_") {
            observed_names.lock().unwrap().push(name.to_string());
        }
    });
    let initial_hub_count = recorder.messages()
        .iter()
        .filter(|message| matches!(message, Message::PropertyChanged(change) if change.property_name.starts_with("component_")))
        .count();

    assert!(matches!(aggregate.reconstruct(), Err(VmxError::Other(_))));

    assert_eq!(
        *local_names.lock().unwrap(),
        vec!["component_1".to_string(), "component_2".to_string()]
    );
    let final_hub_count = recorder.messages()
        .iter()
        .filter(|message| matches!(message, Message::PropertyChanged(change) if change.property_name.starts_with("component_")))
        .count();
    assert_eq!(final_hub_count - initial_hub_count, 2);

    assert_eq!(aggregate.component_1(), Some(replacement1.clone()));
    assert_eq!(aggregate.component_2(), Some(replacement2.clone()));
    assert_eq!(first.parent_id(), None);
    assert_eq!(second.parent_id(), None);
    assert_eq!(replacement1.parent_id(), Some(aggregate.id()));
    assert_eq!(replacement2.parent_id(), Some(aggregate.id()));
    let destination = vmx::CompositeVm::new("destination");
    assert_eq!(
        destination.add(replacement1),
        Err(VmxError::InconsistentParent)
    );
    assert_eq!(
        destination.add(replacement2),
        Err(VmxError::InconsistentParent)
    );
}

/// AGG-007 — a first-slot cleanup failure is retained while every candidate commits
#[test]
fn first_slot_disposal_failure_keeps_reconstructed_slots_consistent() {
    assert_disposal_failure_keeps_reconstructed_slots_consistent(1);
}

#[test]
fn later_slot_disposal_failure_keeps_reconstructed_slots_consistent() {
    assert_disposal_failure_keeps_reconstructed_slots_consistent(2);
}

#[test]
fn fixed_aggregate_component_cannot_transfer_to_mutable_parent() {
    let child = text("child");
    let aggregate = vmx::AggregateVm1::try_new("aggregate", child.clone()).unwrap();
    let destination = vmx::CompositeVm::new("destination");

    assert_eq!(
        destination.add(child.clone()),
        Err(VmxError::InconsistentParent)
    );
    assert!(destination.is_empty());
    assert_eq!(aggregate.component_1(), Some(child));
}

#[test]
fn child_can_reattach_after_its_previous_owner_is_dropped() {
    let composite_child = text("composite-child");
    {
        let owner = vmx::CompositeVm::new("composite-owner");
        owner.add(composite_child.clone()).unwrap();
    }
    assert_eq!(composite_child.parent_id(), None);
    let composite_destination = vmx::GroupVm::new("composite-destination");
    composite_destination.add(composite_child.clone()).unwrap();
    assert_eq!(
        composite_child.parent_id(),
        Some(composite_destination.id())
    );

    let group_child = text("group-child");
    {
        let owner = vmx::GroupVm::new("group-owner");
        owner.add(group_child.clone()).unwrap();
    }
    assert_eq!(group_child.parent_id(), None);
    let group_destination = vmx::CompositeVm::new("group-destination");
    group_destination.add(group_child.clone()).unwrap();
    assert_eq!(group_child.parent_id(), Some(group_destination.id()));

    let aggregate_child = text("aggregate-child");
    {
        let _owner =
            vmx::AggregateVm1::try_new("aggregate-owner", aggregate_child.clone()).unwrap();
    }
    assert_eq!(aggregate_child.parent_id(), None);
    let aggregate_destination = vmx::CompositeVm::new("aggregate-destination");
    aggregate_destination.add(aggregate_child.clone()).unwrap();
    assert_eq!(
        aggregate_child.parent_id(),
        Some(aggregate_destination.id())
    );
}

#[test]
fn builders_require_every_field_and_remain_independent_when_cloned() {
    let first = text("first");
    let second = number("second", 2);
    let first_factory = first.clone();
    let second_factory = second.clone();
    let base = vmx::AggregateVm2::<TextVm, NumberVm>::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new());
    let missing_second = base.clone().component_1(move || first_factory.clone());

    assert!(matches!(
        missing_second.clone().build(),
        Err(VmxError::BuilderValidation(message)) if message == "component_2 is required"
    ));
    assert!(matches!(
        base.build(),
        Err(VmxError::BuilderValidation(message)) if message == "component_1 is required"
    ));

    let aggregate = missing_second
        .component_2(move || second_factory.clone())
        .build()
        .unwrap();
    assert_eq!(aggregate.name(), "aggregate");
    assert_eq!(aggregate.hint(), "");
}

#[test]
fn reconstruct_reinvokes_factories_and_disposes_replaced_slots() {
    type GeneratedVm = vmx::ComponentVm<usize>;

    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let aggregate = vmx::AggregateVm1::<GeneratedVm>::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            let generation = observed.fetch_add(1, Ordering::SeqCst) + 1;
            GeneratedVm::with_model(
                "generated",
                generation,
                MessageHub::new(),
                NullDispatcher::new(),
            )
        })
        .build()
        .unwrap();

    aggregate.construct().unwrap();
    let first = aggregate.component_1().unwrap();
    assert_eq!(first.model(), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(aggregate.status(), ConstructionStatus::Constructed);
    aggregate.construct().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(aggregate.component_1().unwrap().id(), first.id());

    aggregate.reconstruct().unwrap();
    let second = aggregate.component_1().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_ne!(first.id(), second.id());
    assert_eq!(first.status(), ConstructionStatus::Disposed);
    assert_eq!(second.model(), 2);
    assert_eq!(second.status(), ConstructionStatus::Constructed);
    assert!(aggregate.is_constructed());

    aggregate.dispose().unwrap();
    assert_eq!(
        aggregate.construct(),
        Err(VmxError::InvalidLifecycleTransition {
            from: ConstructionStatus::Disposed,
            operation: "construct",
        })
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// AGG-007 — re-entrant disposal makes the aggregate terminal; no candidate commits
#[test]
fn aggregate_vm1_reconstruct_aborts_when_previous_disposal_disposes_parent() {
    let old = vmx::ComponentVm::new("old");
    let candidate = vmx::ComponentVm::new("candidate");
    let aggregate_holder = Arc::new(Mutex::new(None));
    let disposal_target = Arc::clone(&aggregate_holder);
    old.on_dispose(move || {
        let aggregate: vmx::AggregateVm1<vmx::ComponentVm> = disposal_target
            .lock()
            .unwrap()
            .clone()
            .expect("aggregate installed before construction");
        aggregate.dispose()
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let first = old.clone();
    let next = candidate.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed.fetch_add(1, Ordering::SeqCst) == 0 {
                first.clone()
            } else {
                next.clone()
            }
        })
        .build()
        .unwrap();
    *aggregate_holder.lock().unwrap() = Some(aggregate.clone());
    aggregate.construct().unwrap();

    aggregate.reconstruct().unwrap();

    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
    assert_eq!(aggregate.component_1().unwrap().id(), old.id());
    assert_eq!(candidate.status(), ConstructionStatus::Disposed);
}

#[test]
fn aggregate_vm2_reconstruct_aborts_all_candidates_when_previous_disposal_disposes_parent() {
    let old1 = vmx::ComponentVm::new("old-1");
    let old2 = vmx::ComponentVm::new("old-2");
    let candidate1 = vmx::ComponentVm::new("candidate-1");
    let candidate2 = vmx::ComponentVm::new("candidate-2");
    let aggregate_holder = Arc::new(Mutex::new(None));
    let disposal_target = Arc::clone(&aggregate_holder);
    old1.on_dispose(move || {
        let aggregate: vmx::AggregateVm2<vmx::ComponentVm, vmx::ComponentVm> = disposal_target
            .lock()
            .unwrap()
            .clone()
            .expect("aggregate installed before construction");
        aggregate.dispose()
    });
    let calls1 = Arc::new(AtomicUsize::new(0));
    let calls2 = Arc::new(AtomicUsize::new(0));
    let observed1 = Arc::clone(&calls1);
    let observed2 = Arc::clone(&calls2);
    let first1 = old1.clone();
    let first2 = old2.clone();
    let next1 = candidate1.clone();
    let next2 = candidate2.clone();
    let aggregate = vmx::AggregateVm2::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed1.fetch_add(1, Ordering::SeqCst) == 0 {
                first1.clone()
            } else {
                next1.clone()
            }
        })
        .component_2(move || {
            if observed2.fetch_add(1, Ordering::SeqCst) == 0 {
                first2.clone()
            } else {
                next2.clone()
            }
        })
        .build()
        .unwrap();
    *aggregate_holder.lock().unwrap() = Some(aggregate.clone());
    aggregate.construct().unwrap();

    aggregate.reconstruct().unwrap();

    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
    assert_eq!(aggregate.component_1().unwrap().id(), old1.id());
    assert_eq!(aggregate.component_2().unwrap().id(), old2.id());
    assert_eq!(candidate1.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate2.status(), ConstructionStatus::Disposed);
}

/// AGG-007 — concurrent disposal makes the aggregate terminal; no candidate commits
#[test]
fn aggregate_reconstruct_serializes_concurrent_parent_disposal() {
    let old = vmx::ComponentVm::new("old");
    let candidate = vmx::ComponentVm::new("candidate");
    let (entered_send, entered_receive) = mpsc::channel();
    let (release_send, release_receive) = mpsc::channel();
    let release_receive = Arc::new(Mutex::new(release_receive));
    old.on_dispose({
        let release_receive = Arc::clone(&release_receive);
        move || {
            entered_send.send(()).unwrap();
            release_receive.lock().unwrap().recv().unwrap();
            Ok(())
        }
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let first = old.clone();
    let next = candidate.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed.fetch_add(1, Ordering::SeqCst) == 0 {
                first.clone()
            } else {
                next.clone()
            }
        })
        .build()
        .unwrap();
    aggregate.construct().unwrap();

    let reconstructing = {
        let aggregate = aggregate.clone();
        std::thread::spawn(move || aggregate.reconstruct())
    };
    entered_receive
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let (disposed_send, disposed_receive) = mpsc::channel();
    let disposing = {
        let aggregate = aggregate.clone();
        std::thread::spawn(move || disposed_send.send(aggregate.dispose()).unwrap())
    };
    let early_disposal = disposed_receive.recv_timeout(Duration::from_millis(50));
    assert!(
        early_disposal.is_err(),
        "early disposal: {early_disposal:?}"
    );
    release_send.send(()).unwrap();

    reconstructing.join().unwrap().unwrap();
    disposed_receive
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    disposing.join().unwrap();
    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate.status(), ConstructionStatus::Disposed);
}

#[test]
fn aggregate_reconstruct_serializes_disposal_before_replacement_factory_runs() {
    let old = vmx::ComponentVm::new("old");
    let candidate = vmx::ComponentVm::new("candidate");
    let (entered_send, entered_receive) = mpsc::channel();
    let (release_send, release_receive) = mpsc::channel();
    let release_receive = Arc::new(Mutex::new(release_receive));
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let first = old.clone();
    let next = candidate.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed.fetch_add(1, Ordering::SeqCst) == 0 {
                first.clone()
            } else {
                entered_send.send(()).unwrap();
                release_receive.lock().unwrap().recv().unwrap();
                next.clone()
            }
        })
        .build()
        .unwrap();
    aggregate.construct().unwrap();

    let reconstructing = {
        let aggregate = aggregate.clone();
        std::thread::spawn(move || aggregate.reconstruct())
    };
    entered_receive
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let (disposed_send, disposed_receive) = mpsc::channel();
    let disposing = {
        let aggregate = aggregate.clone();
        std::thread::spawn(move || disposed_send.send(aggregate.dispose()).unwrap())
    };
    assert!(
        disposed_receive
            .recv_timeout(Duration::from_millis(50))
            .is_err(),
        "parent disposal must wait for replacement production and commit"
    );
    release_send.send(()).unwrap();

    reconstructing.join().unwrap().unwrap();
    disposed_receive
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    disposing.join().unwrap();
    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate.parent_id(), None);
}

#[test]
fn deferred_parent_disposal_failure_is_returned_from_reconstruct() {
    let old = vmx::ComponentVm::new("old");
    let candidate = vmx::ComponentVm::new("candidate");
    let aggregate_holder = Arc::new(Mutex::new(None));
    let disposal_target = Arc::clone(&aggregate_holder);
    old.on_dispose(move || {
        let aggregate: vmx::AggregateVm1<vmx::ComponentVm> = disposal_target
            .lock()
            .unwrap()
            .clone()
            .expect("aggregate installed before construction");
        aggregate.dispose()
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = Arc::clone(&calls);
    let first = old.clone();
    let next = candidate.clone();
    let aggregate = vmx::AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed.fetch_add(1, Ordering::SeqCst) == 0 {
                first.clone()
            } else {
                next.clone()
            }
        })
        .build()
        .unwrap();
    aggregate.on_dispose(|| Err(VmxError::Other("terminal failure".to_string())));
    *aggregate_holder.lock().unwrap() = Some(aggregate.clone());
    aggregate.construct().unwrap();

    let result = aggregate.reconstruct();

    assert_eq!(result, Err(VmxError::Other("terminal failure".to_string())));
    assert_eq!(aggregate.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate.status(), ConstructionStatus::Disposed);
}

/// AGG-007 — Fixed-slot reconstruction preserves ownership or commits all candidates.
#[test]
fn failed_reconstruction_preserves_all_previous_slots_and_parent_links() {
    let first = text("first");
    let second = text("second");
    let replacement = text("replacement");
    let foreign = text("foreign");
    let foreign_parent = vmx::CompositeVm::new("foreign-parent");
    foreign_parent.add(foreign.clone()).unwrap();

    let first_calls = Arc::new(AtomicUsize::new(0));
    let second_calls = Arc::new(AtomicUsize::new(0));
    let observed_first = Arc::clone(&first_calls);
    let observed_second = Arc::clone(&second_calls);
    let original_first = first.clone();
    let original_second = second.clone();
    let next_first = replacement.clone();
    let invalid_second = foreign.clone();
    let aggregate = vmx::AggregateVm2::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(move || {
            if observed_first.fetch_add(1, Ordering::SeqCst) == 0 {
                original_first.clone()
            } else {
                next_first.clone()
            }
        })
        .component_2(move || {
            if observed_second.fetch_add(1, Ordering::SeqCst) == 0 {
                original_second.clone()
            } else {
                invalid_second.clone()
            }
        })
        .build()
        .unwrap();
    aggregate.construct().unwrap();

    assert_eq!(aggregate.reconstruct(), Err(VmxError::InconsistentParent));

    assert_eq!(aggregate.component_1(), Some(first.clone()));
    assert_eq!(aggregate.component_2(), Some(second.clone()));
    assert_eq!(first.parent_id(), Some(aggregate.id()));
    assert_eq!(second.parent_id(), Some(aggregate.id()));
    assert_eq!(replacement.parent_id(), None);
    assert_eq!(foreign.parent_id(), Some(foreign_parent.id()));
}

/// AGG-007 — `reconstruct_command()` runs the full fixed-slot reconstruction:
/// every factory re-runs and each replaced child is disposed, for all arities.
#[test]
fn reconstruct_command_reruns_factories_and_disposes_replaced_children() {
    macro_rules! assert_command_reconstructs {
        ($builder:expr, $($slot:ident),+) => {{
            let calls = Arc::new(AtomicUsize::new(0));
            let builder = $builder.name("aggregate").services(MessageHub::new(), NullDispatcher::new());
            $(
                let slot_calls = Arc::clone(&calls);
                let builder = builder.$slot(move || {
                    slot_calls.fetch_add(1, Ordering::SeqCst);
                    text(stringify!($slot))
                });
            )+
            let aggregate = builder.build().unwrap();
            aggregate.construct().unwrap();
            let before = vec![$(aggregate.$slot().unwrap()),+];
            let factory_calls = calls.load(Ordering::SeqCst);

            aggregate.reconstruct_command().execute();

            assert_eq!(aggregate.status(), ConstructionStatus::Constructed);
            assert_eq!(calls.load(Ordering::SeqCst), factory_calls * 2);
            for old in &before {
                assert_eq!(old.status(), ConstructionStatus::Disposed);
            }
            let after = vec![$(aggregate.$slot().unwrap()),+];
            for (old, new) in before.iter().zip(&after) {
                assert_ne!(old.id(), new.id());
                assert_eq!(new.status(), ConstructionStatus::Constructed);
            }
        }};
    }

    assert_command_reconstructs!(vmx::AggregateVm1::builder(), component_1);
    assert_command_reconstructs!(vmx::AggregateVm2::builder(), component_1, component_2);
    assert_command_reconstructs!(
        vmx::AggregateVm3::builder(),
        component_1,
        component_2,
        component_3
    );
    assert_command_reconstructs!(
        vmx::AggregateVm4::builder(),
        component_1,
        component_2,
        component_3,
        component_4
    );
    assert_command_reconstructs!(
        vmx::AggregateVm5::builder(),
        component_1,
        component_2,
        component_3,
        component_4,
        component_5
    );
    assert_command_reconstructs!(
        vmx::AggregateVm6::builder(),
        component_1,
        component_2,
        component_3,
        component_4,
        component_5,
        component_6
    );
}

#[derive(Clone)]
enum CycleNode {
    Leaf(Box<TextVm>),
    Aggregate(Box<vmx::AggregateVm2<CycleNode, CycleNode>>),
}

impl PartialEq for CycleNode {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

macro_rules! delegate_cycle_node {
    ($node:expr, $method:ident $(, $arg:expr)*) => {
        match $node {
            CycleNode::Leaf(node) => VmNode::$method(&**node $(, $arg)*),
            CycleNode::Aggregate(node) => VmNode::$method(&**node $(, $arg)*),
        }
    };
}

impl VmNode for CycleNode {
    fn id(&self) -> usize {
        delegate_cycle_node!(self, id)
    }
    fn construct(&self) -> vmx::VmxResult<()> {
        delegate_cycle_node!(self, construct)
    }
    fn destruct(&self) -> vmx::VmxResult<()> {
        delegate_cycle_node!(self, destruct)
    }
    fn dispose(&self) -> vmx::VmxResult<()> {
        delegate_cycle_node!(self, dispose)
    }
    fn status(&self) -> ConstructionStatus {
        delegate_cycle_node!(self, status)
    }
    fn set_parent_id(&self, parent_id: Option<usize>) {
        delegate_cycle_node!(self, set_parent_id, parent_id)
    }
    fn parent_id(&self) -> Option<usize> {
        delegate_cycle_node!(self, parent_id)
    }
    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        delegate_cycle_node!(self, set_parent_handle, parent)
    }
    fn parent_handle(&self) -> Option<ParentHandle> {
        delegate_cycle_node!(self, parent_handle)
    }
}

/// AGG-007 — a candidate that is the aggregate itself fails cycle preflight
/// before any slot commits: no slot notification, no slot or parent change,
/// and a later construct with a valid factory succeeds.
#[test]
fn aggregate_factory_returning_the_aggregate_fails_cycle_preflight() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let own = Arc::new(Mutex::new(None::<vmx::AggregateVm2<CycleNode, CycleNode>>));
    let return_self = Arc::new(AtomicBool::new(true));
    let factory_own = Arc::clone(&own);
    let factory_flag = Arc::clone(&return_self);
    let aggregate = vmx::AggregateVm2::<CycleNode, CycleNode>::builder()
        .name("cyclic")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(move || {
            if factory_flag.load(Ordering::SeqCst) {
                CycleNode::Aggregate(Box::new(factory_own.lock().unwrap().clone().unwrap()))
            } else {
                CycleNode::Leaf(Box::new(text("first")))
            }
        })
        .component_2(|| CycleNode::Leaf(Box::new(text("second"))))
        .build()
        .unwrap();
    *own.lock().unwrap() = Some(aggregate.clone());

    assert_eq!(aggregate.construct(), Err(VmxError::OwnershipCycle));

    assert_eq!(aggregate.status(), ConstructionStatus::Destructed);
    assert!(aggregate.component_1().is_none());
    assert!(aggregate.component_2().is_none());
    assert_eq!(VmNode::parent_id(&aggregate), None);
    assert!(VmNode::parent_handle(&aggregate).is_none());
    assert!(!recorder.messages().iter().any(|message| matches!(
        message,
        Message::PropertyChanged(change) if change.sender_id == aggregate.id()
    )));

    return_self.store(false, Ordering::SeqCst);
    aggregate.construct().unwrap();
    assert_eq!(aggregate.status(), ConstructionStatus::Constructed);
    assert_eq!(
        aggregate.component_1().map(|node| node.status()),
        Some(ConstructionStatus::Constructed)
    );
    *own.lock().unwrap() = None;
}

/// A candidate that is an ancestor of the aggregate (its parent or its
/// grandparent) fails cycle preflight before any slot commits: no slot
/// notification, no slot change, and no ownership change on either side. A
/// later construct with a valid factory succeeds.
#[test]
fn aggregate_factory_returning_an_ancestor_fails_cycle_preflight() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let candidate = Arc::new(Mutex::new(None::<CycleNode>));
    let factory_candidate = Arc::clone(&candidate);
    let inner = vmx::AggregateVm2::<CycleNode, CycleNode>::builder()
        .name("inner")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(move || {
            factory_candidate
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| CycleNode::Leaf(Box::new(text("first"))))
        })
        .component_2(|| CycleNode::Leaf(Box::new(text("second"))))
        .build()
        .unwrap();
    let parent = vmx::AggregateVm2::with_services(
        "parent",
        hub.clone(),
        NullDispatcher::new(),
        CycleNode::Aggregate(Box::new(inner.clone())),
        CycleNode::Leaf(Box::new(text("uncle"))),
    );
    let grandparent = vmx::AggregateVm2::with_services(
        "grandparent",
        hub.clone(),
        NullDispatcher::new(),
        CycleNode::Aggregate(Box::new(parent.clone())),
        CycleNode::Leaf(Box::new(text("great-uncle"))),
    );
    assert_eq!(VmNode::parent_id(&inner), Some(parent.id()));
    assert_eq!(VmNode::parent_id(&parent), Some(grandparent.id()));

    for (ancestor, ancestor_parent) in [
        (parent.clone(), Some(grandparent.id())),
        (grandparent.clone(), None),
    ] {
        *candidate.lock().unwrap() = Some(CycleNode::Aggregate(Box::new(ancestor.clone())));

        assert_eq!(inner.construct(), Err(VmxError::OwnershipCycle));

        assert_eq!(inner.status(), ConstructionStatus::Destructed);
        assert!(inner.component_1().is_none());
        assert!(inner.component_2().is_none());
        assert_eq!(VmNode::parent_id(&inner), Some(parent.id()));
        assert_eq!(VmNode::parent_id(&ancestor), ancestor_parent);
        assert_eq!(ancestor.status(), ConstructionStatus::Destructed);
    }
    assert!(!recorder.messages().iter().any(|message| matches!(
        message,
        Message::PropertyChanged(change) if change.sender_id == inner.id()
    )));

    *candidate.lock().unwrap() = None;
    inner.construct().unwrap();
    assert_eq!(inner.status(), ConstructionStatus::Constructed);
    assert_eq!(
        inner.component_1().map(|node| node.status()),
        Some(ConstructionStatus::Constructed)
    );
}
