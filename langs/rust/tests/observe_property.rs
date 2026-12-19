//! Rule-level tests for the typed property stream (spec/05 §2.4, ADR-0335).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use vmx::{
    observe_property, ComponentVm, MessageHub, NullDispatcher, PropertyValueObservable,
    PropertyValueSubscription,
};

type Vm = ComponentVm<i32, NullDispatcher>;

fn make_vm(model: i32) -> Vm {
    ComponentVm::with_model("vm", model, MessageHub::new(), NullDispatcher::new())
}

/// Subscribes and returns the recorded values with the subscription.
fn record(
    observable: &PropertyValueObservable<Vm, i32>,
) -> (Arc<Mutex<Vec<i32>>>, PropertyValueSubscription) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let subscription = observable.subscribe(move |value| sink.lock().unwrap().push(value));
    (seen, subscription)
}

/// A `model` observable that counts its reads.
fn counted_model(vm: &Vm) -> (PropertyValueObservable<Vm, i32>, Arc<AtomicUsize>) {
    let reads = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&reads);
    let observable = observe_property(vm, "model", move |vm: &Vm| {
        counter.fetch_add(1, Ordering::SeqCst);
        vm.model()
    });
    (observable, reads)
}

#[test]
fn rule_1_the_baseline_is_emitted_before_subscribe_returns() {
    let vm = make_vm(1);
    let observable = observe_property(&vm, "model", |vm: &Vm| vm.model());

    let (seen, _subscription) = record(&observable);

    assert_eq!(*seen.lock().unwrap(), vec![1]);
}

#[test]
fn rule_2_a_same_name_notification_emits_only_a_different_value() {
    let vm = make_vm(1);
    let (observable, reads) = counted_model(&vm);
    let (seen, _subscription) = record(&observable);
    let after_subscribe = reads.load(Ordering::SeqCst);

    vm.notify_property_changed("model");
    assert_eq!(reads.load(Ordering::SeqCst), after_subscribe + 1);
    assert_eq!(*seen.lock().unwrap(), vec![1]);

    vm.set_model(2);
    assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
}

#[test]
fn rule_3_another_name_neither_reads_nor_emits() {
    let vm = make_vm(1);
    let (observable, reads) = counted_model(&vm);
    let (seen, _subscription) = record(&observable);
    let after_subscribe = reads.load(Ordering::SeqCst);

    vm.notify_property_changed("other");

    assert_eq!(reads.load(Ordering::SeqCst), after_subscribe);
    assert_eq!(*seen.lock().unwrap(), vec![1]);
}

#[test]
fn rule_4_each_subscription_keeps_its_own_baseline() {
    let vm = make_vm(1);
    let observable = observe_property(&vm, "model", |vm: &Vm| vm.model());
    let (first, _first_subscription) = record(&observable);
    vm.set_model(2);

    let (second, _second_subscription) = record(&observable);
    vm.set_model(3);

    assert_eq!(*first.lock().unwrap(), vec![1, 2, 3]);
    assert_eq!(*second.lock().unwrap(), vec![2, 3]);
}

