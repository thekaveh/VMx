//! The construct and destruct sequences with reactions (R13.1, R13.2, R12.7,
//! R12.9, R9.6): ports `attack-r1-lifecycle`, `attack-r2-lifecycle`, the
//! failure cases of `reactions` and the R13.2 case of `fix-r2`, and checks
//! each call site of the starts: the inline transition, the reconstruct
//! without walks, the background completion and the deferred container walk.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::members::leaf;
use super::reactions::{cleanup, host, logging, reaction_count};
use super::support::{panic_of, serial, Log};
use crate::reactive::reactions::{Cleanup, ReactionOptions};
use crate::reactive::{set_development_diagnostics, take_reports, untracked};
use crate::{
    lock, ComponentVm, CompositeVm, ConstructionStatus, ManualDispatcher, Message, MessageHub,
    NullDispatcher, VmxError,
};

/// Logs `<sender>:<status>` for every status that `hub` publishes for
/// `names`.
fn statuses(hub: &MessageHub, names: &'static [&'static str], log: &Log) -> crate::Subscription {
    hub.subscribe(with!(log => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if names.contains(&&*change.sender_name) {
                log.push(format!("{}:{:?}", change.sender_name, change.status));
            }
        }
    }))
}

/// A view-model on `hub` with state `n`.
fn on_hub(name: &str, hub: &MessageHub) -> (ComponentVm, crate::reactive::State<i32>) {
    let vm = ComponentVm::with_services(name, hub.clone(), NullDispatcher::new());
    let n = vm.reactive().observable("n", 0).unwrap();
    (vm, n)
}

/// A setup that logs `<label>.start` and returns a cleanup that logs
/// `<label>.stop`.
fn setup(vm: &ComponentVm, label: &'static str, log: &Log) {
    vm.reactive()
        .while_constructed(with!(log => move || {
            log.push(format!("{label}.start"));
            cleanup(&log, format!("{label}.stop"))
        }))
        .detach();
}

// ── Construct (R13.1) ────────────────────────────────────────────────────────

#[test]
fn a_panicking_setup_stops_the_started_reactions_in_reverse_order_and_rolls_back() {
    // R12.7, R13.1 step 5, LIFE-014 (prototype: reactions construct and destruct failures case 1)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    setup(&vm, "S1", &log);
    setup(&vm, "S2", &log);
    vm.reactive()
        .while_constructed(|| panic!("S3 failed"))
        .detach();
    assert_eq!(panic_of(|| drop(vm.construct())), "S3 failed");
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(log.take(), ["S1.start", "S2.start", "S2.stop", "S1.stop"]);
    assert!(take_reports().is_empty());
}

#[test]
fn two_effects_that_write_each_others_inputs_overflow_the_construct_and_both_clean_up() {
    // R9.6, R12.9, R13.1 step 5 (prototype: fix-r2 L267): with the R19.13
    // override on, the drain after the second start overflows, and the
    // started reactions stop last in first out
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let log = Log::new();
    let runs = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    let vm = ComponentVm::new("pingpong");
    let a = vm.reactive().observable("a", 0).unwrap();
    let b = vm.reactive().observable("b", 0).unwrap();
    for (label, (read, write)) in [("first", (&a, &b)), ("second", (&b, &a))] {
        let runs = Arc::clone(&runs[usize::from(label == "second")]);
        vm.reactive()
            .effect(with!(read, write, log => move || {
                runs.fetch_add(1, Ordering::SeqCst);
                write.set(read.get() + 1).unwrap();
                cleanup(&log, label)
            }))
            .detach();
    }
    let error = vm.construct().unwrap_err();
    let VmxError::Other(text) = error else {
        panic!("the overflow error, as VmxError::Other until #2166");
    };
    assert!(text.matches("(pingpong):effect#").count() >= 2, "{text}");
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    let cleanups = log.take();
    assert_eq!(cleanups[cleanups.len() - 2..], ["second", "first"]);
    for (label, runs) in ["first", "second"].into_iter().zip(&runs) {
        let cleaned = cleanups.iter().filter(|cleanup| *cleanup == label).count();
        assert_eq!(
            cleaned,
            runs.load(Ordering::SeqCst),
            "every {label} cleanup ran once"
        );
    }
    assert_eq!(reaction_count(&vm.reactive()), 2);
}

#[test]
fn a_member_registered_by_a_first_run_or_a_setup_is_constructed_with_the_owner() {
    // R11.4, R13.1 (prototype: attack-r1 lifecycle L1a, L1b)
    let _serial = serial();
    let owner = ComponentVm::new("host");
    let late = ComponentVm::new("late");
    let set_up = ComponentVm::new("set_up");
    let reactive = owner.reactive();
    owner
        .reactive()
        .effect(with!(reactive, late => move || {
            reactive.member(&late).unwrap();
            None
        }))
        .detach();
    owner
        .reactive()
        .while_constructed(with!(reactive, set_up => move || {
            reactive.member(&set_up).unwrap();
            None
        }))
        .detach();
    owner.construct().unwrap();
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(late.status(), ConstructionStatus::Constructed);
    assert_eq!(set_up.status(), ConstructionStatus::Constructed);
}

