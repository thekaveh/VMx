//! COL-082 — `ObservableList::collection_changed` sends one collection-change
//! message for each effective change, after the granular event and before
//! `Count`, and a read-only view forwards it.
//!
//! COL-083 — the stream sends one `Reset` at the outermost batch exit, and a
//! failing subscriber of the stream skips no later step.
//!
//! The stream is the list's local collection-change hub. Each `ObservableList`
//! change reaches its granular stream, then the stream, then `Count`
//! (spec/21-collections.md §3.2, §3.3, §3.5; ADR-0220; ADR-0304).

use std::sync::{Arc, Mutex};

use vmx::{Message, MessageHub, ObservableList, ObservableMultiDictionary};

type Log = Arc<Mutex<Vec<String>>>;
type Dictionary = ObservableMultiDictionary<&'static str, i32, &'static str>;

fn note(log: &Log, entry: &str) {
    log.lock().unwrap().push(entry.to_string());
}

fn drain_log(log: &Log) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// COL-082 — each effective change sends one collection-change message after its granular event and before `Count`
#[test]
fn col_082_collection_changed_sends_once_per_effective_change_in_order() {
    let list = ObservableList::<i32>::new(1);
    let log: Log = Arc::default();
    let sink = Arc::clone(&log);
    let _added = list.item_added().subscribe(move |_| note(&sink, "added"));
    let sink = Arc::clone(&log);
    let _removed = list
        .item_removed()
        .subscribe(move |_| note(&sink, "removed"));
    let sink = Arc::clone(&log);
    let _replaced = list
        .item_replaced()
        .subscribe(move |_| note(&sink, "replaced"));
    let sink = Arc::clone(&log);
    let _reset = list.reset().subscribe(move |()| note(&sink, "reset"));
    let sink = Arc::clone(&log);
    let _count = list
        .property_changed()
        .subscribe(move |name| note(&sink, name));
    let sink = Arc::clone(&log);
    let _changed = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(changed) = message {
            note(&sink, &format!("changed:{:?}", changed.action));
        }
    });

    list.push(1);
    assert_eq!(drain_log(&log), ["added", "changed:Add", "Count"]);
    list.insert(0, 2).unwrap();
    assert_eq!(drain_log(&log), ["added", "changed:Add", "Count"]);
    list.replace(0, 3).unwrap();
    assert_eq!(drain_log(&log), ["replaced", "changed:Replace"]);
    assert!(list.remove(&1));
    assert_eq!(drain_log(&log), ["removed", "changed:Remove", "Count"]);
    list.replace_all([3]);
    assert_eq!(drain_log(&log), ["reset", "changed:Reset"]);
    list.replace_all([4, 5]);
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);
    list.clear();
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);

    list.clear();
    list.replace_all(Vec::<i32>::new());
    assert!(!list.remove(&9));
    assert!(
        drain_log(&log).is_empty(),
        "a no-op must send no collection-change message"
    );
}

/// COL-082 — a read-only view forwards the collection-change stream of its list
#[test]
fn col_082_read_only_view_forwards_collection_changed() {
    let dictionary: Dictionary = ObservableMultiDictionary::new(1);
    let keys = dictionary.keys1();
    let log: Log = Arc::default();
    let sink = Arc::clone(&log);
    let _added = keys.item_added().subscribe(move |_| note(&sink, "added"));
    let sink = Arc::clone(&log);
    let _reset = keys.reset().subscribe(move |()| note(&sink, "reset"));
    let sink = Arc::clone(&log);
    let _count = keys
        .property_changed()
        .subscribe(move |name| note(&sink, name));
    let sink = Arc::clone(&log);
    let _changed = keys.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(changed) = message {
            note(&sink, &format!("changed:{:?}", changed.action));
        }
    });

    dictionary.add("a", 1, "v").unwrap();
    assert_eq!(drain_log(&log), ["added", "changed:Add", "Count"]);
    dictionary.add("a", 2, "w").unwrap();
    assert!(drain_log(&log).is_empty(), "an existing key adds no key");
    dictionary.clear();
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);
}

/// COL-083 — a batch sends one `Reset` at its outermost exit and nothing before it
#[test]
fn col_083_batch_sends_one_reset_at_its_outermost_exit() {
    let list = ObservableList::<i32>::new(1);
    let log: Log = Arc::default();
    let sink = Arc::clone(&log);
    let _added = list.item_added().subscribe(move |_| note(&sink, "added"));
    let sink = Arc::clone(&log);
    let _reset = list.reset().subscribe(move |()| note(&sink, "reset"));
    let sink = Arc::clone(&log);
    let _count = list
        .property_changed()
        .subscribe(move |name| note(&sink, name));
    let sink = Arc::clone(&log);
    let _changed = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(changed) = message {
            note(&sink, &format!("changed:{:?}", changed.action));
        }
    });

    let mut inside = Vec::new();
    list.batch_update(|| {
        list.push(1);
        list.push(2);
        list.push(3);
        inside = drain_log(&log);
    });
    assert!(inside.is_empty(), "a batch sends nothing before its exit");
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);

    list.batch_update(|| assert!(!list.remove(&9)));
    assert!(
        drain_log(&log).is_empty(),
        "a batch that changes nothing sends nothing"
    );

    list.push(4);
    assert_eq!(drain_log(&log), ["added", "changed:Add", "Count"]);

    list.batch_update(|| {
        list.push(5);
        list.batch_update(|| list.push(6));
        assert!(list.remove(&4));
    });
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);
}

/// COL-083 — a panicking collection-change subscriber skips no later step of a change or a batch exit
#[test]
fn col_083_failing_collection_changed_subscriber_skips_no_later_step() {
    let hub = MessageHub::new();
    let list = ObservableList::<i32>::with_hub(1, hub.clone());
    let hub_changes = Arc::new(Mutex::new(0_usize));
    let sink = Arc::clone(&hub_changes);
    let _hub = hub.subscribe(move |message| {
        if let Message::CollectionChanged(_) = message {
            *sink.lock().unwrap() += 1;
        }
    });
    let log: Log = Arc::default();
    let _failing = list
        .collection_changed()
        .subscribe(|_| panic!("collection-change subscriber failed"));
    let sink = Arc::clone(&log);
    let _changed = list.collection_changed().subscribe(move |message| {
        if let Message::CollectionChanged(changed) = message {
            note(&sink, &format!("changed:{:?}", changed.action));
        }
    });
    let sink = Arc::clone(&log);
    let _added = list.item_added().subscribe(move |_| note(&sink, "added"));
    let sink = Arc::clone(&log);
    let _reset = list.reset().subscribe(move |()| note(&sink, "reset"));
    let sink = Arc::clone(&log);
    let _count = list
        .property_changed()
        .subscribe(move |name| note(&sink, name));

    list.push(1);
    assert_eq!(drain_log(&log), ["added", "changed:Add", "Count"]);
    list.batch_update(|| {
        list.push(2);
        list.push(3);
    });
    assert_eq!(drain_log(&log), ["reset", "changed:Reset", "Count"]);
    assert_eq!(list.to_vec(), [1, 2, 3]);
    assert_eq!(*hub_changes.lock().unwrap(), 2);
}
