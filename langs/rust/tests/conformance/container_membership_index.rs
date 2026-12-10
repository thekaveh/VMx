//! #2503 — a `CompositeVm` and a `GroupVm` answer membership from an identity
//! index that every write updates under the membership gate. These tests drive
//! each mutation through the public API and check that the membership answers
//! agree with the children held. They also check that the membership checks
//! and the construct walk copy no more child handles than they need.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use vmx::{
    ComponentVm, CompositeVm, ConstructionStatus, GroupVm, MessageHub, NullDispatcher,
    ParentHandle, VmNode, VmxError, VmxResult,
};

const SMALL: usize = 10;
const LARGE: usize = 1_000;

fn child(name: &str) -> ComponentVm {
    ComponentVm::with_services(name, MessageHub::new(), NullDispatcher::new())
}

/// A child that counts its `Clone` calls on a counter that one test's children
/// share, so tests running in parallel do not interfere.
struct Counted {
    vm: ComponentVm,
    clones: Arc<AtomicUsize>,
}

impl Counted {
    fn new(name: &str, clones: &Arc<AtomicUsize>) -> Self {
        Self {
            vm: child(name),
            clones: Arc::clone(clones),
        }
    }
}

impl Clone for Counted {
    fn clone(&self) -> Self {
        self.clones.fetch_add(1, Ordering::SeqCst);
        Self {
            vm: self.vm.clone(),
            clones: Arc::clone(&self.clones),
        }
    }
}

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        VmNode::id(&self.vm) == VmNode::id(&other.vm)
    }
}

/// Delegates every node method to the wrapped child, as the delegating node of
/// `hub_collection_changes.rs` does.
impl VmNode for Counted {
    fn id(&self) -> usize {
        VmNode::id(&self.vm)
    }

    fn construct(&self) -> VmxResult<()> {
        VmNode::construct(&self.vm)
    }

    fn destruct(&self) -> VmxResult<()> {
        VmNode::destruct(&self.vm)
    }

    fn dispose(&self) -> VmxResult<()> {
        VmNode::dispose(&self.vm)
    }

    fn status(&self) -> ConstructionStatus {
        VmNode::status(&self.vm)
    }

    fn set_parent_id(&self, parent_id: Option<usize>) {
        VmNode::set_parent_id(&self.vm, parent_id);
    }

    fn parent_id(&self) -> Option<usize> {
        VmNode::parent_id(&self.vm)
    }

    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        VmNode::set_parent_handle(&self.vm, parent);
    }

    fn parent_handle(&self) -> Option<ParentHandle> {
        VmNode::parent_handle(&self.vm)
    }
}

/// Builds a composite of `size` counted children, in order, and returns both.
fn composite_of(size: usize, clones: &Arc<AtomicUsize>) -> (CompositeVm<Counted>, Vec<Counted>) {
    let composite = CompositeVm::<Counted>::new("composite");
    let members: Vec<Counted> = (0..size)
        .map(|index| Counted::new(&format!("child-{index}"), clones))
        .collect();
    for member in &members {
        composite.add(member.clone()).unwrap();
    }
    (composite, members)
}

/// Clones of the children during one `add` into a composite of `size` children.
fn clones_of_add(size: usize) -> usize {
    let clones = Arc::new(AtomicUsize::new(0));
    let (composite, _members) = composite_of(size, &clones);
    let probe = Counted::new("probe", &clones);
    clones.store(0, Ordering::SeqCst);
    composite.add(probe).unwrap();
    clones.load(Ordering::SeqCst)
}

/// Clones of the children during one `set_current(Some(..))` in a constructed
/// composite of `size` children.
fn clones_of_set_current(size: usize) -> usize {
    let clones = Arc::new(AtomicUsize::new(0));
    let (composite, members) = composite_of(size, &clones);
    composite.construct().unwrap();
    let target = members[size / 2].clone();
    clones.store(0, Ordering::SeqCst);
    composite.set_current(Some(target)).unwrap();
    clones.load(Ordering::SeqCst)
}

/// Clones of the children during one `remove(&child)` from a composite of
/// `size` children.
fn clones_of_remove(size: usize) -> usize {
    let clones = Arc::new(AtomicUsize::new(0));
    let (composite, members) = composite_of(size, &clones);
    let target = members[size / 2].clone();
    clones.store(0, Ordering::SeqCst);
    composite.remove(&target).unwrap();
    clones.load(Ordering::SeqCst)
}

/// Clones of the children during the construct walk of `size` children.
fn clones_of_construct(size: usize) -> usize {
    let clones = Arc::new(AtomicUsize::new(0));
    let (composite, _members) = composite_of(size, &clones);
    clones.store(0, Ordering::SeqCst);
    composite.construct().unwrap();
    clones.load(Ordering::SeqCst)
}

