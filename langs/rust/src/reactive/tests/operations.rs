//! Library operations inside evaluation frames (R5.7, R16.7) and untracked
//! deliveries (R5.8). The refusal table ports the prototype's `fix-r1` case
//! "a library mutation of an untouched object inside a computed throws before
//! it changes anything" to every operation of #2131 step 8.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::native::{on_hub, Watch};
use super::support::{is_write, serial, Log, TestVm};
use crate::reactive::{activate, is_activated, take_reports, ReactiveError};
use crate::{
    AggregateVm1, AsyncResourceVm, ComponentVm, CompositeVm, ForwardingComponentVm, GroupVm,
    HierarchicalVm, KeyedCompositeVm, KeyedRetention, Message, MessageHub, MissingParentPolicy,
    NullDispatcher, VmxResult,
};

pub(super) type Call = Box<dyn Fn() -> Option<VmxResult<()>> + Send + Sync>;
pub(super) type Observe = Box<dyn Fn() -> String + Send + Sync>;

/// One operation of step 8: `call` runs it inside a computed and returns the
/// result of a fallible one; `observe` reads the state it would change.
pub(super) struct Case {
    pub(super) name: &'static str,
    pub(super) call: Call,
    pub(super) observe: Observe,
}

pub(super) fn case(
    name: &'static str,
    call: impl Fn() -> Option<VmxResult<()>> + Send + Sync + 'static,
    observe: impl Fn() -> String + Send + Sync + 'static,
) -> Case {
    Case {
        name,
        call: Box::new(call),
        observe: Box::new(observe),
    }
}

fn names(items: Vec<ComponentVm>) -> String {
    items
        .iter()
        .map(ComponentVm::name)
        .collect::<Vec<_>>()
        .join(",")
}

/// A constructed composite with children `a` and `b`, `a` current.
fn composite(hub: &MessageHub) -> (CompositeVm<ComponentVm>, ComponentVm, ComponentVm) {
    let list = CompositeVm::with_services("list", hub.clone(), NullDispatcher::new());
    let (a, b) = (on_hub("a", hub), on_hub("b", hub));
    list.add(a.clone()).unwrap();
    list.add(b.clone()).unwrap();
    list.construct().unwrap();
    list.select_component(&a).unwrap();
    (list, a, b)
}

fn composite_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(
        &CompositeVm<ComponentVm>,
        &ComponentVm,
        &ComponentVm,
        &ComponentVm,
    ) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op); 14] = [
        ("CompositeVm::add", |list, _, _, c| {
            Some(list.add(c.clone()))
        }),
        ("CompositeVm::insert", |list, _, _, c| {
            Some(list.insert(0, c.clone()))
        }),
        ("CompositeVm::remove", |list, a, _, _| Some(list.remove(a))),
        ("CompositeVm::remove_at", |list, _, _, _| {
            Some(list.remove_at(0).map(drop))
        }),
        ("CompositeVm::replace", |list, _, _, c| {
            Some(list.replace(0, c.clone()).map(drop))
        }),
        ("CompositeVm::move_item", |list, _, _, _| {
            Some(list.move_item(0, 1))
        }),
        ("CompositeVm::clear", |list, _, _, _| Some(list.clear())),
        ("CompositeVm::set_current", |list, _, b, _| {
            Some(list.set_current(Some(b.clone())))
        }),
        ("CompositeVm::select_component", |list, _, b, _| {
            Some(list.select_component(b))
        }),
        ("CompositeVm::deselect_component", |list, a, _, _| {
            Some(list.deselect_component(a))
        }),
        ("CompositeVm::batch_update", |list, _, _, c| {
            list.batch_update(|| list.add(c.clone()).unwrap());
            None
        }),
        ("CompositeVm::reconcile", |list, _, _, c| {
            let key = |name: &&str| name.to_string();
            Some(list.reconcile(
                &["c"],
                key,
                ComponentVm::name,
                |_| Ok(c.clone()),
                |_, _| Ok(()),
            ))
        }),
        ("select", |_, _, b, _| {
            b.select();
            None
        }),
        ("deselect", |_, a, _, _| {
            a.deselect();
            None
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let (list, a, b) = composite(hub);
            let c = on_hub("c", hub);
            case(
                name,
                with!(list, a, b => move || op(&list, &a, &b, &c)),
                move || {
                    let current = list.current().map(|current| current.name());
                    format!("{} {current:?}", names(list.items()))
                },
            )
        })
        .collect()
}

