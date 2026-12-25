//! FormVm update queuing, publication and approval engine.
//!
//! Spec: `spec/20-form-vm.md` §5; ADR-0174, ADR-0176.

use crate::reactive::Natives;
use crate::sync_support::wait_for_owner;
use crate::wait_for_graph::{waits, Resource};
use crate::{
    catch_unwind, lock, thread, wait, Arc, AssertUnwindSafe, AtomicBool, BTreeMap, Condvar, Mutex,
    Ordering, ThreadId,
};

/// A `set_model` or revert queued in an approval's pre-publication window
/// (spec/20 §5.3, ADR-0174), or a refused call of another thread (spec/20
/// §5.5, ADR-0176). It replays as a new call.
pub(super) enum QueuedUpdate<M> {
    Assign(M),
    Revert,
    /// The revalidation of a validator registration whose wait was refused.
    /// The validator is already registered; only its revalidation waits.
    Revalidate,
    /// A `reset` that was queued or refused. It replays with the model it was
    /// called with, and prepares its snapshot again (spec/20 §5.6).
    Reset(M),
}

/// A form's publication state (spec/20 §5.3 and §5.5, ADR-0174, ADR-0176).
///
/// A *publication scope* is a span in which one thread, the publisher,
/// delivers form notifications while other threads' form calls wait. An
/// update holds one over its `errors_changed` send, and a settlement holds one
/// from settlement step 1 until its approval subscribers have run, or, when it
/// failed, until its eligibility change returns. Scopes nest on the
/// publisher's thread, and a call never waits for a scope its own thread
/// holds.
///
/// Each publisher keeps its own queue: the updates of its pre-publication
/// windows, and the updates of other threads whose wait for its scope would
/// have closed a wait-for cycle. Only that thread replays it, when its
/// outermost publication ends, so another thread's settlement never replays
/// it (#1160).
pub(super) struct Publications<M> {
    publishers: Vec<Publisher<M>>,
    /// Counts the threads waiting for a scope, so a closing scope with no
    /// waiter skips the wait-for graph.
    waiters: usize,
    /// Counts the [`Delivery`] spans in progress on any thread.
    pub(super) deliveries: usize,
    /// The threads whose update [`Delivery`] spans are still preparing, once
    /// per span.
    pub(super) preparing: Vec<ThreadId>,
    /// The deferred teardown of a disposed form. A `dispose()` leaves it here
    /// when its wait for a scope was refused, or when a delivery outside a
    /// scope was in progress. It runs when no publication and no delivery
    /// remains, on the thread that ends the last one (spec/20 §5.5).
    pub(super) teardown: Option<Teardown>,
}

/// The deferred §10 teardown of a `dispose()`.
pub(super) type Teardown = Box<dyn FnOnce() + Send>;

/// One thread's entry in [`Publications::publishers`].
pub(super) struct Publisher<M> {
    thread: ThreadId,
    /// The thread's open publications: approval windows, from the start of
    /// the post-persist commit until the settlement ends, and updates that
    /// opened a scope, until they return. The queue replays when it reaches
    /// zero (#1061).
    depth: usize,
    /// The thread's open publication scopes. While it is above zero, other
    /// threads' calls wait.
    scopes: usize,
    /// Whether the thread's innermost settlement is in its pre-publication
    /// window: from the start of the post-persist commit until `OnApproved`
    /// delivery starts. It is a flag, not a depth: each settlement saves the
    /// enclosing value, clears the flag before its subscribers run and
    /// restores it when it ends. A nested settlement's subscribers therefore
    /// edit at once, even when the settlement started in an outer
    /// settlement's notifications (#1160).
    pre_publishing: bool,
    /// The queued updates, in the order they joined.
    pub(super) queued: Vec<QueuedUpdate<M>>,
}

impl<M> Publications<M> {
    pub(super) fn entry(&mut self, thread: ThreadId) -> Option<&mut Publisher<M>> {
        self.publishers
            .iter_mut()
            .find(|entry| entry.thread == thread)
    }

    pub(super) fn pre_publishing(&self, thread: ThreadId) -> bool {
        self.publishers
            .iter()
            .any(|entry| entry.thread == thread && entry.pre_publishing)
    }

    pub(super) fn holds_scope(&self, thread: ThreadId) -> bool {
        self.publishers
            .iter()
            .any(|entry| entry.thread == thread && entry.scopes > 0)
    }

