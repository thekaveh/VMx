//! A serviced collection mutation that waits for another thread's delivery
//! records the wait in the wait-for graph (spec/03 §4.1, ADR-0172, ADR-0260).
//! When the wait would close a cycle, the mutation does not wait: it commits
//! and queues its change for the delivering thread, which delivers it in
//! commit order.
//!
//! The threads are ordered by observed wait registrations, not by sleeps.

use super::support::{eventually, join_by};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use vmx::{
    wait_registered_for_testing, CollectionChangeAction, KeyedServicedObservableCollection,
    Message, MessageHub, MessageStream, ServicedObservableCollection,
};

/// The hang guard of every wait in this file.
const BOUND: Duration = Duration::from_secs(5);

type Change = (CollectionChangeAction, Option<usize>);

fn changes(stream: &MessageStream) -> (Arc<Mutex<Vec<Change>>>, vmx::Subscription) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let subscription = stream.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            sink.lock()
                .unwrap()
                .push((change.action.clone(), change.new_index));
        }
    });
    (seen, subscription)
}

/// A thread id that a test publishes once the thread runs.
#[derive(Clone, Default)]
struct Slot(Arc<Mutex<Option<ThreadId>>>);

impl Slot {
    fn set(&self, id: ThreadId) {
        *self.0.lock().unwrap() = Some(id);
    }

    fn get(&self) -> Option<ThreadId> {
        *self.0.lock().unwrap()
    }
}

/// Thread A pushes, and its hub message waits for thread B's open hub batch.
/// Inside that batch, thread B pushes into the same collection. B's wait for
/// A's delivery would close the cycle, so B commits and queues its change,
/// and its batch ends. A then delivers both changes in commit order.
#[test]
fn a_push_whose_delivery_wait_closes_a_cycle_queues_its_change() {
    let hub = MessageHub::new();
    let list = ServicedObservableCollection::with_hub(1, hub.clone());
    let (local, _local) = changes(&list.collection_changed());
    let (published, _hub) = changes(&hub.clone().into());
    let deadline = Instant::now() + BOUND * 2;

    let a_thread = Slot::default();
    let batch_open = Arc::new(AtomicBool::new(false));

    let b = {
        let hub = hub.clone();
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            hub.batch(|| {
                batch_open.store(true, Ordering::SeqCst);
                // A's hub message waits for this batch.
                let a_waits = eventually(BOUND, || {
                    a_thread.get().is_some_and(wait_registered_for_testing)
                });
                if a_waits {
                    list.push(2);
                }
                a_waits
            })
        })
    };

    let a = {
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            assert!(eventually(BOUND, || batch_open.load(Ordering::SeqCst)));
            a_thread.set(thread::current().id());
            list.push(1);
        })
    };

    assert!(
        join_by(b, deadline, "thread B"),
        "A never waited for B's batch"
    );
    join_by(a, deadline, "thread A");

    let expected = vec![
        (CollectionChangeAction::Add, Some(0)),
        (CollectionChangeAction::Add, Some(1)),
    ];
    assert_eq!(*local.lock().unwrap(), expected);
    assert_eq!(*published.lock().unwrap(), expected);
    assert_eq!(list.to_vec(), vec![1, 2]);
}

/// A drainer's subscriber that panics does not lose the refused change. The hub
/// swallows a subscriber's panic (spec/03 §3.4), so the drain goes on and
/// delivers the queued change, after the panicking change, in commit order.
#[test]
fn a_refused_change_is_notified_after_a_drainer_subscriber_panics() {
    let hub = MessageHub::new();
    let list = ServicedObservableCollection::with_hub(1, hub.clone());
    let (local, _local) = changes(&list.collection_changed());
    let _panics = list.collection_changed().subscribe(|message| {
        if matches!(message, Message::CollectionChanged(change)
            if change.new_index == Some(0))
        {
            panic!("subscriber failure");
        }
    });
    let (published, _hub) = changes(&hub.clone().into());
    let deadline = Instant::now() + BOUND * 2;

    let a_thread = Slot::default();
    let batch_open = Arc::new(AtomicBool::new(false));

    let b = {
        let hub = hub.clone();
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            hub.batch(|| {
                batch_open.store(true, Ordering::SeqCst);
                let a_waits = eventually(BOUND, || {
                    a_thread.get().is_some_and(wait_registered_for_testing)
                });
                if a_waits {
                    list.push(2);
                }
                a_waits
            })
        })
    };

    let a = {
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            assert!(eventually(BOUND, || batch_open.load(Ordering::SeqCst)));
            a_thread.set(thread::current().id());
            list.push(1);
        })
    };

    assert!(
        join_by(b, deadline, "thread B"),
        "A never waited for B's batch"
    );
    join_by(a, deadline, "thread A");

    let expected = vec![
        (CollectionChangeAction::Add, Some(0)),
        (CollectionChangeAction::Add, Some(1)),
    ];
    assert_eq!(*local.lock().unwrap(), expected);
    assert_eq!(*published.lock().unwrap(), expected);
    assert_eq!(list.to_vec(), vec![1, 2]);
}

