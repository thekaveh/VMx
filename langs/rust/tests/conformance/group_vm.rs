use vmx::{CollectionChangeAction, ConstructionStatus, Message, MessageHub, NullDispatcher};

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

/// GRP-001 — Add emits CollectionChanged(action=Add)
#[test]
fn add_emits_collection_changed_add() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());

    group.add(child("a")).unwrap();

    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add]
    );
    let first_new_index = recorder
        .messages()
        .into_iter()
        .find_map(|message| match message {
            Message::CollectionChanged(change) => Some(change.new_index),
            _ => None,
        });
    assert_eq!(first_new_index, Some(Some(0)));
}

/// GRP-002 — Group keeps baseline self-selection commands without child selection.
#[test]
fn group_has_complete_baseline_commands_without_child_selection_state() {
    let group = vmx::GroupVm::<Child>::new("group");
    let parent = vmx::CompositeVm::new("parent");
    parent.add(group.clone()).unwrap();
    parent.construct().unwrap();
    let select = group.select_command();
    let deselect = group.deselect_command();
    let next = group.select_next_command();
    let previous = group.select_previous_command();
    let reconstruct = group.reconstruct_command();

    assert!(select.can_execute());
    assert!(!deselect.can_execute());
    assert!(!next.can_execute());
    assert!(!previous.can_execute());
    assert!(reconstruct.can_execute());

    select.execute();

    assert!(parent.current() == Some(group.clone()));
    assert!(group.is_current());
    assert!(!select.can_execute());
    assert!(deselect.can_execute());

    deselect.execute();

    assert!(parent.current().is_none());
    assert!(!group.is_current());

    group.dispose().unwrap();
    for command in [select, deselect, next, previous, reconstruct] {
        assert!(!command.can_execute());
        command.execute();
    }
    assert!(parent.current().is_none());
}

/// GRP-003 — Construct waits until all children reach Constructed
#[test]
fn construct_constructs_all_children() {
    let group = vmx::GroupVm::new("group");
    let a = child("a");
    let b = child("b");
    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();

    group.construct().unwrap();

    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Constructed);
}

#[test]
fn parent_reaches_constructed_only_after_children() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let item = Child::with_model("child", "child", hub.clone(), NullDispatcher::new());
    group.add(item.clone()).unwrap();

    group.construct().unwrap();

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
            (group.id(), ConstructionStatus::Constructing),
            (item.id(), ConstructionStatus::Constructing),
            (item.id(), ConstructionStatus::Constructed),
            (group.id(), ConstructionStatus::Constructed),
        ]
    );
}

/// GRP-004 — Destruct waits until all children reach Destructed
#[test]
fn destruct_destructs_all_children() {
    let group = vmx::GroupVm::new("group");
    let a = child("a");
    let b = child("b");
    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();
    group.construct().unwrap();
    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Constructed);

    group.destruct().unwrap();

    assert_eq!(a.status(), ConstructionStatus::Destructed);
    assert_eq!(b.status(), ConstructionStatus::Destructed);
    assert_eq!(group.status(), ConstructionStatus::Destructed);
}

/// GRP-005 — AutoConstructOnAdd(true) auto-constructs late children
#[test]
fn auto_construct_on_add_constructs_late_children() {
    let hub = MessageHub::new();
    let group = vmx::GroupVm::<Child>::builder()
        .name("group")
        .services(hub.clone(), NullDispatcher::new())
        .children(Vec::new)
        .auto_construct_on_add(true)
        .build()
        .unwrap();
    group.construct().unwrap();
    let item = child("late");
    assert_eq!(item.status(), ConstructionStatus::Destructed);
    let group_id = group.id();
    let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed_inner = observed.clone();
    let probe = item.clone();
    let _subscription = hub.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.sender_id == group_id && change.action == CollectionChangeAction::Add {
                // Child status as seen inside the Add handler.
                observed_inner.lock().unwrap().push(probe.status());
            }
        }
    });

    group.add(item.clone()).unwrap();

    assert_eq!(
        *observed.lock().unwrap(),
        vec![ConstructionStatus::Constructed],
        "the child is Constructed before the one Add event is observed"
    );
    assert_eq!(item.status(), ConstructionStatus::Constructed);
}

/// GRP-006 — BatchUpdate suppresses per-mutation events and emits one Reset
#[test]
fn batch_update_emits_single_reset() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());

    group.batch_update(|| {
        group.add(child("a")).unwrap();
        group.add(child("b")).unwrap();
    });

    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Reset]
    );
}

