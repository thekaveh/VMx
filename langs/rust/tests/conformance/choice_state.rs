//! `ChoiceState<T>`, one value among N (spec/14-capabilities.md §5, ADR-0449).

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};

use vmx::{ChoiceOption, ChoiceState, ValueSubscription, VmxError, VmxResult};

type Seen = Arc<Mutex<Vec<&'static str>>>;

/// A choice over a, b and c.
fn abc() -> ChoiceState<&'static str> {
    ChoiceState::new(vec!["a", "b", "c"]).unwrap()
}

/// Records every value and the completion of `current_changed()`.
fn record(choice: &ChoiceState<&'static str>) -> (Seen, ValueSubscription) {
    let seen = Seen::default();
    let (values, completions) = (Arc::clone(&seen), Arc::clone(&seen));
    let subscription = choice.current_changed().subscribe_with_completion(
        move |value| values.lock().unwrap().push(value),
        move || completions.lock().unwrap().push("completed"),
    );
    (seen, subscription)
}

/// The values of the rows for which `flag` is true.
fn rows_with(
    choice: &ChoiceState<&'static str>,
    flag: fn(&ChoiceOption<&'static str>) -> bool,
) -> Vec<&'static str> {
    let rows = choice.options();
    rows.iter()
        .filter(|row| flag(row))
        .map(|row| row.value)
        .collect()
}

fn assert_invalid<T>(result: VmxResult<T>) {
    assert!(matches!(result, Err(VmxError::InvalidArgument(_))));
}

/// CHOICE-001 — ChoiceState starts at the first value or at a valid initial value
#[test]
fn choice_001_starts_at_the_first_or_the_initial_value() {
    // The helper is `Send + Sync` for a value that is only `Send` (spec/14 §5.5).
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<ChoiceState<std::cell::Cell<i32>>>();

    // `new` takes ownership of the list, so its caller has none to change.
    let first = abc();
    let second = abc()
        .with_enabled(|value| *value != "b")
        .with_initial("b")
        .unwrap();
    assert_eq!(first.current(), "a");
    assert_eq!(second.current(), "b");
    assert_eq!(first.values(), ["a", "b", "c"]);
    assert_eq!(second.values(), ["a", "b", "c"]);
    assert!(!second.can_select(&"b"));

    assert_invalid(ChoiceState::<&str>::new(Vec::new()));
    assert_invalid(ChoiceState::new(vec!["a", "b", "a"]));
    assert_invalid(abc().with_initial("z"));
}

/// CHOICE-002 — ChoiceState emits once per effective selection, in order
#[test]
fn choice_002_emits_once_per_effective_selection_in_order() {
    let choice = ChoiceState::new(vec!["a", "b", "c", "d"])
        .unwrap()
        .with_enabled(|value| *value != "d");
    let first = Seen::default();
    let current_inside = Seen::default();
    let _following = {
        let (choice, first) = (choice.clone(), Arc::clone(&first));
        let current_inside = Arc::clone(&current_inside);
        choice.clone().current_changed().subscribe(move |value| {
            first.lock().unwrap().push(value);
            if value == "c" {
                choice.select("a");
                // The state changes at once; only the delivery waits.
                current_inside.lock().unwrap().push(choice.current());
            }
        })
    };
    let (second, _recording) = record(&choice);

    assert!(first.lock().unwrap().is_empty());
    assert!(second.lock().unwrap().is_empty());
    assert_eq!(
        ["a", "b", "c", "d", "z"].map(|value| choice.can_select(&value)),
        [true, true, true, false, false]
    );

    for value in ["b", "b", "z", "d"] {
        choice.select(value);
    }
    assert_eq!(choice.current(), "b");
    assert_eq!(*first.lock().unwrap(), ["b"]);
    assert_eq!(*second.lock().unwrap(), ["b"]);

    choice.select("c");
    assert_eq!(*first.lock().unwrap(), ["b", "c", "a"]);
    assert_eq!(*second.lock().unwrap(), ["b", "c", "a"]);
    assert_eq!(*current_inside.lock().unwrap(), ["a"]);
    assert_eq!(choice.current(), "a");
}

