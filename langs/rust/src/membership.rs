//! Container membership transactions.
//!
//! Spec: `spec/06-composite-vm.md` §4 and `spec/07-group-vm.md`.

use super::{
    begin_parent_transfer, catch_unwind, compensate_auto_start, finish_with_first_error,
    resume_unwind, retain_first_error, retain_parent_transfer_commit, rollback_error, thread, Arc,
    AssertUnwindSafe, AtomicBool, ComponentCore, Condvar, ConstructionStatus, Dispatcher, HashSet,
    LateStarts, Mutex, Ordering, ParentHandle, ParentTransfer, StartAttempt, ThreadId, VmNode,
};
use crate::collections::{into_item, MemberList};
use crate::errors::{VmxError, VmxResult};
use crate::reactive::activate_added;
use crate::selection_inputs::membership_section;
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

// ── Attach bodies (spec/06 §4.2, spec/07 §3, ADR-0218) ──────────────────────
//
// `GroupVm` and `CompositeVm` attach children through the functions below. A
// composite passes its admission staging; a group passes `None`.

/// Admission staging of a composite attach (spec/06 §4.3 rule 2). The children
/// that one attach stages stay unselectable until it admits them. Both calls
/// run under the membership gate that attaches the child.
pub(crate) trait MemberStaging {
    /// Marks `id` attached but not admitted.
    fn stage(&mut self, id: usize);
    /// Clears the marks, on admission or on rollback.
    fn admit(&mut self);
}

/// The container state that an attach reads and writes, borrowed from the
/// container for one call.
pub(crate) struct AttachSite<'a, T: VmNode, D: Dispatcher> {
    pub(crate) core: &'a ComponentCore<D>,
    pub(crate) items: &'a MemberList<T>,
    pub(crate) owner: ParentHandle,
    pub(crate) gate: &'a Mutex<()>,
    pub(crate) late_starts: &'a LateStarts,
    pub(crate) auto_construct_on_add: &'a Mutex<bool>,
    pub(crate) transaction_active: &'a Arc<AtomicBool>,
    pub(crate) transaction_control: &'a Arc<MembershipTransactionControl>,
    pub(crate) dispose_requested: &'a AtomicBool,
    /// The container's own deferred-disposal test. The group and the composite
    /// use different ones.
    pub(crate) deferred_disposal: fn(&MembershipTransactionControl) -> bool,
}

impl<T: VmNode, D: Dispatcher> AttachSite<'_, T, D> {
    /// Requested or deferred disposal.
    fn disposal_pending(&self) -> bool {
        self.dispose_requested.load(Ordering::Acquire)
            || (self.deferred_disposal)(self.transaction_control)
    }

    /// Refuses a membership change after disposal (the disposal contract).
    fn refused(&self) -> bool {
        self.disposal_pending() || self.core.status() == ConstructionStatus::Disposed
    }

    /// Registers this add's start record for `item` in the current construct
    /// walk's scope, under the membership gate that attaches it, when the add
    /// will auto-start the child: auto-construct-on-add is on and the
    /// container is Constructing (spec/06 §5.1). Otherwise drops any record
    /// for `item` from that scope.
    fn attach_start(&self, item: &T) -> Option<StartAttempt> {
        let will_start = *lock(self.auto_construct_on_add)
            && self.core.status() == ConstructionStatus::Constructing;
        self.late_starts.attach(item.id(), will_start)
    }

    /// The add's auto-construct of `item`. With a start record, it constructs
    /// a Destructed child; the add marks the record done after it ends its
    /// membership transaction, which lets a construct walk waiting on it join
    /// the child (ADR-0218 rule 4). Without one, it constructs only for a
    /// Constructed container.
    fn auto_construct_attached(&self, start: Option<&mut StartAttempt>, item: &T) -> VmxResult<()> {
        if let Some(start) = start {
            return start.run(self.core, item);
        }
        let enabled = *lock(self.auto_construct_on_add);
        if self.core.auto_constructs_when_constructed(enabled) {
            item.construct()
        } else {
            Ok(())
        }
    }
}

