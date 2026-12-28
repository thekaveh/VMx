use std::sync::{mpsc, Arc, Barrier, Mutex};

use super::bounded_wait::within_timeout;
use serde::Deserialize;
use serde_json::Value;
use vmx::{DerivedProperty, ExpandableState, ReadOnlyValueStream, ValueStream};

/// The bound on every deadlock wait in this file.
const BOUND: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Deserialize)]
struct DerivedPropertyFixture {
    scenarios: Vec<DerivedPropertyScenario>,
}

#[derive(Deserialize)]
struct DerivedPropertyScenario {
    name: String,
    sources_initial: Vec<Value>,
    transform: String,
    mutations: Vec<(usize, Value)>,
    expected_values: Vec<Value>,
    expected_emissions: Vec<Value>,
}

fn apply_transform(transform: &str, sources: &[Value]) -> Value {
    match transform {
        "sum" => sources
            .iter()
            .map(|value| value.as_i64().expect("sum source must be an integer"))
            .sum::<i64>()
            .into(),
        "concat" => sources
            .iter()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string())
            })
            .collect::<String>()
            .into(),
        unknown => panic!("unknown derived-property fixture transform: {unknown}"),
    }
}

/// DPROP-001 — Single-source derived value computes on construction
#[test]
fn single_source_value_is_available_on_construction() {
    let source = ValueStream::new(2);
    let property = DerivedProperty::from_one(source, |value| value * 2);

    assert_eq!(property.value(), 4);
}

/// DPROP-002 — Source change triggers recompute
#[test]
fn source_change_recomputes_value() {
    let source = ValueStream::new(2);
    let property = DerivedProperty::from_one(source.clone(), |value| value * 2);

    source.send(3);

    assert_eq!(property.value(), 6);
}

/// DPROP-003 — Two-source derived value
#[test]
fn two_source_value_can_be_modeled_by_transform() {
    let left = ValueStream::new(3);
    let right = ValueStream::new(4);
    let property =
        DerivedProperty::from_two(left.clone(), right.clone(), |left, right| left + right);

    assert_eq!(property.value(), 7);

    right.send(6);

    assert_eq!(property.value(), 9);
}

/// DPROP-004 — Five-source derived value (spec minimum)
#[test]
fn five_source_value_can_be_modeled_by_transform() {
    let property = DerivedProperty::from_five(
        ValueStream::new(1),
        ValueStream::new(2),
        ValueStream::new(3),
        ValueStream::new(4),
        ValueStream::new(5),
        |first, second, third, fourth, fifth| first + second + third + fourth + fifth,
    );

    assert_eq!(property.value(), 15);
}

#[test]
fn three_source_value_recomputes_on_each_source() {
    let first = ValueStream::new(1);
    let second = ValueStream::new(2);
    let third = ValueStream::new(3);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let property = DerivedProperty::from_three(
        first.clone(),
        second.clone(),
        third.clone(),
        move |a: i32, b: i32, c: i32| {
            recorded.lock().unwrap().push((a, b, c));
            a * 100 + b * 10 + c
        },
    );

    assert_eq!(property.value(), 123);
    let (values, _subscription) = record_value_changes(&property);
    calls.lock().unwrap().clear();

    first.send(4);
    second.send(5);
    third.send(6);

    assert_eq!(
        *calls.lock().unwrap(),
        vec![(4, 2, 3), (4, 5, 3), (4, 5, 6)]
    );
    assert_eq!(*values.lock().unwrap(), vec![423, 453, 456]);
}

#[test]
fn four_source_value_recomputes_on_each_source() {
    let first = ValueStream::new(1);
    let second = ValueStream::new(2);
    let third = ValueStream::new(3);
    let fourth = ValueStream::new(4);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorded = calls.clone();
    let property = DerivedProperty::from_four(
        first.clone(),
        second.clone(),
        third.clone(),
        fourth.clone(),
        move |a: i32, b: i32, c: i32, d: i32| {
            recorded.lock().unwrap().push((a, b, c, d));
            a * 1000 + b * 100 + c * 10 + d
        },
    );

    assert_eq!(property.value(), 1234);
    let (values, _subscription) = record_value_changes(&property);
    calls.lock().unwrap().clear();

    first.send(5);
    second.send(6);
    third.send(7);
    fourth.send(8);

    assert_eq!(
        *calls.lock().unwrap(),
        vec![(5, 2, 3, 4), (5, 6, 3, 4), (5, 6, 7, 4), (5, 6, 7, 8)]
    );
    assert_eq!(*values.lock().unwrap(), vec![5234, 5634, 5674, 5678]);
}

