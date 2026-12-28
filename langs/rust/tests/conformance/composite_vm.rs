use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use vmx::{
    CollectionChangeAction, ConstructionStatus, Dispatcher, ImmediateDispatcher, ManualDispatcher,
    Message, MessageHub, NullDispatcher, ObservableMembershipSource, VmNode, VmxError,
};

type Child = vmx::ComponentVm<&'static str>;

fn child(name: &'static str) -> Child {
    Child::with_model(name, name, MessageHub::new(), NullDispatcher::new())
}

fn collection_actions(recorder: &vmx::MessageRecorder) -> Vec<CollectionChangeAction> {
    recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) => Some(change.action),
            _ => None,
        })
        .collect()
}

#[test]
fn composite_exposes_parent_delegating_disposable_baseline_commands() {
    let composite = vmx::CompositeVm::<Child>::new("composite");
    composite.add(child("leaf")).unwrap();
    let parent = vmx::CompositeVm::new("parent");
    parent.add(composite.clone()).unwrap();
    parent.construct().unwrap();
    let commands = [
        composite.select_command(),
        composite.deselect_command(),
        composite.select_next_command(),
        composite.select_previous_command(),
        composite.reconstruct_command(),
    ];

    commands[0].execute();
    assert!(parent.current() == Some(composite.clone()));
    commands[1].execute();
    assert!(parent.current().is_none());
    commands[4].execute();
    assert!(composite.is_constructed());

    composite.dispose().unwrap();
    assert!(commands.iter().all(|command| !command.can_execute()));
}

/// COMP-001 — Add emits CollectionChanged(action=Add)
#[test]
fn add_emits_collection_changed_add() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());

    composite.add(child("a")).unwrap();

    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add]
    );
}

/// COMP-002 — Remove emits CollectionChanged(action=Remove)
#[test]
fn remove_emits_collection_changed_remove() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());
    let item = child("a");
    composite.add(item.clone()).unwrap();
    let composite_id = composite.id();
    let before = recorder.messages().len();

    composite.remove(&item).unwrap();

    // Rust's CollectionChangedMessage carries no item payload; the removed
    // identity is observed through membership and the parent link.
    let changes = recorder.messages()[before..]
        .iter()
        .filter_map(|message| match message {
            Message::CollectionChanged(change) if change.sender_id == composite_id => {
                Some((change.action.clone(), change.old_index))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(changes, vec![(CollectionChangeAction::Remove, Some(0))]);
    assert!(composite.is_empty());
    assert_eq!(item.parent_id(), None);
}

/// COMP-003 — select_component sets Current
#[test]
fn select_component_sets_current_and_child_current_flag() {
    let hub = MessageHub::new();
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());
    let item = Child::with_model("a", "a", hub.clone(), NullDispatcher::new());
    composite.add(item.clone()).unwrap();
    item.construct().unwrap();
    assert_eq!(composite.current(), None);
    let recorder = hub.record(1024);

    composite.select_component(&item).unwrap();

    assert_eq!(composite.current(), Some(item.clone()));
    assert!(item.is_current());
    let changes = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::PropertyChanged(change) => Some((change.sender_id, change.property_name)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(changes.contains(&(composite.id(), "current".into())));
    assert!(changes.contains(&(item.id(), "is_current".into())));
}

/// COMP-004 — Construct waits until all children reach Constructed
#[test]
fn construct_constructs_all_children() {
    let composite = vmx::CompositeVm::new("root");
    let a = child("a");
    let b = child("b");
    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();

    composite.construct().unwrap();

    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Constructed);
    assert_eq!(composite.status(), ConstructionStatus::Constructed);
}

#[test]
fn parent_reaches_constructed_only_after_children() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());
    let item = Child::with_model("child", "child", hub.clone(), NullDispatcher::new());
    composite.add(item.clone()).unwrap();

    composite.construct().unwrap();

    let statuses = recorder
        .messages()
        .into_iter()
        .filter_map(|message| match message {
            Message::ConstructionStatusChanged(change) => Some((change.sender_id, change.status)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        statuses,
        vec![
            (composite.id(), ConstructionStatus::Constructing),
            (item.id(), ConstructionStatus::Constructing),
            (item.id(), ConstructionStatus::Constructed),
            (composite.id(), ConstructionStatus::Constructed),
        ]
    );
}

/// COMP-005 — Destruct waits until all children reach Destructed
#[test]
fn destruct_clears_current_and_destructs_children() {
    let composite = vmx::CompositeVm::new("root");
    let item = child("a");
    let sibling = child("b");
    composite.add(item.clone()).unwrap();
    composite.add(sibling.clone()).unwrap();
    composite.construct().unwrap();
    composite.select_component(&item).unwrap();
    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert_eq!(sibling.status(), ConstructionStatus::Constructed);

    composite.destruct().unwrap();

    assert_eq!(composite.current(), None);
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    assert_eq!(sibling.status(), ConstructionStatus::Destructed);
    assert!(!item.is_current());
    assert_eq!(composite.status(), ConstructionStatus::Destructed);
}

/// COMP-006 — IsCurrent change on the previously-Current child dispatches on foreground
#[test]
fn previous_current_change_can_be_observed_on_foreground_dispatcher() {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let composite = vmx::CompositeVm::<Child, ManualDispatcher>::with_services(
        "root",
        hub.clone(),
        dispatcher.clone(),
    );
    let a = Child::with_model("a", "a", hub.clone(), NullDispatcher::new());
    let b = Child::with_model("b", "b", hub.clone(), NullDispatcher::new());
    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();
    composite.construct().unwrap();
    composite.select_component(&a).unwrap();

    let observed = Arc::new(Mutex::new(0));
    let observed_inner = observed.clone();
    let observer_dispatcher = dispatcher.clone();
    let a_id = a.id();
    let _subscription = hub.subscribe(move |message| {
        if matches!(
            message,
            Message::PropertyChanged(change)
                if change.sender_id == a_id && change.property_name == "is_current"
        ) {
            let observed_inner = observed_inner.clone();
            observer_dispatcher.dispatch(Box::new(move || *observed_inner.lock().unwrap() += 1));
        }
    });

    composite.select_component(&b).unwrap();

    assert_eq!(*observed.lock().unwrap(), 0);
    dispatcher.drain();
    assert_eq!(*observed.lock().unwrap(), 1);
}

/// COMP-007 — Modeled composite maps model factory output to children
#[test]
fn modeled_composite_maps_model_factory_output_to_children() {
    let composite =
        vmx::ModeledCompositeVm::<i32, vmx::ComponentVm<i32>, NullDispatcher>::builder()
            .name("modeled")
            .services(MessageHub::new(), NullDispatcher::new())
            .children_models(|| vec![1, 2])
            .child_model_to_child_view_model(|model| {
                vmx::ComponentVm::with_model(
                    format!("child-{model}"),
                    model,
                    MessageHub::new(),
                    NullDispatcher::new(),
                )
            })
            .build()
            .unwrap();

    composite.construct().unwrap();

    assert_eq!(composite.len(), 2);
    assert_eq!(composite.get(0).unwrap().model(), 1);
    assert_eq!(composite.get(1).unwrap().model(), 2);
}

/// A modeled composite over the given model factory, mapping each model to a
/// child that holds it.
fn modeled_composite_over(
    children_models: impl Fn() -> Vec<i32> + Send + Sync + 'static,
) -> vmx::ModeledCompositeVm<i32, vmx::ComponentVm<i32>, NullDispatcher> {
    vmx::ModeledCompositeVm::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(children_models)
        .child_model_to_child_view_model(|model| {
            vmx::ComponentVm::with_model(
                format!("child-{model}"),
                model,
                MessageHub::new(),
                NullDispatcher::new(),
            )
        })
        .build()
        .unwrap()
}

/// COMP-071 — a composite calls its children factory once per committed population
#[test]
fn children_factory_runs_once_per_committed_population() {
    let calls = Arc::new(AtomicUsize::new(0));
    let model_calls = Arc::new(AtomicUsize::new(0));
    let composite = {
        let calls = Arc::clone(&calls);
        vmx::CompositeVm::<Child>::builder()
            .name("composite")
            .services(MessageHub::new(), NullDispatcher::new())
            .children(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                vec![child("a")]
            })
            .build()
            .unwrap()
    };
    let modeled = {
        let model_calls = Arc::clone(&model_calls);
        modeled_composite_over(move || {
            model_calls.fetch_add(1, Ordering::SeqCst);
            vec![1]
        })
    };
    composite.construct().unwrap();
    modeled.construct().unwrap();
    let first = composite.get(0).unwrap();
    let first_modeled = modeled.get(0).unwrap();

    composite.destruct().unwrap();
    composite.construct().unwrap();
    composite.reconstruct().unwrap();
    modeled.destruct().unwrap();
    modeled.construct().unwrap();
    modeled.reconstruct().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(model_calls.load(Ordering::SeqCst), 1);
    assert_eq!(composite.items(), vec![first]);
    assert_eq!(modeled.items(), vec![first_modeled]);
}

/// COMP-007 — The construct hook runs before the modeled children are projected
#[test]
fn modeled_composite_construct_hook_runs_before_projection() {
    let projections = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&projections);
    let composite = modeled_composite_over(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        vec![1, 2]
    });
    let hook_view = composite.clone();
    let seen_by_hook = Arc::new(Mutex::new(Vec::new()));
    {
        let seen = Arc::clone(&seen_by_hook);
        composite.on_construct(move || {
            seen.lock().unwrap().push(hook_view.len());
            Ok(())
        });
    }

    composite.construct().unwrap();

    assert_eq!(*seen_by_hook.lock().unwrap(), vec![0]);
    assert_eq!(projections.load(Ordering::SeqCst), 1);
    assert_eq!(composite.len(), 2);
}

