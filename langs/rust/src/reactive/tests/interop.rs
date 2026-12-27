//! `read(source, name, get)` and announcement nodes (R15.3, R15.4, §6
//! question 1; #2136 step 8, step 9). The ports of the prototype's `interop`
//! cases (model assignment, status transition, `read()`) and `fix-r2` R15.2
//! (`read()` fresh in a hub observer, an expansion change), and `read()`
//! through and below forwarding decorators.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

use super::native::{count, on_hub, Watch};
use super::support::{serial, Log, Names};
use crate::reactive::diagnostics::{explain, ExplainEntry};
use crate::reactive::native::read;
use crate::reactive::{activate, set_development_diagnostics, Node, State};
use crate::{
    lock, AsyncRelayCommand, ComponentVm, ConstructionStatus, ExpandableState,
    ForwardingComponentVm, Message, MessageHub, NullDispatcher, ObservableList, VmxError,
};

/// The announcement node of (`vm`, `name`), held weakly; `None` when `vm`
/// has none. A decorator's nodes are not looked up.
fn announcement(vm: &ComponentVm, name: &str) -> Option<Weak<Node>> {
    let state = vm.core.with_reactive(|reactive| reactive.state.clone())?;
    let registry = lock(&state.registry);
    registry
        .announcements
        .get(&0)?
        .get(name)
        .map(|version| Arc::downgrade(&version.node))
}

/// A view-model that notifies `count` by hand (prototype `Legacy`).
#[derive(Clone)]
struct Legacy {
    vm: ComponentVm,
    count: Arc<AtomicI32>,
}

impl Legacy {
    fn new(name: &str, hub: &MessageHub) -> Self {
        Self {
            vm: on_hub(name, hub),
            count: Arc::new(AtomicI32::new(0)),
        }
    }

    fn count(&self) -> i32 {
        self.count.load(Ordering::SeqCst)
    }

    fn bump(&self) {
        self.count.fetch_add(1, Ordering::SeqCst);
        self.vm.notify_property_changed("count");
    }
}

/// A reactive view-model `reactive` on `hub` whose computed `doubled` is
/// `read(legacy, "count") * 2`, activated.
fn doubled(hub: &MessageHub, legacy: &Legacy) -> (ComponentVm, crate::reactive::Computed<i32>) {
    let reactive = on_hub("reactive", hub);
    let computed = reactive
        .reactive()
        .computed(
            "doubled",
            with!(legacy => move || read(&legacy.vm, "count", || legacy.count()).unwrap() * 2),
        )
        .unwrap();
    activate(&reactive);
    (reactive, computed)
}

// ── Prototype `interop`: native nodes come first (#2131 behavior) ──────────

#[test]
fn a_model_assignment_announces_model_and_modeled_hint_then_the_dependents() {
    // R15.2 (prototype interop, "a model assignment announces model and
    // modeledHint, then the dependents").
    let _serial = serial();
    let hub = MessageHub::new();
    let doc = ComponentVm::with_model(
        "doc",
        "draft".to_string(),
        hub.clone(),
        NullDispatcher::new(),
    )
    .with_model_hint(String::clone);
    let model = doc.clone();
    doc.reactive()
        .computed("upper", move || model.model().to_uppercase())
        .unwrap();
    activate(&doc);
    let names = Names::of(&hub);
    doc.set_model("final".to_string());
    assert_eq!(names.take(), ["doc.model", "doc.modeled_hint", "doc.upper"]);
}

#[test]
fn a_status_transition_publishes_its_status_before_a_dependent_computed() {
    // R15.2 (prototype interop, "a status transition publishes its status
    // message before a dependent computed").
    let _serial = serial();
    let hub = MessageHub::new();
    let doc = on_hub("doc", &hub);
    let status = doc.clone();
    doc.reactive()
        .computed("ready", move || status.is_constructed())
        .unwrap();
    activate(&doc);
    let recorder = hub.record(64);
    doc.construct().unwrap();
    let sent: Vec<String> = recorder
        .messages()
        .into_iter()
        .map(|message| match message {
            Message::ConstructionStatusChanged(message) => format!("status:{:?}", message.status),
            Message::PropertyChanged(message) => format!("hub:{}", message.property_name),
            _ => "other".to_string(),
        })
        .collect();
    assert_eq!(
        sent,
        ["status:Constructing", "status:Constructed", "hub:ready"]
    );
}