/// DPROP-005 — Mutation of any source recomputes
#[test]
fn any_source_mutation_recomputes() {
    let sources = (1..=5).map(ValueStream::new).collect::<Vec<_>>();
    let property =
        DerivedProperty::from_sources(sources.clone(), |values| values.into_iter().sum::<i32>());

    sources[2].send(30);

    assert_eq!(property.value(), 42);
}

#[test]
fn older_multi_source_transform_cannot_overwrite_a_newer_snapshot() {
    let left = ValueStream::new(0);
    let right = ValueStream::new(0);
    let older_transform_release = Arc::new(Barrier::new(2));
    let (older_transform_entered_tx, older_transform_entered_rx) = mpsc::channel();
    let release = older_transform_release.clone();
    let property = DerivedProperty::from_two(
        left.clone(),
        right.clone(),
        move |left_value, right_value| {
            if (left_value, right_value) == (1, 0) {
                older_transform_entered_tx.send(()).unwrap();
                release.wait();
            }
            left_value + right_value
        },
    );

    let older_sender = std::thread::spawn(move || left.send(1));
    older_transform_entered_rx.recv().unwrap();

    right.send(1);
    assert_eq!(property.value(), 2);

    older_transform_release.wait();
    older_sender.join().unwrap();

    assert_eq!(property.value(), 2);
}

/// DPROP-006 — Default-built derived property is read-only
#[test]
fn default_derived_property_is_read_only() {
    let property = DerivedProperty::new(1);

    assert!(!property.can_set(&2));
    assert!(property.set_value(2).is_err());
}

/// DPROP-007 — Validator + write-back enables SetValue
#[test]
fn validator_and_write_back_enable_set_value() {
    let source = ValueStream::new(1);
    let written = Arc::new(Mutex::new(Vec::new()));
    let seen = written.clone();
    let property = DerivedProperty::from_sources_with_write_back(
        vec![source],
        |values| values[0],
        |value| *value > 0,
        move |value| {
            seen.lock().unwrap().push(value);
        },
    );

    property.set_value(5).unwrap();
    assert_eq!(*written.lock().unwrap(), vec![5]);

    assert!(!property.can_set(&-1));
    assert!(property.set_value(-1).is_err());
    assert_eq!(
        *written.lock().unwrap(),
        vec![5],
        "a rejected value is not written back"
    );
}

/// DPROP-008 — Write-back action receives the value
#[test]
fn write_back_receives_value() {
    let source = ValueStream::new(1);
    let written = Arc::new(Mutex::new(Vec::new()));
    let seen = written.clone();
    let property = DerivedProperty::from_sources_with_write_back(
        vec![source],
        |values| values[0],
        |_| true,
        move |value| {
            seen.lock().unwrap().push(value);
        },
    );

    property.set_value(9).unwrap();

    assert_eq!(written.lock().unwrap().clone(), vec![9]);
}

/// DPROP-009 — ValueChanged emits on recompute
#[test]
fn value_changed_emits_on_recompute() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));

    source.send(2);
    source.send(3);

    assert_eq!(*values.lock().unwrap(), vec![2, 3]);
}

/// DPROP-014 — a Rust property always has a value: `new` takes the initial value
#[test]
fn rust_property_has_a_value_from_construction() {
    let constant = DerivedProperty::new(5);
    assert_eq!(constant.value(), 5);
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value + 1);
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));
    assert_eq!(property.value(), 2);
    assert!(values.lock().unwrap().is_empty());
}

/// DPROP-010 — ValueChanged does not emit when transform output is unchanged
#[test]
fn value_changed_does_not_emit_when_value_is_unchanged() {
    let s1 = ValueStream::new(5);
    let s2 = ValueStream::new(5);
    let property = DerivedProperty::from_two(s1.clone(), s2.clone(), |a, b| a + b);
    assert_eq!(property.value(), 10);
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));

    s1.send(3);
    s2.send(7);

    assert_eq!(*values.lock().unwrap(), vec![8, 10]);

    s1.send(3);

    assert_eq!(property.value(), 10);
    assert_eq!(
        *values.lock().unwrap(),
        vec![8, 10],
        "an unchanged transform output must not emit"
    );
}

