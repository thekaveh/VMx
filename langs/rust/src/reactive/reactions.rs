//! Reactions of a view-model (phase 6, crate-private): `effect`, `reaction`,
//! `while_constructed` and alive reactions, their handles and registration
//! scopes, the steps that the construct, destruct and dispose sequences of
//! the component core call, and the graph release.
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R12.1 to R12.12 (reactions), R13.1 step 5, R13.2 steps 2, 3 and 6, R13.3
//! steps 1, 2 and 7 (the sequences), R16.5 to R16.7 (failures and frames),
//! and R17.1 to R17.5 (the graph release and retention).
//!
//! The reaction layer runs with the internal switch of native tracking on
//! (proposal §7.1), as native nodes do: with it off, a registration installs
//! nothing and returns an inert handle, and the sequences touch nothing.
//! #2168 turns the switch on.
//!
//! Locks: a reaction's state, its body's slots and the reaction list of a
//! view-model each have their own `Mutex`. None of them is held while user
//! code runs (a start, a run, a cleanup, a setup, a select or a handler), and
//! none is held while another VMx lock is taken.
//!
//! Threads: a reaction starts and runs on the thread that holds the drain
//! gate (R18.5). A stop first waits for the gate, so no run is in progress,
//! and then runs the cleanup without it. After a refused wait (R18.2) a stop
//! can meet a run of another thread: the run then finds that its reaction
//! stopped, and every cleanup still runs once.

use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use super::{
    assert_writable, compare_values, gate, lock, native, native_tracking_enabled,
    report_stream_fed, run_as_drain_entry, run_cleanup, run_frame, untracked, vm_state, vmx_error,
    with_local, Consumer, Entry, Equality, Failure, Frame, Node, NodeValue, Payload, Reactive,
    ReactiveError, Request, Role, Value, VmState,
};
use crate::component_core::ComponentCore;
use crate::{ConstructionStatus, Dispatcher, VmxError, VmxResult};

/// A cleanup or a resource release that a reaction keeps (§4.6).
pub(crate) type Cleanup = Box<dyn FnOnce() + Send>;

/// A reaction's equality (§4.6).
pub(crate) type Equals<T> = Arc<dyn Fn(&T, &T) -> bool + Send + Sync>;

/// The options of `reaction()` (§4.6).
pub(crate) struct ReactionOptions<T> {
    /// The equality that decides a change (R6.10); `PartialEq` when `None`.
    pub(crate) equals: Option<Equals<T>>,
    /// The handler also runs at each start (R12.4).
    pub(crate) immediate: bool,
    /// Active from the activation until the disposal starts, in every status
    /// (R12.5).
    pub(crate) alive: bool,
}

impl<T> Default for ReactionOptions<T> {
    fn default() -> Self {
        Self {
            equals: None,
            immediate: false,
            alive: false,
        }
    }
}

/// Why a reaction's start failed (R12.9, R12.12, R13.1 step 5), or the commit
/// step of a container that follows the starts.
pub(crate) enum StartFailure {
    /// A setup, an effect's first run or an immediate handler panicked.
    Panic(Payload),
    /// The drain after the start passed the development bound (R9.6).
    Overflow(ReactiveError),
    /// A late child that the commit step joined did not reach Constructed
    /// (spec/06 §5.1).
    Walk(VmxError),
}

impl StartFailure {
    /// The error of a background or deferred path, which has no caller to
    /// unwind to: a panic becomes a fixed message, as a panicking background
    /// hook does (inference).
    pub(crate) fn into_error(self) -> VmxError {
        match self {
            Self::Panic(_) => VmxError::Other("reaction start panicked".to_string()),
            Self::Overflow(error) => vmx_error(error),
            Self::Walk(error) => error,
        }
    }

    /// The result of a construct that has a caller, after its rollback: a
    /// panic resumes, and any other failure is returned.
    pub(crate) fn into_result(self) -> VmxResult<()> {
        match self {
            Self::Panic(payload) => resume_unwind(payload),
            failure => Err(failure.into_error()),
        }
    }

    /// Reports the failure on the stream-fed route: a restart after a
    /// rollback, an alive start or a late registration has no caller to fail
    /// (R13.2, R16.10).
    fn report(self) {
        report_stream_fed(match self {
            Self::Panic(payload) => Failure::Payload(payload),
            Self::Overflow(error) => Failure::Error(error),
            // Only a construct runs a commit step, and it has a caller.
            Self::Walk(_) => return,
        });
    }
}

// ── The reaction (R12) ───────────────────────────────────────────────────────

/// The registration scope of a reaction (R12.10).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Lives until the disposal of its view-model or its handle.
    #[default]
    Instance,
    /// Registered while its view-model was Constructing, outside a run:
    /// removed when the view-model next publishes Destructed.
    Construct,
    /// Registered during a run of another reaction of its view-model:
    /// removed when that reaction runs again, stops or is removed.
    Run,
}

/// What one kind of reaction does at its start, its runs and its stop
/// (R12.3, R12.4, R12.6; the keyed driver, R14). Each slot that holds a user
/// closure is taken out while the closure runs and put back unless the
/// reaction was removed meanwhile, so no lock is held while user code runs.
pub(super) trait Body: Send + Sync {
    /// The start (`first`) or a run, in the reaction's frame. A panic that
    /// the start must propagate, or that a run reports, is returned.
    fn run(&self, reaction: &Arc<Reaction>, first: bool) -> Result<(), Payload>;
    /// The stop: what to run once, untracked (the cleanup). Runs no user code.
    fn stop(&self) -> Option<Cleanup>;
    /// The graph release: drops the user's closures (R17.1).
    fn release(&self);
}

