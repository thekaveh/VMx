//! Container child walks and late starts.
//!
//! Spec: `spec/02-lifecycle.md` §6.1; ADR-0186, ADR-0255.

use super::{
    catch_unwind, resume_unwind, thread, Arc, AssertUnwindSafe, AtomicUsize, BTreeMap, HashMap,
    HashSet, Mutex, VecDeque,
};
use crate::component_core::ComponentCore;
use crate::errors::{VmxError, VmxResult};
use crate::lifecycle::{ConstructionStatus, LifecycleSettleCallback};
use crate::messages::{Message, MessageHub, Subscription};
use crate::services::Dispatcher;
#[cfg(test)]
use crate::services::LifecycleErrorStream;
use crate::sync_support::lock;
use crate::tree::VmNode;

/// The child-walk claims (ADR-0255): each component whose walk waits on a
/// child maps to that child's identity, with the token of the claim. Only
/// identities are stored, so a claim keeps no component alive (#750). This is
/// a leaf lock: no component lock is taken while it is held.
pub(crate) static WALK_TARGETS: Mutex<BTreeMap<usize, (usize, usize)>> =
    Mutex::new(BTreeMap::new());
pub(crate) static NEXT_WALK_TOKEN: AtomicUsize = AtomicUsize::new(1);

/// A claim that a component's child-walk waits on one child (ADR-0255).
/// Clones share the claim, which is released when the last clone drops: the
/// wait ends, or the walk stops waiting on the child.
pub(crate) type WalkEdge = Arc<WalkClaim>;

pub(crate) struct WalkClaim {
    pub(crate) owner: usize,
    pub(crate) token: usize,
}

impl Drop for WalkClaim {
    fn drop(&mut self) {
        let mut targets = lock(&WALK_TARGETS);
        if targets
            .get(&self.owner)
            .is_some_and(|&(_, token)| token == self.token)
        {
            targets.remove(&self.owner);
        }
    }
}

/// A child wait's settle callback is being registered.
pub(crate) const WAIT_REGISTERING: u8 = 0;
/// The settle callback ran while it was being registered: the wait ended at
/// once (ADR-0218 rule 3).
pub(crate) const WAIT_ENDED_AT_ONCE: u8 = 1;
/// The registration returned before the settle callback ran.
pub(crate) const WAIT_PENDING: u8 = 2;

pub(crate) type ChildStep = Box<dyn FnOnce() -> VmxResult<()> + Send + 'static>;

/// The step a construct walk runs once every member joined (for example a
/// composite's selector). It receives the container core, so it need not
/// capture one: a captured core would keep a waiting container alive (#750).
pub(crate) type WalkThen<D> = Box<dyn FnOnce(&ComponentCore<D>) -> VmxResult<()> + Send + 'static>;

/// Reports whether the child a container waits on settled at the expected
/// status. The container keeps it, so the settle callback the child holds
/// does not hold the child itself (#750).
pub(crate) type AwaitedChild = Box<dyn FnOnce() -> VmxResult<()> + Send + 'static>;

struct StartRecordState {
    done: bool,
    waiter: Option<LifecycleSettleCallback>,
}

/// An add's attempt to auto-start the child it attached while its container
/// was Constructing (spec/06 §5.1). The construct walk never starts a late
/// child: it waits until the attempt is done, then joins the child.
pub(crate) struct StartRecord {
    state: Mutex<StartRecordState>,
}

impl StartRecord {
    fn new() -> Self {
        Self {
            state: Mutex::new(StartRecordState {
                done: false,
                waiter: None,
            }),
        }
    }

    /// Registers `callback` to run once the attempt is done. Returns `false`
    /// (dropping `callback`) when it already is.
    pub(crate) fn when_done(&self, callback: LifecycleSettleCallback) -> bool {
        let mut state = lock(&self.state);
        if state.done {
            return false;
        }
        state.waiter = Some(callback);
        true
    }

    /// Marks the attempt done and returns the walk continuation waiting on it.
    fn finish(&self) -> Option<LifecycleSettleCallback> {
        let mut state = lock(&self.state);
        state.done = true;
        state.waiter.take()
    }
}

