//! Native nodes (R15.1) and state first (R15.2): one test per publication
//! point of the view-model classes, one per view-model type for the lifecycle
//! and selection getters, the model cases of the RTS study (#2131 step 12),
//! and the native commits that an evaluation or a batch makes.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::support::{serial, Log, Names};
use crate::reactive::{activate, list_owner, track_native, Computed, NodeValue, MEMBERSHIP};
use crate::{
    AggregateVm1, AggregateVm2, AggregateVm3, AggregateVm4, AggregateVm5, AggregateVm6,
    AsyncResourceVm, ComponentVm, CompositeVm, ConstructionStatus, ForwardingComponentVm,
    ForwardingCompositeVm, GroupVm, HierarchicalVm, KeyedCompositeVm, KeyedRetention, Message,
    MessageHub, ModeledCompositeVm, NullDispatcher, NullMessageHub, ObservableList,
    ReadonlyComponentVm, TreeNodeRef, VmNode,
};

pub(super) fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// W: an activated view-model `w` on a hub, whose computed `c` runs
/// `evaluate` and counts its runs.
#[derive(Clone)]
pub(super) struct Watch<T> {
    pub(super) w: ComponentVm,
    pub(super) c: Computed<T>,
    runs: Arc<AtomicUsize>,
}

impl<T: NodeValue> Watch<T> {
    pub(super) fn new(hub: &MessageHub, evaluate: impl Fn() -> T + Send + Sync + 'static) -> Self {
        let w = on_hub("w", hub);
        let runs = Arc::new(AtomicUsize::new(0));
        let c = w
            .reactive()
            .computed(
                "c",
                with!(runs => move || {
                    runs.fetch_add(1, Ordering::SeqCst);
                    evaluate()
                }),
            )
            .unwrap();
        activate(&w);
        runs.store(0, Ordering::SeqCst);
        Self { w, c, runs }
    }

    /// The runs since the last call.
    pub(super) fn runs(&self) -> usize {
        self.runs.swap(0, Ordering::SeqCst)
    }
}

/// How often `name` occurs in `names`.
pub(super) fn count(names: &[String], name: &str) -> usize {
    names.iter().filter(|candidate| *candidate == name).count()
}

// ── One test per publication point (the first table of #2131) ───────────────

#[test]
fn a_status_transition_re_evaluates_a_computed_over_status_and_is_constructed() {
    // R15.1, R15.2: every VM, `status` and `is_constructed`; each transition is
    // one write.
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let watch = Watch::new(
        &hub,
        with!(v => move || format!("{:?}/{}", v.status(), v.is_constructed())),
    );
    let names = Names::of(&hub);
    v.construct().unwrap();
    assert_eq!(watch.runs(), 2);
    assert_eq!(count(&names.take(), "w.c"), 2);
    assert_eq!(watch.c.get(), "Constructed/true");

    v.dispose().unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(watch.c.get(), "Disposed/false");
}

/// A composite `list` with one child, and the watch `w` over `read(&list)`.
fn watched_list<T: NodeValue>(
    hub: &MessageHub,
    read: impl Fn(&CompositeVm<ComponentVm>) -> T + Send + Sync + 'static,
) -> (CompositeVm<ComponentVm>, Watch<T>) {
    let list = CompositeVm::with_services("list", hub.clone(), NullDispatcher::new());
    list.add(on_hub("row", hub)).unwrap();
    let watch = Watch::new(hub, with!(list => move || read(&list)));
    (list, watch)
}

/// Logs each status message of `list`, each announcement of `w`, and `tag()`
/// at each announcement of the name `tag` of `list`.
fn log_of_list(
    hub: &MessageHub,
    log: &Log,
    tag: impl Fn() -> String + Send + Sync + 'static,
) -> crate::Subscription {
    hub.subscribe(with!(log => move |message| match message {
        Message::ConstructionStatusChanged(change) if &*change.sender_name == "list" => {
            log.push(format!("{:?}", change.status));
        }
        Message::PropertyChanged(change) if &*change.sender_name == "w" => log.push("w.c"),
        Message::PropertyChanged(change) if change.property_name == "tag" => log.push(tag()),
        _ => {}
    }))
}

#[test]
fn a_computed_read_between_the_commit_step_and_the_publication_agrees_with_the_getter() {
    // R15.2: the commit step of a container writes Constructed before it is
    // published (spec/06 §5.1), and commits `status` and `is_constructed`. An
    // announcement that a start queued inside a drain is flushed in between
    // (R9.8).
    let _serial = serial();
    let hub = MessageHub::new();
    let state =
        |list: &CompositeVm<ComponentVm>| format!("{:?}/{}", list.status(), list.is_constructed());
    let (list, watch) = watched_list(&hub, state);
    let tag = list.reactive().observable("tag", 0).unwrap();
    list.reactive()
        .while_constructed(with!(tag => move || {
            tag.set(1).unwrap();
            None
        }))
        .detach();
    let log = Log::new();
    let computed = watch.c.clone();
    let _order = log_of_list(
        &hub,
        &log,
        with!(list => move || format!("tag {} {}", state(&list), computed.get())),
    );
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", false).unwrap();
    let _construct = hub.subscribe(with!(list => move |message| {
        if matches!(message, Message::PropertyChanged(change) if change.property_name == "go") {
            list.construct().unwrap();
        }
    }));

    go.set(true).unwrap();
    assert_eq!(
        log.take(),
        [
            "Constructing",
            "tag Constructed/true Constructed/true",
            "Constructed",
            "w.c",
            "w.c"
        ]
    );
}