/// LIFE-008 — Concurrent operation while transitioning raises
///
/// The first construct holds its projection open on another thread. A second
/// construct then fails from `Constructing`, and the population is attached
/// once.
#[test]
fn overlapping_first_constructs_project_and_attach_once() {
    const WAIT: Duration = Duration::from_secs(5);
    let projections = Arc::new(AtomicUsize::new(0));
    let (entered_tx, entered_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    let counted = Arc::clone(&projections);
    let composite = modeled_composite_over(move || {
        // Only the first projection holds its construct open.
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = release_rx.lock().unwrap().recv_timeout(WAIT);
        }
        vec![1, 2]
    });

    let first_vm = composite.clone();
    let first = std::thread::spawn(move || first_vm.construct());
    entered_rx
        .recv_timeout(WAIT)
        .expect("the first construct reached its projection");

    let (second_tx, second_rx) = mpsc::channel();
    let second_vm = composite.clone();
    let second_call = std::thread::spawn(move || {
        let _ = second_tx.send(second_vm.construct());
    });
    let second = second_rx.recv_timeout(WAIT);
    release_tx.send(()).unwrap();

    assert_eq!(first.join().unwrap(), Ok(()));
    second_call.join().unwrap();
    assert_eq!(projections.load(Ordering::SeqCst), 1, "one projection");
    assert_eq!(composite.len(), 2, "one population attached");
    let second = second.expect("the second construct returns while the first is constructing");
    assert!(
        matches!(
            second,
            Err(VmxError::InvalidLifecycleTransition {
                from: ConstructionStatus::Constructing,
                ..
            })
        ),
        "second construct: {second:?}"
    );
}

/// COMP-007 — A construct after dispose projects no children
#[test]
fn modeled_composite_construct_after_dispose_projects_nothing() {
    let projections = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&projections);
    let composite = modeled_composite_over(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        vec![1, 2]
    });
    composite.dispose().unwrap();

    let result = composite.construct();

    assert_eq!(projections.load(Ordering::SeqCst), 0, "no projection");
    assert!(composite.is_empty());
    assert!(
        matches!(
            result,
            Err(VmxError::InvalidLifecycleTransition {
                from: ConstructionStatus::Disposed,
                ..
            })
        ),
        "construct after dispose: {result:?}"
    );
}

/// COMP-008 — can_select_component returns false for non-children
#[test]
fn can_select_component_false_for_non_child() {
    let composite = vmx::CompositeVm::new("root");
    let item = child("outside");
    item.construct().unwrap();

    let member = child("inside");
    composite.add(member.clone()).unwrap();
    member.construct().unwrap();

    assert!(!composite.can_select_component(&item));
    assert_eq!(composite.select_component(&item), Err(VmxError::NonChild));
    assert_eq!(composite.current(), None);
    assert!(!item.is_current());
}

/// COMP-009 — Current setter raises when assigned a non-child
#[test]
fn set_current_rejects_non_child() {
    let composite = vmx::CompositeVm::new("root");
    let item = child("outside");

    let result = composite.set_current(Some(item));

    assert_eq!(result, Err(VmxError::NonChild));
    assert_eq!(composite.current(), None);
}

/// COMP-010 — AsyncSelection dispatches Current change via foreground scheduler
#[test]
fn async_selection_dispatches_current_change_via_foreground() {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let composite = vmx::CompositeVm::<Child, ManualDispatcher>::with_services(
        "root",
        hub.clone(),
        dispatcher.clone(),
    );
    composite.set_async_selection(true);
    let item = child("a");
    composite.add(item.clone()).unwrap();
    item.construct().unwrap();
    let observed = Arc::new(Mutex::new(0));
    let observed_inner = observed.clone();
    let composite_id = composite.id();
    let _subscription = hub.subscribe(move |message| {
        if matches!(
            message,
            Message::PropertyChanged(change)
                if change.sender_id == composite_id && change.property_name == "current"
        ) {
            *observed_inner.lock().unwrap() += 1;
        }
    });

    composite.select_component(&item).unwrap();

    assert_eq!(composite.current(), None);
    // The hub receives no current change before the foreground dispatch runs.
    assert_eq!(*observed.lock().unwrap(), 0);
    dispatcher.drain();
    assert_eq!(composite.current(), Some(item));
    // Exactly one current change is published after the dispatch.
    assert_eq!(*observed.lock().unwrap(), 1);
}

#[test]
fn async_selection_with_inline_dispatchers_completes_without_deadlock() {
    let null = vmx::CompositeVm::new("null");
    let null_child = child("null-child");
    null.add(null_child.clone()).unwrap();
    null_child.construct().unwrap();
    null.set_async_selection(true);
    null.select_component(&null_child).unwrap();
    assert_eq!(null.current(), Some(null_child));

    let immediate = vmx::CompositeVm::<Child, ImmediateDispatcher>::with_services(
        "immediate",
        MessageHub::new(),
        ImmediateDispatcher::new(),
    );
    let immediate_child = child("immediate-child");
    immediate.add(immediate_child.clone()).unwrap();
    immediate_child.construct().unwrap();
    immediate.set_async_selection(true);
    immediate.select_component(&immediate_child).unwrap();
    assert_eq!(immediate.current(), Some(immediate_child));
}

#[test]
fn queued_async_selection_revalidates_membership_before_assignment() {
    let dispatcher = ManualDispatcher::new();
    let composite = vmx::CompositeVm::<Child, ManualDispatcher>::with_services(
        "async-membership",
        MessageHub::new(),
        dispatcher.clone(),
    );
    let item = child("queued-child");
    composite.add(item.clone()).unwrap();
    item.construct().unwrap();
    composite.set_async_selection(true);

    composite.select_component(&item).unwrap();
    composite.remove(&item).unwrap();
    dispatcher.drain();

    assert_eq!(composite.current(), None);
    assert!(!item.is_current());
}

/// COMP-011 — deselect_component raises when vm is not Current
#[test]
fn deselect_component_rejects_non_current_child() {
    let composite = vmx::CompositeVm::new("root");
    let a = child("a");
    let b = child("b");
    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();
    a.construct().unwrap();
    b.construct().unwrap();
    composite.select_component(&a).unwrap();

    let result = composite.deselect_component(&b);

    assert_eq!(result, Err(VmxError::NotCurrent));
    assert_eq!(composite.current(), Some(a));
}

/// COMP-012 — AutoConstructOnAdd(true) auto-constructs late children
#[test]
fn auto_construct_on_add_constructs_late_child_before_event() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());
    composite.set_auto_construct_on_add(true);
    composite.construct().unwrap();
    let item = child("late");
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    let observed = Arc::new(Mutex::new(Vec::new()));
    let observed_in_handler = Arc::clone(&observed);
    let observed_item = item.clone();
    let composite_id = composite.id();
    let _subscription = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.sender_id == composite_id && change.action == CollectionChangeAction::Add {
                observed_in_handler
                    .lock()
                    .unwrap()
                    .push(observed_item.status());
            }
        }
    });

    composite.add(item.clone()).unwrap();

    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert_eq!(
        collection_actions(&recorder).last(),
        Some(&CollectionChangeAction::Add)
    );
    assert_eq!(
        *observed.lock().unwrap(),
        vec![ConstructionStatus::Constructed]
    );
}

#[derive(Clone)]
enum OwnershipNode {
    Composite(vmx::CompositeVm<OwnershipNode>),
}

impl PartialEq for OwnershipNode {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl VmNode for OwnershipNode {
    fn id(&self) -> usize {
        match self {
            Self::Composite(vm) => vm.id(),
        }
    }

    fn construct(&self) -> vmx::VmxResult<()> {
        match self {
            Self::Composite(vm) => vm.construct(),
        }
    }

    fn destruct(&self) -> vmx::VmxResult<()> {
        match self {
            Self::Composite(vm) => vm.destruct(),
        }
    }

    fn dispose(&self) -> vmx::VmxResult<()> {
        match self {
            Self::Composite(vm) => vm.dispose(),
        }
    }

    fn status(&self) -> ConstructionStatus {
        match self {
            Self::Composite(vm) => vm.status(),
        }
    }

    fn set_parent_id(&self, parent_id: Option<usize>) {
        match self {
            Self::Composite(vm) => vm.set_parent_id(parent_id),
        }
    }

    fn parent_id(&self) -> Option<usize> {
        match self {
            Self::Composite(vm) => vm.parent_id(),
        }
    }

    fn set_parent_handle(&self, parent: Option<vmx::ParentHandle>) {
        match self {
            Self::Composite(vm) => vm.set_parent_handle(parent),
        }
    }

    fn parent_handle(&self) -> Option<vmx::ParentHandle> {
        match self {
            Self::Composite(vm) => vm.parent_handle(),
        }
    }
}

#[derive(Clone)]
struct ValueEqualNode {
    inner: Child,
}

impl ValueEqualNode {
    fn new(name: &'static str) -> Self {
        Self { inner: child(name) }
    }
}

impl PartialEq for ValueEqualNode {
    fn eq(&self, other: &Self) -> bool {
        self.inner.model() == other.inner.model()
    }
}

impl VmNode for ValueEqualNode {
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
        VmNode::set_parent_id(&self.inner, parent_id);
    }

    fn parent_id(&self) -> Option<usize> {
        VmNode::parent_id(&self.inner)
    }

    fn set_parent_handle(&self, parent: Option<vmx::ParentHandle>) {
        VmNode::set_parent_handle(&self.inner, parent);
    }

    fn parent_handle(&self) -> Option<vmx::ParentHandle> {
        VmNode::parent_handle(&self.inner)
    }

    fn set_current_flag(&self, is_current: bool) {
        VmNode::set_current_flag(&self.inner, is_current);
    }

    fn is_current(&self) -> bool {
        VmNode::is_current(&self.inner)
    }
}

/// COMP-039 — VM membership uses `VmNode::id`, not arbitrary `PartialEq` value equality.
#[test]
fn membership_uses_node_identity_when_partial_eq_is_value_based() {
    let child = ValueEqualNode::new("same");
    let foreign = ValueEqualNode::new("same");
    let composite = vmx::CompositeVm::new("composite");
    composite.add(child.clone()).unwrap();
    child.construct().unwrap();
    composite.select_component(&child).unwrap();

    assert!(!composite.can_select_component(&foreign));
    assert_eq!(
        composite.set_current(Some(foreign.clone())),
        Err(VmxError::NonChild)
    );
    assert_eq!(composite.remove(&foreign), Ok(()));
    assert_eq!(composite.items()[0].id(), child.id());
    assert_eq!(composite.current().map(|item| item.id()), Some(child.id()));
    assert!(child.is_current());

    let filtered = vmx::FilteredCompositeVm::new(composite.clone(), |_| true);
    assert_eq!(filtered.set_current(Some(foreign)), Err(VmxError::NonChild));

    let group_child = ValueEqualNode::new("group-same");
    let group_foreign = ValueEqualNode::new("group-same");
    let group = vmx::GroupVm::new("group");
    group.add(group_child.clone()).unwrap();

    assert_eq!(group.remove(&group_foreign), Ok(()));
    assert_eq!(group.items()[0].id(), group_child.id());
}