/// CHOICE-003 — ChoiceState option rows describe the values around the current one
#[test]
fn choice_003_rows_describe_the_values_around_the_current_one() {
    let disabled = Arc::new(Mutex::new(HashSet::from(["c"])));
    let rejected = Arc::clone(&disabled);
    let choice = abc()
        .with_initial("b")
        .unwrap()
        .with_label(|value| value.to_uppercase())
        .with_enabled(move |value| !rejected.lock().unwrap().contains(value));

    let rows = choice.options();
    let labels: Vec<_> = rows
        .iter()
        .map(|row| (row.value, row.label.as_str()))
        .collect();
    assert_eq!(labels, [("a", "A"), ("b", "B"), ("c", "C")]);
    assert_eq!(rows_with(&choice, |row| row.is_current), ["b"]);
    assert_eq!(rows_with(&choice, |row| row.is_enabled), ["a", "b"]);
    assert_eq!(rows_with(&choice, |row| row.is_before_current), ["a"]);
    assert_eq!(rows_with(&choice, |row| row.is_after_current), ["c"]);

    choice.select("a");
    assert_eq!(rows_with(&choice, |row| row.is_current), ["a"]);
    assert!(rows_with(&choice, |row| row.is_before_current).is_empty());
    assert_eq!(rows_with(&choice, |row| row.is_after_current), ["b"]);

    disabled.lock().unwrap().clear();
    choice.select("c");
    assert_eq!(rows_with(&choice, |row| row.is_current), ["c"]);
    assert_eq!(rows_with(&choice, |row| row.is_before_current), ["b"]);
    assert!(rows_with(&choice, |row| row.is_after_current).is_empty());

    disabled.lock().unwrap().insert("c");
    assert_eq!(choice.current(), "c");
    // A row has value equality.
    assert_eq!(
        choice.options()[2],
        ChoiceOption {
            value: "c",
            label: "C".to_string(),
            is_current: true,
            is_enabled: false,
            is_before_current: false,
            is_after_current: false,
        }
    );
}

/// CHOICE-003 — the default label of a string value is that string
#[test]
fn choice_003_the_default_label_of_a_string_is_that_string() {
    #[derive(Clone, Debug, PartialEq)]
    enum Size {
        Small,
    }
    let label = |rows: Vec<String>| rows.into_iter().next().unwrap();
    assert_eq!(label(labels(&abc())), "a");
    let owned = ChoiceState::new(vec!["a".to_string()]).unwrap();
    assert_eq!(label(labels(&owned)), "a");
    // Any other value takes its `Debug` text.
    let size = ChoiceState::new(vec![Size::Small]).unwrap();
    assert_eq!(label(labels(&size)), "Small");
}

fn labels<T: Clone + PartialEq + std::fmt::Debug + Send>(choice: &ChoiceState<T>) -> Vec<String> {
    choice.options().into_iter().map(|row| row.label).collect()
}

/// CHOICE-004 — The ChoiceState select command selects its parameter
#[test]
fn choice_004_the_select_command_selects_its_parameter() {
    let choice = abc().with_enabled(|value| *value != "c");
    let failures = Arc::new(AtomicUsize::new(0));
    let failing = Arc::clone(&failures);
    let _failing = choice.current_changed().subscribe(move |_| {
        failing.fetch_add(1, Ordering::SeqCst);
        panic!("consumer fails");
    });
    let command = choice.select_command();
    let raised = Arc::new(AtomicUsize::new(0));
    let raises = Arc::clone(&raised);
    let _raises = command.can_execute_changed().subscribe(move |_| {
        raises.fetch_add(1, Ordering::SeqCst);
    });

    for value in ["a", "b", "c", "z"] {
        assert_eq!(command.can_execute(&value), choice.can_select(&value));
    }
    assert_eq!(
        ["a", "b", "c", "z"].map(|value| command.can_execute(&value)),
        [true, true, false, false]
    );

    for value in ["c", "z", "a"] {
        command.execute(value);
    }
    assert_eq!(choice.current(), "a");
    assert_eq!(raised.load(Ordering::SeqCst), 0);

    command.execute("b");
    assert_eq!(choice.current(), "b");
    assert_eq!(raised.load(Ordering::SeqCst), 1);

    choice.select("a");
    assert_eq!(choice.current(), "a");
    assert_eq!(raised.load(Ordering::SeqCst), 2);
    assert_eq!(failures.load(Ordering::SeqCst), 2);

    // Every read, also through a clone, returns the same command: disposing one
    // makes the others inert.
    choice.clone().select_command().dispose();
    assert!(!command.can_execute(&"b"));
}

/// CHOICE-005 — ChoiceState disposal completes the stream once and makes it inert
#[test]
fn choice_005_disposal_completes_the_stream_once_and_makes_the_helper_inert() {
    let choice = abc().with_initial("b").unwrap();
    let command = choice.select_command();
    let (log, _subscription) = record(&choice);

    choice.dispose();
    choice.clone().dispose();
    choice.select("c");
    command.execute("c");

    assert_eq!(*log.lock().unwrap(), ["completed"]);
    assert_eq!(choice.current(), "b");
    assert_eq!(choice.values(), ["a", "b", "c"]);
    assert!(!choice.can_select(&"c"));
    assert!(!command.can_execute(&"c"));
    assert!(rows_with(&choice, |row| row.is_enabled).is_empty());

    let (late, _late_subscription) = record(&choice);
    assert_eq!(*late.lock().unwrap(), ["completed"]);

    let unread = abc();
    unread.dispose();
    let inert = unread.select_command();
    inert.execute("b");
    assert!(!inert.can_execute(&"b"));
    assert_eq!(unread.current(), "a");
}

