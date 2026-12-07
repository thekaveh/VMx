//! Container membership transactions.
//!
//! Spec: `spec/06-composite-vm.md` §4 and `spec/07-group-vm.md`.

use super::{
    catch_unwind, resume_unwind, thread, Arc, AssertUnwindSafe, AtomicBool, Condvar, Mutex,
    Ordering, ThreadId,
};
use crate::errors::{VmxError, VmxResult};
use crate::sync_support::{lock, wait};
use crate::wait_for_graph::{waits, Resource};

pub(crate) struct MembershipTransactionGuard {
    active: Arc<AtomicBool>,
    control: Arc<MembershipTransactionControl>,
    release: bool,
}

pub(crate) enum MembershipDisposeDisposition {
    Inactive,
    Owned,
    Foreign,
    /// This thread holds a current-publication lease (spec/06 §4.3 rule 5).
    /// The disposal is deferred before any wait for a foreign transaction.
    PublishingThread,
}

type DeferredDispose = Box<dyn FnOnce() -> VmxResult<()> + Send>;

/// A batch `Reset` that completed while a membership transaction was open. It
/// runs as that transaction ends, while the transaction is still open
/// (ADR-0266).
pub(crate) type DeferredPublication = Box<dyn FnOnce() + Send>;

struct MembershipTransactionState {
    owner: Option<ThreadId>,
    finishing_owner: Option<ThreadId>,
    deferred_dispose: Option<DeferredDispose>,
    /// One entry per active current-publication lease, by holding thread.
    /// Leases nest, so a thread can appear more than once.
    publishers: Vec<ThreadId>,
    /// Deferred disposals taken for running that have not returned yet. The
    /// deferral stays visible until the disposal admits itself.
    running_deferred: usize,
    /// Batch `Reset`s deferred until the open transaction ends, in order
    /// (ADR-0266).
    deferred_publications: Vec<DeferredPublication>,
}

impl MembershipTransactionState {
    /// Takes the deferred disposal when nothing holds it back: no open or
    /// finishing transaction and no publication lease.
    fn take_runnable_deferred(&mut self) -> Option<DeferredDispose> {
        if self.owner.is_some() || self.finishing_owner.is_some() || !self.publishers.is_empty() {
            return None;
        }
        let action = self.deferred_dispose.take()?;
        self.running_deferred += 1;
        Some(action)
    }
}

pub(crate) struct MembershipTransactionControl {
    state: Mutex<MembershipTransactionState>,
    ready: Condvar,
}