/// COMP-038 — Adding an owned child transfers it between composite/group parents.
#[test]
fn adding_owned_child_transfers_membership() {
    // Composite -> group: a constructed, selected child moves exclusively.
    let item = child("owned");
    let old_parent = vmx::CompositeVm::new("old");
    let destination = vmx::GroupVm::new("destination");
    old_parent.add(item.clone()).unwrap();
    item.construct().unwrap();
    assert!(item.can_select());
    old_parent.select_component(&item).unwrap();

    destination.add(item.clone()).unwrap();

    assert!(old_parent.is_empty());
    assert_eq!(destination.items(), vec![item.clone()]);
    assert_eq!(item.parent_id(), Some(destination.id()));
    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert_eq!(old_parent.current(), None);
    assert!(!item.is_current());
    // Parent-derived selection now follows the (non-selecting) group parent.
    assert!(!item.can_select());
    item.select();
    assert_eq!(old_parent.current(), None);
    assert!(!item.is_current());
    // A stale removal against the old parent cannot clear the new parent link.
    assert_eq!(old_parent.remove(&item), Ok(()));
    assert_eq!(item.parent_id(), Some(destination.id()));
    assert_eq!(destination.items(), vec![item.clone()]);

    // Group -> composite: selection now routes through the new composite.
    let composite = vmx::CompositeVm::new("composite");
    composite.add(item.clone()).unwrap();

    assert!(destination.is_empty());
    assert_eq!(composite.items(), vec![item.clone()]);
    assert_eq!(item.parent_id(), Some(composite.id()));
    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert!(item.can_select());
    item.select();
    assert_eq!(composite.current(), Some(item.clone()));
    assert!(item.is_current());
    assert_eq!(destination.remove(&item), Ok(()));
    assert_eq!(item.parent_id(), Some(composite.id()));
    assert_eq!(composite.current(), Some(item.clone()));
}

/// COMP-039 — Duplicate ownership and ancestor cycles are rejected.
#[test]
fn duplicate_and_cycle_are_rejected() {
    let hub = MessageHub::new();
    let item = Child::with_model("duplicate", "duplicate", hub.clone(), NullDispatcher::new());
    let parent = vmx::CompositeVm::with_services("parent", hub.clone(), NullDispatcher::new());
    parent.add(item.clone()).unwrap();
    item.construct().unwrap();
    parent.select_component(&item).unwrap();
    let recorder = hub.record(1024);
    assert_eq!(parent.add(item.clone()), Err(VmxError::DuplicateChild));
    assert_eq!(parent.items(), vec![item.clone()]);
    assert_eq!(item.parent_id(), Some(parent.id()));
    assert_eq!(parent.current(), Some(item.clone()));
    assert!(item.is_current());
    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert!(collection_actions(&recorder).is_empty());

    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let group_item = child("group-duplicate");
    group.add(group_item.clone()).unwrap();
    let before = recorder.messages().len();
    assert_eq!(group.add(group_item.clone()), Err(VmxError::DuplicateChild));
    assert_eq!(group.items(), vec![group_item.clone()]);
    assert_eq!(group_item.parent_id(), Some(group.id()));
    assert_eq!(recorder.messages().len(), before);

    let lone = vmx::CompositeVm::<OwnershipNode>::new("self");
    assert_eq!(
        lone.add(OwnershipNode::Composite(lone.clone())),
        Err(VmxError::OwnershipCycle)
    );
    assert!(lone.is_empty());
    assert_eq!(lone.parent_id(), None);

    let ancestor = vmx::CompositeVm::<OwnershipNode>::new("ancestor");
    let descendant = vmx::CompositeVm::<OwnershipNode>::new("descendant");
    ancestor
        .add(OwnershipNode::Composite(descendant.clone()))
        .unwrap();

    assert_eq!(
        descendant.add(OwnershipNode::Composite(ancestor.clone())),
        Err(VmxError::OwnershipCycle)
    );
    assert_eq!(ancestor.len(), 1);
    assert!(descendant.is_empty());
    assert_eq!(descendant.parent_id(), Some(ancestor.id()));
    assert_eq!(ancestor.parent_id(), None);
}

#[test]
fn builder_population_rejects_duplicate_identity_in_composite_and_group() {
    // The factory runs on the first construct, so a duplicate fails that
    // construct, not `build()` (spec/06 §1, spec/07 §3, ADR-0204).
    let item = child("duplicate-factory");
    let composite = vmx::CompositeVm::<Child>::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children({
            let item = item.clone();
            move || vec![item.clone(), item.clone()]
        })
        .build()
        .unwrap();
    assert_eq!(composite.construct(), Err(VmxError::DuplicateChild));
    assert_eq!(composite.len(), 0);
    assert_eq!(composite.status(), ConstructionStatus::Destructed);

    let group = vmx::GroupVm::<Child>::builder()
        .name("group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children({
            let item = item.clone();
            move || vec![item.clone(), item.clone()]
        })
        .build()
        .unwrap();
    assert_eq!(group.construct(), Err(VmxError::DuplicateChild));
    assert_eq!(group.len(), 0);
    assert_eq!(group.status(), ConstructionStatus::Destructed);
    assert_eq!(item.parent_id(), None);
}

#[test]
fn auto_construct_hook_cannot_reparent_before_admission_commits() {
    let source = vmx::CompositeVm::new("source");
    let destination = vmx::GroupVm::new("destination");
    source.set_auto_construct_on_add(true);
    source.construct().unwrap();
    let item = child("reentrant");
    let nested_item = item.clone();
    let nested_destination = destination.clone();
    item.on_construct(move || nested_destination.add(nested_item.clone()));

    assert_eq!(
        source.add(item.clone()),
        Err(VmxError::OwnershipTransactionInProgress)
    );
    assert!(source.is_empty());
    assert!(destination.is_empty());
    assert_eq!(item.parent_id(), None);
}

#[test]
fn auto_construct_hook_cannot_mutate_destination_membership() {
    let destination = vmx::GroupVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let candidate = child("candidate");
    let nested = child("nested");
    let destination_from_hook = destination.clone();
    let nested_from_hook = nested.clone();
    candidate.on_construct(move || destination_from_hook.add(nested_from_hook.clone()));

    assert_eq!(
        destination.add(candidate.clone()),
        Err(VmxError::OwnershipTransactionInProgress)
    );
    assert!(destination.is_empty());
    assert_eq!(candidate.parent_id(), None);
    assert_eq!(nested.parent_id(), None);
}

#[test]
fn auto_construct_hook_disposal_aborts_destination_admission() {
    let composite = vmx::CompositeVm::new("composite");
    composite.set_auto_construct_on_add(true);
    composite.construct().unwrap();
    let composite_child = child("composite-child");
    let composite_from_hook = composite.clone();
    let composite_hook_called = Arc::new(AtomicBool::new(false));
    let composite_hook_flag = Arc::clone(&composite_hook_called);
    composite_child.on_construct(move || {
        composite_hook_flag.store(true, Ordering::SeqCst);
        composite_from_hook.dispose()
    });

    let group = vmx::GroupVm::new("group");
    group.set_auto_construct_on_add(true);
    group.construct().unwrap();
    let group_child = child("group-child");
    let group_from_hook = group.clone();
    group_child.on_construct(move || group_from_hook.dispose());

    let composite_result = composite.add(composite_child.clone());
    assert!(composite_hook_called.load(Ordering::SeqCst));
    assert_eq!(composite.status(), ConstructionStatus::Disposed);
    assert_eq!(composite_result, Err(VmxError::Disposed));
    assert_eq!(group.add(group_child.clone()), Err(VmxError::Disposed));
    assert!(composite.is_empty());
    assert!(group.is_empty());
    assert_eq!(composite_child.parent_id(), None);
    assert_eq!(group_child.parent_id(), None);
}

#[test]
fn replacement_hook_cannot_remove_candidate_during_rollback() {
    let destination = vmx::CompositeVm::new("destination");
    let old = child("old");
    destination.add(old.clone()).unwrap();
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();

    let candidate = child("candidate");
    let destination_from_hook = destination.clone();
    let candidate_from_hook = candidate.clone();
    candidate.on_construct(move || destination_from_hook.remove(&candidate_from_hook));

    assert_eq!(
        destination.replace(0, candidate.clone()),
        Err(VmxError::OwnershipTransactionInProgress)
    );
    assert_eq!(destination.items(), vec![old.clone()]);
    assert_eq!(old.parent_id(), Some(destination.id()));
    assert_eq!(candidate.parent_id(), None);
}

#[test]
fn transfer_hook_cannot_mutate_old_parent_before_rollback() {
    let old_parent = vmx::CompositeVm::new("old-parent");
    let before = child("before");
    let candidate = child("candidate");
    let after = child("after");
    old_parent.add(before.clone()).unwrap();
    old_parent.add(candidate.clone()).unwrap();
    old_parent.add(after.clone()).unwrap();
    old_parent.set_current(Some(candidate.clone())).unwrap();

    let destination = vmx::GroupVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let nested = child("nested");
    let old_parent_from_hook = old_parent.clone();
    let nested_from_hook = nested.clone();
    candidate.on_construct(move || old_parent_from_hook.add(nested_from_hook.clone()));

    assert_eq!(
        destination.add(candidate.clone()),
        Err(VmxError::OwnershipTransactionInProgress)
    );
    assert_eq!(old_parent.items(), vec![before, candidate.clone(), after]);
    assert_eq!(old_parent.current(), Some(candidate));
    assert_eq!(nested.parent_id(), None);
    assert!(destination.is_empty());
}