#[test]
fn rule_5_disposal_completes_and_a_late_subscription_completes_at_once() {
    let vm = make_vm(1);
    let (observable, reads) = counted_model(&vm);
    let completions = Arc::new(AtomicUsize::new(0));
    let completed = Arc::clone(&completions);
    let _subscription = observable.subscribe_with_completion(
        |_| {},
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );
    vm.dispose().unwrap();
    assert_eq!(completions.load(Ordering::SeqCst), 1);

    let late_completions = Arc::new(AtomicUsize::new(0));
    let late_completed = Arc::clone(&late_completions);
    let reads_before_late = reads.load(Ordering::SeqCst);
    let late_seen = Arc::new(Mutex::new(Vec::new()));
    let late_sink = Arc::clone(&late_seen);
    let _late = observable.subscribe_with_completion(
        move |value| late_sink.lock().unwrap().push(value),
        move || {
            late_completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    assert_eq!(late_completions.load(Ordering::SeqCst), 1);
    assert!(late_seen.lock().unwrap().is_empty());
    assert_eq!(reads.load(Ordering::SeqCst), reads_before_late);
}

#[test]
fn rule_6_a_disposed_or_dropped_subscription_detaches() {
    let vm = make_vm(1);
    let (observable, reads) = counted_model(&vm);
    let (seen, mut subscription) = record(&observable);
    subscription.dispose();
    let reads_after_dispose = reads.load(Ordering::SeqCst);

    vm.set_model(2);

    assert_eq!(*seen.lock().unwrap(), vec![1]);
    assert_eq!(reads.load(Ordering::SeqCst), reads_after_dispose);

    let (dropped_seen, dropped) = record(&observable);
    drop(dropped);
    let reads_after_drop = reads.load(Ordering::SeqCst);

    vm.set_model(3);

    assert_eq!(*dropped_seen.lock().unwrap(), vec![2]);
    assert_eq!(reads.load(Ordering::SeqCst), reads_after_drop);
}

#[test]
fn rule_7_a_panicking_first_read_propagates_and_detaches() {
    let vm = make_vm(1);
    let fail = Arc::new(AtomicBool::new(true));
    let reads = Arc::new(AtomicUsize::new(0));
    let (fail_read, count) = (Arc::clone(&fail), Arc::clone(&reads));
    let observable = observe_property(&vm, "model", move |vm: &Vm| {
        count.fetch_add(1, Ordering::SeqCst);
        if fail_read.load(Ordering::SeqCst) {
            panic!("first read failed");
        }
        vm.model()
    });

    let result = catch_unwind(AssertUnwindSafe(|| observable.subscribe(|_| {})));
    assert!(result.is_err());
    let reads_after_failure = reads.load(Ordering::SeqCst);

    vm.set_model(2);

    assert_eq!(reads.load(Ordering::SeqCst), reads_after_failure);
}

#[test]
fn rule_7_a_panicking_read_during_delivery_keeps_the_old_baseline_and_subscription() {
    let vm = make_vm(1);
    let fail = Arc::new(AtomicBool::new(false));
    let fail_read = Arc::clone(&fail);
    let observable = observe_property(&vm, "model", move |vm: &Vm| {
        if fail_read.load(Ordering::SeqCst) {
            panic!("read during delivery failed");
        }
        vm.model()
    });
    let (seen, _subscription) = record(&observable);

    fail.store(true, Ordering::SeqCst);
    vm.set_model(2);
    assert_eq!(*seen.lock().unwrap(), vec![1]);

    fail.store(false, Ordering::SeqCst);
    vm.notify_property_changed("model");

    assert_eq!(*seen.lock().unwrap(), vec![1, 2]);
}

#[test]
fn rule_7_a_panicking_handler_restores_the_baseline_and_keeps_the_subscription() {
    let vm = make_vm(1);
    let (observable, _reads) = counted_model(&vm);
    let panic_on_two = Arc::new(AtomicBool::new(true));
    let two_calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (sink, fail, calls) = (
        Arc::clone(&seen),
        Arc::clone(&panic_on_two),
        Arc::clone(&two_calls),
    );
    let _subscription = observable.subscribe(move |value| {
        if value == 2 {
            calls.fetch_add(1, Ordering::SeqCst);
            if fail.load(Ordering::SeqCst) {
                panic!("handler failed");
            }
        }
        sink.lock().unwrap().push(value);
    });

    vm.set_model(2);
    assert_eq!(two_calls.load(Ordering::SeqCst), 1);

    // The failed delivery left the baseline at 1, so the same value is emitted again.
    vm.notify_property_changed("model");
    assert_eq!(two_calls.load(Ordering::SeqCst), 2);

    panic_on_two.store(false, Ordering::SeqCst);
    vm.set_model(3);
    assert_eq!(*seen.lock().unwrap(), vec![1, 3]);
}