// ── Prototype `interop`: read() ─────────────────────────────────────────────

#[test]
fn a_reactive_view_model_follows_a_hand_notifying_one_through_read() {
    // R15.3, R15.4 (prototype interop, "a reactive view-model follows a
    // hand-notifying one through read()").
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = Legacy::new("legacy", &hub);
    let (_reactive, doubled) = doubled(&hub, &legacy);
    let names = Names::of(&hub);
    legacy.bump();
    assert_eq!(names.take(), ["legacy.count", "reactive.doubled"]);
    assert_eq!(doubled.get(), 2);
}

#[test]
fn once_the_source_registers_the_name_the_same_call_tracks_the_node() {
    // R15.4, R19.4 (prototype interop, "once the source registers the name,
    // the same call tracks the node"): no announcement node is made for a
    // registered name.
    let _serial = serial();
    let hub = MessageHub::new();
    let migrated = on_hub("migrated", &hub);
    let count = migrated.reactive().observable("count", 0).unwrap();
    let reactive = on_hub("reactive", &hub);
    reactive
        .reactive()
        .computed(
            "doubled",
            with!(migrated, count => move || read(&migrated, "count", || count.get()).unwrap() * 2),
        )
        .unwrap();
    activate(&reactive);
    assert!(announcement(&migrated, "count").is_none());
    let read = explain(&reactive, "doubled");
    assert_eq!(
        read,
        [ExplainEntry {
            owner: "migrated".to_string(),
            name: "count".to_string()
        }]
    );
    let names = Names::of(&hub);
    count.set(4).unwrap();
    assert_eq!(names.take(), ["migrated.count", "reactive.doubled"]);
}

#[test]
fn read_follows_the_change_streams_of_vmx_helpers_and_rejects_unknown_names() {
    // R15.3, R10.5 (prototype interop, "follows the change streams of VMx
    // helpers and rejects plain objects"): a plain value does not implement
    // `ReadSource`, so the Rust usage error is for a helper's unknown name,
    // returned before `get` runs.
    let _serial = serial();
    let hub = MessageHub::new();
    let expansion = ExpandableState::new();
    let command = AsyncRelayCommand::new(|_token| Ok(()));
    let item = on_hub("item", &hub);
    item.reactive()
        .computed(
            "open",
            with!(expansion => move || {
                read(&expansion, "is_expanded", || expansion.is_expanded()).unwrap()
            }),
        )
        .unwrap();
    item.reactive()
        .computed(
            "busy",
            with!(command => move || {
                read(&command, "is_executing", || command.is_executing()).unwrap()
            }),
        )
        .unwrap();
    activate(&item);
    let names = Names::of(&hub);
    expansion.expand();
    let running = command.execute_async();
    running.join().unwrap().unwrap();
    assert_eq!(names.take(), ["item.open", "item.busy", "item.busy"]);
    let unknown = read(&expansion, "isExpanded", || -> bool {
        panic!("get is not called for an unknown name")
    });
    assert!(matches!(unknown, Err(VmxError::InvalidArgument(text)) if text.contains("isExpanded")));
}

#[test]
fn read_records_the_resolved_node_whatever_the_getter_reads() {
    // R15.3: the name decides, not the getter: a native node of a library
    // object, a native node of a view-model (`is_constructed` is emitted only
    // on the VM-local stream, so an announcement node would not follow it),
    // and the node that a forwarding decorator's name resolves to on the
    // view-model it wraps.
    let _serial = serial();
    let hub = MessageHub::new();
    let list = ObservableList::<i32>::new(0);
    let vm = on_hub("vm", &hub);
    let legacy = Legacy::new("legacy", &hub);
    let forwarding = ForwardingComponentVm::new(legacy.vm.clone());
    let watch = Watch::new(
        &hub,
        with!(list, vm, forwarding => move || {
            read(&list, "items", || ()).unwrap();
            read(&vm, "is_constructed", || ()).unwrap();
            read(&forwarding, "count", || ()).unwrap();
        }),
    );
    list.push(1);
    assert_eq!(watch.runs(), 1, "the list's items");
    vm.construct().unwrap();
    assert_eq!(watch.runs(), 1, "the view-model's is_constructed");
    legacy.bump();
    assert_eq!(watch.runs(), 1, "the wrapped view-model's count");
}

