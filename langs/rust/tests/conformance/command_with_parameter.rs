//! `RelayCommandOf::with_parameter` (spec `04-commands.md` §9.5, ADR-0329).
//!
//! Integration tests compile as an external crate, so this one uses only the
//! public `vmx::` surface.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use vmx::{AsyncValue, RelayCommandOf};

/// CMD-026 — `with_parameter` reads the source at call time and composes with the wrappers.
#[test]
fn with_parameter_reads_the_source_at_call_time() {
    let selected = Arc::new(Mutex::new("locked".to_string()));
    let received = Arc::new(Mutex::new(Vec::<String>::new()));
    let remove = RelayCommandOf::new({
        let received = Arc::clone(&received);
        move |tag: String| received.lock().unwrap().push(tag)
    })
    .with_can_execute(|tag: &String| tag != "locked");
    let bound = remove.with_parameter({
        let selected = Arc::clone(&selected);
        move || selected.lock().unwrap().clone()
    });
    let notes = Arc::new(AtomicUsize::new(0));
    let _notes = bound.can_execute_changed().subscribe({
        let notes = Arc::clone(&notes);
        move |_| {
            notes.fetch_add(1, Ordering::SeqCst);
        }
    });

    assert!(!bound.can_execute());
    *selected.lock().unwrap() = "beta".to_string();
    bound.execute();
    *selected.lock().unwrap() = "gamma".to_string();
    let decision = AsyncValue::pending();
    let confirmed = bound.clone().confirm({
        let decision = decision.clone();
        move || decision.clone()
    });
    confirmed.execute();
    decision.resolve(true);
    assert_eq!(*received.lock().unwrap(), vec!["beta", "gamma"]);

    remove.raise_can_execute_changed();
    assert_eq!(notes.load(Ordering::SeqCst), 1);
    bound.dispose();
    assert!(!bound.can_execute());
    remove.execute("delta".to_string());
    assert_eq!(*received.lock().unwrap(), vec!["beta", "gamma", "delta"]);
}
