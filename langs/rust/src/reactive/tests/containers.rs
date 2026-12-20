//! The container parts of activation (R4.1 step 2, R4.2 c and d): composite,
//! group, aggregate and hierarchical children. Each child registers a
//! computed that logs its name at each evaluation, so the log counts the
//! baselines.

use super::support::{serial, Log};
use crate::reactive::activate;
use crate::{
    AggregateVm1, AggregateVm2, ComponentVm, CompositeVm, ConstructionStatus, GroupVm,
    HierarchicalVm, ManualDispatcher, Message, MessageHub, MissingParentPolicy, ModeledCompositeVm,
    NullDispatcher, ParentHandle, VmNode, VmxResult,
};

/// A view-model on `hub` with a computed that logs `name`.
fn counted_on(name: &'static str, hub: &MessageHub, log: &Log) -> ComponentVm {
    let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
    vm.reactive()
        .computed("value", with!(log => move || log.push(name)))
        .unwrap();
    vm
}

fn counted(name: &'static str, log: &Log) -> ComponentVm {
    counted_on(name, &MessageHub::new(), log)
}

/// A child that reports Constructed without constructing its view-model, so
/// that no construct of its own activates it: only its container can. It
/// forwards its id and its parent link, as a wrapper does.
#[derive(Clone)]
struct Settled(ComponentVm);

impl PartialEq for Settled {
    fn eq(&self, other: &Self) -> bool {
        self.0.id() == other.0.id()
    }
}

impl VmNode for Settled {
    fn id(&self) -> usize {
        self.0.id()
    }
    fn construct(&self) -> VmxResult<()> {
        Ok(())
    }
    fn destruct(&self) -> VmxResult<()> {
        Ok(())
    }
    fn dispose(&self) -> VmxResult<()> {
        self.0.dispose()
    }
    fn status(&self) -> ConstructionStatus {
        ConstructionStatus::Constructed
    }
    fn set_parent_id(&self, parent_id: Option<usize>) {
        VmNode::set_parent_id(&self.0, parent_id);
    }
    fn parent_id(&self) -> Option<usize> {
        VmNode::parent_id(&self.0)
    }
    fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        VmNode::set_parent_handle(&self.0, parent);
    }
    fn parent_handle(&self) -> Option<ParentHandle> {
        VmNode::parent_handle(&self.0)
    }
}

fn settled(name: &'static str, log: &Log) -> Settled {
    Settled(counted(name, log))
}

/// Whether none of `children` constructed its view-model.
fn none_constructed(children: &[Settled]) -> bool {
    children
        .iter()
        .all(|child| child.0.status() == ConstructionStatus::Destructed)
}

/// A hierarchical node with model `key` and a computed that logs `name`.
fn counted_node(name: &'static str, key: i32, log: &Log) -> HierarchicalVm<i32> {
    let node = HierarchicalVm::new(name, key);
    node.reactive()
        .computed("value", with!(log => move || log.push(name)))
        .unwrap();
    node
}

#[test]
fn add_insert_and_replace_on_an_activated_composite_or_group_activate_the_child() {
    // R4.2 c (prototype: activation)
    let _serial = serial();
    let log = Log::new();
    let composite = CompositeVm::<ComponentVm>::new("composite");
    composite.add(counted("early", &log)).unwrap();
    assert!(log.take().is_empty());
    activate(&composite);
    log.take();
    composite.add(counted("added", &log)).unwrap();
    composite.insert(0, counted("inserted", &log)).unwrap();
    composite.replace(0, counted("replacing", &log)).unwrap();
    assert_eq!(log.take(), ["added", "inserted", "replacing"]);

    let group = GroupVm::<ComponentVm>::new("group");
    group.add(counted("early", &log)).unwrap();
    assert!(log.take().is_empty());
    activate(&group);
    log.take();
    group.add(counted("added", &log)).unwrap();
    group.insert(0, counted("inserted", &log)).unwrap();
    group.replace(0, counted("replacing", &log)).unwrap();
    assert_eq!(log.take(), ["added", "inserted", "replacing"]);
}