    /// Returns a thread other than `current` that holds a scope.
    pub(super) fn foreign_publisher(&self, current: ThreadId) -> Option<ThreadId> {
        self.publishers
            .iter()
            .find(|entry| entry.thread != current && entry.scopes > 0)
            .map(|entry| entry.thread)
    }

    fn waiters(&mut self) -> &mut usize {
        &mut self.waiters
    }
}

/// The shared publication state of a form and the condition its waiters
/// wait on.
pub(super) struct PublicationControl<M> {
    pub(super) state: Mutex<Publications<M>>,
    pub(super) closed: Condvar,
}

impl<M> PublicationControl<M> {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(Publications {
                publishers: Vec::new(),
                waiters: 0,
                deliveries: 0,
                preparing: Vec::new(),
                teardown: None,
            }),
            closed: Condvar::new(),
        }
    }

    /// The form's publication scopes, as one wait-for graph resource.
    fn resource(&self) -> Resource {
        Resource::FormPublication(std::ptr::from_ref(self) as usize)
    }

    /// Waits until `owner` no longer holds a scope, recording the wait in
    /// the wait-for graph (spec/20 §5.5, ADR-0176). Returns `false`, without
    /// waiting, when the wait would close a live wait-for cycle. Returns
    /// `true` at once when `owner` holds no scope or the form is disposed. A
    /// wake for any reason returns `true`, and the caller checks again.
    pub(super) fn wait_for_scope(&self, owner: ThreadId, disposed: &Mutex<bool>) -> bool {
        let state = lock(&self.state);
        // Disposal is checked under the state lock, which a disposal holds
        // while it marks the form and wakes the waiters, so no wake is lost.
        if !state.holds_scope(owner) || *lock(disposed) {
            return true;
        }
        let (_state, refused) = wait_for_owner(
            &self.state,
            &self.closed,
            state,
            Publications::waiters,
            self.resource(),
            owner,
        );
        !refused
    }

    /// Closes one of `thread`'s scopes. The last one removes the edges that
    /// name the thread before it wakes the waiters (ADR-0172 rule 3).
    fn close_scope(&self, thread: ThreadId) {
        let mut state = lock(&self.state);
        let Some(entry) = state.entry(thread) else {
            return;
        };
        entry.scopes -= 1;
        if entry.scopes > 0 {
            return;
        }
        if state.waiters > 0 {
            let holders = state
                .publishers
                .iter()
                .filter(|entry| entry.scopes > 0)
                .map(|entry| entry.thread)
                .collect::<Vec<_>>();
            waits().release_waiters(self.resource(), &holders);
        }
        drop(state);
        self.closed.notify_all();
    }
}

/// What a publication hands to its thread when it was the outermost one: the
/// queued updates to replay, and a deferred teardown to run after them.
pub(super) struct Finished<M> {
    pub(super) queued: Vec<QueuedUpdate<M>>,
    pub(super) teardown: Option<Teardown>,
}

/// One publication on this thread: an approval window, or an update that
/// opened a scope. It counts in [`Publisher::depth`] until it finishes, also
/// when a notification observer panics, and then restores the enclosing
/// settlement's pre-publication flag.
pub(super) struct Publication<M> {
    control: Arc<PublicationControl<M>>,
    thread: ThreadId,
    outer_pre_publishing: bool,
    scope_open: bool,
    finished: bool,
    /// The error map that the update committed, for an update scope whose
    /// errors changed. Its `error_map_changes` value is a copy of it.
    pub(super) errors: Option<BTreeMap<String, String>>,
}

impl<M> Publication<M> {
    /// Starts a publication on this thread. An approval window passes
    /// `Some(true)`, which opens its pre-publication window; an update passes
    /// `None`, which keeps the enclosing flag.
    pub(super) fn enter(
        control: &Arc<PublicationControl<M>>,
        pre_publishing: Option<bool>,
    ) -> Self {
        let thread = thread::current().id();
        let mut state = lock(&control.state);
        let outer_pre_publishing = if let Some(entry) = state.entry(thread) {
            entry.depth += 1;
            entry.pre_publishing
        } else {
            state.publishers.push(Publisher {
                thread,
                depth: 1,
                scopes: 0,
                pre_publishing: false,
                queued: Vec::new(),
            });
            false
        };
        if let Some(pre_publishing) = pre_publishing {
            if let Some(entry) = state.entry(thread) {
                entry.pre_publishing = pre_publishing;
            }
        }
        drop(state);
        Self {
            control: Arc::clone(control),
            thread,
            outer_pre_publishing,
            scope_open: false,
            finished: false,
            errors: None,
        }
    }