#[test]
fn a_computed_over_is_constructed_of_a_container_is_announced_once_per_construct() {
    // R15.2: the publication settles what the commit step committed, so the
    // announcement follows the status message
    let _serial = serial();
    let hub = MessageHub::new();
    let (list, watch) = watched_list(&hub, CompositeVm::is_constructed);
    let log = Log::new();
    let _order = log_of_list(&hub, &log, String::new);
    list.construct().unwrap();
    assert_eq!(log.take(), ["Constructing", "Constructed", "w.c"]);
    assert_eq!(watch.runs(), 1);
    assert!(watch.c.get());
}

#[test]
fn a_selection_re_evaluates_a_computed_over_is_current() {
    // R15.1, R15.2: every VM, `is_current`.
    let _serial = serial();
    let hub = MessageHub::new();
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    let v = on_hub("v", &hub);
    list.add(v.clone()).unwrap();
    list.construct().unwrap();
    let watch = Watch::new(&hub, with!(v => move || v.is_current()));
    let names = Names::of(&hub);
    list.select_component(&v).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert!(watch.c.get());
}

#[test]
fn a_model_assignment_re_evaluates_a_computed_over_model_and_modeled_hint_once() {
    // R15.1, R15.2: `model` and `modeled_hint` are one write (ADR-0282), for
    // a component, its forwarding decorator and a readonly republish.
    let _serial = serial();
    let hub = MessageHub::new();
    let m = ComponentVm::with_model("m", 1, hub.clone(), NullDispatcher::new())
        .with_model_hint(|model| format!("#{model}"));
    let watch = Watch::new(
        &hub,
        with!(m => move || format!("{}{}", m.model(), m.modeled_hint())),
    );
    let names = Names::of(&hub);
    m.set_model(2);
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(watch.c.get(), "2#2");

    let forwarding = ForwardingComponentVm::new(m.clone());
    assert_eq!(forwarding.replace_model(3), Some(2));
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(watch.c.get(), "3#3");

    let shared = Shared::new(1);
    let readonly =
        ReadonlyComponentVm::new("r", shared.clone(), hub.clone(), NullDispatcher::new());
    let reader = Watch::new(&hub, with!(readonly => move || readonly.model().get()));
    shared.set(5);
    readonly.republish_model();
    assert_eq!(reader.runs(), 1);
    assert_eq!(reader.c.get(), 5);
}

#[test]
fn a_selection_change_re_evaluates_a_computed_over_current() {
    // R15.1, R15.2: `CompositeVm::current`, read through a modeled composite
    // and a forwarding decorator.
    let _serial = serial();
    let hub = MessageHub::new();
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    let a = on_hub("a", &hub);
    list.add(a.clone()).unwrap();
    list.construct().unwrap();
    let forwarding = ForwardingCompositeVm::new(list.clone());
    let watch = Watch::new(
        &hub,
        with!(forwarding => move || forwarding.current().map(|current| current.name())),
    );
    let names = Names::of(&hub);
    list.set_current(Some(a)).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(watch.c.get().as_deref(), Some("a"));
}

#[test]
fn a_membership_change_re_evaluates_a_computed_over_len_get_items_and_is_empty() {
    // R15.1, R15.2: composites and groups; the node commits at the start of
    // the list's delivery (prototype: fix-r1, R15.1 container membership,
    // with `len()` for `count`).
    let _serial = serial();
    let hub = MessageHub::new();
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    let group = GroupVm::<ComponentVm>::with_services("group", hub.clone(), NullDispatcher::new());
    let rows = Watch::new(&hub, with!(list => move || format!("{} rows", list.len())));
    let watch = Watch::new(
        &hub,
        with!(group => move || {
            let first = group.get(0).map(|item| item.name());
            (group.items().len(), group.is_empty(), first)
        }),
    );
    let names = Names::of(&hub);
    list.add(on_hub("row", &hub)).unwrap();
    assert_eq!(rows.runs(), 1);
    assert_eq!(rows.c.get(), "1 rows");
    group.add(on_hub("g", &hub)).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(watch.c.get(), (1, false, Some("g".to_string())));
    assert_eq!(count(&names.take(), "w.c"), 2);
}