/// COMP-040 — A failed destination attach restores exact old membership/current state.
#[test]
fn failed_attach_rolls_back_old_parent_state() {
    let item = child("rollback");
    item.on_construct(|| Err(VmxError::Other("boom".to_string())));
    let before = child("before");
    let after = child("after");
    let old_parent = vmx::CompositeVm::new("old");
    old_parent.add(before.clone()).unwrap();
    old_parent.add(item.clone()).unwrap();
    old_parent.add(after.clone()).unwrap();
    old_parent.set_current(Some(item.clone())).unwrap();
    let destination = vmx::CompositeVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let existing = child("existing");
    destination.add(existing.clone()).unwrap();
    destination.set_current(Some(existing.clone())).unwrap();
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    let original_parent = item.parent_id();
    assert_eq!(original_parent, Some(old_parent.id()));

    assert_eq!(
        destination.add(item.clone()),
        Err(VmxError::Other("boom".to_string()))
    );

    assert_eq!(
        old_parent.items(),
        vec![before.clone(), item.clone(), after.clone()],
        "restored at its original index"
    );
    assert_eq!(item.parent_id(), original_parent);
    assert_eq!(old_parent.current(), Some(item.clone()));
    assert!(item.is_current());
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    assert_eq!(destination.items(), vec![existing.clone()]);
    assert_eq!(destination.current(), Some(existing.clone()));
    assert!(existing.is_current());
}

/// COMP-040 — old-parent disposal waits until successful transfer commit.
#[test]
fn old_composite_disposal_is_deferred_until_transfer_commit() {
    let item = child("deferred-success");
    let old_parent = vmx::CompositeVm::new("old");
    old_parent.add(item.clone()).unwrap();
    let destination = vmx::GroupVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let old_from_hook = old_parent.clone();
    item.on_construct(move || old_from_hook.dispose());

    destination.add(item.clone()).unwrap();

    assert_eq!(old_parent.status(), ConstructionStatus::Disposed);
    assert!(old_parent.is_empty());
    assert_eq!(destination.items(), vec![item.clone()]);
    assert_eq!(item.status(), ConstructionStatus::Constructed);
    assert_eq!(item.parent_id(), Some(destination.id()));
}

/// COMP-040 — rollback restores membership before deferred old-parent disposal.
#[test]
fn failed_transfer_rolls_back_before_deferred_old_group_disposal() {
    let item = child("deferred-failure");
    let old_parent = vmx::GroupVm::new("old");
    old_parent.add(item.clone()).unwrap();
    let destination = vmx::CompositeVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let old_from_hook = old_parent.clone();
    item.on_construct(move || {
        old_from_hook.dispose()?;
        Err(VmxError::Other("boom".to_string()))
    });

    assert_eq!(
        destination.add(item.clone()),
        Err(VmxError::Other("boom".to_string()))
    );

    assert_eq!(old_parent.status(), ConstructionStatus::Disposed);
    assert_eq!(old_parent.items(), vec![item.clone()]);
    assert!(destination.is_empty());
    assert_eq!(item.status(), ConstructionStatus::Disposed);
    assert_eq!(item.parent_id(), Some(old_parent.id()));
}

/// Regression — destination disposal after successful auto-construction rolls lifecycle back.
#[test]
fn destination_disposal_after_auto_construct_destructs_detached_children() {
    let composite_child = child("composite-child");
    let composite = vmx::CompositeVm::new("composite");
    composite.set_auto_construct_on_add(true);
    composite.construct().unwrap();
    let composite_from_hook = composite.clone();
    composite_child.on_construct(move || composite_from_hook.dispose());

    assert_eq!(
        composite.add(composite_child.clone()),
        Err(VmxError::Disposed)
    );
    assert!(composite.is_empty());
    assert_eq!(composite_child.status(), ConstructionStatus::Destructed);
    assert_eq!(composite.status(), ConstructionStatus::Disposed);

    let group_child = child("group-child");
    let group = vmx::GroupVm::new("group");
    group.set_auto_construct_on_add(true);
    group.construct().unwrap();
    let group_from_hook = group.clone();
    group_child.on_construct(move || group_from_hook.dispose());

    assert_eq!(group.add(group_child.clone()), Err(VmxError::Disposed));
    assert!(group.is_empty());
    assert_eq!(group_child.status(), ConstructionStatus::Destructed);
    assert_eq!(group.status(), ConstructionStatus::Disposed);
}

/// COMP-040 — factory population rolls back if a successful construct disposes its destination.
#[test]
fn population_disposal_rolls_back_constructed_child() {
    let item = child("population-child");
    let mapped_item = item.clone();
    let destination = vmx::ModeledCompositeVm::new(
        "destination",
        MessageHub::new(),
        NullDispatcher::new(),
        || vec![1],
        move |_| mapped_item.clone(),
    );
    let destination_from_hook = destination.clone();
    item.on_construct(move || destination_from_hook.dispose());

    assert_eq!(destination.construct(), Err(VmxError::Disposed));
    assert!(
        destination.items().is_empty(),
        "len={}, child={:?}, destination={:?}, parent={:?}",
        destination.items().len(),
        item.status(),
        destination.status(),
        item.parent_id()
    );
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    assert_eq!(destination.status(), ConstructionStatus::Disposed);
}

/// COMP-040 — replacement rollback precedes deferred composite/group disposal.
#[test]
fn replacement_disposal_restores_old_child_before_terminal_cascade() {
    let old = child("old");
    let candidate = child("candidate");
    let composite = vmx::CompositeVm::new("composite");
    composite.add(old.clone()).unwrap();
    composite.set_auto_construct_on_add(true);
    composite.construct().unwrap();
    let composite_from_hook = composite.clone();
    candidate.on_construct(move || composite_from_hook.dispose());

    assert_eq!(
        composite.replace(0, candidate.clone()),
        Err(VmxError::Disposed)
    );
    assert!(composite.items() == vec![old.clone()]);
    assert_eq!(old.status(), ConstructionStatus::Disposed);
    assert_eq!(candidate.status(), ConstructionStatus::Destructed);
    assert_eq!(candidate.parent_id(), None);

    let group_old = child("group-old");
    let group_candidate = child("group-candidate");
    let group = vmx::GroupVm::new("group");
    group.add(group_old.clone()).unwrap();
    group.set_auto_construct_on_add(true);
    group.construct().unwrap();
    let group_from_hook = group.clone();
    group_candidate.on_construct(move || group_from_hook.dispose());

    assert_eq!(
        group.replace(0, group_candidate.clone()),
        Err(VmxError::Disposed)
    );
    assert!(group.items() == vec![group_old.clone()]);
    assert_eq!(group_old.status(), ConstructionStatus::Disposed);
    assert_eq!(group_candidate.status(), ConstructionStatus::Destructed);
    assert_eq!(group_candidate.parent_id(), None);
}

/// COMP-040 — deferred disposal failure follows committed transfer events.
///
/// The old parent's local `Remove` still publishes, but its hub sends no
/// message once its disposal is requested (COMP-049, ADR-0190).
#[test]
fn deferred_disposal_failure_follows_committed_transfer_events() {
    let item = child("moving");
    let failing_sibling = child("failing-sibling");
    failing_sibling.on_dispose(|| Err(VmxError::Other("dispose failure".to_string())));
    let old_hub = MessageHub::new();
    let old_recorder = old_hub.record(1024);
    let old_parent = vmx::GroupVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    old_parent.add(item.clone()).unwrap();
    old_parent.add(failing_sibling.clone()).unwrap();
    let destination_hub = MessageHub::new();
    let destination_recorder = destination_hub.record(1024);
    let destination = vmx::CompositeVm::with_services(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
    );
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let old_from_hook = old_parent.clone();
    item.on_construct(move || old_from_hook.dispose());
    let old_local_events = Arc::new(AtomicUsize::new(0));
    let old_local_sink = Arc::clone(&old_local_events);
    let _old_local = old_parent.subscribe_membership(move || {
        old_local_sink.fetch_add(1, Ordering::SeqCst);
    });

    assert_eq!(
        destination.add(item.clone()),
        Err(VmxError::Other("dispose failure".to_string()))
    );

    assert_eq!(
        old_local_events.load(Ordering::SeqCst),
        1,
        "old local Remove"
    );
    assert_eq!(
        collection_actions(&old_recorder),
        vec![CollectionChangeAction::Add, CollectionChangeAction::Add]
    );
    assert_eq!(
        collection_actions(&destination_recorder),
        vec![CollectionChangeAction::Add]
    );
    assert_eq!(old_parent.status(), ConstructionStatus::Disposed);
    assert_eq!(failing_sibling.status(), ConstructionStatus::Disposed);
    assert_eq!(destination.items(), vec![item.clone()]);
    assert_eq!(item.parent_id(), Some(destination.id()));
}

/// COMP-040 — attachment failure precedes deferred disposal failure.
#[test]
fn attachment_failure_precedes_deferred_disposal_failure() {
    let item = child("moving");
    item.on_dispose(|| Err(VmxError::Other("dispose failure".to_string())));
    let old_parent = vmx::GroupVm::new("old");
    old_parent.add(item.clone()).unwrap();
    let destination = vmx::CompositeVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let old_from_hook = old_parent.clone();
    item.on_construct(move || {
        old_from_hook.dispose()?;
        Err(VmxError::Other("attachment failure".to_string()))
    });

    assert_eq!(
        destination.add(item.clone()),
        Err(VmxError::Other("attachment failure".to_string()))
    );

    assert_eq!(old_parent.status(), ConstructionStatus::Disposed);
    assert_eq!(item.status(), ConstructionStatus::Disposed);
    assert_eq!(old_parent.items(), vec![item.clone()]);
    assert!(destination.is_empty());
}