    /// Opens this publication's scope. The caller holds the update lock, and
    /// it checked under that lock that no other thread holds a scope, unless
    /// its wait was refused.
    pub(super) fn open_scope(&mut self) {
        if self.scope_open {
            return;
        }
        if let Some(entry) = lock(&self.control.state).entry(self.thread) {
            entry.scopes += 1;
            self.scope_open = true;
        }
    }

    pub(super) fn close_scope(&mut self) {
        if std::mem::take(&mut self.scope_open) {
            self.control.close_scope(self.thread);
        }
    }

    /// Ends the pre-publication window and keeps the publication open.
    pub(super) fn end_pre_publication(&self) {
        if let Some(entry) = lock(&self.control.state).entry(self.thread) {
            entry.pre_publishing = false;
        }
    }

    /// Ends this publication. Returns the thread's queue when it was the
    /// thread's outermost publication, and a deferred teardown when no
    /// publication and no [`Delivery`] remains on any thread.
    pub(super) fn finish(mut self) -> Finished<M> {
        self.finished = true;
        self.leave()
    }

    fn leave(&mut self) -> Finished<M> {
        self.close_scope();
        let mut state = lock(&self.control.state);
        let mut finished = Finished {
            queued: Vec::new(),
            teardown: None,
        };
        let Some(index) = state
            .publishers
            .iter()
            .position(|entry| entry.thread == self.thread)
        else {
            return finished;
        };
        let entry = &mut state.publishers[index];
        entry.pre_publishing = self.outer_pre_publishing;
        entry.depth -= 1;
        if entry.depth > 0 {
            return finished;
        }
        finished.queued = state.publishers.swap_remove(index).queued;
        if state.publishers.is_empty() && state.deliveries == 0 {
            finished.teardown = state.teardown.take();
        }
        finished
    }
}

impl<M> Drop for Publication<M> {
    fn drop(&mut self) {
        if !self.finished {
            // Only an unexpected unwind gets here. The thread's queue cannot
            // replay during it and is dropped; a deferred teardown still runs.
            let Finished { queued, teardown } = self.leave();
            drop(queued);
            if let Some(teardown) = teardown {
                let _ = catch_unwind(AssertUnwindSafe(teardown));
            }
        }
    }
}

/// A span in which a form call delivers notifications outside a publication
/// scope (spec/20 §5.5, ADR-0176 §2.2): an approval's admission notification,
/// an update or a validator registration from its admission until it
/// returns, or an `approve_errors` send. An update counts from its admission,
/// so a `dispose()` on another thread during its preparation defers the
/// teardown until it returns (spec/20 §5.4, ADR-0215).
///
/// Other threads' calls do not wait for it. A `dispose()` meanwhile marks the
/// form disposed at once, but its teardown waits until no delivery and no
/// publication remains, so no channel completes during a delivery. A
/// `dispose()` from a preparation callback on the preparing thread is the
/// exception: it tears down at once, as no notification is in progress. The
/// span that ends last hands the teardown to its thread. Dropping an unended
/// span during an unwind runs that teardown under an unwind guard.
pub(super) struct Delivery<M> {
    control: Arc<PublicationControl<M>>,
    /// The thread of an update span that is still preparing.
    preparing: Option<ThreadId>,
    ended: bool,
}

impl<M> Delivery<M> {
    /// Starts a delivery, unless the form is disposed. Disposal is checked
    /// under the state lock, which a disposal holds while it marks the form,
    /// so a disposal either sees this delivery or this call sees the mark.
    pub(super) fn begin(
        control: &Arc<PublicationControl<M>>,
        disposed: &Mutex<bool>,
    ) -> Option<Self> {
        Self::start(control, disposed, None)
    }

    /// Starts an update's span in its preparation, unless the form is
    /// disposed.
    pub(super) fn begin_preparation(
        control: &Arc<PublicationControl<M>>,
        disposed: &Mutex<bool>,
    ) -> Option<Self> {
        Self::start(control, disposed, Some(thread::current().id()))
    }

