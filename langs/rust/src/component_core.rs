//! The shared component lifecycle core.
//!
//! Spec: `spec/02-lifecycle.md` §2.4.

use std::borrow::Cow;

use super::{
    catch_unwind, resume_unwind, thread, Arc, AssertUnwindSafe, Condvar, HashSet, Mutex, Ordering,
    ThreadId, VecDeque, Weak,
};
#[cfg(test)]
use super::{HashMap, OnceLock};
use crate::child_walk::{
    construct_started, destruct_started, next_late_member, AwaitedChild, ChildObserver,
    ChildSettle, ChildStep, ChildWalkOutcome, LateStarts, LateWalk, StartRecord, WalkClaim,
    WalkEdge, WalkThen, NEXT_WALK_TOKEN, WAIT_ENDED_AT_ONCE, WAIT_PENDING, WAIT_REGISTERING,
    WALK_TARGETS,
};
use crate::errors::{
    finish_with_first_failure, retain_first_failure, run_disposal_cascade, DisposalCascade,
    FirstFailure, VmxError, VmxResult,
};
use crate::lifecycle::{
    invalid_transition, ConstructionStatus, LifecycleOperation, LifecycleSettleCallback,
};
#[cfg(test)]
use crate::messages::Subscription;
use crate::messages::{
    ConstructionStatusChangedMessage, Message, MessageHub, NullMessageHub, PropertyChangedMessage,
    PropertyChangedStream,
};
use crate::reactive::{
    activate_core, library_operation, native_tracking_enabled, CoreReactive, OperationKind,
    ReactionWindow, StartFailure,
};
use crate::services::{Dispatcher, LifecycleErrorStream, NullDispatcher};
use crate::sync_support::{lock, next_id, wait_for_owner};
use crate::tree::{
    begin_ownership_claim, closes_owner_cycle, member_owner_of, member_owners, walk_child_result,
    MemberCheck, MemberNode, MemberOwner, OwnerLink, ParentHandle, VmNode,
};
use crate::wait_for_graph::{waits, Resource};
use settlement::{EndTransition, ReconstructAdmission, ReconstructStage, TransitionEnd};
use std::sync::atomic::AtomicU8;

mod settlement;

type Hook = Arc<Mutex<dyn FnMut() -> VmxResult<()> + Send + 'static>>;
/// The status that a publication left, the one that it published, and the
/// transition generation that published it.
type StatusChange = (ConstructionStatus, ConstructionStatus, u64);

/// Work a construct or destruct runs after the hook succeeds, inside the
/// transition: a component's member walk (spec/02 §6.1, ADR-0203). For a
/// background component it runs on the background dispatcher.
pub(crate) type TransitionBody<D> = Box<dyn FnOnce(&ComponentCore<D>) -> VmxResult<()> + Send>;
type OwnedCleanup = Box<dyn FnOnce() + Send + 'static>;
/// Disposes one member registered through `ComponentVm::own_member`.
pub(crate) type MemberDisposal = Box<dyn FnOnce() -> VmxResult<()> + Send + 'static>;

/// Where a component's member disposal stands (spec/02 §7.1).
#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberPhase {
    /// No dispose has started: registrations are kept.
    Open,
    /// A dispose is disposing the members; any other dispose is a no-op.
    Running,
    /// The members are disposed: a registration disposes its member now.
    Done,
}
pub(crate) type ModelHint<M> = Arc<dyn Fn(&M) -> String + Send + Sync>;

#[derive(Clone)]
pub(crate) struct ComponentCore<D: Dispatcher = NullDispatcher> {
    inner: Arc<Mutex<ComponentCoreInner<D>>>,
    hook_ready: Arc<Condvar>,
}

/// A core reference that does not keep the core alive. A container's child
/// steps and settle callbacks hold one: the core stores the steps, and the
/// child stores the callback, so a strong reference would keep a container
/// waiting on a child that never settles alive after its last handle drops
/// (#750).
pub(crate) struct WeakComponentCore<D: Dispatcher = NullDispatcher> {
    inner: Weak<Mutex<ComponentCoreInner<D>>>,
    hook_ready: Arc<Condvar>,
}

impl<D: Dispatcher> Clone for WeakComponentCore<D> {
    fn clone(&self) -> Self {
        Self {
            inner: Weak::clone(&self.inner),
            hook_ready: Arc::clone(&self.hook_ready),
        }
    }
}

impl<D: Dispatcher> WeakComponentCore<D> {
    /// The core, while any strong reference keeps it alive.
    pub(crate) fn upgrade(&self) -> Option<ComponentCore<D>> {
        Some(ComponentCore {
            inner: self.inner.upgrade()?,
            hook_ready: Arc::clone(&self.hook_ready),
        })
    }
}

impl<D: Dispatcher> OwnerLink for WeakComponentCore<D> {
    fn up(&self) -> Option<(usize, Arc<dyn OwnerLink>)> {
        let core = self.upgrade()?;
        if let Some(parent) = core.parent_handle() {
            return Some((parent.id()?, Arc::new(parent)));
        }
        if let Some(parent) = core.hierarchy_parent() {
            return Some((parent.id(), Arc::new(parent.downgrade())));
        }
        member_owner_of(core.id())
    }

    fn member_disposed(&self, member_id: usize) {
        if let Some(core) = self.upgrade() {
            core.forget_member(member_id);
        }
    }
}

/// What a `member()` registration does once its checks passed (R11.4).
pub(crate) enum MemberAdmission {
    /// The owner's disposal started: the member is disposed at once.
    DisposeNow,
    /// The member is registered; a Constructed owner, or a Constructing one
    /// whose member walk is over, constructs it at once.
    Registered { construct_now: bool },
}

struct ComponentCoreInner<D: Dispatcher> {
    id: usize,
    /// Shared with every message the component sends, so a notification
    /// clones the `Arc` instead of copying the name (#2501).
    name: Arc<str>,
    hint: String,
    status: ConstructionStatus,
    transitioning: bool,
    transition_generation: u64,
    /// Set while the last transition publishes its settled status. Until the
    /// publication returned, this component starts no other transition.
    publishes_settled: bool,
    reconstruct: ReconstructStage,
    /// The thread that publishes the settled status or entered `reconstruct`.
    guard_owner: Option<ThreadId>,
    /// The end of the transition that publishes its settled status. The first
    /// call that waits for it makes it.
    ended: Option<Arc<TransitionEnd>>,
    parent: Option<ParentHandle>,
    legacy_parent_id: Option<usize>,
    hub: MessageHub,
    /// Private hub for the selection-input notification (ADR-0242). It is not
    /// the public hub, so it adds no `Message` variant.
    selection_inputs: MessageHub,
    property_changed: PropertyChangedStream,
    /// Local trigger fired after each published construction status (#1608).
    /// The built-in commands refresh from it instead of the hub, so they add no
    /// hub subscriber. It is disposed with `property_changed`.
    status_trigger: PropertyChangedStream,
    background_errors: LifecycleErrorStream,
    foreground: D,
    background: bool,
    on_construct: Option<Hook>,
    on_destruct: Option<Hook>,
    on_dispose: Option<Hook>,
    owned_cleanups: Vec<OwnedCleanup>,
    terminal_cleanups: Vec<OwnedCleanup>,
    disposal_complete: bool,
    /// Set once this core reported its `Disposed` publication to its owner,
    /// so the owner's dispose clear runs once (spec/06 §4.3 rule 9).
    disposal_reported: bool,
    active_hook_owner: Option<ThreadId>,
    /// Threads blocked in a recorded wait for the active hook.
    hook_waiters: usize,
    deferred_core_disposal: bool,
    /// Set once a container's or a leaf-with-members' disposal starts: no
    /// construct or destruct is admitted after it, and no status other than
    /// `Disposed` commits (LIFE-015, LIFE-021, spec/02 §7.2).
    hook_admission_closed: bool,
    /// Set for a disposal that the drain of the reactive graph runs: a hook
    /// on another thread ends it, as after a refused wait for the hook.
    hook_ends_disposal: bool,
    /// A container's child cascade that waits for a hook admitted on another
    /// thread; the thread that finishes the disposal runs it (LIFE-015).
    disposal_cascade: Option<DisposalCascade>,
    selected: bool,
    expanded: bool,
    child_settle: Option<ChildSettle>,
    settle_waiters: Vec<LifecycleSettleCallback>,
    /// Members disposed before this component, in registration order.
    members: Vec<(usize, MemberDisposal)>,
    member_phase: MemberPhase,
    /// The registered reactive state, the activation and the disposal start
    /// of this component (R3, R4, R13.3 step 1).
    reactive: CoreReactive,
}

impl<D: Dispatcher> Drop for ComponentCoreInner<D> {
    /// The members of an owner that is dropped without `dispose()` have no
    /// owner any more.
    fn drop(&mut self) {
        if self.members.is_empty() {
            return;
        }
        let mut owners = lock(member_owners());
        for (member_id, _) in &self.members {
            if owners
                .get(member_id)
                .is_some_and(|owner| owner.owner_id == self.id)
            {
                owners.remove(member_id);
            }
        }
    }
}

impl<D: Dispatcher> ComponentCoreInner<D> {
    fn hook_waiters(&mut self) -> &mut usize {
        &mut self.hook_waiters
    }

    /// The error of a construct, destruct or reconstruct once disposal has
    /// started: the inline cascade closed hook admission, or the core is
    /// `Disposed` (spec/02 §7.2, LIFE-021).
    fn refusal_after_disposal(&self, operation: &'static str) -> Option<VmxError> {
        (self.hook_admission_closed || self.status == ConstructionStatus::Disposed)
            .then(|| invalid_transition(ConstructionStatus::Disposed, operation))
    }

    /// Starts a transition: bumps the generation, marks the core
    /// transitioning and sets `transient`. Returns the new generation.
    fn begin_transition(&mut self, transient: ConstructionStatus) -> u64 {
        self.reconstruct = match (self.reconstruct, transient) {
            (ReconstructStage::Admitted, ConstructionStatus::Destructing) => {
                ReconstructStage::Destructing
            }
            _ => ReconstructStage::None,
        };
        self.transition_generation = self.transition_generation.wrapping_add(1);
        self.transitioning = true;
        self.status = transient;
        self.reactive.start_transition();
        self.transition_generation
    }
}

/// Admits `reconstruct` from `status` with the error the lifecycle core
/// returns: `InvalidLifecycleTransition` naming `status` and `reconstruct`
/// from every status but `Constructed` (spec/02 §2.1, LIFE-008, ADR-0203).
pub(crate) fn reconstruct_admission(status: ConstructionStatus) -> VmxResult<()> {
    match status {
        ConstructionStatus::Constructed => Ok(()),
        other => Err(invalid_transition(other, "reconstruct")),
    }
}

/// The status an illegal call names: a sealed construct whose `Constructed`
/// publication has not started yet is still `Constructing` to every observer
/// (spec/06 §5.1).
fn observed_status<D: Dispatcher>(inner: &ComponentCoreInner<D>) -> ConstructionStatus {
    if inner.transitioning && inner.status == ConstructionStatus::Constructed {
        ConstructionStatus::Constructing
    } else {
        inner.status
    }
}

/// The native nodes that a change from `before` to `after` commits (R15.2).
fn status_nodes(before: ConstructionStatus, after: ConstructionStatus) -> &'static [&'static str] {
    let constructed = ConstructionStatus::Constructed;
    if before == after {
        &[]
    } else if (before == constructed) == (after == constructed) {
        &["status"]
    } else {
        &["status", "is_constructed"]
    }
}

fn run_settle_waiters(waiters: Vec<LifecycleSettleCallback>) {
    for waiter in waiters {
        let _ = catch_unwind(AssertUnwindSafe(waiter));
    }
}

/// Releases a component's settle waiters when dropped, so a transition body
/// that unwinds from a panicking hook still runs them; otherwise a container
/// waiting on the component stays transient (#738).
struct ReleaseSettleWaiters<'a, D: Dispatcher>(&'a ComponentCore<D>);

impl<D: Dispatcher> Drop for ReleaseSettleWaiters<'_, D> {
    fn drop(&mut self) {
        self.0.release_settle_waiters();
    }
}

impl<D: Dispatcher> ComponentCore<D> {
    /// A core for a view-model of type `class` (the class in the labels of its
    /// reactive nodes).
    pub(crate) fn new(
        class: &'static str,
        name: impl Into<String>,
        hub: MessageHub,
        dispatcher: D,
    ) -> Self {
        let name: String = name.into();
        Self {
            inner: Arc::new(Mutex::new(ComponentCoreInner {
                id: next_id(),
                name: Arc::from(name),
                hint: String::new(),
                status: ConstructionStatus::Destructed,
                transitioning: false,
                transition_generation: 0,
                publishes_settled: false,
                reconstruct: ReconstructStage::None,
                guard_owner: None,
                ended: None,
                parent: None,
                legacy_parent_id: None,
                hub,
                selection_inputs: MessageHub::new(),
                property_changed: PropertyChangedStream::default(),
                status_trigger: PropertyChangedStream::default(),
                background_errors: LifecycleErrorStream::new(),
                foreground: dispatcher,
                background: false,
                on_construct: None,
                on_destruct: None,
                on_dispose: None,
                owned_cleanups: Vec::new(),
                terminal_cleanups: Vec::new(),
                disposal_complete: false,
                disposal_reported: false,
                active_hook_owner: None,
                hook_waiters: 0,
                deferred_core_disposal: false,
                hook_admission_closed: false,
                hook_ends_disposal: false,
                disposal_cascade: None,
                selected: false,
                expanded: false,
                child_settle: None,
                settle_waiters: Vec::new(),
                members: Vec::new(),
                member_phase: MemberPhase::Open,
                reactive: CoreReactive::new(class),
            })),
            hook_ready: Arc::new(Condvar::new()),
        }
    }

    pub(crate) fn id(&self) -> usize {
        lock(&self.inner).id
    }

    /// The identity of this core, without its lock: the graph marks its own
    /// announcements of the view-model with it (R9.8).
    pub(crate) fn identity(&self) -> usize {
        Arc::as_ptr(&self.inner) as *const () as usize
    }

    /// Identifies this core's hook lease in the wait-for graph.
    fn hook_resource(&self) -> Resource {
        Resource::Hook(Arc::as_ptr(&self.inner) as *const () as usize)
    }

    /// Wakes the threads that wait for this core's hook. A hook thread calls
    /// it after it clears `active_hook_owner`: the edges that name a released
    /// owner are removed first, so a woken waiter's stale edge cannot close a
    /// cycle (spec/02 §2.4, spec/03 §4.1 rule 4).
    fn release_hook_waiters(&self, inner: &mut ComponentCoreInner<D>) {
        if inner.hook_waiters > 0 {
            waits().release_waiters(self.hook_resource(), inner.active_hook_owner.as_slice());
        }
        self.hook_ready.notify_all();
    }

    /// A reference to this core that does not keep it alive.
    pub(crate) fn downgrade(&self) -> WeakComponentCore<D> {
        WeakComponentCore {
            inner: Arc::downgrade(&self.inner),
            hook_ready: Arc::clone(&self.hook_ready),
        }
    }

    /// A child step that runs `step` on this core, holding the core weakly
    /// while queued (#750). Once the core is gone or disposed, the step does
    /// nothing. So a disposed container's walk starts no further child and
    /// does not run its `then` (LIFE-015).
    fn weak_step<F>(&self, step: F) -> ChildStep
    where
        F: FnOnce(&Self) -> VmxResult<()> + Send + 'static,
    {
        let core = self.downgrade();
        Box::new(move || {
            core.upgrade().map_or(Ok(()), |core| {
                if core.status() == ConstructionStatus::Disposed {
                    return Ok(());
                }
                step(&core)
            })
        })
    }

    pub(crate) fn name(&self) -> String {
        (*lock(&self.inner).name).to_owned()
    }

    pub(crate) fn hint(&self) -> String {
        lock(&self.inner).hint.clone()
    }

    pub(crate) fn set_hint(&self, hint: String) {
        lock(&self.inner).hint = hint;
    }

    pub(crate) fn set_background(&self, background: bool) {
        lock(&self.inner).background = background;
    }

    /// The status, a native node (R15.1): a read inside a frame is tracked.
    pub(crate) fn status(&self) -> ConstructionStatus {
        crate::reactive::track_native(self, "status");
        self.peek_status()
    }

    /// The status, read untracked: for the graph and `is_constructed`.
    pub(crate) fn peek_status(&self) -> ConstructionStatus {
        lock(&self.inner).status
    }

    /// Whether the status is `Constructed`, a native node of its own
    /// (R15.1): a read inside a frame records it, not `status`, so a change
    /// that keeps it changes nothing for its readers.
    pub(crate) fn is_constructed(&self) -> bool {
        crate::reactive::track_native(self, "is_constructed");
        self.peek_status() == ConstructionStatus::Constructed
    }

    /// Whether a sealed construct walk already flipped the state to
    /// Constructed and its publication has not started yet (spec/06 §5.1).
    /// Only a container's seal produces this state; the publication clears it
    /// as it starts, before any subscriber sees Constructed.
    pub(crate) fn publication_pending(&self) -> bool {
        let inner = lock(&self.inner);
        inner.status == ConstructionStatus::Constructed && inner.transitioning
    }