/// A reaction of a view-model (R12): the frame of an effect, a reaction or a
/// setup, with its state (idle, active, paused through its view-model, or
/// stopped), its registration scope and its index, the frame's (R3.5).
pub(crate) struct Reaction {
    frame: Arc<Frame>,
    /// An alive reaction runs in every status until the disposal starts
    /// (R12.5); every other reaction is constructed-kind (R12.1).
    alive: bool,
    /// The registrations of the view-model whose lifecycle it follows.
    vm: Weak<VmState>,
    body: Box<dyn Body>,
    data: Mutex<ReactionData>,
}

#[derive(Default)]
struct ReactionData {
    started: bool,
    removed: bool,
    scope: Scope,
    /// The reaction whose run registered this one (scope `Run`).
    parent: Weak<Reaction>,
    /// The reactions that this reaction's runs registered (R12.10).
    children: Vec<Arc<Reaction>>,
    /// A start that came while a run of this reaction was in progress on this
    /// thread (the run reconstructed its view-model): it runs once that run
    /// returned.
    start_pending: bool,
}

/// Ends a reaction's start or run on this thread's run stack, also while
/// unwinding (R12.10).
struct Running;

impl Running {
    fn enter(reaction: &Arc<Reaction>) -> Self {
        with_local(|local| local.runs.push(Arc::clone(reaction)));
        Self
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let popped = with_local(|local| local.runs.pop());
        drop(popped);
    }
}

impl Reaction {
    fn new(
        state: &Arc<VmState>,
        kind: &'static str,
        alive: bool,
        body: Box<dyn Body>,
    ) -> Arc<Self> {
        Arc::new_cyclic(|reaction| Self {
            frame: Frame::new(&state.owner, Role::Reaction(kind, Weak::clone(reaction))),
            alive,
            vm: Arc::downgrade(state),
            body,
            data: Mutex::default(),
        })
    }

    /// The frame: the keyed driver evaluates in it, and the tests read it.
    pub(super) fn frame(&self) -> &Arc<Frame> {
        &self.frame
    }

    pub(super) fn is_started(&self) -> bool {
        lock(&self.data).started
    }

    pub(super) fn is_removed(&self) -> bool {
        lock(&self.data).removed
    }

    pub(super) fn scope(&self) -> Scope {
        lock(&self.data).scope
    }

    /// True once its view-model's disposal started, or the view-model is gone
    /// (R13.3 step 1).
    fn is_closed(&self) -> bool {
        self.vm
            .upgrade()
            .is_none_or(|vm| vm.reactions.closed.load(Ordering::SeqCst))
    }

    /// A constructed-kind reaction is paused from the destruct pause to its
    /// stop (R13.2 step 2).
    fn is_paused(&self) -> bool {
        !self.alive
            && self
                .vm
                .upgrade()
                .is_some_and(|vm| vm.reactions.paused.load(Ordering::SeqCst))
    }

    /// Started, not removed, and its view-model's disposal has not started
    /// (R12.1, R13.3 step 1).
    fn is_active(&self) -> bool {
        let active = {
            let data = lock(&self.data);
            data.started && !data.removed
        };
        active && !self.is_closed()
    }

    /// A settle changed a node that the reaction read: it is marked dirty and
    /// one run is queued (R6.6 c). A paused reaction queues no run (R13.2
    /// step 2), and an inactive one is not marked.
    pub(super) fn affected(self: &Arc<Self>) -> Option<Entry> {
        if !self.is_active() {
            return None;
        }
        lock(&self.frame.data).dirty = true;
        if self.is_paused() {
            return None;
        }
        Some(Entry::Run(Arc::clone(&self.frame)))
    }

    /// One run (R9.2): dropped when the reaction is no longer active or is
    /// paused, and skipped when it is no longer dirty. The run removes the
    /// reactions that the previous run registered (R12.10). A panic is
    /// reported and the reaction stays active with the reads it made (R16.5).
    pub(super) fn process(self: &Arc<Self>) {
        if !self.is_active() || self.is_paused() || !self.frame.take_dirty() {
            return;
        }
        self.remove_children();
        if let Err(payload) = self.perform(false) {
            report_stream_fed(Failure::Payload(payload));
        }
        self.frame.settle_dirty();
    }

    /// Starts the reaction as one drain entry (R12.9). Nothing starts once
    /// the view-model's disposal started (R13.3 step 1). A start that panics
    /// leaves no pending run, and the reaction stays started with the reads
    /// it made (R12.12). After a refused wait for the gate the holder starts
    /// it later, and its failure has no caller (R18.5, R16.10).
    pub(super) fn start(self: &Arc<Self>) -> Result<(), StartFailure> {
        let stops = self.stops();
        let gate = gate::Gate::enter();
        if gate.is_held() {
            return self.start_now(stops);
        }
        let reaction = Arc::clone(self);
        gate::request(Request::work(move || {
            if let Err(failure) = reaction.start_now(stops) {
                failure.report();
            }
        }));
        Ok(())
    }

    /// How often the constructed-kind reactions of the view-model stopped: a
    /// start of one that was asked for before a stop does not follow it.
    fn stops(&self) -> Option<u64> {
        let vm = self.vm.upgrade().filter(|_| !self.alive)?;
        Some(vm.reactions.stops.load(Ordering::SeqCst))
    }