type StartRecords = HashMap<usize, Arc<StartRecord>>;

/// The start records of one construct walk (spec/06 §5.1). Only that walk
/// takes them, and they drop with it, so a stale walk (failed, abandoned, or
/// superseded by a later construct) never takes or clears another walk's
/// records.
pub(crate) struct WalkScope {
    records: Mutex<StartRecords>,
}

impl WalkScope {
    fn take(&self, child_id: usize) -> Option<Arc<StartRecord>> {
        lock(&self.records).remove(&child_id)
    }

    fn forget(&self, child_id: usize, record: &Arc<StartRecord>) {
        let mut records = lock(&self.records);
        if records
            .get(&child_id)
            .is_some_and(|registered| Arc::ptr_eq(registered, record))
        {
            records.remove(&child_id);
        }
    }
}

/// A container's start records (spec/06 §5.1). An add registers one, under
/// the membership gate that attaches the child, only when it will auto-start
/// the child: auto-construct-on-add is on and the container is Constructing.
/// The record goes into the scope of the walk that is current then. That
/// walk takes the record of each late member, under the same gate: without
/// one, no add tried to start the member, so the walk skips it; with one, the
/// walk waits until the attempt is done and then joins the member. A failed
/// attempt ends only after its add undid the attach, so the walk ignores that
/// child (ADR-0186).
#[derive(Clone)]
pub(crate) struct LateStarts {
    /// The container's membership gate.
    pub(crate) gate: Arc<Mutex<()>>,
    /// The scope of the walk that still scans for late members, if any.
    current: Arc<Mutex<Option<Arc<WalkScope>>>>,
    /// Test-only seam: runs after a walk's last late scan, outside the gate.
    /// Only the `test-seams` feature compiles it.
    #[cfg(feature = "test-seams")]
    last_scan_probe: Arc<Mutex<Option<LastScanProbe>>>,
    /// Test-only seam: runs after a walk's commit step wrote Constructed and
    /// before the publication, outside the gate. Only the `test-seams`
    /// feature compiles it.
    #[cfg(feature = "test-seams")]
    seal_probe: Arc<Mutex<Option<LastScanProbe>>>,
}

/// A test-only callback a construct walk runs at one of its seams.
#[cfg(feature = "test-seams")]
type LastScanProbe = Arc<dyn Fn() + Send + Sync>;

impl LateStarts {
    /// Start records guarded by the container's membership `gate`.
    pub(crate) fn new(gate: Arc<Mutex<()>>) -> Self {
        Self {
            gate,
            current: Arc::default(),
            #[cfg(feature = "test-seams")]
            last_scan_probe: Arc::default(),
            #[cfg(feature = "test-seams")]
            seal_probe: Arc::default(),
        }
    }

    /// Test-only seam: sets the callback a construct walk runs after its last
    /// late scan, outside the membership gate. Production code never sets it.
    #[cfg(feature = "test-seams")]
    pub(crate) fn set_last_scan_probe(&self, probe: LastScanProbe) {
        *lock(&self.last_scan_probe) = Some(probe);
    }

    /// Runs the test-only probe, if one is set. Without the `test-seams`
    /// feature it does nothing, so a default build takes no lock here.
    pub(crate) fn run_last_scan_probe(&self) {
        #[cfg(feature = "test-seams")]
        {
            let probe = lock(&self.last_scan_probe).clone();
            if let Some(probe) = probe {
                probe();
            }
        }
    }

    /// Test-only seam: sets the callback a construct walk runs after its
    /// commit step and before the publication, outside the membership gate
    /// (spec/02 §2.4, ADR-0186). Production code never sets it.
    #[cfg(feature = "test-seams")]
    pub(crate) fn set_seal_probe(&self, probe: LastScanProbe) {
        *lock(&self.seal_probe) = Some(probe);
    }

