use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Barrier, Mutex};
use std::time::Duration;
use vmx::{Message, MessageHub, NullMessageHub, Subscription};
#[cfg(feature = "test-seams")]
use vmx::{PropertyChangedMessage, SubscribeValueOptions};

#[derive(serde::Deserialize)]
struct MessageFixture {
    scenarios: Vec<MessageScenario>,
}

#[derive(serde::Deserialize)]
struct MessageScenario {
    id: String,
    #[serde(default)]
    producer_sends: Vec<String>,
    #[serde(default)]
    producer_sends_before_subscribe: Vec<String>,
    #[serde(default)]
    producer_sends_after_subscribe: Vec<String>,
    #[serde(default)]
    expected_observed: Vec<String>,
    subscriber_count: Option<usize>,
    expected_observed_per_subscriber: Option<Vec<String>>,
    #[serde(default)]
    unsubscribe_after_first: bool,
}

fn make_msg(name: &str) -> Message {
    Message::Custom {
        sender_id: 1,
        sender_name: "sender".into(),
        name: name.to_string(),
    }
}

fn custom_name(message: &Message) -> &str {
    match message {
        Message::Custom { name, .. } => name,
        _ => panic!("expected custom message"),
    }
}

/// HUB-001 — Send delivers to current subscribers
#[test]
fn send_delivers_to_current_subscribers() {
    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _subscription =
        hub.subscribe(move |message| received_clone.lock().unwrap().push(message.clone()));

    hub.send(make_msg("A"));

    assert_eq!(received.lock().unwrap().len(), 1);
    assert_eq!(custom_name(&received.lock().unwrap()[0]), "A");
}

#[test]
fn disposal_completes_current_and_late_message_subscriptions_once() {
    let hub = MessageHub::new();
    let completions = Arc::new(AtomicUsize::new(0));
    let completed = completions.clone();
    let _subscription = hub.subscribe_with_completion(
        |_| {},
        move || {
            completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    hub.dispose();
    hub.dispose();

    assert_eq!(completions.load(Ordering::SeqCst), 1);

    let late_completions = Arc::new(AtomicUsize::new(0));
    let late_completed = late_completions.clone();
    let _late = hub.subscribe_with_completion(
        |_| {},
        move || {
            late_completed.fetch_add(1, Ordering::SeqCst);
        },
    );

    assert_eq!(late_completions.load(Ordering::SeqCst), 1);
}

/// HUB-018 — Disposing during a delivery delivers the current message first
#[test]
fn dispose_during_a_delivery_delivers_the_current_message_first() {
    let hub = MessageHub::new();
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));
    let log = |entry: &'static str| {
        let trace = trace.clone();
        move || trace.lock().unwrap().push(entry.to_string())
    };
    let first_trace = trace.clone();
    let reentrant = hub.clone();
    let _first = hub.subscribe_with_completion(
        move |message| {
            let name = custom_name(message);
            first_trace.lock().unwrap().push(format!("first:{name}"));
            reentrant.dispose();
            reentrant.send(make_msg("C"));
            first_trace.lock().unwrap().push("first:returned".into());
        },
        log("first:completed"),
    );
    let second_trace = trace.clone();
    let _second = hub.subscribe_with_completion(
        move |message| {
            let name = custom_name(message);
            second_trace.lock().unwrap().push(format!("second:{name}"));
        },
        log("second:completed"),
    );
    let keyed = Arc::new(Mutex::new(Vec::<String>::new()));
    let keyed_log = keyed.clone();
    let _keyed = hub.subscribe_sender(1, move |message| {
        keyed_log.lock().unwrap().push(custom_name(message).into());
    });

    hub.batch(|| {
        hub.send(make_msg("A"));
        hub.send(make_msg("B"));
    });

    assert_eq!(
        *trace.lock().unwrap(),
        [
            "first:A",
            "first:returned",
            "second:A",
            "first:completed",
            "second:completed",
        ]
    );
    assert_eq!(*keyed.lock().unwrap(), ["A"]);
}

/// HUB-002 — Late subscribers do not see prior messages
#[test]
fn late_subscribers_do_not_see_prior_messages() {
    let hub = MessageHub::new();
    hub.send(make_msg("A"));
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _subscription = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.send(make_msg("B"));
    hub.send(make_msg("C"));

    assert_eq!(*received.lock().unwrap(), vec!["B", "C"]);
}

/// A subscriber added while a message is delivered does not get that message,
/// and gets every message sent after it (HUB-002).
#[test]
fn a_subscriber_added_during_delivery_gets_only_the_next_message() {
    let hub = MessageHub::new();
    let late_received = Arc::new(Mutex::new(Vec::new()));
    let late_subscription = Arc::new(Mutex::new(None::<Subscription>));
    let subscribing_hub = hub.clone();
    let subscribed_late_received = late_received.clone();
    let subscribed_late_subscription = late_subscription.clone();
    let _first = hub.subscribe(move |message| {
        if custom_name(message) == "1" {
            let late_received = subscribed_late_received.clone();
            *subscribed_late_subscription.lock().unwrap() =
                Some(subscribing_hub.subscribe(move |message| {
                    late_received
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                }));
        }
    });

    hub.send(make_msg("1"));
    hub.send(make_msg("2"));

    assert_eq!(*late_received.lock().unwrap(), vec!["2"]);
    assert!(late_subscription.lock().unwrap().is_some());
}