    /// The start on the thread that holds the gate.
    fn start_now(self: &Arc<Self>, stops: Option<u64>) -> Result<(), StartFailure> {
        if stops != self.stops() {
            return Ok(());
        }
        {
            let data = lock(&self.data);
            if data.started || data.removed {
                return Ok(());
            }
        }
        if self.is_closed() {
            return Ok(());
        }
        // A run of this reaction is in progress on this thread: its closure
        // is out of its slot, so the start runs once that run returned.
        if with_local(|local| local.runs.iter().any(|run| Arc::ptr_eq(run, self))) {
            let mut data = lock(&self.data);
            data.started = true;
            data.start_pending = true;
            return Ok(());
        }
        run_as_drain_entry(&self.frame.owner, || {
            lock(&self.data).started = true;
            lock(&self.frame.data).dirty = false;
            let started = self.perform(true);
            if started.is_err() {
                lock(&self.frame.data).dirty = false;
            } else {
                self.frame.settle_dirty();
            }
            started
        })
    }

    /// Runs the body as the start or a run, as the innermost run of this
    /// thread (R12.10). A start that the run deferred runs after it, while
    /// the reaction is still started; its failure has no caller, so it is
    /// reported (R16.5).
    fn perform(self: &Arc<Self>, first: bool) -> Result<(), Payload> {
        let result = {
            let _running = Running::enter(self);
            self.body.run(self, first)
        };
        loop {
            let pending = std::mem::take(&mut lock(&self.data).start_pending);
            if !pending || !self.is_active() {
                return result;
            }
            lock(&self.frame.data).dirty = false;
            let started = {
                let _running = Running::enter(self);
                self.body.run(self, true)
            };
            if let Err(payload) = started {
                lock(&self.frame.data).dirty = false;
                report_stream_fed(Failure::Payload(payload));
            }
        }
    }

    /// The frame's generation: a stop or a release moves it (R12.4).
    fn generation(&self) -> u64 {
        lock(&self.frame.data).generation
    }

    /// Stops the reaction: the reactions that its runs registered are
    /// removed, its cleanup or resource release runs once, untracked and
    /// isolated (R12.8), and it forgets its dependencies, also those of a run
    /// in progress (R12.4). A stopped reaction can start again.
    pub(super) fn stop(self: &Arc<Self>) {
        // A run of another thread ends first (R18.5); the cleanup then runs
        // without the gate.
        let cleanup = {
            let _gate = gate::Gate::enter();
            {
                let mut data = lock(&self.data);
                if !data.started {
                    return;
                }
                data.started = false;
                data.start_pending = false;
            }
            lock(&self.frame.data).dirty = false;
            self.frame.forget_sources();
            self.body.stop()
        };
        self.remove_children();
        if let Some(cleanup) = cleanup {
            run_cleanup(cleanup);
        }
    }

    /// Removes the reaction for good, as its handle does (R12.10): the
    /// reactions that its runs registered go first, then it stops, releases
    /// its edges and its closures, and leaves its view-model. Idempotent.
    pub(super) fn remove(self: &Arc<Self>) {
        let parent = {
            let mut data = lock(&self.data);
            if data.removed {
                return;
            }
            std::mem::take(&mut data.parent)
        };
        if let Some(parent) = parent.upgrade() {
            let removed = {
                let mut data = lock(&parent.data);
                let index = data
                    .children
                    .iter()
                    .position(|child| Arc::ptr_eq(child, self));
                index.map(|index| data.children.remove(index))
            };
            drop(removed);
        }
        self.remove_children();
        self.leave();
    }

    /// The removal of this reaction alone; its children were taken.
    fn leave(self: &Arc<Self>) {
        {
            let mut data = lock(&self.data);
            if data.removed {
                return;
            }
            data.removed = true;
        }
        self.stop();
        self.release();
        if let Some(vm) = self.vm.upgrade() {
            vm.forget_reaction(self);
        }
    }

    /// Removes the reactions that this reaction's runs registered, and
    /// theirs, the last and the deepest first (R12.7, R12.10), with an
    /// explicit stack.
    fn remove_children(&self) {
        let children = std::mem::take(&mut lock(&self.data).children);
        let mut stack: Vec<(Arc<Reaction>, bool)> =
            children.into_iter().map(|child| (child, false)).collect();
        while let Some((reaction, expanded)) = stack.pop() {
            if expanded {
                reaction.leave();
                continue;
            }
            let grandchildren = std::mem::take(&mut lock(&reaction.data).children);
            stack.push((reaction, true));
            stack.extend(grandchildren.into_iter().map(|child| (child, false)));
        }
    }

    /// The graph release of the reaction (R17.1): it stops, records no edge
    /// again and drops its body's closures. It does not run, start or
    /// register again.
    fn release(self: &Arc<Self>) {
        self.stop();
        let children = {
            let mut data = lock(&self.data);
            data.removed = true;
            data.parent = Weak::new();
            std::mem::take(&mut data.children)
        };
        drop(children);
        self.body.release();
    }
}

/// Puts a user closure back into its slot after it ran, unless the reaction
/// was removed meanwhile; then the closure drops, after the slot's lock.
fn restore<F>(slot: &Mutex<Option<F>>, closure: F, reaction: &Reaction) {
    if reaction.is_removed() {
        drop(closure);
        return;
    }
    let replaced = lock(slot).replace(closure);
    drop(replaced);
}

/// Keeps `cleanup`, which a start or a run that began at `generation`
/// returned, for the stop. A run that stopped or removed its own reaction (it
/// disposed or reconstructed its view-model, or called its handle) has the
/// cleanup it returned run at once, so every cleanup runs exactly once
/// (R12.3, R12.6).
fn keep_cleanup(
    slot: &Mutex<Option<Cleanup>>,
    cleanup: Option<Cleanup>,
    reaction: &Reaction,
    generation: u64,
) {
    let Some(cleanup) = cleanup else {
        return;
    };
    let keeps = || reaction.is_started() && reaction.generation() == generation;
    if !keeps() {
        return run_cleanup(cleanup);
    }
    let replaced = lock(slot).replace(cleanup);
    drop(replaced);
    // A stop of another thread that came between found an empty slot.
    if !keeps() {
        let left = lock(slot).take();
        if let Some(cleanup) = left {
            run_cleanup(cleanup);
        }
    }
}