#[test]
fn a_structural_change_re_evaluates_a_computed_over_the_tree_getters() {
    // R15.1, R15.2: `HierarchicalVm` children, parent, depth, is_root,
    // is_leaf, is_first, is_last, path; each structural operation is one write.
    let _serial = serial();
    let hub = MessageHub::new();
    let root = HierarchicalVm::with_children_factory("root", 0, |_| Vec::new(), false, hub.clone());
    let first =
        HierarchicalVm::with_children_factory("first", 1, |_| Vec::new(), false, hub.clone());
    let last = HierarchicalVm::with_children_factory("last", 2, |_| Vec::new(), false, hub.clone());
    root.add_child(first.clone()).unwrap();
    let watch = Watch::new(
        &hub,
        with!(root, last => move || {
            format!(
                "{} children, leaf {}, parent {}, depth {}, root {}, first {}, last {}, path {}",
                root.children().len(),
                root.is_leaf(),
                last.parent().is_some(),
                last.depth(),
                last.is_root(),
                last.is_first(),
                last.is_last(),
                last.path().len(),
            )
        }),
    );
    assert_eq!(
        watch.c.get(),
        "1 children, leaf false, parent false, depth 0, root true, first false, last false, path 1"
    );
    let names = Names::of(&hub);
    root.add_child(last.clone()).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(
        watch.c.get(),
        "2 children, leaf false, parent true, depth 1, root false, first false, last true, path 2"
    );

    root.remove_child(&last).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);

    // The read materializes the children again inside the settle; that
    // commit joins the settle, so the computed may run twice, and is
    // announced once.
    root.invalidate_children();
    assert!(watch.runs() >= 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(
        watch.c.get(),
        "0 children, leaf true, parent false, depth 0, root true, first false, last false, path 1"
    );
}

#[test]
fn a_reparent_re_evaluates_a_computed_over_the_old_parents_children() {
    // R15.1 (inference): the old parent sends nothing, but its children
    // changed, so they commit with the move.
    let _serial = serial();
    let hub = MessageHub::new();
    let from = HierarchicalVm::new("from", 0);
    let to = HierarchicalVm::new("to", 1);
    let child = HierarchicalVm::new("child", 2);
    from.add_child(child.clone()).unwrap();
    let watch = Watch::new(&hub, with!(from => move || from.children().len()));
    to.reparent_child(&child).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(watch.c.get(), 0);
}

#[test]
fn a_construct_re_evaluates_a_computed_over_the_aggregate_slots() {
    // R15.1, R15.2: `AggregateVm1` to `AggregateVm6`, the slots that a
    // construct fills, as one write.
    let _serial = serial();
    let hub = MessageHub::new();
    let aggregate = AggregateVm2::<ComponentVm, ComponentVm>::builder()
        .name("aggregate")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(with!(hub => move || on_hub("one", &hub)))
        .component_2(with!(hub => move || on_hub("two", &hub)))
        .build()
        .unwrap();
    let watch = Watch::new(
        &hub,
        with!(aggregate => move || {
            let name = |slot: Option<ComponentVm>| slot.map(|slot| slot.name());
            (name(aggregate.component_1()), name(aggregate.component2()))
        }),
    );
    let names = Names::of(&hub);
    aggregate.construct().unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 1);
    assert_eq!(
        watch.c.get(),
        (Some("one".to_string()), Some("two".to_string()))
    );
}

// ── One test per view-model type (the getter table) ─────────────────────────

/// A computed over `status`, `is_constructed` and `is_current` of the
/// view-model follows a construct and a selection, and one over
/// `is_constructed` alone is not evaluated again from Destructing to
/// Destructed. `vm` is a child of `list`, which is constructed.
fn follows_lifecycle_and_selection<T: VmNode>(
    hub: &MessageHub,
    list: &CompositeVm<T>,
    vm: &T,
    status: impl Fn(&T) -> ConstructionStatus + Send + Sync + 'static,
    constructed: impl Fn(&T) -> bool + Send + Sync + 'static,
    current: impl Fn(&T) -> bool + Send + Sync + 'static,
) {
    let constructed = Arc::new(constructed);
    let watch = Watch::new(
        hub,
        with!(vm, constructed => move || format!("{:?}/{}/{}", status(&vm), constructed(&vm), current(&vm))),
    );
    let alone = Watch::new(hub, with!(vm, constructed => move || constructed(&vm)));
    assert_eq!(watch.c.get(), "Destructed/false/false");

    list.construct().unwrap();
    assert_eq!(watch.c.get(), "Constructed/true/false");
    assert_eq!(alone.runs(), 1);
    list.select_component(vm).unwrap();
    assert_eq!(watch.c.get(), "Constructed/true/true");
    assert_eq!(alone.runs(), 0);

    // Constructed -> Destructing changes `is_constructed`; Destructing ->
    // Destructed does not. A hub observer reads the computed at each status
    // (state first), then counts its runs.
    let seen = Log::new();
    let id = vm.id();
    let _status = hub.subscribe(with!(alone, seen => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if message.sender_id == id {
                let value = alone.c.get();
                seen.push(format!("{:?}:{value}:{}", message.status, alone.runs()));
            }
        }
    }));
    vm.destruct().unwrap();
    assert_eq!(seen.take(), ["Destructing:false:1", "Destructed:false:0"]);
    assert_eq!(alone.runs(), 0);
    assert_eq!(watch.c.get(), "Destructed/false/true");
}

