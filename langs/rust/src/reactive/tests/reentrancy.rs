//! Re-entrancy with reactions (R12.9, R12.11, R9.2, R9.3, R6.10): ports
//! `attack-r1-reentrancy` and `attack-r2-reentrancy`. A reaction is never
//! re-entered by its own write, a run completes before the next run of the
//! same reaction starts, and every cleanup that a run returned runs once.
//! R7 of `attack-r1-reentrancy` (a command predicate) belongs to #2141, and
//! RR5 is in `reactions`.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::reactions::{cleanup, host};
use super::support::{serial, Log};
use crate::reactive::reactions::ReactionOptions;
use crate::reactive::{activate, State};
use crate::{ComponentVm, Message, MessageHub, NullDispatcher};

/// A view-model on `hub`.
fn on_hub(name: &str, hub: &MessageHub) -> ComponentVm {
    ComponentVm::with_services(name, hub.clone(), NullDispatcher::new())
}

/// Logs `<sender>.<name>` for each property change that `hub` delivers.
fn hub_names(hub: &MessageHub, log: &Log) -> crate::Subscription {
    hub.subscribe(with!(log => move |message| {
        if let Message::PropertyChanged(change) = message {
            log.push(format!("{}.{}", change.sender_name, change.property_name));
        }
    }))
}

/// An effect that sets `flag` on its first run and otherwise reads `other`.
fn normalizer(vm: &ComponentVm, flag: &State<bool>, other: &State<i32>, log: &Log) {
    vm.reactive()
        .effect(with!(flag, other, log => move || {
            let value = flag.get();
            log.push(format!("enter:{value}"));
            if value {
                log.push(format!("other:{}", other.get()));
            } else {
                flag.set(true).unwrap();
            }
            log.push(format!("exit:{value}"));
            None
        }))
        .detach();
}

const SEQUENTIAL: [&str; 5] = [
    "enter:false",
    "exit:false",
    "enter:true",
    "other:0",
    "exit:true",
];

#[test]
fn at_construct_the_first_run_completes_before_the_run_it_caused_starts() {
    // R12.9 (prototype: attack-r1 reentrancy R1a, R2)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("normalizer");
    let flag = vm.reactive().observable("flag", false).unwrap();
    let other = vm.reactive().observable("other", 0).unwrap();
    normalizer(&vm, &flag, &other, &log);
    vm.construct().unwrap();
    assert_eq!(log.take(), SEQUENTIAL);
    // R5.2: the effect keeps the reads of its latest run.
    other.set(1).unwrap();
    assert_eq!(log.take(), ["enter:true", "other:1", "exit:true"]);
}

#[test]
fn registered_while_constructed_the_first_run_completes_before_the_run_it_caused_starts() {
    // R12.9 (prototype: attack-r1 reentrancy R1b)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("normalizer");
    let flag = vm.reactive().observable("flag", false).unwrap();
    let other = vm.reactive().observable("other", 0).unwrap();
    vm.construct().unwrap();
    normalizer(&vm, &flag, &other, &log);
    assert_eq!(log.take(), SEQUENTIAL);
}

#[test]
fn every_cleanup_that_a_run_returned_runs_exactly_once() {
    // R12.3 (prototype: attack-r1 reentrancy R3)
    let _serial = serial();
    let opened = Log::<i32>::default();
    let closed = Log::<i32>::default();
    let (vm, n) = host("clamp", 0);
    vm.reactive()
        .effect(with!(n, opened, closed => move || {
            let value = n.get();
            if value == 0 {
                n.set(1).unwrap();
            }
            opened.push(value);
            let closed = closed.clone();
            Some(Box::new(move || closed.push(value)) as crate::reactive::reactions::Cleanup)
        }))
        .detach();
    vm.construct().unwrap();
    vm.destruct().unwrap();
    let (mut opened, mut closed) = (opened.take(), closed.take());
    opened.sort_unstable();
    closed.sort_unstable();
    assert_eq!(opened, [0, 1]);
    assert_eq!(closed, [0, 1]);
}