    fn start(
        control: &Arc<PublicationControl<M>>,
        disposed: &Mutex<bool>,
        preparing: Option<ThreadId>,
    ) -> Option<Self> {
        let mut state = lock(&control.state);
        if *lock(disposed) {
            return None;
        }
        state.deliveries += 1;
        state.preparing.extend(preparing);
        Some(Self {
            control: Arc::clone(control),
            preparing,
            ended: false,
        })
    }

    /// Ends the preparation of an update's span. The span then delivers.
    pub(super) fn prepared(&mut self) {
        if let Some(thread) = self.preparing.take() {
            Self::leave_preparation(&mut lock(&self.control.state), thread);
        }
    }

    fn leave_preparation(state: &mut Publications<M>, thread: ThreadId) {
        if let Some(index) = state.preparing.iter().position(|entry| *entry == thread) {
            state.preparing.swap_remove(index);
        }
    }

    /// Ends the delivery. Returns the deferred teardown for the caller to run
    /// when this was the last delivery and no publication remains.
    pub(super) fn end(mut self) -> Option<Teardown> {
        self.ended = true;
        self.release()
    }

    fn release(&mut self) -> Option<Teardown> {
        let mut state = lock(&self.control.state);
        if let Some(thread) = self.preparing.take() {
            Self::leave_preparation(&mut state, thread);
        }
        state.deliveries -= 1;
        if state.deliveries == 0 && state.publishers.is_empty() {
            state.teardown.take()
        } else {
            None
        }
    }
}

impl<M> Drop for Delivery<M> {
    fn drop(&mut self) {
        if !self.ended {
            if let Some(teardown) = self.release() {
                let _ = catch_unwind(AssertUnwindSafe(teardown));
            }
        }
    }
}

/// How a form call proceeds after its wait for other threads' publication
/// scopes (spec/20 §5.5), with the update lock held.
pub(super) struct Serialized<'a> {
    pub(super) guard: UpdateGuard<'a>,
    /// The publisher whose scope the call's refused wait named, when that
    /// wait would have closed a wait-for cycle.
    pub(super) refused_by: Option<ThreadId>,
}

/// Where a prepared update goes (spec/20 §5.3 and §5.5).
pub(super) enum Placement<M> {
    /// No queue takes it: the caller commits it.
    Commit(QueuedUpdate<M>),
    /// It joined a queue, or its preparation was stale.
    Done,
    /// The publisher that refused its wait ended its publications during the
    /// preparation, so the call runs again.
    Retry(QueuedUpdate<M>),
}

/// A panic payload kept to resume after the queued updates replay.
pub(super) type PanicPayload = Box<dyn std::any::Any + Send>;

/// The queued notifications of nested calls (spec/20 §5.4, ADR-0180).
///
/// A call is nested when it comes from a preparation callback of a
/// `set_model`, `revert` or validator registration, or from an
/// `errors_changed` subscriber that the outermost update on its thread
/// delivers. It sends nothing before it returns: it adds its notifications to
/// the queue of the outermost update, which sends them with no form lock held.
pub(super) struct NestedUpdates<M> {
    /// The threads that run update frames. Only the owning thread adds to,
    /// changes or removes its entry.
    pub(super) frames: Vec<Frames<M>>,
    /// The threads that send the error maps of their outermost update, each
    /// with the notifications that its `errors_changed` subscribers' calls
    /// queued. Only the owning thread adds to or takes from an entry.
    pub(super) error_deliveries: Vec<(ThreadId, Notices<M>)>,
}

/// One thread's update frames (spec/20 §5.4, ADR-0215). The entry exists
/// while at least one frame runs on the thread.
pub(super) struct Frames<M> {
    pub(super) thread: ThreadId,
    /// The frames that run on the thread, nested ones included.
    pub(super) depth: usize,
    /// The notifications that nested frames queued for the outermost one.
    pub(super) pending: Notices<M>,
    /// Counts the commits that the thread made. A preparation that saw it
    /// move was overtaken by a nested update, so it is stale.
    pub(super) commits: u64,
    /// Counts the updates that the thread queued, with the same effect.
    pub(super) queued: u64,
}

impl<M> NestedUpdates<M> {
    pub(super) fn new() -> Self {
        Self {
            frames: Vec::new(),
            error_deliveries: Vec::new(),
        }
    }

    /// The frames of `thread`, while one runs.
    pub(super) fn frames(&mut self, thread: ThreadId) -> Option<&mut Frames<M>> {
        self.frames.iter_mut().find(|entry| entry.thread == thread)
    }

