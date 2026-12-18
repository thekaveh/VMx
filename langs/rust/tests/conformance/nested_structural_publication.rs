//! Nested structural calls during container publication (spec/06 §4.1 and
//! §4.2, spec/07 §1.1 and §5, ADR-0264, ADR-0266). A structural mutator of a
//! group or composite holds the container's membership transaction through
//! its publication, so a structural call on the same container from a
//! subscriber fails before it changes anything. A batch's outermost `Reset`
//! is sent inside a transaction as well, or after the open one ends.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use vmx::{
    CollectionChangeAction, ComponentVm, CompositeVm, GroupVm, Message, MessageHub, MessageStream,
    NullDispatcher, Subscription, VmNode, VmxError, VmxResult,
};

const BOUND: Duration = Duration::from_secs(5);

type Child = ComponentVm<&'static str>;

/// The action and the indices of one collection change.
type Change = (CollectionChangeAction, Option<usize>, Option<usize>);

/// Every change of one container, tagged by the stream that delivered it, in
/// arrival order.
type Log = Arc<Mutex<Vec<(&'static str, Change)>>>;

fn child(name: &'static str, hub: &MessageHub) -> Child {
    Child::with_model(name, name, hub.clone(), NullDispatcher::new())
}

fn ids(items: &[Child]) -> Vec<usize> {
    items.iter().map(VmNode::id).collect()
}

/// The container operations these tests drive, for each flavor.
trait Container: Clone + Send + Sync + 'static {
    fn create(hub: &MessageHub) -> Self;
    fn id(&self) -> usize;
    fn items(&self) -> Vec<Child>;
    fn add(&self, item: Child) -> VmxResult<()>;
    fn remove(&self, item: &Child) -> VmxResult<()>;
    fn remove_at(&self, index: usize) -> VmxResult<Child>;
    fn clear(&self) -> VmxResult<()>;
    fn move_item(&self, from: usize, to: usize) -> VmxResult<()>;
    fn batch_update(&self, action: impl FnOnce());
    fn collection_changed(&self) -> MessageStream;
    fn construct(&self) -> VmxResult<()>;
}