/// GRP-011 — Group children are not selectable peers
#[test]
fn group_child_remains_non_current_peer() {
    let group = vmx::GroupVm::new("group");
    let item = child("a");
    group.add(item.clone()).unwrap();
    group.construct().unwrap();
    assert_eq!(item.status(), ConstructionStatus::Constructed);

    assert_eq!(item.parent_id(), Some(group.id()));
    assert!(!item.can_select());
    assert!(!item.select_command().can_execute());

    item.select();
    item.select_command().execute();
    assert!(!item.is_current());
}

// Membership edits beyond `add` (#362 coverage review). These assert observable
// outcomes: order, collection events, returned values, errors, and which
// children the group's disposal reaches.

fn names(group: &vmx::GroupVm<Child>) -> Vec<&'static str> {
    group.items().iter().map(|item| item.model()).collect()
}

#[test]
fn insert_places_the_child_and_emits_add() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.add(child("a")).unwrap();
    group.add(child("c")).unwrap();

    group.insert(1, child("b")).unwrap();

    assert_eq!(names(&group), vec!["a", "b", "c"]);
    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add; 3]
    );
}

#[test]
fn insert_out_of_range_changes_nothing() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.add(child("a")).unwrap();

    let error = group.insert(5, child("late")).unwrap_err();

    assert!(matches!(error, vmx::VmxError::InvalidArgument(_)));
    assert_eq!(names(&group), vec!["a"]);
    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add]
    );
}

#[test]
fn insert_into_a_constructed_group_constructs_the_child_when_auto_construct_is_on() {
    let group = vmx::GroupVm::<Child>::new("group");
    group.set_auto_construct_on_add(true);
    group.construct().unwrap();
    let late = child("late");

    group.insert(0, late.clone()).unwrap();

    assert_eq!(late.status(), ConstructionStatus::Constructed);
}

#[test]
fn insert_into_a_disposed_group_is_rejected_and_leaves_the_child_free() {
    let group = vmx::GroupVm::<Child>::new("group");
    group.dispose().unwrap();
    let orphan = child("orphan");

    assert!(matches!(
        group.insert(0, orphan.clone()),
        Err(vmx::VmxError::Disposed)
    ));

    let other = vmx::GroupVm::<Child>::new("other");
    other.add(orphan.clone()).unwrap();
    other.dispose().unwrap();
    assert_eq!(orphan.status(), ConstructionStatus::Disposed);
}

#[test]
fn remove_detaches_the_member_and_emits_remove() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let (a, b) = (child("a"), child("b"));
    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();
    group.construct().unwrap();

    group.remove(&a).unwrap();
    group.dispose().unwrap();

    assert_eq!(
        collection_actions(&recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Add,
            CollectionChangeAction::Remove
        ]
    );
    // The removed child is no longer the group's to dispose; the member is.
    assert_eq!(a.status(), ConstructionStatus::Constructed);
    assert_eq!(b.status(), ConstructionStatus::Disposed);
}

#[test]
fn removing_a_non_member_is_a_silent_no_op() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.add(child("a")).unwrap();

    group.remove(&child("stranger")).unwrap();

    assert_eq!(names(&group), vec!["a"]);
    assert_eq!(
        collection_actions(&recorder),
        vec![CollectionChangeAction::Add]
    );
}

#[test]
fn remove_at_returns_the_child_and_rejects_a_bad_index() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.add(child("a")).unwrap();
    group.add(child("b")).unwrap();

    let removed = group.remove_at(0).unwrap();
    let error = group.remove_at(4).unwrap_err();

    assert_eq!(removed.model(), "a");
    assert!(matches!(error, vmx::VmxError::InvalidArgument(_)));
    assert_eq!(names(&group), vec!["b"]);
    assert_eq!(
        collection_actions(&recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Add,
            CollectionChangeAction::Remove
        ]
    );
    group.dispose().unwrap();
    assert_ne!(removed.status(), ConstructionStatus::Disposed);
}

#[test]
fn clear_releases_every_child_and_emits_one_reset() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let (a, b) = (child("a"), child("b"));
    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();

    group.clear().unwrap();
    group.clear().unwrap(); // already empty: no second reset
    group.dispose().unwrap();

    assert!(group.is_empty());
    assert_eq!(
        collection_actions(&recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Add,
            CollectionChangeAction::Reset
        ]
    );
    assert_ne!(a.status(), ConstructionStatus::Disposed);
    assert_ne!(b.status(), ConstructionStatus::Disposed);
}