    /// Starts a frame on `thread`.
    pub(super) fn enter(&mut self, thread: ThreadId) {
        if let Some(entry) = self.frames(thread) {
            entry.depth += 1;
        } else {
            self.frames.push(Frames {
                thread,
                depth: 1,
                pending: Notices::default(),
                commits: 0,
                queued: 0,
            });
        }
    }

    /// The queue that a nested call on `thread` adds its notifications to:
    /// the pending queue of its frames, else the queue of its
    /// `errors_changed` delivery. `None` when the call is not nested.
    pub(super) fn nested_queue(&mut self, thread: ThreadId) -> Option<&mut Notices<M>> {
        if let Some(index) = self.frames.iter().position(|entry| entry.thread == thread) {
            return Some(&mut self.frames[index].pending);
        }
        self.error_delivery(thread)
    }

    /// The queue of `thread`'s `errors_changed` delivery, when it makes one.
    pub(super) fn error_delivery(&mut self, thread: ThreadId) -> Option<&mut Notices<M>> {
        self.error_deliveries
            .iter_mut()
            .rev()
            .find(|(entry, _)| *entry == thread)
            .map(|(_, notices)| notices)
    }
}

/// Notifications that an update sends with no form lock held.
pub(super) struct Notices<M> {
    /// The update scopes of commits that changed the errors, in commit order.
    /// Each sends one `errors_changed` inside its scope (spec/20 §5.5).
    pub(super) errors: Vec<Publication<M>>,
    /// The other notifications, in the order the calls committed or were
    /// admitted.
    pub(super) after: Vec<Notice>,
    /// The admitted nested approvals, whose persisters start after the
    /// notifications (spec/20 §5.4 rule 4).
    pub(super) starts: Vec<(ApprovalFlight, M)>,
}

impl<M> Default for Notices<M> {
    fn default() -> Self {
        Self {
            errors: Vec::new(),
            after: Vec::new(),
            starts: Vec::new(),
        }
    }
}

impl<M> Notices<M> {
    pub(super) fn append(&mut self, other: Self) {
        self.errors.extend(other.errors);
        self.after.extend(other.after);
        self.starts.extend(other.starts);
    }

    /// Marks these notifications as queued by a nested call, so they are
    /// dropped once the form is disposed (spec/20 §5.4 rule 6).
    pub(super) fn nested(mut self) -> Self {
        for notice in &mut self.after {
            if let Notice::Reverted { nested } = notice {
                *nested = true;
            }
        }
        self
    }
}

/// A queued notification other than `errors_changed`. Every kind but
/// [`Notice::Reverted`] already sends nothing on a disposed form.
pub(super) enum Notice {
    /// The approve command's eligibility change of an update, when the update
    /// changed one of its gates.
    Eligibility(bool),
    /// The `"model"` hub message.
    Model,
    /// The [`FormRevertedMessage`] of a revert. A nested one is dropped once
    /// the form is disposed; the outermost update's own one is not.
    Reverted { nested: bool },
    /// The eligibility change of a nested approval's admission.
    Admission,
}

/// What an update's preparation and commit hand to [`FormVm::run_update`].
pub(super) struct Step<M> {
    /// The update's own notifications.
    pub(super) notices: Notices<M>,
    /// The update to run again, because the publisher that refused its wait
    /// ended its publications during the preparation.
    pub(super) retry: Option<QueuedUpdate<M>>,
    /// An uncommitted preparation, dropped after the update lock is released.
    pub(super) discarded: Option<PreparedUpdate<M>>,
}

impl<M> Default for Step<M> {
    fn default() -> Self {
        Self {
            notices: Notices::default(),
            retry: None,
            discarded: None,
        }
    }
}

/// The in-flight mark of the one admitted approval (spec/20 §5.3,
/// ADR-0143).
///
/// [`admit`](Self::admit) sets the mark only when it was clear. Dropping the
/// flight clears it, so every exit path clears it, including a panicking
/// persister, reset, or snapshotter.
pub(super) struct ApprovalFlight {
    in_flight: Arc<AtomicBool>,
    /// The form's reset count at admission. A reset that commits later
    /// supersedes this approval's post-persist commit (spec/20 §5.6).
    resets: u64,
    /// The form's native nodes: admission and settlement commit
    /// `is_approving` (R15.2).
    natives: Natives,
}