impl Container for GroupVm<Child> {
    fn create(hub: &MessageHub) -> Self {
        let group = GroupVm::with_services("g", hub.clone(), NullDispatcher::new());
        group.set_auto_construct_on_add(true);
        group
    }
    fn id(&self) -> usize {
        GroupVm::id(self)
    }
    fn items(&self) -> Vec<Child> {
        GroupVm::items(self)
    }
    fn add(&self, item: Child) -> VmxResult<()> {
        GroupVm::add(self, item)
    }
    fn remove(&self, item: &Child) -> VmxResult<()> {
        GroupVm::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<Child> {
        GroupVm::remove_at(self, index)
    }
    fn clear(&self) -> VmxResult<()> {
        GroupVm::clear(self)
    }
    fn move_item(&self, from: usize, to: usize) -> VmxResult<()> {
        GroupVm::move_item(self, from, to)
    }
    fn batch_update(&self, action: impl FnOnce()) {
        GroupVm::batch_update(self, action);
    }
    fn collection_changed(&self) -> MessageStream {
        GroupVm::collection_changed(self)
    }
    fn construct(&self) -> VmxResult<()> {
        GroupVm::construct(self)
    }
}

impl Container for CompositeVm<Child> {
    fn create(hub: &MessageHub) -> Self {
        let composite = CompositeVm::with_services("p", hub.clone(), NullDispatcher::new());
        composite.set_auto_construct_on_add(true);
        composite
    }
    fn id(&self) -> usize {
        CompositeVm::id(self)
    }
    fn items(&self) -> Vec<Child> {
        CompositeVm::items(self)
    }
    fn add(&self, item: Child) -> VmxResult<()> {
        CompositeVm::add(self, item)
    }
    fn remove(&self, item: &Child) -> VmxResult<()> {
        CompositeVm::remove(self, item)
    }
    fn remove_at(&self, index: usize) -> VmxResult<Child> {
        CompositeVm::remove_at(self, index)
    }
    fn clear(&self) -> VmxResult<()> {
        CompositeVm::clear(self)
    }
    fn move_item(&self, from: usize, to: usize) -> VmxResult<()> {
        CompositeVm::move_item(self, from, to)
    }
    fn batch_update(&self, action: impl FnOnce()) {
        CompositeVm::batch_update(self, action);
    }
    fn collection_changed(&self) -> MessageStream {
        CompositeVm::collection_changed(self)
    }
    fn construct(&self) -> VmxResult<()> {
        CompositeVm::construct(self)
    }
}

/// Records each change of `sender` that `stream` delivers, tagged `source`.
fn watch(sender: usize, source: &'static str, stream: &MessageStream, log: &Log) -> Subscription {
    let log = Arc::clone(log);
    stream.subscribe(move |message| {
        if let Message::CollectionChanged(change) = message {
            if change.sender_id == sender {
                let entry = (change.action.clone(), change.old_index, change.new_index);
                log.lock().unwrap().push((source, entry));
            }
        }
    })
}

/// Applies one change to a mirror of the container's child ids.
fn apply(mirror: &mut Vec<usize>, (action, old, new): &Change) {
    match action {
        CollectionChangeAction::Remove => {
            mirror.remove(old.expect("a remove has an old index"));
        }
        CollectionChangeAction::Move => {
            let id = mirror.remove(old.expect("a move has an old index"));
            mirror.insert(new.expect("a move has a new index"), id);
        }
        CollectionChangeAction::Reset => mirror.clear(),
        other => panic!("the mirror has no rule for {other:?}"),
    }
}

/// The outer structural change under test.
#[derive(Clone, Copy, Debug)]
enum Outer {
    Remove,
    RemoveAt,
    Clear,
    Move,
}

/// Runs `outer` on a container of X, Y and W. The first collection change of
/// that call also calls `remove(W)` from a subscriber, which must fail before
/// it changes anything.
fn nested_remove_is_refused<C: Container>(outer: Outer) {
    let hub = MessageHub::new();
    let container = C::create(&hub);
    let (x, y, w) = (child("X", &hub), child("Y", &hub), child("W", &hub));
    container.add(x.clone()).unwrap();
    container.add(y.clone()).unwrap();
    container.add(w.clone()).unwrap();
    let (x_id, y_id, w_id) = (x.id(), y.id(), w.id());

    let log: Log = Arc::default();
    let _local = watch(
        container.id(),
        "local",
        &container.collection_changed(),
        &log,
    );
    let _hub = watch(container.id(), "hub", &hub.clone().into(), &log);
    let refused: Arc<Mutex<Vec<VmxResult<()>>>> = Arc::default();
    let _nested = {
        let (container, w, refused) = (container.clone(), w.clone(), Arc::clone(&refused));
        let fired = AtomicBool::new(false);
        container.collection_changed().subscribe(move |message| {
            if matches!(message, Message::CollectionChanged(_))
                && !fired.swap(true, Ordering::SeqCst)
            {
                refused.lock().unwrap().push(container.remove(&w));
            }
        })
    };

    let result = match outer {
        Outer::Remove => container.remove(&x),
        Outer::RemoveAt => container.remove_at(0).map(|_| ()),
        Outer::Clear => container.clear(),
        Outer::Move => container.move_item(0, 2),
    };
    assert_eq!(result, Ok(()));

    assert_eq!(
        *refused.lock().unwrap(),
        vec![Err(VmxError::OwnershipTransactionInProgress)],
        "the nested remove of W is refused once"
    );
    let (expected_ids, expected_change) = match outer {
        Outer::Remove => (
            vec![y_id, w_id],
            (CollectionChangeAction::Remove, Some(0), None),
        ),
        Outer::RemoveAt => (
            vec![y_id, w_id],
            (CollectionChangeAction::Remove, Some(0), None),
        ),
        Outer::Clear => (vec![], (CollectionChangeAction::Reset, None, None)),
        Outer::Move => (
            vec![y_id, w_id, x_id],
            (CollectionChangeAction::Move, Some(0), Some(2)),
        ),
    };
    assert_eq!(ids(&container.items()), expected_ids);

    let changes = log.lock().unwrap().clone();
    let hub_changes: Vec<Change> = changes
        .iter()
        .filter(|(source, _)| *source == "hub")
        .map(|(_, change)| change.clone())
        .collect();
    let local_changes: Vec<Change> = changes
        .iter()
        .filter(|(source, _)| *source == "local")
        .map(|(_, change)| change.clone())
        .collect();
    assert_eq!(
        hub_changes,
        vec![expected_change.clone()],
        "the hub receives the outer change only"
    );
    assert_eq!(local_changes, vec![expected_change]);

    let mut mirror = vec![x_id, y_id, w_id];
    for change in &hub_changes {
        apply(&mut mirror, change);
    }
    assert_eq!(mirror, ids(&container.items()));
}

/// A batch with one `Move` completes while no transaction is open. Its `Reset`
/// is published under the transaction, so a remove of W from the Reset
/// subscriber is refused, and the Reset and its hub message are published.
fn batch_reset_refuses_nested_remove<C: Container>() {
    let hub = MessageHub::new();
    let container = C::create(&hub);
    let (x, y, w) = (child("X", &hub), child("Y", &hub), child("W", &hub));
    container.add(x.clone()).unwrap();
    container.add(y.clone()).unwrap();
    container.add(w.clone()).unwrap();
    container.construct().unwrap();
    let (x_id, y_id, w_id) = (x.id(), y.id(), w.id());

    let log: Log = Arc::default();
    let _local = watch(
        container.id(),
        "local",
        &container.collection_changed(),
        &log,
    );
    let _hub = watch(container.id(), "hub", &hub.clone().into(), &log);
    let refused: Arc<Mutex<Vec<VmxResult<()>>>> = Arc::default();
    let _nested = {
        let (container, w, refused) = (container.clone(), w.clone(), Arc::clone(&refused));
        container.collection_changed().subscribe(move |message| {
            if matches!(
                message,
                Message::CollectionChanged(change)
                    if change.action == CollectionChangeAction::Reset
            ) {
                refused.lock().unwrap().push(container.remove(&w));
            }
        })
    };

    container.batch_update(|| container.move_item(0, 2).unwrap());

    assert_eq!(
        *refused.lock().unwrap(),
        vec![Err(VmxError::OwnershipTransactionInProgress)],
        "the nested remove of W is refused once"
    );
    assert_eq!(ids(&container.items()), vec![y_id, w_id, x_id]);
    let reset = (CollectionChangeAction::Reset, None, None);
    assert_eq!(
        log.lock().unwrap().clone(),
        vec![("local", reset.clone()), ("hub", reset)],
        "the local Reset, then the one hub Reset"
    );
}

/// Adds a child V while a batch with one `Move` is open. V's construct hook,
/// which runs inside the add's transaction, completes the batch. The batch's
/// `Reset` and its hub message wait for the add's transaction to end, and then
/// follow the add's own change and hub message.
fn add_waits_for_batch_reset<C: Container>() {
    let hub = MessageHub::new();
    let container = C::create(&hub);
    let (x, y, w) = (child("X", &hub), child("Y", &hub), child("W", &hub));
    container.add(x.clone()).unwrap();
    container.add(y.clone()).unwrap();
    container.add(w.clone()).unwrap();
    container.construct().unwrap();

    let log: Log = Arc::default();
    let _local = watch(
        container.id(),
        "local",
        &container.collection_changed(),
        &log,
    );
    let _hub = watch(container.id(), "hub", &hub.clone().into(), &log);

    // V's construct hook runs inside the add's transaction and before the add
    // publishes. The hook reports that it is running, and then waits until the
    // batch has completed.
    let v = child("V", &hub);
    let (disposed_tx, disposed_rx) = mpsc::channel::<()>();
    let (completed_tx, completed_rx) = mpsc::channel::<()>();
    v.on_construct(move || {
        let _ = disposed_tx.send(());
        let _ = completed_rx.recv_timeout(BOUND);
        Ok(())
    });

    let mut adder = None;
    container.batch_update(|| {
        container.move_item(0, 2).unwrap();
        let (container, v) = (container.clone(), v.clone());
        adder = Some(thread::spawn(move || container.add(v)));
        // The hook completes the batch: the batch ends once the hook is running.
        disposed_rx
            .recv_timeout(BOUND)
            .expect("the construct hook runs inside the add's transaction");
    });

    // The batch has completed while the add holds the transaction, so its
    // Reset is deferred and nothing is published yet.
    assert!(
        log.lock().unwrap().is_empty(),
        "the Reset waits for the add's transaction"
    );

    completed_tx.send(()).unwrap();
    let added = adder.take().unwrap().join().unwrap();
    assert_eq!(added, Ok(()));

    let log = log.lock().unwrap().clone();
    let expected: Vec<(&str, Change)> = vec![
        ("local", (CollectionChangeAction::Add, None, Some(3))),
        ("hub", (CollectionChangeAction::Add, None, Some(3))),
        ("local", (CollectionChangeAction::Reset, None, None)),
        ("hub", (CollectionChangeAction::Reset, None, None)),
    ];
    assert_eq!(log, expected);
    assert_eq!(
        ids(&container.items()),
        vec![y.id(), w.id(), x.id(), v.id()]
    );
}

/// Adds a child V while a batch with one `Move` is open. V's construct hook
/// completes the batch inside the add's transaction and then fails, so the add
/// fails and its transaction ends on the failure path. The deferred `Reset`
/// publication panics: a hub subscriber starts a publish cycle that the
/// development drain bound stops with a panic. Rust re-raises that panic after
/// the transaction window closes, so it reaches the add's caller instead of the
/// add's error (ADR-0266, ADR-0408).
fn failed_add_reraises_the_reset_publication_panic<C: Container>() {
    let hub = MessageHub::with_development_diagnostics(true);
    let container = C::create(&hub);
    let (x, y) = (child("X", &hub), child("Y", &hub));
    container.add(x.clone()).unwrap();
    container.add(y.clone()).unwrap();
    container.construct().unwrap();

    let log: Log = Arc::default();
    let _local = watch(
        container.id(),
        "local",
        &container.collection_changed(),
        &log,
    );
    // The container's hub Reset starts a publish cycle on the hub.
    let sender = container.id();
    let cycle = hub.clone();
    let _cycle = hub.subscribe(move |message| match message {
        Message::CollectionChanged(change)
            if change.sender_id == sender && change.action == CollectionChangeAction::Reset =>
        {
            cycle.send(Message::Custom {
                sender_id: sender,
                sender_name: "cycle".into(),
                name: "cycle".to_string(),
            });
        }
        Message::Custom { name, .. } if name == "cycle" => cycle.send(message.clone()),
        _ => {}
    });

    // V's construct hook runs inside the add's transaction. It reports that it
    // is running, waits until the batch has completed, and then fails.
    let v = child("V", &hub);
    let (running_tx, running_rx) = mpsc::channel::<()>();
    let (completed_tx, completed_rx) = mpsc::channel::<()>();
    v.on_construct(move || {
        let _ = running_tx.send(());
        let _ = completed_rx.recv_timeout(BOUND);
        Err(VmxError::Other("construct failed".to_string()))
    });

    let mut adder = None;
    container.batch_update(|| {
        container.move_item(0, 1).unwrap();
        let (container, v) = (container.clone(), v.clone());
        adder = Some(thread::spawn(move || container.add(v)));
        running_rx
            .recv_timeout(BOUND)
            .expect("the construct hook runs inside the add's transaction");
    });
    assert!(
        log.lock().unwrap().is_empty(),
        "the Reset waits for the add's transaction"
    );

    completed_tx.send(()).unwrap();
    let payload = adder
        .take()
        .unwrap()
        .join()
        .expect_err("the deferred Reset's panic reaches the failed add's caller");
    let text = payload
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| payload.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(text.contains("publish cycle"), "the panic was: {text}");

    let log = log.lock().unwrap().clone();
    let reset: Change = (CollectionChangeAction::Reset, None, None);
    assert_eq!(
        log,
        vec![("local", reset)],
        "the failed add publishes nothing, and the deferred Reset is delivered once"
    );
    assert_eq!(ids(&container.items()), vec![y.id(), x.id()]);
}

/// GRP-018 — a nested structural call during remove publication is refused
#[test]
fn grp_018_nested_call_is_refused_during_remove_publication() {
    nested_remove_is_refused::<GroupVm<Child>>(Outer::Remove);
}

/// GRP-018 — a nested structural call during remove_at publication is refused
#[test]
fn grp_018_nested_call_is_refused_during_remove_at_publication() {
    nested_remove_is_refused::<GroupVm<Child>>(Outer::RemoveAt);
}

/// GRP-018 — a nested structural call during clear publication is refused
#[test]
fn grp_018_nested_call_is_refused_during_clear_publication() {
    nested_remove_is_refused::<GroupVm<Child>>(Outer::Clear);
}

/// GRP-018 — a nested structural call during move publication is refused
#[test]
fn grp_018_nested_call_is_refused_during_move_publication() {
    nested_remove_is_refused::<GroupVm<Child>>(Outer::Move);
}

/// GRP-018 — a batch Reset refuses a nested remove from its own subscriber
#[test]
fn grp_018_batch_reset_refuses_nested_remove() {
    batch_reset_refuses_nested_remove::<GroupVm<Child>>();
}

/// GRP-018 — a batch Reset waits for the add transaction that completes its batch
#[test]
fn grp_018_batch_reset_waits_for_add_transaction() {
    add_waits_for_batch_reset::<GroupVm<Child>>();
}

/// COMP-055 — a nested structural call during move publication is refused
#[test]
fn comp_055_nested_call_is_refused_during_move_publication() {
    nested_remove_is_refused::<CompositeVm<Child>>(Outer::Move);
}

/// COMP-055 — a batch Reset refuses a nested remove from its own subscriber
#[test]
fn comp_055_batch_reset_refuses_nested_remove() {
    batch_reset_refuses_nested_remove::<CompositeVm<Child>>();
}

/// COMP-055 — a batch Reset waits for the add transaction that completes its batch
#[test]
fn comp_055_batch_reset_waits_for_add_transaction() {
    add_waits_for_batch_reset::<CompositeVm<Child>>();
}

/// GRP-019 — a failed add re-raises the panic of its deferred batch Reset publication
#[test]
fn grp_019_failed_add_reraises_the_reset_publication_panic() {
    failed_add_reraises_the_reset_publication_panic::<GroupVm<Child>>();
}

/// COMP-066 — a failed add re-raises the panic of its deferred batch Reset publication
#[test]
fn comp_066_failed_add_reraises_the_reset_publication_panic() {
    failed_add_reraises_the_reset_publication_panic::<CompositeVm<Child>>();
}