    /// Whether `reconstruct` is admitted now: Constructed, and not a sealed
    /// construct still publishing.
    pub(crate) fn can_reconstruct(&self) -> bool {
        let inner = lock(&self.inner);
        inner.status == ConstructionStatus::Constructed && !inner.transitioning
    }

    pub(crate) fn background_errors(&self) -> LifecycleErrorStream {
        lock(&self.inner).background_errors.clone()
    }

    pub(crate) fn set_hook(&self, operation: LifecycleOperation, hook: Hook) {
        // A hook set after disposal completes is dropped after the lock is
        // released (ADR-0289): its captures may run `Drop` code.
        let rejected = {
            let mut inner = lock(&self.inner);
            if inner.disposal_complete {
                Some(hook)
            } else {
                match operation {
                    LifecycleOperation::Construct => inner.on_construct = Some(hook),
                    LifecycleOperation::Destruct => inner.on_destruct = Some(hook),
                    LifecycleOperation::Dispose => inner.on_dispose = Some(hook),
                }
                None
            }
        };
        drop(rejected);
    }

    pub(crate) fn transition(&self, operation: LifecycleOperation) -> VmxResult<()> {
        crate::reactive::lifecycle(operation.name(), || {
            if operation != LifecycleOperation::Dispose && lock(&self.inner).background {
                return self.transition_background(operation, None);
            }
            self.transition_with(operation, || Ok(()))
        })
    }

    /// Runs a construct or destruct with `body` after the hook, where the
    /// hook runs: on the background dispatcher for a background component,
    /// otherwise on the calling thread (spec/02 §6.1, spec/11 §4, ADR-0203).
    /// A rejected transition runs nothing.
    pub(crate) fn transition_with_walk(
        &self,
        operation: LifecycleOperation,
        body: TransitionBody<D>,
    ) -> VmxResult<()> {
        crate::reactive::lifecycle(operation.name(), || {
            if operation != LifecycleOperation::Dispose && lock(&self.inner).background {
                return self.transition_background(operation, Some(body));
            }
            let _release = ReleaseSettleWaiters(self);
            self.transition_with_body(operation, || Ok(()), || Ok(()), Some(body))
        })
    }

    pub(crate) fn reconstruct(&self) -> VmxResult<()> {
        crate::reactive::lifecycle("reconstruct", || {
            if crate::reactive::members_registered()
                && self.with_reactive(|reactive| reactive.has_members())
            {
                // R13.1, R13.2: both phases walk the members, as a
                // reconstruct with walks does (spec/02 §6.1).
                let admission = self.admit_reconstruct()?;
                self.transition_with(LifecycleOperation::Destruct, || Ok(()))?;
                return self.construct_after_destruct(admission, |core| {
                    core.transition_with(LifecycleOperation::Construct, || Ok(()))
                });
            }
            let _release = ReleaseSettleWaiters(self);
            self.reconstruct_sync()
        })
    }

    /// Admits `reconstruct` as [`reconstruct_admission`] does, after the
    /// refusal of the inline dispose cascade: once that cascade has started,
    /// the call fails as from `Disposed` whatever `Status` reads (spec/02
    /// §7.2). It waits for the end of an earlier transition as
    /// [`Self::admit`] does. No other lifecycle call starts until the returned
    /// admission is dropped or its destruct phase failed.
    pub(crate) fn admit_reconstruct(&self) -> VmxResult<ReconstructAdmission<D>> {
        let mut may_wait = true;
        loop {
            let (ended, owner) = {
                let mut inner = lock(&self.inner);
                let awaited = may_wait.then(|| inner.end_to_await()).flatten();
                match awaited {
                    Some(awaited) => awaited,
                    None => {
                        if let Some(error) = inner.refusal_after_disposal("reconstruct") {
                            return Err(error);
                        }
                        if inner.transition_in_flight() {
                            return Err(invalid_transition(observed_status(&inner), "reconstruct"));
                        }
                        reconstruct_admission(inner.status)?;
                        inner.enter(ReconstructStage::Admitted);
                        return Ok(ReconstructAdmission::new(self));
                    }
                }
            };
            may_wait = ended.wait(owner);
        }
    }

    /// Publishes the transient status of the lifecycle call that `start`
    /// admits. A transition holds the guard while it publishes its settled
    /// status. With `may_wait`, another thread's call waits until that
    /// transition ended, and the state it then finds decides it (spec/02
    /// §2.4). The thread that delivers the publication never waits, nor does a
    /// call whose wait would close a wait-for cycle: `start` refuses those.
    fn admit<R>(
        &self,
        hub: &MessageHub,
        mut may_wait: bool,
        mut start: impl FnMut(&mut ComponentCoreInner<D>) -> (VmxResult<Option<R>>, Option<Message>),
    ) -> VmxResult<Option<R>> {
        loop {
            let mut awaited = None;
            let started = self.send_status(hub, || {
                let mut inner = lock(&self.inner);
                awaited = may_wait.then(|| inner.end_to_await()).flatten();
                if awaited.is_some() {
                    return (Ok(None), None);
                }
                start(&mut inner)
            });
            // Neither the hub's lock nor the core's is held here.
            let Some((ended, owner)) = awaited else {
                return started;
            };
            may_wait = ended.wait(owner);
        }
    }

    fn run_sync_hook(&self, hook: Option<Hook>) -> thread::Result<VmxResult<()>> {
        self.run_admitted(|| hook.map(|hook| (lock(&hook))()).unwrap_or(Ok(())))
    }

    /// Runs `work` inside the hook admission that this thread holds, then
    /// ends the admission and finishes a disposal that `work` deferred.
    fn run_admitted(&self, work: impl FnOnce() -> VmxResult<()>) -> thread::Result<VmxResult<()>> {
        let execution = catch_unwind(AssertUnwindSafe(work));
        let deferred = {
            let mut inner = lock(&self.inner);
            if inner.active_hook_owner == Some(thread::current().id()) {
                inner.active_hook_owner = None;
            }
            let deferred = inner.deferred_core_disposal;
            inner.deferred_core_disposal = false;
            self.release_hook_waiters(&mut inner);
            deferred
        };
        if !deferred {
            return execution;
        }
        let disposal = self.finish_deferred_core_disposal();
        match execution {
            Ok(Ok(())) => Ok(disposal),
            other => other,
        }
    }

    /// Publishes one hub `ConstructionStatusChanged` prepared by `prepare`,
    /// then — when a status message was produced — the VM-local `status` and
    /// `is_constructed` notifications (spec/01 §1, spec/02 §6). Computed
    /// lifecycle properties raise only the local notification, never a hub
    /// `PropertyChanged`.
    ///
    /// With native tracking on it is a library publication (R9.8, R15.2): the
    /// producer flush runs before `prepare` assigns the status, `status` and,
    /// when it changes, `is_constructed` commit right after the assignment
    /// under the same hub lock, and the transition settles when the
    /// publication returns.
    ///
    /// The reactive steps of the sequences hang on it too (R13.2): before a
    /// Destructing delivery the reactions pause, and after the delivery and
    /// its drain `after_status_delivery` stops, restarts or removes them.
    ///
    /// A settled status ends its transition when the publication returned
    /// (spec/02 §2.4). The guard clears before those reactive steps, so a
    /// reaction that starts again can start the next transition.
    ///
    /// The flush, the assignment and the publication are one hold of the
    /// reactive drain gate. After a refused wait for it the status is assigned
    /// now, and its messages go behind the queued announcements (R18.8).
    fn send_status<R, F>(&self, hub: &MessageHub, prepare: F) -> R
    where
        F: FnOnce() -> (R, Option<Message>),
    {
        let end = EndTransition::new(self);
        if !native_tracking_enabled() {
            return self.send_status_now(hub, prepare, false, &end).0;
        }
        let deferred = crate::reactive::defers_send(self);
        let (result, transition) = library_operation(OperationKind::Publication, || {
            if deferred {
                return self.defer_status(hub, prepare, &end);
            }
            crate::reactive::flush(self);
            self.send_status_now(hub, prepare, true, &end)
        });
        end.clear_guard();
        // A newer transition that started since runs its own steps.
        if let Some((before, after, generation)) = transition {
            if lock(&self.inner).transition_generation == generation {
                crate::reactive::after_status_delivery(self, before, after);
            }
        }
        result
    }

    /// The publication of [`Self::send_status`]. With `commit` it also
    /// returns the status change that it published.
    fn send_status_now<R, F>(
        &self,
        hub: &MessageHub,
        prepare: F,
        commit: bool,
        end: &EndTransition<'_, D>,
    ) -> (R, Option<StatusChange>)
    where
        F: FnOnce() -> (R, Option<Message>),
    {
        let mut published = false;
        let mut transition = None;
        let result = hub.send_prepared(|| {
            let (result, message, change) = self.assign_status(prepare, commit, end);
            published = message.is_some();
            transition = change;
            (result, message)
        });
        if published {
            self.raise_status_properties();
            self.status_trigger().notify("status");
        }
        (result, transition)
    }

    /// Runs `prepare`, which assigns a status, and with `commit` commits its
    /// nodes and returns the change.
    fn assign_status<R, F>(
        &self,
        prepare: F,
        commit: bool,
        end: &EndTransition<'_, D>,
    ) -> (R, Option<Message>, Option<StatusChange>)
    where
        F: FnOnce() -> (R, Option<Message>),
    {
        let before = commit.then(|| self.peek_status());
        let (result, message) = prepare();
        let Some(Message::ConstructionStatusChanged(changed)) = &message else {
            return (result, message, None);
        };
        end.committed(changed.status);
        let change = before.map(|before| {
            // A container's commit step committed the change already.
            crate::reactive::commit_native(self, status_nodes(before, changed.status));
            // R13.2 step 2: the publication itself runs no effect.
            if changed.status == ConstructionStatus::Destructing {
                crate::reactive::pause_reactions(self);
            }
            let generation = lock(&self.inner).transition_generation;
            (before, changed.status, generation)
        });
        (result, message, change)
    }

    /// [`Self::send_status_now`] on a thread whose wait for the reactive drain
    /// gate was refused while announcements of this view-model are queued.
    fn defer_status<R, F>(
        &self,
        hub: &MessageHub,
        prepare: F,
        end: &EndTransition<'_, D>,
    ) -> (R, Option<StatusChange>)
    where
        F: FnOnce() -> (R, Option<Message>),
    {
        let (result, message, change) = self.assign_status(prepare, true, end);
        if let Some(message) = message {
            let (core, hub) = (self.clone(), hub.clone());
            crate::reactive::send_in_order(self, move || {
                // A settle requested before can have queued more.
                crate::reactive::flush(&core);
                library_operation(OperationKind::Publication, || {
                    hub.send(message);
                    core.raise_status_properties();
                    core.status_trigger().notify("status");
                });
            });
        }
        (result, change)
    }

    fn raise_status_properties(&self) {
        // R9.8: the local-only raise is a send outside the graph.
        crate::reactive::flush(self);
        let local = lock(&self.inner).property_changed.clone();
        if !local.begin_notification() {
            return;
        }
        local.send_admitted("status");
        local.send_admitted("is_constructed");
        local.end_notification();
    }

