//! `FormVm::reset` replaces the model and the snapshot together, without
//! persisting (spec/20 §5.6).
//!
//! A gated persister holds an approval in flight on a worker thread while the
//! test resets the form. Every wait is bounded, so a regression fails instead
//! of hanging.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use vmx::{
    ApprovalSubscription, FormVm, FormVmBuilder, Message, MessageHub, Subscription,
    ValueSubscription, VmxResult,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Holds the form for callbacks that the builder needs before it exists.
type Slot = Arc<Mutex<Option<FormVm<i32>>>>;
type Log = Arc<Mutex<Vec<String>>>;

fn form_in(slot: &Slot) -> FormVm<i32> {
    slot.lock().unwrap().clone().expect("the form is built")
}

/// The test's side of a gated persister: the calls it receives, and the
/// verdicts that release them.
struct Gate {
    entered: Receiver<i32>,
    verdict: Sender<VmxResult<()>>,
}

/// A persister that reports each model it receives, then waits for the test's
/// verdict on it.
fn gated_persister() -> (impl Fn(&i32) -> VmxResult<()> + Send + Sync + 'static, Gate) {
    let (entered_tx, entered) = mpsc::channel();
    let (verdict, verdict_rx) = mpsc::channel();
    let entered_tx = Mutex::new(entered_tx);
    let verdict_rx = Mutex::new(verdict_rx);
    let persister = move |model: &i32| {
        entered_tx.lock().unwrap().send(*model).unwrap();
        verdict_rx
            .lock()
            .unwrap()
            .recv_timeout(TIMEOUT)
            .expect("the test releases the persister")
    };
    (persister, Gate { entered, verdict })
}

fn approvals(form: &FormVm<i32>) -> (Arc<Mutex<Vec<i32>>>, ApprovalSubscription) {
    let approved = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&approved);
    let subscription = form.subscribe_approved(move |model| observed.lock().unwrap().push(model));
    (approved, subscription)
}

/// Records the notifications of a form in the order they arrive, each with
/// the model that is visible when it arrives.
struct Recorded {
    log: Log,
    _errors: ValueSubscription,
    _observers: Vec<Subscription>,
}

/// `hub` must be the hub the form was built with, so the `"model"` message
/// reaches it.
fn record(form: &FormVm<i32>, hub: &MessageHub) -> Recorded {
    let log: Log = Arc::default();
    let errors = form.error_map_changes().subscribe({
        let (form, log) = (form.clone(), Arc::clone(&log));
        move |_| log.lock().unwrap().push(format!("errors:{}", form.model()))
    });
    let can_execute = form.approve_command().can_execute_changed().subscribe({
        let (form, log) = (form.clone(), Arc::clone(&log));
        move |_| {
            log.lock()
                .unwrap()
                .push(format!("can_execute:{}", form.model()))
        }
    });
    let messages = hub.subscribe({
        let (form, log) = (form.clone(), Arc::clone(&log));
        move |message| {
            let entry = match message {
                Message::PropertyChanged(change) if change.property_name == "model" => {
                    format!("model:{}", form.model())
                }
                Message::FormReverted(_) => format!("reverted:{}", form.model()),
                _ => return,
            };
            log.lock().unwrap().push(entry);
        }
    });
    Recorded {
        log,
        _errors: errors,
        _observers: vec![can_execute, messages],
    }
}