fn keyed_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(&KeyedCompositeVm<char, ComponentVm>) -> VmxResult<()>;
    let ops: [(&'static str, Op); 2] = [
        ("KeyedCompositeVm::open", |pages| {
            pages.open('b', |_| panic!("create ran")).map(|_| ())
        }),
        ("KeyedCompositeVm::close", |pages| {
            pages.close(&'a').map(|_| ())
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let pages = KeyedCompositeVm::new(
                "pages",
                hub.clone(),
                NullDispatcher::new(),
                KeyedRetention::DisposeInactive,
            );
            pages.open('a', |_| Ok(on_hub("a", hub))).unwrap();
            case(name, with!(pages => move || Some(op(&pages))), move || {
                format!("{} {:?}", names(pages.items()), pages.active_key())
            })
        })
        .collect()
}

fn group_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(&GroupVm<ComponentVm>, &ComponentVm, &ComponentVm) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op); 9] = [
        ("GroupVm::add", |group, _, c| Some(group.add(c.clone()))),
        ("GroupVm::insert", |group, _, c| {
            Some(group.insert(0, c.clone()))
        }),
        ("GroupVm::remove", |group, a, _| Some(group.remove(a))),
        ("GroupVm::remove_at", |group, _, _| {
            Some(group.remove_at(0).map(drop))
        }),
        ("GroupVm::replace", |group, _, c| {
            Some(group.replace(0, c.clone()).map(drop))
        }),
        ("GroupVm::move_item", |group, _, _| {
            Some(group.move_item(0, 1))
        }),
        ("GroupVm::clear", |group, _, _| Some(group.clear())),
        ("GroupVm::batch_update", |group, _, c| {
            group.batch_update(|| group.add(c.clone()).unwrap());
            None
        }),
        ("GroupVm::reconcile", |group, _, c| {
            let key = |name: &&str| name.to_string();
            Some(group.reconcile(
                &["c"],
                key,
                ComponentVm::name,
                |_| Ok(c.clone()),
                |_, _| Ok(()),
            ))
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let group = GroupVm::with_services("group", hub.clone(), NullDispatcher::new());
            let a = on_hub("a", hub);
            group.add(a.clone()).unwrap();
            group.add(on_hub("b", hub)).unwrap();
            let c = on_hub("c", hub);
            case(
                name,
                with!(group => move || op(&group, &a, &c)),
                move || names(group.items()),
            )
        })
        .collect()
}

fn tree_cases(hub: &MessageHub) -> Vec<Case> {
    type Node = HierarchicalVm<i32>;
    type Op = fn(&Node, &Node, &Node, &Node) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op); 6] = [
        ("HierarchicalVm::add_child", |root, _, _, loose| {
            Some(root.add_child(loose.clone()))
        }),
        ("HierarchicalVm::remove_child", |root, child, _, _| {
            Some(root.remove_child(child))
        }),
        ("HierarchicalVm::reparent_child", |_, child, other, _| {
            Some(other.reparent_child(child))
        }),
        ("HierarchicalVm::attach_many", |root, _, _, loose| {
            let result = root.attach_many(
                vec![loose.clone()],
                |node| Ok(node.model()),
                |_| Ok(None),
                MissingParentPolicy::Reject,
            );
            assert!(result.added.is_empty() && result.rejections.len() == 1);
            None
        }),
        ("HierarchicalVm::invalidate_children", |root, _, _, _| {
            root.invalidate_children();
            None
        }),
        ("HierarchicalVm::invalidate_subtree", |root, _, _, _| {
            root.invalidate_subtree();
            None
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let root = HierarchicalVm::with_children_factory(
                "root",
                0,
                |_| Vec::new(),
                false,
                hub.clone(),
            );
            let child = HierarchicalVm::new("child", 1);
            let other = HierarchicalVm::new("other", 2);
            let loose = HierarchicalVm::new("loose", 3);
            root.add_child(child.clone()).unwrap();
            case(
                name,
                with!(root, child => move || op(&root, &child, &other, &loose)),
                move || {
                    let children: Vec<String> =
                        root.children().iter().map(HierarchicalVm::name).collect();
                    format!(
                        "{children:?} {} {}",
                        child.parent().is_some(),
                        root.is_children_materialized()
                    )
                },
            )
        })
        .collect()
}

