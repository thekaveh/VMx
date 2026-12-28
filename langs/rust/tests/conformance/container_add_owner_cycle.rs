//! A container add refuses an owner that sits under its member (spec/02 §7.1,
//! ADR-0510).
//!
//! The owner registers the composite `member`, the composite `inner` is added
//! to `member`, and adding the owner to `inner` would close an owner cycle. The
//! add returns `VmxError::OwnershipCycle` before it changes anything.

use vmx::{ComponentVm, CompositeVm, MessageHub, NullDispatcher, VmxError};

fn leaf(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// LIFE-027 — the add of an owner under its member is refused, and the owner
/// is in no container afterward.
#[test]
fn container_add_refuses_an_owner_under_its_member() {
    let hub = MessageHub::new();
    let owner = leaf("owner", &hub);
    let member = CompositeVm::<CompositeVm<ComponentVm>>::with_services(
        "member",
        hub.clone(),
        NullDispatcher::new(),
    );
    owner.own_member(&member).unwrap();
    let inner =
        CompositeVm::<ComponentVm>::with_services("inner", hub.clone(), NullDispatcher::new());
    member.add(inner.clone()).unwrap();

    assert!(matches!(
        inner.add(owner.clone()),
        Err(VmxError::OwnershipCycle)
    ));

    assert_eq!(inner.len(), 0);
    assert_eq!(member.len(), 1);
}