    /// Runs the test-only seal probe, if one is set. Without the
    /// `test-seams` feature it does nothing, so a default build takes no
    /// lock here.
    pub(crate) fn run_seal_probe(&self) {
        #[cfg(feature = "test-seams")]
        {
            let probe = lock(&self.seal_probe).clone();
            if let Some(probe) = probe {
                probe();
            }
        }
    }

    /// Records the attach of `child_id`; call it under the membership gate
    /// that attaches the child. With `will_start` it returns the add's
    /// attempt, registered in the current walk's scope if a walk still scans;
    /// otherwise it drops any record of the child from that scope.
    pub(crate) fn attach(&self, child_id: usize, will_start: bool) -> Option<StartAttempt> {
        let scope = lock(&self.current).clone();
        if !will_start {
            if let Some(scope) = scope {
                lock(&scope.records).remove(&child_id);
            }
            return None;
        }
        let record = Arc::new(StartRecord::new());
        if let Some(scope) = &scope {
            lock(&scope.records).insert(child_id, Arc::clone(&record));
        }
        Some(StartAttempt {
            scope,
            child_id,
            record,
            finished: false,
        })
    }

    /// Opens the scope of a new walk; an older walk's scope is orphaned.
    pub(crate) fn begin_walk(&self, generation: u64) -> LateWalk {
        let scope = Arc::new(WalkScope {
            records: Mutex::default(),
        });
        *lock(&self.current) = Some(Arc::clone(&scope));
        LateWalk {
            starts: self.clone(),
            scope,
            generation,
        }
    }
}

/// The next unvisited member with a start record in `walk`'s scope, taking
/// that record; a member without one was not started by an add (for example,
/// auto-construct-on-add was off), so it is skipped. Call it under the
/// container's membership gate.
pub(crate) fn next_late_member<N: VmNode>(
    visited: &mut HashSet<usize>,
    members: &Arc<dyn Fn() -> Vec<N> + Send + Sync>,
    walk: &LateWalk,
) -> Option<(N, Arc<StartRecord>)> {
    loop {
        let child = members()
            .into_iter()
            .find(|child| !visited.contains(&child.id()))?;
        visited.insert(child.id());
        if let Some(record) = walk.scope.take(child.id()) {
            return Some((child, record));
        }
    }
}

/// One construct walk's hold on its scope. Ending it (at the walk's final
/// late scan, or when the walk's steps drop because it failed or was
/// abandoned) retires only this walk's scope.
pub(crate) struct LateWalk {
    pub(crate) starts: LateStarts,
    scope: Arc<WalkScope>,
    /// The container transition this walk belongs to.
    pub(crate) generation: u64,
}

impl LateWalk {
    pub(crate) fn end(&self) {
        {
            let mut current = lock(&self.starts.current);
            if current
                .as_ref()
                .is_some_and(|scope| Arc::ptr_eq(scope, &self.scope))
            {
                *current = None;
            }
        }
        lock(&self.scope.records).clear();
    }
}

impl Drop for LateWalk {
    fn drop(&mut self) {
        self.end();
    }
}

/// Constructs `child` for an add or a walk that read it `Destructed`. When
/// another starter began its construct after that read, the call fails as an
/// invalid transition; the construct is then left to that starter and this
/// returns `Ok(())` (ADR-0218 rule 6).
fn start_unless_started<N: VmNode>(child: &N) -> VmxResult<()> {
    match child.construct() {
        Err(VmxError::InvalidLifecycleTransition { .. }) if construct_started(child) => Ok(()),
        result => result,
    }
}

/// Whether a destruct of `child` is in flight or done: it is Destructing or
/// Destructed (ADR-0227). Call it only for a destruct refused from
/// Destructing, which another thread started; the status now tells whether
/// that destruct is still running or has finished.
pub(crate) fn destruct_started<N: VmNode>(child: &N) -> bool {
    matches!(
        child.status(),
        ConstructionStatus::Destructing | ConstructionStatus::Destructed
    )
}