/// DPROP-011 — Dispose ends subscriptions and ValueChanged completes
#[test]
fn dispose_stops_recompute_emissions() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let completed = Arc::new(Mutex::new(0));
    let observed = completed.clone();
    let _subscription = property
        .value_changes()
        .subscribe_with_completion(|_| {}, move || *observed.lock().unwrap() += 1);
    property.dispose();
    source.send(2);

    assert_eq!(property.value(), 1);
    assert_eq!(*completed.lock().unwrap(), 1);
}

/// DISP-005 — reactive helper disposal completes once and retains the last value
#[test]
fn repeated_derived_property_dispose_is_inert_and_retains_value() {
    let source = ValueStream::new(7);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let values = Arc::new(Mutex::new(Vec::new()));
    let completions = Arc::new(Mutex::new(0));
    let seen_values = values.clone();
    let seen_completions = completions.clone();
    let _subscription = property.value_changes().subscribe_with_completion(
        move |value| seen_values.lock().unwrap().push(value),
        move || *seen_completions.lock().unwrap() += 1,
    );
    property.dispose();
    property.dispose();
    source.send(8);

    assert_eq!(*completions.lock().unwrap(), 1, "completes at most once");
    assert!(
        values.lock().unwrap().is_empty(),
        "no post-dispose value is emitted"
    );
    assert_eq!(property.value(), 7);

    let expansion = ExpandableState::new();
    expansion.dispose();
    expansion.expand();
    assert!(!expansion.is_expanded());
    expansion.toggle_expansion();
    assert!(!expansion.is_expanded());

    let expanded = ExpandableState::new_expanded();
    expanded.dispose();
    expanded.collapse();
    assert!(expanded.is_expanded());
    expanded.toggle_expansion();
    assert!(expanded.is_expanded());
}

/// DPROP-012 — Derived-property scenarios match fixture
#[test]
fn all_fixture_scenarios_match_expected_values() {
    let fixture: DerivedPropertyFixture =
        serde_json::from_str(include_str!("../../src/fixtures/derived-properties.json"))
            .expect("derived-property fixture must be valid JSON");
    assert!(
        !fixture.scenarios.is_empty(),
        "derived-property fixture must contain at least one scenario"
    );

    for scenario in fixture.scenarios {
        assert_eq!(
            scenario.expected_values.len(),
            scenario.mutations.len() + 1,
            "scenario {} must cover its initial value and every mutation",
            scenario.name
        );
        let sources = scenario
            .sources_initial
            .into_iter()
            .map(ValueStream::new)
            .collect::<Vec<_>>();
        let transform_name = scenario.transform.clone();
        let property = DerivedProperty::from_sources(sources.clone(), move |values| {
            apply_transform(&transform_name, &values)
        });
        let emissions = Arc::new(Mutex::new(Vec::new()));
        let _emission_subscription = property.value_changes().subscribe({
            let emissions = emissions.clone();
            move |value| emissions.lock().unwrap().push(value)
        });
        assert_eq!(
            property.value(),
            scenario.expected_values[0],
            "scenario {} initial value",
            scenario.name
        );

        for ((index, value), expected) in scenario
            .mutations
            .into_iter()
            .zip(scenario.expected_values.into_iter().skip(1))
        {
            sources[index].send(value);
            assert_eq!(
                property.value(),
                expected,
                "scenario {} mutation",
                scenario.name
            );
        }
        assert_eq!(
            *emissions.lock().unwrap(),
            scenario.expected_emissions,
            "scenario {} ValueChanged emissions",
            scenario.name
        );
    }
}

#[test]
fn a_recompute_transform_may_read_the_property() {
    let property = Arc::new(vmx::DerivedProperty::new(2));
    let reader = property.clone();
    let (done, finished) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        property.recompute(move |value| reader.value() + *value);
        let _ = done.send(property.value());
    });

    assert_eq!(
        finished.recv_timeout(std::time::Duration::from_secs(3)),
        Ok(4),
        "recompute must not hold the value lock while the transform runs"
    );
}

/// Records every value that `value_changes` publishes.
fn record_value_changes(
    property: &DerivedProperty<i32>,
) -> (Arc<Mutex<Vec<i32>>>, vmx::ValueSubscription) {
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));
    (values, subscription)
}