#[test]
fn an_effect_that_registers_a_member_on_its_first_run_does_not_run_again_at_constructed() {
    // R5.7, R13.1 (prototype: attack-r1 lifecycle T1c)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let mode = vm.reactive().observable("mode", "a").unwrap();
    let child = ComponentVm::new("a");
    let reactive = vm.reactive();
    vm.reactive()
        .effect(with!(vm, reactive, mode, child, log => move || {
            log.push(format!("{}@{:?}", mode.get(), untracked(|| vm.status())));
            reactive.member(&child).unwrap();
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["a@Constructing"]);
}

#[test]
fn the_nested_construct_order_runs_each_members_hook_and_effect_before_the_owners_effect() {
    // R12.1, R13.1 (prototype: attack-r1 lifecycle L7)
    let _serial = serial();
    let log = Log::new();
    let part = |name: &'static str| {
        let vm = ComponentVm::new(name);
        vm.on_construct(with!(log => move || {
            log.push(format!("construct:{name}"));
            Ok(())
        }));
        vm.reactive()
            .effect(with!(log => move || {
                log.push(format!("effect:{name}"));
                None
            }))
            .detach();
        vm
    };
    let owner = part("owner");
    owner.reactive().member(&part("a")).unwrap();
    owner.reactive().member(&part("b")).unwrap();
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        [
            "construct:owner",
            "construct:a",
            "effect:a",
            "construct:b",
            "effect:b",
            "effect:owner"
        ]
    );
}

#[test]
fn a_first_reaction_registered_while_constructed_is_published_starts_at_once() {
    // R12.2: the reaction scope is open from step 5 on, also while
    // Constructed is being published
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let vm = ComponentVm::with_services("host", hub.clone(), NullDispatcher::new());
    let _published = hub.subscribe(with!(vm, log => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.status == ConstructionStatus::Constructed {
                let log = log.clone();
                let vm_status = vm.clone();
                vm.reactive()
                    .effect(move || {
                        log.push(format!("first@{:?}", untracked(|| vm_status.status())));
                        None
                    })
                    .detach();
            }
        }
    }));
    vm.construct().unwrap();
    vm.reactive()
        .effect(with!(log => move || {
            log.push("second");
            None
        }))
        .detach();
    assert_eq!(log.take(), ["first@Constructed", "second"]);
}

#[test]
fn a_construct_inside_a_drain_delivers_what_its_starts_queued_before_constructed() {
    // R9.8, R12.9, R13.1 steps 5 and 6: inside a drain, the writes of the
    // starts only queue their announcements; the producer flush delivers
    // them before Constructed is published
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let (vm, n) = on_hub("host", &hub);
    vm.reactive()
        .effect(with!(n => move || {
            n.set(1).unwrap();
            None
        }))
        .detach();
    let (trigger, go) = on_hub("trigger", &hub);
    let _construct = hub.subscribe(with!(vm => move |message| {
        if let Message::PropertyChanged(change) = message {
            if &*change.sender_name == "trigger" {
                vm.construct().unwrap();
            }
        }
    }));
    let _order = hub.subscribe(with!(log => move |message| match message {
        Message::PropertyChanged(change) if &*change.sender_name == "host" => {
            log.push(format!("host.{}", change.property_name));
        }
        Message::ConstructionStatusChanged(change) if &*change.sender_name == "host" => {
            log.push(format!("host:{:?}", change.status));
        }
        _ => {}
    }));
    go.set(1).unwrap();
    assert_eq!(
        log.take(),
        ["host:Constructing", "host.n", "host:Constructed"]
    );
    drop(trigger);
}

#[test]
fn a_reconstruct_stops_removes_and_restarts_the_reactions_in_order() {
    // R12.7, R12.10, R13.1, R13.2 (prototype: attack-r2 lifecycle LC5; the
    // owner has a member, so both phases walk it)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let _statuses = statuses(&hub, &["owner"], &log);
    let owner = ComponentVm::with_services("owner", hub.clone(), NullDispatcher::new());
    owner
        .reactive()
        .effect(with!(log => move || {
            log.push("instance.start");
            cleanup(&log, "instance.stop")
        }))
        .detach();
    let registrations = Arc::new(AtomicUsize::new(0));
    let reactive = owner.reactive();
    owner.on_construct(with!(log, reactive, registrations => move || {
        log.push("construct:owner");
        let copy = registrations.fetch_add(1, Ordering::SeqCst) + 1;
        reactive
            .effect(with!(log => move || {
                log.push(format!("scoped{copy}.start"));
                cleanup(&log, format!("scoped{copy}.stop"))
            }))
            .detach();
        Ok(())
    }));
    owner.on_destruct(with!(log => move || {
        log.push("destruct:owner");
        Ok(())
    }));
    owner
        .reactive()
        .member(&leaf("member", &hub, &log))
        .unwrap();
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        [
            "owner:Constructing",
            "construct:owner",
            "construct:member",
            "instance.start",
            "scoped1.start",
            "owner:Constructed"
        ]
    );
    owner.reconstruct().unwrap();
    assert_eq!(
        log.take(),
        [
            "owner:Destructing",
            "scoped1.stop",
            "instance.stop",
            "destruct:member",
            "destruct:owner",
            "owner:Destructed",
            "owner:Constructing",
            "construct:owner",
            "construct:member",
            "instance.start",
            "scoped2.start",
            "owner:Constructed"
        ]
    );
    assert_eq!(
        reaction_count(&owner.reactive()),
        2,
        "the first construct's reaction was removed"
    );
}