#[test]
fn membership_checks_clone_the_same_handles_at_every_size() {
    assert_eq!(clones_of_add(SMALL), clones_of_add(LARGE), "add");
    assert_eq!(
        clones_of_set_current(SMALL),
        clones_of_set_current(LARGE),
        "set_current"
    );
    assert_eq!(clones_of_remove(SMALL), clones_of_remove(LARGE), "remove");
}

#[test]
fn construct_walk_clones_grow_linearly_with_the_child_count() {
    let at_1000 = clones_of_construct(1_000);
    let at_2000 = clones_of_construct(2_000);
    assert!(
        at_2000 * 10 <= at_1000 * 22,
        "construct clones {at_2000} at 2000 children against {at_1000} at 1000"
    );
}

/// Checks what `composite` holds: each member is refused as a duplicate and
/// `Current` accepts it, and each outsider is refused by `Current`.
fn assert_composite_holds(
    composite: &CompositeVm<ComponentVm>,
    members: &[&ComponentVm],
    outsiders: &[&ComponentVm],
) {
    assert_eq!(composite.len(), members.len());
    for &member in members {
        assert_eq!(composite.add(member.clone()), Err(VmxError::DuplicateChild));
        composite.set_current(Some(member.clone())).unwrap();
        assert_eq!(composite.current(), Some(member.clone()));
    }
    for &outsider in outsiders {
        assert_eq!(
            composite.set_current(Some(outsider.clone())),
            Err(VmxError::NonChild)
        );
    }
    assert_eq!(
        composite.len(),
        members.len(),
        "a refused add or selection changes nothing"
    );
}

/// Checks what `group` holds: each member is refused as a duplicate.
fn assert_group_holds(group: &GroupVm<ComponentVm>, members: &[&ComponentVm]) {
    assert_eq!(group.len(), members.len());
    for &member in members {
        assert_eq!(group.add(member.clone()), Err(VmxError::DuplicateChild));
    }
    assert_eq!(group.len(), members.len(), "a refused add changes nothing");
}

/// A child whose first construct is refused while `refuse` is set.
fn refusing_child(name: &str, refuse: &Arc<AtomicBool>) -> ComponentVm {
    let vm = child(name);
    let refuse = Arc::clone(refuse);
    vm.on_construct(move || {
        if refuse.load(Ordering::SeqCst) {
            Err(VmxError::Other("refused".to_string()))
        } else {
            Ok(())
        }
    });
    vm
}

#[test]
fn composite_membership_follows_every_mutation() {
    let composite = CompositeVm::<ComponentVm>::new("composite");
    composite.construct().unwrap();
    composite.set_auto_construct_on_add(true);
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(child);

    composite.add(a.clone()).unwrap();
    composite.add(b.clone()).unwrap();
    composite.add(c.clone()).unwrap();
    assert_composite_holds(&composite, &[&a, &b, &c], &[&d, &e]);

    // insert
    composite.insert(0, d.clone()).unwrap();
    assert_composite_holds(&composite, &[&d, &a, &b, &c], &[&e]);

    // replace: `a` leaves and can be added again
    assert_eq!(composite.replace(1, e.clone()).unwrap(), a);
    assert_composite_holds(&composite, &[&d, &e, &b, &c], &[&a]);
    composite.add(a.clone()).unwrap();
    assert_composite_holds(&composite, &[&d, &e, &b, &c, &a], &[]);

    // remove: `b` leaves and can be added again
    composite.remove(&b).unwrap();
    assert_composite_holds(&composite, &[&d, &e, &c, &a], &[&b]);
    composite.add(b.clone()).unwrap();
    assert_composite_holds(&composite, &[&d, &e, &c, &a, &b], &[]);

    // remove_at: `d` leaves and can be added again
    assert_eq!(composite.remove_at(0).unwrap(), d);
    assert_composite_holds(&composite, &[&e, &c, &a, &b], &[&d]);
    composite.add(d.clone()).unwrap();
    assert_composite_holds(&composite, &[&e, &c, &a, &b, &d], &[]);

    // move: the order changes and the members do not
    composite.move_item(0, 4).unwrap();
    assert_composite_holds(&composite, &[&c, &a, &b, &d, &e], &[]);

    // transfer out and back
    let other = CompositeVm::<ComponentVm>::new("other");
    other.construct().unwrap();
    other.set_auto_construct_on_add(true);
    other.add(c.clone()).unwrap();
    assert_composite_holds(&composite, &[&a, &b, &d, &e], &[&c]);
    assert_composite_holds(&other, &[&c], &[&a]);
    composite.add(c.clone()).unwrap();
    assert_composite_holds(&composite, &[&a, &b, &c, &d, &e], &[]);
    assert_composite_holds(&other, &[], &[&c]);

    // a failed add rolls back, and a retry after the failure succeeds
    let refuse = Arc::new(AtomicBool::new(true));
    let f = refusing_child("f", &refuse);
    assert!(composite.add(f.clone()).is_err());
    assert_composite_holds(&composite, &[&a, &b, &c, &d, &e], &[&f]);
    refuse.store(false, Ordering::SeqCst);
    composite.add(f.clone()).unwrap();
    assert_composite_holds(&composite, &[&a, &b, &c, &d, &e, &f], &[]);

    // clear: every member leaves and can be added again
    composite.clear().unwrap();
    assert_composite_holds(&composite, &[], &[&a, &b, &c, &d, &e, &f]);
    for member in [&a, &b, &c, &d, &e, &f] {
        composite.add(member.clone()).unwrap();
    }
    assert_composite_holds(&composite, &[&a, &b, &c, &d, &e, &f], &[]);
}

