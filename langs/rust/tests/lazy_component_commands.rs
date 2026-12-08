//! Behavior of a view-model's built-in commands that are built on first read
//! (#2504), for `ComponentVm`, `GroupVm`, `CompositeVm` and `HierarchicalVm`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use vmx::{
    ComponentVm, CompositeVm, GroupVm, HierarchicalVm, MessageHub, NullDispatcher, RelayCommand,
};

type Child = ComponentVm<&'static str>;

fn component() -> ComponentVm<i32> {
    ComponentVm::with_model("note", 1, MessageHub::new(), NullDispatcher::new())
}

fn group() -> GroupVm<Child> {
    GroupVm::builder()
        .name("group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(Vec::<Child>::new)
        .build()
        .unwrap()
}

fn composite() -> CompositeVm<Child> {
    CompositeVm::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(Vec::<Child>::new)
        .build()
        .unwrap()
}

fn hierarchical() -> HierarchicalVm<String> {
    HierarchicalVm::builder()
        .model("root".to_string())
        .children_factory(|_| Vec::new())
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap()
}

/// Counts the eligibility-change messages a command's hub delivers.
fn count_changes(command: &RelayCommand) -> (Arc<AtomicUsize>, vmx::Subscription) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let subscription = command.can_execute_changed().subscribe(move |_| {
        seen.fetch_add(1, Ordering::SeqCst);
    });
    (count, subscription)
}

#[test]
fn two_reads_return_the_same_command_for_every_container() {
    let component = component();
    let (first, second) = (component.select_command(), component.select_command());
    first.dispose();
    assert!(
        !second.can_execute(),
        "a disposed read makes the other inert: component"
    );

    let group = group();
    let (first, second) = (group.select_command(), group.select_command());
    first.dispose();
    assert!(
        !second.can_execute(),
        "a disposed read makes the other inert: group"
    );

    let composite = composite();
    let (first, second) = (composite.select_command(), composite.select_command());
    first.dispose();
    assert!(
        !second.can_execute(),
        "a disposed read makes the other inert: composite"
    );

    let node = hierarchical();
    let (first, second) = (node.select_command(), node.select_command());
    first.dispose();
    assert!(
        !second.can_execute(),
        "a disposed read makes the other inert: hierarchical"
    );
}

#[test]
fn a_command_first_read_after_dispose_is_inert() {
    let component = component();
    component.dispose().unwrap();
    assert!(!component.select_command().can_execute(), "component");

    let group = group();
    group.dispose().unwrap();
    assert!(!group.select_command().can_execute(), "group");

    let composite = composite();
    composite.dispose().unwrap();
    assert!(!composite.select_command().can_execute(), "composite");

    let node = hierarchical();
    node.dispose().unwrap();
    assert!(!node.select_command().can_execute(), "hierarchical");
}

#[test]
fn a_command_read_before_construct_raises_for_the_status_changes() {
    let component = component();
    let command = component.select_command();
    let (count, _subscription) = count_changes(&command);

    component.construct().unwrap();
    assert!(
        count.load(Ordering::SeqCst) > 0,
        "component: status change raises"
    );

    let composite = composite();
    let command = composite.select_command();
    let (count, _subscription) = count_changes(&command);
    composite.construct().unwrap();
    assert!(
        count.load(Ordering::SeqCst) > 0,
        "composite: status change raises"
    );

    let group = group();
    let command = group.select_command();
    let (count, _subscription) = count_changes(&command);
    group.construct().unwrap();
    assert!(
        count.load(Ordering::SeqCst) > 0,
        "group: status change raises"
    );

    let node = hierarchical();
    let command = node.select_command();
    let (count, _subscription) = count_changes(&command);
    node.construct().unwrap();
    assert!(
        count.load(Ordering::SeqCst) > 0,
        "hierarchical: status change raises"
    );
}

#[test]
fn a_relay_command_disposed_before_any_hub_read_delivers_nothing() {
    let command = RelayCommand::builder().action(|| {}).build();
    command.dispose();

    let (count, _subscription) = count_changes(&command);
    command.raise_can_execute_changed();

    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "a disposed command's hub stays silent"
    );
}