/// Starts `recompute(transform)` on a worker whose transform pauses after it
/// receives its snapshot. Returns the snapshot, the release and the worker.
fn paused_recompute(
    property: &DerivedProperty<i32>,
    transform: fn(i32) -> i32,
) -> (i32, mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (snapshot_tx, snapshot_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let worker = {
        let property = property.clone();
        std::thread::spawn(move || {
            property.recompute(move |value| {
                snapshot_tx.send(*value).unwrap();
                release_rx.recv().unwrap();
                transform(*value)
            });
        })
    };
    let snapshot = snapshot_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    (snapshot, release_tx, worker)
}

/// #751 — a `recompute` that starts while another one's transform runs waits
/// for it, so neither update is lost.
#[test]
fn concurrent_recomputes_do_not_lose_an_update() {
    let property = DerivedProperty::new(0i32);
    let (values, _subscription) = record_value_changes(&property);
    let (snapshot, release_first, first) = paused_recompute(&property, |value| value + 1);
    assert_eq!(snapshot, 0);

    let (second_done_tx, second_done_rx) = mpsc::channel();
    let second = {
        let property = property.clone();
        std::thread::spawn(move || {
            property.recompute(|value| value + 10);
            second_done_tx.send(()).unwrap();
        })
    };
    // Before the fix, the second recompute committed here, on the stale 0.
    let _ = second_done_rx.recv_timeout(std::time::Duration::from_millis(200));
    release_first.send(()).unwrap();
    first.join().unwrap();
    second.join().unwrap();

    assert_eq!(property.value(), 11);
    assert_eq!(values.lock().unwrap().last(), Some(&11));
}

/// #751 — a source update that commits while a `recompute` transform runs is
/// not overwritten by the transform's stale result.
#[test]
fn source_update_during_a_recompute_transform_is_not_lost() {
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let (values, _subscription) = record_value_changes(&property);
    let (snapshot, release, worker) = paused_recompute(&property, |value| value + 1);
    assert_eq!(snapshot, 0);

    let sender = std::thread::spawn(move || source.send(5));
    sender.join().unwrap();
    release.send(()).unwrap();
    worker.join().unwrap();

    let value = property.value();
    assert!(
        value == 5 || value == 6,
        "value {value} matches no serial order"
    );
    assert_eq!(values.lock().unwrap().last(), Some(&value));
}

/// #751 — a transform may call `recompute` on its own thread. The nested
/// call commits first, and the outer result, from a stale snapshot, is
/// discarded.
#[test]
fn nested_recompute_from_a_transform_returns_and_wins() {
    let property = DerivedProperty::new(1i32);
    let (values, _subscription) = record_value_changes(&property);
    let (finished_tx, finished_rx) = mpsc::channel();
    let worker = {
        let property = property.clone();
        std::thread::spawn(move || {
            let nested = property.clone();
            property.recompute(move |value| {
                nested.recompute(|value| value * 100);
                value + 1
            });
            finished_tx.send(property.value()).unwrap();
        })
    };

    assert_eq!(
        finished_rx.recv_timeout(std::time::Duration::from_secs(3)),
        Ok(100)
    );
    worker.join().unwrap();
    assert_eq!(*values.lock().unwrap(), vec![100]);
}

/// #751 — a `value_changes` subscriber may call `recompute` on the
/// publishing thread, and the last published value is the stored one.
#[test]
fn value_changes_subscriber_may_recompute() {
    let property = DerivedProperty::new(0i32);
    let (values, _recorder) = record_value_changes(&property);
    let _bump = {
        let target = property.clone();
        property.value_changes().subscribe(move |value| {
            if value < 3 {
                target.recompute(|value| value + 1);
            }
        })
    };
    let (finished_tx, finished_rx) = mpsc::channel();
    let worker = {
        let property = property.clone();
        std::thread::spawn(move || {
            property.recompute(|value| value + 1);
            finished_tx.send(property.value()).unwrap();
        })
    };

    assert_eq!(
        finished_rx.recv_timeout(std::time::Duration::from_secs(3)),
        Ok(3)
    );
    worker.join().unwrap();
    assert_eq!(values.lock().unwrap().last(), Some(&3));
}

/// #751 — a `value_changes` subscriber that recomputes, while another
/// thread's `recompute` transform runs, does not deadlock either thread.
#[test]
fn subscriber_recompute_during_another_threads_transform_does_not_deadlock() {
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let (in_subscriber_tx, in_subscriber_rx) = mpsc::channel();
    let in_subscriber_tx = Mutex::new(Some(in_subscriber_tx));
    let _subscriber = {
        let target = property.clone();
        property.value_changes().subscribe(move |value| {
            if value == 5 {
                if let Some(tx) = in_subscriber_tx.lock().unwrap().take() {
                    tx.send(()).unwrap();
                }
                target.recompute(|value| value + 100);
            }
        })
    };
    let (snapshot, release, worker) = paused_recompute(&property, |value| value + 1);
    assert_eq!(snapshot, 0);
    let sender = std::thread::spawn(move || source.send(5));
    in_subscriber_rx
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    release.send(()).unwrap();

    within_timeout("recompute and source delivery", BOUND, move || {
        worker.join().unwrap();
        sender.join().unwrap();
    });
    assert_eq!(property.value(), 105);
    assert_eq!(property.value_changes().value(), 105);
}

/// #751 — a `value_changes` subscriber may wait for another thread's source
/// update; no lock is held while it runs.
#[test]
fn subscriber_may_wait_for_another_threads_source_update() {
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let _subscriber = {
        let source = source.clone();
        property.value_changes().subscribe(move |value| {
            if value == 1 {
                let source = source.clone();
                std::thread::spawn(move || source.send(7)).join().unwrap();
            }
        })
    };

    within_timeout("recompute", BOUND, {
        let property = property.clone();
        move || property.recompute(|value| value + 1)
    });
    assert_eq!(property.value(), 7);
    assert_eq!(property.value_changes().value(), 7);
}

/// #751 — a `recompute` waiting behind another one runs no commit once
/// `dispose()` has returned.
#[test]
fn recompute_waiting_behind_another_commits_nothing_after_dispose() {
    let property = DerivedProperty::new(0i32);
    let (snapshot, release, worker) = paused_recompute(&property, |value| value + 1);
    assert_eq!(snapshot, 0);
    let (waiting_tx, waiting_rx) = mpsc::channel();
    let waiting = {
        let property = property.clone();
        std::thread::spawn(move || {
            waiting_tx.send(()).unwrap();
            property.recompute(|value| value + 10);
        })
    };
    waiting_rx.recv().unwrap();

    property.dispose();
    let at_dispose = property.value();
    release.send(()).unwrap();
    worker.join().unwrap();
    waiting.join().unwrap();

    assert_eq!(property.value(), at_dispose);
}

type Recorded = Arc<Mutex<Vec<i32>>>;

/// Subscribes A (records, then panics) and B (records) to `stream`.
fn record_failing_then_healthy(
    stream: &ReadOnlyValueStream<i32>,
) -> (Recorded, Recorded, [vmx::ValueSubscription; 2]) {
    let a_values = Arc::new(Mutex::new(Vec::new()));
    let b_values = Arc::new(Mutex::new(Vec::new()));
    let (a_seen, b_seen) = (a_values.clone(), b_values.clone());
    let a = stream.subscribe(move |value| {
        a_seen.lock().unwrap().push(value);
        panic!("subscriber A failed");
    });
    let b = stream.subscribe(move |value| b_seen.lock().unwrap().push(value));
    (a_values, b_values, [a, b])
}

/// DPROP-013 — a failing ValueChanged subscriber stops neither the property nor the other subscribers
#[test]
fn failing_value_changed_subscriber_stops_neither_property_nor_others() {
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value * 10);
    let (a_values, b_values, _subscriptions) =
        record_failing_then_healthy(&property.value_changes());

    // The panics are caught per subscriber, so `send` returns normally.
    source.send(1);
    source.send(2);

    assert_eq!(property.value(), 20);
    assert_eq!(*a_values.lock().unwrap(), vec![10, 20]);
    assert_eq!(*b_values.lock().unwrap(), vec![10, 20]);
}

