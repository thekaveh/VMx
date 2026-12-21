//! Producer order (R9.8) at every view-model send path, disposal (R9.5), and
//! the ordering ports of the prototype (`fix-r1` R9.8, `attack-r1-ordering`
//! O1, O1b, O3, O4, `attack-r2-ordering` OR5c, OR7).

use super::native::{on_hub, Watch};
use super::support::{serial, Log};
use crate::reactive::{activate, Computed, State, VmClass};
use crate::{
    ComponentVm, CompositeVm, ConstructionStatus, HierarchicalVm, Message, MessageHub,
    MessageRecorder, NullDispatcher, VmxError,
};

/// Every message that `recorder` holds, as `<sender>.<name>` for a property,
/// `<sender>:<status>` for a status, `<sender>:items` for a collection and
/// `<sender>:tree` for a structure change; and clears it.
pub(super) fn messages(recorder: &MessageRecorder) -> Vec<String> {
    let messages = recorder
        .messages()
        .into_iter()
        .map(|message| match message {
            Message::PropertyChanged(message) => {
                format!("{}.{}", message.sender_name, message.property_name)
            }
            Message::ConstructionStatusChanged(message) => {
                format!("{}:{:?}", message.sender_name, message.status)
            }
            Message::CollectionChanged(message) => format!("{}:items", message.sender_name),
            Message::TreeStructureChanged(message) => format!("{}:tree", message.sender_name),
            other => format!("{}:other", other.sender_name()),
        })
        .collect();
    recorder.clear();
    messages
}

/// The property names that `hub` delivers, as `<sender>.<name>`.
fn delivered(hub: &MessageHub) -> (Log, crate::Subscription) {
    let log = Log::new();
    let subscription = hub.subscribe(with!(log => move |message| {
        if let Message::PropertyChanged(message) = message {
            log.push(format!("{}.{}", message.sender_name, message.property_name));
        }
    }));
    (log, subscription)
}

/// P's registered state `a` and computed `b = a + 1`, on `vm`, activated.
pub(super) fn producer<V: VmClass>(vm: &V) -> (State<i32>, Computed<i32>) {
    let reactive = vm.handle();
    let a = reactive.observable("a", 0).unwrap();
    let b = reactive
        .computed("b", with!(a => move || a.get() + 1))
        .unwrap();
    activate(vm);
    (a, b)
}

/// Runs `send` from a hub observer of P's `a` message, the first time.
pub(super) fn on_a(
    hub: &MessageHub,
    p_id: usize,
    send: impl Fn() + Send + Sync + 'static,
) -> crate::Subscription {
    let done = std::sync::atomic::AtomicBool::new(false);
    hub.subscribe(move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == p_id
                && message.property_name == "a"
                && !done.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                send();
            }
        }
    })
}

#[test]
fn a_helper_call_delivers_the_queued_announcements_of_its_view_model_first() {
    // R9.8: a hand-written helper call is a send outside the graph; an
    // announcement queued during the flush also precedes it.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let (a, _b) = producer(&p);
    let c = p.reactive().observable("c", 0).unwrap();
    let _note = on_a(
        &hub,
        p.id(),
        with!(p => move || p.node_core().notify_property_changed("note")),
    );
    // A local observer of `b` runs inside the flush and queues `c`.
    let _local = p.property_changed().subscribe(with!(c => move |name| {
        if name == "b" {
            c.set(1).unwrap();
        }
    }));
    let recorder = hub.record(64);
    a.set(1).unwrap();
    assert_eq!(messages(&recorder), ["p.a", "p.b", "p.c", "p.note"]);
}