/// `follows_lifecycle_and_selection` for a view-model type with the usual
/// getters.
macro_rules! getters_follow {
    ($hub:expr, $vm:expr) => {{
        let hub: &MessageHub = $hub;
        let vm = $vm;
        let list = CompositeVm::with_services("list", hub.clone(), NullDispatcher::new());
        list.add(vm.clone()).unwrap();
        follows_lifecycle_and_selection(
            hub,
            &list,
            &vm,
            |vm| vm.status(),
            |vm| vm.is_constructed(),
            |vm| vm.is_current(),
        );
    }};
}

#[test]
fn the_lifecycle_and_selection_getters_of_every_view_model_type_are_native_nodes() {
    // R15.1, R15.2: every type of the getter table; the generic `VmNode` and
    // `TreeNodeRef` reads go through the same getters.
    let _serial = serial();
    let hub = &MessageHub::new();
    let d = NullDispatcher::new;
    getters_follow!(hub, on_hub("component", hub));
    getters_follow!(
        hub,
        ReadonlyComponentVm::new("readonly", 1, hub.clone(), d())
    );
    getters_follow!(
        hub,
        CompositeVm::<ComponentVm>::with_services("composite", hub.clone(), d())
    );
    getters_follow!(
        hub,
        ModeledCompositeVm::<i32, ComponentVm>::new(
            "modeled",
            hub.clone(),
            d(),
            Vec::new,
            |_: i32| ComponentVm::new("projected"),
        )
    );
    getters_follow!(
        hub,
        KeyedCompositeVm::<u8, ComponentVm>::new(
            "keyed",
            hub.clone(),
            d(),
            KeyedRetention::DisposeInactive,
        )
    );
    getters_follow!(
        hub,
        GroupVm::<ComponentVm>::with_services("group", hub.clone(), d())
    );
    getters_follow!(
        hub,
        AggregateVm1::with_services("a1", hub.clone(), d(), ComponentVm::new("1"))
    );
    getters_follow!(
        hub,
        AggregateVm2::with_services(
            "a2",
            hub.clone(),
            d(),
            ComponentVm::new("1"),
            ComponentVm::new("2")
        )
    );
    getters_follow!(
        hub,
        AggregateVm3::with_services(
            "a3",
            hub.clone(),
            d(),
            ComponentVm::new("1"),
            ComponentVm::new("2"),
            ComponentVm::new("3")
        )
    );
    getters_follow!(
        hub,
        AggregateVm4::with_services(
            "a4",
            hub.clone(),
            d(),
            ComponentVm::new("1"),
            ComponentVm::new("2"),
            ComponentVm::new("3"),
            ComponentVm::new("4")
        )
    );
    getters_follow!(
        hub,
        AggregateVm5::with_services(
            "a5",
            hub.clone(),
            d(),
            ComponentVm::new("1"),
            ComponentVm::new("2"),
            ComponentVm::new("3"),
            ComponentVm::new("4"),
            ComponentVm::new("5")
        )
    );
    getters_follow!(
        hub,
        AggregateVm6::with_services(
            "a6",
            hub.clone(),
            d(),
            ComponentVm::new("1"),
            ComponentVm::new("2"),
            ComponentVm::new("3"),
            ComponentVm::new("4"),
            ComponentVm::new("5"),
            ComponentVm::new("6")
        )
    );
    getters_follow!(
        hub,
        AsyncResourceVm::with_services("resource", hub.clone(), d(), |_| Ok(1))
    );
    getters_follow!(
        hub,
        HierarchicalVm::with_children_factory("node", 1, |_| Vec::new(), false, hub.clone())
    );
    getters_follow!(hub, ForwardingComponentVm::new(on_hub("inner", hub)));
    getters_follow!(
        hub,
        ForwardingCompositeVm::new(CompositeVm::<ComponentVm>::with_services(
            "inner",
            hub.clone(),
            d()
        ))
    );

    // The generic reads: `VmNode::status` and `TreeNodeRef::status`.
    let generic = on_hub("generic", hub);
    let list = CompositeVm::with_services("list", hub.clone(), d());
    list.add(generic.clone()).unwrap();
    follows_lifecycle_and_selection(
        hub,
        &list,
        &generic,
        |vm| {
            let generic = VmNode::status(vm);
            let erased = TreeNodeRef::new(vm.clone()).status();
            assert_eq!(generic, erased);
            erased
        },
        ComponentVm::is_constructed,
        VmNode::is_current,
    );
}

// ── State first (R15.2) ──────────────────────────────────────────────────────