    #[allow(clippy::too_many_arguments)]
    fn publish_reconstruct_status(
        &self,
        hub: &MessageHub,
        sender_id: usize,
        sender_name: &str,
        generation: u64,
        status: ConstructionStatus,
        transitioning: bool,
        claim_hook: bool,
    ) -> bool {
        self.send_status(hub, || {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
            {
                return (false, None);
            }
            if inner.hook_admission_closed {
                // The inline dispose cascade has started: neither phase
                // commits, and no construct hook is claimed (spec/02 §7.2).
                inner.transitioning = false;
                return (false, None);
            }
            if transitioning {
                inner.status = status;
            } else {
                inner.settle(status);
            }
            if claim_hook {
                inner.active_hook_owner = Some(thread::current().id());
                // A hook-only reconstruct walks no member: one that its
                // construct hook registers is constructed at once (R11.4).
                inner.reactive.end_member_walk();
            }
            (
                true,
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id,
                        sender_name: sender_name.into(),
                        status,
                    },
                )),
            )
        })
    }

    fn reconstruct_sync(&self) -> VmxResult<()> {
        let hub = lock(&self.inner).hub.clone();
        let started = self.admit(&hub, true, |inner| {
            // The inline dispose cascade refuses the call first (spec/02 §7.2).
            if let Some(error) = inner.refusal_after_disposal("reconstruct") {
                return (Err(error), None);
            }
            if inner.transition_in_flight() || inner.status != ConstructionStatus::Constructed {
                return (
                    Err(invalid_transition(observed_status(inner), "reconstruct")),
                    None,
                );
            }
            let generation = inner.begin_transition(ConstructionStatus::Destructing);
            inner.active_hook_owner = Some(thread::current().id());
            (
                Ok(Some((
                    inner.id,
                    inner.name.clone(),
                    inner.on_destruct.clone(),
                    inner.on_construct.clone(),
                    generation,
                ))),
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id: inner.id,
                        sender_name: inner.name.clone(),
                        status: ConstructionStatus::Destructing,
                    },
                )),
            )
        })?;
        let Some((sender_id, sender_name, destruct_hook, construct_hook, generation)) = started
        else {
            return Ok(());
        };

        // R13.2 step 3: a cleanup that disposed this view-model ends the
        // destruct; the admission still finishes that disposal.
        let destruct_hook = destruct_hook.filter(|_| !self.ended_by_teardown(generation));
        match self.run_sync_hook(destruct_hook) {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                self.publish_reconstruct_status(
                    &hub,
                    sender_id,
                    &sender_name,
                    generation,
                    ConstructionStatus::Constructed,
                    false,
                    false,
                );
                return Err(error);
            }
            Err(payload) => {
                self.publish_reconstruct_status(
                    &hub,
                    sender_id,
                    &sender_name,
                    generation,
                    ConstructionStatus::Constructed,
                    false,
                    false,
                );
                resume_unwind(payload);
            }
        }
        if crate::reactive::members_registered()
            && self.with_reactive(|reactive| reactive.has_members())
        {
            // R11.4, R13.1: the destruct hook registered a member, so the
            // construct phase walks the members, as a construct does.
            lock(&self.inner).reconstruct = ReconstructStage::Destructing;
            let admission = ReconstructAdmission::new(self);
            if !self.publish_reconstruct_status(
                &hub,
                sender_id,
                &sender_name,
                generation,
                ConstructionStatus::Destructed,
                false,
                false,
            ) {
                return Ok(());
            }
            return admission.resume(self, |core| {
                core.transition_with(LifecycleOperation::Construct, || Ok(()))
            });
        }
        if !self.publish_reconstruct_status(
            &hub,
            sender_id,
            &sender_name,
            generation,
            ConstructionStatus::Destructed,
            true,
            false,
        ) || !self.publish_reconstruct_status(
            &hub,
            sender_id,
            &sender_name,
            generation,
            ConstructionStatus::Constructing,
            true,
            true,
        ) {
            return Ok(());
        }

        match self.run_sync_hook(construct_hook) {
            Ok(Ok(())) => {
                // R13.1 step 5: the reactions start before Constructed is
                // published; a failing start rolls the construct back.
                let started = self.start_reactions(generation);
                let settled = if started.is_ok() {
                    ConstructionStatus::Constructed
                } else {
                    ConstructionStatus::Destructed
                };
                self.publish_reconstruct_status(
                    &hub,
                    sender_id,
                    &sender_name,
                    generation,
                    settled,
                    false,
                    false,
                );
                started.or_else(StartFailure::into_result)
            }
            Ok(Err(error)) => {
                self.publish_reconstruct_status(
                    &hub,
                    sender_id,
                    &sender_name,
                    generation,
                    ConstructionStatus::Destructed,
                    false,
                    false,
                );
                Err(error)
            }
            Err(payload) => {
                self.publish_reconstruct_status(
                    &hub,
                    sender_id,
                    &sender_name,
                    generation,
                    ConstructionStatus::Destructed,
                    false,
                    false,
                );
                resume_unwind(payload);
            }
        }
    }

    fn run_background_hook(
        &self,
        operation: LifecycleOperation,
        hook: Option<Hook>,
        body: Option<TransitionBody<D>>,
        generation: u64,
        members: bool,
    ) -> Option<VmxResult<()>> {
        {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
            {
                return None;
            }
            if inner.hook_admission_closed {
                // No hook is admitted once the inline dispose cascade has
                // started (spec/02 §7.2).
                inner.transitioning = false;
                return None;
            }
            inner.active_hook_owner = Some(thread::current().id());
        }
        // The body (a member walk) runs after the hook inside the same hook
        // admission, as in the foreground transition (LIFE-015).
        let execution = catch_unwind(AssertUnwindSafe(|| {
            if operation == LifecycleOperation::Construct {
                // R4.2 (a): Constructing is published, the hook has not run.
                activate_core(self);
            }
            if members {
                // R13.2 steps 4 and 5: the members, then the hook and the
                // body, once the members settled.
                return self.destruct_members_then_hook(generation, hook, body, true);
            }
            hook.map(|hook| (lock(&hook))())
                .unwrap_or(Ok(()))
                .and_then(|()| self.run_body(generation, body))
                .and_then(|()| {
                    if operation == LifecycleOperation::Construct {
                        self.construct_members(generation)
                    } else {
                        Ok(())
                    }
                })
        }));
        let deferred = {
            let mut inner = lock(&self.inner);
            self.end_skipped_member_walk(&mut inner, operation, generation);
            if inner.active_hook_owner == Some(thread::current().id()) {
                inner.active_hook_owner = None;
            }
            let deferred = inner.deferred_core_disposal;
            inner.deferred_core_disposal = false;
            self.release_hook_waiters(&mut inner);
            deferred
        };
        let mut result = match execution {
            Ok(result) => result,
            Err(_) => Err(VmxError::Other(
                "background lifecycle hook panicked".to_string(),
            )),
        };
        if deferred {
            let errors = self.background_errors();
            let emission = errors.begin_emission();
            let disposal = catch_unwind(AssertUnwindSafe(|| self.finish_deferred_core_disposal()));
            if result.is_ok() {
                result = match disposal {
                    Ok(result) => result,
                    Err(_) => Err(VmxError::Other(
                        "deferred background disposal hook panicked".to_string(),
                    )),
                };
            }
            if let Err(error) = result {
                errors.send(error);
            }
            drop(emission);
            return None;
        }
        let mut inner = lock(&self.inner);
        if inner.transition_generation != generation || inner.status == ConstructionStatus::Disposed
        {
            return None;
        }
        if inner.hook_admission_closed {
            inner.transitioning = false;
            return None;
        }
        drop(inner);
        Some(result)
    }

    fn transition_background(
        &self,
        operation: LifecycleOperation,
        body: Option<TransitionBody<D>>,
    ) -> VmxResult<()> {
        let hub = lock(&self.inner).hub.clone();
        let started = self.admit(&hub, true, |inner| {
            // The inline dispose cascade refuses the call before the
            // idempotent no-op (spec/02 §7.2).
            if let Some(error) = inner.refusal_after_disposal(operation.name()) {
                return (Err(error), None);
            }
            match (inner.status, operation) {
                (ConstructionStatus::Constructed, LifecycleOperation::Construct)
                | (ConstructionStatus::Destructed, LifecycleOperation::Destruct) => {
                    return (Ok(None), None)
                }
                _ => {}
            }
            if inner.transition_in_flight() {
                return (
                    Err(invalid_transition(observed_status(inner), operation.name())),
                    None,
                );
            }
            let transition_status = match operation {
                LifecycleOperation::Construct => ConstructionStatus::Constructing,
                LifecycleOperation::Destruct => ConstructionStatus::Destructing,
                LifecycleOperation::Dispose => unreachable!(),
            };
            let target = match operation {
                LifecycleOperation::Construct => ConstructionStatus::Constructed,
                LifecycleOperation::Destruct => ConstructionStatus::Destructed,
                LifecycleOperation::Dispose => unreachable!(),
            };
            let generation = inner.begin_transition(transition_status);
            let hook = match operation {
                LifecycleOperation::Construct => inner.on_construct.clone(),
                LifecycleOperation::Destruct => inner.on_destruct.clone(),
                LifecycleOperation::Dispose => unreachable!(),
            };
            let message = Message::ConstructionStatusChanged(ConstructionStatusChangedMessage {
                sender_id: inner.id,
                sender_name: inner.name.clone(),
                status: transition_status,
            });
            // The destruct member walk (R13.2 step 4), as in the foreground.
            let members = operation == LifecycleOperation::Destruct
                && crate::reactive::members_registered()
                && inner.reactive.has_members();
            (
                Ok(Some((
                    inner.id,
                    inner.name.clone(),
                    inner.foreground.clone(),
                    hook,
                    target,
                    generation,
                    members,
                ))),
                Some(message),
            )
        })?;
        let Some((sender_id, sender_name, dispatcher, hook, target, generation, members)) = started
        else {
            return Ok(());
        };
        let rollback = match operation {
            LifecycleOperation::Construct => ConstructionStatus::Destructed,
            LifecycleOperation::Destruct => ConstructionStatus::Constructed,
            LifecycleOperation::Dispose => unreachable!(),
        };
        let core = self.clone();
        let scheduling_core = core.clone();
        let scheduling_hub = hub.clone();
        let scheduling_name = sender_name.clone();
        let action_dispatcher = dispatcher.clone();
        let background_action = Box::new(move || {
            let Some(result) = core.run_background_hook(operation, hook, body, generation, members)
            else {
                return;
            };
            // A member walk still waiting on a child hands the terminal
            // publication to the settle continuation (spec/02 §6.1). A
            // member failure recorded while the walk ran rolls back through
            // the foreground publication below (spec/11 §3).
            let result = match result {
                Ok(()) => match core.arm_children_settle(generation) {
                    ChildWalkOutcome::Settled => Ok(()),
                    ChildWalkOutcome::Deferred => return,
                    ChildWalkOutcome::Failed(error) => Err(error),
                },
                Err(error) => Err(error),
            };
            let error = result.err();
            let publication_core = core.clone();
            let errors = core.background_errors();
            let fallback_error = error.clone().unwrap_or_else(|| {
                VmxError::Other("foreground dispatcher rejected lifecycle completion".to_string())
            });
            let fallback_core = publication_core.clone();
            let fallback_hub = hub.clone();
            let fallback_name = sender_name.clone();
            let foreground_action = Box::new(move || {
                // R13.1 step 5: a construct starts its reactions on the
                // foreground, before Constructed is published; a failing
                // start rolls it back.
                let error = match error {
                    None if operation == LifecycleOperation::Construct => {
                        publication_core.start_reactions_or_fail(generation)
                    }
                    error => error,
                };
                let settled = if error.is_none() { target } else { rollback };
                let emission = error.as_ref().and_then(|_| errors.begin_emission());
                // A failed walk can leave a settle with queued steps; they
                // drop after `send_status` releases the hub and core locks.
                let mut cleared = None;
                publication_core.send_status(&hub, || {
                    let mut inner = lock(&publication_core.inner);
                    if inner.transition_generation != generation
                        || inner.status == ConstructionStatus::Disposed
                    {
                        return ((), None);
                    }
                    if inner.hook_admission_closed {
                        // A commit queued before the inline dispose cascade
                        // started publishes nothing (spec/02 §7.2).
                        inner.transitioning = false;
                        return ((), None);
                    }
                    cleared = inner.child_settle.take();
                    inner.settle(settled);
                    (
                        (),
                        Some(Message::ConstructionStatusChanged(
                            ConstructionStatusChangedMessage {
                                sender_id,
                                sender_name,
                                status: settled,
                            },
                        )),
                    )
                });
                if let Some(error) = error {
                    errors.send(error);
                }
                drop(emission);
                drop(cleared);
                publication_core.release_settle_waiters();
            });
            if catch_unwind(AssertUnwindSafe(|| {
                action_dispatcher.dispatch(foreground_action)
            }))
            .is_err()
            {
                fallback_core.recover_background_schedule_failure(
                    &fallback_hub,
                    sender_id,
                    &fallback_name,
                    generation,
                    rollback,
                    Some(fallback_error),
                );
            }
        });
        if catch_unwind(AssertUnwindSafe(|| {
            dispatcher.clone().dispatch_background(background_action)
        }))
        .is_err()
            && scheduling_core.recover_background_schedule_failure(
                &scheduling_hub,
                sender_id,
                &scheduling_name,
                generation,
                rollback,
                None,
            )
        {
            return Err(VmxError::Other(
                "background dispatcher rejected lifecycle work".to_string(),
            ));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn recover_background_schedule_failure(
        &self,
        hub: &MessageHub,
        sender_id: usize,
        sender_name: &str,
        generation: u64,
        rollback: ConstructionStatus,
        error: Option<VmxError>,
    ) -> bool {
        let errors = self.background_errors();
        let emission = error.as_ref().and_then(|_| errors.begin_emission());
        let recovered = self.send_status(hub, || {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
                || !inner.transitioning
            {
                return (false, None);
            }
            if inner.hook_admission_closed {
                inner.transitioning = false;
                return (false, None);
            }
            inner.settle(rollback);
            (
                true,
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id,
                        sender_name: sender_name.into(),
                        status: rollback,
                    },
                )),
            )
        });
        if recovered {
            if let Some(error) = error {
                errors.send(error);
            }
        }
        drop(emission);
        self.release_settle_waiters();
        recovered
    }

    pub(crate) fn transition_with<F>(
        &self,
        operation: LifecycleOperation,
        action: F,
    ) -> VmxResult<()>
    where
        F: FnOnce() -> VmxResult<()>,
    {
        crate::reactive::lifecycle(operation.name(), || {
            let _release = ReleaseSettleWaiters(self);
            self.transition_with_body(operation, || Ok(()), action, None)
        })
    }

    /// Runs `prelude` once the transition has started and before the hook,
    /// then the hook and `action` as [`Self::transition_with`] does. A failed
    /// hook rolls back `Status` only: what `prelude` committed stays. The
    /// composite destruct clear is a prelude, so a failed destruct hook
    /// leaves `Current` cleared (spec/06 §5, ADR-0173). A failure of the hook
    /// or `action` is returned before a failure of `prelude`.
    pub(crate) fn transition_with_prelude<P, F>(
        &self,
        operation: LifecycleOperation,
        prelude: P,
        action: F,
    ) -> VmxResult<()>
    where
        P: FnOnce() -> VmxResult<()>,
        F: FnOnce() -> VmxResult<()>,
    {
        crate::reactive::lifecycle(operation.name(), || {
            let _release = ReleaseSettleWaiters(self);
            self.transition_with_body(operation, prelude, action, None)
        })
    }

    /// A construct, destruct or dispose: `prelude`, the hook, `action`, then
    /// `body`, a member walk that a destruct with members can run after a
    /// member wait.
    fn transition_with_body<P, F>(
        &self,
        operation: LifecycleOperation,
        prelude: P,
        action: F,
        body: Option<TransitionBody<D>>,
    ) -> VmxResult<()>
    where
        P: FnOnce() -> VmxResult<()>,
        F: FnOnce() -> VmxResult<()>,
    {
        let hub = lock(&self.inner).hub.clone();
        if operation == LifecycleOperation::Dispose {
            self.flush_before_disposal();
        }
        // A stale settle can still queue a step that owns a view-model's last
        // handle; it drops after `send_status` releases the hub lock.
        let mut stale_settle = None;
        // A dispose does not wait here: it waits for the hub and for a hook.
        let may_wait = operation != LifecycleOperation::Dispose;
        let started = self.admit(&hub, may_wait, |inner| {
            let (sender_id, sender_name, hook, transition_status, target, generation, members) = {
                // Once the inline dispose cascade has started, a construct or
                // destruct fails as from Disposed, before the idempotent
                // no-op, the legality check, and the concurrent-operation
                // check (spec/02 §7.2, LIFE-021).
                if operation != LifecycleOperation::Dispose {
                    if let Some(error) = inner.refusal_after_disposal(operation.name()) {
                        return (Err(error), None);
                    }
                }
                match (inner.status, operation) {
                    // A sealed construct still publishing Constructed is in
                    // flight: a second construct is concurrent, not idempotent.
                    (ConstructionStatus::Constructed, LifecycleOperation::Construct)
                        if inner.transitioning =>
                    {
                        return (
                            Err(invalid_transition(
                                ConstructionStatus::Constructing,
                                operation.name(),
                            )),
                            None,
                        )
                    }
                    (ConstructionStatus::Constructed, LifecycleOperation::Construct)
                    | (ConstructionStatus::Destructed, LifecycleOperation::Destruct) => {
                        return (Ok(None), None)
                    }
                    (_, LifecycleOperation::Dispose)
                        if inner.status == ConstructionStatus::Disposed =>
                    {
                        return (Ok(None), None)
                    }
                    _ => {}
                }
                if operation != LifecycleOperation::Dispose && inner.transition_in_flight() {
                    return (
                        Err(invalid_transition(observed_status(inner), operation.name())),
                        None,
                    );
                }

                let transition_status = match operation {
                    LifecycleOperation::Construct => ConstructionStatus::Constructing,
                    LifecycleOperation::Destruct => ConstructionStatus::Destructing,
                    LifecycleOperation::Dispose => ConstructionStatus::Disposed,
                };
                let target = match operation {
                    LifecycleOperation::Construct => ConstructionStatus::Constructed,
                    LifecycleOperation::Destruct => ConstructionStatus::Destructed,
                    LifecycleOperation::Dispose => ConstructionStatus::Disposed,
                };
                let generation = inner.begin_transition(transition_status);
                stale_settle = inner.child_settle.take();
                if operation != LifecycleOperation::Dispose {
                    inner.active_hook_owner = Some(thread::current().id());
                }
                let hook = match operation {
                    LifecycleOperation::Construct => inner.on_construct.clone(),
                    LifecycleOperation::Destruct => inner.on_destruct.clone(),
                    LifecycleOperation::Dispose => inner.on_dispose.clone(),
                };
                // The destruct member walk of R13.2 step 4. A construct reads
                // its members after the hook (R11.4), and a dispose disposes
                // them through its disposal list (R13.3 step 3).
                let members = operation == LifecycleOperation::Destruct
                    && crate::reactive::members_registered()
                    && inner.reactive.has_members();
                (
                    inner.id,
                    inner.name.clone(),
                    hook,
                    transition_status,
                    target,
                    generation,
                    members,
                )
            };

            let message = Message::ConstructionStatusChanged(ConstructionStatusChangedMessage {
                sender_id,
                sender_name: sender_name.clone(),
                status: transition_status,
            });
            (
                Ok(Some((
                    sender_id,
                    sender_name,
                    hook,
                    target,
                    generation,
                    members,
                ))),
                Some(message),
            )
        })?;
        drop(stale_settle);
        let Some((sender_id, sender_name, hook, target, generation, members)) = started else {
            return Ok(());
        };

        let mut cascade_failure = None;
        if operation == LifecycleOperation::Dispose {
            let current = thread::current().id();
            let mut inner = lock(&self.inner);
            while let Some(owner) = inner.active_hook_owner {
                if owner == current || inner.hook_ends_disposal {
                    inner.deferred_core_disposal = true;
                    return Ok(());
                }
                let cyclic;
                (inner, cyclic) = wait_for_owner(
                    &self.inner,
                    &self.hook_ready,
                    inner,
                    ComponentCoreInner::hook_waiters,
                    self.hook_resource(),
                    owner,
                );
                if cyclic {
                    inner.deferred_core_disposal = true;
                    return Ok(());
                }
            }
            // The hook has returned: a child cascade that waited for it runs
            // now, before the dispose hook (LIFE-015).
            let cascade = inner.disposal_cascade.take();
            drop(inner);
            cascade_failure = cascade.and_then(run_disposal_cascade);
        }

        // R13.2 step 3: a cleanup that the stop of the reactions ran may have
        // disposed this view-model; the destruct then ends here, and runs
        // neither its members nor its hook.
        let ended = operation == LifecycleOperation::Destruct && self.ended_by_teardown(generation);
        let execution = catch_unwind(AssertUnwindSafe(|| {
            if ended {
                return Ok(());
            }
            if operation == LifecycleOperation::Construct {
                // R4.2 (a): Constructing is published, the hook has not run.
                activate_core(self);
            }
            let prelude_result = prelude();
            let mut body = body;
            let hook_result = if members {
                // R13.2 steps 4 and 5: the members, then the hook and the
                // body, once they settled. `action` runs now: its child
                // steps queue behind the hook.
                self.destruct_members_then_hook(generation, hook, body.take(), false)
            } else {
                hook.map(|hook| (lock(&hook))()).unwrap_or(Ok(()))
            };
            let action_allowed = operation == LifecycleOperation::Dispose || {
                let inner = lock(&self.inner);
                inner.transition_generation == generation
                    && inner.status != ConstructionStatus::Disposed
            };
            hook_result
                .and_then(|_| if action_allowed { action() } else { Ok(()) })
                .and_then(|()| match body {
                    Some(body) if action_allowed => body(self),
                    _ => Ok(()),
                })
                .and_then(|()| {
                    if action_allowed && operation == LifecycleOperation::Construct {
                        self.construct_members(generation)
                    } else {
                        Ok(())
                    }
                })
                .and(prelude_result)
        }));
        let deferred_disposal = if operation == LifecycleOperation::Dispose {
            false
        } else {
            let mut inner = lock(&self.inner);
            self.end_skipped_member_walk(&mut inner, operation, generation);
            if inner.active_hook_owner == Some(thread::current().id()) {
                inner.active_hook_owner = None;
            }
            let deferred = inner.deferred_core_disposal;
            inner.deferred_core_disposal = false;
            self.release_hook_waiters(&mut inner);
            deferred
        };
        #[cfg(test)]
        if operation != LifecycleOperation::Dispose {
            commit_pause::run(sender_id);
        }
        let (mut operation_result, mut panic_payload) = match execution {
            Ok(result) => (result, None),
            Err(payload) => (Ok(()), Some(payload)),
        };
        match cascade_failure {
            Some(FirstFailure::Error(error)) => {
                (operation_result, panic_payload) = (Err(error), None)
            }
            Some(FirstFailure::Panic(payload)) => panic_payload = Some(payload),
            None => {}
        }
        if deferred_disposal {
            let disposal = catch_unwind(AssertUnwindSafe(|| self.finish_deferred_core_disposal()));
            if operation_result.is_ok() && panic_payload.is_none() {
                match disposal {
                    Ok(result) => operation_result = result,
                    Err(payload) => panic_payload = Some(payload),
                }
            }
        }
        if operation == LifecycleOperation::Dispose {
            // R13.3 step 7: the graph release, after the dispose hook and
            // before the owned resources (R17.1).
            crate::reactive::release_graph(self);
            self.dispose_owned();
            self.property_changed_stream().dispose();
            self.status_trigger().dispose();
            self.background_errors().dispose();
            self.complete_disposal();
            let mut inner = lock(&self.inner);
            if inner.transition_generation == generation {
                inner.transitioning = false;
            }
            drop(inner);
            if let Some(payload) = panic_payload {
                resume_unwind(payload);
            }
            return operation_result;
        }
        // Disposal supersedes the transition once it published Disposed or
        // started its inline cascade (spec/02 §2.4, §7.2): the transition
        // commits nothing more and returns its own result.
        let superseded = {
            let mut inner = lock(&self.inner);
            let superseded = inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
                || inner.hook_admission_closed;
            if inner.transition_generation == generation && inner.hook_admission_closed {
                inner.transitioning = false;
            }
            superseded
        };
        if superseded {
            if let Some(payload) = panic_payload {
                resume_unwind(payload);
            }
            return operation_result;
        }
        if operation_result.is_err() || panic_payload.is_some() {
            self.publish_rollback(&hub, generation, sender_id, &sender_name, operation);
            if let Some(payload) = panic_payload {
                resume_unwind(payload);
            }
            return operation_result;
        }

        if self.defer_until_children_settle(generation) {
            return Ok(());
        }
        // R13.1 step 5: the reactions start before Constructed is published,
        // and before a container's commit step. A failure rolls the construct
        // back (LIFE-014): a panic resumes after the rollback, as a panicking
        // hook's does.
        if operation == LifecycleOperation::Construct {
            if let Err(failure) = self.start_reactions_then_commit(generation) {
                self.publish_rollback(&hub, generation, sender_id, &sender_name, operation);
                return failure.into_result();
            }
            if self.defer_until_children_settle(generation) {
                return Ok(());
            }
        }
        // Dispose returned above, so `target` is Constructed or Destructed.
        // The commit and its publication run under one guard: an inline
        // dispose cascade that starts first drops both (spec/02 §7.2).
        self.send_status(&hub, || {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation {
                return ((), None);
            }
            if inner.status == ConstructionStatus::Disposed || inner.hook_admission_closed {
                inner.transitioning = false;
                return ((), None);
            }
            inner.settle(target);
            (
                (),
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id,
                        sender_name: sender_name.clone(),
                        status: target,
                    },
                )),
            )
        });
        Ok(())
    }

    /// Publishes the rollback of the construct or destruct `generation`:
    /// Destructed or Constructed. The rollback commits and publishes under
    /// one guard, so an inline dispose cascade that starts in between drops
    /// it (spec/02 §7.2).
    fn publish_rollback(
        &self,
        hub: &MessageHub,
        generation: u64,
        sender_id: usize,
        sender_name: &Arc<str>,
        operation: LifecycleOperation,
    ) {
        let rollback = match operation {
            LifecycleOperation::Construct => ConstructionStatus::Destructed,
            LifecycleOperation::Destruct => ConstructionStatus::Constructed,
            LifecycleOperation::Dispose => ConstructionStatus::Disposed,
        };
        let mut cleared = None;
        self.send_status(hub, || {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation {
                return ((), None);
            }
            if inner.status == ConstructionStatus::Disposed || inner.hook_admission_closed {
                inner.transitioning = false;
                return ((), None);
            }
            inner.settle(rollback);
            cleared = inner.child_settle.take();
            (
                (),
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id,
                        sender_name: Arc::clone(sender_name),
                        status: rollback,
                    },
                )),
            )
        });
        drop(cleared);
    }

    /// R13.1 step 5 for the construct `generation`, outside every lock and
    /// before Constructed is published: the reaction scope opens, and the
    /// constructed-kind reactions that have not started start, in index
    /// order. Nothing starts once the construct is superseded or the disposal
    /// started. With native tracking off it does nothing.
    fn start_reactions(&self, generation: u64) -> Result<(), StartFailure> {
        if !native_tracking_enabled() {
            return Ok(());
        }
        {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || !inner.transitioning
                || inner.hook_admission_closed
                || inner.reactive.disposal_started()
                || inner.status != ConstructionStatus::Constructing
            {
                return Ok(());
            }
            inner.reactive.open_reaction_scope();
        }
        crate::reactive::start_constructed_reactions(self)
    }

    /// [`Self::start_reactions`], then the commit step that the construct
    /// walk held (R12.1). The step can find a late child that is still in
    /// flight: the settle then waits, and the caller publishes nothing yet.
    /// When the step fails, the started reactions stop before the caller
    /// rolls the construct back.
    fn start_reactions_then_commit(&self, generation: u64) -> Result<(), StartFailure> {
        self.start_reactions(generation)?;
        let step = lock(&self.inner)
            .child_settle
            .as_mut()
            .filter(|settle| settle.generation == generation)
            .and_then(|settle| settle.commit.take());
        let Some(step) = step else {
            return Ok(());
        };
        let failure = match catch_unwind(AssertUnwindSafe(step)) {
            Ok(Ok(())) => return Ok(()),
            Ok(Err(error)) => StartFailure::Walk(error),
            Err(payload) => StartFailure::Panic(payload),
        };
        crate::reactive::stop_constructed_reactions(self);
        Err(failure)
    }

    /// R13.1 step 5 on a background or deferred path, which has no caller to
    /// fail: a failure turns into the error that rolls the construct back and
    /// reaches `background_errors` (inference: a panic becomes a fixed
    /// message, as a panicking background hook does).
    fn start_reactions_or_fail(&self, generation: u64) -> Option<VmxError> {
        self.start_reactions_then_commit(generation)
            .err()
            .map(StartFailure::into_error)
    }

    /// R13.1 step 5: the construct `generation` rolls back after its reactions
    /// started; they stop, last in first out, before Destructed is published.
    fn stop_reactions_of_construct(&self, generation: u64) {
        let constructing = {
            let inner = lock(&self.inner);
            inner.transition_generation == generation
                && inner.status == ConstructionStatus::Constructing
        };
        if constructing {
            crate::reactive::stop_constructed_reactions(self);
        }
    }

    /// Whether the destruct `generation` ended while its reactions stopped
    /// (R13.2 step 3): a cleanup disposed this view-model.
    fn ended_by_teardown(&self, generation: u64) -> bool {
        native_tracking_enabled() && crate::reactive::has_reactions(self) && {
            let inner = lock(&self.inner);
            inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
        }
    }

    /// What a reaction registered now finds (R12.2, R12.10).
    pub(crate) fn reaction_window(&self) -> ReactionWindow {
        let inner = lock(&self.inner);
        ReactionWindow {
            scope_open: inner.reactive.reaction_scope(),
            activated: inner.reactive.activated(),
            constructing: inner.status == ConstructionStatus::Constructing,
        }
    }

    /// R9.5: before Disposed is published, the view-model's queued
    /// announcements are delivered while it can still announce, outside the
    /// hub lock. The observers that the flush runs may not start a
    /// transition of this view-model: hook admission closes first, as a
    /// container's disposal closes it (spec/02 §7.2).
    fn flush_before_disposal(&self) {
        if !crate::reactive::has_queued_announcements(self) {
            return;
        }
        {
            let mut inner = lock(&self.inner);
            if inner.status == ConstructionStatus::Disposed {
                return;
            }
            inner.hook_admission_closed = true;
        }
        crate::reactive::flush(self);
    }

    fn finish_deferred_core_disposal(&self) -> VmxResult<()> {
        let (cascade, hook, property_changed, status_trigger, background_errors) = {
            let mut inner = lock(&self.inner);
            (
                inner.disposal_cascade.take(),
                inner.on_dispose.clone(),
                inner.property_changed.clone(),
                inner.status_trigger.clone(),
                inner.background_errors.clone(),
            )
        };
        // A child cascade deferred behind this thread's hook runs before the
        // dispose hook, and its failure comes first (LIFE-015).
        let cascade_failure = cascade.and_then(run_disposal_cascade);
        let result = catch_unwind(AssertUnwindSafe(|| {
            hook.map(|hook| (lock(&hook))()).unwrap_or(Ok(()))
        }));
        // R13.3 step 7: the graph release, after the dispose hook (R17.1).
        crate::reactive::release_graph(self);
        self.dispose_owned();
        property_changed.dispose();
        status_trigger.dispose();
        background_errors.dispose();
        self.complete_disposal();
        if cascade_failure.is_some() {
            return finish_with_first_failure(cascade_failure);
        }
        match result {
            Ok(result) => result,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// Registers `callback` to run after the in-flight construct or destruct
    /// publishes its terminal status; `false` when nothing is in flight.
    pub(crate) fn when_settled(&self, callback: LifecycleSettleCallback) -> bool {
        let mut inner = lock(&self.inner);
        if !inner.transitioning || inner.status == ConstructionStatus::Disposed {
            return false;
        }
        inner.settle_waiters.push(callback);
        true
    }

    /// Runs `continuation` after the in-flight construct or destruct settles,
    /// or immediately when nothing is in flight.
    pub(crate) fn then_after_settle(&self, continuation: LifecycleSettleCallback) {
        let continuation = {
            let mut inner = lock(&self.inner);
            if (inner.transitioning || inner.publishes_settled)
                && inner.status != ConstructionStatus::Disposed
            {
                inner.settle_waiters.push(continuation);
                None
            } else {
                Some(continuation)
            }
        };
        if let Some(continuation) = continuation {
            continuation();
        }
    }

    /// Completes a container reconstruct after its destruct: constructs now
    /// when the destruct settled synchronously, otherwise once the deferred
    /// destruct reaches Destructed. A deferred construct failure that does
    /// not surface through the settle path reaches `background_errors`.
    /// `construct` receives this core and must not hold it: the deferred
    /// continuation is stored on the core and holds it weakly, so a
    /// container whose destruct never settles stays collectable (#750).
    ///
    /// Once the inline dispose cascade has started, the construct phase does
    /// not start: the reconstruct is superseded by the disposal and returns
    /// `Ok(())`, as the leaf reconstruct does (spec/02 §7.2, ADR-0175 §2.3
    /// (b)). The deferred continuation skips it the same way and reports
    /// nothing to `background_errors`.
    ///
    /// `admission` keeps other lifecycle calls out until the construct phase
    /// starts.
    pub(crate) fn construct_after_destruct<F>(
        &self,
        admission: ReconstructAdmission<D>,
        construct: F,
    ) -> VmxResult<()>
    where
        F: FnOnce(&Self) -> VmxResult<()> + Send + 'static,
    {
        let (destructed, superseded) = {
            let inner = lock(&self.inner);
            // Another thread can still publish a deferred destruct's Destructed.
            let destructed =
                inner.status == ConstructionStatus::Destructed && !inner.publishes_settled;
            (destructed, inner.hook_admission_closed)
        };
        if superseded {
            return Ok(());
        }
        if destructed {
            return admission.resume(self, construct);
        }
        let core = self.downgrade();
        self.then_after_settle(Box::new(move || {
            let Some(core) = core.upgrade() else {
                return;
            };
            let (status, superseded) = {
                let inner = lock(&core.inner);
                (inner.status, inner.hook_admission_closed)
            };
            if status == ConstructionStatus::Destructed && !superseded {
                if let Err(error) = admission.resume(&core, construct) {
                    let errors = core.background_errors();
                    let emission = errors.begin_emission();
                    errors.send(error);
                    drop(emission);
                }
            }
        }));
        Ok(())
    }

    /// Abandons a construct/destruct waiting on children, so a container
    /// disposing its children does not publish a rollback for the children
    /// it is about to dispose itself; the container then settles at Disposed.
    pub(crate) fn abandon_child_settle(&self) {
        // A queued step can own the last handle to a view-model whose `Drop`
        // reads this container; drop it after the core guard is released.
        let abandoned = lock(&self.inner).child_settle.take();
        drop(abandoned);
    }

    /// Runs settle continuations once no construct or destruct is in flight.
    /// Called after every transition, outside every lock. A transition that
    /// still publishes its settled status runs them when it ends
    /// ([`EndTransition`]).
    fn release_settle_waiters(&self) {
        let waiters = {
            let mut inner = lock(&self.inner);
            if (inner.transitioning || inner.publishes_settled)
                && inner.status != ConstructionStatus::Disposed
            {
                return;
            }
            std::mem::take(&mut inner.settle_waiters)
        };
        run_settle_waiters(waiters);
    }

    /// Runs `step` now, or queues it behind a child this transition is still
    /// waiting on so children keep transitioning in order (spec/02 §6).
    pub(crate) fn child_step(&self, step: ChildStep) -> VmxResult<()> {
        let step = {
            let mut inner = lock(&self.inner);
            let generation = inner.transition_generation;
            match inner.child_settle.as_mut() {
                Some(settle) if settle.generation == generation && settle.busy() => {
                    settle.queue.push_back(step);
                    None
                }
                _ => Some(step),
            }
        };
        step.map_or(Ok(()), |step| step())
    }

    /// Claims this component's walk on `child_id` before the walk starts or
    /// joins that child (ADR-0255). The claim is refused, with
    /// [`VmxError::OwnershipCycle`] and no child started or joined, when the
    /// child is this component, or when the walk targets reached from the
    /// child lead back to this component. The returned claim ends with the
    /// wait: drop it, or the last clone of it, when the walk stops waiting.
    pub(crate) fn claim_walk_target(&self, child_id: usize) -> VmxResult<WalkEdge> {
        let owner = self.id();
        if child_id == owner {
            return Err(VmxError::OwnershipCycle);
        }
        let token = NEXT_WALK_TOKEN.fetch_add(1, Ordering::Relaxed);
        let mut targets = lock(&WALK_TARGETS);
        let previous = targets.insert(owner, (child_id, token));
        // Each accepted claim adds an edge that closes no cycle, so the chain
        // from the child ends at a component without a claim. The bound only
        // guards against a broken invariant.
        let mut current = child_id;
        for _ in 0..=targets.len() {
            if current == owner {
                break;
            }
            match targets.get(&current) {
                Some(&(next, _)) => current = next,
                None => {
                    return Ok(Arc::new(WalkClaim { owner, token }));
                }
            }
        }
        match previous {
            Some(entry) => {
                targets.insert(owner, entry);
            }
            None => {
                targets.remove(&owner);
            }
        }
        Err(VmxError::OwnershipCycle)
    }

    /// Constructs or destructs `child` as one step of this container's
    /// transition. A child that is still Constructing/Destructing when its
    /// call returns (background lifecycle) holds the container transient
    /// until it settles; a child that settles at any other status fails the
    /// container transition.
    pub(crate) fn transition_child<N: VmNode>(
        &self,
        child: &N,
        operation: LifecycleOperation,
    ) -> VmxResult<()> {
        let child = child.clone();
        self.child_step(self.weak_step(move |core| core.run_child_transition(&child, operation)))
    }

    /// Runs `after` as one step of the supported child-transition walk, once
    /// the earlier steps settled. A disposed component skips it (LIFE-015).
    pub(crate) fn child_then<F>(&self, after: F) -> VmxResult<()>
    where
        F: FnOnce() -> VmxResult<()> + Send + 'static,
    {
        self.child_step(self.weak_step(move |_| after()))
    }

    /// Constructs or destructs `child` as one step of the supported
    /// child-transition walk (spec/02 §6.1). At its turn the step skips a
    /// child already at the target, joins one already in the transient
    /// status (or publishing a sealed construct), and otherwise runs the
    /// transition like [`Self::transition_child`].
    pub(crate) fn transition_or_join_child<N: VmNode>(
        &self,
        child: &N,
        operation: LifecycleOperation,
    ) -> VmxResult<()> {
        let (transient, target) = match operation {
            LifecycleOperation::Construct => (
                ConstructionStatus::Constructing,
                ConstructionStatus::Constructed,
            ),
            LifecycleOperation::Destruct => (
                ConstructionStatus::Destructing,
                ConstructionStatus::Destructed,
            ),
            LifecycleOperation::Dispose => return Ok(()),
        };
        let child = child.clone();
        self.child_step(self.weak_step(move |core| {
            let status = child.status();
            if status == transient || child.lifecycle_publication_pending() {
                let walk = core.claim_walk_target(child.id())?;
                core.await_child(&child, target, None, Some(walk))
            } else if status == target {
                Ok(())
            } else {
                core.run_child_transition(&child, operation)
            }
        }))
    }

    /// The construct member walk (R13.1 step 4), after the hook and the body:
    /// the members registered with `member()`, in registration order, as
    /// steps of the child-transition helper (spec/02 §6.1). It skips a
    /// Constructed or Disposed member, joins one in transition, and waits on
    /// a background member. A last step walks the members registered
    /// meanwhile, until none is left; the walk is then over (R11.4). A member
    /// that does not reach Constructed fails the walk, and this component
    /// rolls back (spec/02 §2.5).
    fn construct_members(&self, generation: u64) -> VmxResult<()> {
        if !crate::reactive::members_registered() {
            return Ok(());
        }
        // A step, so that it follows the steps that the body queued: a
        // member registered while they run joins the walk.
        self.child_step(
            self.weak_step(move |core| {
                core.construct_unvisited_members(generation, HashSet::new())
            }),
        )
    }

    /// Without a member registered in the process, a construct skips its
    /// member walk (`construct_members`); its walk is over once the hook and
    /// the body returned (R11.4). Call it under the core guard after them.
    fn end_skipped_member_walk(
        &self,
        inner: &mut ComponentCoreInner<D>,
        operation: LifecycleOperation,
        generation: u64,
    ) {
        if operation == LifecycleOperation::Construct
            && inner.transition_generation == generation
            && !crate::reactive::members_registered()
        {
            inner.reactive.end_member_walk();
        }
    }

    fn construct_unvisited_members(
        &self,
        generation: u64,
        mut visited: HashSet<usize>,
    ) -> VmxResult<()> {
        let pending = {
            let mut inner = lock(&self.inner);
            let current = inner.transition_generation == generation && inner.transitioning;
            inner.reactive.unvisited_members(&mut visited, current)
        };
        if pending.is_empty() {
            return Ok(());
        }
        for member in &pending {
            self.transition_or_join_child(member, LifecycleOperation::Construct)?;
        }
        self.child_step(
            self.weak_step(move |core| core.construct_unvisited_members(generation, visited)),
        )
    }

    /// The destruct member walk (R13.2 step 4), then `hook` (step 5) and
    /// `body`: the members destruct in reverse registration order, as steps
    /// of the child-transition helper (spec/02 §6.1), and the hook runs as
    /// the next step, so a background member settles first. A member that
    /// does not reach Destructed fails the walk, and this component rolls
    /// back. Members that reached Destructed stay Destructed.
    fn destruct_members_then_hook(
        &self,
        generation: u64,
        hook: Option<Hook>,
        body: Option<TransitionBody<D>>,
        background: bool,
    ) -> VmxResult<()> {
        let members = self.with_reactive(|reactive| reactive.members());
        for member in members.iter().rev() {
            self.transition_or_join_child(member, LifecycleOperation::Destruct)?;
        }
        self.child_step(
            self.weak_step(move |core| core.hook_after_members(generation, hook, body, background)),
        )
    }

    /// The destruct hook after the member walk, then `body`, the transition's
    /// member walk. On the thread that runs the transition they run at once,
    /// inside the transition's hook admission. Once a member settled
    /// elsewhere, they run inside a hook admission of their own, so a
    /// concurrent dispose waits for them (spec/02 §2.4): on the foreground
    /// thread that resumed the walk, or on the background dispatcher for a
    /// `background` component (spec/11 §4). A disposal that started
    /// meanwhile runs neither (LIFE-015).
    fn hook_after_members(
        &self,
        generation: u64,
        hook: Option<Hook>,
        body: Option<TransitionBody<D>>,
        background: bool,
    ) -> VmxResult<()> {
        let inline = {
            let inner = lock(&self.inner);
            if inner.transition_generation != generation || inner.hook_admission_closed {
                return Ok(());
            }
            inner.active_hook_owner == Some(thread::current().id())
        };
        if inline {
            return self.hook_then_body(generation, hook, body);
        }
        if background {
            return self.hook_on_background(generation, hook, body);
        }
        self.claimed(generation, || self.hook_then_body(generation, hook, body))
    }

    fn hook_then_body(
        &self,
        generation: u64,
        hook: Option<Hook>,
        body: Option<TransitionBody<D>>,
    ) -> VmxResult<()> {
        hook.map_or(Ok(()), |hook| (lock(&hook))())
            .and_then(|()| self.run_body(generation, body))
    }

    /// Runs a transition's `body` when the transition is still current.
    fn run_body(&self, generation: u64, body: Option<TransitionBody<D>>) -> VmxResult<()> {
        let Some(body) = body else {
            return Ok(());
        };
        let allowed = {
            let inner = lock(&self.inner);
            inner.transition_generation == generation
                && inner.status != ConstructionStatus::Disposed
        };
        if allowed {
            body(self)
        } else {
            Ok(())
        }
    }

    /// Runs `work` on this thread inside a hook admission of its own, as the
    /// transition that started it would (spec/02 §2.4). A dispose that
    /// `work` requests finishes after it.
    fn claimed(&self, generation: u64, work: impl FnOnce() -> VmxResult<()>) -> VmxResult<()> {
        {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || inner.status == ConstructionStatus::Disposed
                || inner.hook_admission_closed
            {
                return Ok(());
            }
            inner.active_hook_owner = Some(thread::current().id());
        }
        match self.run_admitted(work) {
            Ok(result) => result,
            Err(payload) => resume_unwind(payload),
        }
    }

    /// The destruct hook and `body` of a background component after a member
    /// wait: they run on the background dispatcher, and the walk waits for
    /// them as for a child (spec/11 §4). Their failure fails the walk.
    fn hook_on_background(
        &self,
        generation: u64,
        hook: Option<Hook>,
        body: Option<TransitionBody<D>>,
    ) -> VmxResult<()> {
        let stale = {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || !inner.transitioning
                || inner.status == ConstructionStatus::Disposed
            {
                return Ok(());
            }
            Self::begin_child_wait(&mut inner, generation)
        };
        drop(stale);
        let outcome: Arc<Mutex<Option<VmxResult<()>>>> = Arc::default();
        let awaited: AwaitedChild = {
            let outcome = Arc::clone(&outcome);
            Box::new(move || lock(&outcome).take().unwrap_or(Ok(())))
        };
        let displaced = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return Ok(());
            }
            inner
                .child_settle
                .as_mut()
                .and_then(|settle| settle.awaited.replace(awaited))
        };
        drop(displaced);
        let (callback, wait) = self.settle_continuation(generation);
        // The work holds this component weakly while it is queued (#750).
        let core = self.downgrade();
        let work: Box<dyn FnOnce() + Send> = Box::new(move || {
            if let Some(core) = core.upgrade() {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    core.claimed(generation, || core.hook_then_body(generation, hook, body))
                }))
                .unwrap_or_else(|_| {
                    Err(VmxError::Other(
                        "background lifecycle hook panicked".to_string(),
                    ))
                });
                *lock(&outcome) = Some(result);
            }
            callback();
        });
        let dispatcher = self.dispatcher();
        if catch_unwind(AssertUnwindSafe(|| dispatcher.dispatch_background(work))).is_err() {
            // The rejected work never ends the wait, so the walk stops here.
            let unused = {
                let mut inner = lock(&self.inner);
                inner
                    .child_settle
                    .as_mut()
                    .filter(|settle| settle.generation == generation)
                    .and_then(|settle| {
                        settle.waiting = false;
                        settle.awaited.take()
                    })
            };
            drop(unused);
            return Err(VmxError::Other(
                "background dispatcher rejected lifecycle work".to_string(),
            ));
        }
        self.end_settle_registration(&wait, generation);
        Ok(())
    }

    /// Registers a member disposed before this component (spec/02 §7.1).
    /// A registration after the members were disposed disposes the member
    /// now. The component itself and an owner above it are rejected with
    /// `OwnershipCycle`; a member with a container parent or another member
    /// owner is rejected with `InconsistentParent` (ADR-0403). A member
    /// already registered is kept once. The member records this component as
    /// its owner until this component takes its members for disposal or is
    /// dropped. The call holds the member's ownership claim from the checks to
    /// the registration, so two owners never both register one member; it
    /// returns `OwnershipTransactionInProgress` while another transaction
    /// holds the claim.
    pub(crate) fn own_member<N: VmNode>(&self, member: &N) -> VmxResult<()> {
        let own_id = self.id();
        let member_id = member.id();
        if member_id == own_id {
            return Err(VmxError::OwnershipCycle);
        }
        let claim = begin_ownership_claim(member_id)?;
        if self.closes_owner_cycle(member_id) {
            return Err(VmxError::OwnershipCycle);
        }
        let registered_by = lock(member_owners()).get(&member_id).map(|o| o.owner_id);
        if registered_by == Some(own_id) {
            return Ok(());
        }
        if member.parent_handle().is_some() || registered_by.is_some() {
            return Err(VmxError::InconsistentParent);
        }
        let member = member.clone();
        let dispose: MemberDisposal = Box::new(move || member.dispose());
        let owner: Arc<dyn OwnerLink> = Arc::new(self.downgrade());
        let (now, duplicate) = {
            let mut inner = lock(&self.inner);
            if inner.member_phase != MemberPhase::Open
                || inner.status == ConstructionStatus::Disposed
            {
                (Some(dispose), None)
            } else if inner.members.iter().any(|(id, _)| *id == member_id) {
                (None, Some(dispose))
            } else {
                inner.members.push((member_id, dispose));
                lock(member_owners()).insert(
                    member_id,
                    MemberOwner {
                        owner_id: own_id,
                        owner,
                        lifecycle: false,
                    },
                );
                (None, None)
            }
        };
        // A late member is disposed outside its claim.
        drop(claim);
        // A member handle can be the last one; drop it outside the guard.
        drop(duplicate);
        now.map_or(Ok(()), |dispose| dispose())
    }

    /// Whether `member_id` is an owner above this component: the walk goes
    /// up through container parents, hierarchy parents and member owners
    /// (ADR-0403, R11.3).
    pub(crate) fn closes_owner_cycle(&self, member_id: usize) -> bool {
        closes_owner_cycle(Arc::new(self.downgrade()), self.id(), member_id)
    }

    /// The parent of a hierarchical node's core (R11.3): its container part
    /// answers it.
    fn hierarchy_parent(&self) -> Option<ComponentCore> {
        let part = self.with_reactive(|reactive| reactive.container_part())?;
        part.hierarchy_parent()
    }

    /// The locked part of a `member()` registration (R11.1, R11.4): it
    /// records the owner link of `member`, appends it to this component's
    /// member list and its disposal list, and reads whether it is
    /// constructed at once. A member that `own_member` registered keeps its
    /// disposal position. The caller made the registrations, so the member
    /// list exists. It checked the member's owner and still holds the
    /// member's ownership claim, so no other registration comes between.
    pub(crate) fn admit_member(
        &self,
        member: MemberNode,
        dispose: MemberDisposal,
    ) -> MemberAdmission {
        let member_id = member.id();
        let owner: Arc<dyn OwnerLink> = Arc::new(self.downgrade());
        // Handles of the member that the registration does not keep.
        let mut unused: (Option<MemberNode>, Option<MemberDisposal>) = (None, None);
        let (admission, listed) = {
            let mut inner = lock(&self.inner);
            let own_id = inner.id;
            let mut owners = lock(member_owners());
            let disposal_started = inner.member_phase != MemberPhase::Open
                || inner.status == ConstructionStatus::Disposed
                || inner.reactive.disposal_started();
            if disposal_started {
                unused = (Some(member), Some(dispose));
                (MemberAdmission::DisposeNow, None)
            } else {
                match owners.get_mut(&member_id) {
                    // `own_member` registered it: it keeps its place.
                    Some(entry) => {
                        entry.lifecycle = true;
                        unused.1 = Some(dispose);
                    }
                    None => {
                        owners.insert(
                            member_id,
                            MemberOwner {
                                owner_id: own_id,
                                owner,
                                lifecycle: true,
                            },
                        );
                        inner.members.push((member_id, dispose));
                    }
                }
                drop(owners);
                let (walk_over, listed) = inner.reactive.list_member(member);
                let construct_now = match (inner.status, inner.transitioning) {
                    (ConstructionStatus::Constructed, false) => true,
                    // With native tracking off, a sealed container construct
                    // flips to Constructed before its member walk runs.
                    (ConstructionStatus::Constructing | ConstructionStatus::Constructed, true) => {
                        walk_over
                    }
                    _ => false,
                };
                (MemberAdmission::Registered { construct_now }, listed)
            }
        };
        if let Some(state) = listed {
            crate::reactive::list_members(self.id(), &state);
        }
        // Handles of the member can be its last ones; drop them outside the
        // guard.
        drop(unused);
        admission
    }

    /// R11.5: forgets the member `member_id`, which reached `Disposed`: it
    /// leaves the member list and the disposal list.
    fn forget_member(&self, member_id: usize) {
        let removed = {
            let mut inner = lock(&self.inner);
            let disposal = inner
                .members
                .iter()
                .position(|(id, _)| *id == member_id)
                .map(|index| inner.members.remove(index));
            (disposal, inner.reactive.forget_member(member_id))
        };
        // The removed handles can be the member's last ones.
        drop(removed);
    }

    /// Whether `dispose()` started: from the start of `dispose()`, also
    /// before this component publishes `Disposed` (R11.4, R13.3 step 1).
    pub(crate) fn disposal_started(&self) -> bool {
        let inner = lock(&self.inner);
        inner.reactive.disposal_started()
            || inner.status == ConstructionStatus::Disposed
            || inner.member_phase != MemberPhase::Open
    }

    /// The dispatcher that this component was built with, for a member that
    /// it builds (R11.2).
    pub(crate) fn dispatcher(&self) -> D {
        lock(&self.inner).foreground.clone()
    }

    /// Takes the registered members for disposal, in registration order,
    /// and marks the member cascade running under the core lock (spec/02
    /// §7.1). While it runs, every other dispose, re-entrant or from another
    /// thread, gets `None` and returns at once without waiting: waiting could
    /// deadlock against a member hook that disposes this component. The
    /// first dispose disposes the members and then the component. A
    /// component with no members never marks a cascade, so its disposal is
    /// unchanged.
    pub(crate) fn begin_member_disposal(&self) -> Option<Vec<MemberDisposal>> {
        let (own_id, members, listed) = {
            let mut inner = lock(&self.inner);
            match inner.member_phase {
                MemberPhase::Open if inner.members.is_empty() => {
                    inner.member_phase = MemberPhase::Done;
                    return Some(Vec::new());
                }
                MemberPhase::Open => {
                    inner.member_phase = MemberPhase::Running;
                    (
                        inner.id,
                        std::mem::take(&mut inner.members),
                        // The disposal disposes the `member()` members too,
                        // so the walks no longer visit them (R11.5).
                        inner.reactive.take_members(),
                    )
                }
                MemberPhase::Running => return None,
                MemberPhase::Done => return Some(Vec::new()),
            }
        };
        drop(listed);
        // The members leave this owner (ADR-0403).
        lock(member_owners()).retain(|_, owner| owner.owner_id != own_id);
        Some(members.into_iter().map(|(_, dispose)| dispose).collect())
    }

    /// Marks the member cascade finished.
    pub(crate) fn finish_member_disposal(&self) {
        lock(&self.inner).member_phase = MemberPhase::Done;
    }

    /// Whether auto-construct-on-add constructs a child added now without a
    /// start record: only while the container is Constructed. While it is
    /// Constructing, only an add that registered a start record starts its
    /// child (see [`LateStarts`]).
    pub(crate) fn auto_constructs_when_constructed(&self, enabled: bool) -> bool {
        enabled && self.status() == ConstructionStatus::Constructed
    }

    /// The construct walk of a container: constructs each current member
    /// (joining one already Constructing), then joins each member added while
    /// the walk runs until none remain, then runs `then`.
    /// The walk never starts a late member (spec/02 §6, spec/06 §5.1). It
    /// takes the member's start record from `late` (see [`LateStarts`]):
    /// without one, no add tried to start the member, so the walk skips it;
    /// with one, it waits until that add's attempt is done and then joins the
    /// member, so a member whose construct failed rolls the container back.
    /// A failed add undoes its attach before its attempt ends. The walk
    /// counts members only (ADR-0186): it skips a child that is no longer a
    /// member when its turn comes, and ignores the settle result of a child
    /// that stopped being a member while the walk waited on it. `is_member`
    /// answers each membership check from the container's identity index
    /// (#2503), so a check copies no child list. `members` copies the list for
    /// the snapshot and for each late scan, not once per child.
    pub(crate) fn construct_children<N: VmNode>(
        &self,
        members: Arc<dyn Fn() -> Vec<N> + Send + Sync>,
        is_member: MemberCheck,
        late: LateStarts,
        then: WalkThen<D>,
    ) -> VmxResult<()> {
        // This walk's own scope: an add that registered a record before this
        // point attached a member of the snapshot below.
        let generation = lock(&self.inner).transition_generation;
        let walk = Arc::new(late.begin_walk(generation));
        let member: MemberCheck = {
            let gate = Arc::clone(&late.gate);
            Arc::new(move |child_id| {
                let _gate = lock(&gate);
                is_member(child_id)
            })
        };
        let snapshot = members();
        let visited: HashSet<usize> = snapshot.iter().map(VmNode::id).collect();
        for child in snapshot {
            let member = Arc::clone(&member);
            self.child_step(self.weak_step(move |core| core.construct_member(&child, &member)))?;
        }
        self.child_step(
            self.weak_step(move |core| {
                core.join_late_children(visited, members, member, walk, then)
            }),
        )
    }

    /// One snapshot step of a construct walk. A child that is no longer a
    /// member is skipped (ADR-0186). A member already Constructing (started
    /// by an auto-construct add before this walk began) is joined, not
    /// restarted; a Constructed one passes and a Destructed one is
    /// constructed (spec/02 §6). A construct failure of a child that is no
    /// longer a member does not fail the walk. A `Disposed` child is skipped
    /// with no lifecycle call (spec/02 §6, ADR-0189).
    fn construct_member<N: VmNode>(&self, child: &N, member: &MemberCheck) -> VmxResult<()> {
        if !member(child.id()) || child.status() == ConstructionStatus::Disposed {
            return Ok(());
        }
        if child.status() == ConstructionStatus::Constructing {
            let walk = self.claim_walk_target(child.id())?;
            return self.await_child(
                child,
                ConstructionStatus::Constructed,
                Some(member),
                Some(walk),
            );
        }
        // Claimed before the start call, so a child whose walk waits back on
        // this container is refused here (ADR-0255).
        let walk = self.claim_walk_target(child.id())?;
        // Subscribed before the start call, as in `run_child_transition`, so
        // a node without settle notification is still waited for (ADR-0205).
        let observer = ChildObserver::start(self.hub(), child, ConstructionStatus::Constructing);
        if let Err(error) = child.construct() {
            // Another starter began the construct after the status read: the
            // walk joins it (ADR-0218 rule 6).
            if matches!(error, VmxError::InvalidLifecycleTransition { .. })
                && construct_started(child)
            {
                drop(observer);
                return self.await_child(
                    child,
                    ConstructionStatus::Constructed,
                    Some(member),
                    Some(walk),
                );
            }
            return if member(child.id()) {
                Err(error)
            } else {
                Ok(())
            };
        }
        observer.note_queued_transient();
        self.await_child_observed(
            child,
            ConstructionStatus::Constructed,
            Some(member),
            Some(observer),
            Some(walk),
        )
    }

    /// Scans for the next late member under the container's membership
    /// gate, so it never sees a member whose add has not yet registered its
    /// start record. `then` and every child step run outside the gate. When
    /// no late member remains, the walk runs `then` once, then seals. With
    /// native tracking on, the seal waits until the member walk is over and
    /// the reactions started, so they still see Constructing (R12.1).
    fn join_late_children<N: VmNode>(
        &self,
        mut visited: HashSet<usize>,
        members: Arc<dyn Fn() -> Vec<N> + Send + Sync>,
        member: MemberCheck,
        walk: Arc<LateWalk>,
        then: WalkThen<D>,
    ) -> VmxResult<()> {
        let next = {
            let _gate = lock(&walk.starts.gate);
            next_late_member(&mut visited, &members, &walk)
        };
        let Some((child, record)) = next else {
            walk.starts.run_last_scan_probe();
            then(self)?;
            if !native_tracking_enabled() {
                return self.seal_late_children(visited, members, member, walk);
            }
            let generation = walk.generation;
            let seal = move |core: &Self| core.seal_late_children(visited, members, member, walk);
            self.hold_commit_step(generation, self.weak_step(seal));
            return Ok(());
        };
        let awaited = Arc::clone(&member);
        self.child_step(
            self.weak_step(move |core| core.await_add_then_child(&record, &child, awaited)),
        )?;
        self.child_step(
            self.weak_step(move |core| {
                core.join_late_children(visited, members, member, walk, then)
            }),
        )
    }

    /// Commits the walk or keeps walking (spec/02 §6, spec/06 §5.1). Under
    /// the membership gate, an add either registers its record in this
    /// walk's open scope or reads the container's status. So this step scans
    /// once more: a member an add started meanwhile is joined like a late
    /// member, then the walk seals again. With none left, it flips the core
    /// state to Constructed in the same gated section, so a later add follows
    /// the add-after-Constructed rule, and ends the walk's scope. The
    /// transition then publishes Constructed once, as before. `then` (the
    /// selector) is not run again.
    fn seal_late_children<N: VmNode>(
        &self,
        mut visited: HashSet<usize>,
        members: Arc<dyn Fn() -> Vec<N> + Send + Sync>,
        member: MemberCheck,
        walk: Arc<LateWalk>,
    ) -> VmxResult<()> {
        let next = {
            let _gate = lock(&walk.starts.gate);
            let next = next_late_member(&mut visited, &members, &walk);
            if next.is_none() {
                self.flip_constructed(walk.generation);
                walk.end();
            }
            next
        };
        let Some((child, record)) = next else {
            walk.starts.run_seal_probe();
            drop(walk);
            return Ok(());
        };
        let awaited = Arc::clone(&member);
        self.child_step(
            self.weak_step(move |core| core.await_add_then_child(&record, &child, awaited)),
        )?;
        self.child_step(
            self.weak_step(move |core| core.seal_late_children(visited, members, member, walk)),
        )
    }

    /// Keeps the commit step `step` of the construct `generation` until
    /// [`Self::start_reactions_then_commit`] runs it. Any end of the construct
    /// before that drops it, and a disposal that started stops the walk here
    /// (LIFE-015).
    fn hold_commit_step(&self, generation: u64, step: ChildStep) {
        let unused = {
            let mut inner = lock(&self.inner);
            if inner.transition_generation == generation
                && inner.transitioning
                && !inner.hook_admission_closed
            {
                let stale = Self::open_settle(&mut inner, generation);
                if let Some(settle) = inner.child_settle.as_mut() {
                    settle.commit = Some(step);
                }
                (stale, None)
            } else {
                (None, Some(step))
            }
        };
        drop(unused);
    }

    /// Flips a sealed construct walk's container to Constructed without
    /// publishing; the transition publishes it when it completes. Called
    /// under the container's membership gate. `status` and `is_constructed`
    /// commit with the flip, so a computed that is read before the
    /// publication agrees with the getter; the publication settles them
    /// (R15.2).
    fn flip_constructed(&self, generation: u64) {
        {
            let mut inner = lock(&self.inner);
            if inner.transition_generation != generation
                || !inner.transitioning
                || inner.status != ConstructionStatus::Constructing
                || inner.hook_admission_closed
            {
                return;
            }
            inner.status = ConstructionStatus::Constructed;
        }
        let nodes = status_nodes(
            ConstructionStatus::Constructing,
            ConstructionStatus::Constructed,
        );
        crate::reactive::commit_ahead(self, nodes);
    }

    /// Holds the container transition until the add attempt behind `record`
    /// is done, then joins `child` like [`Self::await_child`]. A child that
    /// is no longer a member by then, such as one a failed add undid, does
    /// not change the container (ADR-0186).
    fn await_add_then_child<N: VmNode>(
        &self,
        record: &Arc<StartRecord>,
        child: &N,
        member: MemberCheck,
    ) -> VmxResult<()> {
        // Claimed before the wait, so a late child whose walk waits back on
        // this container is refused here (ADR-0255). The claim ends with the
        // wait, on the record callback or on the join.
        let walk = self.claim_walk_target(child.id())?;
        let (generation, stale) = {
            let mut inner = lock(&self.inner);
            let generation = inner.transition_generation;
            if !inner.transitioning || inner.status == ConstructionStatus::Disposed {
                return Ok(());
            }
            (generation, Self::begin_child_wait(&mut inner, generation))
        };
        drop(stale);
        // The record's waiter holds the core weakly: the record can outlive
        // the container (#750).
        let core = self.downgrade();
        let awaited = child.clone();
        let awaited_member = Arc::clone(&member);
        let resumed_walk = walk.clone();
        if record.when_done(Box::new(move || {
            if let Some(core) = core.upgrade() {
                core.resume_walk(move |core| {
                    core.join_after_add(generation, &awaited, awaited_member, resumed_walk);
                });
            }
        })) {
            return Ok(());
        }
        {
            let mut inner = lock(&self.inner);
            if let Some(settle) = inner.child_settle.as_mut() {
                if settle.generation == generation {
                    settle.waiting = false;
                }
            }
        }
        self.await_child(
            child,
            ConstructionStatus::Constructed,
            Some(&member),
            Some(walk),
        )
    }

    /// Marks this transition's settle as waiting on a child, replacing a
    /// stale settle of an older transition. Returns the stale settle, so the
    /// caller drops its queued steps after releasing the core guard.
    fn begin_child_wait(inner: &mut ComponentCoreInner<D>, generation: u64) -> Option<ChildSettle> {
        let stale = Self::open_settle(inner, generation);
        if let Some(settle) = inner.child_settle.as_mut() {
            settle.waiting = true;
        }
        stale
    }

    /// Makes the settle of the transition `generation` unless there is one, and
    /// returns a stale settle of an older transition that it replaced.
    fn open_settle(inner: &mut ComponentCoreInner<D>, generation: u64) -> Option<ChildSettle> {
        let current = inner
            .child_settle
            .as_ref()
            .is_some_and(|settle| settle.generation == generation);
        if current {
            return None;
        }
        inner.child_settle.replace(ChildSettle::new(generation))
    }

    /// Continues a walk that waited for an add: joins `child`, keeping the
    /// transition waiting until it settles.
    fn join_after_add<N: VmNode>(
        &self,
        generation: u64,
        child: &N,
        member: MemberCheck,
        walk: WalkEdge,
    ) {
        {
            let inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return;
            }
        }
        if self.watch_child(
            generation,
            child,
            ConstructionStatus::Constructed,
            Some(Arc::clone(&member)),
            Some(walk.clone()),
        ) {
            return;
        }
        // The walk no longer waits on the child, so its claim ends before the
        // walk moves on (ADR-0255).
        drop(walk);
        {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return;
            }
            if let Some(settle) = inner.child_settle.as_mut() {
                settle.waiting = false;
            }
        }
        if child.status() == ConstructionStatus::Constructing {
            // A node without settle notification is accepted in flight, as
            // `await_child` does.
            self.advance_children(generation, false);
            return;
        }
        self.after_child_settled(
            generation,
            walk_child_result(child, ConstructionStatus::Constructed, Some(&member)),
        );
    }

    /// Runs one child's transition. A walk skips a child that is `Disposed`
    /// when it reaches it and calls no lifecycle operation on it (spec/02
    /// §6, ADR-0189). A construct or destruct refused because another thread
    /// started the same transition after the walk read the status is joined
    /// (ADR-0218 rule 6, ADR-0227).
    fn run_child_transition<N: VmNode>(
        &self,
        child: &N,
        operation: LifecycleOperation,
    ) -> VmxResult<()> {
        if operation != LifecycleOperation::Dispose
            && child.status() == ConstructionStatus::Disposed
        {
            return Ok(());
        }
        let (transient, expected) = match operation {
            LifecycleOperation::Construct => (
                ConstructionStatus::Constructing,
                ConstructionStatus::Constructed,
            ),
            LifecycleOperation::Destruct => (
                ConstructionStatus::Destructing,
                ConstructionStatus::Destructed,
            ),
            LifecycleOperation::Dispose => return child.dispose(),
        };
        // Claimed before the start or join, so a child whose walk waits back
        // on this component is refused here (ADR-0255).
        let walk = self.claim_walk_target(child.id())?;
        // Subscribed before the start call, so it sees the child's transient
        // status when the child publishes on this container's hub.
        let observer = ChildObserver::start(self.hub(), child, transient);
        let started = match operation {
            LifecycleOperation::Construct => child.construct(),
            _ => child.destruct(),
        };
        match started {
            // A refusal from Destructing is a destruct in flight. A refusal
            // from Disposed is the inline dispose cascade (spec/02 §7.2,
            // LIFE-021): the child reads Destructed during it, and the walk
            // keeps that error.
            Err(VmxError::InvalidLifecycleTransition {
                from: ConstructionStatus::Destructing,
                ..
            }) if operation == LifecycleOperation::Destruct && destruct_started(child) => {
                // Another starter began the destruct after the walk read the
                // status: the walk joins it (ADR-0218 rule 6, ADR-0227).
                drop(observer);
                self.await_child(child, expected, None, Some(walk))
            }
            // A refusal from Constructing is a construct that another starter
            // began after the walk read the status: the walk joins it, as it
            // joins a raced destruct (ADR-0218 rule 6, ADR-0227 §5).
            Err(VmxError::InvalidLifecycleTransition {
                from: ConstructionStatus::Constructing,
                ..
            }) if operation == LifecycleOperation::Construct && construct_started(child) => {
                drop(observer);
                self.await_child(child, expected, None, Some(walk))
            }
            result => {
                result?;
                observer.note_queued_transient();
                self.await_child_observed(child, expected, None, Some(observer), Some(walk))
            }
        }
    }

    /// Holds the container transition until `child`, already started, settles
    /// at `expected`; fails it when the child settled anywhere else. With
    /// `member`, a construct walk's check, a child that is no longer a member
    /// when it settles does not fail the transition (ADR-0186).
    fn await_child<N: VmNode>(
        &self,
        child: &N,
        expected: ConstructionStatus,
        member: Option<&MemberCheck>,
        walk: Option<WalkEdge>,
    ) -> VmxResult<()> {
        self.await_child_observed(child, expected, member, None, walk)
    }

    /// [`Self::await_child`] with the hub observer of a child this
    /// container started. The observer is the fallback for a node without
    /// settle notification.
    fn await_child_observed<N: VmNode>(
        &self,
        child: &N,
        expected: ConstructionStatus,
        member: Option<&MemberCheck>,
        observer: Option<ChildObserver>,
        walk: Option<WalkEdge>,
    ) -> VmxResult<()> {
        let (generation, stale) = {
            let mut inner = lock(&self.inner);
            let generation = inner.transition_generation;
            if !inner.transitioning || inner.status == ConstructionStatus::Disposed {
                return Ok(());
            }
            (generation, Self::begin_child_wait(&mut inner, generation))
        };
        drop(stale);
        if self.watch_child(generation, child, expected, member.cloned(), walk.clone()) {
            return Ok(());
        }
        let in_flight = match expected {
            ConstructionStatus::Constructed => ConstructionStatus::Constructing,
            _ => ConstructionStatus::Destructing,
        };
        // A node that does not forward `when_lifecycle_settled` is watched
        // on this container's hub when the container started it and the hub
        // delivered or queued its transient status (ADR-0205).
        if let Some(observer) = observer {
            if child.status() == in_flight
                && self.watch_observed(generation, child, expected, member.cloned(), observer, walk)
            {
                return Ok(());
            }
        }
        {
            let mut inner = lock(&self.inner);
            if let Some(settle) = inner.child_settle.as_mut() {
                if settle.generation == generation {
                    settle.waiting = false;
                }
            }
        }
        // Otherwise the container cannot learn when the node's transition
        // settles (it joined a node already in flight, or the node publishes
        // on another hub). It accepts the node while it is still in flight
        // rather than wait without limit.
        if child.status() == in_flight {
            return Ok(());
        }
        walk_child_result(child, expected, member)
    }

    /// Like [`Self::watch_child`], with `observer` in place of the child's
    /// settle hook. The awaited check owns the observer, so its subscription
    /// ends when the check runs or the settle is dropped.
    fn watch_observed<N: VmNode>(
        &self,
        generation: u64,
        child: &N,
        expected: ConstructionStatus,
        member: Option<MemberCheck>,
        observer: ChildObserver,
        walk: Option<WalkEdge>,
    ) -> bool {
        let ChildObserver {
            state,
            subscription,
            ..
        } = observer;
        let awaited_child = child.clone();
        let awaited: AwaitedChild = Box::new(move || {
            drop(subscription);
            let result = walk_child_result(&awaited_child, expected, member.as_ref());
            // The walk stops waiting on the child once it settled (ADR-0255).
            drop(walk);
            result
        });
        let displaced = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                drop(inner);
                drop(awaited);
                return true;
            }
            inner
                .child_settle
                .as_mut()
                .and_then(|settle| settle.awaited.replace(awaited))
        };
        drop(displaced);
        let (callback, wait) = self.settle_continuation(generation);
        if ChildObserver::arm(&state, callback) {
            self.end_settle_registration(&wait, generation);
            return true;
        }
        let unused = {
            let mut inner = lock(&self.inner);
            inner
                .child_settle
                .as_mut()
                .filter(|settle| settle.generation == generation)
                .and_then(|settle| settle.awaited.take())
        };
        drop(unused);
        false
    }

    /// Registers this transition's settle callback on `child`. The container
    /// keeps the awaited child and the callback holds the core weakly, so
    /// neither the child nor the container keeps itself alive while the
    /// child never settles (#750). Returns `false`, keeping nothing, when
    /// `child` has no transition in flight or no settle notification; `true`
    /// also when this transition is no longer current, as there is nothing
    /// left to wait for.
    fn watch_child<N: VmNode>(
        &self,
        generation: u64,
        child: &N,
        expected: ConstructionStatus,
        member: Option<MemberCheck>,
        walk: Option<WalkEdge>,
    ) -> bool {
        let awaited_child = child.clone();
        let awaited: AwaitedChild = Box::new(move || {
            let result = walk_child_result(&awaited_child, expected, member.as_ref());
            // The walk stops waiting on the child once it settled (ADR-0255).
            drop(walk);
            result
        });
        let displaced = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                drop(inner);
                drop(awaited);
                return true;
            }
            inner
                .child_settle
                .as_mut()
                .and_then(|settle| settle.awaited.replace(awaited))
        };
        drop(displaced);
        let (callback, wait) = self.settle_continuation(generation);
        if child.when_lifecycle_settled(callback) {
            self.end_settle_registration(&wait, generation);
            return true;
        }
        let unused = {
            let mut inner = lock(&self.inner);
            inner
                .child_settle
                .as_mut()
                .filter(|settle| settle.generation == generation)
                .and_then(|settle| settle.awaited.take())
        };
        drop(unused);
        false
    }

    /// The settle callback of a child wait, and the state that tells whether
    /// it ran while its registration was still running. Such a wait ended at
    /// once: the registering thread continues the walk when the registration
    /// returns (see [`Self::end_settle_registration`]). A later callback
    /// resumes the walk on this component's foreground (ADR-0218 rule 3).
    fn settle_continuation(&self, generation: u64) -> (LifecycleSettleCallback, Arc<AtomicU8>) {
        let wait = Arc::new(AtomicU8::new(WAIT_REGISTERING));
        let state = Arc::clone(&wait);
        let core = self.downgrade();
        let callback: LifecycleSettleCallback = Box::new(move || {
            let core = core.upgrade();
            if let Some(core) = &core {
                core.check_awaited_child(generation);
            }
            if state
                .compare_exchange(
                    WAIT_REGISTERING,
                    WAIT_ENDED_AT_ONCE,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_ok()
            {
                return;
            }
            if let Some(core) = core {
                core.resume_walk(move |core| core.child_settled(generation));
            }
        });
        (callback, wait)
    }

    /// Ends the registration of a settle callback from
    /// [`Self::settle_continuation`]. When the callback already ran, the wait
    /// ended at once, so the walk continues on this thread.
    fn end_settle_registration(&self, wait: &AtomicU8, generation: u64) {
        if wait
            .compare_exchange(
                WAIT_REGISTERING,
                WAIT_PENDING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            self.child_settled(generation);
        }
    }

    /// Continues a walk that waited and did not continue at once: `resume`
    /// runs on this component's foreground dispatcher, not in the callback of
    /// the child or the add that ended the wait (spec/02 §6, ADR-0218 rule
    /// 3). The queued action holds the component weakly (#750).
    fn resume_walk(&self, resume: impl FnOnce(&Self) + Send + 'static) {
        let core = self.downgrade();
        self.dispatch(Box::new(move || {
            if let Some(core) = core.upgrade() {
                resume(&core);
            }
        }));
    }

    /// Checks the child that this transition waits on, on the thread that
    /// ended the child's transition. A lifecycle call that waits for that end
    /// cannot change the child's status before the check (spec/02 §2.4).
    fn check_awaited_child(&self, generation: u64) {
        let awaited = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return;
            }
            inner
                .child_settle
                .as_mut()
                .and_then(|settle| settle.awaited.take())
        };
        // The check consumes the awaited child, outside the core guard.
        let Some(result) = awaited.map(|awaited| awaited()) else {
            return;
        };
        if let Some(settle) = lock(&self.inner)
            .child_settle
            .as_mut()
            .filter(|settle| settle.generation == generation)
        {
            settle.checked = Some(result);
        }
    }

    /// Continues the walk after the child that this transition waits on
    /// settled.
    fn child_settled(&self, generation: u64) {
        let result = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return;
            }
            let Some(settle) = inner.child_settle.as_mut() else {
                return;
            };
            // The wait stays marked until here, so a walk that ends its own
            // action meanwhile defers to this settle. Clearing the wait before
            // the check let that walk publish success and drop a failure found
            // by the check (ADR-0227 §2.8).
            settle.checked.take().unwrap_or(Ok(()))
        };
        if result.is_ok() {
            let mut inner = lock(&self.inner);
            if let Some(settle) = inner
                .child_settle
                .as_mut()
                .filter(|settle| settle.generation == generation)
            {
                settle.waiting = false;
            }
        }
        // A failure is recorded by `fail_children`, which also clears the wait.
        self.after_child_settled(generation, result);
    }

    fn after_child_settled(&self, generation: u64, result: VmxResult<()>) {
        match result {
            Ok(()) => self.advance_children(generation, false),
            Err(error) => self.fail_children(generation, error),
        }
    }

    fn settle_is_current(&self, inner: &ComponentCoreInner<D>, generation: u64) -> bool {
        inner.transition_generation == generation
            && inner.transitioning
            && inner.status != ConstructionStatus::Disposed
            && inner
                .child_settle
                .as_ref()
                .is_some_and(|settle| settle.generation == generation)
    }

    /// Runs queued child steps until one waits again; once the queue drains
    /// after the container's own action returned, publishes the terminal
    /// status. Only one thread drains at a time: a continuation arriving
    /// while another drains leaves the queue to that drainer.
    fn advance_children(&self, generation: u64, mut resuming: bool) {
        loop {
            let step = {
                let mut inner = lock(&self.inner);
                if !self.settle_is_current(&inner, generation) {
                    return;
                }
                let Some(settle) = inner.child_settle.as_mut() else {
                    return;
                };
                if settle.draining && !resuming {
                    return;
                }
                settle.draining = false;
                if settle.waiting {
                    return;
                }
                match settle.queue.pop_front() {
                    Some(step) => {
                        settle.draining = true;
                        step
                    }
                    None => {
                        if settle.armed && !settle.failed {
                            break;
                        }
                        return;
                    }
                }
            };
            resuming = true;
            let result = catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|_| {
                Err(VmxError::Other("child lifecycle step panicked".to_string()))
            });
            if let Err(error) = result {
                self.fail_children(generation, error);
                return;
            }
        }
        self.settle_children(generation, None);
    }

    /// Records a child failure. Once the container's action has returned
    /// (armed) it settles the transition now; while the action still runs it
    /// is kept, and the remaining child steps dropped, until the action
    /// returns, so the container publishes exactly one terminal status.
    fn fail_children(&self, generation: u64, error: VmxError) {
        let (error, dropped) = {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return;
            }
            let Some(settle) = inner.child_settle.as_mut() else {
                return;
            };
            if settle.failed {
                return;
            }
            if settle.armed {
                (Some(error), VecDeque::new())
            } else {
                settle.failure = Some(error);
                settle.failed = true;
                settle.waiting = false;
                settle.draining = false;
                (None, std::mem::take(&mut settle.queue))
            }
        };
        drop(dropped);
        if let Some(error) = error {
            self.settle_children(generation, Some(error));
        }
    }

    /// Hands the terminal publication to the settle continuation when a
    /// child step is still pending after the container's action returned,
    /// or applies a child failure recorded while the action ran, on the
    /// calling thread.
    fn defer_until_children_settle(&self, generation: u64) -> bool {
        match self.arm_children_settle(generation) {
            ChildWalkOutcome::Settled => false,
            ChildWalkOutcome::Deferred => true,
            ChildWalkOutcome::Failed(error) => {
                self.settle_children(generation, Some(error));
                true
            }
        }
    }

    /// Arms the settle continuation once the container's action returned.
    /// A child failure recorded while the action ran is returned, and the
    /// caller publishes the rollback; the settle stays marked failed, so no
    /// other path publishes a terminal status in the meantime.
    fn arm_children_settle(&self, generation: u64) -> ChildWalkOutcome {
        let mut inner = lock(&self.inner);
        let pending = self.settle_is_current(&inner, generation)
            && inner.child_settle.as_ref().is_some_and(ChildSettle::busy);
        match inner.child_settle.as_mut() {
            Some(settle) if pending => {
                settle.armed = true;
                settle
                    .failure
                    .take()
                    .map_or(ChildWalkOutcome::Deferred, ChildWalkOutcome::Failed)
            }
            // The commit step that the walk held stays for the caller.
            Some(settle) if settle.generation == generation && settle.commit.is_some() => {
                ChildWalkOutcome::Settled
            }
            _ => {
                let cleared = inner.child_settle.take();
                drop(inner);
                drop(cleared);
                ChildWalkOutcome::Settled
            }
        }
    }

    /// Publishes a deferred container transition's terminal status: the
    /// target on success, the rollback status after a child failure. The
    /// failure reaches `background_errors`, as for a failing background
    /// hook. Disposal or a newer transition suppresses both.
    fn settle_children(&self, generation: u64, mut error: Option<VmxError>) {
        let (hub, errors, current) = {
            let inner = lock(&self.inner);
            (
                inner.hub.clone(),
                inner.background_errors.clone(),
                self.settle_is_current(&inner, generation),
            )
        };
        // R13.1 step 5: a construct that settles starts its reactions before
        // its commit step and before Constructed is published; a failure
        // rolls it back.
        if error.is_none() && current {
            error = self.start_reactions_or_fail(generation);
            let inner = lock(&self.inner);
            let waits = inner.child_settle.as_ref().is_some_and(ChildSettle::busy);
            if error.is_none() && waits && self.settle_is_current(&inner, generation) {
                // The commit step joined a late child: its settle returns here.
                return;
            }
        } else if current {
            // A late child failed after the reactions started.
            self.stop_reactions_of_construct(generation);
        }
        let emission = error.as_ref().and_then(|_| errors.begin_emission());
        // A queued step can own the last handle to a view-model, whose drop
        // locks the hub; drop the cleared settle only after `send_status`
        // releases the hub and core locks.
        let mut cleared = None;
        let published = self.send_status(&hub, || {
            let mut inner = lock(&self.inner);
            if !self.settle_is_current(&inner, generation) {
                return (false, None);
            }
            if inner.hook_admission_closed {
                // The inline dispose cascade has started: the commit is
                // dropped and the in-flight guard is cleared (spec/02 §7.2,
                // rule 4); dispose publishes Disposed.
                inner.transitioning = false;
                return (false, None);
            }
            // A sealed construct walk already flipped the state to
            // Constructed (see `seal_late_children`).
            let settled = match (inner.status, error.is_some()) {
                (ConstructionStatus::Constructing, false)
                | (ConstructionStatus::Constructed, false)
                | (ConstructionStatus::Destructing, true) => ConstructionStatus::Constructed,
                _ => ConstructionStatus::Destructed,
            };
            cleared = inner.child_settle.take();
            inner.settle(settled);
            (
                true,
                Some(Message::ConstructionStatusChanged(
                    ConstructionStatusChangedMessage {
                        sender_id: inner.id,
                        sender_name: inner.name.clone(),
                        status: settled,
                    },
                )),
            )
        });
        if published {
            if let Some(error) = error {
                errors.send(error);
            }
        }
        drop(emission);
        drop(cleared);
        self.release_settle_waiters();
    }

    pub(crate) fn hub(&self) -> MessageHub {
        lock(&self.inner).hub.clone()
    }

    /// Detaches the core from its injected hub, so later lifecycle and
    /// property publications go to a disposed no-op hub instead.
    pub(crate) fn detach_hub(&self) {
        lock(&self.inner).hub = NullMessageHub::hub();
    }

    pub(crate) fn own<F>(&self, cleanup: F)
    where
        F: FnOnce() + Send + 'static,
    {
        let cleanup = {
            let mut inner = lock(&self.inner);
            if inner.status == ConstructionStatus::Disposed {
                Some(Box::new(cleanup) as OwnedCleanup)
            } else {
                inner.owned_cleanups.push(Box::new(cleanup));
                None
            }
        };
        if let Some(cleanup) = cleanup {
            let _ = catch_unwind(AssertUnwindSafe(cleanup));
        }
    }

    /// The number of `own()` cleanups that disposal will run (tests only).
    #[cfg(test)]
    pub(crate) fn owned_cleanup_count(&self) -> usize {
        lock(&self.inner).owned_cleanups.len()
    }

    /// Disposal starts at the `dispose()` call, before anything is disposed,
    /// also when a membership transaction defers the rest of the disposal
    /// (R13.3 step 1): from here nothing is registered or activated, and no
    /// reaction runs, starts or registers (R3.4, R4.3, R12.2). Each
    /// `dispose()` entry calls it first; the disposal entries below set the
    /// flag too.
    ///
    /// The first call then tears the reactions that started down, last in
    /// first out, while the children and members that they used are still
    /// alive (R13.3 step 2). Hook admission is closed while they are torn
    /// down, so a lifecycle call from a cleanup fails as during the inline
    /// cascade (spec/02 §7.2). It stays closed when a hook runs on another
    /// thread: a hook that returns meanwhile then publishes no status, and
    /// Disposed is the next one (R13.4).
    pub(crate) fn start_reactive_disposal(&self) {
        let first = {
            let mut inner = lock(&self.inner);
            let first = !inner.reactive.disposal_started();
            inner.reactive.start_disposal();
            first
        };
        if !first || !native_tracking_enabled() {
            return;
        }
        let reopens = {
            let tears_down = crate::reactive::has_started_reactions(self);
            let mut inner = lock(&self.inner);
            let current = thread::current().id();
            let foreign = inner
                .active_hook_owner
                .is_some_and(|owner| owner != current);
            let close = (tears_down || foreign)
                && !inner.hook_admission_closed
                && inner.status != ConstructionStatus::Disposed;
            inner.hook_admission_closed |= close;
            close && !foreign
        };
        crate::reactive::tear_down_reactions(self);
        // Only the teardown runs with admission closed: the disposal closes it
        // where spec/02 §7.2 says, also a container disposal that a
        // membership transaction defers.
        if reopens {
            let mut inner = lock(&self.inner);
            if inner.status != ConstructionStatus::Disposed {
                inner.hook_admission_closed = false;
            }
        }
    }

    /// Disposes the component and then runs `terminal`, the wrapper's own
    /// last teardown step (its commands, spec/02 §7). `terminal` runs only
    /// after the dispose hook, owned resources, and streams finish: on this
    /// thread when it completes the disposal, otherwise on the thread that
    /// does, whether that finishes a disposal deferred behind an admitted hook
    /// (§2.4) or is a concurrent disposer whose hook is still running.
    pub(crate) fn dispose_then(&self, terminal: impl FnOnce() + Send + 'static) -> VmxResult<()> {
        {
            let mut inner = lock(&self.inner);
            inner.reactive.start_disposal();
            inner.terminal_cleanups.push(Box::new(terminal));
        }
        self.finish_dispose()
    }

    /// Disposes a container or a leaf with members like
    /// [`Self::dispose_then`], with `cascade`, its child or member disposals,
    /// at the admitted-hook boundary (spec/02 §2.4, §7.1, LIFE-015). Hook
    /// admission closes first. With no hook admitted on another thread,
    /// `cascade` runs now, before this core publishes `Disposed` (LIFE-013,
    /// LIFE-018): this is the inline cascade, during which a construct,
    /// destruct, or reconstruct fails as from `Disposed` and no
    /// status other than `Disposed` commits (spec/02 §7.2, LIFE-021).
    /// Otherwise this core publishes `Disposed`, and `cascade` runs after
    /// that hook returns. It runs on this thread after its wait, or on the
    /// hook's thread when the wait would close a cycle. The owner calls this
    /// once, and it is the core's only disposal; a leaf without members uses
    /// [`Self::dispose_then`] and closes no admission.
    pub(crate) fn dispose_with_cascade_then(
        &self,
        cascade: DisposalCascade,
        terminal: impl FnOnce() + Send + 'static,
    ) -> VmxResult<()> {
        let now = {
            let mut inner = lock(&self.inner);
            inner.reactive.start_disposal();
            inner.terminal_cleanups.push(Box::new(terminal));
            inner.hook_admission_closed = true;
            match inner.active_hook_owner {
                Some(owner) if owner != thread::current().id() => {
                    inner.disposal_cascade = Some(cascade);
                    None
                }
                _ => Some(cascade),
            }
        };
        let mut first_failure = now.and_then(run_disposal_cascade);
        retain_first_failure(&mut first_failure, || self.finish_dispose());
        finish_with_first_failure(first_failure)
    }

    /// Disposes a container like [`Self::dispose_with_cascade_then`], with
    /// its registered members (spec/02 §7.1) disposed after `children`, the
    /// container's own child cascade (ADR-0179). The members are taken when
    /// the disposal starts, so a member registered later is disposed by its
    /// registration. The owner calls this once, behind its own disposal
    /// guard.
    pub(crate) fn dispose_container_then(
        &self,
        children: DisposalCascade,
        terminal: impl FnOnce() + Send + 'static,
    ) -> VmxResult<()> {
        let members = self.begin_member_disposal().unwrap_or_default();
        // The cascade can be stored on the core behind a running hook, so it
        // holds the core weakly (#750).
        let core = self.downgrade();
        self.dispose_with_cascade_then(
            Box::new(move || {
                let mut first_failure = run_disposal_cascade(children);
                for member in members {
                    retain_first_failure(&mut first_failure, member);
                }
                if let Some(core) = core.upgrade() {
                    core.finish_member_disposal();
                }
                first_failure
            }),
            terminal,
        )
    }

    fn finish_dispose(&self) -> VmxResult<()> {
        if crate::reactive::defers_send(self) {
            // R13.4: Disposed goes behind the queued announcements, and the
            // disposal goes on after it, on the thread that delivers them.
            // That thread does not wait for a hook of another one.
            let core = self.clone();
            crate::reactive::send_in_order(self, move || {
                lock(&core.inner).hook_ends_disposal = true;
                let _reported_nowhere = core.finish_dispose_now();
            });
            return Ok(());
        }
        self.finish_dispose_now()
    }

    fn finish_dispose_now(&self) -> VmxResult<()> {
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.transition(LifecycleOperation::Dispose)
        }));
        if lock(&self.inner).disposal_complete {
            self.run_terminal_cleanups();
        }
        let cleared = catch_unwind(AssertUnwindSafe(|| self.report_disposal_to_parent()));
        let left = catch_unwind(AssertUnwindSafe(|| self.report_disposal_to_owner()));
        match (result, cleared, left) {
            (Err(payload), _, _) | (Ok(_), Err(payload), _) | (Ok(_), Ok(_), Err(payload)) => {
                resume_unwind(payload)
            }
            (Ok(result), Ok(cleared), Ok(())) => result.and(cleared),
        }
    }

    /// R11.5: a member registered with `member()` reports its `Disposed`
    /// publication to its owner once, whoever disposed it, and leaves the
    /// owner: its owner link, the owner's member list and the owner's
    /// disposal list. A member that only `own_member` registered keeps its
    /// registration (ADR-0236 §2.1 rule 5). No lock is held while the owner
    /// forgets it.
    fn report_disposal_to_owner(&self) {
        if !crate::reactive::members_registered() {
            return;
        }
        let id = {
            let inner = lock(&self.inner);
            if inner.status != ConstructionStatus::Disposed {
                return;
            }
            inner.id
        };
        let owner = {
            let mut owners = lock(member_owners());
            match owners.get(&id) {
                Some(owner) if owner.lifecycle => owners.remove(&id),
                _ => None,
            }
        };
        if let Some(owner) = owner {
            owner.owner.member_disposed(id);
        }
    }

    /// Reports the `Disposed` publication to the owner once, after it was
    /// published and before `dispose()` returns, so a composite clears a
    /// disposed `current` child (spec/06 §4.3 rule 9, ADR-0189). No lock is
    /// held while the owner clears.
    fn report_disposal_to_parent(&self) -> VmxResult<()> {
        let report = {
            let mut inner = lock(&self.inner);
            if inner.status != ConstructionStatus::Disposed || inner.disposal_reported {
                None
            } else {
                inner.disposal_reported = true;
                inner.parent.clone().map(|parent| (inner.id, parent))
            }
        };
        report.map_or(Ok(()), |(id, parent)| parent.child_disposed(id))
    }

    fn complete_disposal(&self) {
        // Release the stored hooks once disposal completes (ADR-0289). They are
        // dropped after the lock is released, because their captures may run
        // `Drop` code.
        let hooks = {
            let mut inner = lock(&self.inner);
            inner.disposal_complete = true;
            (
                inner.on_construct.take(),
                inner.on_destruct.take(),
                inner.on_dispose.take(),
            )
        };
        drop(hooks);
        self.run_terminal_cleanups();
    }

    /// Reports whether disposal has completed, so a setter can drop a closure
    /// that it stored concurrently with the terminal release (ADR-0289).
    pub(crate) fn is_disposal_complete(&self) -> bool {
        lock(&self.inner).disposal_complete
    }

    fn run_terminal_cleanups(&self) {
        let cleanups = std::mem::take(&mut lock(&self.inner).terminal_cleanups);
        for cleanup in cleanups {
            let _ = catch_unwind(AssertUnwindSafe(cleanup));
        }
    }

    pub(crate) fn dispose_owned(&self) {
        let resources = {
            let mut inner = lock(&self.inner);
            std::mem::take(&mut inner.owned_cleanups)
        };
        for cleanup in resources.into_iter().rev() {
            let _ = catch_unwind(AssertUnwindSafe(cleanup));
        }
    }

    pub(crate) fn set_parent_id(&self, parent_id: Option<usize>) {
        let mut inner = lock(&self.inner);
        inner.parent = None;
        inner.legacy_parent_id = parent_id;
    }

    pub(crate) fn parent_id(&self) -> Option<usize> {
        let inner = lock(&self.inner);
        inner
            .parent
            .as_ref()
            .and_then(ParentHandle::id)
            .or(inner.legacy_parent_id)
    }

    pub(crate) fn set_parent_handle(&self, parent: Option<ParentHandle>) {
        let adopted = parent.is_some();
        let (changed, id) = {
            let mut inner = lock(&self.inner);
            let changed = !Self::same_parent(inner.parent.as_ref(), parent.as_ref());
            inner.parent = parent;
            inner.legacy_parent_id = None;
            (changed, inner.id)
        };
        if adopted {
            // A container reaches its child's core by id (R4.1 step 2, R4.2 c).
            crate::reactive::register_child(self, id);
        }
        // A changed link re-raises the selection commands after the lock is free (ADR-0242).
        if changed {
            self.raise_selection_inputs();
        }
    }

    fn same_parent(left: Option<&ParentHandle>, right: Option<&ParentHandle>) -> bool {
        match (left, right) {
            (None, None) => true,
            (Some(left), Some(right)) => Weak::ptr_eq(&left.inner, &right.inner),
            _ => false,
        }
    }

    /// The private hub that carries the selection-input notification (ADR-0242).
    pub(crate) fn selection_inputs_hub(&self) -> MessageHub {
        lock(&self.inner).selection_inputs.clone()
    }

    /// Sends one selection-input notification to the selection commands. It
    /// runs after the core lock is released, and sends nothing once the VM is
    /// disposed (ADR-0242).
    fn raise_selection_inputs(&self) {
        let (sender_id, sender_name, hub) = {
            let inner = lock(&self.inner);
            if inner.status == ConstructionStatus::Disposed {
                return;
            }
            (inner.id, inner.name.clone(), inner.selection_inputs.clone())
        };
        crate::selection_inputs::queue(Box::new(move || {
            hub.send(Message::Custom {
                sender_id,
                sender_name,
                name: "selection_inputs".to_string(),
            });
        }));
    }

    pub(crate) fn parent_handle(&self) -> Option<ParentHandle> {
        let mut inner = lock(&self.inner);
        if inner
            .parent
            .as_ref()
            .is_some_and(|parent| !parent.is_alive())
        {
            inner.parent = None;
        }
        inner.parent.clone()
    }

    pub(crate) fn property_changed_stream(&self) -> PropertyChangedStream {
        let stream = lock(&self.inner).property_changed.clone();
        let core = self.downgrade();
        // R4.2 (b): the first subscription to the VM-local surface activates.
        stream.on_first_subscribe(move || {
            if let Some(core) = core.upgrade() {
                activate_core(&core);
            }
        });
        stream
    }

    /// Runs `f` on this component's reactive part, under the core lock: `f`
    /// must run no user code.
    pub(crate) fn with_reactive<R>(&self, f: impl FnOnce(&mut CoreReactive) -> R) -> R {
        f(&mut lock(&self.inner).reactive)
    }

    /// The local trigger that built-in commands subscribe to. It fires after
    /// each published construction status, and never through the hub (#1608).
    pub(crate) fn status_trigger(&self) -> PropertyChangedStream {
        lock(&self.inner).status_trigger.clone()
    }

    /// The helper: the hub `PropertyChanged`, then the local name. With
    /// native tracking on it is a library publication (R15.2) whose
    /// deliveries run untracked (R5.8). A call that the graph did not make
    /// first delivers this view-model's queued announcements (R9.8), and in
    /// development it reports a registered name (R19.3); inside an evaluation
    /// frame it still delivers and reports the write error (R16.7).
    pub(crate) fn notify_property_changed(&self, property_name: impl Into<Cow<'static, str>>) {
        self.notify_property_changed_by(0, property_name);
    }

    /// The helper, called by the decorator of layer `layer` around this
    /// view-model, or by the view-model itself with 0 (R15.3).
    pub(crate) fn notify_property_changed_by(
        &self,
        layer: usize,
        property_name: impl Into<Cow<'static, str>>,
    ) {
        let property_name = property_name.into();
        if !native_tracking_enabled() {
            return self.notify_now(property_name);
        }
        let core = self.clone();
        crate::reactive::send_in_order(self, move || core.notify_tracked(layer, property_name));
    }

    fn notify_tracked(&self, layer: usize, property_name: Cow<'static, str>) {
        // The graph's own announcement is neither a direct send nor a
        // publication of user code, so it flushes and reports nothing.
        let by_graph = crate::reactive::take_graph_emission(self.identity(), &property_name);
        if !by_graph {
            crate::reactive::report_publication_in_frame(|| self.name());
            crate::reactive::before_helper_call(self, &property_name);
        }
        library_operation(OperationKind::Publication, || {
            // R15.3: an announcement node of the name is one write of this
            // publication, also for the graph's own announcement.
            crate::reactive::commit_emission(self, &property_name, (!by_graph).then_some(layer));
            self.notify_now(property_name);
        });
    }

    fn notify_now(&self, property_name: Cow<'static, str>) {
        let (sender_id, sender_name, hub, local) = {
            let inner = lock(&self.inner);
            if inner.status == ConstructionStatus::Disposed {
                return;
            }
            (
                inner.id,
                inner.name.clone(),
                inner.hub.clone(),
                inner.property_changed.clone(),
            )
        };
        if !local.begin_notification() {
            return;
        }
        let hub_result = catch_unwind(AssertUnwindSafe(|| {
            hub.send(Message::PropertyChanged(PropertyChangedMessage {
                sender_id,
                sender_name,
                property_name: property_name.clone(),
            }));
        }));
        // The stream admitted this call before disposal, so the pair completes
        // even when a hub observer disposes the VM re-entrantly. Subscriber
        // additions/removals during hub delivery still affect the local send.
        local.send_admitted(&property_name);
        local.end_notification();
        if let Err(payload) = hub_result {
            resume_unwind(payload);
        }
    }

    pub(crate) fn dispatch(&self, action: Box<dyn FnOnce() + Send>) {
        let foreground = lock(&self.inner).foreground.clone();
        foreground.dispatch(action);
    }

    /// Whether the view-model is current in its container, a native node
    /// (R15.1).
    pub(crate) fn is_selected(&self) -> bool {
        crate::reactive::track_native(self, "is_current");
        lock(&self.inner).selected
    }

    pub(crate) fn can_select(&self) -> bool {
        let (id, status, parent) = {
            let inner = lock(&self.inner);
            (inner.id, inner.status, inner.parent.clone())
        };
        status == ConstructionStatus::Constructed
            && parent
                .as_ref()
                .is_some_and(|parent| parent.supports_child_selection() && !parent.is_current(id))
    }

    pub(crate) fn can_deselect(&self) -> bool {
        let (id, status, parent) = {
            let inner = lock(&self.inner);
            (inner.id, inner.status, inner.parent.clone())
        };
        status != ConstructionStatus::Disposed
            && parent
                .as_ref()
                .is_some_and(|parent| parent.supports_child_selection() && parent.is_current(id))
    }

    pub(crate) fn select_via_parent(&self) {
        crate::reactive::mutation_or("select()", (), || self.select_through_parent());
    }

    fn select_through_parent(&self) {
        let (id, status, parent) = {
            let inner = lock(&self.inner);
            (inner.id, inner.status, inner.parent.clone())
        };
        if status == ConstructionStatus::Disposed {
            return;
        }
        if let Some(parent) = parent.filter(|parent| parent.supports_child_selection()) {
            let _ = parent.select(id);
        }
    }

    pub(crate) fn deselect_via_parent(&self) {
        crate::reactive::mutation_or("deselect()", (), || self.deselect_through_parent());
    }

    fn deselect_through_parent(&self) {
        let (id, status, parent) = {
            let inner = lock(&self.inner);
            (inner.id, inner.status, inner.parent.clone())
        };
        if status == ConstructionStatus::Disposed {
            return;
        }
        if let Some(parent) = parent.filter(|parent| parent.supports_child_selection()) {
            let _ = parent.deselect(id);
        }
    }

    /// Commits the current flag without publishing it; returns whether it
    /// changed (spec/06 §4.3). On a `Disposed` node a commit to `false` sets
    /// the flag and reports no change to publish, and a commit to `true`
    /// changes nothing (spec/02 §3 invariant 3, ADR-0189).
    ///
    /// With native tracking on, a change commits `is_current` (R15.2): the
    /// container commits it under its gate, inside its selection operation,
    /// which settles it once with `current`.
    pub(crate) fn commit_current_flag(&self, selected: bool) -> bool {
        let changed = Self::commit_selected(&mut lock(&self.inner), selected);
        if changed {
            crate::reactive::commit_native(self, &["is_current"]);
        }
        changed
    }

    fn commit_selected(inner: &mut ComponentCoreInner<D>, selected: bool) -> bool {
        if inner.status == ConstructionStatus::Disposed {
            if !selected {
                inner.selected = false;
            }
            return false;
        }
        if inner.selected == selected {
            false
        } else {
            inner.selected = selected;
            true
        }
    }

    /// Publishes the change of a flag that `commit_current_flag` committed.
    pub(crate) fn publish_current_flag(&self) {
        self.notify_property_changed("is_current");
        self.raise_selection_inputs();
    }

    pub(crate) fn set_current_flag(&self, selected: bool) {
        library_operation(OperationKind::Mutation, || {
            if self.commit_current_flag(selected) {
                self.publish_current_flag();
            }
        });
    }

    /// Whether the view-model is expanded, a native node (R15.1: it
    /// announces on the helper channel).
    pub(crate) fn is_expanded(&self) -> bool {
        crate::reactive::track_native(self, "is_expanded");
        lock(&self.inner).expanded
    }

    /// An expansion change, a library mutation (R5.7, R15.2): refused inside
    /// an evaluation frame, where it changes nothing (R16.7).
    pub(crate) fn set_expanded(&self, expanded: bool) {
        crate::reactive::mutation_or("set_expanded()", (), || self.expand_now(|_| expanded));
    }

    /// Toggles the expansion, as one library mutation that reads the flag
    /// untracked (R5.7).
    pub(crate) fn toggle_expanded(&self) {
        crate::reactive::mutation_or("toggle_expansion()", (), || {
            self.expand_now(|expanded| !expanded);
        });
    }

    /// The queued announcements go first (R9.8), then the flag changes and
    /// `is_expanded` commits before the helper delivers it (R15.2).
    fn expand_now(&self, next: impl FnOnce(bool) -> bool) {
        crate::reactive::flush(self);
        let changed = {
            let mut inner = lock(&self.inner);
            let expanded = next(inner.expanded);
            // A disposed view model's expansion is inert (disposal contract).
            if inner.status == ConstructionStatus::Disposed || inner.expanded == expanded {
                false
            } else {
                inner.expanded = expanded;
                true
            }
        };
        if changed {
            crate::reactive::commit_native(self, &["is_expanded"]);
            self.notify_property_changed("is_expanded");
        }
    }

    /// Registers `completion` to run when the VM-local stream completes, at
    /// the view-model's disposal. It is no subscription, so it does not
    /// activate the view-model (R4.2 b).
    pub(crate) fn on_local_completion(
        &self,
        completion: impl Fn() + Send + Sync + 'static,
    ) -> crate::PropertyChangedSubscription {
        let local = lock(&self.inner).property_changed.clone();
        local.on_complete(completion)
    }
}