// ── Prototype `fix-r2` R15.2 cases ──────────────────────────────────────────

#[test]
fn a_hub_observer_of_a_hand_notifying_view_model_reads_a_computed_over_it_fresh() {
    // R15.2, R15.3 (prototype fix-r2): the announcement node commits before
    // the hub message delivers.
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = Legacy::new("legacy", &hub);
    let (_reactive, doubled) = doubled(&hub, &legacy);
    let seen = Log::new();
    let legacy_id = legacy.vm.id();
    let _observer = hub.subscribe(with!(doubled, seen => move |message| {
        if message.sender_id() == legacy_id {
            seen.push(format!("doubled={}", doubled.get()));
        }
    }));
    legacy.bump();
    legacy.bump();
    assert_eq!(seen.take(), ["doubled=2", "doubled=4"]);
}

#[test]
fn an_expansion_change_commits_before_its_stream_delivers() {
    // R15.2 (prototype fix-r2): an `expansion_changes()` subscriber that
    // subscribed before the computed was activated reads it fresh.
    let _serial = serial();
    let hub = MessageHub::new();
    let expansion = ExpandableState::new();
    let item = on_hub("item", &hub);
    let open = item
        .reactive()
        .computed(
            "open",
            with!(expansion => move || {
                read(&expansion, "is_expanded", || expansion.is_expanded()).unwrap()
            }),
        )
        .unwrap();
    let seen = Log::<bool>::default();
    let _subscriber = expansion
        .expansion_changes()
        .subscribe(with!(open, seen => move |_| seen.push(open.get())));
    activate(&item);
    expansion.expand();
    expansion.collapse();
    assert_eq!(seen.take(), [true, false]);
}

// ── Announcement nodes (R15.3, §6 question 1, R17.1) ─────────────────────────

#[test]
fn a_dependency_taken_before_registration_is_bumped_by_the_graphs_own_announcement() {
    // §6 question 1: `read(n, "count")` before `n` registers `count` takes
    // the announcement node; the graph's announcement of the registered
    // `count` bumps it, and from then on the read follows the state.
    let _serial = serial();
    let hub = MessageHub::new();
    let n = on_hub("n", &hub);
    let slot: Arc<Mutex<Option<State<i32>>>> = Arc::default();
    let runs = Arc::new(AtomicUsize::new(0));
    let reader = on_hub("reader", &hub);
    let doubled = reader
        .reactive()
        .computed(
            "doubled",
            with!(n, slot, runs => move || {
                runs.fetch_add(1, Ordering::SeqCst);
                let count = read(&n, "count", || lock(&slot).as_ref().map_or(0, State::get));
                count.unwrap() * 2
            }),
        )
        .unwrap();
    activate(&reader);
    assert_eq!(runs.swap(0, Ordering::SeqCst), 1);
    assert!(announcement(&n, "count").is_some());

    let count = n.reactive().observable("count", 0).unwrap();
    *lock(&slot) = Some(count.clone());
    let names = Names::of(&hub);
    count.set(4).unwrap();
    assert_eq!(
        runs.swap(0, Ordering::SeqCst),
        1,
        "the announcement bumped it"
    );
    assert_eq!(names.take(), ["n.count", "reader.doubled"]);
    count.set(5).unwrap();
    assert_eq!(
        runs.swap(0, Ordering::SeqCst),
        1,
        "the read follows the state"
    );
    assert_eq!(doubled.get(), 10);
}