// ── Edge cases that no conformance ID covers ─────────────────────────────────

#[test]
fn the_enabled_function_can_select_or_dispose() {
    let shared: Arc<Mutex<Option<ChoiceState<&'static str>>>> = Arc::default();
    let react = Arc::new(Mutex::new("select"));
    let (inner, reaction) = (Arc::clone(&shared), Arc::clone(&react));
    let choice = abc().with_enabled(move |_| {
        let choice = inner.lock().unwrap().clone();
        let reaction = std::mem::take(&mut *reaction.lock().unwrap());
        match (choice, reaction) {
            (Some(choice), "select") => choice.select("b"),
            (Some(choice), "dispose") => choice.dispose(),
            _ => {}
        }
        true
    });
    *shared.lock().unwrap() = Some(choice.clone());
    let (seen, _subscription) = record(&choice);

    choice.select("b");
    assert_eq!(*seen.lock().unwrap(), ["b"], "the inner call selected it");
    *react.lock().unwrap() = "dispose";
    choice.select("c");
    assert_eq!(choice.current(), "b");
    assert_eq!(*seen.lock().unwrap(), ["b", "completed"]);
    // The closure holds the choice: break that cycle.
    shared.lock().unwrap().take();
}

#[test]
fn a_panic_of_the_enabled_function_reaches_the_caller_and_changes_nothing() {
    let choice = abc().with_enabled(|_| panic!("enabled"));
    let (seen, _subscription) = record(&choice);
    let selecting = choice.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| selecting.select("b")));
    assert!(result.is_err());
    assert!(!choice.select_command().can_execute(&"b"));
    assert_eq!(choice.current(), "a");
    assert!(seen.lock().unwrap().is_empty());
}

#[test]
fn a_value_that_does_not_equal_itself_is_never_found() {
    let choice = ChoiceState::new(vec![f64::NAN, 1.0]).unwrap();
    assert!(!choice.can_select(&f64::NAN));
    assert!(choice.options()[0].is_current);
    choice.select(1.0);
    choice.select(f64::NAN);
    assert_eq!(choice.current(), 1.0);
    assert_invalid(choice.with_initial(f64::NAN));
}

#[test]
fn a_nested_execute_selects_at_once_as_in_the_other_flavors() {
    let choice = abc();
    let current_inside = Seen::default();
    let _subscription = {
        let (choice, inside) = (choice.clone(), Arc::clone(&current_inside));
        choice.clone().current_changed().subscribe(move |value| {
            if value == "b" {
                choice.select_command().execute("c");
                inside.lock().unwrap().push(choice.current());
            }
        })
    };
    choice.select_command().execute("b");
    assert_eq!(*current_inside.lock().unwrap(), ["c"]);
}

#[test]
fn a_subscriber_can_dispose_the_choice_during_a_delivery() {
    let choice = abc();
    let log = Seen::default();
    let _subscription = {
        let (choice, log, done) = (choice.clone(), Arc::clone(&log), Arc::clone(&log));
        choice.clone().current_changed().subscribe_with_completion(
            move |value| {
                log.lock().unwrap().push(value);
                choice.dispose();
            },
            move || done.lock().unwrap().push("completed"),
        )
    };
    let (later, _later_subscription) = record(&choice);
    choice.select("b");
    assert_eq!(*log.lock().unwrap(), ["b", "completed"]);
    // A later subscriber still receives the value in progress (ADR-0449 §3).
    assert_eq!(*later.lock().unwrap(), ["b", "completed"]);
}

#[test]
fn the_with_methods_return_a_choice_of_their_own() {
    let shared = abc();
    let (seen, _subscription) = record(&shared);
    let other = shared.clone().with_label(|_| "label".to_string());
    other.select("b");
    assert_eq!(shared.current(), "a");
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(shared.options()[0].label, "a");
    shared.dispose();
    assert!(other.can_select(&"c"));
}

#[test]
fn concurrent_selections_end_on_the_current_value() {
    for _ in 0..50 {
        let choice = ChoiceState::new((0..64).collect::<Vec<i32>>()).unwrap();
        let last = Arc::new(Mutex::new(0));
        let sink = Arc::clone(&last);
        let _subscription = choice
            .current_changed()
            .subscribe(move |value| *sink.lock().unwrap() = value);
        let start = Arc::new(Barrier::new(4));
        let threads: Vec<_> = (0..4)
            .map(|thread| {
                let (choice, start) = (choice.clone(), Arc::clone(&start));
                std::thread::spawn(move || {
                    start.wait();
                    for step in 0..16 {
                        choice.select(thread * 16 + step);
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        assert_eq!(*last.lock().unwrap(), choice.current());
    }
}