fn model_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(&ComponentVm<i32>, &ForwardingComponentVm<i32>) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op); 5] = [
        ("set_model", |vm, _| {
            vm.set_model(2);
            None
        }),
        ("replace_model", |vm, _| {
            assert_eq!(vm.replace_model(2), None);
            None
        }),
        ("ForwardingComponentVm::replace_model", |_, forwarding| {
            assert_eq!(forwarding.replace_model(2), None);
            None
        }),
        ("ForwardingComponentVm::set_model", |_, forwarding| {
            forwarding.set_model(2);
            None
        }),
        ("republish_model", |vm, _| {
            vm.republish_model();
            None
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let vm = ComponentVm::with_model("m", 1, hub.clone(), NullDispatcher::new());
            let forwarding = ForwardingComponentVm::new(vm.clone());
            let sent = Arc::new(AtomicUsize::new(0));
            let id = vm.id();
            let subscription = hub.subscribe(with!(sent => move |message| {
                if message.sender_id() == id {
                    sent.fetch_add(1, Ordering::SeqCst);
                }
            }));
            case(name, with!(vm => move || op(&vm, &forwarding)), move || {
                let _keep = &subscription;
                format!("{} {}", vm.model(), sent.load(Ordering::SeqCst))
            })
        })
        .collect()
}

fn resource_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(&AsyncResourceVm<i32>) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op); 6] = [
        ("load_async", |resource| {
            Some(resource.load_async().join().unwrap())
        }),
        ("reload_async", |resource| {
            Some(resource.reload_async().join().unwrap())
        }),
        ("refresh_async", |resource| {
            Some(resource.refresh_async().join().unwrap())
        }),
        ("ensure_loaded_async", |resource| {
            Some(resource.ensure_loaded_async().join().unwrap())
        }),
        ("cancel", |resource| {
            resource.cancel();
            None
        }),
        ("reset", |resource| {
            resource.reset();
            None
        }),
    ];
    ops.into_iter()
        .map(|(name, op)| {
            let loads = Arc::new(AtomicUsize::new(0));
            let resource = AsyncResourceVm::with_services(
                "resource",
                hub.clone(),
                NullDispatcher::new(),
                with!(loads => move |_| {
                    loads.fetch_add(1, Ordering::SeqCst);
                    Ok(1)
                }),
            );
            case(name, with!(resource => move || op(&resource)), move || {
                format!(
                    "{:?} {}",
                    resource.resource_status(),
                    loads.load(Ordering::SeqCst)
                )
            })
        })
        .collect()
}