#[test]
fn an_announcement_node_does_not_activate_its_source_and_is_released_at_its_disposal() {
    // R15.3, R17.1, R17.2, R4.2 (b): the node's release hook is no
    // subscription, so the source's computed is not evaluated; at the
    // source's disposal the node loses its edges and nothing keeps it.
    let _serial = serial();
    let hub = MessageHub::new();
    let source = on_hub("source", &hub);
    let evaluations = Arc::new(AtomicUsize::new(0));
    source
        .reactive()
        .computed(
            "k",
            with!(evaluations => move || evaluations.fetch_add(1, Ordering::SeqCst)),
        )
        .unwrap();
    // The first subscription to the VM-local stream would activate it.
    let local = source.property_changed();
    assert!(local.has_first_subscribe());
    let watch = Watch::new(
        &hub,
        with!(source => move || read(&source, "x", || 1).unwrap()),
    );
    assert_eq!(evaluations.load(Ordering::SeqCst), 0, "not activated");
    assert!(local.has_first_subscribe());
    let node = announcement(&source, "x").expect("the read made the node");
    assert!(node.upgrade().is_some());

    source.dispose().unwrap();
    assert_eq!(source.status(), ConstructionStatus::Disposed);
    assert!(
        announcement(&source, "x").is_none(),
        "the table is released"
    );
    assert!(node.upgrade().is_none(), "no reader keeps the node");
    // R5.6: a read of a disposed source returns `get()` and records nothing.
    source.notify_property_changed("x");
    assert_eq!(watch.runs(), 0);
    assert_eq!(watch.c.get(), 1);
}

#[test]
fn every_emission_of_the_name_bumps_the_announcement_node_once() {
    // R15.3: each helper emission is one write; a name the reader did not
    // read changes nothing.
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = Legacy::new("legacy", &hub);
    let watch = Watch::new(
        &hub,
        with!(legacy => move || read(&legacy.vm, "count", || legacy.count()).unwrap()),
    );
    let names = Names::of(&hub);
    legacy.bump();
    assert_eq!((watch.runs(), count(&names.take(), "w.c")), (1, 1));
    legacy.vm.notify_property_changed("other");
    assert_eq!(watch.runs(), 0);
}

#[test]
fn every_library_source_resolves_its_native_node_names_and_rejects_others() {
    // R15.3: a library object's names are its native nodes; any other name
    // is the usage error, and `get` is not called.
    let _serial = serial();
    let hub = MessageHub::new();
    let source = crate::CompositeVm::<ComponentVm>::with_services(
        "source",
        hub.clone(),
        NullDispatcher::new(),
    );
    let form = crate::FormVm::new("form", 1);
    let root = crate::HierarchicalVm::new("root", 0);
    fn names<S: crate::reactive::ReadSource>(source: &S, names: &[&str]) -> Vec<bool> {
        let mut resolved: Vec<bool> = names
            .iter()
            .map(|name| read(source, name, || ()).is_ok())
            .collect();
        let unknown = read(source, "unknown", || -> bool {
            panic!("get is not called")
        });
        resolved.push(matches!(unknown, Err(VmxError::InvalidArgument(_))));
        resolved
    }
    let all = |resolved: Vec<bool>| resolved.into_iter().all(|ok| ok);
    assert!(all(names(&ExpandableState::new(), &["is_expanded"])));
    assert!(all(names(
        &crate::DiscriminatorVm::new(0),
        &["active_key", "modal_depth"]
    )));
    assert!(all(names(
        &form,
        &[
            "model",
            "is_dirty",
            "errors",
            "is_valid",
            "is_approving",
            "snapshot"
        ]
    )));
    assert!(all(names(&crate::DerivedProperty::new(0), &["value"])));
    assert!(all(names(
        &crate::SearchableState::new(vec![0], |_, _| true),
        &["search_term"]
    )));
    assert!(all(names(
        &crate::PagedComposition::new(vec![0], 1),
        &[
            "page_size",
            "is_paging_enabled",
            "page_count",
            "current_page_index",
            "items"
        ]
    )));
    assert!(all(names(
        &crate::TokenPagedComposition::<i32, i32>::new(None),
        &["items", "current_token", "has_more"]
    )));
    assert!(all(names(
        &crate::ServicedObservableCollection::<i32>::new(0),
        &["items"]
    )));
    assert!(all(names(
        &crate::KeyedServicedObservableCollection::<i32, i32>::new(0, |item| Ok(*item)),
        &["items"]
    )));
    let list = ObservableList::<i32>::new(0);
    assert!(all(names(&list, &["items"])));
    assert!(all(names(
        &crate::ReadOnlyObservableList::new(list),
        &["items"]
    )));
    assert!(all(names(
        &crate::ObservableDictionary::<i32, i32>::new(0, hub.clone()),
        &["items"]
    )));
    assert!(all(names(
        &crate::ObservableMultiDictionary::<i32, i32, i32>::new(0),
        &["items"]
    )));
    assert!(all(names(&crate::SelectionSet::<i32>::new(), &["items"])));
    assert!(all(names(&crate::ChangeSet::<i32>::new(), &["count"])));
    assert!(all(names(
        &crate::ChoiceState::new(vec![1, 2]).unwrap(),
        &["current", "options"]
    )));
    assert!(all(names(
        &AsyncRelayCommand::new(|_token| Ok(())),
        &["is_executing"]
    )));
    assert!(all(names(&crate::TreeSelection::new(&root), &["current"])));
    assert!(all(names(
        &crate::FilteredCompositeVm::new(source, |_: &ComponentVm| true),
        &["visible", "visible_count", "current"]
    )));
    assert!(all(names(
        &crate::ModalVm::new(0),
        &["is_dismissed", "result"]
    )));
}

