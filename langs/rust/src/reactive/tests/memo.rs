//! Memoization with fresh values (R3.9, R6.4, R6.5, R7.2): the graph-level
//! cases of the prototype's `attack-r1-memo` and `attack-r2-memo`. Rust has
//! no shallow equality: `PartialEq` plays its part, and `Arc::ptr_eq` plays
//! the part of `Object.is` on a fresh object.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use super::support::{serial, TestVm};
use crate::reactive::change;

#[test]
fn an_equal_fresh_value_is_announced_under_identity_and_kept_under_partial_eq() {
    // R6.4, R6.5 (prototype: attack-r1-memo M1)
    let _serial = serial();
    let vm = TestVm::new("lists");
    let n = vm.state("n", 1);
    let noise = vm.state("noise", 0);
    let fresh = vm.computed_with(
        "fresh",
        with!(n, noise => move || {
            noise.get();
            Arc::new(vec![n.get()])
        }),
        Arc::ptr_eq,
    );
    let stable = vm.computed(
        "stable",
        with!(n, noise => move || {
            noise.get();
            Arc::new(vec![n.get()])
        }),
    );
    vm.activate();
    let (first_fresh, first_stable) = (fresh.peek(), stable.peek());
    assert!(
        Arc::ptr_eq(&fresh.peek(), &first_fresh),
        "memoized: reads return one instance"
    );
    let names = vm.names();

    noise.set(1).unwrap();
    assert_eq!(names.take(), ["lists.noise", "lists.fresh"]);
    assert!(!Arc::ptr_eq(&fresh.peek(), &first_fresh));
    assert!(Arc::ptr_eq(&stable.peek(), &first_stable));
}

#[test]
fn a_read_of_a_memoized_computed_does_not_run_its_function_again() {
    // R3.9 (prototype: attack-r1-memo M3; its development part is the
    // staleness check of #2161)
    let _serial = serial();
    let vm = TestVm::new("counted");
    let n = vm.state("n", 1);
    let calls = Arc::new(AtomicUsize::new(0));
    let twice = vm.computed(
        "twice",
        with!(n, calls => move || {
            calls.fetch_add(1, Ordering::SeqCst);
            n.get() * 2
        }),
    );
    vm.activate();
    calls.store(0, Ordering::SeqCst);
    for _ in 0..5 {
        assert_eq!(twice.get(), 2);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_scope_whose_writes_cancel_out_still_announces_a_fresh_value_under_identity() {
    // R7.2 (prototype: attack-r1-memo M4)
    let _serial = serial();
    let vm = TestVm::new("box");
    let x = vm.state("x", 0);
    vm.computed_with("point", with!(x => move || Arc::new(x.get())), Arc::ptr_eq);
    vm.computed("label", with!(x => move || format!("x={}", x.get())));
    vm.activate();
    let names = vm.names();

    change(|| {
        x.set(1).unwrap();
        x.set(0).unwrap();
    })
    .unwrap();
    assert_eq!(names.take(), ["box.point"]);
}

#[test]
fn a_diamond_whose_fresh_branch_partial_eq_keeps_evaluates_and_announces_the_join_once() {
    // R6.4, R6.9 (prototype: attack-r2-memo MM3)
    let _serial = serial();
    let vm = TestVm::new("diamond");
    let n = vm.state("n", 1);
    let parity = vm.computed(
        "parity",
        with!(n => move || {
            Arc::new(vec![if n.get() % 2 == 0 { "even" } else { "odd" }])
        }),
    );
    let size = vm.computed("size", with!(n => move || n.get()));
    let evaluations = Arc::new(AtomicUsize::new(0));
    let joined = vm.computed(
        "joined",
        with!(parity, size, evaluations => move || {
            evaluations.fetch_add(1, Ordering::SeqCst);
            format!("{}:{}", parity.get().join(""), size.get())
        }),
    );
    vm.activate();
    let first = parity.peek();
    evaluations.store(0, Ordering::SeqCst);
    let names = vm.names();

    n.set(3).unwrap();
    assert!(
        Arc::ptr_eq(&parity.peek(), &first),
        "PartialEq kept the old instance"
    );
    assert_eq!(evaluations.load(Ordering::SeqCst), 1);
    assert_eq!(
        names.take(),
        ["diamond.n", "diamond.size", "diamond.joined"]
    );
    assert_eq!(joined.peek(), "odd:3");
}