/// The keyed collection shares the serviced admission, so the same cycle
/// queues its change too.
#[test]
fn a_keyed_push_whose_delivery_wait_closes_a_cycle_queues_its_change() {
    let hub = MessageHub::new();
    let list = KeyedServicedObservableCollection::with_hub(1, hub.clone(), |item: &i32| Ok(*item));
    let (local, _local) = changes(&list.collection_changed());
    let (published, _hub) = changes(&hub.clone().into());
    let deadline = Instant::now() + BOUND * 2;

    let a_thread = Slot::default();
    let batch_open = Arc::new(AtomicBool::new(false));

    let b = {
        let hub = hub.clone();
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            hub.batch(|| {
                batch_open.store(true, Ordering::SeqCst);
                let a_waits = eventually(BOUND, || {
                    a_thread.get().is_some_and(wait_registered_for_testing)
                });
                a_waits && list.push(2).is_ok()
            })
        })
    };

    let a = {
        let list = list.clone();
        let a_thread = a_thread.clone();
        let batch_open = Arc::clone(&batch_open);
        thread::spawn(move || {
            assert!(eventually(BOUND, || batch_open.load(Ordering::SeqCst)));
            a_thread.set(thread::current().id());
            list.push(1).expect("first keyed push");
        })
    };

    assert!(
        join_by(b, deadline, "thread B"),
        "A never waited for B's batch"
    );
    join_by(a, deadline, "thread A");

    let expected = vec![
        (CollectionChangeAction::Add, Some(0)),
        (CollectionChangeAction::Add, Some(1)),
    ];
    assert_eq!(*local.lock().unwrap(), expected);
    assert_eq!(*published.lock().unwrap(), expected);
    assert_eq!(list.to_vec(), vec![1, 2]);
}

/// A serviced mutation that waits for another thread's delivery, with no
/// cycle, records its wait and still waits. Its change follows the delivered
/// one.
#[test]
fn a_serviced_mutation_without_a_cycle_waits_for_the_delivery() {
    let list = ServicedObservableCollection::new(1);
    let (local, _local) = changes(&list.collection_changed());
    let deadline = Instant::now() + BOUND * 2;

    let b_thread = Slot::default();
    let release = Arc::new(AtomicBool::new(false));
    let _hold = {
        let b_thread = b_thread.clone();
        let release = Arc::clone(&release);
        list.collection_changed().subscribe(move |message| {
            if matches!(message, Message::CollectionChanged(change)
                if change.new_index == Some(0))
            {
                // Hold A's delivery until B records its wait for it.
                let waited = eventually(BOUND, || {
                    b_thread.get().is_some_and(wait_registered_for_testing)
                });
                release.store(waited, Ordering::SeqCst);
            }
        })
    };

    let a = {
        let list = list.clone();
        thread::spawn(move || list.push(1))
    };
    let b = {
        let list = list.clone();
        let b_thread = b_thread.clone();
        let release = Arc::clone(&release);
        thread::spawn(move || {
            assert!(eventually(BOUND, || !list.is_empty()));
            b_thread.set(thread::current().id());
            list.push(2);
            release.load(Ordering::SeqCst)
        })
    };

    join_by(a, deadline, "thread A");
    assert!(
        join_by(b, deadline, "thread B"),
        "B did not record its wait for A's delivery"
    );
    assert_eq!(
        *local.lock().unwrap(),
        vec![
            (CollectionChangeAction::Add, Some(0)),
            (CollectionChangeAction::Add, Some(1)),
        ]
    );
    assert_eq!(list.to_vec(), vec![1, 2]);
}