#[test]
fn a_status_transition_delivers_the_queued_announcements_before_the_status_is_assigned() {
    // R9.8, R15.2: the flush runs before the status is assigned, so an
    // observer of the flushed announcement still reads the old status.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let (a, _b) = producer(&p);
    let _construct = on_a(&hub, p.id(), with!(p => move || p.construct().unwrap()));
    let seen = Log::new();
    let _local = p
        .property_changed()
        .subscribe(with!(p, seen => move |name| {
            if name == "b" {
                seen.push(format!("{:?}", p.status()));
            }
        }));
    let recorder = hub.record(64);
    a.set(1).unwrap();
    assert_eq!(
        messages(&recorder),
        ["p.a", "p.b", "p:Constructing", "p:Constructed"]
    );
    assert_eq!(seen.take(), ["Destructed"]);
}

#[test]
fn the_local_status_raise_delivers_the_announcements_queued_by_a_hub_observer_first() {
    // R9.8: a hub observer of P's status message writes P's state; the local
    // `status` raise that follows is a send outside the graph, so P's
    // announcements come first.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let (a, _b) = producer(&p);
    let p_id = p.id();
    let _write = hub.subscribe(with!(a => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if message.sender_id == p_id && message.status == ConstructionStatus::Constructing {
                a.set(1).unwrap();
            }
        }
    }));
    let local = Log::new();
    let _local = p
        .property_changed()
        .subscribe(with!(local => move |name| local.push(name)));
    p.construct().unwrap();
    assert_eq!(
        local.take(),
        [
            "a",
            "b",
            "status",
            "is_constructed",
            "status",
            "is_constructed"
        ]
    );
}

#[test]
fn a_container_delivers_the_queued_announcements_before_its_collection_message() {
    // R9.8: `ObservableList::deliver` of a container list.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = CompositeVm::<ComponentVm>::with_services("p", hub.clone(), NullDispatcher::new());
    let (a, _b) = producer(&p);
    let _add = on_a(
        &hub,
        p.id(),
        with!(p, hub => move || p.add(on_hub("row", &hub)).unwrap()),
    );
    let recorder = hub.record(64);
    a.set(1).unwrap();
    assert_eq!(messages(&recorder), ["p.a", "p.b", "p:items"]);
}

#[test]
fn a_tree_delivers_the_queued_announcements_before_its_structure_message() {
    // R9.8: the `TreeStructureChanged` send of a hierarchical node.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = HierarchicalVm::with_children_factory("p", 0, |_| Vec::new(), false, hub.clone());
    let (a, _b) = producer(&p);
    let child =
        HierarchicalVm::with_children_factory("child", 1, |_| Vec::new(), false, hub.clone());
    let _add = on_a(
        &hub,
        p.id(),
        with!(p, child => move || p.add_child(child.clone()).unwrap()),
    );
    let recorder = hub.record(64);
    a.set(1).unwrap();
    assert_eq!(
        messages(&recorder),
        ["p.a", "p.b", "p:tree", "child.parent"]
    );
}

#[test]
fn a_disposal_delivers_the_queued_announcements_first_and_nothing_of_the_view_model_after() {
    // R9.5: the flush comes before Disposed; after it nothing of P is
    // delivered, and an observer that the flush runs cannot start a
    // transition of P.
    let _serial = serial();
    let hub = MessageHub::new();
    let p = on_hub("p", &hub);
    let (a, _b) = producer(&p);
    let c = p.reactive().observable("c", 0).unwrap();
    let _dispose = on_a(
        &hub,
        p.id(),
        with!(p, c => move || {
            // Queued after `b`; it must be delivered before Disposed too.
            c.set(1).unwrap();
            p.dispose().unwrap();
        }),
    );
    let refused = Log::<bool>::default();
    let _local = p
        .property_changed()
        .subscribe(with!(p, refused => move |name| {
            if name == "b" {
                let error = p.construct().unwrap_err();
                refused.push(matches!(error, VmxError::InvalidLifecycleTransition { .. }));
            }
        }));
    let recorder = hub.record(64);
    a.set(1).unwrap();
    assert_eq!(messages(&recorder), ["p.a", "p.b", "p.c", "p:Disposed"]);
    assert_eq!(refused.take(), [true]);
    assert_eq!(p.status(), ConstructionStatus::Disposed);
    c.set(2).unwrap();
    assert!(messages(&recorder).is_empty());
}