#[test]
fn a_helper_call_inside_a_frame_bumps_no_announcement_node() {
    // R16.7, R6.2 (review P1): a getter that notifies `count` publishes
    // inside its evaluation frame, which commits nothing, so a reader of
    // (legacy, "count") is not run again.
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = on_hub("legacy", &hub);
    let reader = Watch::new(
        &hub,
        with!(legacy => move || read(&legacy, "count", || 1).unwrap()),
    );
    let notifier = on_hub("notifier", &hub);
    notifier
        .reactive()
        .computed(
            "n",
            with!(legacy => move || {
                legacy.notify_property_changed("count");
                1
            }),
        )
        .unwrap();
    activate(&notifier);
    assert_eq!(reader.runs(), 0);
    crate::reactive::take_reports();
}

#[test]
fn a_getter_that_notifies_the_name_it_reads_runs_once() {
    // R16.7, R6.2 (review P1b): before the fix the computed re-ran itself
    // through its own announcement node without bound. The probe stops
    // notifying after 20 runs, so a regression fails instead of hanging.
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = on_hub("legacy", &hub);
    let runs = Arc::new(AtomicUsize::new(0));
    let vm = on_hub("vm", &hub);
    vm.reactive()
        .computed(
            "x",
            with!(legacy, runs => move || {
                let run = runs.fetch_add(1, Ordering::SeqCst);
                let value = read(&legacy, "count", || 1).unwrap();
                if run < 20 {
                    legacy.notify_property_changed("count");
                }
                value
            }),
        )
        .unwrap();
    activate(&vm);
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    crate::reactive::take_reports();
}

#[test]
fn read_of_a_registered_name_records_its_node_whatever_the_getter_reads() {
    // R15.3, R15.4 (review item 5): the same call tracks the registered
    // state, or the activated computed, also when `get` returns a copy.
    let _serial = serial();
    let hub = MessageHub::new();
    let source = on_hub("source", &hub);
    let count = source.reactive().observable("count", 0).unwrap();
    let total = source
        .reactive()
        .computed("total", with!(count => move || count.get() + 1))
        .unwrap();
    activate(&source);
    let state = Watch::new(
        &hub,
        with!(source => move || read(&source, "count", || ()).unwrap()),
    );
    let computed = Watch::new(
        &hub,
        with!(source => move || read(&source, "total", || ()).unwrap()),
    );
    count.set(1).unwrap();
    assert_eq!((state.runs(), computed.runs()), (1, 1));
    assert_eq!(total.get(), 2);
    assert!(announcement(&source, "count").is_none());
}

// ── Forwarding decorators (R15.3, R3.8) ──────────────────────────────────────

#[test]
fn a_decorators_computed_over_the_wrapped_property_of_its_name_runs_once_per_change() {
    // R15.3: `read` of the wrapped name does not find the decorator's own
    // computed, and the graph's announcement of that computed is no change of
    // the wrapped property
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let hub = MessageHub::new();
    let legacy = Legacy::new("inner", &hub);
    let face = ForwardingComponentVm::new(legacy.vm.clone());
    let runs = Arc::new(AtomicUsize::new(0));
    let shown = face
        .reactive()
        .computed(
            "count",
            with!(legacy, runs => move || {
                runs.fetch_add(1, Ordering::SeqCst);
                read(&legacy.vm, "count", || legacy.count()).unwrap() * 2
            }),
        )
        .unwrap();
    activate(&face);
    assert_eq!(shown.try_get().unwrap(), 0);
    assert_eq!(runs.swap(0, Ordering::SeqCst), 1);
    let names = Names::of(&hub);
    legacy.bump();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(names.take(), ["inner.count", "inner.count"]);
    assert_eq!(shown.try_get().unwrap(), 2);
}