/// Where a single attach places its child.
#[derive(Clone, Copy)]
pub(crate) enum Slot {
    /// Appends the child (add).
    Append,
    /// Inserts the child at the index, which may equal the count (insert).
    Insert(usize),
    /// Replaces the child at the index (replace).
    Replace(usize),
}

/// Where a single attach put its child, and the child it displaced.
pub(crate) struct Placement<T: VmNode> {
    pub(crate) index: usize,
    /// The child that a replacement took out of `index`.
    pub(crate) replaced: Option<Arc<T>>,
    /// The start record of an auto-constructed add (ADR-0218 rule 4).
    late_start: Option<StartAttempt>,
}

/// Places `item` as `stored` in its slot, under the membership gate that
/// attaches it, and registers its start record. A refusal rolls the transfer
/// back while the gate is still held, and a failed replacement rolls it back
/// after the gate is released.
fn place_locked<T: VmNode, D: Dispatcher>(
    site: &AttachSite<'_, T, D>,
    item: &T,
    stored: T,
    slot: Slot,
    transfer: &mut Option<ParentTransfer>,
    mut staging: Option<&mut (dyn MemberStaging + '_)>,
) -> VmxResult<Placement<T>> {
    let gate = membership_section(site.gate);
    let refused = match slot {
        Slot::Replace(_) => site.disposal_pending(),
        Slot::Append | Slot::Insert(_) => site.refused(),
    };
    if refused {
        if let Some(transfer) = transfer.take() {
            let _ = transfer.rollback();
        }
        return Err(VmxError::Disposed);
    }
    let index = match slot {
        Slot::Append => site.items.len(),
        Slot::Insert(index) => {
            if index > site.items.len() {
                if let Some(transfer) = transfer.take() {
                    let _ = transfer.rollback();
                }
                return Err(VmxError::InvalidArgument("index out of range".to_string()));
            }
            index
        }
        Slot::Replace(index) => index,
    };
    item.set_parent_handle(Some(site.owner.clone()));
    if let Slot::Replace(_) = slot {
        return match site.items.replace_handle(index, stored) {
            Ok(old) => {
                if let Some(staged) = staging.as_deref_mut() {
                    staged.stage(item.id());
                }
                Ok(Placement {
                    index,
                    replaced: Some(old),
                    late_start: site.attach_start(item),
                })
            }
            Err(error) => {
                item.set_parent_handle(None);
                drop(gate);
                if let Some(transfer) = transfer.take() {
                    let _ = transfer.rollback();
                }
                Err(error)
            }
        };
    }
    site.items.insert_silent(index, stored)?;
    if let Some(staged) = staging {
        // Attached but not admitted: not a member for selection yet
        // (spec/06 §4.3 rule 2).
        staged.stage(item.id());
    }
    Ok(Placement {
        index,
        replaced: None,
        late_start: site.attach_start(item),
    })
}

/// Attaches one child for an add, an insert or a replacement (spec/06 §4.2,
/// ADR-0218). It runs, in order: the membership transaction; the parent
/// transfer; the placement under the gate; the auto-construct and, when it
/// fails, the compensation; the transfer commit; the admission under the gate
/// when `staging` is set, then `admitted_locked`; and `publish`. It returns the
/// child that a replacement displaced, and `None` otherwise.
pub(crate) fn attach_child<T: VmNode, D: Dispatcher, R>(
    site: &AttachSite<'_, T, D>,
    item: &T,
    slot: Slot,
    mut staging: Option<&mut (dyn MemberStaging + '_)>,
    admitted_locked: impl FnOnce(&Placement<T>) -> R,
    publish: impl FnOnce(&Placement<T>, R) -> VmxResult<()>,
) -> VmxResult<Option<Arc<T>>> {
    let transaction =
        begin_membership_transaction(site.transaction_active, site.transaction_control)?;
    let mut transfer = begin_parent_transfer(item, &site.owner)?;
    let original_status = item.status();
    // The stored copy is made before the membership gate is taken (#1925).
    let stored = item.clone();
    let mut placed = place_locked(
        site,
        item,
        stored,
        slot,
        &mut transfer,
        staging.as_deref_mut(),
    )?;
    let admission = site
        .auto_construct_attached(placed.late_start.as_mut(), item)
        .and_then(|()| {
            if site.refused() {
                Err(VmxError::Disposed)
            } else {
                Ok(())
            }
        });
    if let Err(error) = admission {
        let gate = membership_section(site.gate);
        if let Some(start) = placed.late_start.as_mut() {
            start.forget();
        }
        match &placed.replaced {
            None => {
                if let Some(index) = site.items.position_where(|child| child.id() == item.id()) {
                    let _ = site.items.remove_at_handle(index);
                }
                if let Some(staged) = staging.as_deref_mut() {
                    staged.admit();
                }
                if item
                    .parent_handle()
                    .is_some_and(|parent| parent.same_owner(&site.owner))
                {
                    item.set_parent_handle(None);
                }
            }
            Some(old) => {
                if let Some(attached) = site
                    .items
                    .position_where(|candidate| candidate.id() == item.id())
                {
                    let _ = site
                        .items
                        .replace_handle(attached, into_item(Arc::clone(old)));
                    old.set_parent_handle(Some(site.owner.clone()));
                    item.set_parent_handle(None);
                }
                if let Some(staged) = staging.as_deref_mut() {
                    staged.admit();
                }
            }
        }
        // Destruct after releasing the gate: its messages can reach a
        // subscriber that disposes this container (#1066).
        drop(gate);
        let compensation_error = compensate_auto_start(item, original_status);
        if let Some(transfer) = transfer.take() {
            let _ = transfer.rollback();
        }
        // The start attempt ends after the transaction, so a walk waiting on it
        // resumes outside it (ADR-0218 rule 4).
        drop(transaction);
        drop(placed.late_start.take());
        return Err(rollback_error(error, compensation_error));
    }
    let mut commit_error = None;
    let mut commit_panic = None;
    if let Some(transfer) = transfer.take() {
        retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
    }
    let admitted = match staging {
        Some(staged) => {
            // Admitted: selectable from here on (spec/06 §4.3 rules 2 and 4).
            let _gate = membership_section(site.gate);
            staged.admit();
            admitted_locked(&placed)
        }
        None => admitted_locked(&placed),
    };
    retain_first_error(&mut commit_error, publish(&placed, admitted));
    retain_first_error(&mut commit_error, transaction.finish());
    // The start attempt ends after the transaction (ADR-0218 rule 4).
    drop(placed.late_start.take());
    if let Some(payload) = commit_panic {
        resume_unwind(payload);
    }
    // R4.2 (c): a child that an add, an insert, a replacement or a transfer
    // attaches to an activated container is activated.
    activate_added(site.core, item);
    match commit_error {
        Some(error) => Err(error),
        None => Ok(placed.replaced),
    }
}

/// Attaches a factory population (spec/06 §4.2, ADR-0218): the candidates
/// attach in one transaction, with their parent transfers, one lock section
/// that places them all, their constructions, and one compensation pass when a
/// step fails. `on_refused` runs with the candidates when the population is
/// refused before its first child construct, after the transaction ends
/// (spec/06 §6). `on_committed` runs after the admission and before the
/// publication.
pub(crate) fn attach_children<T: VmNode, D: Dispatcher>(
    site: &AttachSite<'_, T, D>,
    candidates: Vec<T>,
    mut staging: Option<&mut (dyn MemberStaging + '_)>,
    on_refused: impl FnOnce(&[T]),
    on_committed: impl FnOnce(),
) -> VmxResult<()> {
    let transaction =
        match begin_membership_transaction(site.transaction_active, site.transaction_control) {
            Ok(transaction) => transaction,
            Err(error) => {
                on_refused(&candidates);
                return Err(error);
            }
        };
    let mut identities = HashSet::with_capacity(candidates.len());
    if !candidates.iter().all(|child| identities.insert(child.id())) {
        drop(transaction);
        on_refused(&candidates);
        return Err(VmxError::DuplicateChild);
    }
    let mut transfers = Vec::with_capacity(candidates.len());
    let mut original_statuses = Vec::with_capacity(candidates.len());
    // The stored copies are made before the membership gate is taken (#1925).
    let copies = candidates.clone();
    let mut hooks_started = false;
    let result = (|| {
        for child in &candidates {
            let transfer = begin_parent_transfer(child, &site.owner)?;
            transfers.push(transfer);
            original_statuses.push(child.status());
        }
        {
            let _gate = membership_section(site.gate);
            if site.disposal_pending() {
                return Err(VmxError::Disposed);
            }
            for (child, copy) in candidates.iter().zip(copies) {
                child.set_parent_handle(Some(site.owner.clone()));
                site.items.insert_silent(site.items.len(), copy)?;
                if let Some(staged) = staging.as_deref_mut() {
                    staged.stage(child.id());
                }
            }
        }
        // Make the entire snapshot visible before any child hook runs, then
        // construct each child inside the population: a failing child rolls
        // the whole population back (spec/06 §4.2).
        hooks_started = true;
        for child in &candidates {
            if child.status() != ConstructionStatus::Constructed {
                child.construct()?;
            }
        }
        if site.refused() {
            return Err(VmxError::Disposed);
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut compensation_error = None;
        let gate = membership_section(site.gate);
        for child in candidates.iter().rev() {
            if let Some(index) = site.items.position_where(|item| item.id() == child.id()) {
                let _ = site.items.remove_at_handle(index);
            }
        }
        if let Some(staged) = staging.as_deref_mut() {
            staged.admit();
        }
        drop(gate);
        for (child, original_status) in candidates
            .iter()
            .zip(&original_statuses)
            .take(transfers.len())
            .rev()
        {
            // Detached first, so a deferred compensation finds no parent
            // (ADR-0218 rule 7).
            if child
                .parent_handle()
                .is_some_and(|parent| parent.same_owner(&site.owner))
            {
                child.set_parent_handle(None);
            }
            if let Some(error) = compensate_auto_start(child, *original_status) {
                compensation_error.get_or_insert(error);
            }
        }
        for transfer in transfers.into_iter().rev().flatten() {
            let _ = transfer.rollback();
        }
        let error = rollback_error(error, compensation_error);
        if !hooks_started {
            // The transaction ends before the refusal reads the owners.
            drop(transaction);
            on_refused(&candidates);
        }
        return Err(error);
    }

    let mut commit_error = None;
    let mut commit_panic = None;
    for transfer in transfers.into_iter().flatten() {
        retain_parent_transfer_commit(&mut commit_error, &mut commit_panic, transfer);
    }
    if let Some(staged) = staging {
        // Admitted after the old parents' detach commits (spec/06 §4.3 rule 2).
        let _gate = membership_section(site.gate);
        staged.admit();
    }
    on_committed();
    for child in &candidates {
        if let Some(index) = site
            .items
            .position_where(|candidate| candidate.id() == child.id())
        {
            site.items.publish_add(index);
        }
    }
    retain_first_error(&mut commit_error, transaction.finish());
    if let Some(payload) = commit_panic {
        resume_unwind(payload);
    }
    // R4.2 (c): the population of an activated container is activated. It
    // attaches after the container's construct activated it, so the cascade
    // did not reach it.
    for child in &candidates {
        activate_added(site.core, child);
    }
    finish_with_first_error(commit_error)
}
