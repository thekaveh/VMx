//! Activation (R4) and forwarding decorators (R3.8): the prototype's
//! `activation` file and the decorator case of `rules`, through
//! `vm.reactive()`.

use std::sync::{Arc, OnceLock};

use super::support::{panic_of, registered, serial, Log, Names};
use crate::reactive::{activate, take_reports, Computed, State};
use crate::{
    ComponentVm, ConstructionStatus, ForwardingComponentVm, Message, MessageHub, NullDispatcher,
    ObservableList, VmxError,
};

fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// A source view-model with state `n`, and a reader whose computed `twice`
/// reads it and logs `eval:<n>`.
struct Pair {
    hub: MessageHub,
    _source: ComponentVm,
    n: State<i32>,
    reader: ComponentVm,
    twice: Computed<i32>,
    log: Log,
}

fn pair(reader: ComponentVm, hub: &MessageHub) -> Pair {
    let source = on_hub("source", hub);
    let n = source.reactive().observable("n", 1).unwrap();
    let log = Log::new();
    let twice = reader
        .reactive()
        .computed(
            "twice",
            with!(n, log => move || {
                log.push(format!("eval:{}", n.get()));
                n.get() * 2
            }),
        )
        .unwrap();
    Pair {
        hub: hub.clone(),
        _source: source,
        n,
        reader,
        twice,
        log,
    }
}

/// Logs `status:<status>` for each status that the hub carries for `name`.
fn log_status(hub: &MessageHub, name: &'static str, log: &Log) -> crate::Subscription {
    hub.subscribe(with!(log => move |message| {
        if let Message::ConstructionStatusChanged(message) = message {
            if &*message.sender_name == name {
                log.push(format!("status:{:?}", message.status));
            }
        }
    }))
}

fn assert_constructing_then_baseline_then_hook(reader: ComponentVm, hub: &MessageHub) {
    let pair = pair(reader, hub);
    let log = pair.log.clone();
    pair.reader.on_construct(move || {
        log.push("on_construct");
        Ok(())
    });
    let _status = log_status(&pair.hub, "reader", &pair.log);
    let names = Names::of(&pair.hub);
    pair.n.set(2).unwrap();
    assert_eq!(names.take(), ["source.n"]);
    assert!(pair.log.take().is_empty());

    pair.reader.construct().unwrap();
    assert_eq!(
        pair.log.take(),
        [
            "status:Constructing",
            "eval:2",
            "on_construct",
            "status:Constructed"
        ]
    );
    pair.n.set(3).unwrap();
    assert_eq!(names.take(), ["source.n", "reader.twice"]);
    assert_eq!(pair.log.take(), ["eval:3"]);

    // A later construct takes no baseline again.
    pair.reader.destruct().unwrap();
    pair.reader.construct().unwrap();
    assert!(!pair.log.take().iter().any(|line| line.starts_with("eval")));
}

#[test]
fn trigger_a_activates_after_constructing_and_before_the_construct_hook() {
    // R4.2 a, R13.1 step 2 (prototype: activation)
    let _serial = serial();
    let hub = MessageHub::new();
    assert_constructing_then_baseline_then_hook(on_hub("reader", &hub), &hub);
}

#[test]
fn trigger_a_activates_after_constructing_and_before_the_hook_of_a_background_construct() {
    // R4.2 a, R13.1 step 2
    let _serial = serial();
    let hub = MessageHub::new();
    let reader = ComponentVm::builder()
        .name("reader")
        .services(hub.clone(), NullDispatcher::new())
        .background(true)
        .build()
        .unwrap();
    assert_constructing_then_baseline_then_hook(reader, &hub);
}

#[test]
fn trigger_b_activates_at_the_first_subscription_to_the_local_surface() {
    // R4.2 b (prototype: activation)
    let _serial = serial();
    let hub = MessageHub::new();
    let pair = pair(on_hub("reader", &hub), &hub);
    let names = Names::of(&hub);
    let local = pair.reader.property_changed();
    assert!(local.has_first_subscribe());
    pair.n.set(5).unwrap();
    assert_eq!(names.take(), ["source.n"]);
    assert!(!pair.reader.reactive().is_activated());

    let _first = local.subscribe(|_| {});
    assert_eq!(pair.log.take(), ["eval:5"]);
    let _second = pair.reader.property_changed().subscribe(|_| {});
    assert!(pair.log.take().is_empty());
    pair.n.set(6).unwrap();
    assert_eq!(names.take(), ["source.n", "reader.twice"]);

    // A collection's stream has no first-subscribe action.
    assert!(!ObservableList::<i32>::new(0)
        .property_changed()
        .has_first_subscribe());
}