/// Registers a reaction that a run of `parent` registered, without running
/// it: the tests build deep chains of run-scoped reactions with it.
#[cfg(test)]
pub(super) fn chain_for_tests(state: &Arc<VmState>, parent: &Arc<Reaction>) -> Arc<Reaction> {
    let body = EffectBody {
        run: Mutex::new(Some(Box::new(|| None))),
        cleanup: Mutex::default(),
    };
    let child = Reaction::new(state, "effect", false, Box::new(body));
    {
        let mut data = lock(&child.data);
        data.scope = Scope::Run;
        data.parent = Arc::downgrade(parent);
        data.started = true;
    }
    lock(&parent.data).children.push(Arc::clone(&child));
    assert!(state.add_reaction(&child));
    child
}

/// Registers an alive effect, the one alive reaction with a cleanup: the
/// public kinds have none, and a test of a disposal needs one.
#[cfg(test)]
pub(super) fn alive_effect_for_tests<D: Dispatcher>(
    reactive: &Reactive<D>,
    run: impl FnMut() -> Option<Cleanup> + Send + 'static,
) -> ReactionHandle {
    reactive.register_reaction("effect()", "alive-effect", true, || {
        Box::new(EffectBody {
            run: Mutex::new(Some(Box::new(run))),
            cleanup: Mutex::default(),
        })
    })
}

// ── The kinds (R12.3 to R12.6) ───────────────────────────────────────────────

type Function = Box<dyn FnMut() -> Option<Cleanup> + Send>;

/// `effect(run)` (R12.3): its start runs `run` in the reaction's frame and
/// keeps the cleanup that `run` returns; a run runs the cleanup, then `run`
/// again; its stop runs the cleanup. An effect run is the one frame that may
/// write.
struct EffectBody {
    run: Mutex<Option<Function>>,
    cleanup: Mutex<Option<Cleanup>>,
}

impl Body for EffectBody {
    fn run(&self, reaction: &Arc<Reaction>, first: bool) -> Result<(), Payload> {
        if !first {
            if let Some(cleanup) = self.stop() {
                run_cleanup(cleanup);
            }
        }
        let Some(mut effect) = lock(&self.run).take() else {
            return Ok(());
        };
        let generation = reaction.generation();
        let run = run_frame(Consumer::Frame(Arc::clone(&reaction.frame)), false, || {
            effect()
        });
        restore(&self.run, effect, reaction);
        keep_cleanup(&self.cleanup, run.result?, reaction, generation);
        Ok(())
    }

    fn stop(&self) -> Option<Cleanup> {
        lock(&self.cleanup).take()
    }

    fn release(&self) {
        let released = (lock(&self.run).take(), lock(&self.cleanup).take());
        drop(released);
    }
}

/// `while_constructed(setup)` (R12.6): its start runs `setup` untracked and
/// keeps the resource release that `setup` returns; its stop runs that
/// release. A setup records no dependency, so it never runs again before its
/// stop.
struct SetupBody {
    setup: Mutex<Option<Function>>,
    cleanup: Mutex<Option<Cleanup>>,
}

impl Body for SetupBody {
    fn run(&self, reaction: &Arc<Reaction>, first: bool) -> Result<(), Payload> {
        if !first {
            return Ok(());
        }
        let Some(mut setup) = lock(&self.setup).take() else {
            return Ok(());
        };
        let generation = reaction.generation();
        let result = untracked(|| catch_unwind(AssertUnwindSafe(&mut setup)));
        restore(&self.setup, setup, reaction);
        keep_cleanup(&self.cleanup, result?, reaction, generation);
        Ok(())
    }

    fn stop(&self) -> Option<Cleanup> {
        lock(&self.cleanup).take()
    }

    fn release(&self) {
        let released = (lock(&self.setup).take(), lock(&self.cleanup).take());
        drop(released);
    }
}

type Select<T> = Arc<dyn Fn() -> T + Send + Sync>;
type Handler<T> = Box<dyn FnMut(&T, &T) + Send>;

/// `reaction(select, handler, options)` (R12.4, R12.5): `select` runs in the
/// reaction's frame as an evaluation frame, and `handler(new, old)` runs
/// untracked when the selected value differs from the reference by the
/// reaction's equality.
struct ValueBody<T> {
    select: Mutex<Option<Select<T>>>,
    handler: Mutex<Option<Handler<T>>>,
    equality: Mutex<Option<Equality>>,
    /// An alive reaction has no immediate run (R12.5).
    immediate: bool,
    values: Mutex<Values>,
}

#[derive(Default)]
struct Values {
    /// The value of the last evaluation; `None` while stopped or before a
    /// select that succeeded.
    reference: Option<Value>,
    /// The last delivered value, kept across a stop for `previous` (R12.4).
    delivered: Option<Value>,
    /// An immediate start whose select failed: the first successful run
    /// makes the start's delivery (R12.4).
    start_pending: bool,
}

impl<T: NodeValue> ValueBody<T> {
    /// The value that `select` returns, the failure that it reported when a
    /// panic, a write or a cycle failed its frame (R16.5, R16.7, R16.8), or
    /// `None` once released.
    fn evaluate(&self, reaction: &Reaction) -> Option<Option<Value>> {
        let select = lock(&self.select).clone()?;
        let run = run_frame(Consumer::Frame(Arc::clone(&reaction.frame)), true, || {
            select()
        });
        native::commit_deferred();
        let failure = match (run.result, run.failed) {
            (Ok(value), None) => return Some(Some(Arc::new(value))),
            (Ok(_), Some(error)) => Failure::Error(error),
            (Err(payload), _) => Failure::Payload(payload),
        };
        report_stream_fed(failure);
        Some(None)
    }

