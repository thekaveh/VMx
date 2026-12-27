//! Member registration refuses a view-model that has an owner (spec/02 §7.1,
//! ADR-0403).
//!
//! `own_member` of a view model that has a composite, group or aggregate
//! parent, or that another view model registered, returns
//! `VmxError::InconsistentParent` and registers nothing. Registering an owner
//! above the registering view model returns the self-registration error,
//! `VmxError::OwnershipCycle`. A repeat by the same view model keeps one
//! registration.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;
use vmx::{ComponentVm, CompositeVm, ConstructionStatus, MessageHub, NullDispatcher, VmxError};

fn leaf(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// LIFE-025 — a composite's child, another view model's member and an owner
/// above the registering view model are refused, and none is registered.
#[test]
fn member_registration_refuses_a_view_model_that_has_an_owner() {
    let hub = MessageHub::new();
    let child = leaf("child", &hub);
    let container =
        CompositeVm::<ComponentVm>::with_services("container", hub.clone(), NullDispatcher::new());
    container.add(child.clone()).unwrap();
    container.construct().unwrap();
    let leaf_vm = leaf("leaf", &hub);
    let other = leaf("other", &hub);
    let shared = leaf("shared", &hub);
    shared.construct().unwrap();
    other.own_member(&shared).unwrap();
    other.own_member(&shared).unwrap();
    assert_eq!(child.status(), ConstructionStatus::Constructed);

    assert!(matches!(
        leaf_vm.own_member(&child),
        Err(VmxError::InconsistentParent)
    ));
    assert!(matches!(
        leaf_vm.own_member(&shared),
        Err(VmxError::InconsistentParent)
    ));
    assert!(matches!(
        child.own_member(&container),
        Err(VmxError::OwnershipCycle)
    ));
    assert!(matches!(
        shared.own_member(&other),
        Err(VmxError::OwnershipCycle)
    ));

    leaf_vm.dispose().unwrap();
    assert_eq!(child.status(), ConstructionStatus::Constructed);
    assert!(container.items().iter().any(|item| item.id() == child.id()));
    assert_eq!(shared.status(), ConstructionStatus::Constructed);

    child.dispose().unwrap();
    assert_eq!(container.status(), ConstructionStatus::Constructed);

    other.dispose().unwrap();
    assert_eq!(shared.status(), ConstructionStatus::Disposed);
}

/// LIFE-025 — two owners on two threads never both register one member.
#[test]
fn two_owners_on_two_threads_never_both_register_one_member() {
    let hub = MessageHub::new();
    for _ in 0..5_000 {
        let member = leaf("member", &hub);
        let owners = [leaf("first", &hub), leaf("second", &hub)];
        let barrier = Barrier::new(2);
        let registered = thread::scope(|scope| {
            let calls = owners.each_ref().map(|owner| {
                scope.spawn(|| {
                    barrier.wait();
                    owner.own_member(&member).is_ok()
                })
            });
            calls.map(|call| call.join().unwrap())
        });
        assert_eq!(
            registered.iter().filter(|&&ok| ok).count(),
            1,
            "exactly one owner registers the member"
        );
    }
}

/// LIFE-025 — a member of an owner that was dropped without `dispose()` is
/// free: another view model can register it, or a container can take it.
#[test]
fn a_dropped_owner_frees_its_members() {
    let hub = MessageHub::new();
    let registered = leaf("registered", &hub);
    let contained = leaf("contained", &hub);
    {
        let owner = leaf("owner", &hub);
        owner.own_member(&registered).unwrap();
        owner.own_member(&contained).unwrap();
    }
    let other = leaf("other", &hub);

    other.own_member(&registered).unwrap();
    CompositeVm::new("container").add(contained).unwrap();

    other.dispose().unwrap();
    assert_eq!(registered.status(), ConstructionStatus::Disposed);
}

/// Sets its flag when the last model handle drops.
struct DropSentinel(Arc<AtomicBool>);

impl Drop for DropSentinel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl PartialEq for DropSentinel {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

type Tracked = ComponentVm<Arc<DropSentinel>>;

/// LIFE-025 — after the refused cycle, dropping the child and its container
/// frees both: the refused registration stores no member handle that would
/// keep the container alive from its own child (#750).
#[test]
fn refused_member_cycle_frees_the_child_and_its_container() {
    let hub = MessageHub::new();
    let dropped = Arc::new(AtomicBool::new(false));
    let child: Tracked = ComponentVm::builder()
        .name("child")
        .model(Arc::new(DropSentinel(Arc::clone(&dropped))))
        .services(hub.clone(), NullDispatcher::new())
        .build()
        .unwrap();
    let container =
        CompositeVm::<Tracked>::with_services("container", hub.clone(), NullDispatcher::new());
    container.add(child.clone()).unwrap();

    assert!(matches!(
        child.own_member(&container),
        Err(VmxError::OwnershipCycle)
    ));

    drop(child);
    drop(container);
    assert!(
        dropped.load(Ordering::SeqCst),
        "the refused member cycle leaked the child"
    );
}