#[test]
fn trigger_e_is_idempotent_and_does_nothing_once_the_disposal_started() {
    // R4.2 e, R4.3 (prototype: activation)
    let _serial = serial();
    let hub = MessageHub::new();
    let pair = pair(on_hub("reader", &hub), &hub);
    activate(&pair.reader);
    activate(&pair.reader);
    assert_eq!(pair.log.take(), ["eval:1"]);

    let other = on_hub("other", &hub);
    let other_log = Log::new();
    let n = pair.n.clone();
    other
        .reactive()
        .computed(
            "twice",
            with!(other_log => move || {
                other_log.push("eval");
                n.get() * 2
            }),
        )
        .unwrap();
    other.dispose().unwrap();
    activate(&other);
    assert!(!other.reactive().is_activated());
    let names = Names::of(&hub);
    pair.n.set(2).unwrap();
    assert_eq!(names.take(), ["source.n", "reader.twice"]);
    assert!(other_log.take().is_empty());
}

#[test]
fn activation_takes_silent_baselines_in_index_order() {
    // R4.1 step 3, R3.5 (prototype: activation)
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let reactive = vm.reactive();
    let log = Log::new();
    for name in ["c1", "c2", "c3"] {
        reactive
            .computed(name, with!(log => move || log.push(name)))
            .unwrap();
    }
    let names = Names::of(&vm.hub());
    let local = Log::new();
    let _local = vm
        .property_changed()
        .subscribe(with!(local => move |name| local.push(name)));
    assert_eq!(log.take(), ["c1", "c2", "c3"]);

    vm.construct().unwrap();
    assert!(log.take().is_empty());
    assert!(names.take().is_empty());
    // Constructing, then Constructed: no computed is announced.
    assert_eq!(
        local.take(),
        ["status", "is_constructed", "status", "is_constructed"]
    );
}

#[test]
fn a_failing_baseline_is_neither_reported_nor_announced_and_its_recovery_is_announced() {
    // R4.1 step 3, R16.3 (prototype: activation)
    let _serial = serial();
    let hub = MessageHub::new();
    let source = on_hub("source", &hub);
    let n = source.reactive().observable("n", -1).unwrap();
    let vm = on_hub("fragile", &hub);
    let value = vm
        .reactive()
        .computed(
            "value",
            with!(n => move || {
                assert!(n.get() >= 0, "negative");
                n.get()
            }),
        )
        .unwrap();
    let names = Names::of(&hub);

    activate(&vm);
    assert!(take_reports().is_empty());
    assert_eq!(
        panic_of(|| {
            value.get();
        }),
        "negative"
    );
    assert_eq!(value.try_get(), Err(VmxError::Other("negative".into())));
    assert!(take_reports().is_empty());
    assert!(names.take().is_empty());
    n.set(4).unwrap();
    assert_eq!(names.take(), ["source.n", "fragile.value"]);
    assert_eq!(value.get(), 4);
}

#[test]
fn an_activated_computed_evaluates_once_for_many_reads_and_again_only_after_a_change() {
    // R3.9 (prototype: activation)
    let _serial = serial();
    let hub = MessageHub::new();
    let pair = pair(on_hub("reader", &hub), &hub);
    let unrelated_vm = on_hub("unrelated", &hub);
    let unrelated = unrelated_vm.reactive().observable("n", 1).unwrap();
    activate(&pair.reader);
    pair.log.take();

    for _ in 0..5 {
        assert_eq!(pair.twice.get(), 2);
    }
    assert!(pair.log.take().is_empty());
    unrelated.set(7).unwrap();
    assert!(pair.log.take().is_empty());
    pair.n.set(3).unwrap();
    assert_eq!(pair.log.take(), ["eval:3"]);
    assert_eq!(pair.twice.get(), 6);
    assert!(pair.log.take().is_empty());
}