#[test]
fn the_cascade_activates_container_children_in_container_order_depth_first() {
    // R4.1 step 2, R4.2 d
    let _serial = serial();
    let log = Log::new();
    let outer = CompositeVm::<CompositeVm<ComponentVm>>::new("outer");
    for (inner_name, children) in [("inner1", &["a", "b"][..]), ("inner2", &["c"])] {
        let inner = CompositeVm::<ComponentVm>::new(inner_name);
        inner
            .reactive()
            .computed(inner_name, with!(log => move || log.push(inner_name)))
            .unwrap();
        for child in children {
            inner.add(counted(child, &log)).unwrap();
        }
        outer.add(inner).unwrap();
    }
    let group = GroupVm::<ComponentVm>::new("group");
    group.add(counted("g1", &log)).unwrap();
    group.add(counted("g2", &log)).unwrap();
    assert!(log.take().is_empty());

    activate(&outer);
    assert_eq!(log.take(), ["a", "b", "inner1", "c", "inner2"]);
    activate(&group);
    assert_eq!(log.take(), ["g1", "g2"]);
}

#[test]
fn every_child_that_a_population_attaches_is_activated_once() {
    // R4.2 c: `children` of the composite and group builders, and
    // `children_models` of the modeled composite. The children report
    // Constructed, so the population constructs none of them.
    let _serial = serial();
    let log = Log::new();
    let composite = CompositeVm::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(log => move || vec![settled("c1", &log), settled("c2", &log)]))
        .build()
        .unwrap();
    composite.construct().unwrap();
    assert_eq!(log.take(), ["c1", "c2"]);
    assert!(none_constructed(&composite.items()));

    let group = GroupVm::builder()
        .name("group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(log => move || vec![settled("g1", &log), settled("g2", &log)]))
        .build()
        .unwrap();
    group.construct().unwrap();
    assert_eq!(log.take(), ["g1", "g2"]);
    assert!(none_constructed(&group.items()));

    let modeled = ModeledCompositeVm::<i32, Settled, NullDispatcher>::builder()
        .name("modeled")
        .services(MessageHub::new(), NullDispatcher::new())
        .children_models(|| vec![1, 2])
        .child_model_to_child_view_model(with!(log => move |model| {
            settled(if model == 1 { "m1" } else { "m2" }, &log)
        }))
        .build()
        .unwrap();
    modeled.construct().unwrap();
    assert_eq!(log.take(), ["m1", "m2"]);
    assert!(none_constructed(&modeled.items()));
}

/// A background child on `manual` with a computed that logs `name`.
fn background_child(
    name: &'static str,
    manual: &ManualDispatcher,
    log: &Log,
) -> ComponentVm<(), ManualDispatcher> {
    let child: ComponentVm<(), ManualDispatcher> = ComponentVm::builder()
        .name(name)
        .services(MessageHub::new(), manual.clone())
        .background(true)
        .build()
        .unwrap();
    child
        .reactive()
        .computed("value", with!(log => move || log.push(name)))
        .unwrap();
    child
}

#[test]
fn a_population_is_activated_when_it_commits_before_a_background_child_runs_its_hook() {
    // R4.2 c: the population attaches after the container's activation, so
    // the cascade does not reach it.
    let _serial = serial();
    let manual = ManualDispatcher::new();
    let log = Log::new();
    let child = background_child("child", &manual, &log);
    let composite = CompositeVm::builder()
        .name("composite")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(child => move || vec![child.clone()]))
        .build()
        .unwrap();
    composite.construct().unwrap();
    assert!(manual.background_queued_len() > 0);
    assert_eq!(log.take(), ["child"]);

    let member = background_child("member", &manual, &log);
    let group = GroupVm::builder()
        .name("group")
        .services(MessageHub::new(), NullDispatcher::new())
        .children(with!(member => move || vec![member.clone()]))
        .build()
        .unwrap();
    group.construct().unwrap();
    assert_eq!(log.take(), ["member"]);
    manual.drain();
    assert!(log.take().is_empty());
}

