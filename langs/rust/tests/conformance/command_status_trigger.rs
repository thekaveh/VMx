//! #1608 — a built-in command refreshes from a VM-local status trigger, not a
//! hub subscription. A view-model on a shared hub therefore adds no hub
//! subscriber for its commands, and its commands still refresh once per status
//! change, inside a hub batch, and on a null hub.
//!
//! Each test reads the five built-in commands before it counts, so the tests
//! also hold once the command set is built on first read (#2504).

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[cfg(feature = "test-seams")]
use vmx::{AggregateVm1, CompositeVm, GroupVm, HierarchicalVm};
use vmx::{
    ComponentVm, Message, MessageHub, NullDispatcher, NullMessageHub, RelayCommand, Subscription,
};

type Leaf = ComponentVm<u64>;

/// Reads the five built-in commands of a component, so its command set exists.
#[cfg(feature = "test-seams")]
fn read_component_commands(vm: &Leaf) {
    let _ = [
        vm.select_command(),
        vm.deselect_command(),
        vm.select_next_command(),
        vm.select_previous_command(),
        vm.reconstruct_command(),
    ];
}

/// Counts the `can_execute_changed` notifications of `command`. The returned
/// subscription keeps the count running and must stay alive.
fn count_raises(command: &RelayCommand) -> (Arc<AtomicUsize>, Subscription) {
    let raised = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&raised);
    let subscription = command.can_execute_changed().subscribe(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    (raised, subscription)
}

#[cfg(feature = "test-seams")]
#[test]
fn components_on_one_hub_add_no_subscriber() {
    let hub = MessageHub::new();
    let vms: Vec<Leaf> = (0..1_000)
        .map(|index| {
            ComponentVm::with_model(
                format!("vm{index}"),
                index as u64,
                hub.clone(),
                NullDispatcher::new(),
            )
        })
        .collect();
    for vm in &vms {
        read_component_commands(vm);
    }
    assert_eq!(hub.subscriber_count_for_testing(), 0);
}

#[cfg(feature = "test-seams")]
#[test]
fn groups_on_one_hub_add_no_subscriber() {
    let hub = MessageHub::new();
    let groups: Vec<GroupVm<Leaf>> = (0..1_000)
        .map(|index| {
            GroupVm::with_services(format!("group{index}"), hub.clone(), NullDispatcher::new())
        })
        .collect();
    for group in &groups {
        let _ = [
            group.select_command(),
            group.deselect_command(),
            group.select_next_command(),
            group.select_previous_command(),
            group.reconstruct_command(),
        ];
    }
    assert_eq!(hub.subscriber_count_for_testing(), 0);
}

#[cfg(feature = "test-seams")]
#[test]
fn composites_on_one_hub_add_no_subscriber() {
    let hub = MessageHub::new();
    let composites: Vec<CompositeVm<Leaf>> = (0..1_000)
        .map(|index| {
            CompositeVm::with_services(
                format!("composite{index}"),
                hub.clone(),
                NullDispatcher::new(),
            )
        })
        .collect();
    for composite in &composites {
        let _ = [
            composite.select_command(),
            composite.deselect_command(),
            composite.select_next_command(),
            composite.select_previous_command(),
            composite.reconstruct_command(),
        ];
    }
    assert_eq!(hub.subscriber_count_for_testing(), 0);
}

#[cfg(feature = "test-seams")]
#[test]
fn hierarchical_nodes_on_one_hub_add_no_subscriber() {
    let hub = MessageHub::new();
    let nodes: Vec<HierarchicalVm<()>> = (0..1_000)
        .map(|index| {
            HierarchicalVm::with_node_data(
                format!("node{index}"),
                (),
                (),
                |_: &HierarchicalVm<()>| Vec::new(),
                false,
                hub.clone(),
            )
        })
        .collect();
    for node in &nodes {
        let _ = [
            node.select_command(),
            node.deselect_command(),
            node.select_next_command(),
            node.select_previous_command(),
            node.reconstruct_command(),
        ];
    }
    assert_eq!(hub.subscriber_count_for_testing(), 0);
}

#[cfg(feature = "test-seams")]
#[test]
fn aggregates_on_one_hub_add_no_subscriber() {
    let hub = MessageHub::new();
    let aggregates: Vec<AggregateVm1<Leaf>> = (0..1_000)
        .map(|index| {
            AggregateVm1::with_services(
                format!("aggregate{index}"),
                hub.clone(),
                NullDispatcher::new(),
                Leaf::with_model(
                    format!("member{index}"),
                    0,
                    hub.clone(),
                    NullDispatcher::new(),
                ),
            )
        })
        .collect();
    for aggregate in &aggregates {
        let _ = [
            aggregate.select_command(),
            aggregate.deselect_command(),
            aggregate.select_next_command(),
            aggregate.select_previous_command(),
            aggregate.reconstruct_command(),
        ];
    }
    assert_eq!(hub.subscriber_count_for_testing(), 0);
}

#[test]
fn each_command_notifies_once_per_status_change() {
    let hub = MessageHub::new();
    let statuses = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&statuses);
    let _status_probe = hub.subscribe(move |message| {
        if matches!(message, Message::ConstructionStatusChanged(_)) {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let vm = Leaf::with_model("vm", 0, hub.clone(), NullDispatcher::new());
    let commands = [
        vm.select_command(),
        vm.deselect_command(),
        vm.select_next_command(),
        vm.select_previous_command(),
        vm.reconstruct_command(),
    ];
    let counters: Vec<_> = commands.iter().map(count_raises).collect();

    vm.construct().unwrap();
    vm.destruct().unwrap();
    vm.construct().unwrap();

    let changes = statuses.load(Ordering::SeqCst);
    assert_eq!(
        changes, 6,
        "construct, destruct and construct publish six statuses"
    );
    for (index, (raised, _subscription)) in counters.iter().enumerate() {
        assert_eq!(
            raised.load(Ordering::SeqCst),
            changes,
            "built-in command {index} notifies once per status change"
        );
    }
}

#[test]
fn commands_notify_inside_a_hub_batch() {
    let hub = MessageHub::new();
    let vm = Leaf::with_model("vm", 0, hub.clone(), NullDispatcher::new());
    let (raised, _subscription) = count_raises(&vm.reconstruct_command());

    let seen_inside_batch = hub.batch(|| {
        vm.construct().unwrap();
        raised.load(Ordering::SeqCst)
    });

    assert_eq!(
        seen_inside_batch, 2,
        "the reconstruct command notifies for both construct statuses before the batch ends"
    );
    assert_eq!(raised.load(Ordering::SeqCst), 2);
}

/// Constructs and then reconstructs one component on `hub`, and returns how
/// many times its reconstruct command raised `can_execute_changed`.
fn reconstruct_command_raises(hub: MessageHub) -> usize {
    let vm = Leaf::with_model("vm", 0, hub, NullDispatcher::new());
    let (raised, _subscription) = count_raises(&vm.reconstruct_command());
    vm.construct().unwrap();
    vm.reconstruct().unwrap();
    raised.load(Ordering::SeqCst)
}

#[test]
fn commands_notify_on_a_null_hub_as_on_a_live_hub() {
    let live = reconstruct_command_raises(MessageHub::new());
    let null = reconstruct_command_raises(NullMessageHub::hub());

    assert_eq!(live, 6, "construct and reconstruct publish six statuses");
    assert_eq!(null, live);
}