/// COMP-040 — late disposal failure cannot make committed population retry.
#[test]
fn late_disposal_failure_does_not_retry_committed_population() {
    let item = child("moving");
    let failing_sibling = child("failing-sibling");
    failing_sibling.on_dispose(|| Err(VmxError::Other("dispose failure".to_string())));
    let old_hub = MessageHub::new();
    let old_recorder = old_hub.record(1024);
    let old_parent = vmx::GroupVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    old_parent.add(item.clone()).unwrap();
    old_parent.add(failing_sibling).unwrap();
    let old_from_hook = old_parent.clone();
    item.on_construct(move || old_from_hook.dispose());
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_from_factory = Arc::clone(&calls);
    let mapped_item = item.clone();
    let destination_hub = MessageHub::new();
    let destination_recorder = destination_hub.record(1024);
    let destination = vmx::ModeledCompositeVm::<i32, Child, NullDispatcher>::new(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
        move || {
            calls_from_factory.fetch_add(1, Ordering::SeqCst);
            vec![1]
        },
        move |_| mapped_item.clone(),
    );

    assert_eq!(
        destination.construct(),
        Err(VmxError::Other("dispose failure".to_string()))
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(destination.items(), vec![item.clone()]);
    // The old parent's disposal is requested, so its hub gets no `Remove`
    // (COMP-049, ADR-0190).
    assert!(!collection_actions(&old_recorder).contains(&CollectionChangeAction::Remove));
    assert!(collection_actions(&destination_recorder).contains(&CollectionChangeAction::Add));

    destination.construct().unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(destination.status(), ConstructionStatus::Constructed);
}

/// COMP-040 — foreign-thread disposal waits for transfer commit.
#[test]
fn concurrent_old_parent_disposal_waits_for_transfer_commit() {
    let item = child("concurrent-disposal");
    let old_parent = vmx::GroupVm::new("old");
    old_parent.add(item.clone()).unwrap();
    let destination = vmx::CompositeVm::new("destination");
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let (hook_entered_tx, hook_entered_rx) = mpsc::channel();
    let (release_hook_tx, release_hook_rx) = mpsc::channel();
    let release_hook_rx = Arc::new(Mutex::new(release_hook_rx));
    item.on_construct(move || {
        hook_entered_tx.send(()).unwrap();
        release_hook_rx
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        Ok(())
    });

    let transfer_destination = destination.clone();
    let transfer_item = item.clone();
    let transfer = std::thread::spawn(move || transfer_destination.add(transfer_item));
    hook_entered_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    let (dispose_started_tx, dispose_started_rx) = mpsc::channel();
    let (dispose_done_tx, dispose_done_rx) = mpsc::channel();
    let dispose_parent = old_parent.clone();
    let disposal = std::thread::spawn(move || {
        dispose_started_tx.send(()).unwrap();
        let result = dispose_parent.dispose();
        dispose_done_tx.send(result).unwrap();
    });
    dispose_started_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(dispose_done_rx
        .recv_timeout(Duration::from_millis(50))
        .is_err());

    release_hook_tx.send(()).unwrap();
    transfer.join().unwrap().unwrap();
    dispose_done_rx
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
    disposal.join().unwrap();
    assert_eq!(old_parent.status(), ConstructionStatus::Disposed);
    assert!(old_parent.is_empty());
    assert_eq!(destination.items(), vec![item.clone()]);
    assert_eq!(item.status(), ConstructionStatus::Constructed);
}

/// COMP-040 — Lazy population rolls back earlier transfers and remains retryable.
#[test]
fn failed_population_rolls_back_as_one_transaction() {
    let old_hub = MessageHub::new();
    let old_recorder = old_hub.record(1024);
    let destination_hub = MessageHub::new();
    let destination_recorder = destination_hub.record(1024);
    let first = Child::with_model("first", "first", MessageHub::new(), NullDispatcher::new());
    let failing = Child::with_model(
        "failing",
        "failing",
        MessageHub::new(),
        NullDispatcher::new(),
    );
    let fail = Arc::new(AtomicBool::new(true));
    let fail_hook = Arc::clone(&fail);
    failing.on_construct(move || {
        if fail_hook.load(Ordering::SeqCst) {
            Err(VmxError::Other("boom".to_string()))
        } else {
            Ok(())
        }
    });
    let old_parent =
        vmx::CompositeVm::with_services("bulk-old", old_hub.clone(), NullDispatcher::new());
    old_parent.add(first.clone()).unwrap();
    let first_for_mapper = first.clone();
    let failing_for_mapper = failing.clone();
    let destination = vmx::ModeledCompositeVm::<i32, Child, NullDispatcher>::new(
        "bulk-destination",
        destination_hub.clone(),
        NullDispatcher::new(),
        || vec![1, 2],
        move |model| {
            if model == 1 {
                first_for_mapper.clone()
            } else {
                failing_for_mapper.clone()
            }
        },
    );

    assert_eq!(
        destination.construct(),
        Err(VmxError::Other("boom".to_string()))
    );

    assert_eq!(old_parent.items(), vec![first.clone()]);
    assert_eq!(first.status(), ConstructionStatus::Destructed);
    assert!(destination.is_empty());
    assert!(!collection_actions(&old_recorder).contains(&CollectionChangeAction::Remove));
    assert!(!collection_actions(&destination_recorder).contains(&CollectionChangeAction::Add));

    fail.store(false, Ordering::SeqCst);
    destination.construct().unwrap();
    assert!(old_parent.is_empty());
    assert_eq!(destination.len(), 2);
}

/// COMP-040 — a failed population whose compensation also fails reports
/// the original failure and the first compensation failure (ADR-0218).
#[test]
fn failed_population_surfaces_lifecycle_compensation_failure() {
    let first = child("first");
    first.on_destruct(|| Err(VmxError::Other("compensation failed".to_string())));
    let failing = child("failing");
    failing.on_construct(|| Err(VmxError::Other("construction failed".to_string())));
    let first_for_mapper = first.clone();
    let failing_for_mapper = failing.clone();
    let destination = vmx::ModeledCompositeVm::<i32, Child, NullDispatcher>::new(
        "destination",
        MessageHub::new(),
        NullDispatcher::new(),
        || vec![1, 2],
        move |model| {
            if model == 1 {
                first_for_mapper.clone()
            } else {
                failing_for_mapper.clone()
            }
        },
    );

    assert_eq!(
        destination.construct(),
        Err(VmxError::ContainerRollback {
            original: Box::new(VmxError::Other("construction failed".to_string())),
            compensation: Box::new(VmxError::Other("compensation failed".to_string())),
        })
    );
    assert_eq!(first.status(), ConstructionStatus::Constructed);
    assert!(destination.is_empty());
}

/// COMP-041 — Successful transfer publishes old remove before destination add.
#[test]
fn transfer_publishes_remove_before_add() {
    let old_hub = MessageHub::new();
    let destination_hub = MessageHub::new();
    let old_parent = vmx::GroupVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    let destination = vmx::CompositeVm::with_services(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
    );
    let item = child("ordered");
    old_parent.add(item.clone()).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    // Each callback records (event, old len, destination len, parent id).
    let snapshots = Arc::new(Mutex::new(Vec::new()));
    let old_order = Arc::clone(&order);
    let old_snapshots = Arc::clone(&snapshots);
    let (old_view, destination_view, item_view) =
        (old_parent.clone(), destination.clone(), item.clone());
    let _old_subscription = old_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Remove)
        {
            old_order.lock().unwrap().push("remove");
            old_snapshots.lock().unwrap().push((
                "remove",
                old_view.len(),
                destination_view.len(),
                item_view.parent_id(),
            ));
        }
    });
    let destination_order = Arc::clone(&order);
    let destination_snapshots = Arc::clone(&snapshots);
    let (old_view, destination_view, item_view) =
        (old_parent.clone(), destination.clone(), item.clone());
    let _destination_subscription = destination_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Add)
        {
            destination_order.lock().unwrap().push("add");
            destination_snapshots.lock().unwrap().push((
                "add",
                old_view.len(),
                destination_view.len(),
                item_view.parent_id(),
            ));
        }
    });

    destination.add(item).unwrap();

    assert_eq!(*order.lock().unwrap(), vec!["remove", "add"]);
    let destination_id = Some(destination.id());
    assert_eq!(
        *snapshots.lock().unwrap(),
        vec![
            ("remove", 0, 1, destination_id),
            ("add", 0, 1, destination_id)
        ]
    );
}

/// COMP-041 — A failed destination construction publishes no membership event.
#[test]
fn failed_transfer_publishes_no_membership_event() {
    let old_hub = MessageHub::new();
    let destination_hub = MessageHub::new();
    let old_recorder = old_hub.record(1024);
    let destination_recorder = destination_hub.record(1024);
    let old_parent = vmx::GroupVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    let destination = vmx::CompositeVm::with_services(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
    );
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let item = child("failing");
    old_parent.add(item.clone()).unwrap();
    item.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    let old_before = collection_actions(&old_recorder).len();
    let destination_before = collection_actions(&destination_recorder).len();

    assert!(destination.add(item.clone()).is_err());

    assert_eq!(collection_actions(&old_recorder).len(), old_before);
    assert_eq!(
        collection_actions(&destination_recorder).len(),
        destination_before
    );
    assert_eq!(old_parent.items(), vec![item.clone()]);
    assert!(destination.is_empty());
    assert_eq!(item.parent_id(), Some(old_parent.id()));
}

/// COMP-041 — the local streams of both parents order a transfer and skip a failed one
#[test]
fn comp_041_local_streams_order_a_transfer_and_skip_a_failed_one() {
    let old_parent = vmx::GroupVm::with_services("old", MessageHub::new(), NullDispatcher::new());
    let destination =
        vmx::CompositeVm::with_services("destination", MessageHub::new(), NullDispatcher::new());
    let order = Arc::new(Mutex::new(Vec::new()));
    let record = |stream: vmx::MessageStream, parent: &'static str| {
        let order = Arc::clone(&order);
        stream.subscribe(move |message| {
            if let Message::CollectionChanged(change) = message {
                order.lock().unwrap().push((parent, change.action.clone()));
            }
        })
    };
    let _old = record(old_parent.collection_changed(), "old");
    let _destination = record(destination.collection_changed(), "destination");
    let moved = child("moved");
    old_parent.add(moved.clone()).unwrap();
    order.lock().unwrap().clear();

    destination.add(moved.clone()).unwrap();
    assert_eq!(
        *order.lock().unwrap(),
        vec![
            ("old", CollectionChangeAction::Remove),
            ("destination", CollectionChangeAction::Add),
        ]
    );

    // A failed destination construction rolls the transfer back with no
    // local event on either parent.
    order.lock().unwrap().clear();
    destination.set_auto_construct_on_add(true);
    destination.construct().unwrap();
    let failing = child("failing");
    old_parent.add(failing.clone()).unwrap();
    failing.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    order.lock().unwrap().clear();

    assert!(destination.add(failing.clone()).is_err());
    assert!(order.lock().unwrap().is_empty());
    assert_eq!(old_parent.items(), vec![failing.clone()]);
    assert_eq!(destination.items(), vec![moved]);
}