/// Whether a construct of `child` is in flight or done: it is Constructing,
/// publishing a sealed construct, or Constructed.
pub(crate) fn construct_started<N: VmNode>(child: &N) -> bool {
    matches!(
        child.status(),
        ConstructionStatus::Constructing | ConstructionStatus::Constructed
    ) || child.lifecycle_publication_pending()
}

/// Compensates the auto-start of `child` after a failed container change
/// and returns the compensation failure (spec/06 §4.2, ADR-0218 rule 7).
/// Only a child that was `Destructed` before the change is compensated. A
/// `Constructed` child is destructed now. A child whose construct is still
/// in flight is not awaited: once it settles `Constructed` with no parent,
/// its `destruct()` runs. A failure of that call goes to the child's own
/// background-failure stream while that stream is open, never to the
/// container. A child that settles elsewhere, or that has a parent by then,
/// is left alone.
pub(crate) fn compensate_auto_start<N: VmNode>(
    child: &N,
    original_status: ConstructionStatus,
) -> Option<VmxError> {
    if original_status != ConstructionStatus::Destructed {
        return None;
    }
    let in_flight =
        child.status() == ConstructionStatus::Constructing || child.lifecycle_publication_pending();
    if in_flight {
        let settled = child.clone();
        if child.when_lifecycle_settled(Box::new(move || {
            if let Some(error) = destruct_if_orphaned(&settled) {
                if let Some(errors) = settled.background_failure_stream() {
                    if let Some(emission) = errors.begin_emission() {
                        errors.send(error);
                        drop(emission);
                    }
                }
            }
        })) {
            return None;
        }
    }
    (child.status() == ConstructionStatus::Constructed)
        .then(|| child.destruct().err())
        .flatten()
}

/// Destructs `child` when it is `Constructed` with no parent, and returns the
/// failure of that call.
fn destruct_if_orphaned<N: VmNode>(child: &N) -> Option<VmxError> {
    (child.status() == ConstructionStatus::Constructed && child.parent_handle().is_none())
        .then(|| child.destruct().err())
        .flatten()
}

/// An add's attempt to auto-start the child it attached; see [`LateStarts`].
pub(crate) struct StartAttempt {
    /// The walk scope the record was registered in, if a walk still scanned.
    scope: Option<Arc<WalkScope>>,
    child_id: usize,
    record: Arc<StartRecord>,
    finished: bool,
}

impl StartAttempt {
    /// Constructs `item` when it is Destructed. A construct that another
    /// starter began after the status read is left to it, without a wait
    /// (ADR-0218 rule 6). The attempt stays open: the add ends it when it
    /// drops the attempt after it ended its membership transaction, on
    /// success or after its undo (ADR-0218 rule 4). So a walk waiting on the
    /// attempt resumes outside that transaction, and after a failed add it
    /// sees a non-member (ADR-0186). A panic still marks the attempt done
    /// here.
    pub(crate) fn run<N: VmNode, D: Dispatcher>(
        &mut self,
        core: &ComponentCore<D>,
        item: &N,
    ) -> VmxResult<()> {
        let attempt = catch_unwind(AssertUnwindSafe(|| {
            if item.status() == ConstructionStatus::Destructed {
                start_unless_started(item)
            } else {
                Ok(())
            }
        }));
        if core.status() != ConstructionStatus::Constructing {
            self.forget();
        }
        match attempt {
            Ok(result) => result,
            Err(payload) => {
                self.finish();
                resume_unwind(payload)
            }
        }
    }

    /// Ends a failed add: its record no longer stands for an attached child.
    /// It only removes the record; a pending attempt still finishes when it
    /// drops, outside the caller's membership gate.
    pub(crate) fn forget(&mut self) {
        if let Some(scope) = &self.scope {
            scope.forget(self.child_id, &self.record);
        }
    }

    fn finish(&mut self) {
        self.finished = true;
        if let Some(waiter) = self.record.finish() {
            waiter();
        }
    }
}

impl Drop for StartAttempt {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        // An attempt dropped without running (an early return) still ends,
        // so a waiting walk never hangs. While unwinding, the walk resumes on
        // its own thread, where a second panic cannot abort.
        if let Some(waiter) = self.record.finish() {
            if thread::panicking() {
                thread::spawn(waiter);
            } else {
                waiter();
            }
        }
    }
}

