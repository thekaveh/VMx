//! COL-079..COL-081: `with_cleanup_item` releases the items a token pager
//! displaces, does not commit or holds at disposal (spec 21 §6.2, ADR-0301).

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use vmx::{
    ComponentVm, ConstructionStatus, Message, MessageHub, NullDispatcher, TokenPagedComposition,
    VmxError, VmxResult,
};

/// Returns pages `[1, 2]` with a continuation, then `[3, 4]` with none, so a
/// refresh after the first load replaces the accumulator.
fn two_page_backend() -> impl Fn(Option<usize>) -> VmxResult<(Vec<i32>, Option<usize>)> + Send + Sync
{
    let calls = AtomicUsize::new(0);
    move |_token| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok((vec![1, 2], Some(1)))
        } else {
            Ok((vec![3, 4], None))
        }
    }
}

/// The released values, shared by the callback and the assertions.
type Released = Arc<Mutex<Vec<i32>>>;

fn recorder() -> (Released, Released) {
    let released = Arc::new(Mutex::new(Vec::new()));
    (released.clone(), released)
}

/// COL-079 — cleanup_item runs once for each displaced and each held item
#[test]
fn cleanup_item_runs_once_per_displaced_and_held_item() {
    let (released, sink) = recorder();
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, two_page_backend())
        .with_cleanup_item(move |item| sink.lock().unwrap().push(item));

    pages.load_next().unwrap();
    pages.refresh().unwrap();
    assert_eq!(*released.lock().unwrap(), vec![1, 2]);

    pages.dispose();
    assert_eq!(*released.lock().unwrap(), vec![1, 2, 3, 4]);

    pages.dispose();
    assert_eq!(*released.lock().unwrap(), vec![1, 2, 3, 4]);
}

/// COL-080 — cleanup_item runs once for each fetched item that is not committed
///
/// A refresh whose page is a shorter matching prefix keeps the accumulator, so
/// the page's item is fetched but never committed.
#[test]
fn cleanup_item_runs_once_for_a_page_a_retained_refresh_keeps_out() {
    let (released, sink) = recorder();
    let calls = AtomicUsize::new(0);
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, move |_token| {
        if calls.fetch_add(1, Ordering::SeqCst) == 0 {
            Ok((vec![1, 2], Some(1)))
        } else {
            Ok((vec![1], Some(2)))
        }
    })
    .with_cleanup_item(move |item| sink.lock().unwrap().push(item));

    pages.load_next().unwrap();
    pages.refresh().unwrap();

    assert_eq!(pages.items(), vec![1, 2]);
    assert_eq!(*released.lock().unwrap(), vec![1]);
}

/// COL-080 — cleanup_item runs once for each fetched item that is not committed
///
/// The load is superseded by a refresh that starts while its page is in
/// flight, so the page is stale and commits nothing.
#[test]
fn cleanup_item_runs_once_for_a_stale_fetched_page() {
    let (released, sink) = recorder();
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, two_page_backend())
        .with_cleanup_item(move |item| sink.lock().unwrap().push(item));
    let handle = pages.clone();

    pages
        .load_more(move |_token| {
            handle.refresh().unwrap();
            Ok((vec![9], None))
        })
        .unwrap();

    assert_eq!(pages.items(), vec![1, 2]);
    assert_eq!(*released.lock().unwrap(), vec![9]);
}

/// COL-080 — cleanup_item runs once for each fetched item that is not committed
///
/// The pager is disposed while its page is in flight, so the page completes
/// after disposal and commits nothing.
#[test]
fn cleanup_item_runs_once_for_a_page_that_completes_after_dispose() {
    let (released, sink) = recorder();
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, two_page_backend())
        .with_cleanup_item(move |item| sink.lock().unwrap().push(item));
    let handle = pages.clone();

    pages
        .load_more(move |_token| {
            handle.dispose();
            Ok((vec![9], None))
        })
        .unwrap();

    assert!(pages.items().is_empty());
    assert_eq!(*released.lock().unwrap(), vec![9]);
}

/// COL-080 — cleanup_item runs once for each fetched item that is not committed
///
/// The second of two constructs fails, so the load rolls the page back. The
/// callback then runs once for each item of that page, and every item is
/// `Destructed`.
#[test]
fn cleanup_item_runs_once_for_an_auto_construct_page_that_rolls_back() {
    let first = ComponentVm::with_model("first", "model", MessageHub::new(), NullDispatcher);
    let second = ComponentVm::with_model("second", "model", MessageHub::new(), NullDispatcher);
    second.on_construct(|| Err(VmxError::Other("construct failed".to_string())));
    let third = ComponentVm::with_model("third", "model", MessageHub::new(), NullDispatcher);
    let page = vec![first, second, third];

    let released = Arc::new(Mutex::new(Vec::new()));
    let sink = released.clone();
    let pages = TokenPagedComposition::<ComponentVm<&str>, usize>::with_auto_construct_loader(
        None,
        move |_token| Ok((page.clone(), Some(1))),
    )
    .with_cleanup_item(move |vm| sink.lock().unwrap().push(vm));

    let outcome = pages
        .load_more_command()
        .execute_async()
        .join()
        .expect("the load does not panic");

    assert_eq!(
        outcome,
        Err(VmxError::Other("construct failed".to_string()))
    );
    assert!(pages.items().is_empty());
    let released = released.lock().unwrap();
    assert_eq!(released.len(), 3);
    assert!(released
        .iter()
        .all(|vm| vm.status() == ConstructionStatus::Destructed));
}

/// COL-081 — a failing cleanup_item skips no later cleanup
///
/// The callback panics on the first displaced item. The second displaced item
/// is still released, every notification of the refresh is published, and the
/// refresh command succeeds.
#[test]
fn failing_cleanup_item_skips_no_later_cleanup() {
    let (released, sink) = recorder();
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, two_page_backend())
        .with_cleanup_item(move |item| {
            if item == 1 {
                panic!("cleanup of item 1 fails");
            }
            sink.lock().unwrap().push(item);
        });
    let collection_changes = Arc::new(AtomicUsize::new(0));
    let counted = collection_changes.clone();
    let _subscription = pages.hub().subscribe(move |message| {
        if matches!(message, Message::CollectionChanged(_)) {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });

    pages.load_next().unwrap();
    let before = collection_changes.load(Ordering::SeqCst);
    let outcome = pages
        .refresh_command()
        .execute_async()
        .join()
        .expect("the refresh does not panic");

    assert_eq!(outcome, Ok(()));
    assert_eq!(pages.items(), vec![3, 4]);
    assert_eq!(*released.lock().unwrap(), vec![2]);
    assert_eq!(collection_changes.load(Ordering::SeqCst), before + 1);
}

/// A pager without a cleanup callback behaves as it did before the callback
/// existed: the refresh replaces its items and dispose leaves them in place.
#[test]
fn pager_without_cleanup_item_releases_nothing() {
    let pages = TokenPagedComposition::<i32, usize>::with_loader(None, two_page_backend());

    pages.load_next().unwrap();
    pages.refresh().unwrap();
    assert_eq!(pages.items(), vec![3, 4]);

    pages.dispose();
    assert_eq!(pages.items(), vec![3, 4]);
}