fn disposed_announcements(recorder: &vmx::MessageRecorder, sender_id: usize) -> usize {
    recorder
        .messages()
        .into_iter()
        .filter(|message| match message {
            Message::ConstructionStatusChanged(change) => {
                change.sender_id == sender_id && change.status == ConstructionStatus::Disposed
            }
            _ => false,
        })
        .count()
}

fn failing_hook() -> vmx::VmxResult<()> {
    Err(vmx::VmxError::InvalidArgument("hook failed".into()))
}

#[test]
fn replace_moves_the_new_child_in_and_frees_the_old_one() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let other_hub = MessageHub::new();
    let other_recorder = other_hub.record(1024);
    let other = vmx::GroupVm::with_services("other", other_hub.clone(), NullDispatcher::new());
    let (a, b, c) = (child("a"), child("b"), child("c"));
    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();
    other.add(c.clone()).unwrap();

    let old = group.replace(1, c.clone()).unwrap();

    assert_eq!(old.model(), "b");
    assert_eq!(names(&group), vec!["a", "c"]);
    assert!(other.is_empty());
    assert_eq!(c.parent_id(), Some(group.id()));
    assert_eq!(b.parent_id(), None);
    assert_eq!(
        collection_actions(&recorder),
        vec![
            CollectionChangeAction::Add,
            CollectionChangeAction::Add,
            CollectionChangeAction::Remove,
            CollectionChangeAction::Add
        ]
    );
    assert_eq!(
        collection_actions(&other_recorder),
        vec![CollectionChangeAction::Add, CollectionChangeAction::Remove]
    );
}