/// HUB-003 — Single-producer FIFO order
#[test]
fn single_producer_fifo_order() {
    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _subscription = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.send(make_msg("A"));
    hub.send(make_msg("B"));
    hub.send(make_msg("C"));

    assert_eq!(*received.lock().unwrap(), vec!["A", "B", "C"]);
}

/// HUB-004 — Subscriber dispose during emit does not crash
#[test]
fn subscriber_dispose_during_emit_does_not_crash() {
    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let subscription_slot: Arc<Mutex<Option<Subscription>>> = Arc::new(Mutex::new(None));
    let received_clone = received.clone();
    let subscription_slot_clone = subscription_slot.clone();
    let subscription = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
        if let Some(subscription) = subscription_slot_clone.lock().unwrap().as_ref() {
            subscription.dispose();
        }
    });
    *subscription_slot.lock().unwrap() = Some(subscription);

    hub.send(make_msg("A"));
    hub.send(make_msg("B"));

    assert_eq!(*received.lock().unwrap(), vec!["A"]);
}

/// HUB-005 — Multiple subscribers each observe every post-subscribe message
#[test]
fn multiple_subscribers_each_observe_every_message() {
    let hub = MessageHub::new();
    let mut buckets = Vec::new();
    for _ in 0..3 {
        let bucket = Arc::new(Mutex::new(Vec::new()));
        let bucket_clone = bucket.clone();
        let _subscription = hub.subscribe(move |message| {
            bucket_clone
                .lock()
                .unwrap()
                .push(custom_name(message).to_string());
        });
        std::mem::forget(_subscription);
        buckets.push(bucket);
    }

    hub.send(make_msg("A"));
    hub.send(make_msg("B"));

    for bucket in buckets {
        assert_eq!(*bucket.lock().unwrap(), vec!["A", "B"]);
    }
}

/// HUB-006 — Hub matches message-ordering fixture
#[test]
fn hub_matches_message_ordering_fixture() {
    let fixture: MessageFixture =
        serde_json::from_str(include_str!("../../src/fixtures/message-ordering.json")).unwrap();
    assert!(
        !fixture.scenarios.is_empty(),
        "message-ordering fixture must contain at least one scenario"
    );
    for scenario in fixture.scenarios {
        match scenario.id.as_str() {
            "single-producer-fifo" | "late-subscribe-no-replay" => {
                let hub = MessageHub::new();
                for name in &scenario.producer_sends_before_subscribe {
                    hub.send(make_msg(name));
                }
                let received = Arc::new(Mutex::new(Vec::new()));
                let observed = received.clone();
                let _subscription = hub.subscribe(move |message| {
                    observed
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                });
                for name in scenario
                    .producer_sends
                    .iter()
                    .chain(&scenario.producer_sends_after_subscribe)
                {
                    hub.send(make_msg(name));
                }
                assert_eq!(
                    *received.lock().unwrap(),
                    scenario.expected_observed,
                    "{}",
                    scenario.id
                );
            }
            "multiple-subscribers-same-message" => {
                let hub = MessageHub::new();
                let mut buckets = Vec::new();
                let mut subscriptions = Vec::new();
                for _ in 0..scenario.subscriber_count.expect("subscriber_count") {
                    let bucket = Arc::new(Mutex::new(Vec::new()));
                    let observed = bucket.clone();
                    subscriptions.push(hub.subscribe(move |message| {
                        observed
                            .lock()
                            .unwrap()
                            .push(custom_name(message).to_string());
                    }));
                    buckets.push(bucket);
                }
                for name in &scenario.producer_sends {
                    hub.send(make_msg(name));
                }
                let expected = scenario
                    .expected_observed_per_subscriber
                    .expect("expected list");
                for bucket in buckets {
                    assert_eq!(*bucket.lock().unwrap(), expected, "{}", scenario.id);
                }
                drop(subscriptions);
            }
            "unsubscribe-during-emit" if scenario.unsubscribe_after_first => {
                let hub = MessageHub::new();
                let received = Arc::new(Mutex::new(Vec::new()));
                let slot: Arc<Mutex<Option<Subscription>>> = Arc::new(Mutex::new(None));
                let observed = received.clone();
                let observed_slot = slot.clone();
                let subscription = hub.subscribe(move |message| {
                    observed
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                    if let Some(subscription) = observed_slot.lock().unwrap().as_ref() {
                        subscription.dispose();
                    }
                });
                *slot.lock().unwrap() = Some(subscription);
                for name in &scenario.producer_sends {
                    hub.send(make_msg(name));
                }
                assert_eq!(
                    *received.lock().unwrap(),
                    scenario.expected_observed,
                    "{}",
                    scenario.id
                );
            }
            _ => panic!("unknown message-ordering scenario: {}", scenario.id),
        }
    }
}

/// HUB-007 — Subscriber handler that raises does not break the hub
#[test]
fn throwing_subscriber_does_not_break_hub() {
    let hub = MessageHub::new();
    let bad_runs = Arc::new(AtomicUsize::new(0));
    let bad_runs_clone = bad_runs.clone();
    let _bad = hub.subscribe(move |_| {
        bad_runs_clone.fetch_add(1, Ordering::SeqCst);
        panic!("subscriber failed");
    });
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _good = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.send(make_msg("msg1"));
    hub.send(make_msg("msg2"));

    assert_eq!(*received.lock().unwrap(), vec!["msg1", "msg2"]);
    // ADR-0191: the panicking subscriber stays attached and runs for both.
    assert_eq!(bad_runs.load(Ordering::SeqCst), 2);
}