#[test]
fn an_immediate_handler_that_writes_what_its_select_reads_is_not_reentered() {
    // R12.9 (prototype: attack-r1 reentrancy R4)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("seeder", 0);
    vm.reactive()
        .reaction(
            with!(n => move || n.get()),
            with!(n, log => move |value: &i32, _: &i32| {
                log.push(format!("enter:{value}"));
                if *value == 0 {
                    n.set(1).unwrap();
                }
                log.push(format!("exit:{value}"));
            }),
            ReactionOptions {
                immediate: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["enter:0", "exit:0", "enter:1", "exit:1"]);
}

#[test]
fn a_hub_observer_that_writes_during_a_delivery_keeps_the_drain_fifo_and_lossless() {
    // R9.3 (prototype: attack-r1 reentrancy R5)
    let _serial = serial();
    let hub = MessageHub::new();
    let vm = on_hub("doubler", &hub);
    let a = vm.reactive().observable("a", 0).unwrap();
    let double = vm
        .reactive()
        .computed("double", with!(a => move || a.get() * 2))
        .unwrap();
    activate(&vm);
    let _writer = hub.subscribe(with!(a => move |message| {
        if let Message::PropertyChanged(change) = message {
            if change.property_name == "a" && a.peek() == 1 {
                a.set(2).unwrap();
            }
        }
    }));
    let seen = Log::new();
    let _reader = hub.subscribe(with!(a, double, seen => move |message| {
        if let Message::PropertyChanged(change) = message {
            seen.push(format!("{}={}/{}", change.property_name, a.peek(), double.get()));
        }
    }));
    a.set(1).unwrap();
    assert_eq!(seen.take(), ["a=2/4", "double=2/4", "a=2/4", "double=2/4"]);
}

/// A view-model whose effect mirrors `source` into `mirror` and then reads
/// `mirror_text`, a computed over `mirror`: the hub names and the effect's
/// reads after `source = 3`.
fn mirror_run() -> Vec<String> {
    let hub = MessageHub::new();
    let events = Log::new();
    let vm = on_hub("mirror", &hub);
    let source = vm.reactive().observable("source", 0).unwrap();
    let mirror = vm.reactive().observable("mirror", 0).unwrap();
    let text = vm
        .reactive()
        .computed(
            "mirror_text",
            with!(mirror => move || format!("m{}", mirror.get())),
        )
        .unwrap();
    vm.reactive()
        .effect(with!(source, mirror, text, events => move || {
            mirror.set(source.get() * 2).unwrap();
            // Read after the write: the run sees the settled value.
            events.push(format!("effect:{}", text.get()));
            None
        }))
        .detach();
    vm.construct().unwrap();
    let _names = hub.subscribe(with!(events => move |message| {
        if let Message::PropertyChanged(change) = message {
            events.push(format!("hub:{}", change.property_name));
        }
    }));
    events.take();
    source.set(3).unwrap();
    events.take()
}

#[test]
fn inside_a_run_a_write_settles_at_once_and_the_effect_runs_once_per_cause() {
    // R9.2, R12.9 (prototype: attack-r1 reentrancy R6a, R6b)
    let _serial = serial();
    assert_eq!(
        mirror_run(),
        ["hub:source", "effect:m6", "hub:mirror", "hub:mirror_text"]
    );
}

#[test]
fn a_custom_equality_that_writes_another_view_models_state_does_not_reenter_the_settle() {
    // R6.10, R16.7 (prototype: attack-r2 reentrancy RR1): the write inside
    // the equality is refused, and each change is announced once
    let _serial = serial();
    let hub = MessageHub::new();
    let names = Log::new();
    let audit = on_hub("audit", &hub);
    let comparisons = audit.reactive().observable("comparisons", 0).unwrap();
    let refused = Arc::new(AtomicUsize::new(0));
    let source = on_hub("source", &hub);
    let level = source.reactive().observable("level", 1.0_f64).unwrap();
    source
        .reactive()
        .computed_with(
            "rounded",
            with!(level => move || level.get().round()),
            with!(comparisons, refused => move |a: &f64, b: &f64| {
                if comparisons.set(comparisons.peek() + 1).is_err() {
                    refused.fetch_add(1, Ordering::SeqCst);
                }
                a == b
            }),
        )
        .unwrap();
    activate(&source);
    let _names = hub_names(&hub, &names);
    level.set(2.0).unwrap();
    let names = names.take();
    assert_eq!(names, ["source.level", "source.rounded"]);
    assert_eq!(comparisons.peek(), 0);
    assert!(refused.load(Ordering::SeqCst) > 0);
}

#[test]
fn a_state_equalitys_reads_are_no_dependencies_of_the_effect_that_writes_the_state() {
    // R6.10 (prototype: attack-r2 reentrancy RR2)
    let _serial = serial();
    let settings = ComponentVm::new("settings");
    let tolerance = settings
        .reactive()
        .observable("tolerance", 0.5_f64)
        .unwrap();
    let sensor = ComponentVm::new("sensor");
    let raw = sensor.reactive().observable("raw", 1.0_f64).unwrap();
    let display = ComponentVm::new("display");
    let shown = display
        .reactive()
        .observable_with(
            "shown",
            0.0_f64,
            with!(tolerance => move |a: &f64, b: &f64| (a - b).abs() < tolerance.get()),
        )
        .unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    display
        .reactive()
        .effect(with!(shown, raw, runs => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            // The equality runs inside this write.
            shown.set(raw.get()).unwrap();
            None
        }))
        .detach();
    display.construct().unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    tolerance.set(0.1).unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the tolerance is no dependency"
    );
    raw.set(3.0).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2);
}