#[test]
fn an_observer_of_a_library_message_subscribed_first_reads_a_computed_over_it_fresh() {
    // R15.2 state first: the model message, the Constructed message and a
    // container's first membership delivery (prototype: fix-r2, R15.2). A
    // Rust container's list sends no granular event, so its first delivery
    // is the local `CollectionChanged`; the membership node commits at the
    // start of the list's delivery, before it.
    let _serial = serial();
    let hub = MessageHub::new();
    let m = ComponentVm::with_model("m", 1, hub.clone(), NullDispatcher::new());
    let v = on_hub("v", &hub);
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    let seen = Log::new();
    let slot: Arc<Mutex<Option<Watch<String>>>> = Arc::default();
    let read = with!(slot => move || slot.lock().unwrap().as_ref().unwrap().c.get());
    let (m_id, v_id) = (m.id(), v.id());
    let _first = hub.subscribe(with!(seen, read => move |message| match message {
        Message::PropertyChanged(message) if message.sender_id == m_id => {
            seen.push(format!("model:{}", read()));
        }
        Message::ConstructionStatusChanged(message) if message.sender_id == v_id => {
            seen.push(format!("{:?}:{}", message.status, read()));
        }
        _ => {}
    }));
    let _added = list
        .collection_changed()
        .subscribe(with!(seen, read => move |_| seen.push(format!("added:{}", read()))));
    *slot.lock().unwrap() = Some(Watch::new(
        &hub,
        with!(m, v, list => move || format!("{}/{:?}/{}", m.model(), v.status(), list.len())),
    ));

    m.set_model(2);
    v.construct().unwrap();
    list.add(on_hub("row", &hub)).unwrap();
    assert_eq!(
        seen.take(),
        [
            "model:2/Destructed/0",
            "Constructing:2/Constructing/0",
            "Constructed:2/Constructed/0",
            "added:2/Constructed/1",
        ]
    );
}

#[test]
fn a_granular_subscriber_of_an_owned_list_reads_a_computed_over_its_length_fresh() {
    // R15.2: the membership node commits at the start of the list's delivery,
    // before `item_added`. A container's own list sends no granular event, so
    // this list is owned the way a container owns its list.
    let _serial = serial();
    let hub = MessageHub::new();
    let owner = on_hub("owner", &hub);
    let list = ObservableList::<i32>::new(owner.id()).owned_by(list_owner(owner.node_core()));
    let seen = Log::<usize>::default();
    let slot: Arc<Mutex<Option<Watch<usize>>>> = Arc::default();
    let _added = list.item_added().subscribe(with!(slot, seen => move |_| {
        let watch = slot.lock().unwrap().clone().unwrap();
        seen.push(watch.c.get());
    }));
    *slot.lock().unwrap() = Some(Watch::new(
        &hub,
        with!(owner, list => move || {
            track_native(owner.node_core(), MEMBERSHIP);
            list.len()
        }),
    ));
    list.push(1);
    list.push(2);
    assert_eq!(seen.take(), [1, 2]);
}

#[test]
fn a_hub_observer_reads_a_computed_over_is_constructed_fresh_at_each_status() {
    // R15.2 (prototype: attack-r2-ordering OR2)
    let _serial = serial();
    let hub = MessageHub::new();
    let lamp = on_hub("lamp", &hub);
    let label = lamp
        .reactive()
        .computed(
            "label",
            with!(lamp => move || if lamp.is_constructed() { "on" } else { "off" }),
        )
        .unwrap();
    activate(&lamp);
    let seen = Log::new();
    let id = lamp.id();
    let _status = hub.subscribe(with!(lamp, label, seen => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if message.sender_id == id {
                seen.push(format!(
                    "{:?}: is_constructed={} label={}",
                    message.status,
                    lamp.is_constructed(),
                    label.get()
                ));
            }
        }
    }));
    lamp.construct().unwrap();
    lamp.destruct().unwrap();
    assert_eq!(
        seen.take(),
        [
            "Constructing: is_constructed=false label=off",
            "Constructed: is_constructed=true label=on",
            "Destructing: is_constructed=false label=off",
            "Destructed: is_constructed=false label=off",
        ]
    );
}

#[test]
fn a_write_by_a_hub_observer_during_a_publication_is_announced_after_the_library_messages() {
    // R15.2 publication hold: the model message (hub, then local) comes
    // before the announcement of the write that its hub observer made
    // (prototype: fix-r2, the hand-written publication).
    let _serial = serial();
    let hub = MessageHub::new();
    let m = ComponentVm::with_model("m", 1, hub.clone(), NullDispatcher::new());
    let w = on_hub("w", &hub);
    let copy = w.reactive().observable("copy", 0).unwrap();
    activate(&w);
    let order = Log::new();
    let m_id = m.id();
    let _observer = hub.subscribe(with!(copy, order => move |message| {
        if let Message::PropertyChanged(message) = message {
            order.push(format!("hub:{}.{}", message.sender_name, message.property_name));
            if message.sender_id == m_id {
                copy.set(copy.peek() + 1).unwrap();
            }
        }
    }));
    let _m_local = m
        .property_changed()
        .subscribe(with!(order => move |name| order.push(format!("local:m.{name}"))));
    let _w_local = w
        .property_changed()
        .subscribe(with!(order => move |name| order.push(format!("local:w.{name}"))));
    m.set_model(2);
    assert_eq!(
        order.take(),
        ["hub:m.model", "local:m.model", "hub:w.copy", "local:w.copy"]
    );

    // The same for a hand-written helper call.
    m.node_core().notify_property_changed("count");
    assert_eq!(
        order.take(),
        ["hub:m.count", "local:m.count", "hub:w.copy", "local:w.copy"]
    );
}