/// HUB-008 — Nested transactions defer and preserve every message
#[test]
fn nested_batches_defer_and_preserve_fifo() {
    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _subscription = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.batch(|| {
        hub.send(make_msg("A"));
        hub.batch(|| hub.send(make_msg("B")));
        hub.send(make_msg("C"));
        assert!(received.lock().unwrap().is_empty());
    });

    assert_eq!(*received.lock().unwrap(), vec!["A", "B", "C"]);
}

/// HUB-009 — Transaction error drains then rethrows the original error
#[test]
fn batch_panic_drains_then_resumes_original_panic() {
    #[derive(Debug)]
    struct Sentinel;

    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _subscription = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hub.batch(|| {
            hub.send(make_msg("A"));
            std::panic::panic_any(Sentinel);
        });
    }))
    .expect_err("the original panic must be resumed");

    assert!(panic.downcast_ref::<Sentinel>().is_some());
    assert_eq!(*received.lock().unwrap(), vec!["A"]);
}

/// HUB-010 — Re-entrant send joins the iterative FIFO drain
#[test]
fn reentrant_send_joins_iterative_fifo_drain() {
    let hub = MessageHub::new();
    let trace = Arc::new(Mutex::new(Vec::new()));
    let first_trace = trace.clone();
    let reentrant_hub = hub.clone();
    let _first = hub.subscribe(move |message| {
        first_trace
            .lock()
            .unwrap()
            .push(format!("first:{}", custom_name(message)));
        if custom_name(message) == "A" {
            reentrant_hub.batch(|| reentrant_hub.send(make_msg("B")));
        }
    });
    let second_trace = trace.clone();
    let _second = hub.subscribe(move |message| {
        second_trace
            .lock()
            .unwrap()
            .push(format!("second:{}", custom_name(message)));
    });

    hub.send(make_msg("A"));

    assert_eq!(
        *trace.lock().unwrap(),
        vec!["first:A", "second:A", "first:B", "second:B"]
    );
}