#[test]
fn a_direct_send_delivers_the_queued_announcements_across_producers_in_queue_order() {
    // R9.8 (prototype: fix-r1, R9.8 producer order)
    let _serial = serial();
    let hub = MessageHub::new();
    let source = on_hub("source", &hub);
    let x = source.reactive().observable("x", 0).unwrap();
    let mixed = on_hub("mixed", &hub);
    mixed
        .reactive()
        .computed("doubled", with!(x => move || x.get() * 2))
        .unwrap();
    activate(&mixed);
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", false).unwrap();
    let trigger_id = trigger.id();
    let _observer = hub.subscribe(with!(x, mixed => move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == trigger_id && message.property_name == "go" {
                // Queued: the drain is active.
                x.set(1).unwrap();
                // A direct send of `mixed`: `source.x` and `mixed.doubled` first.
                mixed.node_core().notify_property_changed("ping");
            }
        }
    }));
    let recorder = hub.record(64);
    go.set(true).unwrap();
    assert_eq!(
        messages(&recorder),
        ["trigger.go", "source.x", "mixed.doubled", "mixed.ping"]
    );
}

/// O1: a view-model that writes registered state in its construct hook, and
/// one that notifies by hand.
fn ready_on_construct(hub: &MessageHub, name: &str, registered: bool) -> ComponentVm {
    let vm = on_hub(name, hub);
    if registered {
        let ready = vm.reactive().observable("ready", false).unwrap();
        vm.on_construct(move || ready.set(true));
    } else {
        let core = vm.node_core().downgrade();
        vm.on_construct(move || {
            if let Some(core) = core.upgrade() {
                core.notify_property_changed("ready");
            }
            Ok(())
        });
    }
    vm
}

#[test]
fn a_view_model_constructed_during_a_drain_announces_its_construct_write_before_constructed() {
    // R9.8 (prototype: attack-r1-ordering O1)
    let _serial = serial();
    let hub = MessageHub::new();
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", false).unwrap();
    let reactive = ready_on_construct(&hub, "reactive", true);
    let hand = ready_on_construct(&hub, "hand", false);
    let trigger_id = trigger.id();
    let _observer = hub.subscribe(with!(reactive, hand => move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == trigger_id {
                hand.construct().unwrap();
                reactive.construct().unwrap();
            }
        }
    }));
    let recorder = hub.record(64);
    go.set(true).unwrap();
    let events = messages(&recorder);
    let of = |name: &str| -> Vec<String> {
        events
            .iter()
            .filter(|event| event.starts_with(name))
            .map(|event| event.replacen(name, "vm", 1))
            .collect()
    };
    assert_eq!(
        of("hand"),
        ["vm:Constructing", "vm.ready", "vm:Constructed"]
    );
    assert_eq!(of("reactive"), of("hand"), "all events: {events:?}");
}

#[test]
fn the_same_construct_at_top_level_keeps_the_order() {
    // R9.8 (prototype: attack-r1-ordering O1b)
    let _serial = serial();
    let hub = MessageHub::new();
    let reactive = ready_on_construct(&hub, "reactive", true);
    let recorder = hub.record(64);
    reactive.construct().unwrap();
    assert_eq!(
        messages(&recorder),
        [
            "reactive:Constructing",
            "reactive.ready",
            "reactive:Constructed"
        ]
    );
}

#[test]
fn inside_a_hub_batch_with_a_re_entrant_local_observer_the_hub_delivers_in_the_local_order() {
    // R9.7, R9.4 (prototype: attack-r1-ordering O3)
    let _serial = serial();
    let hub = MessageHub::new();
    let pair = on_hub("pair", &hub);
    let reactive = pair.reactive();
    let a = reactive.observable("a", 0).unwrap();
    let b = reactive.observable("b", 0).unwrap();
    reactive
        .computed("sum", with!(a, b => move || a.get() + b.get()))
        .unwrap();
    let local = Log::new();
    let _local = pair
        .property_changed()
        .subscribe(with!(b, local => move |name| {
            local.push(format!("pair.{name}"));
            if name == "a" && b.peek() == 0 {
                b.set(1).unwrap();
            }
        }));
    let delivered = delivered(&hub);
    hub.batch(|| {
        a.set(1).unwrap();
        assert!(delivered.0.take().is_empty(), "the hub waits for the batch");
    });
    let local = local.take();
    assert_eq!(local, ["pair.a", "pair.sum", "pair.b", "pair.sum"]);
    assert_eq!(delivered.0.take(), local);
}