    /// The start's delivery: `previous` is the last value delivered before,
    /// or `value` when nothing was (R12.4).
    fn deliver_start(&self, reaction: &Reaction, value: &Value) -> Result<(), Payload> {
        let previous = lock(&self.values)
            .delivered
            .replace(Arc::clone(value))
            .unwrap_or_else(|| Arc::clone(value));
        self.call(reaction, value, &previous)
    }

    /// Calls the handler untracked; it may write (R12.4).
    fn call(&self, reaction: &Reaction, value: &Value, previous: &Value) -> Result<(), Payload> {
        let Some(mut handler) = lock(&self.handler).take() else {
            return Ok(());
        };
        let called =
            untracked(|| catch_unwind(AssertUnwindSafe(|| handler(typed(value), typed(previous)))));
        restore(&self.handler, handler, reaction);
        called
    }
}

impl<T: NodeValue> Body for ValueBody<T> {
    fn run(&self, reaction: &Arc<Reaction>, first: bool) -> Result<(), Payload> {
        let Some(evaluated) = self.evaluate(reaction) else {
            return Ok(());
        };
        let Some(value) = evaluated else {
            // R12.4: a select that fails at a start leaves no reference; the
            // first successful run makes an immediate start's delivery.
            if first {
                let mut values = lock(&self.values);
                let reference = values.reference.take();
                values.start_pending = self.immediate;
                drop(values);
                drop(reference);
            }
            return Ok(());
        };
        // A start, or the first successful run after a failed one, takes the
        // reference.
        let (reference, deliver) = {
            let mut values = lock(&self.values);
            match values.reference.clone().filter(|_| !first) {
                Some(reference) => (Some(reference), false),
                None => {
                    let pending = std::mem::take(&mut values.start_pending);
                    let replaced = values.reference.replace(Arc::clone(&value));
                    drop(values);
                    drop(replaced);
                    (None, if first { self.immediate } else { pending })
                }
            }
        };
        let Some(reference) = reference else {
            return if deliver {
                self.deliver_start(reaction, &value)
            } else {
                Ok(())
            };
        };
        let Some(equality) = lock(&self.equality).clone() else {
            return Ok(());
        };
        // The equality is user code with its own context (R6.10); a panicking
        // `PartialEq` is reported as a failing run (R16.5).
        if catch_unwind(AssertUnwindSafe(|| {
            compare_values(&equality, &reference, &value)
        }))? {
            return Ok(());
        }
        // R16.5: the reference is updated before the handler runs, so a
        // panicking handler does not run again for the same value.
        let replaced = {
            let mut values = lock(&self.values);
            (
                values.reference.replace(Arc::clone(&value)),
                values.delivered.replace(Arc::clone(&value)),
            )
        };
        drop(replaced);
        self.call(reaction, &value, &reference)
    }

    /// Changes while stopped are not delivered: a restart takes a new
    /// reference (R12.4).
    fn stop(&self) -> Option<Cleanup> {
        let mut values = lock(&self.values);
        let reference = values.reference.take();
        values.start_pending = false;
        drop(values);
        drop(reference);
        None
    }

    fn release(&self) {
        let released = (
            lock(&self.select).take(),
            lock(&self.handler).take(),
            lock(&self.equality).take(),
            std::mem::take(&mut *lock(&self.values)),
        );
        drop(released);
    }
}

/// The value of a reaction, typed.
fn typed<T: 'static>(value: &Value) -> &T {
    (**value)
        .downcast_ref::<T>()
        .expect("a reaction holds values of its select's type")
}

// ── The handle (R12.10) ──────────────────────────────────────────────────────

/// The handle that a reaction's registration returns (R12.10, §4.6): a
/// guard, as the VMx Rust `Subscription` is. Dropping it removes the
/// reaction; [`Self::dispose`] removes it at once and is idempotent;
/// [`Self::detach`] keeps the reaction for its registration scope (ADR-0237
/// §2.1 rule 4). Removing stops the reaction (its cleanup runs once),
/// releases its edges and takes it off its view-model. The handle of an
/// ignored registration does nothing.
#[must_use = "dropping a reaction handle removes the reaction; call detach() to keep it"]
pub(crate) struct ReactionHandle(Option<Weak<Reaction>>);

impl ReactionHandle {
    /// The handle of an ignored registration (R12.2, R12.10).
    fn inert() -> Self {
        Self(None)
    }

    /// Removes the reaction, untracked. Inside an evaluation frame it marks
    /// the frame failed with the write error and keeps the reaction (R16.7;
    /// the Rust case of a handle call that cannot return the error,
    /// inference).
    pub(crate) fn dispose(&self) {
        let Some(reaction) = &self.0 else {
            return;
        };
        if assert_writable("A reaction handle").is_err() {
            return;
        }
        if let Some(reaction) = reaction.upgrade() {
            untracked(|| reaction.remove());
        }
    }

    /// Keeps the reaction for its registration scope (R12.10).
    pub(crate) fn detach(mut self) {
        self.0 = None;
    }

    /// Whether the registration installed a reaction (tests only).
    #[cfg(test)]
    pub(crate) fn is_inert(&self) -> bool {
        self.0.is_none()
    }
}

impl Drop for ReactionHandle {
    fn drop(&mut self) {
        self.dispose();
    }
}

// ── Registration (R12.2, R12.10) ─────────────────────────────────────────────