/// DPROP-013 — a failing ValueChanged subscriber stops neither a two-source property nor the other subscribers
#[test]
fn failing_value_changed_subscriber_stops_neither_two_source_property_nor_others() {
    let s1 = ValueStream::new(1);
    let s2 = ValueStream::new(2);
    let property = DerivedProperty::from_two(s1.clone(), s2.clone(), |a, b| a + b);
    let (a_values, b_values, _subscriptions) =
        record_failing_then_healthy(&property.value_changes());

    s1.send(10);
    s2.send(20);

    assert_eq!(property.value(), 30);
    assert_eq!(*a_values.lock().unwrap(), vec![12, 30]);
    assert_eq!(*b_values.lock().unwrap(), vec![12, 30]);
}

/// DPROP-015 — a panicking transform stops one recompute, and the property recovers
#[test]
fn panicking_transform_stops_one_recompute_and_recovers() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value: i32| {
        if value == 2 {
            panic!("bad input");
        }
        value * 10
    });
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));

    source.send(2);
    assert_eq!(property.value(), 10);
    assert!(values.lock().unwrap().is_empty());

    source.send(3);
    assert_eq!(property.value(), 30);
    assert_eq!(*values.lock().unwrap(), vec![30]);
    property.dispose();
}

/// DPROP-015 — a panicking first computation reaches the caller, and no property is created
#[test]
fn panicking_first_computation_panics_out_of_the_factory() {
    let source = ValueStream::new(2);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        DerivedProperty::from_one(source.clone(), |value: i32| {
            if value == 2 {
                panic!("bad input");
            }
            value * 10
        })
    }));
    assert!(result.is_err());
}