/// A container transition waiting for children that settle asynchronously
/// (spec/02 §6): later child steps queue behind the child being awaited, and
/// the container publishes its terminal status only after the queue drains.
/// What a container's transition does once its own action returned.
pub(crate) enum ChildWalkOutcome {
    /// No child step is pending; the action publishes the terminal status.
    Settled,
    /// A child step is pending; the settle continuation publishes.
    Deferred,
    /// A child failed while the action ran; the caller publishes the
    /// rollback status.
    Failed(VmxError),
}

pub(crate) struct ChildSettle {
    pub(crate) generation: u64,
    pub(crate) waiting: bool,
    pub(crate) draining: bool,
    pub(crate) armed: bool,
    /// A child failure that arrived while the container's own action was
    /// still running; applied once the action returns.
    pub(crate) failure: Option<VmxError>,
    /// Set with `failure` and kept after the action takes it, so no other
    /// settle path publishes the success status in the meantime.
    pub(crate) failed: bool,
    pub(crate) queue: VecDeque<ChildStep>,
    /// The child being waited on, checked when its settle callback runs.
    pub(crate) awaited: Option<AwaitedChild>,
    /// The result of that check, until the walk continues.
    pub(crate) checked: Option<VmxResult<()>>,
    /// The commit step of a construct walk that is over, held until the
    /// reactions started (R12.1).
    pub(crate) commit: Option<ChildStep>,
}