#[test]
fn activation_evaluates_each_computed_once_also_one_that_an_earlier_baseline_pulled() {
    // R4.1 step 3 (prototype: activation)
    let _serial = serial();
    let vm = ComponentVm::new("chain");
    let reactive = vm.reactive();
    let n = reactive.observable("n", 1).unwrap();
    let calls = Log::new();
    let low_slot: Arc<OnceLock<Computed<i32>>> = Arc::new(OnceLock::new());
    reactive
        .computed(
            "top",
            with!(calls, low_slot => move || {
                calls.push("top");
                low_slot.get().expect("filled").get() + 1
            }),
        )
        .unwrap();
    let low = reactive
        .computed(
            "low",
            with!(calls, n => move || {
                calls.push("low");
                n.get()
            }),
        )
        .unwrap();
    assert!(low_slot.set(low).is_ok());

    activate(&vm);
    assert_eq!(calls.take(), ["top", "low"]);
}

#[test]
fn a_computed_registered_on_an_activated_view_model_takes_a_silent_baseline_at_once() {
    // R4.3, R3.2
    let _serial = serial();
    let vm = ComponentVm::new("vm");
    let reactive = vm.reactive();
    let n = reactive.observable("n", 1).unwrap();
    activate(&vm);
    let names = Names::of(&vm.hub());
    let calls = Log::new();
    reactive
        .computed(
            "late",
            with!(calls, n => move || {
                calls.push("late");
                n.get() + 1
            }),
        )
        .unwrap();
    assert_eq!(calls.take(), ["late"]);
    assert!(names.take().is_empty());

    n.set(2).unwrap();
    assert_eq!(names.take(), ["vm.n", "vm.late"]);
}

#[test]
fn no_baseline_runs_while_a_view_model_is_made() {
    // R4.5, R3.10 (prototype: rules): a computed may read what the maker sets
    // after the registration.
    let _serial = serial();
    let filter: Arc<OnceLock<String>> = Arc::new(OnceLock::new());
    let calls = Log::new();
    let vm: ComponentVm = ComponentVm::builder()
        .name("search")
        .services(MessageHub::new(), NullDispatcher::new())
        .build()
        .unwrap();
    let path = vm
        .reactive()
        .observable("path", "/docs".to_string())
        .unwrap();
    let href = vm
        .reactive()
        .computed(
            "href",
            with!(calls, path, filter => move || {
                calls.push("href");
                format!("?path={}&q={}", path.get(), filter.get().expect("set"))
            }),
        )
        .unwrap();
    assert!(filter.set("open".into()).is_ok());
    assert_eq!(calls.len(), 0);

    vm.construct().unwrap();
    assert_eq!(calls.take(), ["href"]);
    assert_eq!(href.get(), "?path=/docs&q=open");
}

#[test]
fn a_computed_of_a_forwarding_decorator_follows_the_wrapped_view_model() {
    // R3.8, R4.2 a (prototype: rules, with state in place of the model and
    // without the effect)
    let _serial = serial();
    let hub = MessageHub::new();
    let wrapped = on_hub("wrapped", &hub);
    let value = wrapped.reactive().observable("value", 1).unwrap();
    let decorator = ForwardingComponentVm::new(wrapped.clone());
    let doubled = decorator
        .reactive()
        .computed("doubled", with!(value => move || value.get() * 2))
        .unwrap();
    let recorder = hub.record(64);
    let sent = || -> Vec<(usize, String)> {
        let sent = recorder
            .messages()
            .into_iter()
            .filter_map(|message| match message {
                Message::PropertyChanged(message) => {
                    Some((message.sender_id, message.property_name.to_string()))
                }
                _ => None,
            })
            .collect();
        recorder.clear();
        sent
    };

    decorator.construct().unwrap();
    assert!(wrapped.reactive().is_activated());
    assert_eq!(wrapped.status(), ConstructionStatus::Constructed);
    sent();
    value.set(5).unwrap();
    assert_eq!(
        sent(),
        [
            (wrapped.id(), "value".to_string()),
            (wrapped.id(), "doubled".to_string())
        ]
    );
    assert_eq!(doubled.get(), 10);
    // The decorator and the wrapped view-model share one name space.
    assert_eq!(registered(&wrapped.reactive()), ["doubled", "value"]);
    assert!(wrapped.reactive().observable("doubled", 0).is_err());

    decorator.dispose().unwrap();
    value.set(6).unwrap();
    assert!(sent().is_empty());
}