/// DPROP-016 — a completing source keeps the last value; ValueChanged completes only at dispose
#[test]
fn completing_source_keeps_the_last_value_until_dispose() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value * 10);
    let completed = Arc::new(Mutex::new(false));
    let flag = completed.clone();
    let _subscription = property
        .value_changes()
        .subscribe_with_completion(|_| {}, move || *flag.lock().unwrap() = true);

    source.dispose();
    assert_eq!(property.value(), 10);
    assert!(!*completed.lock().unwrap());

    property.dispose();
    assert!(*completed.lock().unwrap());
}

/// DPROP-017 — equality follows PartialEq: NaN is republished, and -0 equals 0
#[test]
fn nan_is_republished_and_negative_zero_equals_zero() {
    let source = ValueStream::new(1.0_f64);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));

    for value in [f64::NAN, f64::NAN, 0.0, -0.0] {
        source.send(value);
    }

    let published = values.lock().unwrap().clone();
    assert_eq!(published.len(), 3);
    assert!(published[0].is_nan() && published[1].is_nan());
    assert_eq!(published[2], 0.0);
    property.dispose();
}

/// DPROP-017 — a value-equal new instance is not republished
#[test]
fn value_equal_new_instance_is_not_republished() {
    #[derive(Clone, Debug, PartialEq)]
    struct Point {
        x: i32,
    }

    let source = ValueStream::new(Point { x: 0 });
    let property = DerivedProperty::from_one(source.clone(), |value: Point| value);
    let values = Arc::new(Mutex::new(Vec::new()));
    let seen = values.clone();
    let _subscription = property
        .value_changes()
        .subscribe(move |value: Point| seen.lock().unwrap().push(value));

    source.send(Point { x: 1 });
    source.send(Point { x: 1 });

    assert_eq!(*values.lock().unwrap(), vec![Point { x: 1 }]);
    property.dispose();
}

const DONE: i32 = -1;

/// Records each value that `stream` delivers, and `DONE` for the completion.
fn record_until_done(stream: &ReadOnlyValueStream<i32>) -> (Recorded, vmx::ValueSubscription) {
    let seen = Recorded::default();
    let (values, completion) = (seen.clone(), seen.clone());
    let subscription = stream.subscribe_with_completion(
        move |value| values.lock().unwrap().push(value),
        move || completion.lock().unwrap().push(DONE),
    );
    (seen, subscription)
}

/// DPROP-018 — `values` replays the current value, then delivers each later value
#[test]
fn values_replays_the_current_value_then_delivers_each_later_value() {
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let log = Arc::new(Mutex::new(Vec::new()));
    let note = |name: &'static str| {
        let (log, property) = (log.clone(), property.clone());
        move |value: i32| log.lock().unwrap().push((name, value, property.value()))
    };
    let on_a = note("A");
    let _a = property.values().subscribe(move |value| {
        on_a(value);
        panic!("subscriber A failed");
    });
    let _c = property.value_changes().subscribe(note("C"));

    source.send(1);
    source.send(1);
    let (b, _recorded) = record_until_done(&property.values());
    assert_eq!(*b.lock().unwrap(), vec![1]);
    let _b = property.values().subscribe(note("B"));
    source.send(2);

    assert_eq!(*b.lock().unwrap(), vec![1, 2]);
    assert_eq!(
        *log.lock().unwrap(),
        vec![
            ("A", 0, 0),
            ("C", 1, 1),
            ("A", 1, 1),
            ("B", 1, 1),
            ("C", 2, 2),
            ("A", 2, 2),
            ("B", 2, 2),
        ]
    );
}