fn lifecycle_cases(hub: &MessageHub) -> Vec<Case> {
    type Op = fn(&ComponentVm) -> Option<VmxResult<()>>;
    let ops: [(&'static str, Op, bool); 5] = [
        ("construct", |vm| Some(vm.construct()), false),
        ("destruct", |vm| Some(vm.destruct()), true),
        ("reconstruct", |vm| Some(vm.reconstruct()), true),
        ("dispose", |vm| Some(vm.dispose()), true),
        (
            "activate",
            |vm| {
                activate(vm);
                None
            },
            false,
        ),
    ];
    let mut cases: Vec<Case> = ops
        .into_iter()
        .map(|(name, op, constructed)| {
            let vm = on_hub("vm", hub);
            vm.reactive().computed("x", || 1).unwrap();
            if constructed {
                vm.construct().unwrap();
            }
            case(name, with!(vm => move || op(&vm)), move || {
                format!("{:?} {}", vm.status(), is_activated(vm.node_core()))
            })
        })
        .collect();
    // An aggregate slot changes only in a construct.
    let aggregate = AggregateVm1::<ComponentVm>::builder()
        .name("aggregate")
        .services(hub.clone(), NullDispatcher::new())
        .component_1(|| ComponentVm::new("slot"))
        .build()
        .unwrap();
    cases.push(case(
        "AggregateVm1::construct",
        with!(aggregate => move || Some(aggregate.construct())),
        move || {
            format!(
                "{:?} {}",
                aggregate.status(),
                aggregate.component_1().is_some()
            )
        },
    ));
    cases
}

#[test]
fn every_library_operation_inside_a_computed_is_refused_and_changes_nothing() {
    // R5.7, R16.7 (#2131 step 8; prototype: fix-r1, R16 library mutation)
    let _serial = serial();
    let hub = MessageHub::new();
    let cases: Vec<Case> = [
        composite_cases(&hub),
        keyed_cases(&hub),
        group_cases(&hub),
        tree_cases(&hub),
        model_cases(&hub),
        resource_cases(&hub),
        lifecycle_cases(&hub),
    ]
    .into_iter()
    .flatten()
    .collect();
    assert_eq!(cases.len(), 48);
    assert_refused(cases);
}

/// Runs each case inside a computed: the computed fails with the write
/// error, a fallible operation returns it, and nothing changes (R5.7,
/// R16.7).
pub(super) fn assert_refused(cases: impl IntoIterator<Item = Case>) {
    for Case {
        name,
        call,
        observe,
    } in cases
    {
        let before = observe();
        let w = TestVm::new("w");
        let results = Log::<bool>::default();
        let computed = w.computed(
            "c",
            with!(results => move || {
                if let Some(result) = call() {
                    results.push(is_write(&result));
                }
                0
            }),
        );
        w.activate();
        assert!(
            matches!(computed.try_get(), Err(ReactiveError::Write(_))),
            "{name}: the computed fails with the write error"
        );
        assert!(
            results.take().iter().all(|written| *written),
            "{name}: a fallible operation returns the write error"
        );
        assert_eq!(observe(), before, "{name}: nothing changed");
        take_reports();
    }
}

#[test]
fn a_delivery_that_a_computed_causes_records_nothing_into_it() {
    // R5.8, R16.7: W's computed calls V's helper; a hub observer of the
    // message reads W's state; the computed does not depend on it, and the
    // publication inside the frame reports one write error.
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let w = on_hub("w", &hub);
    let s = w.reactive().observable("s", 0).unwrap();
    let v_id = v.id();
    let _observer = hub.subscribe(with!(s => move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == v_id && message.property_name == "x" {
                let _ = s.get();
            }
        }
    }));
    let runs = Arc::new(AtomicUsize::new(0));
    w.reactive()
        .computed(
            "c",
            with!(v, runs => move || {
                runs.fetch_add(1, Ordering::SeqCst);
                v.node_core().notify_property_changed("x");
                1
            }),
        )
        .unwrap();
    take_reports();
    activate(&w);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let reports = take_reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains("inside an evaluation frame"));
    s.set(1).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert!(take_reports().is_empty());
}

#[test]
fn a_flush_inside_a_frame_reports_only_the_hand_written_publication() {
    // R16.7, R9.8: a helper call inside a frame flushes V's queued graph
    // announcement; that announcement is the graph's own, so only the
    // hand-written call is reported.
    let _serial = serial();
    let hub = MessageHub::new();
    let v = on_hub("v", &hub);
    let a = v.reactive().observable("a", 0).unwrap();
    v.reactive()
        .computed("b", with!(a => move || a.get() + 1))
        .unwrap();
    activate(&v);
    let w = on_hub("w", &hub);
    let s = w.reactive().observable("s", 0).unwrap();
    w.reactive()
        .computed(
            "c",
            with!(s, v => move || {
                let value = s.get();
                if value > 0 {
                    v.node_core().notify_property_changed("x");
                }
                value
            }),
        )
        .unwrap();
    activate(&w);
    let v_id = v.id();
    let _observer = hub.subscribe(with!(s => move |message| {
        if let Message::PropertyChanged(message) = message {
            if message.sender_id == v_id && message.property_name == "a" {
                s.set(1).unwrap();
            }
        }
    }));
    take_reports();
    a.set(1).unwrap();
    let reports = take_reports();
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(reports[0].contains("A library publication of v"));
}

#[test]
fn a_hub_send_from_a_computed_delivers_untracked() {
    // R5.8: a direct hub send inside a frame; its observers record nothing
    // into the frame, and it is no library publication, so nothing is
    // reported.
    let _serial = serial();
    let hub = MessageHub::new();
    let s_owner = on_hub("owner", &hub);
    let s = s_owner.reactive().observable("s", 0).unwrap();
    let _observer = hub.subscribe(with!(s => move |message| {
        if matches!(message, Message::Custom { .. }) {
            let _ = s.get();
        }
    }));
    let watch = Watch::new(
        &hub,
        with!(hub => move || {
            hub.send(Message::Custom {
                sender_id: 0,
                sender_name: "test".into(),
                name: "ping".to_string(),
            });
            1
        }),
    );
    assert_eq!(watch.c.get(), 1);
    s.set(1).unwrap();
    assert_eq!(watch.runs(), 0);
    assert!(take_reports().is_empty());
}