impl<D: Dispatcher> Reactive<D> {
    /// An effect (R12.3): `run` runs in a frame at the effect's start and
    /// again, after its cleanup, when a value that it read changes; the
    /// cleanup that it returns runs at the stop. It may write. A
    /// constructed-kind reaction (R12.1): it starts in the construct sequence
    /// before Constructed is published, or at once while the reaction scope
    /// is open, and it stops at the start of a destruct or at the disposal.
    /// When its start panics while the scope is open, the panic propagates
    /// from this call and the effect stays registered and active (R12.12).
    ///
    /// A registration after the disposal started, inside an evaluation frame
    /// (which it marks failed, R16.7), or with native tracking off installs
    /// nothing and returns an inert handle.
    pub(crate) fn effect(
        &self,
        run: impl FnMut() -> Option<Cleanup> + Send + 'static,
    ) -> ReactionHandle {
        self.register_reaction("effect()", "effect", false, || {
            Box::new(EffectBody {
                run: Mutex::new(Some(Box::new(run))),
                cleanup: Mutex::default(),
            })
        })
    }

    /// A reaction (R12.4): `select` runs in an evaluation frame, and
    /// `handler(new, old)` runs untracked when the selected value changes by
    /// `options.equals` (`PartialEq` by default). With `immediate`, each
    /// start also calls the handler, with the last value delivered before the
    /// previous stop, or the value itself, as `old`. An `alive` reaction runs
    /// from the view-model's activation until its disposal starts, in every
    /// status, and has no immediate run (R12.5). Otherwise as
    /// [`Self::effect`].
    pub(crate) fn reaction<T: NodeValue>(
        &self,
        select: impl Fn() -> T + Send + Sync + 'static,
        handler: impl FnMut(&T, &T) + Send + 'static,
        options: ReactionOptions<T>,
    ) -> ReactionHandle {
        let ReactionOptions {
            equals,
            immediate,
            alive,
        } = options;
        let kind = if alive { "alive-reaction" } else { "reaction" };
        self.register_reaction("reaction()", kind, alive, move || {
            let equality = match equals {
                Some(equals) => Equality::custom(move |a: &T, b: &T| equals(a, b)),
                None => Equality::partial_eq::<T>(),
            };
            Box::new(ValueBody {
                select: Mutex::new(Some(Arc::new(select) as Select<T>)),
                handler: Mutex::new(Some(Box::new(handler) as Handler<T>)),
                equality: Mutex::new(Some(equality)),
                immediate: immediate && !alive,
                values: Mutex::default(),
            })
        })
    }

    /// A setup (R12.6): `setup` runs untracked at each start, and the cleanup
    /// that it returns runs at the stop. It records no dependency, so it
    /// never runs again before its stop. Otherwise as [`Self::effect`].
    pub(crate) fn while_constructed(
        &self,
        setup: impl FnMut() -> Option<Cleanup> + Send + 'static,
    ) -> ReactionHandle {
        self.register_reaction("while_constructed()", "whileConstructed", false, || {
            Box::new(SetupBody {
                setup: Mutex::new(Some(Box::new(setup))),
                cleanup: Mutex::default(),
            })
        })
    }

    /// Registers a reaction and starts it when its window is open (R12.2): a
    /// constructed-kind reaction while the reaction scope is open, an alive
    /// one once the view-model is activated. Its scope (R12.10): during a run
    /// of another reaction of the same view-model, that run; while the
    /// view-model is Constructing, outside a run, that construct (never for
    /// an alive reaction); otherwise the instance. A drain overflow after a
    /// start that succeeded goes to the stream-fed route, as a registration's
    /// write does (R16.10), and the handle is returned. The keyed driver
    /// registers here too (`keyed`).
    pub(super) fn register_reaction(
        &self,
        what: &str,
        kind: &'static str,
        alive: bool,
        body: impl FnOnce() -> Box<dyn Body>,
    ) -> ReactionHandle {
        if assert_writable(what).is_err() || !native_tracking_enabled() {
            return ReactionHandle::inert();
        }
        let Some(core) = self.core.upgrade() else {
            return ReactionHandle::inert();
        };
        let registered = untracked(|| {
            // R12.2, R3.4: after the disposal started nothing is installed.
            let state = vm_state(&core)?;
            let window = core.reaction_window();
            let reaction = Reaction::new(&state, kind, alive, body());
            let running = with_local(|local| local.runs.last().cloned())
                .filter(|run| run.vm.ptr_eq(&reaction.vm) && !run.is_removed());
            {
                let mut data = lock(&reaction.data);
                if let Some(run) = &running {
                    data.scope = Scope::Run;
                    data.parent = Arc::downgrade(run);
                } else if !alive && window.constructing {
                    data.scope = Scope::Construct;
                }
            }
            if !state.add_reaction(&reaction) {
                return None;
            }
            if let Some(run) = running {
                lock(&run.data).children.push(Arc::clone(&reaction));
            }
            let starts = if alive {
                window.activated
            } else {
                window.scope_open
            };
            Some((reaction, starts))
        });
        drop(core);
        let Some((reaction, starts)) = registered else {
            return ReactionHandle::inert();
        };
        if starts {
            match reaction.start() {
                Ok(()) => {}
                // R12.12: the panic reaches the registration call, and the
                // reaction stays registered and active.
                Err(StartFailure::Panic(payload)) => resume_unwind(payload),
                Err(overflow) => overflow.report(),
            }
        }
        ReactionHandle(Some(Arc::downgrade(&reaction)))
    }
}

/// What a reaction registered now finds (R12.2, R12.10).
pub(crate) struct ReactionWindow {
    /// The reaction scope is open: a constructed-kind reaction starts at once.
    pub(crate) scope_open: bool,
    /// The view-model is activated: an alive reaction starts at once.
    pub(crate) activated: bool,
    /// The view-model is Constructing: a registration outside a run belongs
    /// to that construct.
    pub(crate) constructing: bool,
}