/// COMP-041 — A throwing old-current callback cannot suppress committed events.
#[test]
fn transfer_finishes_publication_before_resuming_old_current_panic() {
    let old_hub = MessageHub::new();
    let destination_hub = MessageHub::new();
    let old_parent = vmx::CompositeVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    let destination = vmx::CompositeVm::with_services(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
    );
    let item = child("ordered");
    old_parent.add(item.clone()).unwrap();
    old_parent.set_current(Some(item.clone())).unwrap();
    old_parent.on_current_changed(|_| panic!("old current callback failed"));

    let order = Arc::new(Mutex::new(Vec::new()));
    let old_order = Arc::clone(&order);
    let _old_subscription = old_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Remove)
        {
            old_order.lock().unwrap().push("remove");
        }
    });
    let destination_order = Arc::clone(&order);
    let _destination_subscription = destination_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Add)
        {
            destination_order.lock().unwrap().push("add");
        }
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| destination.add(item.clone())));

    assert!(outcome.is_err());
    assert!(old_parent.is_empty());
    assert!(old_parent.current().is_none());
    assert_eq!(destination.items(), vec![item]);
    assert_eq!(*order.lock().unwrap(), vec!["remove", "add"]);
}

/// COMP-041 — Group destinations also finish transfer publication before panic.
#[test]
fn transfer_to_group_finishes_publication_before_resuming_old_current_panic() {
    let old_hub = MessageHub::new();
    let destination_hub = MessageHub::new();
    let old_parent = vmx::CompositeVm::with_services("old", old_hub.clone(), NullDispatcher::new());
    let destination = vmx::GroupVm::with_services(
        "destination",
        destination_hub.clone(),
        NullDispatcher::new(),
    );
    let item = child("ordered");
    old_parent.add(item.clone()).unwrap();
    old_parent.set_current(Some(item.clone())).unwrap();
    old_parent.on_current_changed(|_| panic!("old current callback failed"));

    let order = Arc::new(Mutex::new(Vec::new()));
    let old_order = Arc::clone(&order);
    let _old_subscription = old_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Remove)
        {
            old_order.lock().unwrap().push("remove");
        }
    });
    let destination_order = Arc::clone(&order);
    let _destination_subscription = destination_hub.subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(change) if change.action == CollectionChangeAction::Add)
        {
            destination_order.lock().unwrap().push("add");
        }
    });

    let outcome = catch_unwind(AssertUnwindSafe(|| destination.add(item.clone())));

    assert!(outcome.is_err());
    assert!(old_parent.is_empty());
    assert_eq!(destination.items(), vec![item]);
    assert_eq!(*order.lock().unwrap(), vec!["remove", "add"]);
}

/// COMP-041 — Transfer callbacks may replace themselves without deadlocking.
#[test]
fn transfer_old_current_callback_can_replace_itself() {
    let old_parent = vmx::CompositeVm::new("old");
    let destination = vmx::CompositeVm::new("destination");
    let item = child("replace-callback");
    old_parent.add(item.clone()).unwrap();
    old_parent.set_current(Some(item.clone())).unwrap();
    let callback_parent = old_parent.clone();
    old_parent.on_current_changed(move |_| callback_parent.on_current_changed(|_| {}));

    let (sender, receiver) = mpsc::channel();
    let destination_for_transfer = destination.clone();
    std::thread::spawn(move || {
        let _ = sender.send(destination_for_transfer.add(item));
    });

    assert_eq!(receiver.recv_timeout(Duration::from_secs(1)), Ok(Ok(())));
    assert!(old_parent.is_empty());
    assert_eq!(destination.len(), 1);
}

/// COMP-013 — BatchUpdate suppresses per-mutation events and emits one Reset
#[test]
fn batch_update_emits_single_reset() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());

    composite.batch_update(|| {
        composite.add(child("a")).unwrap();
        composite.add(child("b")).unwrap();
    });

    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Reset]
    );
}

/// COMP-025 — `Current(selector)` builder hook drives initial selection during construct
///
/// The selector runs on every construct, including a construct after `destruct()`
/// and the construct phase of `reconstruct()`.
#[test]
fn current_selector_builder_hook_drives_initial_selection_during_construct() {
    let hub = MessageHub::new();
    let children = vec![child("a"), child("b"), child("c")];
    let calls = Arc::new(AtomicUsize::new(0));
    let calls_inner = calls.clone();
    // The selector reads the composite through this slot, which the test
    // clears at the end so the composite does not keep itself alive.
    let slot = Arc::new(Mutex::new(None::<vmx::CompositeVm<Child>>));
    let selector_slot = slot.clone();
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let selector_statuses = statuses.clone();
    let composite = vmx::CompositeVm::<Child>::builder()
        .name("root")
        .services(hub, NullDispatcher::new())
        .children({
            let children = children.clone();
            move || children.clone()
        })
        .current(move |items| {
            calls_inner.fetch_add(1, Ordering::SeqCst);
            assert!(items
                .iter()
                .all(|item| item.status() == ConstructionStatus::Constructed));
            let composite = selector_slot.lock().unwrap().clone();
            if let Some(composite) = composite {
                selector_statuses.lock().unwrap().push(composite.status());
            }
            items.get(1).cloned()
        })
        .build()
        .unwrap();
    *slot.lock().unwrap() = Some(composite.clone());

    composite.construct().unwrap();

    assert_eq!(composite.current(), Some(children[1].clone()));
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // The selector runs on every construct: destruct clears current
    // (COMP-005), and the next construct runs the selector again.
    composite.select_component(&children[2]).unwrap();
    assert_eq!(composite.current(), Some(children[2].clone()));
    composite.destruct().unwrap();
    assert_eq!(
        composite.current(),
        None,
        "destruct clears current (COMP-005)"
    );
    composite.construct().unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        2,
        "the selector must run again on a later construct"
    );
    assert_eq!(composite.current(), Some(children[1].clone()));

    // Reconstruct runs a construct phase, so the selector runs again.
    composite.reconstruct().unwrap();
    assert_eq!(
        calls.load(Ordering::SeqCst),
        3,
        "the selector must run during the construct phase of a reconstruct"
    );
    assert_eq!(composite.current(), Some(children[1].clone()));
    assert_eq!(composite.status(), ConstructionStatus::Constructed);
    // The selector runs before the composite reaches Constructed.
    let statuses = statuses.lock().unwrap().clone();
    assert_eq!(statuses.len(), 3, "one status per selector run");
    assert!(
        statuses
            .iter()
            .all(|status| *status != ConstructionStatus::Constructed),
        "the selector ran after the composite reached Constructed: {statuses:?}"
    );
    slot.lock().unwrap().take();

    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let null_selector = vmx::CompositeVm::<Child>::builder()
        .name("root")
        .services(hub.clone(), NullDispatcher::new())
        .children(|| vec![child("a")])
        .current(|_| None)
        .build()
        .unwrap();

    null_selector.construct().unwrap();

    assert_eq!(null_selector.current(), None);
    assert!(!recorder.messages().iter().any(|message| matches!(
        message,
        Message::PropertyChanged(change) if change.property_name == "current"
    )));
}

/// COMP-026 — OnCurrentChanged(callback) fires synchronously after each Current change
#[test]
fn on_current_changed_fires_after_current_changes() {
    let hub = MessageHub::new();
    let composite = vmx::CompositeVm::with_services("root", hub.clone(), NullDispatcher::new());
    let (a, b, c) = (child("a"), child("b"), child("c"));
    for item in [&a, &b, &c] {
        composite.add(item.clone()).unwrap();
    }
    composite.construct().unwrap();
    assert_eq!(composite.current(), None);
    let log = Arc::new(Mutex::new(Vec::new()));
    let hub_log = log.clone();
    let composite_id = composite.id();
    let _subscription = hub.subscribe(move |message| {
        if let Message::PropertyChanged(change) = message {
            if change.sender_id == composite_id && change.property_name == "current" {
                hub_log
                    .lock()
                    .unwrap()
                    .push("published:current".to_string());
            }
        }
    });
    let seen = log.clone();
    composite.on_current_changed(move |current| {
        seen.lock().unwrap().push(format!(
            "callback:{}",
            current
                .map(|vm| vm.name())
                .unwrap_or_else(|| "null".to_string())
        ));
    });

    composite.select_component(&b).unwrap();
    composite.deselect_component(&b).unwrap();

    assert_eq!(
        log.lock().unwrap().clone(),
        vec![
            "published:current",
            "callback:b",
            "published:current",
            "callback:null"
        ],
        "exactly two invocations, each after its Current publication"
    );
}

/// COMP-026 — the initial `current` selector invokes the callback exactly once.
#[test]
fn initial_current_selector_invokes_on_current_changed_once() {
    let (a, b, c) = (child("a"), child("b"), child("c"));
    let children = vec![a.clone(), b, c];
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = observed.clone();
    let composite = vmx::CompositeVm::builder()
        .name("root")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(move || children.clone())
        .current(|items: Vec<Child>| items.first().cloned())
        .on_current_changed(move |current| {
            seen.lock().unwrap().push(current.map(|vm| vm.name()));
        })
        .build()
        .unwrap();

    composite.construct().unwrap();

    assert_eq!(
        observed.lock().unwrap().clone(),
        vec![Some("a".to_string())]
    );
    assert_eq!(composite.current(), Some(a));
}