/// HUB-011 — Subscriber failure does not abort a transaction drain
#[test]
fn subscriber_failure_does_not_abort_batch_drain() {
    let hub = MessageHub::new();
    let _bad = hub.subscribe(|_| panic!("subscriber failed"));
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _good = hub.subscribe(move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.batch(|| {
        hub.send(make_msg("A"));
        hub.send(make_msg("B"));
    });

    assert_eq!(*received.lock().unwrap(), vec!["A", "B"]);
}

/// HUB-012 — Disposing during a transaction drops queued messages
#[test]
fn dispose_during_batch_drops_queued_messages() {
    let hub = MessageHub::new();
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let completions = Arc::new(AtomicUsize::new(0));
    let completions_clone = completions.clone();
    let _subscription = hub.subscribe_with_completion(
        move |message| {
            received_clone
                .lock()
                .unwrap()
                .push(custom_name(message).to_string());
        },
        move || {
            completions_clone.fetch_add(1, Ordering::SeqCst);
        },
    );

    hub.batch(|| {
        hub.send(make_msg("A"));
        hub.dispose();
        hub.send(make_msg("B"));
    });
    assert_eq!(
        completions.load(Ordering::SeqCst),
        1,
        "the stream completes exactly once"
    );
    hub.send(make_msg("C"));

    assert!(received.lock().unwrap().is_empty());
    assert_eq!(completions.load(Ordering::SeqCst), 1);
}

/// HUB-013 — Ordinary sends remain synchronous outside transactions
#[test]
fn ordinary_send_remains_synchronous() {
    let hub = MessageHub::new();
    let delivered = Arc::new(Mutex::new(false));
    let delivered_clone = delivered.clone();
    let _subscription = hub.subscribe(move |_| *delivered_clone.lock().unwrap() = true);

    hub.send(make_msg("A"));

    assert!(*delivered.lock().unwrap());
}

/// HUB-013 — Opposing cross-hub send callbacks complete without deadlock
#[test]
fn opposing_hub_callbacks_do_not_deadlock() {
    let left = MessageHub::new();
    let right = MessageHub::new();
    let callbacks_entered = Arc::new(Barrier::new(2));
    let inner_deliveries = Arc::new(AtomicUsize::new(0));

    let _left_subscription = left.subscribe({
        let right = right.clone();
        let callbacks_entered = callbacks_entered.clone();
        let inner_deliveries = inner_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                right.send(make_msg("inner"));
            } else {
                inner_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let _right_subscription = right.subscribe({
        let left = left.clone();
        let callbacks_entered = callbacks_entered.clone();
        let inner_deliveries = inner_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                left.send(make_msg("inner"));
            } else {
                inner_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });

    let (returned_tx, returned_rx) = mpsc::channel();
    let left_worker = std::thread::spawn({
        let left = left.clone();
        let returned_tx = returned_tx.clone();
        move || {
            left.send(make_msg("outer"));
            returned_tx.send(()).unwrap();
        }
    });
    let right_worker = std::thread::spawn({
        let right = right.clone();
        move || {
            right.send(make_msg("outer"));
            returned_tx.send(()).unwrap();
        }
    });

    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    left_worker.join().unwrap();
    right_worker.join().unwrap();
    assert_eq!(inner_deliveries.load(Ordering::SeqCst), 2);
}

/// HUB-013 — Opposing cross-hub disposal callbacks complete without deadlock
#[test]
fn opposing_hub_callback_disposals_do_not_deadlock() {
    let left = MessageHub::new();
    let right = MessageHub::new();
    let callbacks_entered = Arc::new(Barrier::new(2));
    let post_dispose_deliveries = Arc::new(AtomicUsize::new(0));

    let _left_subscription = left.subscribe({
        let right = right.clone();
        let callbacks_entered = callbacks_entered.clone();
        let post_dispose_deliveries = post_dispose_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                right.dispose();
            } else {
                post_dispose_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let _right_subscription = right.subscribe({
        let left = left.clone();
        let callbacks_entered = callbacks_entered.clone();
        let post_dispose_deliveries = post_dispose_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                left.dispose();
            } else {
                post_dispose_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });

    let (returned_tx, returned_rx) = mpsc::channel();
    let left_worker = std::thread::spawn({
        let left = left.clone();
        let returned_tx = returned_tx.clone();
        move || {
            left.send(make_msg("outer"));
            returned_tx.send(()).unwrap();
        }
    });
    let right_worker = std::thread::spawn({
        let right = right.clone();
        move || {
            right.send(make_msg("outer"));
            returned_tx.send(()).unwrap();
        }
    });

    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    left_worker.join().unwrap();
    right_worker.join().unwrap();
    left.send(make_msg("after"));
    right.send(make_msg("after"));
    assert_eq!(post_dispose_deliveries.load(Ordering::SeqCst), 0);
}

/// HUB-013 — Opposing cross-hub batch callbacks complete without deadlock
#[test]
fn opposing_hub_callback_batches_do_not_deadlock_and_defer_delivery() {
    let left = MessageHub::new();
    let right = MessageHub::new();
    let callbacks_entered = Arc::new(Barrier::new(2));
    let inner_deliveries = Arc::new(AtomicUsize::new(0));

    let _left_subscription = left.subscribe({
        let right = right.clone();
        let callbacks_entered = callbacks_entered.clone();
        let inner_deliveries = inner_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                right.batch(|| right.send(make_msg("inner")));
            } else {
                inner_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });
    let _right_subscription = right.subscribe({
        let left = left.clone();
        let callbacks_entered = callbacks_entered.clone();
        let inner_deliveries = inner_deliveries.clone();
        move |message| {
            if custom_name(message) == "outer" {
                callbacks_entered.wait();
                left.batch(|| left.send(make_msg("inner")));
            } else {
                inner_deliveries.fetch_add(1, Ordering::SeqCst);
            }
        }
    });

    let (returned_tx, returned_rx) = mpsc::channel();
    let left_worker = std::thread::spawn({
        let left = left.clone();
        let returned_tx = returned_tx.clone();
        move || {
            left.send(make_msg("outer"));
            returned_tx.send(()).unwrap();
        }
    });
    let right_worker = std::thread::spawn(move || {
        right.send(make_msg("outer"));
        returned_tx.send(()).unwrap();
    });

    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    returned_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    left_worker.join().unwrap();
    right_worker.join().unwrap();
    assert_eq!(inner_deliveries.load(Ordering::SeqCst), 2);
}

/// HUB-013 — A callback sending to an unrelated busy hub waits for it and stays synchronous
#[test]
fn unrelated_hub_callback_send_waits_for_target_batch_and_delivery() {
    let source = MessageHub::new();
    let target = MessageHub::new();
    let delivered = Arc::new(AtomicUsize::new(0));
    let _target_subscription = target.subscribe({
        let delivered = delivered.clone();
        move |_| {
            delivered.fetch_add(1, Ordering::SeqCst);
        }
    });

    let (batch_entered_tx, batch_entered_rx) = mpsc::channel();
    let (release_batch_tx, release_batch_rx) = mpsc::channel();
    let target_batch = target.clone();
    let batch_worker = std::thread::spawn(move || {
        target_batch.batch(|| {
            batch_entered_tx.send(()).unwrap();
            release_batch_rx.recv().unwrap();
        });
    });
    batch_entered_rx.recv().unwrap();

    let (callback_returned_tx, callback_returned_rx) = mpsc::channel();
    let delivered_from_callback = delivered.clone();
    let _source_subscription = source.subscribe({
        let target = target.clone();
        move |_| {
            target.send(make_msg("nested"));
            callback_returned_tx
                .send(delivered_from_callback.load(Ordering::SeqCst))
                .unwrap();
        }
    });
    let source_worker = std::thread::spawn(move || source.send(make_msg("outer")));

    assert!(callback_returned_rx
        .recv_timeout(Duration::from_millis(50))
        .is_err());
    release_batch_tx.send(()).unwrap();
    batch_worker.join().unwrap();
    assert_eq!(
        callback_returned_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap(),
        1
    );
    source_worker.join().unwrap();
}

/// Control for #1180: a live cross-hub cycle still borrows the hub. P holds an
/// `h2` batch, and Q's `h` subscriber waits for it. P's `h.batch` would close
/// the cycle, so its body runs as a borrowed scope during Q's subscriber call,
/// and `h` delivers P's message once, after the scope exits (spec/03 §4,
/// ADR-0119, ADR-0172).
#[cfg(feature = "test-seams")]
#[test]
fn a_live_cross_hub_cycle_borrows_the_hub_and_delivers_once() {
    use super::support::eventually;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    const BOUND: Duration = Duration::from_secs(5);
    let h = MessageHub::new();
    let h2 = MessageHub::new();
    let p1_deliveries = Arc::new(AtomicUsize::new(0));
    let q_subscriber_returned = Arc::new(AtomicBool::new(false));
    let _subscription = h.subscribe({
        let (h2, p1_deliveries) = (h2.clone(), p1_deliveries.clone());
        let q_subscriber_returned = q_subscriber_returned.clone();
        move |message| match custom_name(message) {
            "q0" => {
                h2.send(make_msg("q1"));
                q_subscriber_returned.store(true, Ordering::SeqCst);
            }
            "p1" => {
                p1_deliveries.fetch_add(1, Ordering::SeqCst);
            }
            _ => {}
        }
    });
    let p_in_h2 = Arc::new(AtomicBool::new(false));
    let q = std::thread::spawn({
        let (h, p_in_h2) = (h.clone(), p_in_h2.clone());
        move || {
            assert!(eventually(BOUND, || p_in_h2.load(Ordering::SeqCst)));
            h.send(make_msg("q0"));
        }
    });
    let q_id = q.thread().id();
    let p = std::thread::spawn({
        let (h, h2) = (h.clone(), h2.clone());
        let q_subscriber_returned = q_subscriber_returned.clone();
        move || {
            h2.batch(|| {
                p_in_h2.store(true, Ordering::SeqCst);
                assert!(
                    eventually(BOUND, || vmx::wait_registered_for_testing(q_id)),
                    "Q never waited for P's h2 batch"
                );
                h.batch(|| {
                    let during_q = !q_subscriber_returned.load(Ordering::SeqCst);
                    h.send(make_msg("p1"));
                    during_q
                })
            })
        }
    });
    let deadline = Instant::now() + BOUND;
    while !(p.is_finished() && q.is_finished()) {
        assert!(Instant::now() < deadline, "the cycle deadlocked");
        std::thread::sleep(Duration::from_millis(1));
    }
    let body_ran_during_q = p.join().unwrap();
    q.join().unwrap();

    assert!(body_ran_during_q, "P's h.batch did not borrow h");
    assert_eq!(p1_deliveries.load(Ordering::SeqCst), 1);
}

/// spec/03 §4.2 rule 3 with a batch owner: the last owner to release the hub
/// finishes a borrower's disposal. O holds an `h` batch whose body sends on
/// `h2`, which B batch-owns, so B's `h.batch` borrows `h`. B disposes `h` in
/// the borrowed body and exits it while O's batch is still open. The borrowed
/// exit leaves the disposal to O, and O's batch exit completes `h` on O.
#[cfg(feature = "test-seams")]
#[test]
fn a_borrowers_dispose_is_finished_by_the_batch_owner_that_exits_last() {
    use super::support::eventually;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    const BOUND: Duration = Duration::from_secs(5);
    let h = MessageHub::new();
    let h2 = MessageHub::new();
    let completed_on = Arc::new(Mutex::new(Vec::new()));
    let _subscription = h.subscribe_with_completion(|_| {}, {
        let completed_on = completed_on.clone();
        move || {
            completed_on
                .lock()
                .unwrap()
                .push(std::thread::current().id());
        }
    });
    let b_in_h2 = Arc::new(AtomicBool::new(false));
    let o = std::thread::spawn({
        let (h, h2, b_in_h2) = (h.clone(), h2.clone(), b_in_h2.clone());
        move || {
            assert!(eventually(BOUND, || b_in_h2.load(Ordering::SeqCst)));
            h.batch(|| h2.send(make_msg("x")));
        }
    });
    let o_id = o.thread().id();
    let b = std::thread::spawn({
        let (h, h2, completed_on) = (h.clone(), h2.clone(), completed_on.clone());
        move || {
            h2.batch(|| {
                b_in_h2.store(true, Ordering::SeqCst);
                assert!(
                    eventually(BOUND, || vmx::wait_registered_for_testing(o_id)),
                    "O never waited for B's h2 batch"
                );
                h.batch(|| h.dispose());
                completed_on.lock().unwrap().len()
            })
        }
    });
    let deadline = Instant::now() + BOUND;
    while !(o.is_finished() && b.is_finished()) {
        assert!(Instant::now() < deadline, "the cycle deadlocked");
        std::thread::sleep(Duration::from_millis(1));
    }
    let completed_after_borrow = b.join().unwrap();
    o.join().unwrap();

    assert_eq!(
        completed_after_borrow, 0,
        "the borrowed scope's exit completed h while O's batch was open"
    );
    assert_eq!(*completed_on.lock().unwrap(), vec![o_id]);
}

/// spec/03 §4.2 rule 3 with a drainer: a drain that is still delivering
/// finishes a borrower's disposal at its end. D drains `h`, and D's `h`
/// handler sends on `h2`, which B batch-owns, so D waits for B. B's `h.batch`
/// would close a cycle by waiting for D, so it borrows `h`. B disposes `h` in
/// the borrowed body and exits it while D is still inside its handler. The
/// borrowed exit leaves the disposal to D, whose drain completes `h` on D
/// after the handler returns.
#[cfg(feature = "test-seams")]
#[test]
fn a_borrowers_dispose_is_finished_by_the_drainer_that_is_still_delivering() {
    use super::support::eventually;
    use std::sync::atomic::AtomicBool;
    use std::time::Instant;

    const BOUND: Duration = Duration::from_secs(5);
    let h = MessageHub::new();
    let h2 = MessageHub::new();
    let in_handler = Arc::new(AtomicBool::new(false));
    let completed = Arc::new(Mutex::new(Vec::new()));
    let _subscription = h.subscribe_with_completion(
        {
            let (h2, in_handler) = (h2.clone(), in_handler.clone());
            move |_| {
                in_handler.store(true, Ordering::SeqCst);
                h2.send(make_msg("forwarded"));
                in_handler.store(false, Ordering::SeqCst);
            }
        },
        {
            let (completed, in_handler) = (completed.clone(), in_handler.clone());
            move || {
                completed.lock().unwrap().push((
                    std::thread::current().id(),
                    in_handler.load(Ordering::SeqCst),
                ));
            }
        },
    );
    let b_in_h2 = Arc::new(AtomicBool::new(false));
    let d = std::thread::spawn({
        let (h, b_in_h2) = (h.clone(), b_in_h2.clone());
        move || {
            assert!(eventually(BOUND, || b_in_h2.load(Ordering::SeqCst)));
            h.send(make_msg("m"));
        }
    });
    let d_id = d.thread().id();
    let b = std::thread::spawn({
        let (h, h2, completed) = (h.clone(), h2.clone(), completed.clone());
        move || {
            h2.batch(|| {
                b_in_h2.store(true, Ordering::SeqCst);
                assert!(
                    eventually(BOUND, || vmx::wait_registered_for_testing(d_id)),
                    "D never waited for B's h2 batch"
                );
                h.batch(|| h.dispose());
                completed.lock().unwrap().len()
            })
        }
    });
    let deadline = Instant::now() + BOUND;
    while !(d.is_finished() && b.is_finished()) {
        assert!(Instant::now() < deadline, "the cycle deadlocked");
        std::thread::sleep(Duration::from_millis(1));
    }
    let completed_after_borrow = b.join().unwrap();
    d.join().unwrap();

    assert_eq!(
        completed_after_borrow, 0,
        "the borrowed scope's exit completed h while D was still delivering"
    );
    assert_eq!(*completed.lock().unwrap(), vec![(d_id, false)]);
}

#[test]
fn concurrent_producer_waits_for_batch_and_delivers_on_own_thread() {
    let hub = MessageHub::new();
    let delivery_thread = Arc::new(Mutex::new(None));
    let delivery_thread_clone = delivery_thread.clone();
    let _subscription = hub.subscribe(move |_| {
        *delivery_thread_clone.lock().unwrap() = Some(std::thread::current().id());
    });
    let (batch_entered_tx, batch_entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let batch_hub = hub.clone();
    let batch_worker = std::thread::spawn(move || {
        batch_hub.batch(|| {
            batch_entered_tx.send(()).unwrap();
            release_rx.recv().unwrap();
        });
    });
    batch_entered_rx.recv().unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let sender_hub = hub.clone();
    let send_worker = std::thread::spawn(move || {
        let producer_thread = std::thread::current().id();
        started_tx.send(()).unwrap();
        sender_hub.send(make_msg("concurrent"));
        finished_tx.send(producer_thread).unwrap();
    });
    started_rx.recv().unwrap();
    assert!(finished_rx.recv_timeout(Duration::from_millis(50)).is_err());
    release_tx.send(()).unwrap();
    batch_worker.join().unwrap();
    let producer_thread = finished_rx.recv_timeout(Duration::from_secs(1)).unwrap();
    send_worker.join().unwrap();

    assert_eq!(*delivery_thread.lock().unwrap(), Some(producer_thread));
}

/// HUB-014 — The development drain bound reports a publish cycle
#[cfg(debug_assertions)]
#[test]
fn development_drain_diagnostic_names_message_type() {
    let hub = MessageHub::new();
    let delivered = Arc::new(AtomicUsize::new(0));
    let counter = delivered.clone();
    let reentrant_hub = hub.clone();
    let _subscription = hub.subscribe(move |message| {
        counter.fetch_add(1, Ordering::SeqCst);
        reentrant_hub.send(message.clone());
    });

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hub.send(make_msg("cycle"));
    }))
    .expect_err("a development publish cycle must panic");
    let text = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or_default();

    assert!(text.contains("CustomMessage"), "diagnostic was: {text}");
    assert_eq!(delivered.load(Ordering::SeqCst), 10_000);
}

/// HUB-015 — a hub built with development diagnostics off delivers a long
/// finite drain in any build configuration (spec/03 §3.3).
#[test]
fn a_hub_with_development_diagnostics_off_delivers_a_long_finite_drain() {
    let hub = MessageHub::with_development_diagnostics(false);
    let delivered = Arc::new(AtomicUsize::new(0));
    let _subscription = hub.subscribe({
        let delivered = Arc::clone(&delivered);
        move |_| {
            delivered.fetch_add(1, Ordering::SeqCst);
        }
    });

    hub.batch(|| {
        for index in 0..10_001 {
            hub.send(make_msg(&index.to_string()));
        }
    });

    assert_eq!(delivered.load(Ordering::SeqCst), 10_001);
}

/// A hub built with development diagnostics on bounds a publish cycle in any
/// build configuration, and the panic names the message type.
#[test]
fn a_hub_with_development_diagnostics_on_bounds_a_cycle_in_any_build() {
    let hub = MessageHub::with_development_diagnostics(true);
    let reentrant_hub = hub.clone();
    let _subscription = hub.subscribe(move |message| reentrant_hub.send(message.clone()));

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hub.send(make_msg("cycle"));
    }))
    .expect_err("an enabled publish cycle must panic");
    let text = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .unwrap_or_default();

    assert!(text.contains("CustomMessage"), "diagnostic was: {text}");
}

