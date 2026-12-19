//! `ChangeSet<TKey>` keyed change marks (spec/21-collections.md §10, ADR-0309).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use vmx::{ChangeSet, ChangeSetDiff, SelectionSet};

fn empty<K>() -> ChangeSetDiff<K> {
    ChangeSetDiff {
        added: Vec::new(),
        changed: Vec::new(),
        removed: Vec::new(),
    }
}

/// COL-088 — change-set marks coalesce per key
#[test]
fn col_088_change_set_marks_coalesce_per_key() {
    let set = ChangeSet::new();
    set.mark_added("a");
    set.mark_changed("a");
    set.mark_added("b");
    set.mark_removed("b");
    set.mark_removed("c");
    set.mark_added("c");
    set.mark_changed("d");
    set.mark_removed("d");
    set.mark_removed("e");
    set.mark_changed("e");
    set.mark_changed("f");
    set.mark_added("f");
    set.mark_added("b");

    assert_eq!(set.count(), 6);
    assert_eq!(
        set.take(),
        ChangeSetDiff {
            added: vec!["a", "b"],
            changed: vec!["c", "f"],
            removed: vec!["d", "e"],
        }
    );
}

/// COL-089 — `Take` returns the set's order and empties the set
#[test]
fn col_089_take_returns_the_set_order_and_empties_the_set() {
    let set = ChangeSet::new();
    set.mark_changed("x");
    set.mark_changed("y");
    set.mark_changed("z");
    set.mark_removed("x");

    assert_eq!(
        set.take(),
        ChangeSetDiff {
            added: Vec::new(),
            changed: vec!["y", "z"],
            removed: vec!["x"],
        }
    );
    assert!(set.is_empty());
    assert_eq!(set.take(), empty());
}

/// COL-090 — `Pending` emits once per empty-to-non-empty mark
#[test]
fn col_090_pending_emits_once_per_empty_to_non_empty_mark() {
    let set = ChangeSet::new();
    let emissions = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&emissions);
    let _subscription = set.pending().subscribe(move |()| {
        counter.fetch_add(1, Ordering::SeqCst);
    });

    set.mark_changed(1);
    set.mark_changed(2);
    set.mark_changed(1);
    set.take();
    set.mark_changed(3);
    assert_eq!(emissions.load(Ordering::SeqCst), 2);

    // The stream is hot: a subscriber added after an emission gets no replay.
    let late = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&late);
    let _late = set.pending().subscribe(move |()| {
        counter.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(late.load(Ordering::SeqCst), 0);
}

/// COL-091 — a mark made during a flush belongs to the next take
#[test]
fn col_091_a_mark_made_during_a_flush_belongs_to_the_next_take() {
    let set: ChangeSet<&str> = ChangeSet::new();
    let takes = Arc::new(Mutex::new(Vec::new()));
    let first_call = Arc::new(AtomicBool::new(true));

    let host = set.clone();
    let recorded = Arc::clone(&takes);
    let flag = Arc::clone(&first_call);
    let _subscription = set.pending().subscribe(move |()| {
        recorded.lock().unwrap().push(host.take());
        if flag.swap(false, Ordering::SeqCst) {
            host.mark_changed("b");
        }
    });

    set.mark_changed("a");

    assert_eq!(
        *takes.lock().unwrap(),
        vec![
            ChangeSetDiff {
                added: Vec::new(),
                changed: vec!["a"],
                removed: Vec::new(),
            },
            ChangeSetDiff {
                added: Vec::new(),
                changed: vec!["b"],
                removed: Vec::new(),
            },
        ]
    );
}

/// COL-092 — disposal clears the set and completes `Pending`
#[test]
fn col_092_disposal_clears_the_set_and_completes_pending() {
    let set = ChangeSet::new();
    let emissions = Arc::new(AtomicUsize::new(0));
    let completions = Arc::new(AtomicUsize::new(0));
    let on_value = Arc::clone(&emissions);
    let on_complete = Arc::clone(&completions);
    let _subscription = set.pending().subscribe_with_completion(
        move |()| {
            on_value.fetch_add(1, Ordering::SeqCst);
        },
        move || {
            on_complete.fetch_add(1, Ordering::SeqCst);
        },
    );

    set.mark_changed(1);
    set.dispose();
    set.dispose();
    set.mark_changed(2);

    assert_eq!(emissions.load(Ordering::SeqCst), 1);
    assert_eq!(completions.load(Ordering::SeqCst), 1);
    assert_eq!(set.count(), 0);
    assert_eq!(set.take(), empty());
}

/// COL-098 — a failing ChangeSet or SelectionSet subscriber does not stop the others
#[test]
fn a_failing_change_set_or_selection_set_subscriber_does_not_stop_the_others() {
    // Rust catches each subscriber's panic, so the mark and the add return
    // normally (spec 03 §3.6 rule 5).
    let changes = ChangeSet::<i32>::new();
    let a = Arc::new(AtomicUsize::new(0));
    let b = Arc::new(AtomicUsize::new(0));
    let _subscription_a = changes.pending().subscribe({
        let a = Arc::clone(&a);
        move |()| {
            if a.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("A");
            }
        }
    });
    let _subscription_b = changes.pending().subscribe({
        let b = Arc::clone(&b);
        move |()| {
            b.fetch_add(1, Ordering::SeqCst);
        }
    });

    changes.mark_added(1);
    let _ = changes.take();
    changes.mark_added(2);

    assert_eq!(
        a.load(Ordering::SeqCst),
        2,
        "the failing subscriber stays attached"
    );
    assert_eq!(
        b.load(Ordering::SeqCst),
        2,
        "a failing subscriber does not stop a later one"
    );

    let selection = SelectionSet::<i32>::new();
    let c = Arc::new(AtomicUsize::new(0));
    let d = Arc::new(AtomicUsize::new(0));
    let _subscription_c = selection.changed().subscribe({
        let c = Arc::clone(&c);
        move |_: Vec<i32>| {
            if c.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("C");
            }
        }
    });
    let _subscription_d = selection.changed().subscribe({
        let d = Arc::clone(&d);
        move |_: Vec<i32>| {
            d.fetch_add(1, Ordering::SeqCst);
        }
    });

    selection.add(1);
    selection.add(2);

    assert_eq!(
        c.load(Ordering::SeqCst),
        2,
        "the failing subscriber stays attached"
    );
    assert_eq!(
        d.load(Ordering::SeqCst),
        2,
        "a failing subscriber does not stop a later one"
    );
}
