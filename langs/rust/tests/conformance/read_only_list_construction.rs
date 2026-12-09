//! COL-093 — a consumer wraps its own list in a read-only facade
//! (spec/21-collections.md §3.7, ADR-0313, #1861).
//!
//! `ReadOnlyObservableList::new` is public, so a consumer outside the crate
//! builds a facade over an `ObservableList` it owns. The facade reads through
//! to the list and forwards its notifications.

use std::sync::{Arc, Mutex};

use vmx::{ObservableList, ReadOnlyObservableList};

/// COL-093 — a consumer wraps its own list in a read-only facade
#[test]
fn col_093_consumer_wraps_its_own_list() {
    let list = ObservableList::new(1);
    list.push("a");
    let view = ReadOnlyObservableList::new(list.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let _subscription = view
        .item_added()
        .subscribe(move |event| sink.lock().unwrap().push((event.item, event.index)));
    list.push("b");
    assert_eq!(*seen.lock().unwrap(), vec![("b", 1)]);
    assert_eq!(view.len(), 2);
    assert_eq!(view.to_vec(), vec!["a", "b"]);
}
