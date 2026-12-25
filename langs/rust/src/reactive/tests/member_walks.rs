//! Walks visit registered members (R11.6): the prototype's walk cases of
//! `members`, and the draft walk entry of the proposal (§5.2).

use std::thread;

use super::support::{serial, Log};
use crate::{
    find, walk, walk_expanded, AggregateVm1, ComponentVm, CompositeVm, ExpandableState,
    HierarchicalVm, MessageHub, NullDispatcher, TreeNode, TreeNodeRef, VmNode, VmxResult,
};

fn ids(nodes: &[TreeNodeRef]) -> Vec<usize> {
    nodes.iter().map(TreeNodeRef::id).collect()
}

#[test]
fn walk_visits_the_children_then_the_members_depth_first() {
    // R11.6: a container C with the child X, the member M1, and M1's member
    // M2 yields C, X, M1, M2.
    let _serial = serial();
    let container = CompositeVm::new("container");
    let child = ComponentVm::new("child");
    container.add(child.clone()).unwrap();
    let first = ComponentVm::new("first");
    let nested = ComponentVm::new("nested");
    container.reactive().member(&first).unwrap();
    first.reactive().member(&nested).unwrap();
    assert_eq!(
        ids(&walk(&container).unwrap()),
        [container.id(), child.id(), first.id(), nested.id()]
    );
}

#[test]
fn an_aggregate_yields_its_slots_then_its_members() {
    let _serial = serial();
    let aggregate = AggregateVm1::builder()
        .name("aggregate")
        .services(MessageHub::new(), NullDispatcher::new())
        .component_1(|| ComponentVm::new("slot"))
        .build()
        .unwrap();
    aggregate.construct().unwrap();
    let slot = aggregate.component_1().unwrap();
    let other = ComponentVm::new("other");
    aggregate.reactive().member(&other).unwrap();
    assert_eq!(other.status(), crate::ConstructionStatus::Constructed);
    assert_eq!(
        ids(&walk(&aggregate).unwrap()),
        [aggregate.id(), slot.id(), other.id()]
    );
}

/// A wrapper view-model whose own child hook yields its first member.
#[derive(Clone)]
struct Item {
    vm: ComponentVm,
    left: ComponentVm,
}

crate::delegate_vm_node!(Item => vm);

impl TreeNode for Item {
    fn try_children_nodes(&self) -> VmxResult<Vec<TreeNodeRef>> {
        Ok(vec![TreeNodeRef::new(self.left.clone())])
    }
}

#[test]
fn a_member_that_the_child_hook_yields_is_visited_once() {
    let _serial = serial();
    let item = Item {
        vm: ComponentVm::new("item"),
        left: ComponentVm::new("left"),
    };
    let right = ComponentVm::new("right");
    item.vm.reactive().member(&item.left).unwrap();
    item.vm.reactive().member(&right).unwrap();
    assert_eq!(
        ids(&walk(&item).unwrap()),
        [item.id(), item.left.id(), right.id()]
    );
}

#[test]
fn the_child_accessor_lists_the_members_that_the_walks_visit() {
    // R11.6: the walks read children and members through
    // `TreeNodeRef::try_children_nodes` (spec/13 §2.1, ADR-0464).
    let _serial = serial();
    let item = Item {
        vm: ComponentVm::new("item"),
        left: ComponentVm::new("left"),
    };
    let right = ComponentVm::new("right");
    let nested = ComponentVm::new("nested");
    item.vm.reactive().member(&item.left).unwrap();
    item.vm.reactive().member(&right).unwrap();
    right.reactive().member(&nested).unwrap();
    let children = |node: TreeNodeRef| ids(&node.try_children_nodes().unwrap());
    assert_eq!(
        children(TreeNodeRef::new(item.clone())),
        [item.left.id(), right.id()]
    );
    assert_eq!(children(TreeNodeRef::new(right.clone())), [nested.id()]);
    assert_eq!(
        ids(&walk(&item).unwrap()),
        [item.id(), item.left.id(), right.id(), nested.id()]
    );
}

#[test]
fn walk_expanded_yields_a_collapsed_node_alone() {
    // R11.6: neither the children nor the members of a collapsed node.
    let _serial = serial();
    let root = HierarchicalVm::new("root", 0);
    let child = HierarchicalVm::new("child", 1);
    root.add_child(child.clone()).unwrap();
    let member = ComponentVm::new("member");
    root.reactive().member(&member).unwrap();
    let expansion = ExpandableState::new();
    root.compose_expansion(expansion.clone()).unwrap();
    assert_eq!(ids(&walk_expanded(&root).unwrap()), [root.id()]);
    expansion.expand();
    assert_eq!(
        ids(&walk_expanded(&root).unwrap()),
        [root.id(), child.id(), member.id()]
    );
}

#[test]
fn find_stops_at_the_first_member_that_matches() {
    // R11.6: `find` returns M1 and does not visit M2.
    let _serial = serial();
    let container = CompositeVm::new("container");
    let child = ComponentVm::new("child");
    container.add(child.clone()).unwrap();
    let first = ComponentVm::new("first");
    let nested = ComponentVm::new("nested");
    container.reactive().member(&first).unwrap();
    first.reactive().member(&nested).unwrap();
    let visited = Log::<usize>::default();
    let found = find(&container, |node| {
        visited.push(node.id());
        node.id() == first.id()
    })
    .unwrap();
    assert_eq!(found.map(|node| node.id()), Some(first.id()));
    assert_eq!(visited.take(), [container.id(), child.id(), first.id()]);
}

#[test]
fn a_deep_member_chain_walks_on_a_small_stack() {
    // R11.6 on the explicit stack of #1912: 10,000 nested members, walked
    // on a 512 KiB stack.
    let _serial = serial();
    const LEVELS: usize = 10_000;
    let nodes: Vec<ComponentVm> = (0..LEVELS)
        .map(|level| ComponentVm::new(format!("m{level}")))
        .collect();
    // Bottom-up, so each owner has no owner of its own yet and the cycle
    // check stops at once.
    for pair in nodes.windows(2).rev() {
        pair[0].reactive().member(&pair[1]).unwrap();
    }
    let root = nodes[0].clone();
    let last = nodes[LEVELS - 1].id();
    let walked = thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let walked = walk(&root).unwrap();
            let found = find(&root, |node| node.id() == last).unwrap();
            (walked.len(), found.map(|node| node.id()))
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(walked, (LEVELS, Some(last)));
    // The handles drop in order, so no member list drops the next level.
    drop(nodes);
}
