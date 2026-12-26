//! Rule-level tests for the typed property stream (spec/05 §2.4, ADR-0335).

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;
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

/// The hang guard of every wait on another thread.
const BOUND: Duration = Duration::from_secs(30);

/// A read that runs `hook(thread name, before the read)` around the load of a
/// shared value, which a test changes with or without a notification.
fn hooked(
    vm: &Vm,
    hook: impl Fn(&str, bool) + Send + Sync + 'static,
) -> (PropertyValueObservable<Vm, i32>, Arc<AtomicI32>) {
    let shared = Arc::new(AtomicI32::new(0));
    let property = Arc::clone(&shared);
    let observable = observe_property(vm, "shared", move |_: &Vm| {
        let name = thread::current().name().unwrap_or_default().to_string();
        hook(&name, true);
        let value = property.load(Ordering::SeqCst);
        hook(&name, false);
        value
    });
    (observable, shared)
}

/// Sets the shared value and announces it, on a thread with the given name.
fn change_on(name: &str, vm: &Vm, shared: &Arc<AtomicI32>, value: i32) -> thread::JoinHandle<()> {
    let (vm, shared) = (vm.clone(), Arc::clone(shared));
    thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            shared.store(value, Ordering::SeqCst);
            vm.notify_property_changed("shared");
        })
        .unwrap()
}

/// A gate: a thread signals that it arrived, and waits until the test opens it.
fn gate() -> (
    impl Fn() + Send + Sync,
    mpsc::Receiver<()>,
    mpsc::Sender<()>,
) {
    let (arrived, arrivals) = mpsc::channel();
    let (open, opened) = mpsc::channel();
    let opened = Mutex::new(opened);
    let wait = move || {
        arrived.send(()).unwrap();
        // A second arrival passes, because the test then dropped the sender.
        let _ = opened.lock().unwrap().recv_timeout(BOUND);
    };
    (wait, arrivals, open)
}

#[test]
fn rule_8_a_change_during_the_baseline_read_is_delivered_after_the_baseline() {
    let vm = make_vm(0);
    let first = AtomicBool::new(true);
    let change = Arc::new(Mutex::new(None::<Box<dyn Fn() + Send>>));
    let inside = Arc::clone(&change);
    let (observable, shared) = hooked(&vm, move |_, before| {
        if !before && first.swap(false, Ordering::SeqCst) {
            // Another thread changes the property while the baseline read runs.
            inside.lock().unwrap().take().unwrap()();
        }
    });
    let changed_vm = vm.clone();
    *change.lock().unwrap() = Some(Box::new(move || {
        change_on("other", &changed_vm, &shared, 5).join().unwrap();
    }));

    let (seen, _subscription) = record(&observable);

    assert_eq!(*seen.lock().unwrap(), vec![0, 5]);
}

#[test]
fn rule_8_a_read_that_a_newer_change_overtook_is_not_delivered() {
    let vm = make_vm(0);
    let (wait, arrivals, open) = gate();
    let (observable, shared) = hooked(&vm, move |name, before| {
        if name == "slow" && !before {
            wait();
        }
    });
    let (seen, _subscription) = record(&observable);

    let slow = change_on("slow", &vm, &shared, 1);
    arrivals.recv_timeout(BOUND).unwrap();
    // The slow thread read 1 and has not stored it. This change overtakes it.
    change_on("fast", &vm, &shared, 2).join().unwrap();
    drop(open);
    slow.join().unwrap();

    assert_eq!(*seen.lock().unwrap(), vec![0, 2]);
}

#[test]
fn rule_8_overlapping_notifications_deliver_no_older_value_last() {
    let vm = make_vm(0);
    let (first_wait, first_arrivals, first_open) = gate();
    let (second_wait, second_arrivals, second_open) = gate();
    let (observable, shared) = hooked(&vm, move |name, before| match (name, before) {
        ("first", true) => first_wait(),
        ("second", false) => second_wait(),
        _ => {}
    });
    let (seen, _subscription) = record(&observable);

    let first = change_on("first", &vm, &shared, 1);
    first_arrivals.recv_timeout(BOUND).unwrap();
    let second = change_on("second", &vm, &shared, 1);
    second_arrivals.recv_timeout(BOUND).unwrap();
    shared.store(2, Ordering::SeqCst); // changed, and not announced yet
    drop(first_open);
    first.join().unwrap();
    drop(second_open);
    second.join().unwrap();

    assert_eq!(*seen.lock().unwrap(), vec![0, 2]);
}

#[test]
fn rule_8_changes_that_a_subscriber_makes_are_delivered_one_at_a_time() {
    let vm = make_vm(0);
    let observable = observe_property(&vm, "model", |vm: &Vm| vm.model());
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));
    let (sink, source) = (Arc::clone(&trace), vm.clone());
    let _subscription = observable.subscribe(move |value| {
        sink.lock().unwrap().push(format!("{value}:start"));
        if value == 1 {
            source.set_model(2);
            source.set_model(3);
        }
        sink.lock().unwrap().push(format!("{value}:end"));
    });

    vm.set_model(1);

    let expected: Vec<String> = (0..4)
        .flat_map(|value| [format!("{value}:start"), format!("{value}:end")])
        .collect();
    assert_eq!(*trace.lock().unwrap(), expected);
}

#[test]
fn rule_8_a_disposal_during_a_read_completes_after_the_value() {
    let vm = make_vm(0);
    let (wait, arrivals, open) = gate();
    let (observable, shared) = hooked(&vm, move |name, before| {
        if name == "slow" && !before {
            wait();
        }
    });
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));
    let (values, completions) = (Arc::clone(&trace), Arc::clone(&trace));
    let _subscription = observable.subscribe_with_completion(
        move |value| values.lock().unwrap().push(value.to_string()),
        move || completions.lock().unwrap().push("completed".into()),
    );

    let slow = change_on("slow", &vm, &shared, 1);
    arrivals.recv_timeout(BOUND).unwrap();
    vm.dispose().unwrap();
    drop(open);
    slow.join().unwrap();

    assert_eq!(*trace.lock().unwrap(), ["0", "1", "completed"]);
}