/// HUB-016 — A keyed subscriber gets only its sender's messages, once each
#[test]
fn a_keyed_subscriber_gets_only_its_senders_messages_once() {
    let hub = MessageHub::new();
    let from_a = Arc::new(Mutex::new(Vec::new()));
    let from_b = Arc::new(Mutex::new(Vec::new()));
    let everything = Arc::new(Mutex::new(Vec::new()));
    let a_seen = from_a.clone();
    let b_seen = from_b.clone();
    let all_seen = everything.clone();
    let _a = hub.subscribe_sender(1, move |message| {
        a_seen
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });
    let _b = hub.subscribe_sender(2, move |message| {
        b_seen
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });
    let _all = hub.subscribe(move |message| {
        all_seen
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.send(make_msg("from-a"));
    hub.send(Message::Custom {
        sender_id: 2,
        sender_name: "other".into(),
        name: "from-b".into(),
    });

    assert_eq!(*from_a.lock().unwrap(), vec!["from-a"]);
    assert_eq!(*from_b.lock().unwrap(), vec!["from-b"]);
    assert_eq!(*everything.lock().unwrap(), vec!["from-a", "from-b"]);
}

/// HUB-016 — A keyed subscriber that raises does not stop its sender's other subscriber
#[test]
fn a_raising_keyed_subscriber_does_not_stop_its_sender_siblings() {
    let hub = MessageHub::new();
    let bad_runs = Arc::new(AtomicUsize::new(0));
    let bad_runs_clone = bad_runs.clone();
    let _bad = hub.subscribe_sender(1, move |_| {
        bad_runs_clone.fetch_add(1, Ordering::SeqCst);
        panic!("keyed subscriber failed");
    });
    let received = Arc::new(Mutex::new(Vec::new()));
    let received_clone = received.clone();
    let _good = hub.subscribe_sender(1, move |message| {
        received_clone
            .lock()
            .unwrap()
            .push(custom_name(message).to_string());
    });

    hub.send(make_msg("msg1"));
    hub.send(make_msg("msg2"));

    assert_eq!(*received.lock().unwrap(), vec!["msg1", "msg2"]);
    assert_eq!(bad_runs.load(Ordering::SeqCst), 2);
}

/// HUB-016 — A keyed subscriber added by a keyed subscriber during a delivery
/// does not get the message being delivered, and gets the next one (rule 4).
#[test]
fn a_keyed_subscriber_added_during_a_keyed_delivery_misses_that_message() {
    let hub = MessageHub::new();
    let late_received = Arc::new(Mutex::new(Vec::new()));
    let late_subscription = Arc::new(Mutex::new(None::<Subscription>));
    let subscribing_hub = hub.clone();
    let subscribed_late_received = late_received.clone();
    let subscribed_late_subscription = late_subscription.clone();
    let _first = hub.subscribe_sender(1, move |message| {
        if custom_name(message) == "1" {
            let late_received = subscribed_late_received.clone();
            *subscribed_late_subscription.lock().unwrap() =
                Some(subscribing_hub.subscribe_sender(1, move |message| {
                    late_received
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                }));
        }
    });

    hub.send(make_msg("1"));
    hub.send(make_msg("2"));

    assert_eq!(*late_received.lock().unwrap(), vec!["2"]);
    assert!(late_subscription.lock().unwrap().is_some());
}

/// HUB-016 — A `messages` subscriber added by a keyed subscriber during a
/// delivery does not get the message being delivered, and gets the next one
/// (rule 4).
#[test]
fn a_messages_subscriber_added_by_a_keyed_subscriber_misses_that_message() {
    let hub = MessageHub::new();
    let late_received = Arc::new(Mutex::new(Vec::new()));
    let late_subscription = Arc::new(Mutex::new(None::<Subscription>));
    let subscribing_hub = hub.clone();
    let subscribed_late_received = late_received.clone();
    let subscribed_late_subscription = late_subscription.clone();
    let _first = hub.subscribe_sender(1, move |message| {
        if custom_name(message) == "1" {
            let late_received = subscribed_late_received.clone();
            *subscribed_late_subscription.lock().unwrap() =
                Some(subscribing_hub.subscribe(move |message| {
                    late_received
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                }));
        }
    });

    hub.send(make_msg("1"));
    hub.send(make_msg("2"));

    assert_eq!(*late_received.lock().unwrap(), vec!["2"]);
    assert!(late_subscription.lock().unwrap().is_some());
}

/// HUB-016 — A subscriber that adds a keyed subscriber during a delivery does
/// not add it to that message, so the keyed subscriber gets the next one (rule 4).
#[test]
fn a_keyed_subscriber_added_by_a_subscriber_misses_the_current_message() {
    let hub = MessageHub::new();
    let late_received = Arc::new(Mutex::new(Vec::new()));
    let late_subscription = Arc::new(Mutex::new(None::<Subscription>));
    let subscribing_hub = hub.clone();
    let subscribed_late_received = late_received.clone();
    let subscribed_late_subscription = late_subscription.clone();
    let _first = hub.subscribe(move |message| {
        if custom_name(message) == "1" {
            let late_received = subscribed_late_received.clone();
            *subscribed_late_subscription.lock().unwrap() =
                Some(subscribing_hub.subscribe_sender(1, move |message| {
                    late_received
                        .lock()
                        .unwrap()
                        .push(custom_name(message).to_string());
                }));
        }
    });

    hub.send(make_msg("1"));
    hub.send(make_msg("2"));

    assert_eq!(*late_received.lock().unwrap(), vec!["2"]);
    assert!(late_subscription.lock().unwrap().is_some());
}

/// HUB-016 — A keyed subscription on a null hub emits nothing
#[test]
fn a_keyed_subscription_on_a_null_hub_emits_nothing() {
    let hub = NullMessageHub::hub();
    let runs = Arc::new(AtomicUsize::new(0));
    let runs_clone = runs.clone();
    let _subscription = hub.subscribe_sender(1, move |_| {
        runs_clone.fetch_add(1, Ordering::SeqCst);
    });

    hub.send(make_msg("ignored"));

    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

/// HUB-016 — A thousand sender-scoped helpers each run for their own sender only
#[cfg(feature = "test-seams")]
#[test]
fn a_thousand_sender_helpers_each_run_for_their_own_sender_only() {
    let hub = MessageHub::new();
    let values: Vec<Arc<AtomicUsize>> = (0..=1000).map(|_| Arc::new(AtomicUsize::new(0))).collect();
    let hits: Vec<Arc<AtomicUsize>> = (0..=1000).map(|_| Arc::new(AtomicUsize::new(0))).collect();
    let helpers: Vec<Subscription> = (1..=1000)
        .map(|sender_id| {
            let value = Arc::clone(&values[sender_id]);
            let hit = Arc::clone(&hits[sender_id]);
            hub.subscribe_value(
                sender_id,
                move || value.load(Ordering::SeqCst),
                move |_, _| {
                    hit.fetch_add(1, Ordering::SeqCst);
                },
                SubscribeValueOptions::default(),
            )
        })
        .collect();
    assert_eq!(hub.keyed_sender_count_for_testing(), 1000);

    values[7].store(1, Ordering::SeqCst);
    hub.send(Message::PropertyChanged(PropertyChangedMessage {
        sender_id: 7,
        sender_name: "vm".into(),
        property_name: "value".into(),
    }));

    for (sender_id, hit) in hits.iter().enumerate().skip(1) {
        let expected = usize::from(sender_id == 7);
        assert_eq!(hit.load(Ordering::SeqCst), expected, "sender {sender_id}");
    }
    drop(helpers);
    assert_eq!(hub.keyed_sender_count_for_testing(), 0);
}

/// HUB-017 — Disposing a keyed subscription, or the hub, releases its handler
#[test]
fn disposing_keyed_subscriptions_and_the_hub_releases_their_handlers() {
    let hub = MessageHub::new();
    let sentinel = Arc::new(());
    let held_by_a = Arc::clone(&sentinel);
    let a = hub.subscribe_sender(1, move |_| {
        let _held = &held_by_a;
    });
    let held_by_b = Arc::clone(&sentinel);
    let _b = hub.subscribe_sender(2, move |_| {
        let _held = &held_by_b;
    });
    assert_eq!(Arc::strong_count(&sentinel), 3);

    a.dispose();
    assert_eq!(Arc::strong_count(&sentinel), 2);
    hub.dispose();
    assert_eq!(Arc::strong_count(&sentinel), 1);
}

/// HUB-017 — A sender's entry leaves the keyed route with its last subscription
#[cfg(feature = "test-seams")]
#[test]
fn a_sender_entry_leaves_the_keyed_route_with_its_last_subscription() {
    let hub = MessageHub::new();
    let first = hub.subscribe_sender(1, |_| {});
    let second = hub.subscribe_sender(1, |_| {});
    let other = hub.subscribe_sender(2, |_| {});
    assert_eq!(hub.keyed_sender_count_for_testing(), 2);

    first.dispose();
    assert_eq!(hub.keyed_sender_count_for_testing(), 2);
    second.dispose();
    assert_eq!(hub.keyed_sender_count_for_testing(), 1);
    other.dispose();
    assert_eq!(hub.keyed_sender_count_for_testing(), 0);

    let _third = hub.subscribe_sender(3, |_| {});
    assert_eq!(hub.keyed_sender_count_for_testing(), 1);
    hub.dispose();
    assert_eq!(hub.keyed_sender_count_for_testing(), 0);
}