#[test]
fn group_membership_follows_every_mutation() {
    let group = GroupVm::<ComponentVm>::new("group");
    group.construct().unwrap();
    group.set_auto_construct_on_add(true);
    let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(child);

    group.add(a.clone()).unwrap();
    group.add(b.clone()).unwrap();
    group.add(c.clone()).unwrap();
    assert_group_holds(&group, &[&a, &b, &c]);

    // insert
    group.insert(0, d.clone()).unwrap();
    assert_group_holds(&group, &[&d, &a, &b, &c]);

    // replace: `a` leaves and can be added again
    assert_eq!(group.replace(1, e.clone()).unwrap(), a);
    assert_group_holds(&group, &[&d, &e, &b, &c]);
    group.add(a.clone()).unwrap();
    assert_group_holds(&group, &[&d, &e, &b, &c, &a]);

    // remove: `b` leaves and can be added again
    group.remove(&b).unwrap();
    assert_group_holds(&group, &[&d, &e, &c, &a]);
    group.add(b.clone()).unwrap();
    assert_group_holds(&group, &[&d, &e, &c, &a, &b]);

    // remove_at: `d` leaves and can be added again
    assert_eq!(group.remove_at(0).unwrap(), d);
    assert_group_holds(&group, &[&e, &c, &a, &b]);
    group.add(d.clone()).unwrap();
    assert_group_holds(&group, &[&e, &c, &a, &b, &d]);

    // move: the order changes and the members do not
    group.move_item(0, 4).unwrap();
    assert_group_holds(&group, &[&c, &a, &b, &d, &e]);

    // transfer out and back
    let other = GroupVm::<ComponentVm>::new("other");
    other.construct().unwrap();
    other.set_auto_construct_on_add(true);
    other.add(c.clone()).unwrap();
    assert_group_holds(&group, &[&a, &b, &d, &e]);
    assert_group_holds(&other, &[&c]);
    group.add(c.clone()).unwrap();
    assert_group_holds(&group, &[&a, &b, &c, &d, &e]);
    assert_group_holds(&other, &[]);

    // a failed add rolls back, and a retry after the failure succeeds
    let refuse = Arc::new(AtomicBool::new(true));
    let f = refusing_child("f", &refuse);
    assert!(group.add(f.clone()).is_err());
    assert_group_holds(&group, &[&a, &b, &c, &d, &e]);
    refuse.store(false, Ordering::SeqCst);
    group.add(f.clone()).unwrap();
    assert_group_holds(&group, &[&a, &b, &c, &d, &e, &f]);

    // clear: every member leaves and can be added again
    group.clear().unwrap();
    assert_group_holds(&group, &[]);
    for member in [&a, &b, &c, &d, &e, &f] {
        group.add(member.clone()).unwrap();
    }
    assert_group_holds(&group, &[&a, &b, &c, &d, &e, &f]);
}

#[test]
fn population_members_match_the_index_in_both_containers() {
    let (a, b) = (child("pa"), child("pb"));
    let children = vec![a.clone(), b.clone()];
    let composite = CompositeVm::<ComponentVm>::builder()
        .name("populated")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(move || children.clone())
        .build()
        .unwrap();
    composite.construct().unwrap();
    composite.set_auto_construct_on_add(true);
    let outsider = child("outsider");
    assert_composite_holds(&composite, &[&a, &b], &[&outsider]);
    composite.remove(&a).unwrap();
    assert_composite_holds(&composite, &[&b], &[&a]);
    composite.add(a.clone()).unwrap();
    assert_composite_holds(&composite, &[&a, &b], &[]);

    let (x, y) = (child("gx"), child("gy"));
    let members = vec![x.clone(), y.clone()];
    let group = GroupVm::<ComponentVm>::builder()
        .name("populated-group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(move || members.clone())
        .build()
        .unwrap();
    group.construct().unwrap();
    group.set_auto_construct_on_add(true);
    assert_group_holds(&group, &[&x, &y]);
    group.remove(&x).unwrap();
    assert_group_holds(&group, &[&y]);
    group.add(x.clone()).unwrap();
    assert_group_holds(&group, &[&x, &y]);
}