#[test]
fn a_selection_move_is_one_write_and_a_computed_that_keeps_its_value_is_not_announced() {
    // R15.2: the old `is_current`, the new `is_current` and `current` commit
    // together (prototype: attack-r2-ordering OR4).
    let _serial = serial();
    let hub = MessageHub::new();
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    let a = on_hub("a", &hub);
    let b = on_hub("b", &hub);
    list.add(a.clone()).unwrap();
    list.add(b.clone()).unwrap();
    list.construct().unwrap();
    list.select_component(&a).unwrap();
    let watch = Watch::new(
        &hub,
        with!(list, a, b => move || {
            let selected = usize::from(a.is_current()) + usize::from(b.is_current());
            (list.current().is_some(), selected)
        }),
    );
    assert_eq!(watch.c.get(), (true, 1));
    let names = Names::of(&hub);
    list.select_component(&b).unwrap();
    assert_eq!(watch.runs(), 1);
    assert_eq!(count(&names.take(), "w.c"), 0);
    assert_eq!(watch.c.get(), (true, 1));
}

// ── The model cases of the RTS study (#2131 step 12) ────────────────────────

/// A model that changes in place: equal only to itself.
#[derive(Clone)]
struct Shared(Arc<Mutex<i32>>);

impl Shared {
    fn new(value: i32) -> Self {
        Self(Arc::new(Mutex::new(value)))
    }

    fn get(&self) -> i32 {
        *self.0.lock().unwrap()
    }

    fn set(&self, value: i32) {
        *self.0.lock().unwrap() = value;
    }
}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The three computeds of a unit over its own model, one a diamond.
struct Unit {
    vm: ComponentVm<(i32, i32)>,
    runs: Log,
    mixed: Arc<AtomicUsize>,
    announced: Log,
    _local: crate::PropertyChangedSubscription,
}

fn unit(hub: MessageHub) -> Unit {
    let vm = ComponentVm::with_model("unit", (10, 0), hub, NullDispatcher::new());
    let runs = Log::new();
    let mixed = Arc::new(AtomicUsize::new(0));
    let reactive = vm.reactive();
    let hp = reactive
        .computed(
            "hp",
            with!(vm, runs => move || {
                runs.push("hp");
                vm.model().0
            }),
        )
        .unwrap();
    let damaged = reactive
        .computed(
            "damaged",
            with!(vm, runs => move || {
                runs.push("damaged");
                vm.model().0 < 10
            }),
        )
        .unwrap();
    reactive
        .computed(
            "tier",
            with!(vm, runs, mixed => move || {
                runs.push("tier");
                let (hp, damaged) = (hp.get(), damaged.get());
                if damaged != (hp < 10) {
                    mixed.fetch_add(1, Ordering::SeqCst);
                }
                format!("{hp}:{damaged}:{}", vm.model().1)
            }),
        )
        .unwrap();
    let announced = Log::new();
    // R4.2 (b): the first local subscription activates the unit.
    let local = vm
        .property_changed()
        .subscribe(with!(announced => move |name| announced.push(name)));
    runs.take();
    Unit {
        vm,
        runs,
        mixed,
        announced,
        _local: local,
    }
}