#[test]
fn a_reconstruct_without_walks_starts_the_reactions_before_constructed() {
    // R13.1 step 5, R13.2: the hook-only reconstruct (no member)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let _statuses = statuses(&hub, &["host"], &log);
    let vm = ComponentVm::with_services("host", hub.clone(), NullDispatcher::new());
    vm.reactive()
        .effect(with!(log => move || {
            log.push("start");
            cleanup(&log, "stop")
        }))
        .detach();
    vm.construct().unwrap();
    log.take();
    vm.reconstruct().unwrap();
    assert_eq!(
        log.take(),
        [
            "host:Destructing",
            "stop",
            "host:Destructed",
            "host:Constructing",
            "start",
            "host:Constructed"
        ]
    );
}

#[test]
fn a_reconstruct_without_walks_whose_start_fails_rolls_back_to_destructed() {
    // R13.1 step 5, LIFE-014: the panic resumes after the rollback
    let _serial = serial();
    let fail = Arc::new(AtomicBool::new(false));
    let vm = ComponentVm::new("host");
    vm.reactive()
        .while_constructed(with!(fail => move || {
            if fail.load(Ordering::SeqCst) {
                panic!("restart failed");
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    fail.store(true, Ordering::SeqCst);
    assert_eq!(panic_of(|| drop(vm.reconstruct())), "restart failed");
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    fail.store(false, Ordering::SeqCst);
    vm.construct().unwrap();
}

#[test]
fn a_reconstruct_without_walks_whose_start_overflows_returns_the_error() {
    // R9.6, R13.1 step 5: an effect that keeps writing what it read
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let vm = ComponentVm::new("host");
    let on = vm.reactive().observable("on", false).unwrap();
    let count = vm.reactive().observable("count", 0).unwrap();
    vm.reactive()
        .effect(with!(on, count => move || {
            if on.get() {
                count.set(count.get() + 1).unwrap();
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert!(on.set(true).is_err(), "the write's drain overflows");
    assert!(matches!(vm.reconstruct(), Err(VmxError::Other(text)) if text.contains(":effect#")));
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
}

// ── The background and deferred paths (R13.1 step 5) ─────────────────────────

/// A background view-model on `manual`, with `hub`.
fn background(
    name: &str,
    hub: &MessageHub,
    manual: &ManualDispatcher,
) -> ComponentVm<(), ManualDispatcher> {
    ComponentVm::builder()
        .name(name)
        .services(hub.clone(), manual.clone())
        .background(true)
        .build()
        .unwrap()
}

#[test]
fn a_background_view_model_starts_its_reactions_before_constructed_and_stops_them_on_the_calling_thread(
) {
    // R12.1, R13.1 step 5, R13.2 step 3
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["host"], &log);
    let vm = background("host", &hub, &manual);
    vm.reactive()
        .effect(with!(vm, log => move || {
            log.push(format!("start@{:?}", untracked(|| vm.status())));
            let (vm, log) = (vm.clone(), log.clone());
            Some(Box::new(move || log.push(format!("stop@{:?}", untracked(|| vm.status())))) as Cleanup)
        }))
        .detach();
    vm.construct().unwrap();
    manual.drain_background();
    assert_eq!(
        log.take(),
        ["host:Constructing"],
        "nothing starts before the hook ran"
    );
    manual.drain_foreground();
    assert_eq!(log.take(), ["start@Constructing", "host:Constructed"]);
    vm.destruct().unwrap();
    assert_eq!(log.take(), ["host:Destructing", "stop@Destructing"]);
    manual.drain();
    assert_eq!(log.take(), ["host:Destructed"]);
}

#[test]
fn a_background_start_that_fails_rolls_back_and_reaches_the_background_errors() {
    // R13.1 step 5: a fixed message on the background path (inference)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["host"], &log);
    let vm = background("host", &hub, &manual);
    vm.reactive()
        .while_constructed(with!(log => move || cleanup(&log, "first.stop")))
        .detach();
    vm.reactive()
        .while_constructed(|| panic!("setup failed"))
        .detach();
    let errors: Arc<Mutex<Vec<VmxError>>> = Arc::default();
    let _errors = vm
        .background_errors()
        .subscribe(with!(errors => move |error: VmxError| lock(&errors).push(error)));
    vm.construct().unwrap();
    manual.drain();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(
        log.take(),
        ["host:Constructing", "first.stop", "host:Destructed"]
    );
    assert_eq!(
        *lock(&errors),
        [VmxError::Other("reaction start panicked".to_string())]
    );
}

#[test]
fn a_deferred_container_walk_starts_the_reactions_before_constructed() {
    // R13.1 step 5: the settle of a walk that waited on a background child
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["list"], &log);
    let child = background("child", &hub, &manual);
    let list = CompositeVm::<ComponentVm<(), ManualDispatcher>, ManualDispatcher>::with_services(
        "list",
        hub.clone(),
        manual.clone(),
    );
    list.add(child).unwrap();
    list.reactive()
        .effect(with!(list, log => move || {
            log.push(format!("effect:{:?}", list.status()));
            None
        }))
        .detach();
    list.construct().unwrap();
    assert_eq!(log.take(), ["list:Constructing"], "the walk waits");
    manual.drain();
    assert_eq!(
        log.take(),
        [
            "effect:Constructing",
            "list:Constructed",
            "effect:Constructed"
        ]
    );
}

#[test]
fn a_deferred_container_walk_whose_start_fails_rolls_back_and_reports() {
    // R13.1 step 5 on the deferred path
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["list"], &log);
    let list = CompositeVm::<ComponentVm<(), ManualDispatcher>, ManualDispatcher>::with_services(
        "list",
        hub.clone(),
        manual.clone(),
    );
    list.add(background("child", &hub, &manual)).unwrap();
    list.reactive().effect(|| panic!("start failed")).detach();
    let errors: Arc<Mutex<Vec<VmxError>>> = Arc::default();
    let _errors = list
        .background_errors()
        .subscribe(with!(errors => move |error: VmxError| lock(&errors).push(error)));
    list.construct().unwrap();
    manual.drain();
    assert_eq!(list.status(), ConstructionStatus::Destructed);
    assert_eq!(log.take(), ["list:Constructing", "list:Destructed"]);
    assert_eq!(
        *lock(&errors),
        [VmxError::Other("reaction start panicked".to_string())]
    );
}

/// A composite `list` that constructs added children, with the setup `first`
/// and then a setup that adds the background child that it returns.
fn list_with_a_late_child(
    hub: &MessageHub,
    manual: &ManualDispatcher,
    log: &Log,
) -> (
    CompositeVm<ComponentVm<(), ManualDispatcher>, ManualDispatcher>,
    ComponentVm<(), ManualDispatcher>,
) {
    let list = CompositeVm::with_services("list", hub.clone(), manual.clone());
    list.set_auto_construct_on_add(true);
    let late = background("late", hub, manual);
    let reactive = list.reactive();
    reactive
        .while_constructed(with!(log => move || {
            log.push("first.start");
            cleanup(&log, "first.stop")
        }))
        .detach();
    reactive
        .while_constructed(with!(list, late, log => move || {
            list.add(late.clone()).unwrap();
            log.push("add.start");
            cleanup(&log, "add.stop")
        }))
        .detach();
    (list, late)
}

#[test]
fn a_child_that_a_start_adds_joins_the_construct_of_its_container() {
    // R13.1 step 5, spec/06 §5.1: the commit step follows the starts, so the
    // container waits for the child as for any late child
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["list", "late"], &log);
    let (list, _late) = list_with_a_late_child(&hub, &manual, &log);
    list.construct().unwrap();
    assert_eq!(list.status(), ConstructionStatus::Constructing);
    manual.drain();
    assert_eq!(
        log.take(),
        [
            "list:Constructing",
            "first.start",
            "late:Constructing",
            "add.start",
            "late:Constructed",
            "list:Constructed"
        ]
    );
}

#[test]
fn a_late_child_that_fails_after_the_starts_stops_them_and_rolls_the_container_back() {
    // R12.7, R13.1 step 5, LIFE-014
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let _statuses = statuses(&hub, &["list", "late"], &log);
    let (list, late) = list_with_a_late_child(&hub, &manual, &log);
    late.on_construct(|| Err(VmxError::Other("late failed".to_string())));
    let errors: Arc<Mutex<Vec<VmxError>>> = Arc::default();
    let _errors = list
        .background_errors()
        .subscribe(with!(errors => move |error: VmxError| lock(&errors).push(error)));
    list.construct().unwrap();
    manual.drain();
    assert_eq!(
        log.take(),
        [
            "list:Constructing",
            "first.start",
            "late:Constructing",
            "add.start",
            "late:Destructed",
            "add.stop",
            "first.stop",
            "list:Destructed"
        ]
    );
    assert_eq!(lock(&errors).len(), 1);
    // The next construct starts them again: the scope closed with the rollback.
    late.on_construct(|| Ok(()));
    list.remove(&late).unwrap();
    list.construct().unwrap();
    manual.drain();
    assert_eq!(list.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_start_that_disposes_its_container_commits_nothing() {
    // R13.3 step 1, LIFE-015: the commit step does not run after the disposal
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let _statuses = statuses(&hub, &["list"], &log);
    let list =
        CompositeVm::<ComponentVm>::with_services("list", hub.clone(), NullDispatcher::new());
    list.add(leaf("child", &hub, &log)).unwrap();
    list.reactive()
        .while_constructed(with!(list, log => move || {
            list.dispose().unwrap();
            cleanup(&log, "stop")
        }))
        .detach();
    list.construct().unwrap();
    assert_eq!(list.status(), ConstructionStatus::Disposed);
    assert_eq!(
        log.take(),
        [
            "list:Constructing",
            "construct:child",
            "dispose:child",
            "list:Disposed",
            "stop"
        ]
    );
}

// ── Destruct (R13.2) ─────────────────────────────────────────────────────────

#[test]
fn a_failing_destruct_hook_rolls_back_and_restarts_the_stopped_effect_once() {
    // R13.2 (prototype: reactions construct and destruct failures case 2)
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.on_destruct(with!(n => move || {
        n.set(42).unwrap();
        Err(VmxError::Other("destruct failed".to_string()))
    }));
    vm.reactive()
        .effect(with!(vm, n, log => move || {
            log.push(format!("effect:{}@{:?}", n.get(), untracked(|| vm.status())));
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert!(vm.destruct().is_err());
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(
        log.take(),
        ["effect:0@Constructing", "effect:42@Constructed"]
    );
    n.set(43).unwrap();
    assert_eq!(log.take(), ["effect:43@Constructed"]);
}

#[test]
fn a_member_that_fails_to_destruct_restarts_the_owners_reactions() {
    // R13.2 (prototype: reactions construct and destruct failures case 3)
    let _serial = serial();
    let log = Log::new();
    let owner = ComponentVm::new("owner");
    let member = ComponentVm::new("fragile");
    member.on_destruct(|| Err(VmxError::Other("member destruct failed".to_string())));
    owner.reactive().member(&member).unwrap();
    setup(&owner, "setup", &log);
    owner.construct().unwrap();
    assert!(owner.destruct().is_err());
    assert_eq!(owner.status(), ConstructionStatus::Constructed);
    assert_eq!(log.take(), ["setup.start", "setup.stop", "setup.start"]);
}

#[test]
fn a_reaction_registered_during_a_destruct_that_fails_starts_when_the_rollback_is_published() {
    // R12.2, R13.2: it waits while the scope is closed
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let _statuses = statuses(&hub, &["host"], &log);
    let (vm, n) = on_hub("host", &hub);
    let reactive = vm.reactive();
    vm.on_destruct(with!(reactive, n, log => move || {
        logging(&reactive, "late", &n, &log).detach();
        Err(VmxError::Other("destruct failed".to_string()))
    }));
    vm.construct().unwrap();
    log.take();
    assert!(vm.destruct().is_err());
    assert_eq!(
        log.take(),
        ["host:Destructing", "host:Constructed", "late:0"]
    );
}

#[test]
fn a_restart_that_fails_is_reported_and_the_destruct_still_rolls_back() {
    // R13.2: a failing restart goes to the stream-fed route
    let _serial = serial();
    let starts = Arc::new(AtomicUsize::new(0));
    let vm = ComponentVm::new("host");
    vm.on_destruct(|| Err(VmxError::Other("destruct failed".to_string())));
    vm.reactive()
        .while_constructed(with!(starts => move || {
            if starts.fetch_add(1, Ordering::SeqCst) == 1 {
                panic!("restart failed");
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    assert_eq!(
        vm.destruct(),
        Err(VmxError::Other("destruct failed".to_string()))
    );
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(take_reports(), ["restart failed"]);
}

#[test]
fn a_whole_constructed_setup_that_the_destruct_tore_down_runs_again_after_the_rollback() {
    // R13.2 (prototype: fix-r2 L176)
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    vm.on_destruct(|| Err(VmxError::Other("destruct failed".to_string())));
    setup(&vm, "setup", &log);
    vm.construct().unwrap();
    assert!(vm.destruct().is_err());
    assert_eq!(log.take(), ["setup.start", "setup.stop", "setup.start"]);
}

#[test]
fn an_owners_cleanups_run_while_the_member_it_used_is_still_constructed() {
    // R13.2 step 3 (prototype: attack-r2 lifecycle LC1, LC2)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let owner = ComponentVm::with_services("owner", hub.clone(), NullDispatcher::new());
    let connection = leaf("connection", &hub, &log);
    owner.reactive().member(&connection).unwrap();
    owner
        .reactive()
        .effect(with!(connection, log => move || {
            log.push(format!("subscribe@{:?}", connection.status()));
            let (connection, log) = (connection.clone(), log.clone());
            Some(Box::new(move || {
                log.push(format!("unsubscribe@{:?}", untracked(|| connection.status())));
            }) as Cleanup)
        }))
        .detach();
    owner
        .reactive()
        .while_constructed(with!(connection, log => move || {
            log.push(format!("setup@{:?}", connection.status()));
            let (connection, log) = (connection.clone(), log.clone());
            Some(Box::new(move || {
                log.push(format!("teardown@{:?}", connection.status()));
            }) as Cleanup)
        }))
        .detach();
    owner.construct().unwrap();
    owner.destruct().unwrap();
    assert_eq!(
        log.take(),
        [
            "construct:connection",
            "subscribe@Constructed",
            "setup@Constructed",
            "teardown@Constructed",
            "unsubscribe@Constructed",
            "destruct:connection"
        ]
    );
}

#[test]
fn no_effect_runs_during_the_destructing_delivery() {
    // R13.2 step 2 (prototype: attack-r1 lifecycle L2, T2): an effect that
    // reads `is_constructed`, and one registered inside the destruct hook
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let (vm, n) = on_hub("host", &hub);
    vm.reactive()
        .effect(with!(vm, log => move || {
            log.push(format!("{}@{:?}", vm.is_constructed(), untracked(|| vm.status())));
            None
        }))
        .detach();
    let _writer = hub.subscribe(with!(n => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.status == ConstructionStatus::Destructing {
                // A change while paused marks the effect dirty, nothing more.
                n.set(n.peek() + 1).unwrap();
            }
        }
    }));
    let registered = Arc::new(AtomicBool::new(false));
    let reactive = vm.reactive();
    vm.on_destruct(with!(reactive, registered, n, log => move || {
        if !registered.swap(true, Ordering::SeqCst) {
            logging(&reactive, "late", &n, &log).detach();
        }
        Ok(())
    }));
    vm.reactive()
        .effect(with!(vm, n, log => move || {
            n.get();
            log.push(format!("reader@{:?}", untracked(|| vm.status())));
            None
        }))
        .detach();
    vm.construct().unwrap();
    vm.destruct().unwrap();
    let runs = log.take();
    assert!(
        !runs
            .iter()
            .any(|run| run.ends_with("@Destructing") || run.ends_with("@Destructed")),
        "{runs:?}"
    );
    assert_eq!(
        runs,
        [
            "false@Constructing",
            "reader@Constructing",
            "true@Constructed"
        ]
    );
}

#[test]
fn members_destruct_in_reverse_order_before_the_owners_destruct_hook() {
    // R13.2 step 4 (prototype: attack-r1 lifecycle L3)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let open = Arc::new(AtomicBool::new(false));
    let owner = ComponentVm::with_services("owner", hub.clone(), NullDispatcher::new());
    owner.on_construct(with!(log, open => move || {
        open.store(true, Ordering::SeqCst);
        log.push("construct:owner");
        Ok(())
    }));
    owner.on_destruct(with!(log, open => move || {
        open.store(false, Ordering::SeqCst);
        log.push("destruct:owner");
        Ok(())
    }));
    owner.reactive().member(&leaf("first", &hub, &log)).unwrap();
    let second = leaf("second", &hub, &log);
    second.on_destruct(with!(log, open => move || {
        log.push("destruct:second");
        if open.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(VmxError::Other("the owner closed its connection".to_string()))
        }
    }));
    owner.reactive().member(&second).unwrap();
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        ["construct:owner", "construct:first", "construct:second"]
    );
    owner.destruct().unwrap();
    assert_eq!(
        log.take(),
        ["destruct:second", "destruct:first", "destruct:owner"]
    );
}

#[test]
fn a_member_constructed_before_its_owner_or_destructed_on_its_own_follows_the_owner() {
    // R11.4, R13.1, R13.2 (prototype: attack-r1 lifecycle L4, L5)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let owner = ComponentVm::new("owner");
    let early = leaf("early", &hub, &log);
    owner.reactive().member(&early).unwrap();
    early.construct().unwrap();
    owner.construct().unwrap();
    owner.destruct().unwrap();
    owner.construct().unwrap();
    assert_eq!(
        log.take(),
        ["construct:early", "destruct:early", "construct:early"]
    );
    early.destruct().unwrap();
    owner.destruct().unwrap();
    owner.construct().unwrap();
    assert_eq!(log.take(), ["destruct:early", "construct:early"]);
    assert_eq!(early.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_member_registered_by_another_members_destruct_hook_is_constructed_at_the_next_construct() {
    // R11.4 (prototype: attack-r2 lifecycle LC4)
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let owner = ComponentVm::new("owner");
    let first = leaf("first", &hub, &log);
    let late = leaf("late", &hub, &log);
    let reactive = owner.reactive();
    first.on_destruct(with!(log, reactive, late => move || {
        log.push("destruct:first");
        reactive.member(&late).unwrap();
        Ok(())
    }));
    owner.reactive().member(&first).unwrap();
    owner.construct().unwrap();
    owner.destruct().unwrap();
    assert_eq!(late.status(), ConstructionStatus::Destructed);
    owner.construct().unwrap();
    assert_eq!(late.status(), ConstructionStatus::Constructed);
    assert_eq!(
        log.take(),
        [
            "construct:first",
            "destruct:first",
            "construct:first",
            "construct:late"
        ]
    );
}

#[test]
fn a_lifecycle_call_in_a_teardown_at_disposal_fails_as_during_the_cascade() {
    // R13.3 step 2, spec/02 §7.2: hook admission closes for the teardowns
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    vm.on_destruct(with!(log => move || {
        log.push("destruct hook");
        Ok(())
    }));
    vm.reactive()
        .while_constructed(with!(vm, log => move || {
            let (vm, log) = (vm.clone(), log.clone());
            Some(Box::new(move || log.push(format!("{:?}", vm.destruct()))) as Cleanup)
        }))
        .detach();
    vm.construct().unwrap();
    vm.dispose().unwrap();
    let logged = log.take();
    assert_eq!(logged.len(), 1, "{logged:?}");
    assert!(
        logged[0].starts_with("Err(InvalidLifecycleTransition"),
        "{logged:?}"
    );
    assert_eq!(vm.status(), ConstructionStatus::Disposed);
}

#[test]
fn library_calls_inside_an_effect_add_no_hidden_dependency() {
    // R5.7 (prototype: attack-r1 lifecycle T1a, T1b)
    let _serial = serial();
    let item = ComponentVm::new("item");
    let done = item.reactive().observable("done", false).unwrap();
    let runs = Arc::new(AtomicUsize::new(0));
    let host = ComponentVm::new("host");
    host.reactive()
        .effect(with!(item, done, runs => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            if done.get() {
                item.dispose().unwrap();
            }
            None
        }))
        .detach();
    host.construct().unwrap();
    done.set(true).unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2, "the first run, then `done`");

    let child = ComponentVm::new("child");
    child.reactive().member(&ComponentVm::new("leaf")).unwrap();
    let constructs = Arc::new(AtomicUsize::new(0));
    let owner = ComponentVm::new("owner");
    owner
        .reactive()
        .effect(with!(child, constructs => move || {
            constructs.fetch_add(1, Ordering::SeqCst);
            child.construct().unwrap();
            None
        }))
        .detach();
    owner.construct().unwrap();
    child.destruct().unwrap();
    assert_eq!(constructs.load(Ordering::SeqCst), 1);
    assert_eq!(child.status(), ConstructionStatus::Destructed);
    assert!(take_reports().is_empty());
}

#[test]
fn an_effect_that_adds_a_child_to_a_container_does_not_follow_that_childs_status() {
    // R5.7 (prototype: attack-r1 lifecycle T1d): `len` is a native node, so
    // the add runs the effect once more, as in Swift
    let _serial = serial();
    let (host, go) = host("host", 0);
    let list = CompositeVm::<ComponentVm>::new("list");
    let runs = Arc::new(AtomicUsize::new(0));
    host.reactive()
        .effect(with!(go, list, runs => move || {
            runs.fetch_add(1, Ordering::SeqCst);
            if go.get() == 1 && list.is_empty() {
                list.add(ComponentVm::new("row")).unwrap();
            }
            None
        }))
        .detach();
    host.construct().unwrap();
    go.set(1).unwrap();
    let before = runs.load(Ordering::SeqCst);
    assert_eq!(before, 3);
    list.construct().unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        before,
        "the row's construct ran nothing"
    );
}

#[test]
fn an_alive_reaction_is_neither_paused_nor_stopped_by_a_destruct() {
    // R12.5, R13.2
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let (vm, n) = on_hub("host", &hub);
    crate::reactive::activate(&vm);
    vm.reactive()
        .reaction(
            with!(n => move || n.get()),
            with!(log => move |value: &i32, _: &i32| log.push(format!("alive:{value}"))),
            ReactionOptions {
                alive: true,
                ..ReactionOptions::default()
            },
        )
        .detach();
    let _writer = hub.subscribe(with!(n => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.status == ConstructionStatus::Destructing {
                n.set(1).unwrap();
            }
        }
    }));
    vm.construct().unwrap();
    vm.destruct().unwrap();
    assert_eq!(log.take(), ["alive:1"]);
}

#[test]
fn a_background_destruct_that_rolls_back_restarts_the_stopped_reactions() {
    // R13.2: the direction of the publication decides, on every path
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let vm = background("host", &hub, &manual);
    vm.on_destruct(|| Err(VmxError::Other("destruct failed".to_string())));
    vm.reactive()
        .while_constructed(with!(log => move || {
            log.push("start");
            cleanup(&log, "stop")
        }))
        .detach();
    vm.construct().unwrap();
    manual.drain();
    vm.destruct().unwrap();
    manual.drain();
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(log.take(), ["start", "stop", "start"]);
}

#[test]
fn a_reaction_stopped_during_its_own_run_keeps_none_of_that_runs_reads() {
    // R12.4, R13.2 step 3: an effect whose run destructs its own view-model
    // is stopped in that run; the reads it made after the stop are dropped
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let theme = vm.reactive().observable("theme", "light").unwrap();
    let unit = vm.reactive().observable("unit", "s").unwrap();
    vm.reactive()
        .effect(with!(vm, theme, unit, log => move || {
            log.push(format!("run:{}", theme.get()));
            if theme.peek() == "stop" {
                vm.destruct().unwrap();
                unit.get();
            }
            None
        }))
        .detach();
    vm.construct().unwrap();
    theme.set("stop").unwrap();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    let effect = lock(
        &vm.core
            .with_reactive(|reactive| reactive.state.clone())
            .unwrap()
            .reactions
            .list,
    )[0]
    .clone();
    assert!(super::support::frame_sources(effect.frame()).is_empty());
    assert_eq!(super::support::observers(&theme.0.node), 0);
    assert_eq!(super::support::observers(&unit.0.node), 0);
    theme.set("dark").unwrap();
    vm.construct().unwrap();
    assert_eq!(log.take(), ["run:light", "run:stop", "run:dark"]);
}

#[test]
fn a_reaction_registered_after_a_destruct_rolled_back_starts_at_once() {
    // R12.2, R13.2: the rollback opens the reaction scope again
    let _serial = serial();
    let log = Log::new();
    let (vm, n) = host("host", 0);
    vm.on_destruct(|| Err(VmxError::Other("destruct failed".to_string())));
    vm.construct().unwrap();
    assert!(vm.destruct().is_err());
    logging(&vm.reactive(), "late", &n, &log).detach();
    assert_eq!(log.take(), ["late:0"]);
}

#[test]
fn a_destruct_during_the_rollback_delivery_is_refused_and_the_reactions_start_again() {
    // R13.2, spec/02 §2.4: an observer of the rollback starts no transition
    // during the delivery, so the stopped reactions start again
    let _serial = serial();
    let log = Log::new();
    let hub = MessageHub::new();
    let (vm, _n) = on_hub("host", &hub);
    let fail = Arc::new(AtomicBool::new(true));
    vm.on_destruct(with!(fail => move || {
        if fail.swap(false, Ordering::SeqCst) {
            return Err(VmxError::Other("destruct failed".to_string()));
        }
        Ok(())
    }));
    setup(&vm, "setup", &log);
    vm.construct().unwrap();
    let once = Arc::new(AtomicBool::new(true));
    let _again = hub.subscribe(with!(vm, once => move |message| {
        if let Message::ConstructionStatusChanged(change) = message {
            if change.status == ConstructionStatus::Constructed && once.swap(false, Ordering::SeqCst)
            {
                assert_eq!(
                    vm.destruct(),
                    Err(VmxError::InvalidLifecycleTransition {
                        from: ConstructionStatus::Constructed,
                        operation: "destruct",
                    })
                );
            }
        }
    }));
    assert!(vm.destruct().is_err());
    assert!(!once.load(Ordering::SeqCst));
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
    assert_eq!(log.take(), ["setup.start", "setup.stop", "setup.start"]);
}

#[test]
fn a_background_start_that_overflows_reports_the_overflow_error() {
    // R9.6, R13.1 step 5: on the background path the overflow error itself
    // reaches the background errors
    let _serial = serial();
    set_development_diagnostics(Some(true));
    let hub = MessageHub::new();
    let manual = ManualDispatcher::new();
    let vm = background("host", &hub, &manual);
    let n = vm.reactive().observable("n", 0).unwrap();
    vm.reactive()
        .effect(with!(n => move || {
            n.set(n.get() + 1).unwrap();
            None
        }))
        .detach();
    let errors: Arc<Mutex<Vec<VmxError>>> = Arc::default();
    let _errors = vm
        .background_errors()
        .subscribe(with!(errors => move |error: VmxError| lock(&errors).push(error)));
    vm.construct().unwrap();
    manual.drain();
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    let errors = lock(&errors).clone();
    assert!(
        matches!(errors.as_slice(), [VmxError::Other(text)] if text.contains("(host):effect#")),
        "{errors:?}"
    );
}

#[test]
fn an_effect_that_reconstructs_its_own_view_model_keeps_running() {
    // R12.3, R13.1 step 5, R13.2: the start that the reconstruct makes while
    // the effect's run is in progress runs once that run returned; the run's
    // own cleanup runs at once
    let _serial = serial();
    let log = Log::new();
    let (vm, config) = host("host", 0);
    let done = Arc::new(AtomicBool::new(false));
    vm.reactive()
        .effect(with!(vm, config, log, done => move || {
            let value = config.get();
            log.push(format!("run:{value}"));
            if value > 0 && !done.swap(true, Ordering::SeqCst) {
                vm.reconstruct().unwrap();
            }
            cleanup(&log, format!("cleanup:{value}"))
        }))
        .detach();
    vm.construct().unwrap();
    config.set(1).unwrap();
    config.set(0).unwrap();
    config.set(2).unwrap();
    assert_eq!(
        log.take(),
        [
            "run:0",
            "cleanup:0",
            "run:1",
            "cleanup:1",
            "run:1",
            "cleanup:1",
            "run:0",
            "cleanup:0",
            "run:2"
        ]
    );
    assert_eq!(vm.status(), ConstructionStatus::Constructed);
}

#[test]
fn a_restart_that_destructs_the_view_model_starts_no_further_reaction() {
    // R12.1, R13.2: the restart after a rollback stops once the reaction
    // scope closed
    let _serial = serial();
    let log = Log::new();
    let vm = ComponentVm::new("host");
    let fail = Arc::new(AtomicBool::new(true));
    vm.on_destruct(with!(fail => move || {
        if fail.swap(false, Ordering::SeqCst) {
            return Err(VmxError::Other("destruct failed".to_string()));
        }
        Ok(())
    }));
    let starts = Arc::new(AtomicUsize::new(0));
    vm.reactive()
        .while_constructed(with!(vm, starts, log => move || {
            log.push("A.start");
            if starts.fetch_add(1, Ordering::SeqCst) == 1 {
                log.push(format!("nested {:?}", vm.destruct()));
            }
            cleanup(&log, "A.stop")
        }))
        .detach();
    setup(&vm, "B", &log);
    vm.construct().unwrap();
    assert!(vm.destruct().is_err());
    assert_eq!(vm.status(), ConstructionStatus::Destructed);
    assert_eq!(
        log.take(),
        [
            "A.start",
            "B.start",
            "B.stop",
            "A.stop",
            "A.start",
            "nested Ok(())",
            "A.stop"
        ]
    );
}