#[test]
fn an_emission_of_a_decorator_bumps_no_node_of_the_wrapped_view_model() {
    // R15.3; ports `test_a_send_of_a_decorator_bumps_no_node_of_the_wrapped
    // _view_model` and `test_an_automatic_announcement_of_a_decorator_bumps_no
    // _node_of_the_view_model` of the Python flavor. The decorator registers
    // the name first, and the reader still follows the wrapped property.
    let _serial = serial();
    let hub = MessageHub::new();
    let legacy = Legacy::new("inner", &hub);
    let face = ForwardingComponentVm::new(legacy.vm.clone());
    let own = face.reactive().observable("count", 7).unwrap();
    let watch = Watch::new(
        &hub,
        with!(legacy => move || read(&legacy.vm, "count", || legacy.count()).unwrap()),
    );
    face.notify_property_changed("count");
    own.set(8).unwrap();
    assert_eq!(watch.runs(), 0);
    legacy.bump();
    assert_eq!(watch.runs(), 1);
    assert_eq!(watch.c.get(), 1);
}

#[test]
fn a_read_through_a_decorator_follows_a_name_that_it_registers_later() {
    // R15.3, §6 question 1: the read took the announcement node of the
    // decorator, which the graph's announcement of the registered name bumps;
    // also through an outer decorator that passes the name on
    let _serial = serial();
    let hub = MessageHub::new();
    let decorator = ForwardingComponentVm::new(on_hub("n", &hub));
    let outer = ForwardingComponentVm::wrap(decorator.clone());
    let slot: Arc<Mutex<Option<State<i32>>>> = Arc::default();
    let count = with!(slot => move || lock(&slot).as_ref().map_or(0, State::get));
    let direct = Watch::new(
        &hub,
        with!(decorator, count => move || read(&decorator, "count", &count).unwrap()),
    );
    let through = Watch::new(
        &hub,
        with!(outer, count => move || read(&outer, "count", &count).unwrap()),
    );
    let state = decorator.reactive().observable("count", 0).unwrap();
    *lock(&slot) = Some(state.clone());
    for value in 1..=2 {
        state.set(value).unwrap();
        assert_eq!((direct.runs(), through.runs()), (1, 1));
        assert_eq!((direct.c.get(), through.c.get()), (value, value));
    }
    outer.notify_property_changed("count");
    assert_eq!((direct.runs(), through.runs()), (0, 1), "the outer's own");
}

#[test]
fn a_decorators_own_send_of_a_native_name_commits_the_wrapped_node() {
    // R15.1, R15.3; ports `test_a_decorators_own_send_of_a_native_name_commits
    // _the_wrapped_node` of the Python flavor. A Rust decorator overrides no
    // method, so the reader adds what the decorator changes.
    let _serial = serial();
    let hub = MessageHub::new();
    let doc = ComponentVm::with_model("doc", "a".to_string(), hub.clone(), NullDispatcher::new());
    let decorator = ForwardingComponentVm::new(doc.clone());
    let suffix = Arc::new(Mutex::new("!".to_string()));
    let shown = with!(decorator, suffix => move || decorator.model() + &*lock(&suffix));
    let direct = Watch::new(&hub, shown.clone());
    let bridged = Watch::new(
        &hub,
        with!(decorator, shown => move || read(&decorator, "model", &shown).unwrap()),
    );
    lock(&suffix).push('!');
    decorator.notify_property_changed("model");
    assert_eq!((direct.runs(), bridged.runs()), (1, 1));
    assert_eq!(
        (direct.c.get(), bridged.c.get()),
        ("a!!".into(), "a!!".into())
    );
    doc.set_model("b".to_string());
    assert_eq!(
        (direct.c.get(), bridged.c.get()),
        ("b!!".into(), "b!!".into())
    );
}