#[test]
fn a_model_change_evaluates_each_computed_once_and_no_evaluation_reads_a_mixed_state() {
    // R15.1, R15.2, R6.9: on its own hub and on an inert hub, `set_model` and
    // `replace_model` (#2131 step 12 a).
    let _serial = serial();
    for hub in [MessageHub::new(), NullMessageHub::hub()] {
        let unit = unit(hub);
        unit.vm.set_model((5, 1));
        let mut runs = unit.runs.take();
        runs.sort();
        assert_eq!(runs, ["damaged", "hp", "tier"]);
        assert_eq!(unit.announced.take(), ["model", "hp", "damaged", "tier"]);
        assert_eq!(unit.vm.replace_model((5, 2)), Some((5, 1)));
        assert_eq!(unit.runs.take(), ["hp", "damaged", "tier"]);
        assert_eq!(unit.announced.take(), ["model", "tier"]);
        assert_eq!(unit.mixed.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn a_republish_after_an_in_place_change_re_evaluates_a_computed_over_model_and_hint() {
    // R15.1, R15.2: the explicit republish is a publication point of
    // `model`, and of `modeled_hint`, which the hinter computes from the live
    // model; on its own hub and on an inert hub (#2131 step 12 b).
    let _serial = serial();
    for hub in [MessageHub::new(), NullMessageHub::hub()] {
        let shared = Shared::new(1);
        let vm =
            ComponentVm::with_model("unit", shared.clone(), hub.clone(), NullDispatcher::new())
                .with_model_hint(|model| format!("#{}", model.get()));
        let model = Watch::new(&hub, with!(vm => move || vm.model().get()));
        let hint = Watch::new(&hub, with!(vm => move || vm.modeled_hint()));
        shared.set(2);
        assert_eq!((model.c.get(), hint.c.get().as_str()), (1, "#1"));
        vm.republish_model();
        assert_eq!((model.runs(), hint.runs()), (1, 1));
        assert_eq!((model.c.get(), hint.c.get().as_str()), (2, "#2"));
    }
}

#[test]
fn an_equal_model_assignment_evaluates_nothing() {
    // R15.2, R6.2 (#2131 step 12 c)
    let _serial = serial();
    for hub in [MessageHub::new(), NullMessageHub::hub()] {
        let unit = unit(hub);
        unit.vm.set_model((10, 0));
        assert!(unit.runs.take().is_empty());
        assert!(unit.announced.take().is_empty());
    }
}

// ── Native commits inside an evaluation or a batch ───────────────────────────

#[test]
fn a_children_factory_that_a_computed_runs_commits_when_the_evaluation_returns() {
    // R15.2: the change that a lazy factory makes inside a frame is not
    // dropped; it is marked when the outermost evaluation returns.
    let _serial = serial();
    let hub = MessageHub::new();
    let child = HierarchicalVm::new("child", 1);
    let root = HierarchicalVm::with_children_factory(
        "root",
        0,
        with!(child => move |_| vec![child.clone()]),
        false,
        hub.clone(),
    );
    let parent = Watch::new(&hub, with!(child => move || child.parent().is_some()));
    assert!(!parent.c.get());
    let names = Names::of(&hub);
    let children = Watch::new(&hub, with!(root => move || root.children().len()));
    assert_eq!(children.c.get(), 1);
    assert_eq!(parent.runs(), 1);
    assert!(parent.c.get());
    assert_eq!(count(&names.take(), "w.c"), 1);
}

#[test]
fn a_children_factory_that_a_settle_runs_commits_in_that_settle() {
    // R15.2: an activated computed that materializes the children when a
    // settle evaluates it; the commit is marked when that evaluation returns
    // and joins the settle, so a computed over a child's parent follows.
    let _serial = serial();
    let hub = MessageHub::new();
    let child = HierarchicalVm::new("child", 1);
    let root = HierarchicalVm::with_children_factory(
        "root",
        0,
        with!(child => move |_| vec![child.clone()]),
        false,
        hub.clone(),
    );
    let parent = Watch::new(&hub, with!(child => move || child.parent().is_some()));
    let source = on_hub("source", &hub);
    let open = source.reactive().observable("open", false).unwrap();
    let children = Watch::new(
        &hub,
        with!(open, root => move || if open.get() { root.children().len() } else { 0 }),
    );
    assert_eq!((parent.c.get(), children.c.get()), (false, 0));
    let names = Names::of(&hub);
    open.set(true).unwrap();
    assert_eq!(count(&names.take(), "w.c"), 2);
    assert_eq!(parent.runs(), 1);
    assert_eq!((parent.c.get(), children.c.get()), (true, 1));
}

#[test]
fn a_read_inside_a_batch_is_fresh_and_the_batch_settles_once_after_its_reset() {
    // R15.1, R15.2: each mutation inside an open batch commits the membership
    // node, so a read inside the batch is fresh; the batch still settles
    // once, after its Reset.
    let _serial = serial();
    let hub = MessageHub::new();
    for group in [false, true] {
        let list =
            CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
        let other =
            GroupVm::<ComponentVm>::with_services("group", hub.clone(), NullDispatcher::new());
        let watch = Watch::new(
            &hub,
            with!(list, other => move || if group { other.len() } else { list.len() }),
        );
        let order = Log::new();
        let changes = if group {
            other.collection_changed()
        } else {
            list.collection_changed()
        };
        let _reset = changes.subscribe(with!(order => move |_| order.push("reset")));
        let _announced = watch
            .w
            .property_changed()
            .subscribe(with!(order => move |name| order.push(name)));
        let seen = Log::<usize>::default();
        let batch = || {
            for name in ["a", "b"] {
                if group {
                    other.add(on_hub(name, &hub)).unwrap();
                } else {
                    list.add(on_hub(name, &hub)).unwrap();
                }
                seen.push(watch.c.get());
            }
        };
        if group {
            other.batch_update(batch);
        } else {
            list.batch_update(batch);
        }
        assert_eq!(seen.take(), [1, 2]);
        assert_eq!(order.take(), ["reset", "c"]);
        assert_eq!(watch.c.get(), 2);
    }
}

#[test]
fn a_batch_is_one_write_announced_after_its_reset() {
    // R15.2: the mutations inside an open batch settle once, after the
    // batch's own Reset.
    let _serial = serial();
    let hub = MessageHub::new();
    for group in [false, true] {
        let order = Log::new();
        let list =
            CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
        let other =
            GroupVm::<ComponentVm>::with_services("group", hub.clone(), NullDispatcher::new());
        let watch = Watch::new(
            &hub,
            with!(list, other => move || if group { other.len() } else { list.len() }),
        );
        let changes = if group {
            other.collection_changed()
        } else {
            list.collection_changed()
        };
        let _reset = changes.subscribe(with!(order => move |_| order.push("reset")));
        let _announced = watch
            .w
            .property_changed()
            .subscribe(with!(order => move |name| order.push(name)));
        let batch = || {
            for name in ["a", "b", "c"] {
                if group {
                    other.add(on_hub(name, &hub)).unwrap();
                } else {
                    list.add(on_hub(name, &hub)).unwrap();
                }
            }
        };
        if group {
            other.batch_update(batch);
        } else {
            list.batch_update(batch);
        }
        assert_eq!(watch.runs(), 1);
        assert_eq!(order.take(), ["reset", "c"]);
        assert_eq!(watch.c.get(), 3);
    }
}

#[test]
fn the_keys_of_a_keyed_composite_follow_its_members_and_its_current() {
    // R15.1: `active_key` and `get_by_key` read `current` and the membership.
    let _serial = serial();
    let hub = MessageHub::new();
    let pages = KeyedCompositeVm::new(
        "pages",
        hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::RetainAll,
    );
    pages.construct().unwrap();
    let active = Watch::new(&hub, with!(pages => move || pages.active_key()));
    let found = Watch::new(
        &hub,
        with!(pages => move || pages.get_by_key(&'a').map(|page: ComponentVm| page.name())),
    );
    let (active_log, found_log) = (Log::new(), Log::new());
    let _active = active.w.property_changed().subscribe(
        with!(active, active_log => move |_| active_log.push(format!("{:?}", active.c.get()))),
    );
    let _found = found.w.property_changed().subscribe(
        with!(found, found_log => move |_| found_log.push(format!("{:?}", found.c.get()))),
    );
    let open = |key: char| pages.open(key, |key| Ok(on_hub(&key.to_string(), &hub)));

    let a = open('a').unwrap();
    open('b').unwrap();
    pages.remove(&a).unwrap();
    open('a').unwrap();
    pages.dispose().unwrap();

    assert_eq!(
        active_log.take(),
        ["Some('a')", "Some('b')", "Some('a')", "None"]
    );
    assert_eq!(
        found_log.take(),
        ["Some(\"a\")", "None", "Some(\"a\")", "None"]
    );
}

#[test]
fn a_computed_over_get_by_key_is_fresh_after_a_read_before_the_key_changed() {
    // R15.2: a construct hook reads between the change of the children and of the key.
    let _serial = serial();
    let hub = MessageHub::new();
    let pages: KeyedCompositeVm<char, ComponentVm> = KeyedCompositeVm::new(
        "pages",
        hub.clone(),
        NullDispatcher::new(),
        KeyedRetention::RetainAll,
    );
    pages.construct().unwrap();
    let other: CompositeVm<ComponentVm> =
        CompositeVm::with_services("other", hub.clone(), NullDispatcher::new());
    other.set_auto_construct_on_add(true);
    other.construct().unwrap();
    let found = Watch::new(
        &hub,
        with!(pages => move || {
            let name = |key| pages.get_by_key(&key).map_or("-".to_string(), |page| page.name());
            name('a') + &name('b')
        }),
    );
    let announced = Log::new();
    let _announced = found
        .w
        .property_changed()
        .subscribe(with!(found, announced => move |_| announced.push(found.c.get())));
    let reading = |name: &str| {
        let page = on_hub(name, &hub);
        page.on_construct(with!(found => move || {
            found.c.get();
            Ok(())
        }));
        page
    };

    pages
        .open('a', |key| Ok(reading(&key.to_string())))
        .unwrap();
    assert_eq!(found.c.get(), "a-");
    pages.replace(0, reading("n")).unwrap();
    assert_eq!(found.c.get(), "--");
    let moved = pages
        .open('b', |key| Ok(reading(&key.to_string())))
        .unwrap();
    assert_eq!(found.c.get(), "-b");
    moved.destruct().unwrap();
    other.add(moved).unwrap(); // constructs it again, before the transfer commits
    assert_eq!(found.c.get(), "--");
    assert_eq!(announced.take(), ["a-", "--", "-b", "--"]);
}

#[test]
fn a_reconcile_is_one_write_announced_after_its_reset() {
    // R15.2, R5.7: its batch holds every change, and its reads are untracked.
    let _serial = serial();
    let hub = MessageHub::new();
    let order = Log::new();
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    list.add(on_hub("a", &hub)).unwrap();
    let watch = Watch::new(&hub, with!(list => move || list.len()));
    let _reset = list
        .collection_changed()
        .subscribe(with!(order => move |_| order.push("reset")));
    let _announced = watch
        .w
        .property_changed()
        .subscribe(with!(order => move |name| order.push(name)));

    list.reconcile(
        &["x", "y", "z"],
        |name| name.to_string(),
        ComponentVm::name,
        |name| Ok(on_hub(name, &hub)),
        |_, _| Ok(()),
    )
    .unwrap();

    assert_eq!(watch.runs(), 1);
    assert_eq!(order.take(), ["reset", "c"]);
    assert_eq!(watch.c.get(), 3);
}