/// DPROP-019 — `values` completes at disposal and runs no transform of its own
#[test]
fn values_completes_at_disposal_and_adds_no_source_subscription() {
    let source = ValueStream::new(7);
    let runs = Arc::new(Mutex::new(0));
    let counted = runs.clone();
    let property = DerivedProperty::from_one(source.clone(), move |value: i32| {
        *counted.lock().unwrap() += 1;
        value
    });
    let runs_before = *runs.lock().unwrap();
    let (a, _a) = record_until_done(&property.values());
    let (b, _b) = record_until_done(&property.values());
    assert_eq!(*runs.lock().unwrap(), runs_before);

    source.dispose();
    let (late, _late) = record_until_done(&property.values());
    for seen in [&a, &b, &late] {
        assert_eq!(*seen.lock().unwrap(), vec![7]);
    }

    property.dispose();
    property.dispose();
    for seen in [&a, &b] {
        assert_eq!(*seen.lock().unwrap(), vec![7, DONE]);
    }
    let (after, _after) = record_until_done(&property.values());
    assert_eq!(*after.lock().unwrap(), vec![DONE]);
}

/// DPROP-019 — a `values` subscriber that disposes the property ends every
/// subscriber after the same value
#[test]
fn a_values_subscriber_that_disposes_ends_every_subscriber_after_the_same_value() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let a = Recorded::default();
    let (values, completion, target) = (a.clone(), a.clone(), property.clone());
    let _a = property.values().subscribe_with_completion(
        move |value| {
            values.lock().unwrap().push(value);
            if value == 2 {
                target.dispose();
            }
        },
        move || completion.lock().unwrap().push(DONE),
    );
    let (b, _b) = record_until_done(&property.values());

    source.send(2);
    assert_eq!(*a.lock().unwrap(), vec![1, 2, DONE]);
    assert_eq!(*b.lock().unwrap(), vec![1, 2, DONE]);
}

/// DPROP-020 — `values` keeps the stored order when a subscriber changes a source
#[test]
fn values_keeps_the_stored_order_when_a_subscriber_changes_a_source() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let a = Recorded::default();
    let c = Recorded::default();
    let added = Arc::new(Mutex::new(Vec::new()));

    // A records a value at the end of its callback, so a nested delivery
    // would come first.
    let (seen, writer, target, keep) = (a.clone(), source.clone(), property.clone(), added.clone());
    let _a = property.values().subscribe(move |value| {
        if value == 2 {
            writer.send(3);
        }
        if value == 6 {
            let new = record_until_done(&target.values());
            keep.lock().unwrap().push(new);
        }
        seen.lock().unwrap().push(value);
    });
    let (b, _b) = record_until_done(&property.values());
    let (seen, writer, target, keep) = (c.clone(), source.clone(), property.clone(), added.clone());
    let _c = property.value_changes().subscribe(move |value| {
        seen.lock().unwrap().push(value);
        if value == 4 {
            writer.send(5);
        }
        if value == 6 {
            let new = record_until_done(&target.values());
            keep.lock().unwrap().push(new);
        }
    });

    source.send(2);
    assert_eq!(*a.lock().unwrap(), vec![1, 2, 3]);
    assert_eq!(*b.lock().unwrap(), vec![1, 2, 3]);
    assert_eq!(*c.lock().unwrap(), vec![2, 3]);

    source.send(4);
    assert_eq!(a.lock().unwrap()[3..], [4, 5]);
    assert_eq!(b.lock().unwrap()[3..], [4, 5]);

    source.send(6);
    {
        let added = added.lock().unwrap();
        assert_eq!(added.len(), 2);
        for (seen, _) in added.iter() {
            assert_eq!(*seen.lock().unwrap(), vec![6]);
        }
    }

    let late = Recorded::default();
    let (seen, writer) = (late.clone(), source.clone());
    let _late = property.values().subscribe(move |value| {
        seen.lock().unwrap().push(value);
        if value == 6 {
            writer.send(7);
        }
    });
    assert_eq!(*late.lock().unwrap(), vec![6, 7]);
    assert_eq!(a.lock().unwrap()[5..], [6, 7]);
    assert_eq!(b.lock().unwrap()[5..], [6, 7]);
}