/// COMP-026 — the modeled builder accepts OnCurrentChanged.
#[test]
fn modeled_builder_on_current_changed_reports_the_initial_selection() {
    let observed = Arc::new(Mutex::new(Vec::new()));
    let seen = observed.clone();
    let modeled = vmx::ModeledCompositeVm::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(|| vec![1, 2])
        .child_model_to_child_view_model(|model| {
            vmx::ComponentVm::with_model(
                format!("child-{model}"),
                model,
                MessageHub::new(),
                NullDispatcher::new(),
            )
        })
        .current(|items| items.first().cloned())
        .on_current_changed(move |current| {
            seen.lock().unwrap().push(current.map(|vm| vm.model()));
        })
        .build()
        .unwrap();

    modeled.construct().unwrap();

    assert_eq!(observed.lock().unwrap().clone(), vec![Some(1)]);
}

/// COMP-026 — opposing callbacks selecting across two composites do not deadlock.
#[test]
fn opposing_current_callbacks_across_composites_do_not_deadlock() {
    let left = vmx::CompositeVm::new("left");
    let right = vmx::CompositeVm::new("right");
    let (left_child, right_child) = (child("left-child"), child("right-child"));
    left.add(left_child.clone()).unwrap();
    right.add(right_child.clone()).unwrap();
    left.construct().unwrap();
    right.construct().unwrap();
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let cross = |target: vmx::CompositeVm<Child>, target_child: Child| {
        let first = Arc::new(AtomicBool::new(true));
        let barrier = barrier.clone();
        let errors = errors.clone();
        move |_: Option<Child>| {
            if !first.swap(false, Ordering::SeqCst) {
                return;
            }
            // Both callbacks are in flight before either crosses over.
            barrier.wait();
            if target.current().as_ref() != Some(&target_child) {
                if let Err(error) = target.select_component(&target_child) {
                    errors.lock().unwrap().push(error);
                }
            }
        }
    };
    left.on_current_changed(cross(right.clone(), right_child.clone()));
    right.on_current_changed(cross(left.clone(), left_child.clone()));

    let (done_tx, done_rx) = mpsc::channel();
    let (left_worker, left_item, left_done) = (left.clone(), left_child.clone(), done_tx.clone());
    std::thread::spawn(move || {
        left_done
            .send(left_worker.select_component(&left_item))
            .unwrap();
    });
    let (right_worker, right_item) = (right.clone(), right_child.clone());
    std::thread::spawn(move || {
        done_tx
            .send(right_worker.select_component(&right_item))
            .unwrap();
    });

    for _ in 0..2 {
        assert_eq!(
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("opposing current callbacks must not deadlock"),
            Ok(())
        );
    }
    assert_eq!(*errors.lock().unwrap(), Vec::<VmxError>::new());
    assert_eq!(left.current(), Some(left_child));
    assert_eq!(right.current(), Some(right_child));
}

/// COMP-026 — a collection callback selecting in a composite whose disposal a
/// current callback requested completes without deadlock.
#[test]
fn collection_and_current_callbacks_across_composites_do_not_deadlock() {
    let b_hub = MessageHub::new();
    let b = vmx::CompositeVm::with_services("b", b_hub.clone(), NullDispatcher::new());
    let a = vmx::CompositeVm::new("a");
    let (b_entered_tx, b_entered_rx) = mpsc::channel::<()>();
    let (a_entered_tx, a_entered_rx) = mpsc::channel::<()>();
    let b_entered_rx = Arc::new(Mutex::new(b_entered_rx));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let b_from_a = b.clone();
    let a_errors = errors.clone();
    a.on_current_changed(move |_| {
        a_entered_tx.send(()).unwrap();
        b_entered_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(1))
            .expect("b's collection transaction is entered");
        if let Err(error) = b_from_a.dispose() {
            a_errors.lock().unwrap().push(error);
        }
    });
    let a_item = child("a-item");
    a_item.construct().unwrap();
    a.add(a_item.clone()).unwrap();
    a.construct().unwrap();
    b.construct().unwrap();
    let b_item = child("b-item");
    b_item.construct().unwrap();
    let b_from_collection = b.clone();
    let b_selected = b_item.clone();
    let b_errors = errors.clone();
    let b_entered_tx = Mutex::new(Some(b_entered_tx));
    let b_id = b.id();
    let _collection = b_hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.sender_id != b_id {
                return;
            }
            if let Some(entered) = b_entered_tx.lock().unwrap().take() {
                entered.send(()).unwrap();
            }
            if let Err(error) = b_from_collection.select_component(&b_selected) {
                b_errors.lock().unwrap().push(error);
            }
        }
    });

    let (done_tx, done_rx) = mpsc::channel();
    let (a_worker, a_done) = (a.clone(), done_tx.clone());
    std::thread::spawn(move || {
        a_done.send(a_worker.select_component(&a_item)).unwrap();
    });
    a_entered_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    let (b_worker, b_added) = (b.clone(), b_item.clone());
    std::thread::spawn(move || {
        done_tx.send(b_worker.add(b_added)).unwrap();
    });

    for _ in 0..2 {
        assert_eq!(
            done_rx
                .recv_timeout(Duration::from_secs(2))
                .expect("collection/current callbacks must not deadlock"),
            Ok(())
        );
    }
    assert_eq!(*errors.lock().unwrap(), Vec::<VmxError>::new());
    assert_eq!(b.status(), ConstructionStatus::Disposed);
    assert_eq!(b_item.status(), ConstructionStatus::Disposed);
}

/// COMP-026 — while one child's current-flag notification is blocked, a later
/// assignment from another thread completes, and only the final current child
/// keeps its current flag. Selection opens no membership transaction (spec/06
/// §4.3 rule 1, ADR-0173). The notification blocks in the child's local
/// property-change stream, as in the C# and Python tests: a hub subscriber
/// would block every other producer on that hub until it returns (spec/03
/// §3.3).
#[test]
fn blocked_current_flag_notification_does_not_block_later_assignment() {
    let composite = vmx::CompositeVm::new("root");
    let (first, second, third) = (child("first"), child("second"), child("third"));
    composite.add(first.clone()).unwrap();
    composite.add(second.clone()).unwrap();
    composite.add(third.clone()).unwrap();
    composite.set_current(Some(first.clone())).unwrap();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let blocked_once = AtomicBool::new(false);
    let observed = first.clone();
    let _blocker = first.property_changed().subscribe(move |property_name| {
        if property_name == "is_current"
            && !observed.is_current()
            && !blocked_once.swap(true, Ordering::SeqCst)
        {
            entered_tx.send(()).unwrap();
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(2));
        }
    });

    let select_second = composite.clone();
    let second_item = second.clone();
    let first_run = std::thread::spawn(move || select_second.set_current(Some(second_item)));
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let select_third = composite.clone();
    let third_item = third.clone();
    let (third_tx, third_rx) = mpsc::channel();
    std::thread::spawn(move || {
        third_tx
            .send(select_third.set_current(Some(third_item)))
            .unwrap();
    });
    let third_result = third_rx.recv_timeout(Duration::from_secs(2));
    release_tx.send(()).unwrap();
    assert_eq!(
        third_result.expect("the later assignment completes while first's flag is blocked"),
        Ok(())
    );
    first_run.join().unwrap().unwrap();

    assert_eq!(composite.current(), Some(third.clone()));
    assert!(!first.is_current());
    assert!(!second.is_current());
    assert!(third.is_current());
}

/// COMP-026 — a current-change callback may dispose the same composite.
#[test]
fn current_change_callback_can_dispose_the_composite_without_deadlocking() {
    let composite = vmx::CompositeVm::new("root");
    let item = child("a");
    composite.add(item.clone()).unwrap();
    item.construct().unwrap();
    let callback_composite = composite.clone();
    let callback_status = Arc::new(Mutex::new(None));
    let seen_status = Arc::clone(&callback_status);
    composite.on_current_changed(move |current| {
        *seen_status.lock().unwrap() = current.map(|child| child.status());
        callback_composite.dispose().unwrap();
    });

    let worker_composite = composite.clone();
    let (completed, completion) = mpsc::channel();
    std::thread::spawn(move || {
        completed
            .send(worker_composite.set_current(Some(item)))
            .unwrap();
    });

    assert_eq!(
        completion
            .recv_timeout(Duration::from_secs(1))
            .expect("re-entrant disposal must not deadlock current assignment"),
        Ok(())
    );
    assert_eq!(
        *callback_status.lock().unwrap(),
        Some(ConstructionStatus::Constructed)
    );
    assert_eq!(composite.status(), ConstructionStatus::Disposed);
}

#[test]
fn dispatched_current_change_callback_can_dispose_without_deadlocking() {
    let composite =
        vmx::CompositeVm::with_services("root", MessageHub::new(), ImmediateDispatcher::new());
    let item = child("a");
    composite.add(item.clone()).unwrap();
    composite.set_async_selection(true);
    let callback_composite = composite.clone();
    composite.on_current_changed(move |_| callback_composite.dispose().unwrap());

    let worker_composite = composite.clone();
    let (completed, completion) = mpsc::channel();
    std::thread::spawn(move || {
        completed
            .send(worker_composite.set_current(Some(item)))
            .unwrap();
    });

    assert_eq!(
        completion
            .recv_timeout(Duration::from_secs(1))
            .expect("re-entrant disposal must not deadlock dispatched current assignment"),
        Ok(())
    );
    assert_eq!(composite.status(), ConstructionStatus::Disposed);
}

/// COMP-027 — Adding a child sets its Parent; removing clears it
#[test]
fn add_and_remove_manage_child_parent() {
    let composite = vmx::CompositeVm::new("root");
    composite.construct().unwrap();
    let item = child("a");
    item.construct().unwrap();
    assert_eq!(item.parent_id(), None);
    assert!(!item.can_select());

    composite.add(item.clone()).unwrap();
    assert_eq!(item.parent_id(), Some(composite.id()));
    assert!(item.can_select());
    item.select();
    assert_eq!(composite.current(), Some(item.clone()));
    assert!(item.is_current());
    item.deselect();
    assert_eq!(composite.current(), None);

    composite.remove(&item).unwrap();
    assert_eq!(item.parent_id(), None);
    assert!(!item.can_select());
    item.select();
    assert_eq!(composite.current(), None);
}

// Losing the current child (#362 coverage review): removing or replacing the
// current child clears `current` and announces it once.

fn current_announcements(recorder: &vmx::MessageRecorder, composite_id: usize) -> usize {
    recorder
        .messages()
        .into_iter()
        .filter(|message| {
            matches!(
                message,
                Message::PropertyChanged(change)
                    if change.sender_id == composite_id && change.property_name == "current"
            )
        })
        .count()
}