// Unit-test instrumentation only: pauses one core's construct or destruct on
// the current thread after its hook released the hook lease and before the
// transition commits (#1167).
#[cfg(test)]
pub(crate) mod commit_pause {
    use std::cell::RefCell;

    type Pause = Box<dyn FnOnce()>;

    thread_local! {
        static PAUSE: RefCell<Option<(usize, Pause)>> = const { RefCell::new(None) };
    }

    /// Runs `pause` once, in the next transition of core `core_id` on this
    /// thread, between the hook and the commit.
    pub(crate) fn arm(core_id: usize, pause: impl FnOnce() + 'static) {
        PAUSE.with(|slot| *slot.borrow_mut() = Some((core_id, Box::new(pause))));
    }

    pub(super) fn run(core_id: usize) {
        let pause = PAUSE.with(|slot| {
            let mut slot = slot.borrow_mut();
            match slot.take() {
                Some((id, pause)) if id == core_id => Some(pause),
                other => {
                    *slot = other;
                    None
                }
            }
        });
        if let Some(pause) = pause {
            pause();
        }
    }
}

#[cfg(test)]
mod commit_after_cascade_tests;

// Unit-test instrumentation only: holds a thread that a wait-for owner has
// just woken, before it removes its own wait edge (#1180, #1183). The hold
// runs without the waited-on lock, so other threads keep running.
#[cfg(test)]
pub(crate) mod wake_hold {
    use super::{lock, HashMap, Mutex, OnceLock, ThreadId};

    type Hold = Box<dyn FnOnce() + Send>;

    static HOLDS: OnceLock<Mutex<HashMap<ThreadId, Hold>>> = OnceLock::new();

    fn holds() -> &'static Mutex<HashMap<ThreadId, Hold>> {
        HOLDS.get_or_init(Mutex::default)
    }

    /// Runs `hold` once, on `thread`, when it next wakes from a recorded
    /// wait-for-owner wait.
    pub(crate) fn arm(thread: ThreadId, hold: impl FnOnce() + Send + 'static) {
        lock(holds()).insert(thread, Box::new(hold));
    }

    pub(crate) fn armed(thread: ThreadId) -> bool {
        HOLDS
            .get()
            .is_some_and(|holds| lock(holds).contains_key(&thread))
    }

    pub(crate) fn run(thread: ThreadId) {
        let hold = lock(holds()).remove(&thread);
        if let Some(hold) = hold {
            hold();
        }
    }
}

#[cfg(test)]
mod wait_graph_tests;