#[test]
fn an_activated_aggregate_activates_its_slots() {
    // R4.1 step 2 (slots filled at creation), R4.2 c (slots that construct
    // fills, activated before their own construct)
    let _serial = serial();
    let log = Log::new();
    let eager = AggregateVm2::new("eager", counted("a", &log), counted("b", &log));
    activate(&eager);
    assert_eq!(log.take(), ["a", "b"]);

    let hub = MessageHub::new();
    let lazy = AggregateVm1::builder()
        .name("lazy")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(with!(log, hub => move || counted_on("slot", &hub, &log)))
        .build()
        .unwrap();
    let _status = hub.subscribe(with!(log => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if &*message.sender_name == "slot" {
                log.push(format!("status:{:?}", message.status));
            }
        }
    }));
    lazy.construct().unwrap();
    assert_eq!(
        log.take(),
        ["slot", "status:Constructing", "status:Constructed"]
    );
}

#[test]
fn a_hierarchical_child_added_reparented_or_attached_under_an_activated_node_is_activated() {
    // R4.2 c
    let _serial = serial();
    let log = Log::new();
    let root = HierarchicalVm::new("root", 0);
    activate(&root);
    root.add_child(counted_node("added", 1, &log)).unwrap();
    assert_eq!(log.take(), ["added"]);

    let other = HierarchicalVm::new("other", 10);
    let moved = counted_node("moved", 2, &log);
    other.add_child(moved.clone()).unwrap();
    assert!(log.take().is_empty());
    root.reparent_child(&moved).unwrap();
    assert_eq!(log.take(), ["moved"]);

    // The nested item's parent is the other item of the batch. No item is
    // constructed, so only the attach activates them.
    let batch = [
        counted_node("batched", 3, &log),
        counted_node("nested", 5, &log),
    ];
    let result = root.attach_many(
        batch.to_vec(),
        |item| Ok(item.model()),
        |item| Ok((item.model() == 5).then_some(3)),
        MissingParentPolicy::Reject,
    );
    assert_eq!(result.added.len(), 2);
    assert!(batch[1].parent() == Some(batch[0].clone()));
    assert_eq!(log.take(), ["batched", "nested"]);
    assert!(batch
        .iter()
        .all(|item| item.status() == ConstructionStatus::Destructed));
}

#[test]
fn the_hierarchical_cascade_activates_each_node_after_its_children_without_recursion() {
    // R4.1 step 2, ADR-0247 D3
    let _serial = serial();
    let log = Log::new();
    let root = counted_node("r", 0, &log);
    let a = counted_node("a", 1, &log);
    root.add_child(a.clone()).unwrap();
    a.add_child(counted_node("a1", 2, &log)).unwrap();
    a.add_child(counted_node("a2", 3, &log)).unwrap();
    root.add_child(counted_node("b", 4, &log)).unwrap();
    assert!(log.take().is_empty());
    activate(&root);
    assert_eq!(log.take(), ["a1", "a2", "a", "b", "r"]);

    // A chain deeper than a thread's stack could hold one frame per level.
    let top = HierarchicalVm::new("top", 0);
    let mut bottom = top.clone();
    for key in 1..10_000 {
        let next = HierarchicalVm::new("link", key);
        bottom.add_child(next.clone()).unwrap();
        bottom = next;
    }
    bottom.add_child(counted_node("deepest", -1, &log)).unwrap();
    activate(&top);
    assert_eq!(log.take(), ["deepest"]);
}

#[test]
fn a_hierarchical_child_is_activated_when_it_materializes_under_an_activated_node() {
    // R4.2 c, R4.1 step 2: the cascade reaches only materialized children.
    let _serial = serial();
    let log = Log::new();
    let tree = |name: &'static str| {
        HierarchicalVm::with_children_factory(
            "root",
            0,
            with!(log => move |_| vec![counted_node(name, 1, &log)]),
            false,
            MessageHub::new(),
        )
    };
    let lazy = tree("lazy");
    activate(&lazy);
    assert!(log.take().is_empty());
    assert_eq!(lazy.children().len(), 1);
    assert_eq!(log.take(), ["lazy"]);

    let early = tree("early");
    assert_eq!(early.children().len(), 1);
    assert!(log.take().is_empty());
    activate(&early);
    assert_eq!(log.take(), ["early"]);
}