fn composite_with_current(hub: &MessageHub) -> (vmx::CompositeVm<Child>, Child, Child) {
    let composite =
        vmx::CompositeVm::with_services("composite", hub.clone(), NullDispatcher::new());
    let (a, b) = (child("a"), child("b"));
    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();
    composite.construct().unwrap();
    composite.set_current(Some(a.clone())).unwrap();
    (composite, a, b)
}

#[test]
fn removing_the_current_child_clears_current() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let (composite, a, _b) = composite_with_current(&hub);
    let before = current_announcements(&recorder, composite.id());

    composite.remove(&a).unwrap();

    assert!(composite.current().is_none());
    assert!(!a.is_current());
    assert_eq!(current_announcements(&recorder, composite.id()), before + 1);
}

#[test]
fn removing_the_current_child_by_index_clears_current() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let (composite, a, _b) = composite_with_current(&hub);
    let before = current_announcements(&recorder, composite.id());

    let removed = composite.remove_at(0).unwrap();

    assert_eq!(vmx::VmNode::id(&removed), vmx::VmNode::id(&a));
    assert!(composite.current().is_none());
    assert_eq!(current_announcements(&recorder, composite.id()), before + 1);
}

#[test]
fn replacing_the_current_child_clears_current_and_keeps_the_rest() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let (composite, a, b) = composite_with_current(&hub);
    let before = current_announcements(&recorder, composite.id());

    composite.replace(0, child("c")).unwrap();

    assert!(composite.current().is_none());
    assert_eq!(a.parent_id(), None);
    assert_eq!(b.parent_id(), Some(composite.id()));
    assert_eq!(current_announcements(&recorder, composite.id()), before + 1);
}

#[test]
fn removing_a_sibling_keeps_current() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let (composite, a, b) = composite_with_current(&hub);
    let before = current_announcements(&recorder, composite.id());

    composite.remove(&b).unwrap();

    assert!(composite
        .current()
        .is_some_and(|current| current.model() == "a"));
    assert!(a.is_current());
    assert_eq!(current_announcements(&recorder, composite.id()), before);
}

/// COMP-010 — a queued async selection does not change a disposed composite.
#[test]
fn queued_async_selection_is_inert_after_dispose() {
    let hub = MessageHub::new();
    let dispatcher = ManualDispatcher::new();
    let composite =
        vmx::CompositeVm::<vmx::ComponentVm<&'static str>, ManualDispatcher>::with_services(
            "root",
            hub.clone(),
            dispatcher.clone(),
        );
    let a = vmx::ComponentVm::with_model("a", "a", hub, NullDispatcher::new());
    composite.add(a.clone()).unwrap();
    composite.set_async_selection(true);
    composite.set_current(Some(a)).unwrap();

    composite.dispose().unwrap();
    dispatcher.drain();

    assert!(composite.current().is_none());
}

mod reentrant_selection {
    //! The current selector and the `on_current_changed` callback may re-enter
    //! the composite without deadlocking it (#716).

    use super::super::bounded_wait::within_timeout;
    use super::{child, Child};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use vmx::{CompositeVm, Message, VmxResult};

    type Composite = CompositeVm<Child>;

    /// The bound on every wait in this module.
    const BOUND: Duration = Duration::from_secs(5);

    fn two_children() -> (Composite, Child, Child) {
        let composite = Composite::new("composite");
        let (a, b) = (child("a"), child("b"));
        composite.add(a.clone()).unwrap();
        composite.add(b.clone()).unwrap();
        composite.set_current_selector(|items| items.first().cloned());
        (composite, a, b)
    }

    fn reselect_from_callback(composite: &Composite) {
        let target = composite.clone();
        let once = Arc::new(AtomicBool::new(false));
        // Fire on a selection, which runs inside the selector step, not on the
        // `None` that a destruct publishes.
        composite.on_current_changed(move |current| {
            if current.is_some() && !once.swap(true, Ordering::SeqCst) {
                target.set_current_selector(|items| items.last().cloned());
            }
        });
    }

    #[test]
    fn construct_callback_sets_the_selector() {
        let (composite, _, _) = two_children();
        reselect_from_callback(&composite);
        let worker = composite.clone();
        assert_eq!(
            within_timeout("construct", BOUND, move || worker.construct()),
            Ok(())
        );
    }

    #[test]
    fn construct_callback_sets_the_current_child() {
        let (composite, _, b) = two_children();
        let (target, once) = (composite.clone(), Arc::new(AtomicBool::new(false)));
        composite.on_current_changed(move |_| {
            if !once.swap(true, Ordering::SeqCst) {
                let _ = target.set_current(Some(b.clone()));
            }
        });
        let worker = composite.clone();
        assert_eq!(
            within_timeout("construct", BOUND, move || worker.construct()),
            Ok(())
        );
    }

    #[test]
    fn set_current_callback_replaces_itself() {
        let (composite, a, b) = two_children();
        let replacement_saw: Arc<Mutex<Vec<Option<&'static str>>>> = Arc::default();
        let (target, seen) = (composite.clone(), Arc::clone(&replacement_saw));
        composite.on_current_changed(move |_| {
            let seen = Arc::clone(&seen);
            target.on_current_changed(move |current| {
                seen.lock().unwrap().push(current.map(|item| item.model()));
            });
        });
        let worker = composite.clone();
        assert_eq!(
            within_timeout("set_current", BOUND, move || worker.set_current(Some(a))),
            Ok(())
        );
        composite.set_current(Some(b)).unwrap();
        assert_eq!(*replacement_saw.lock().unwrap(), vec![Some("b")]);
    }

    #[test]
    fn reconstruct_callback_sets_the_selector() {
        let (composite, _, _) = two_children();
        composite.construct().unwrap();
        reselect_from_callback(&composite);
        let worker = composite.clone();
        assert_eq!(
            within_timeout("reconstruct", BOUND, move || worker.reconstruct()),
            Ok(())
        );

        let (composite, _, _) = two_children();
        composite.construct().unwrap();
        reselect_from_callback(&composite);
        let command = composite.reconstruct_command();
        within_timeout("reconstruct_command", BOUND, move || command.execute());
    }

    #[test]
    fn construct_hub_subscriber_sets_the_selector() {
        let hub = vmx::MessageHub::new();
        let composite =
            Composite::with_services("composite", hub.clone(), vmx::NullDispatcher::new());
        composite.add(child("a")).unwrap();
        composite.add(child("b")).unwrap();
        composite.set_current_selector(|items| items.first().cloned());
        let (target, once, id) = (
            composite.clone(),
            Arc::new(AtomicBool::new(false)),
            composite.id(),
        );
        let _subscription = hub.subscribe(move |message| {
            if let Message::PropertyChanged(change) = message {
                if change.sender_id == id
                    && change.property_name == "current"
                    && !once.swap(true, Ordering::SeqCst)
                {
                    target.set_current_selector(|items| items.last().cloned());
                }
            }
        });
        let worker = composite.clone();
        assert_eq!(
            within_timeout("construct", BOUND, move || worker.construct()),
            Ok(())
        );
    }

    #[test]
    fn destruct_callback_sets_the_current_child_on_none() {
        let (composite, a, _) = two_children();
        composite.construct().unwrap();
        let (target, once) = (composite.clone(), Arc::new(AtomicBool::new(false)));
        composite.on_current_changed(move |current| {
            if current.is_none() && !once.swap(true, Ordering::SeqCst) {
                let _ = target.set_current(Some(a.clone()));
            }
        });
        let worker = composite.clone();
        let result: VmxResult<()> = within_timeout("destruct", BOUND, move || worker.destruct());
        assert_eq!(result, Ok(()));
    }
}

/// The rollback error when compensation also fails (ADR-0218 rule 1): the
/// disposal that failed the change, and the failing destruct of the child.
fn rollback_of_disposal() -> VmxError {
    VmxError::ContainerRollback {
        original: Box::new(VmxError::Disposed),
        compensation: Box::new(VmxError::Other("compensation failed".to_string())),
    }
}

/// A child whose construct disposes `container` and whose destruct fails.
fn disposing_child(
    name: &'static str,
    dispose: impl Fn() -> vmx::VmxResult<()> + Send + Sync + 'static,
) -> Child {
    let item = child(name);
    item.on_construct(dispose);
    item.on_destruct(|| Err(VmxError::Other("compensation failed".to_string())));
    item
}

/// COMP-040 — when a composite add, insert or replacement fails and its
/// compensation also fails, the error carries the original failure and the
/// first compensation failure (ADR-0218).
#[test]
fn comp_040_composite_rollback_error_carries_both_failures() {
    for change in ["add", "insert", "replace"] {
        let composite = vmx::CompositeVm::new("composite");
        composite.set_auto_construct_on_add(true);
        composite.add(child("member")).unwrap();
        composite.construct().unwrap();
        let target = composite.clone();
        let item = disposing_child("item", move || target.dispose());

        let result = match change {
            "add" => composite.add(item.clone()),
            "insert" => composite.insert(0, item.clone()),
            _ => composite.replace(0, item.clone()).map(|_| ()),
        };

        assert_eq!(result, Err(rollback_of_disposal()), "{change}");
        assert!(item.parent_handle().is_none(), "{change}");
        assert_eq!(composite.status(), ConstructionStatus::Disposed);
    }
}

/// COMP-040 — the same holds for a group add, insert and replacement.
#[test]
fn comp_040_group_rollback_error_carries_both_failures() {
    for change in ["add", "insert", "replace"] {
        let group = vmx::GroupVm::new("group");
        group.set_auto_construct_on_add(true);
        group.add(child("member")).unwrap();
        group.construct().unwrap();
        let target = group.clone();
        let item = disposing_child("item", move || target.dispose());

        let result = match change {
            "add" => group.add(item.clone()),
            "insert" => group.insert(0, item.clone()),
            _ => group.replace(0, item.clone()).map(|_| ()),
        };

        assert_eq!(result, Err(rollback_of_disposal()), "{change}");
        assert!(item.parent_handle().is_none(), "{change}");
        assert_eq!(group.status(), ConstructionStatus::Disposed);
    }
}