/// The first Rust difference of ADR-0009 §2.49: a subscriber that changes the
/// value several times during its replay receives only the last one.
#[test]
fn a_values_replay_skips_to_the_last_value_that_its_subscriber_stores() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let seen = Recorded::default();
    let (values, writer) = (seen.clone(), source.clone());
    let _subscription = property.values().subscribe(move |value| {
        values.lock().unwrap().push(value);
        if value == 1 {
            for later in [2, 3, 4] {
                writer.send(later);
            }
        }
    });

    assert_eq!(*seen.lock().unwrap(), vec![1, 4]);
}

#[test]
fn a_value_changes_subscriber_that_disposes_leaves_the_stored_value_to_values() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let target = property.clone();
    let _changes = property
        .value_changes()
        .subscribe(move |_| target.dispose());
    let (seen, _values) = record_until_done(&property.values());

    source.send(2);
    assert_eq!(*seen.lock().unwrap(), vec![1, 2, DONE]);
    assert_eq!(
        property.values().value(),
        2,
        "the handle keeps the last value"
    );
}

#[test]
fn values_seeds_and_follows_a_derived_property_over_another_one() {
    let source = ValueStream::new(1);
    let first = DerivedProperty::from_one(source.clone(), |value| value * 10);
    let second = DerivedProperty::from_one(first.values(), |value| value + 1);

    assert_eq!(second.value(), 11);
    source.send(2);
    assert_eq!(second.value(), 21);
}

#[test]
fn a_values_subscription_that_races_a_source_on_another_thread_ends_with_the_last_value() {
    const LAST: i32 = 5_000;
    let source = ValueStream::new(0);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let emitter = std::thread::spawn(move || (1..=LAST).for_each(|value| source.send(value)));
    let mut records = Vec::new();
    while !emitter.is_finished() && records.len() < 500 {
        records.push(record_until_done(&property.values()));
    }
    emitter.join().unwrap();

    assert!(!records.is_empty());
    for (seen, _) in &records {
        let seen = seen.lock().unwrap();
        assert!(seen.windows(2).all(|pair| pair[0] < pair[1]), "{seen:?}");
        assert_eq!(seen.last(), Some(&LAST));
    }
}

/// DPROP-021 — `value_changes` delivers the values in order to every subscriber, also when
/// a subscriber changes a source (spec/15 §4.3, ADR-0474 §3: the Rust order is kept).
#[test]
fn dprop_021_value_changes_delivers_the_values_in_order_to_every_subscriber() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let first = Arc::new(Mutex::new(Vec::new()));
    let second = Arc::new(Mutex::new(Vec::new()));

    let (seen, writer) = (first.clone(), source.clone());
    let _first = property.value_changes().subscribe(move |value| {
        seen.lock().unwrap().push(value);
        if value == 2 {
            writer.send(3);
        }
    });
    let seen = second.clone();
    let _second = property
        .value_changes()
        .subscribe(move |value| seen.lock().unwrap().push(value));

    source.send(2);

    assert_eq!(*first.lock().unwrap(), vec![2, 3]);
    assert_eq!(*second.lock().unwrap(), vec![2, 3]);
    assert_eq!(property.value(), 3);
}

/// DPROP-021 — disposal inside a delivery completes `value_changes` once and drops the change
/// that waits. In Rust the nested change waits in the source stream, so it reaches the disposed
/// property only after the disposal and is dropped there (spec/15 §4.3).
#[test]
fn dprop_021_disposal_inside_a_delivery_drops_the_waiting_change() {
    let source = ValueStream::new(1);
    let property = DerivedProperty::from_one(source.clone(), |value| value);
    let second = Arc::new(Mutex::new(Vec::new()));
    let completions = Arc::new(Mutex::new(0));

    let (writer, target) = (source.clone(), property.clone());
    let _first = property.value_changes().subscribe(move |value| {
        if value == 2 {
            writer.send(3);
            target.dispose();
        }
    });
    let (seen, done) = (second.clone(), completions.clone());
    let _second = property.value_changes().subscribe_with_completion(
        move |value| seen.lock().unwrap().push(value),
        move || *done.lock().unwrap() += 1,
    );

    source.send(2);

    assert_eq!(*second.lock().unwrap(), vec![2]);
    assert_eq!(*completions.lock().unwrap(), 1);
}
