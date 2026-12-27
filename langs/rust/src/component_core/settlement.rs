//! The end of a transition, and the calls that wait for it (spec/02 §2.4).

use std::cell::Cell;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, ThreadId};

use super::{
    lock, run_settle_waiters, ComponentCore, ConstructionStatus, Dispatcher,
    LifecycleSettleCallback, VmxResult, WeakComponentCore,
};
use crate::sync_support::wait_for_owner;
use crate::wait_for_graph::{waits, Resource};

/// The end of one transition, signalled by the thread that ends it.
#[derive(Default)]
pub(super) struct TransitionEnd {
    state: Mutex<EndState>,
    ready: Condvar,
}

#[derive(Default)]
struct EndState {
    ended: bool,
    waiters: usize,
}

impl TransitionEnd {
    fn resource(&self) -> Resource {
        Resource::TransitionEnd(self as *const Self as usize)
    }

    /// Waits until `owner` ends the transition. Returns `false`, without
    /// waiting, when the wait would close a wait-for cycle.
    pub(super) fn wait(&self, owner: ThreadId) -> bool {
        let mut state = lock(&self.state);
        while !state.ended {
            let refused;
            (state, refused) = wait_for_owner(
                &self.state,
                &self.ready,
                state,
                |state| &mut state.waiters,
                self.resource(),
                owner,
            );
            if refused {
                return false;
            }
        }
        true
    }

    /// Wakes the waiting calls. The edges end first (spec/03 §4.1 rule 4).
    pub(super) fn signal(&self) {
        let mut state = lock(&self.state);
        state.ended = true;
        if state.waiters > 0 {
            waits().release_waiters(self.resource(), &[]);
        }
        self.ready.notify_all();
    }
}

/// Where a `reconstruct` stands that runs a destruct and then a construct.
/// From its admission to the start of its construct phase, no other lifecycle
/// call starts (spec/02 §5). `ComponentCoreInner::guard_owner` names the
/// thread that entered a stage between two transitions.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ReconstructStage {
    #[default]
    None,
    /// The owner starts the destruct phase next.
    Admitted,
    Destructing,
    /// Destructed is committed, and it does not end the reconstruct.
    Destructed,
    /// The owner starts the construct phase next.
    Resuming,
}

/// The admission of a `reconstruct`. It ends when the construct phase started
/// or cannot start any more.
pub(crate) struct ReconstructAdmission<D: Dispatcher>(WeakComponentCore<D>);

impl<D: Dispatcher> ReconstructAdmission<D> {
    pub(super) fn new(core: &ComponentCore<D>) -> Self {
        Self(core.downgrade())
    }

    /// Runs `construct`, the construct phase, on this thread.
    pub(super) fn resume(
        self,
        core: &ComponentCore<D>,
        construct: impl FnOnce(&ComponentCore<D>) -> VmxResult<()>,
    ) -> VmxResult<()> {
        {
            let mut inner = lock(&core.inner);
            if inner.reconstruct == ReconstructStage::Destructed {
                inner.enter(ReconstructStage::Resuming);
            }
        }
        construct(core)
    }
}

impl<D: Dispatcher> Drop for ReconstructAdmission<D> {
    fn drop(&mut self) {
        let Some(core) = self.0.upgrade() else {
            return;
        };
        let mut inner = lock(&core.inner);
        // A stage that another thread entered belongs to a later call.
        if inner.reconstruct != ReconstructStage::Destructing && inner.owns_guard() {
            inner.reconstruct = ReconstructStage::None;
        }
    }
}

/// Ends the transition whose settled status one publication carries: clears
/// the guard, runs the settle continuations, then wakes the calls that wait for
/// the end. It ends the transition when dropped, so a publication that unwinds
/// ends it too.
pub(super) struct EndTransition<'a, D: Dispatcher> {
    core: &'a ComponentCore<D>,
    /// The publication committed a settled status.
    settled: Cell<bool>,
    ended: Cell<Option<Arc<TransitionEnd>>>,
    continuations: Cell<Vec<LifecycleSettleCallback>>,
}

impl<'a, D: Dispatcher> EndTransition<'a, D> {
    pub(super) fn new(core: &'a ComponentCore<D>) -> Self {
        Self {
            core,
            settled: Cell::new(false),
            ended: Cell::new(None),
            continuations: Cell::default(),
        }
    }

    /// The publication committed `status`, and delivers it next. `Disposed`
    /// ends no transition: the thread that publishes the settled status does.
    pub(super) fn committed(&self, status: ConstructionStatus) {
        self.settled.set(
            status != ConstructionStatus::Disposed && lock(&self.core.inner).publishes_settled,
        );
    }

    /// Clears the guard: another transition can start.
    pub(super) fn clear_guard(&self) {
        if !self.settled.take() {
            return;
        }
        let mut inner = lock(&self.core.inner);
        inner.publishes_settled = false;
        self.ended.set(inner.ended.take());
        self.continuations
            .set(std::mem::take(&mut inner.settle_waiters));
    }
}

impl<D: Dispatcher> Drop for EndTransition<'_, D> {
    fn drop(&mut self) {
        self.clear_guard();
        run_settle_waiters(self.continuations.take());
        if let Some(ended) = self.ended.take() {
            ended.signal();
        }
    }
}

impl<D: Dispatcher> super::ComponentCoreInner<D> {
    fn owns_guard(&self) -> bool {
        self.guard_owner == Some(thread::current().id())
    }

    /// Makes this thread the owner of `stage`.
    pub(super) fn enter(&mut self, stage: ReconstructStage) {
        self.reconstruct = stage;
        self.guard_owner = Some(thread::current().id());
    }

    /// Commits the settled status that ends the transition in flight. The
    /// transition ends once the publication returned ([`EndTransition`]).
    pub(super) fn settle(&mut self, status: ConstructionStatus) {
        let stage = match (self.reconstruct, status) {
            (ReconstructStage::Destructing, ConstructionStatus::Destructed) => {
                ReconstructStage::Destructed
            }
            _ => ReconstructStage::None,
        };
        self.enter(stage);
        self.status = status;
        self.transitioning = false;
        self.publishes_settled = true;
    }

    /// Whether a transition or a `reconstruct` keeps this thread from
    /// starting another transition.
    pub(super) fn transition_in_flight(&self) -> bool {
        match self.reconstruct {
            ReconstructStage::Admitted | ReconstructStage::Resuming => !self.owns_guard(),
            ReconstructStage::Destructed => true,
            ReconstructStage::None | ReconstructStage::Destructing => {
                self.transitioning || self.publishes_settled
            }
        }
    }

    /// The transition end that a lifecycle call of this thread waits for, and
    /// the thread that ends that transition: another thread publishes the
    /// settled status now.
    pub(super) fn end_to_await(&mut self) -> Option<(Arc<TransitionEnd>, ThreadId)> {
        if !self.publishes_settled
            || self.reconstruct != ReconstructStage::None
            || self.hook_admission_closed
            || self.status == ConstructionStatus::Disposed
            || self.owns_guard()
        {
            return None;
        }
        let ended = self.ended.get_or_insert_with(Arc::default);
        Some((Arc::clone(ended), self.guard_owner?))
    }
}
