//! `SelectionSet<TKey>` keyed multi-selection (spec/21-collections.md §11, ADR-0324).

use std::hash::Hash;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vmx::{SelectionSet, ValueSubscription};

/// Subscribes to the set's `changed()` stream and records every value it delivers.
fn record<K>(set: &SelectionSet<K>) -> (Arc<Mutex<Vec<Vec<K>>>>, ValueSubscription)
where
    K: Hash + Eq + Clone + Send + Sync + 'static,
{
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let subscription = set
        .changed()
        .subscribe(move |items| sink.lock().unwrap().push(items));
    (seen, subscription)
}

/// COL-095 — each selection-set operation emits once, and nothing when unchanged
#[test]
fn col_095_each_selection_set_operation_emits_once_and_nothing_when_unchanged() {
    // The helper is `Send + Sync` (spec/21 §11 S.4); this fails to compile otherwise.
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<SelectionSet<&'static str>>();

    let set = SelectionSet::new();
    let (seen, _subscription) = record(&set);

    assert!(set.add("a"));
    assert!(!set.add("a"));
    assert!(set.toggle("b"));
    assert!(!set.toggle("a"));
    set.add_range(["c", "b", "d"]);
    set.add_range(["c"]);
    set.replace(["d", "c", "d"]);
    set.replace(["d", "c"]);
    set.retain(|key| *key != "c");
    set.retain(|_| true);
    set.clear();
    set.clear();

    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            vec!["a"],
            vec!["a", "b"],
            vec!["b"],
            vec!["b", "c", "d"],
            vec!["d", "c"],
            vec!["d"],
            vec![],
        ]
    );
    assert!(set.items().is_empty());
    assert_eq!(set.count(), 0);
    assert!(!set.contains(&"a"));
}

/// COL-096 — a change made during delivery reaches every subscriber in order
#[test]
fn col_096_a_change_made_during_delivery_reaches_every_subscriber_in_order() {
    let set = SelectionSet::<u32>::new();
    let reentrant = set.clone();
    let first_seen = Arc::new(Mutex::new(Vec::new()));
    let first_sink = Arc::clone(&first_seen);
    let _first = set.changed().subscribe(move |items: Vec<u32>| {
        if items == [1] {
            reentrant.add(2);
        }
        first_sink.lock().unwrap().push(items);
    });
    let (second_seen, _second) = record(&set);

    assert!(set.add(1));

    assert_eq!(*first_seen.lock().unwrap(), vec![vec![1], vec![1, 2]]);
    assert_eq!(*second_seen.lock().unwrap(), vec![vec![1], vec![1, 2]]);
}

/// COL-097 — disposal empties the set and completes `Changed`
#[test]
fn col_097_disposal_empties_the_set_and_completes_changed() {
    let set = SelectionSet::<u32>::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let completions = Arc::new(AtomicUsize::new(0));
    let completed = Arc::clone(&completions);
    let _subscription = set.changed().subscribe_with_completion(
        move |items: Vec<u32>| sink.lock().unwrap().push(items),
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );
    assert!(set.add(1));

    set.dispose();
    set.dispose();
    assert!(!set.add(2));
    assert!(!set.remove(&1));
    assert!(!set.toggle(3));
    set.add_range([4]);
    set.replace([5]);
    set.clear();
    let keep_calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&keep_calls);
    set.retain(move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        true
    });

    assert_eq!(completions.load(Ordering::SeqCst), 1);
    assert_eq!(*seen.lock().unwrap(), vec![vec![1]]);
    assert!(set.items().is_empty());
    assert_eq!(set.count(), 0);
    assert!(!set.contains(&1));
    assert_eq!(keep_calls.load(Ordering::SeqCst), 0);
}