// ── The reactions of a view-model ────────────────────────────────────────────

/// The reactions of one view-model and the flags of its sequences (R12, R13).
#[derive(Default)]
pub(crate) struct Reactions {
    /// The reactions, in index order (R3.5). A forwarding decorator's
    /// reactions are on the view-model it wraps (R3.8).
    pub(super) list: Mutex<Vec<Arc<Reaction>>>,
    /// From the destruct pause to the stop (R13.2 step 2).
    paused: AtomicBool,
    /// The stops of the constructed-kind reactions so far (`Reaction::stops`).
    stops: AtomicU64,
    /// Set when the disposal starts (R13.3 step 1).
    closed: AtomicBool,
    /// Set by the graph release (R17.1).
    released: AtomicBool,
}

impl VmState {
    /// Adds `reaction` in index order; false once the disposal started.
    fn add_reaction(&self, reaction: &Arc<Reaction>) -> bool {
        let mut list = lock(&self.reactions.list);
        if self.reactions.closed.load(Ordering::SeqCst) {
            return false;
        }
        list.push(Arc::clone(reaction));
        true
    }

    /// Takes a removed reaction off the list (R12.10); it drops after the
    /// lock.
    fn forget_reaction(&self, reaction: &Arc<Reaction>) {
        let removed = {
            let mut list = lock(&self.reactions.list);
            let index = list.iter().position(|item| Arc::ptr_eq(item, reaction));
            index.map(|index| list.remove(index))
        };
        drop(removed);
    }

    /// The reactions that `pick` selects, in index order.
    fn reactions_where(&self, pick: impl Fn(&Reaction) -> bool) -> Vec<Arc<Reaction>> {
        let list = lock(&self.reactions.list).clone();
        list.into_iter().filter(|reaction| pick(reaction)).collect()
    }

    /// The constructed-kind reactions that have not started, in index order.
    fn idle_constructed(&self) -> Vec<Arc<Reaction>> {
        self.reactions_where(|reaction| {
            !reaction.alive && !reaction.is_started() && !reaction.is_removed()
        })
    }

    /// R13.2 step 3, and the rollback of a construct (R13.1 step 5): the
    /// started constructed-kind reactions stop, last in first out (R12.7).
    fn stop_constructed(&self) {
        self.reactions.stops.fetch_add(1, Ordering::SeqCst);
        let constructed = self.reactions_where(|reaction| !reaction.alive);
        for reaction in constructed.iter().rev() {
            reaction.stop();
        }
        self.reactions.paused.store(false, Ordering::SeqCst);
    }
}

/// The reactions of the view-model of `core`, with native tracking on and
/// at least one reaction registered.
fn with_reactions<D: Dispatcher>(core: &ComponentCore<D>) -> Option<Arc<VmState>> {
    if !native_tracking_enabled() {
        return None;
    }
    let state = core.with_reactive(|reactive| reactive.state.clone())?;
    let any = !lock(&state.reactions.list).is_empty();
    any.then_some(state)
}

/// Whether the view-model of `core` has reactions (R13.2 step 3: a cleanup may
/// have ended the destruct).
pub(crate) fn has_reactions<D: Dispatcher>(core: &ComponentCore<D>) -> bool {
    with_reactions(core).is_some()
}

/// Whether the view-model of `core` has a started reaction to tear down
/// (R13.3 step 2).
pub(crate) fn has_started_reactions<D: Dispatcher>(core: &ComponentCore<D>) -> bool {
    with_reactions(core).is_some_and(|state| {
        lock(&state.reactions.list)
            .iter()
            .any(|reaction| reaction.is_started())
    })
}

// ── The sequences (R13) ──────────────────────────────────────────────────────

/// R13.1 step 5: the constructed-kind reactions that have not started start
/// in index order, each as a drain entry (R12.9). The caller opened the
/// reaction scope, so a reaction that a start registers starts at its
/// registration. When a start fails, or the drain after it overflows, the
/// started reactions, the failing one included, stop last in first out, the
/// scope closes, and the failure is returned: the construct rolls back to
/// Destructed (LIFE-014). Run it outside every lock.
pub(crate) fn start_constructed_reactions<D: Dispatcher>(
    core: &ComponentCore<D>,
) -> Result<(), StartFailure> {
    let Some(state) = with_reactions(core) else {
        return Ok(());
    };
    state.reactions.paused.store(false, Ordering::SeqCst);
    for reaction in state.idle_constructed() {
        if let Err(failure) = reaction.start() {
            stop_constructed_reactions(core);
            return Err(failure);
        }
    }
    Ok(())
}

/// A construct rolls back after its starts began (R13.1 step 5): the reaction
/// scope closes, and the started reactions stop, last in first out. With none
/// started it only closes the scope.
pub(crate) fn stop_constructed_reactions<D: Dispatcher>(core: &ComponentCore<D>) {
    core.with_reactive(|reactive| reactive.close_reaction_scope());
    if let Some(state) = with_reactions(core) {
        state.stop_constructed();
    }
}

/// R13.2 step 2: before Destructing is delivered, the constructed-kind
/// reactions pause: a change marks them dirty and runs nothing. A flag write
/// that runs no user code; the core closed the reaction scope when the
/// destruct began.
pub(crate) fn pause_reactions<D: Dispatcher>(core: &ComponentCore<D>) {
    if let Some(state) = with_reactions(core) {
        state.reactions.paused.store(true, Ordering::SeqCst);
    }
}