#[test]
fn a_reaction_delivers_each_write_at_top_level_and_samples_two_writes_during_a_drain_once() {
    // R12.11 (prototype: attack-r2 reentrancy RR3): announcements stay
    // lossless, a reaction is level-triggered
    let _serial = serial();
    let hub = MessageHub::new();
    let toggle = |name: &'static str, deliveries: &Log| {
        let vm = on_hub(name, &hub);
        let hidden = vm.reactive().observable("hidden", false).unwrap();
        vm.reactive()
            .reaction(
                with!(hidden => move || hidden.get()),
                with!(deliveries => move |new: &bool, old: &bool| {
                    deliveries.push(format!("{old}->{new}"));
                }),
                ReactionOptions::default(),
            )
            .detach();
        vm.construct().unwrap();
        (vm, hidden)
    };
    let top_deliveries = Log::new();
    let (top, top_hidden) = toggle("top", &top_deliveries);
    top_hidden.set(true).unwrap();
    top_hidden.set(false).unwrap();
    let nested_deliveries = Log::new();
    let (nested, nested_hidden) = toggle("nested", &nested_deliveries);
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", 0).unwrap();
    let _writes = hub.subscribe(with!(nested_hidden => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "trigger" {
                nested_hidden.set(true).unwrap();
                nested_hidden.set(false).unwrap();
            }
        }
    }));
    let names = Log::new();
    let _names = hub_names(&hub, &names);
    go.set(1).unwrap();
    assert_eq!(top_deliveries.take(), ["false->true", "true->false"]);
    assert!(
        nested_deliveries.take().is_empty(),
        "sampled once, at the same value"
    );
    let nested_names: Vec<String> = names
        .take()
        .into_iter()
        .filter(|name| name.starts_with("nested."))
        .collect();
    assert_eq!(nested_names, ["nested.hidden", "nested.hidden"]);
    drop((top, nested));
}

#[test]
fn a_hub_observer_that_writes_during_a_drain_reads_another_view_models_computed_fresh() {
    // R9.3 (prototype: attack-r2 reentrancy RR4)
    let _serial = serial();
    let hub = MessageHub::new();
    let source = on_hub("source", &hub);
    let n = source.reactive().observable("n", 0).unwrap();
    let view = on_hub("view", &hub);
    let text = view
        .reactive()
        .computed("text", with!(n => move || format!("n={}", n.get())))
        .unwrap();
    activate(&view);
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", 0).unwrap();
    let reads = Log::new();
    let _observer = hub.subscribe(with!(n, text, reads => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "trigger" {
                n.set(5).unwrap();
                reads.push(text.get());
            }
        }
    }));
    go.set(1).unwrap();
    assert_eq!(reads.take(), ["n=5"]);
}

#[test]
fn a_start_inside_a_drain_runs_at_its_call_site_and_is_never_queued() {
    // R12.9: a registration while Constructed made by a hub observer during
    // a drain starts at once; the entries that its write queues come after
    let _serial = serial();
    let hub = MessageHub::new();
    let log = Log::new();
    let vm = on_hub("host", &hub);
    let n = vm.reactive().observable("n", 0).unwrap();
    vm.construct().unwrap();
    let trigger = on_hub("trigger", &hub);
    let go = trigger.reactive().observable("go", 0).unwrap();
    let reactive = vm.reactive();
    let _register = hub.subscribe(with!(reactive, n, log => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "trigger" {
                reactive
                    .effect(with!(n, log => move || {
                        let value = n.get();
                        log.push(format!("effect:{value}"));
                        if value == 0 {
                            n.set(1).unwrap();
                        }
                        cleanup(&log, format!("cleanup:{value}"))
                    }))
                    .detach();
                log.push("registered");
            }
            if &*change.sender_name == "host" {
                log.push(format!("hub:{}", change.property_name));
            }
        }
    }));
    go.set(1).unwrap();
    assert_eq!(
        log.take(),
        ["effect:0", "registered", "hub:n", "cleanup:0", "effect:1"]
    );
}