/// FORM-047 — Reset replaces the model and the snapshot without persisting
#[test]
fn reset_replaces_the_model_and_the_snapshot_without_persisting() {
    let persisted = Arc::new(AtomicUsize::new(0));
    let hub = MessageHub::new();
    let form = FormVm::builder()
        .initial(1)
        .hub(hub.clone())
        .persister({
            let persisted = Arc::clone(&persisted);
            move |_: &i32| {
                persisted.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .validator("value", |model: &i32| {
            (*model < 0).then(|| "negative".to_string())
        })
        .build()
        .unwrap();
    // Dirty and invalid: the snapshot is 1, the model is -1.
    form.set_model(-1);
    assert!(form.is_dirty());
    assert!(!form.is_valid());

    let recorded = record(&form, &hub);
    form.reset(7);

    assert_eq!(form.model(), 7);
    assert_eq!(form.snapshot(), 7);
    assert!(!form.is_dirty());
    assert!(form.error_map().is_empty());
    assert_eq!(persisted.load(Ordering::SeqCst), 0);
    assert_eq!(
        *recorded.log.lock().unwrap(),
        vec!["errors:7", "can_execute:7", "model:7"]
    );

    recorded.log.lock().unwrap().clear();
    form.reset(7);
    assert_eq!(*recorded.log.lock().unwrap(), vec!["model:7"]);
    assert_eq!(persisted.load(Ordering::SeqCst), 0);
}

/// FORM-048 — Reset is failure-atomic and inert after disposal
#[test]
fn reset_is_failure_atomic_and_inert_after_disposal() {
    let calls = Arc::new(AtomicUsize::new(0));
    let hub = MessageHub::new();
    let form = FormVm::builder()
        .initial(1)
        .hub(hub.clone())
        .persister(|_: &i32| Ok(()))
        .validator("value", {
            let calls = Arc::clone(&calls);
            move |model: &i32| {
                calls.fetch_add(1, Ordering::SeqCst);
                assert_ne!(*model, 13, "a validator bug");
                None
            }
        })
        .build()
        .unwrap();
    // Dirty: the snapshot is 1, the model is 2.
    form.set_model(2);

    let recorded = record(&form, &hub);
    let before = calls.load(Ordering::SeqCst);
    assert!(catch_unwind(AssertUnwindSafe(|| form.reset(13))).is_err());

    assert_eq!(form.model(), 2);
    assert_eq!(form.snapshot(), 1);
    assert!(form.is_dirty());
    assert!(form.is_valid());
    assert!(recorded.log.lock().unwrap().is_empty());
    assert_eq!(calls.load(Ordering::SeqCst), before + 1);

    form.dispose();
    recorded.log.lock().unwrap().clear();
    let before = calls.load(Ordering::SeqCst);
    form.reset(7);

    assert_eq!(calls.load(Ordering::SeqCst), before);
    assert_eq!(form.model(), 2);
    assert_eq!(form.snapshot(), 1);
    assert!(recorded.log.lock().unwrap().is_empty());
}

/// FORM-049 — A reset during an in-flight approval supersedes the post-persist commit
#[test]
fn a_reset_during_an_in_flight_approval_supersedes_its_post_persist_commit() {
    for configured in [true, false] {
        let (persister, gate) = gated_persister();
        let reset_calls = Arc::new(AtomicUsize::new(0));
        let mut builder = FormVmBuilder::new().initial(1).persister(persister);
        if configured {
            let reset_calls = Arc::clone(&reset_calls);
            builder = builder.reset_on_approved(move |model: &i32| {
                reset_calls.fetch_add(1, Ordering::SeqCst);
                Ok(model * 10)
            });
        }
        let form = builder.build().unwrap();
        let (approved, _approved) = approvals(&form);
        form.set_model(2);

        let approval = {
            let form = form.clone();
            thread::spawn(move || form.approve())
        };
        assert_eq!(gate.entered.recv_timeout(TIMEOUT), Ok(2));
        // The persister is blocked, so this reset commits at once.
        form.reset(50);
        gate.verdict.send(Ok(())).unwrap();

        assert_eq!(approval.join().unwrap(), Ok(()));
        assert_eq!(form.model(), 50);
        assert_eq!(form.snapshot(), 50);
        assert!(!form.is_dirty());
        assert_eq!(reset_calls.load(Ordering::SeqCst), 0);
        assert_eq!(*approved.lock().unwrap(), vec![2]);
        assert!(form.approve_command().can_execute());
    }
}

/// FORM-050 — A reset from the post-persist commit is queued
#[test]
fn a_reset_from_the_post_persist_commit_is_queued() {
    let slot: Slot = Arc::default();
    let form = FormVm::builder()
        .initial(1)
        .persister(|_: &i32| Ok(()))
        .reset_on_approved({
            let slot = Arc::clone(&slot);
            move |model: &i32| {
                form_in(&slot).reset(30);
                Ok(model * 10)
            }
        })
        .build()
        .unwrap();
    *slot.lock().unwrap() = Some(form.clone());
    let observed = Arc::new(Mutex::new(Vec::new()));
    let _approved = form.subscribe_approved({
        let (form, observed) = (form.clone(), Arc::clone(&observed));
        move |approved: i32| {
            observed
                .lock()
                .unwrap()
                .push((approved, form.model(), form.snapshot()));
        }
    });

    form.set_model(2);
    assert_eq!(form.approve(), Ok(()));

    // The subscribers see the resetOnApproved state, and the queued reset
    // replays after them.
    assert_eq!(*observed.lock().unwrap(), vec![(2, 20, 20)]);
    assert_eq!(form.model(), 30);
    assert_eq!(form.snapshot(), 30);
    assert!(!form.is_dirty());
}

/// FORM-050 — a reset from an approval subscriber commits before the subscriber returns
#[test]
fn a_reset_from_an_approval_subscriber_commits_before_it_returns() {
    let form = FormVm::builder()
        .initial(1)
        .persister(|_: &i32| Ok(()))
        .build()
        .unwrap();
    let observed = Arc::new(Mutex::new(Vec::new()));
    let _approved = form.subscribe_approved({
        let (form, observed) = (form.clone(), Arc::clone(&observed));
        move |_: i32| {
            form.reset(40);
            observed
                .lock()
                .unwrap()
                .push((form.model(), form.snapshot(), form.is_dirty()));
        }
    });

    form.set_model(2);
    assert_eq!(form.approve(), Ok(()));

    assert_eq!(*observed.lock().unwrap(), vec![(40, 40, false)]);
    assert_eq!(form.model(), 40);
    assert_eq!(form.snapshot(), 40);
}