/// The reactive steps after the view-model of `core` published `after`,
/// leaving `before`:
///
/// - Destructing (R13.2 step 3): the constructed-kind reactions stop, last
///   in first out, while every member is still Constructed.
/// - Constructed after Destructing, a destruct that rolled back (R13.2): the
///   reaction scope opens, and the stopped reactions and those registered
///   during the destruct start in index order. A failing restart goes to the
///   stream-fed route.
/// - Destructed (R12.10, R13.2 step 6): the reactions registered during the
///   construct that ends are removed, last in first out.
pub(crate) fn after_status_delivery<D: Dispatcher>(
    core: &ComponentCore<D>,
    before: ConstructionStatus,
    after: ConstructionStatus,
) {
    let rollback =
        before == ConstructionStatus::Destructing && after == ConstructionStatus::Constructed;
    if rollback {
        core.with_reactive(|reactive| reactive.open_reaction_scope());
    }
    let Some(state) = with_reactions(core) else {
        return;
    };
    match after {
        ConstructionStatus::Destructing => state.stop_constructed(),
        ConstructionStatus::Constructed if rollback => {
            state.reactions.paused.store(false, Ordering::SeqCst);
            for reaction in state.idle_constructed() {
                // A restart that started a new transition closed the scope.
                if !core.with_reactive(|reactive| reactive.reaction_scope()) {
                    break;
                }
                if let Err(failure) = reaction.start() {
                    failure.report();
                }
            }
        }
        ConstructionStatus::Destructed => {
            let scoped = state.reactions_where(|reaction| reaction.scope() == Scope::Construct);
            for reaction in scoped.iter().rev() {
                reaction.remove();
            }
        }
        _ => {}
    }
}

/// R13.3 steps 1 and 2: from the disposal start no reaction of the
/// view-model runs, starts or registers, also one that never started, and
/// the reactions that started, constructed-kind and alive, are torn down,
/// last in first out, while the children and members that they used are
/// still alive.
pub(crate) fn tear_down_reactions<D: Dispatcher>(core: &ComponentCore<D>) {
    let Some(state) = with_reactions(core) else {
        return;
    };
    state.reactions.closed.store(true, Ordering::SeqCst);
    for reaction in state.reactions_where(|_| true).iter().rev() {
        reaction.stop();
    }
}

/// The alive reactions of `state` that have not started, in index order: an
/// activation starts them once it returned (R4.1, R12.5).
pub(super) fn idle_alive(state: &VmState) -> Vec<Arc<Reaction>> {
    if !native_tracking_enabled() {
        return Vec::new();
    }
    state.reactions_where(|reaction| {
        reaction.alive && !reaction.is_started() && !reaction.is_removed()
    })
}

/// Starts `alive`, the alive reactions that an activation collected, in
/// order (R12.5): the start of each is a drain entry, so it runs outside the
/// activation's frame (R12.9). A failure goes to the stream-fed route.
pub(super) fn start_alive(alive: Vec<Arc<Reaction>>) {
    for reaction in alive {
        if let Err(failure) = reaction.start() {
            failure.report();
        }
    }
}

// ── The graph release (R17.1) ────────────────────────────────────────────────

/// The graph release of the view-model of `core` (R13.3 step 7, R17.1): every
/// edge to and from its nodes and frames is removed, the reactions and the
/// command frames drop their closures, the registered nodes drop their
/// functions once they have an outcome, and the announcement nodes are
/// released. The nodes keep their last values, and later reads record
/// nothing (R5.6). Idempotent. A decorator shares the registrations of the
/// view-model it wraps (R3.8).
pub(crate) fn release_graph<D: Dispatcher>(core: &ComponentCore<D>) {
    if !native_tracking_enabled() {
        return;
    }
    if let Some(state) = core.with_reactive(|reactive| reactive.state.clone()) {
        state.release_graph();
    }
}

impl VmState {
    fn release_graph(&self) {
        if self.reactions.released.swap(true, Ordering::SeqCst) {
            return;
        }
        self.reactions.closed.store(true, Ordering::SeqCst);
        let reactions = std::mem::take(&mut *lock(&self.reactions.list));
        let (nodes, computeds, frames) = {
            let mut registry = lock(&self.registry);
            let mut nodes: Vec<Arc<Node>> = registry
                .nodes
                .values()
                .map(|registered| &registered.node)
                .chain(&registry.private_nodes)
                .filter_map(Weak::upgrade)
                .collect();
            nodes.extend(
                registry
                    .names
                    .values()
                    .flatten()
                    .map(|invalidation| Arc::clone(&invalidation.node)),
            );
            registry.private_nodes.clear();
            // A computed that was never evaluated keeps its getter for its
            // handle's reads (R5.6), but the view-model no longer holds it.
            let computeds = std::mem::take(&mut registry.computeds);
            (
                nodes,
                computeds,
                std::mem::take(&mut registry.command_frames),
            )
        };
        for reaction in reactions.iter().rev() {
            reaction.release();
        }
        for frame in frames.iter().filter_map(Weak::upgrade) {
            frame.forget_sources();
        }
        for node in &nodes {
            super::release_node(node);
        }
        native::release_announcements(self);
        drop((reactions, nodes, computeds));
    }

    /// Keeps `nodes`, a signal's or a memo's, weakly for the graph release
    /// (R3.6, R17.1); the released entries are dropped here. With native
    /// tracking off there is no graph release, so nothing is kept.
    pub(super) fn keep_private(&self, nodes: &[&Arc<Node>]) {
        if !native_tracking_enabled() {
            return;
        }
        let mut registry = lock(&self.registry);
        registry
            .private_nodes
            .retain(|node| node.strong_count() > 0);
        registry
            .private_nodes
            .extend(nodes.iter().map(|node| Arc::downgrade(node)));
    }
}
