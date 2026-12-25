//! Cycles (R16.8): the prototype's `attack-r1-cycles`, `attack-r2-cycles` and
//! `errors` cycle cases at graph level.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use super::support::{serial, Names, TestVm};
use crate::reactive::{take_reports, untracked, write_sources, Derived, ReactiveError};
use crate::MessageHub;

type Slot<T> = Arc<OnceLock<Derived<T>>>;

fn read<T: crate::reactive::NodeValue>(slot: &Slot<T>) -> T {
    slot.get().expect("the slot is filled").get()
}

fn fill<T: crate::reactive::NodeValue>(slot: &Slot<T>, derived: &Derived<T>) {
    assert!(slot.set(derived.clone()).is_ok());
}

fn is_cycle<T>(result: Result<T, ReactiveError>) -> bool {
    matches!(result, Err(ReactiveError::Cycle(_)))
}

#[test]
fn after_a_transient_cycle_is_broken_every_node_of_it_recovers_and_is_announced() {
    // R16.8 (prototype: attack-r1-cycles C2)
    let _serial = serial();
    let hub = MessageHub::new();
    let a = TestVm::on_hub("a", &hub);
    let b = TestVm::on_hub("b", &hub);
    let flag = a.state("flag", false);
    let bx = a.state("bx", 0);
    let fallback = a.state("fallback", 0);
    let d_slot: Slot<i32> = Arc::new(OnceLock::new());
    let c = a.computed(
        "c",
        with!(flag, fallback, d_slot => move || {
            if flag.get() { read(&d_slot) } else { fallback.get() }
        }),
    );
    let d = b.computed("d", with!(bx, c => move || bx.get() + c.get() + 1));
    fill(&d_slot, &d);
    a.activate();
    b.activate();
    let names = Names::of(&hub);

    // One write closes the cycle (flag) and dirties the inner node directly (bx).
    write_sources(vec![flag.assign(true), bx.assign(1)]).unwrap();
    let mut entered = names.take();
    entered.sort();
    assert_eq!(entered, ["a.bx", "a.c", "a.flag", "b.d"]);

    // The cycle is broken: c = fallback = 0, so d = 1 + 0 + 1 = 2.
    flag.set(false).unwrap();
    assert_eq!(names.take(), ["a.flag", "a.c", "b.d"]);
    assert_eq!(d.peek(), 2);

    fallback.set(5).unwrap();
    assert_eq!(names.take(), ["a.fallback", "a.c", "b.d"]);
    assert_eq!(d.peek(), 7);
    let reports = take_reports();
    assert!(!reports.is_empty());
    assert!(reports
        .iter()
        .all(|report| report.ends_with("was read during its own evaluation")));
}

/// Closes a ping/pong cycle with a flag, reads `reads` while it is closed,
/// and returns the names that opening it announces.
fn close_read_open(reads: &[&str]) -> Vec<String> {
    let vm = TestVm::new("loop");
    let closed = vm.state("closed", false);
    let n = vm.state("n", 1);
    let pong_slot: Slot<i32> = Arc::new(OnceLock::new());
    let ping = vm.computed(
        "ping",
        with!(closed, n, pong_slot => move || {
            if closed.get() { read(&pong_slot) + 1 } else { n.get() }
        }),
    );
    let pong = vm.computed("pong", with!(ping => move || ping.get() + 1));
    fill(&pong_slot, &pong);
    vm.activate();
    assert_eq!(pong.peek(), 2);

    closed.set(true).unwrap();
    for name in reads {
        let node = if *name == "ping" { &ping } else { &pong };
        assert!(is_cycle(node.try_get()), "{name} reads the cycle error");
    }
    let names = vm.names();
    closed.set(false).unwrap();
    names.take()
}

#[test]
fn opening_a_cycle_closed_by_a_flag_announces_both_nodes() {
    // R16.8 (prototype: attack-r1-cycles C3a, C3b)
    let _serial = serial();
    assert_eq!(
        close_read_open(&["ping", "pong"]),
        ["loop.closed", "loop.ping", "loop.pong"]
    );
    assert_eq!(
        close_read_open(&["ping"]),
        ["loop.closed", "loop.ping", "loop.pong"]
    );
}