impl ApprovalFlight {
    pub(super) fn admit(
        in_flight: &Arc<AtomicBool>,
        resets: u64,
        natives: &Natives,
    ) -> Option<Self> {
        in_flight
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| {
                natives.commit(&[super::IS_APPROVING]);
                Self {
                    in_flight: Arc::clone(in_flight),
                    resets,
                    natives: natives.clone(),
                }
            })
    }

    /// The form's reset count when this approval was admitted.
    pub(super) fn admitted_resets(&self) -> u64 {
        self.resets
    }
}

impl Drop for ApprovalFlight {
    fn drop(&mut self) {
        self.in_flight.store(false, Ordering::SeqCst);
        self.natives.commit(&[super::IS_APPROVING]);
    }
}

/// Serializes a form's commits, approval admission and disposal (spec/20
/// §5.4, ADR-0144, ADR-0215).
///
/// No consumer callback runs while it is held, so another thread waits only
/// for a short commit. The lock is re-entrant, and [`UpdateGuard`] releases it
/// on every exit path, a panic included. Its state mutex is held only to
/// change the owner and depth.
pub(super) struct UpdateLock {
    owner: Mutex<UpdateOwner>,
    released: Condvar,
}

pub(super) struct UpdateOwner {
    thread: Option<ThreadId>,
    depth: usize,
}

impl UpdateLock {
    pub(super) fn new() -> Self {
        Self {
            owner: Mutex::new(UpdateOwner {
                thread: None,
                depth: 0,
            }),
            released: Condvar::new(),
        }
    }

    /// Reports whether this thread holds the lock.
    pub(super) fn is_held_by_current(&self) -> bool {
        lock(&self.owner).thread == Some(thread::current().id())
    }

    pub(super) fn acquire(&self) -> UpdateGuard<'_> {
        let current = thread::current().id();
        let mut owner = lock(&self.owner);
        while owner.thread.is_some_and(|thread| thread != current) {
            owner = wait(&self.released, owner);
        }
        owner.thread = Some(current);
        owner.depth += 1;
        UpdateGuard { lock: self }
    }
}

/// One acquisition of an [`UpdateLock`]; dropping it releases that level.
pub(super) struct UpdateGuard<'a> {
    lock: &'a UpdateLock,
}

impl Drop for UpdateGuard<'_> {
    fn drop(&mut self) {
        // Taken during an unwind, the state mutex is not poisoned on release.
        let mut owner = lock(&self.lock.owner);
        owner.depth -= 1;
        if owner.depth == 0 {
            owner.thread = None;
            drop(owner);
            self.lock.released.notify_all();
        }
    }
}

/// The next form state computed by a model update's preparation, before any
/// of it is committed (spec/20 §5.4, ADR-0144).
pub(super) struct PreparedUpdate<M> {
    pub(super) model: M,
    /// The snapshot that a reset installs with its model. `None` keeps the
    /// snapshot (spec/20 §5.6).
    pub(super) snapshot: Option<M>,
    pub(super) errors: BTreeMap<String, String>,
    /// Whether the update changes `is_valid`, or `is_dirty` in strict mode
    /// (spec/20 §5.2, ADR-0196).
    pub(super) approve_gate_changed: bool,
}

/// What a preparation read before its first callback (spec/20 §5.4,
/// ADR-0215).
#[derive(Clone, Copy)]
pub(super) struct Base {
    /// The form's commit generation.
    pub(super) generation: u64,
    /// The thread's own commit and queue counts (see [`Frames`]).
    pub(super) commits: u64,
    pub(super) queued: u64,
}

/// The validation errors, kept in step with the model they belong to (#770).
///
/// The model lives in the component's mutex, so a commit cannot replace both
/// under one lock without nesting the two mutexes. A user `Clone` runs under
/// the model mutex and may read the errors, so nesting them could deadlock.
/// A commit therefore stages the next errors with the model generation read
/// before it installs the model. Readers use the staged errors once the
/// generation has moved past that value, which is when they can see the new
/// model.
pub(super) struct ErrorState {
    pub(super) committed: BTreeMap<String, String>,
    pub(super) staged: Option<(u64, BTreeMap<String, String>)>,
}

impl ErrorState {
    pub(super) fn new() -> Self {
        Self {
            committed: BTreeMap::new(),
            staged: None,
        }
    }
}