#[test]
fn a_failed_admission_rolls_the_insert_back_to_the_previous_owner() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    group.set_auto_construct_on_add(true);
    group.construct().unwrap();
    let other = vmx::GroupVm::<Child>::new("other");
    other.add(child("first")).unwrap();
    let refusing = child("refusing");
    refusing.on_construct(failing_hook);
    other.add(refusing.clone()).unwrap();

    let error = group.insert(0, refusing.clone()).unwrap_err();

    assert!(matches!(error, vmx::VmxError::InvalidArgument(_)));
    assert!(group.is_empty());
    assert!(collection_actions(&recorder).is_empty());
    assert_eq!(names(&other), vec!["first", "refusing"]);
    assert_eq!(refusing.parent_id(), Some(other.id()));
    assert_ne!(refusing.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_second_dispose_disposes_nothing_again() {
    let hub = MessageHub::new();
    let recorder = hub.record(1024);
    let group = vmx::GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
    let member = child("member");
    let disposals = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = disposals.clone();
    member.on_dispose(move || {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    });
    group.add(member.clone()).unwrap();

    group.dispose().unwrap();
    group.dispose().unwrap();

    assert_eq!(disposals.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(disposed_announcements(&recorder, group.id()), 1);
    assert_eq!(member.status(), ConstructionStatus::Disposed);
}

#[test]
fn reconstruct_reports_a_failing_destruct_hook_and_stays_constructed() {
    let group = vmx::GroupVm::<Child>::new("group");
    group.construct().unwrap();
    group.on_destruct(failing_hook);

    let error = group.reconstruct().unwrap_err();

    assert!(matches!(error, vmx::VmxError::InvalidArgument(_)));
    assert_eq!(group.status(), ConstructionStatus::Constructed);
}

#[test]
fn reconstruct_reports_a_failing_construct_hook_and_ends_destructed() {
    let group = vmx::GroupVm::<Child>::new("group");
    group.construct().unwrap();
    group.on_construct(failing_hook);

    let error = group.reconstruct().unwrap_err();

    assert!(matches!(error, vmx::VmxError::InvalidArgument(_)));
    assert_eq!(group.status(), ConstructionStatus::Destructed);
}

#[test]
fn reconstruct_requires_a_constructed_group() {
    let group = vmx::GroupVm::<Child>::new("group");

    assert!(matches!(
        group.reconstruct(),
        Err(vmx::VmxError::InvalidLifecycleTransition { .. })
    ));
    assert_eq!(group.status(), ConstructionStatus::Destructed);
}

#[test]
fn a_composite_parent_constructs_and_disposes_a_nested_group_and_its_members() {
    let leaf = child("leaf");
    let group = vmx::GroupVm::<Child>::new("group");
    group.add(leaf.clone()).unwrap();
    let outer = vmx::CompositeVm::<vmx::GroupVm<Child>>::new("outer");
    outer.add(group.clone()).unwrap();

    outer.construct().unwrap();
    assert_eq!(group.status(), ConstructionStatus::Constructed);
    assert_eq!(leaf.status(), ConstructionStatus::Constructed);

    outer.dispose().unwrap();
    assert_eq!(group.status(), ConstructionStatus::Disposed);
    assert_eq!(leaf.status(), ConstructionStatus::Disposed);
}

mod reentrant_construct {
    //! Child hooks and hub subscribers that change a group during its construct
    //! walk do not deadlock it (#702).

    use super::super::bounded_wait::within_timeout;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use vmx::{ComponentVm, ConstructionStatus, GroupVm, Message, MessageHub, VmxResult};

    type Leaf = ComponentVm<i32>;
    type Group = GroupVm<Leaf>;

    const BOUND: Duration = Duration::from_secs(5);

    fn leaf(hub: &MessageHub, name: &str) -> Leaf {
        Leaf::with_model(name, 1, hub.clone(), vmx::NullDispatcher::new())
    }

    fn group_with_leaf(auto_construct: bool) -> (MessageHub, Group, Leaf) {
        let hub = MessageHub::new();
        let group = Group::with_services("group", hub.clone(), vmx::NullDispatcher::new());
        group.set_auto_construct_on_add(auto_construct);
        let first = leaf(&hub, "a");
        group.add(first.clone()).unwrap();
        (hub, group, first)
    }

    /// Makes `child`'s construct hook add one more leaf on its `nth` run.
    fn add_on_construct(hub: &MessageHub, group: &Group, child: &Leaf, nth: usize) {
        let (hub, group, runs) = (hub.clone(), group.clone(), Arc::new(AtomicUsize::new(0)));
        child.on_construct(move || -> VmxResult<()> {
            if runs.fetch_add(1, Ordering::SeqCst) + 1 == nth {
                group.add(leaf(&hub, "late"))?;
            }
            Ok(())
        });
    }

    #[test]
    fn child_hook_adds_during_construct() {
        for auto_construct in [false, true] {
            let (hub, group, first) = group_with_leaf(auto_construct);
            add_on_construct(&hub, &group, &first, 1);
            let worker = group.clone();
            assert_eq!(
                within_timeout("group call", BOUND, move || worker.construct()),
                Ok(())
            );
            assert_eq!(group.len(), 2, "auto_construct = {auto_construct}");
            assert_eq!(group.status(), ConstructionStatus::Constructed);
        }
    }

    #[test]
    fn hub_subscriber_adds_during_construct() {
        let (hub, group, first) = group_with_leaf(false);
        let (adder_hub, adder, added) =
            (hub.clone(), group.clone(), Arc::new(AtomicBool::new(false)));
        let first_id = first.id();
        let _subscription = hub.subscribe(move |message| {
            if let Message::ConstructionStatusChanged(change) = message {
                if change.sender_id == first_id && !added.swap(true, Ordering::SeqCst) {
                    adder.add(leaf(&adder_hub, "late")).unwrap();
                }
            }
        });
        let worker = group.clone();
        assert_eq!(
            within_timeout("group call", BOUND, move || worker.construct()),
            Ok(())
        );
        assert_eq!(group.len(), 2);
    }

    #[test]
    fn child_hook_sets_auto_construct_during_construct() {
        let (_hub, group, first) = group_with_leaf(false);
        let toggler = group.clone();
        first.on_construct(move || -> VmxResult<()> {
            toggler.set_auto_construct_on_add(true);
            Ok(())
        });
        let worker = group.clone();
        assert_eq!(
            within_timeout("group call", BOUND, move || worker.construct()),
            Ok(())
        );
    }

    #[test]
    fn child_hook_adds_during_reconstruct() {
        let (hub, group, first) = group_with_leaf(false);
        add_on_construct(&hub, &group, &first, 2);
        group.construct().unwrap();
        let worker = group.clone();
        assert_eq!(
            within_timeout("group call", BOUND, move || worker.reconstruct()),
            Ok(())
        );
        assert_eq!(group.len(), 2);
    }

    #[test]
    fn child_hook_adds_during_reconstruct_command() {
        let (hub, group, first) = group_with_leaf(false);
        add_on_construct(&hub, &group, &first, 2);
        group.construct().unwrap();
        let command = group.reconstruct_command();
        within_timeout("group call", BOUND, move || command.execute());
        assert_eq!(group.len(), 2);
    }
}