#[test]
fn a_cycle_fails_with_the_cycle_error_before_and_after_activation() {
    // R16.8 (prototype: attack-r2-cycles CC1, errors)
    let _serial = serial();
    let vm = TestVm::new("loop");
    let pong_slot: Slot<i32> = Arc::new(OnceLock::new());
    let ping = vm.computed("ping", with!(pong_slot => move || read(&pong_slot) + 1));
    let pong = vm.computed("pong", with!(ping => move || ping.get() + 1));
    fill(&pong_slot, &pong);

    assert!(is_cycle(ping.try_get()));
    vm.activate();
    assert!(is_cycle(ping.try_get()));
    assert!(is_cycle(pong.try_get()));
}

#[test]
fn a_memo_that_reads_itself_fails_with_the_cycle_error() {
    // R16.8, R3.11 (prototype: errors)
    let _serial = serial();
    let vm = TestVm::new("self");
    let slot: Slot<i32> = Arc::new(OnceLock::new());
    let own = vm.memo(with!(slot => move |_| read(&slot) + 1));
    fill(&slot, &own);

    assert!(is_cycle(own.try_get()));
}

#[test]
fn a_cycle_through_a_memo_of_one_view_model_and_a_computed_of_another_recovers() {
    // R16.8, R3.11 (prototype: attack-r2-cycles CC2)
    let _serial = serial();
    let hub = MessageHub::new();
    let left = TestVm::on_hub("left", &hub);
    let right = TestVm::on_hub("right", &hub);
    let linked = left.state("linked", false);
    let base = left.state("base", 1);
    let total_slot: Slot<i32> = Arc::new(OnceLock::new());
    let mirror = left.memo(with!(linked, base, total_slot => move |_| {
        if linked.get() { read(&total_slot) } else { base.get() }
    }));
    let total = right.computed("total", with!(mirror => move || mirror.get() + 10));
    fill(&total_slot, &total);
    right.activate();
    assert_eq!(total.peek(), 11);

    linked.set(true).unwrap();
    assert!(is_cycle(total.try_get()));
    let names = Names::of(&hub);

    linked.set(false).unwrap();
    assert_eq!(total.peek(), 11);
    let announced: Vec<String> = names
        .take()
        .into_iter()
        .filter(|name| name.starts_with("right."))
        .collect();
    assert_eq!(announced, ["right.total"]);

    base.set(2).unwrap();
    assert_eq!(total.peek(), 12);
}

#[test]
fn a_self_read_through_untracked_is_still_a_cycle() {
    // R16.8 (prototype: attack-r2-cycles CC4)
    let _serial = serial();
    let vm = TestVm::new("self");
    let slot: Slot<i32> = Arc::new(OnceLock::new());
    let value = vm.computed(
        "value",
        with!(slot => move || untracked(|| read(&slot)) + 1),
    );
    fill(&slot, &value);
    vm.activate();

    assert!(is_cycle(value.try_get()));
}

#[test]
fn two_effects_that_write_each_other_inputs_converge_without_the_bound() {
    // R9.2 (prototype: attack-r2-cycles CC5, with graph-level effects)
    let _serial = serial();
    let vm = TestVm::new("pair");
    let celsius = vm.state("celsius", 0.0_f64);
    let fahrenheit = vm.state("fahrenheit", 32.0_f64);
    let runs = Arc::new(AtomicUsize::new(0));
    let to_fahrenheit = vm.effect(with!(celsius, fahrenheit, runs => move || {
        runs.fetch_add(1, Ordering::SeqCst);
        fahrenheit.set(celsius.get() * 9.0 / 5.0 + 32.0).unwrap();
    }));
    let to_celsius = vm.effect(with!(celsius, fahrenheit, runs => move || {
        runs.fetch_add(1, Ordering::SeqCst);
        celsius.set((fahrenheit.get() - 32.0) * 5.0 / 9.0).unwrap();
    }));
    to_fahrenheit.start().unwrap();
    to_celsius.start().unwrap();
    runs.store(0, Ordering::SeqCst);

    celsius.set(100.0).unwrap();
    assert!((fahrenheit.peek() - 212.0).abs() < f64::EPSILON);
    assert!((celsius.peek() - 100.0).abs() < f64::EPSILON);
    assert!(runs.load(Ordering::SeqCst) <= 4);

    fahrenheit.set(32.0).unwrap();
    assert!(celsius.peek().abs() < f64::EPSILON);
}