#[test]
fn one_write_announces_across_view_models_by_height_then_creation_order() {
    // R8.1 (prototype: attack-r1-ordering O4)
    let _serial = serial();
    let hub = MessageHub::new();
    let settings = on_hub("settings", &hub);
    let theme = settings.reactive().observable("theme", "light").unwrap();
    let item = |name: &'static str| {
        let vm = on_hub(name, &hub);
        let reactive = vm.reactive();
        let label = reactive
            .computed(
                "label",
                with!(theme => move || format!("{name}:{}", theme.get())),
            )
            .unwrap();
        reactive
            .computed("badge", move || label.get().to_uppercase())
            .unwrap();
        vm
    };
    let second = item("itemB");
    let first = item("itemA");
    activate(&first);
    activate(&second);
    let recorder = hub.record(64);
    theme.set("dark").unwrap();
    assert_eq!(
        messages(&recorder),
        [
            "settings.theme",
            "itemB.label",
            "itemA.label",
            "itemB.badge",
            "itemA.badge"
        ]
    );
}

#[test]
fn hand_written_sends_outside_any_delivery_keep_their_order() {
    // R9.8 control (prototype: attack-r2-ordering OR5c)
    let _serial = serial();
    let hub = MessageHub::new();
    let hand = on_hub("hand", &hub);
    let hand_id = hand.id();
    let _observer = hub.subscribe(with!(hand => move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == hand_id && message.property_name == "mirror" {
                hand.node_core().notify_property_changed("other");
            }
        }
    }));
    let recorder = hub.record(64);
    hand.node_core().notify_property_changed("mirror");
    hand.node_core().notify_property_changed("legacy");
    assert_eq!(
        messages(&recorder),
        ["hand.mirror", "hand.other", "hand.legacy"]
    );
}

#[test]
fn inside_a_hub_batch_reactive_and_hand_written_sends_keep_statement_order() {
    // R9.7, R9.8 (prototype: attack-r2-ordering OR7)
    let _serial = serial();
    let hub = MessageHub::new();
    let mixed = on_hub("mixed", &hub);
    let a = mixed.reactive().observable("a", 0).unwrap();
    let b = mixed.reactive().observable("b", 0).unwrap();
    let delivered = delivered(&hub);
    hub.batch(|| {
        a.set(1).unwrap();
        mixed.node_core().notify_property_changed("ping");
        b.set(2).unwrap();
        assert!(delivered.0.take().is_empty(), "the hub waits for the batch");
    });
    assert_eq!(delivered.0.take(), ["mixed.a", "mixed.ping", "mixed.b"]);
}

#[test]
fn a_hub_observer_of_a_status_message_reads_a_computed_of_another_view_model_fresh() {
    // R15.2 state first for the Constructed message of V and a computed of W
    // over its status.
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let seen = Log::new();
    let slot: std::sync::Arc<std::sync::Mutex<Option<Watch<String>>>> = Default::default();
    let v_id = v.id();
    let _first = hub.subscribe(with!(slot, seen => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if message.sender_id == v_id {
                let watch = slot.lock().unwrap().clone().unwrap();
                seen.push(format!("{:?}={}", message.status, watch.c.get()));
            }
        }
    }));
    *slot.lock().unwrap() = Some(Watch::new(
        &hub,
        with!(v => move || format!("{:?}", v.status())),
    ));
    v.construct().unwrap();
    assert_eq!(
        seen.take(),
        ["Constructing=Constructing", "Constructed=Constructed"]
    );
}