impl ChildSettle {
    pub(crate) fn new(generation: u64) -> Self {
        Self {
            generation,
            waiting: false,
            draining: false,
            armed: false,
            failure: None,
            failed: false,
            queue: VecDeque::new(),
            awaited: None,
            checked: None,
            commit: None,
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.failed || self.waiting || self.draining || !self.queue.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct ChildObserverState {
    /// The container's hub delivered the child's transient status.
    seen: bool,
    /// The hub delivered a later status of the child, or the hub completed.
    settled: bool,
    callback: Option<LifecycleSettleCallback>,
}

/// Watches the container's own hub for the status of a child the container
/// starts, for a node that does not forward
/// [`VmNode::when_lifecycle_settled`] (spec/11 §4, ADR-0205). It subscribes
/// before the child's start call. A container waits on the child only when,
/// by the time that call returned, the hub delivered or queued the child's
/// transient status: the child then publishes on this hub, so its next
/// status arrives here too, and the wait is bounded. The hub's completion
/// also ends the wait.
///
/// The hub can still hold statuses of the child's earlier transitions,
/// queued before the start call (a hub batch, a borrowed scope, or another
/// thread's drain). A message cannot tell which transition it belongs to,
/// so a non-transient status settles the wait only when the child itself
/// is no longer at the transient status; otherwise it is an earlier
/// transition's status and the observer ignores it.
pub(crate) struct ChildObserver {
    hub: MessageHub,
    child_id: usize,
    transient: ConstructionStatus,
    pub(crate) state: Arc<Mutex<ChildObserverState>>,
    pub(crate) subscription: Subscription,
}

impl ChildObserver {
    pub(crate) fn start<N: VmNode>(
        hub: MessageHub,
        child: &N,
        transient: ConstructionStatus,
    ) -> Self {
        let child_id = child.id();
        // The subscription ends when the awaited check runs or the settle is
        // dropped, so this clone does not outlive the container's wait.
        let probe = child.clone();
        let state = Arc::new(Mutex::new(ChildObserverState::default()));
        let on_message = Arc::clone(&state);
        let on_completion = Arc::clone(&state);
        let subscription = hub.subscribe_with_completion(
            move |message| {
                let Message::ConstructionStatusChanged(change) = message else {
                    return;
                };
                if change.sender_id != child_id {
                    return;
                }
                if change.status == transient {
                    lock(&on_message).seen = true;
                } else if probe.status() != transient {
                    Self::settle(&on_message);
                }
                // Otherwise the child is still in flight: the message is a
                // status of an earlier transition that the hub queued
                // before this start call.
            },
            move || Self::settle(&on_completion),
        );
        Self {
            hub,
            child_id,
            transient,
            state,
            subscription,
        }
    }

    /// Records a transient status the hub has queued but not yet delivered
    /// (the start call ran inside a hub batch, a borrowed scope, or this
    /// thread's drain). Call after the start call returns.
    pub(crate) fn note_queued_transient(&self) {
        if !lock(&self.state).seen && self.hub.has_pending_status(self.child_id, self.transient) {
            lock(&self.state).seen = true;
        }
    }

    fn settle(state: &Mutex<ChildObserverState>) {
        let callback = {
            let mut state = lock(state);
            state.settled = true;
            state.callback.take()
        };
        if let Some(callback) = callback {
            callback();
        }
    }

    /// Registers `callback` to run when the hub delivers a status of the
    /// child that finds it no longer at the transient status. Returns `false` (dropping `callback`) when the hub never
    /// delivered the transient status or already delivered the next one.
    pub(crate) fn arm(
        state: &Mutex<ChildObserverState>,
        callback: LifecycleSettleCallback,
    ) -> bool {
        let mut state = lock(state);
        if !state.seen || state.settled {
            return false;
        }
        state.callback = Some(callback);
        true
    }
}

// A deferred compensation destruct reports its failure on the child's own
// background-failure stream, never on the container's (ADR-0218 rule 7).
#[cfg(test)]
mod deferred_compensation_tests {
    use super::{
        compensate_auto_start, lock, ConstructionStatus, LifecycleErrorStream,
        LifecycleSettleCallback, VmNode, VmxError, VmxResult,
    };
    use std::sync::{Arc, Mutex};

    /// A background child whose construct is in flight and whose destruct fails.
    #[derive(Clone)]
    struct Child {
        status: Arc<Mutex<ConstructionStatus>>,
        settle: Arc<Mutex<Option<LifecycleSettleCallback>>>,
        errors: LifecycleErrorStream,
    }

    impl PartialEq for Child {
        fn eq(&self, other: &Self) -> bool {
            Arc::ptr_eq(&self.status, &other.status)
        }
    }

    impl VmNode for Child {
        fn id(&self) -> usize {
            1
        }
        fn construct(&self) -> VmxResult<()> {
            Ok(())
        }
        fn destruct(&self) -> VmxResult<()> {
            Err(VmxError::Other("destruct failed".into()))
        }
        fn dispose(&self) -> VmxResult<()> {
            Ok(())
        }
        fn status(&self) -> ConstructionStatus {
            *lock(&self.status)
        }
        fn set_parent_id(&self, _parent_id: Option<usize>) {}
        fn parent_id(&self) -> Option<usize> {
            None
        }
        fn when_lifecycle_settled(&self, callback: LifecycleSettleCallback) -> bool {
            *lock(&self.settle) = Some(callback);
            true
        }
        fn background_failure_stream(&self) -> Option<LifecycleErrorStream> {
            Some(self.errors.clone())
        }
    }

    #[test]
    fn deferred_destruct_failure_reaches_the_child_stream() {
        let child = Child {
            status: Arc::new(Mutex::new(ConstructionStatus::Constructing)),
            settle: Arc::new(Mutex::new(None)),
            errors: LifecycleErrorStream::new(),
        };
        let received = Arc::new(Mutex::new(Vec::new()));
        let _subscription = {
            let received = received.clone();
            child
                .errors
                .subscribe(move |error| lock(&received).push(error.to_string()))
        };

        assert!(compensate_auto_start(&child, ConstructionStatus::Destructed).is_none());
        *lock(&child.status) = ConstructionStatus::Constructed;
        let settle = lock(&child.settle)
            .take()
            .expect("the rollback defers the destruct");
        settle();

        let received = lock(&received);
        assert_eq!(received.len(), 1);
        assert!(received[0].contains("destruct failed"));
    }
}