impl MembershipTransactionControl {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(MembershipTransactionState {
                owner: None,
                finishing_owner: None,
                deferred_dispose: None,
                publishers: Vec::new(),
                running_deferred: 0,
                deferred_publications: Vec::new(),
            }),
            ready: Condvar::new(),
        }
    }

    /// Identifies this control in the wait-for graph.
    pub(crate) fn resource(&self) -> Resource {
        Resource::Membership(self as *const Self as usize)
    }

    fn begin(&self) {
        let mut state = lock(&self.state);
        debug_assert!(state.owner.is_none());
        debug_assert!(state.finishing_owner.is_none());
        let current = thread::current().id();
        state.owner = Some(current);
        waits().acquire(self.resource(), current);
    }

    pub(crate) fn dispose_disposition(&self) -> MembershipDisposeDisposition {
        let current = thread::current().id();
        let state = lock(&self.state);
        if state.publishers.contains(&current) {
            return MembershipDisposeDisposition::PublishingThread;
        }
        match (state.owner, state.finishing_owner) {
            (Some(owner), _) if owner == current => MembershipDisposeDisposition::Owned,
            (Some(_), _) => MembershipDisposeDisposition::Foreign,
            (None, Some(owner)) if owner == current => MembershipDisposeDisposition::Inactive,
            (None, Some(_)) => MembershipDisposeDisposition::Foreign,
            (None, None) => MembershipDisposeDisposition::Inactive,
        }
    }

    pub(crate) fn defer_dispose(&self, action: impl FnOnce() -> VmxResult<()> + Send + 'static) {
        let mut state = lock(&self.state);
        if state.deferred_dispose.is_none() {
            state.deferred_dispose = Some(Box::new(action));
        }
    }

    /// Records `publication` to run as the open transaction ends, and returns
    /// `None`, when `active` is set. Otherwise it returns `publication`, and
    /// the caller begins its own transaction. The check and the record happen
    /// under the state lock, which closing the window also takes, so a
    /// publication is never recorded after its window has closed (ADR-0266).
    pub(crate) fn defer_publication_while_active(
        &self,
        active: &AtomicBool,
        publication: DeferredPublication,
    ) -> Option<DeferredPublication> {
        let mut state = lock(&self.state);
        if active.load(Ordering::Acquire) {
            state.deferred_publications.push(publication);
            None
        } else {
            Some(publication)
        }
    }

    pub(crate) fn has_deferred_dispose(&self) -> bool {
        lock(&self.state).deferred_dispose.is_some()
    }

    /// Reports a deferred disposal that is recorded or running but has not
    /// admitted itself yet (spec/06 §4.3 rule 5).
    pub(crate) fn disposal_deferred(&self) -> bool {
        let state = lock(&self.state);
        state.deferred_dispose.is_some() || state.running_deferred > 0
    }

    /// Records `action` as the deferred disposal while another thread holds
    /// a current-publication lease, and returns `None`. The last lease to end
    /// runs it. Returns `action` when no lease is active. The check and the
    /// record are one step, so a lease cannot end in between.
    pub(crate) fn defer_while_publishing<F>(&self, action: F) -> Option<F>
    where
        F: FnOnce() -> VmxResult<()> + Send + 'static,
    {
        let mut state = lock(&self.state);
        if state.publishers.is_empty() {
            return Some(action);
        }
        if state.deferred_dispose.is_none() {
            state.deferred_dispose = Some(Box::new(action));
        }
        None
    }

    /// Begins a current-publication lease on this thread (spec/06 §4.3
    /// rule 5). Callers begin it while they hold the membership gate that
    /// committed the change, so a disposal that checks under the gate sees it.
    pub(crate) fn begin_publication(self: &Arc<Self>) -> PublicationLease {
        lock(&self.state).publishers.push(thread::current().id());
        PublicationLease {
            control: Some(Arc::clone(self)),
        }
    }

    fn end_publication(&self) -> VmxResult<()> {
        let current = thread::current().id();
        let action = {
            let mut state = lock(&self.state);
            if let Some(index) = state.publishers.iter().rposition(|id| *id == current) {
                state.publishers.swap_remove(index);
            }
            state.take_runnable_deferred()
        };
        self.run_deferred(action)
    }

    fn run_deferred(&self, action: Option<DeferredDispose>) -> VmxResult<()> {
        let Some(action) = action else {
            return Ok(());
        };
        let outcome = catch_unwind(AssertUnwindSafe(action));
        lock(&self.state).running_deferred -= 1;
        match outcome {
            Ok(result) => result,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Waits until no membership transaction is active (ADR-0122), unless the
    /// wait would close a wait-for cycle (ADR-0153).
    ///
    /// Returns `action` once the transaction has ended, so the caller retries.
    /// Returns `None` when the wait would close a cycle: the transaction owner
    /// then runs `action` when its transaction ends. An owner that is already
    /// finishing is running this container's deferred disposal, so nothing
    /// more is recorded.
    pub(crate) fn wait_until_inactive_or_defer<F>(&self, action: F) -> Option<F>
    where
        F: FnOnce() -> VmxResult<()> + Send + 'static,
    {
        let current = thread::current().id();
        let graph = waits();
        let mut state = lock(&self.state);
        while state.owner.is_some() || state.finishing_owner.is_some() {
            if !graph.try_begin_wait(self.resource(), current) {
                if state.owner.is_some() && state.deferred_dispose.is_none() {
                    state.deferred_dispose = Some(Box::new(action));
                }
                return None;
            }
            state = wait(&self.ready, state);
            graph.end_wait(current);
        }
        Some(action)
    }

    /// Runs the queued deferred publications in order, and any queued while
    /// they run, and returns the first panic. The caller holds the finishing
    /// window open, so no new transaction begins meanwhile (ADR-0266).
    fn run_deferred_publications(&self) -> Option<Box<dyn std::any::Any + Send>> {
        let mut first_panic = None;
        loop {
            let publications = {
                let mut state = lock(&self.state);
                if state.deferred_publications.is_empty() {
                    return first_panic;
                }
                std::mem::take(&mut state.deferred_publications)
            };
            for publication in publications {
                if let Err(payload) = catch_unwind(AssertUnwindSafe(publication)) {
                    first_panic.get_or_insert(payload);
                }
            }
        }
    }

    fn finish(&self, active: &AtomicBool) -> VmxResult<()> {
        let current = thread::current().id();
        let action = {
            let mut state = lock(&self.state);
            state.owner = None;
            state.finishing_owner = Some(current);
            // The finishing thread holds the transaction until it clears.
            waits().acquire(self.resource(), current);
            // An active publication lease keeps the disposal deferred; the
            // last lease to end runs it (spec/06 §4.3 rule 5).
            if state.publishers.is_empty() {
                let action = state.deferred_dispose.take();
                if action.is_some() {
                    state.running_deferred += 1;
                }
                action
            } else {
                None
            }
        };
        // Batch Resets deferred by this transaction run first, while it is
        // still open (ADR-0266). A panic is re-raised after the window closes.
        let mut publication_panic = self.run_deferred_publications();
        let outcome = action.map(|action| catch_unwind(AssertUnwindSafe(action)));
        let late = loop {
            let mut state = lock(&self.state);
            if !state.deferred_publications.is_empty() {
                // A publication ran during the window deferred another. The
                // window stays open until the queue is empty.
                drop(state);
                if let Some(payload) = self.run_deferred_publications() {
                    publication_panic.get_or_insert(payload);
                }
                continue;
            }
            if outcome.is_some() {
                state.running_deferred -= 1;
            }
            state.finishing_owner = None;
            waits().release(self.resource());
            // Only now may a new transaction begin, so its owner record cannot be
            // released above. The queue check and this store share one lock, so
            // a publication deferred by another thread is either run here or
            // sees the transaction closed and begins its own.
            active.store(false, Ordering::Release);
            self.ready.notify_all();
            // A lease that ended while this thread was finishing left the
            // deferred disposal for it.
            break state.take_runnable_deferred();
        };
        // Run the late disposal before re-raising a panic from the first one,
        // so its deferral does not stay recorded as running.
        let late_result = self.run_deferred(late);
        let result = match outcome {
            Some(Ok(result)) => result,
            Some(Err(payload)) => resume_unwind(payload),
            None => Ok(()),
        };
        if let Some(payload) = publication_panic {
            resume_unwind(payload);
        }
        result.and(late_result)
    }
}

impl Drop for MembershipTransactionControl {
    fn drop(&mut self) {
        // A transaction that never finished must not leave its owner behind
        // for a later control at the same address.
        waits().release(self.resource());
    }
}

/// A current-publication lease (spec/06 §4.3 rule 5). While it is active,
/// a disposal of the composite is deferred. Ending the last lease runs a
/// deferred disposal when no membership transaction is open. Dropping the
/// lease without [`PublicationLease::finish`], as on a panic, ends it too.
pub(crate) struct PublicationLease {
    control: Option<Arc<MembershipTransactionControl>>,
}

impl PublicationLease {
    /// Ends the lease and returns the result of a deferred disposal that it
    /// ran.
    pub(crate) fn finish(mut self) -> VmxResult<()> {
        match self.control.take() {
            Some(control) => control.end_publication(),
            None => Ok(()),
        }
    }
}

impl Drop for PublicationLease {
    fn drop(&mut self) {
        if let Some(control) = self.control.take() {
            if thread::panicking() {
                // Never panic while unwinding: a failing deferred disposal is
                // dropped here.
                let _ = catch_unwind(AssertUnwindSafe(|| control.end_publication()));
            } else {
                let _ = control.end_publication();
            }
        }
    }
}

impl MembershipTransactionGuard {
    pub(crate) fn defer(mut self) {
        self.release = false;
    }

    pub(crate) fn release_on_drop(
        active: Arc<AtomicBool>,
        control: Arc<MembershipTransactionControl>,
    ) -> Self {
        Self {
            active,
            control,
            release: true,
        }
    }

    pub(crate) fn finish(mut self) -> VmxResult<()> {
        self.release = false;
        let result = self.control.finish(&self.active);
        // The transaction has ended: the selection-input scope it opened closes
        // now, so a queued notification runs with no membership change open (ADR-0242).
        crate::selection_inputs::leave();
        result
    }
}

impl Drop for MembershipTransactionGuard {
    fn drop(&mut self) {
        if self.release {
            let _ = self.control.finish(&self.active);
            crate::selection_inputs::leave_from_drop();
        }
    }
}

pub(crate) fn begin_membership_transaction(
    active: &Arc<AtomicBool>,
    control: &Arc<MembershipTransactionControl>,
) -> VmxResult<MembershipTransactionGuard> {
    active
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| VmxError::OwnershipTransactionInProgress)?;
    control.begin();
    // The transaction is a selection-input scope (ADR-0242). Its finish closes it.
    crate::selection_inputs::enter();
    Ok(MembershipTransactionGuard {
        active: Arc::clone(active),
        control: Arc::clone(control),
        release: true,
    })
}

/// Sends a batch's outermost `Reset` for one container (ADR-0266). It runs
/// inside a membership transaction that this opens when none is open. When a
/// transaction is already open, the `Reset` is deferred until that transaction
/// ends, and this never waits for it (ADR-0187).
pub(crate) fn publish_in_membership_transaction(
    active: &Arc<AtomicBool>,
    control: &Arc<MembershipTransactionControl>,
    publication: DeferredPublication,
) {
    let mut publication = publication;
    loop {
        match begin_membership_transaction(active, control) {
            Ok(transaction) => {
                publication();
                // A batch returns nothing, so a deferred disposal's error that
                // this finish returns is dropped, as the guard's drop drops it.
                let _ = transaction.finish();
                return;
            }
            Err(_) => match control.defer_publication_while_active(active, publication) {
                None => return,
                // The transaction ended before the record: begin again.
                Some(returned) => publication = returned,
            },
        }
    }
}
