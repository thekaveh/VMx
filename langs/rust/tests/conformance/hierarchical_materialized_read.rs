//! The materialized-tree reads of a hierarchical node: the check
//! `is_children_materialized()` and the subtree read `materialized_subtree()`
//! (spec/18 §4.1, ADR-0337). Neither read calls a children factory.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use vmx::{ConstructionStatus, HierarchicalVm, MessageHub};

type Node = HierarchicalVm<String>;

/// A lazy leaf with no children factory output.
fn node(hub: &MessageHub, name: &str) -> Node {
    HierarchicalVm::with_children_factory(
        name,
        name.to_string(),
        |_| Vec::new(),
        false,
        hub.clone(),
    )
}

/// A lazy node whose children factory counts its calls and returns `children`.
fn counting_node(hub: &MessageHub, name: &str, children: Vec<Node>) -> (Node, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let node = HierarchicalVm::with_children_factory(
        name,
        name.to_string(),
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            children.clone()
        },
        false,
        hub.clone(),
    );
    (node, calls)
}

fn model_names(nodes: &[Node]) -> Vec<String> {
    nodes.iter().map(Node::model).collect()
}

/// Builds r -> [a, b], a -> [aa, ab], with `a` materialized and `b` not.
/// Returns the nodes and the factory count of `b`.
fn loaded_tree(hub: &MessageHub) -> (Node, Node, Node, Node, Node, Arc<AtomicUsize>) {
    let aa = node(hub, "aa");
    let ab = node(hub, "ab");
    let (a, _) = counting_node(hub, "a", vec![aa.clone(), ab.clone()]);
    let (b, b_calls) = counting_node(hub, "b", Vec::new());
    let (r, _) = counting_node(hub, "r", vec![a.clone(), b.clone()]);
    r.children();
    a.children();
    (r, a, b, aa, ab, b_calls)
}

/// HIER-050 — A lazy node reports no child cache, and its factory is not
/// called by the check. After a `children` read it reports a child cache and
/// the factory has run once.
#[test]
fn lazy_node_reports_its_child_cache_after_a_children_read() {
    let hub = MessageHub::new();
    let child = node(&hub, "child");
    let (lazy, calls) = counting_node(&hub, "lazy", vec![child]);

    assert!(!lazy.is_children_materialized());
    assert!(!lazy.is_children_materialized());
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    assert_eq!(lazy.children().len(), 1);
    assert!(lazy.is_children_materialized());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// HIER-050 — `invalidate_children` drops the child cache, so the check
/// reports false again.
#[test]
fn invalidate_children_clears_the_child_cache_report() {
    let hub = MessageHub::new();
    let child = node(&hub, "child");
    let (lazy, _) = counting_node(&hub, "lazy", vec![child]);
    lazy.children();
    assert!(lazy.is_children_materialized());

    lazy.invalidate_children();

    assert!(!lazy.is_children_materialized());
}

/// HIER-050 — An eager node reports a child cache after `construct`.
#[test]
fn eager_node_reports_its_child_cache_after_construct() {
    let hub = MessageHub::new();
    let child = node(&hub, "child");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let eager = HierarchicalVm::with_children_factory(
        "eager",
        "eager".to_string(),
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            vec![child.clone()]
        },
        true,
        hub.clone(),
    );
    assert!(!eager.is_children_materialized());

    eager.construct().unwrap();

    assert!(eager.is_children_materialized());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// HIER-050 — A hydration that the factory output rejects, for a duplicate
/// child, leaves the node without a child cache, and a later read calls the
/// factory again.
#[test]
fn rejected_hydration_leaves_no_child_cache() {
    let hub = MessageHub::new();
    let dup = node(&hub, "dup");
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let bad = HierarchicalVm::with_children_factory(
        "bad",
        "bad".to_string(),
        move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
            vec![dup.clone(), dup.clone()]
        },
        false,
        hub.clone(),
    );

    assert!(bad.try_children().is_err());
    assert!(!bad.is_children_materialized());
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    assert!(bad.try_children().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// HIER-051 — `materialized_subtree` returns the node, then its materialized
/// descendants in pre-order. It calls no factory of an unmaterialized node,
/// and it publishes no message.
#[test]
fn materialized_subtree_lists_loaded_nodes_without_loading_more() {
    let hub = MessageHub::new();
    let (r, _, b, _, _, b_calls) = loaded_tree(&hub);
    let recorder = hub.record(1024);

    assert_eq!(
        model_names(&r.materialized_subtree()),
        ["r", "a", "aa", "ab", "b"]
    );
    assert!(!b.is_children_materialized());
    assert!(r.is_children_materialized());

    assert_eq!(b_calls.load(Ordering::SeqCst), 0);
    assert!(recorder.messages().is_empty());
}

/// HIER-051 — After a child cache is invalidated, the subtree read no longer
/// lists its former descendants.
#[test]
fn materialized_subtree_follows_invalidation() {
    let hub = MessageHub::new();
    let (r, a, _, _, _, _) = loaded_tree(&hub);

    a.invalidate_children();

    assert_eq!(model_names(&r.materialized_subtree()), ["r", "a", "b"]);
}

/// HIER-051 — A list returned before a `remove_child` keeps its entries, and
/// a later read reflects the removal.
#[test]
fn returned_subtree_is_a_snapshot_across_remove_child() {
    let hub = MessageHub::new();
    let (r, _, b, _, _, _) = loaded_tree(&hub);
    let before = r.materialized_subtree();

    r.remove_child(&b).unwrap();

    assert_eq!(model_names(&before), ["r", "a", "aa", "ab", "b"]);
    assert_eq!(
        model_names(&r.materialized_subtree()),
        ["r", "a", "aa", "ab"]
    );
}

/// HIER-051 — A disposed root answers both reads, and its disposed
/// descendants stay in the subtree list.
#[test]
fn disposed_root_answers_both_reads() {
    let hub = MessageHub::new();
    let (r, a, _, _, _, _) = loaded_tree(&hub);
    r.dispose().unwrap();
    a.dispose().unwrap();

    assert_eq!(r.status(), ConstructionStatus::Disposed);
    assert!(r.is_children_materialized());
    assert_eq!(
        model_names(&r.materialized_subtree()),
        ["r", "a", "aa", "ab", "b"]
    );
}
