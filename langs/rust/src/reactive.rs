//! Registered reactive state (crate-private until phase 10).
//!
//! Phase 1 is the graph core: nodes and versions, per-thread tracking frames,
//! writes and settles, change scopes, the drain and the producer-flush
//! primitive. Phase 2 puts it on the view-models: `vm.reactive()` registers
//! state, signals, computeds and memos, and activation turns the registered
//! computeds into memoized, announced nodes. Phase 3a (`native`) makes the
//! library properties of the view-model classes native nodes, orders their
//! publications and refuses their operations inside evaluation frames, behind
//! the internal switch `native_tracking_enabled()`. Phase 3b does the same for
//! the other library classes and every view-model's `is_expanded`, and adds
//! `read()`, which follows a view-model that notifies by hand through
//! announcement nodes. Phase 4 (`commands`) tracks every command predicate
//! in the command's own frame, commits each command's raise node, makes
//! command executions library operations and adds the three command helpers,
//! behind the internal switch `tracked_predicates_enabled()`. Phase 6
//! (`reactions`) adds the reactions (`effect`, `reaction`,
//! `while_constructed` and alive reactions) with their handles, the reactive
//! steps of the construct, destruct and dispose sequences, and the graph
//! release. Phase 7 (`keyed`) adds the keyed driver of an `AsyncResourceVm`,
//! `keyed_resource` and `follow_key`. Phase 8 (`diagnostics`) adds the
//! development diagnostics: the reports with their sink and scheduler, and
//! `explain`.
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R3 (registration), R4.1 to R4.6 except trigger R4.2 (f) (activation),
//! R5.1 to R5.6 (tracking), R6 (writes and settles), R7 (change scopes), R8
//! (ordering), R9 (the drain; for R9.5 and R9.8 only the producer flush), R16
//! (errors), R18.7 (frames are per thread), R19.11 and R19.13 (the development
//! switch and its override); with phase 3a also R5.7, R5.8, R9.5, R9.8, R15.1
//! and R15.2 for the view-model classes; with phase 3b also R10.5, R15.3 and
//! R15.4, and R5.7, R9.8, R15.1 and R15.2 for the other library classes;
//! with phase 4 also R10, R5.7 for the command executions and R15.1 for the
//! raise node of every command; with phase 6 also R12, R13.1 step 5, R13.2
//! steps 2, 3 and 6, R13.3 steps 1, 2 and 7, and R17; with phase 7 also R14;
//! with phase 8 also R19.1, R19.3, R19.4, R19.6 to R19.9 and R19.12.
//!
//! The graph knows no view-model type. A node's owner supplies its label, its
//! disposal and its announcement through `NodeOwner`; a command or a reaction
//! supplies its callback through `Frame`. The view-model part keeps each
//! view-model's registrations in its component core (`CoreReactive`).
//!
//! Algorithm (informative): push-pull coloring with an equality cut-off. A
//! write commits, marks its direct dependents dirty and their transitive
//! dependents "check", and then settles: every marked node that is eager is
//! brought up to date at most once, lowest height first. The changed set is
//! computed against a snapshot that each node takes the first time it changes
//! in the epoch, so a value that changed and changed back inside one change
//! scope is not a change. Every node carries a version, and a frame records
//! the version of each node it reads (R9.2).
//!
//! Locks: the process-wide graph state, each node and each frame have their
//! own `Mutex`. At most one of them is held at a time, and none is held while
//! user code runs (a function, an equality, an entry callback or an observer).
//! `STRUCTURE` makes a change of several of them one step for the threads
//! that do not hold the drain gate: a commit with its marks, the outcome of an
//! evaluation, the reads of a run and the end of a settle. It is taken before
//! the graph, node and frame locks and after every other VMx lock, and what a
//! step drops is released after it, because a user's `Drop` can use the graph.
//! Only the wait-for graph locks inside the graph lock.
//!
//! Threads: one thread at a time holds the drain gate, and only it settles,
//! stores an evaluation and delivers (R18.1, R18.5, `gate`). A thread whose
//! wait for the gate was refused only commits, and a thread that reads
//! without it stores nothing (R18.2, R18.4).

use std::any::Any;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::panic::{catch_unwind, panic_any, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::{self, ThreadId};

use crate::child_walk::construct_started;
use crate::component_core::{ComponentCore, MemberAdmission, WeakComponentCore};
use crate::tree::{begin_ownership_claim, member_owners, MemberNode};
use gate::Gate;

use crate::{
    lock, AggregateVm1, AggregateVm2, AggregateVm3, AggregateVm4, AggregateVm5, AggregateVm6,
    AsyncResourceVm, ComponentVm, CompositeVm, ConstructionStatus, Dispatcher,
    ForwardingComponentVm, ForwardingCompositeVm, GroupVm, HierarchicalVm, KeyedCompositeVm,
    MessageHub, ModeledCompositeVm, NullDispatcher, ReadonlyComponentVm, TreeNode, TreeNodeRef,
    VmNode, VmxError, VmxResult,
};

mod commands;
mod diagnostics;
mod gate;
mod keyed;
#[cfg(test)]
mod keyed_tests;
mod native;
mod reactions;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use commands::{
    disposal, execution, forwarded, publish_final_raise, publish_raise, record_raise,
    CommandTracking, OwnedCommand, PredicateTracking, CAN_EXECUTE,
};
pub(crate) use diagnostics::{is_probing, keep_probed, probed};
pub(crate) use native::{
    before_helper_call, commit_ahead, commit_emission, commit_native, defers_send, flush,
    flush_sender, has_queued_announcements, library_operation, lifecycle, list_owner, mutation,
    mutation_or, publication, report_publication_in_frame, send_in_order, take_graph_emission,
    track_native, untracked_delivery, ListOwner, Natives, OperationKind, ReadSource, MEMBERSHIP,
};
pub(crate) use reactions::{
    after_status_delivery, has_reactions, has_started_reactions, pause_reactions, release_graph,
    start_constructed_reactions, stop_constructed_reactions, tear_down_reactions, ReactionWindow,
    StartFailure,
};
use reactions::{Reaction, Reactions};

/// The internal switch of native tracking (proposal §7.1): on in the library
/// unit tests and off elsewhere, so the conformance tests and the doc tests
/// check the library with it off. #2168 turns it on everywhere. It is a
/// constant, so with it off a getter or an operation pays nothing.
pub(crate) fn native_tracking_enabled() -> bool {
    cfg!(test)
}

/// The internal switch of tracked command predicates (proposal §7.1): on in
/// the library unit tests and off elsewhere, as native tracking is. With it
/// off no command makes a frame or a raise node. #1580 turns it on. It is a
/// constant, so with it off a command pays nothing.
pub(crate) fn tracked_predicates_enabled() -> bool {
    cfg!(test)
}

/// Refuses library operation `operation` inside an evaluation frame, before
/// it changes anything (R5.7, R16.7): it marks the running frame failed with
/// the write error and returns that error. An equality records nothing to
/// fail, so there the error is the only effect. With the switch off it
/// refuses nothing. #2136 and the command executions (`commands`) reuse it.
pub(crate) fn refuse_in_frame(operation: &str) -> Result<(), ReactiveError> {
    if !native_tracking_enabled() {
        return Ok(());
    }
    assert_writable(operation)
}

/// The value bound of every node (§4.6).
pub(crate) trait NodeValue: Clone + PartialEq + Send + Sync + 'static {}
impl<T: Clone + PartialEq + Send + Sync + 'static> NodeValue for T {}

type Value = Arc<dyn Any + Send + Sync>;
type Payload = Box<dyn Any + Send>;
type Compute = Arc<dyn Fn(Option<Value>) -> Value + Send + Sync>;
pub(crate) type Callback = Arc<dyn Fn() + Send + Sync>;
type CustomEquality = Arc<dyn Fn(&dyn Any, &dyn Any) -> bool + Send + Sync>;

/// The development bound: one entry processed this often in one drain (R9.6).
const DRAIN_LIMIT: usize = 10_000;
/// Producer flushes deliver synchronously; this bounds their nesting (R9.8).
const FLUSH_DEPTH_LIMIT: usize = 32;

/// One process-wide creation-order counter for nodes and frames (R3.5).
static NEXT_INDEX: AtomicU64 = AtomicU64::new(1);

fn next_index() -> u64 {
    NEXT_INDEX.fetch_add(1, Ordering::Relaxed)
}

// ── Errors and the stream-fed route (R16) ────────────────────────────────────

/// An error of the reactive layer (R16). #2166 maps it to `VmxError`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ReactiveError {
    /// A write, `change` or an invalidation inside an evaluation frame (R6.2, R16.7).
    #[error("{0}")]
    Write(String),
    /// A node read during its own evaluation (R16.8).
    #[error("{0}")]
    Cycle(String),
    /// The development drain bound was exceeded (R9.6, R16.9).
    #[error("{0}")]
    Overflow(String),
    /// A computed or memo panicked: the payload text (R16.1).
    #[error("{0}")]
    Panic(String),
}

/// A failure with no caller to reach (R16.3, R16.10, R16.11).
enum Failure {
    Payload(Payload),
    Error(ReactiveError),
}

#[cfg(test)]
static REPORTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The Rust stream-fed route: the failure is caught and discarded. Under
/// `cfg(test)` its text is recorded, so tests can count the reports.
fn report_stream_fed(failure: Failure) {
    #[cfg(test)]
    lock(&REPORTS).push(match &failure {
        Failure::Payload(payload) => payload_text(&**payload),
        Failure::Error(error) => error.to_string(),
    });
    drop(failure);
}

/// The reports made since the last call (tests only).
#[cfg(test)]
fn take_reports() -> Vec<String> {
    std::mem::take(&mut *lock(&REPORTS))
}

fn payload_text(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else {
        "Box<dyn Any>".to_string()
    }
}

/// The error of a frame whose function panicked (R16.1): the error that a read
/// in the frame raised when the panic carries its text, else the panic text.
fn failure_of(payload: &(dyn Any + Send), raised: Option<ReactiveError>) -> ReactiveError {
    let text = payload_text(payload);
    match raised {
        Some(error) if error.to_string() == text => error,
        _ => ReactiveError::Panic(text),
    }
}

/// Panics with the error's text, as a read of a node in error state does
/// (§4.6). The running frame remembers the error, so the evaluation that
/// catches the panic keeps its variant (R16.2).
fn raise(error: ReactiveError) -> ! {
    let text = error.to_string();
    with_local(|local| {
        if let Some(record) = local.frames.last_mut() {
            record.raised = Some(error);
        }
    });
    panic_any(text)
}

/// Runs a cleanup or a teardown untracked; its panic is isolated and
/// swallowed (R12.8, R16.12).
pub(crate) fn run_cleanup(cleanup: impl FnOnce()) {
    let _swallowed = untracked(|| catch_unwind(AssertUnwindSafe(cleanup)));
}

// ── Owners and the development switch (R19.11, R19.13) ───────────────────────

/// What a node's owner gives the graph.
pub(crate) trait OwnerCore: Send + Sync {
    /// The owner's name, while the owner exists.
    fn name(&self) -> Option<String>;
    /// True once the owner published Disposed, or is gone (R6.2, R9.2).
    fn is_disposed(&self) -> bool;
    /// True once the owner's disposal started: a settle then queues no raise
    /// of a command that it owns (R9.2, R10.9).
    fn disposal_started(&self) -> bool {
        self.is_disposed()
    }
    /// The registered computeds, in index order, while the owner is not activated
    /// and its disposal has not started, so that a write does not announce
    /// them (R4.5, R19.7); empty otherwise.
    fn unannounced(&self) -> Vec<Arc<Node>> {
        Vec::new()
    }
    /// Announces `name` through the helper: the hub message, then the local
    /// name (R8.3).
    fn announce(&self, name: Cow<'static, str>);
}

impl<D: Dispatcher> OwnerCore for WeakComponentCore<D> {
    fn name(&self) -> Option<String> {
        self.upgrade().map(|core| core.name())
    }

    fn is_disposed(&self) -> bool {
        self.upgrade()
            .is_none_or(|core| core.peek_status() == ConstructionStatus::Disposed)
    }

    fn disposal_started(&self) -> bool {
        self.upgrade().is_none_or(|core| core.disposal_started())
    }

    fn unannounced(&self) -> Vec<Arc<Node>> {
        let state = self.upgrade().and_then(|core| {
            core.with_reactive(|reactive| {
                let open = !reactive.activated && !reactive.disposal_started;
                reactive.state.clone().filter(|_| open)
            })
        });
        state.map_or_else(Vec::new, |state| lock(&state.registry).computeds.clone())
    }

    fn announce(&self, name: Cow<'static, str>) {
        if let Some(core) = self.upgrade() {
            // R9.8: the graph's own announcement is no direct send.
            native::as_graph_emission(core.identity(), name.clone(), || {
                core.notify_property_changed(name);
            });
        }
    }
}

/// The owner of nodes and frames: a view-model's core, its class name and its
/// development switch (R19.11). #2126 passes the switch of the VM's hub.
pub(crate) struct NodeOwner {
    core: Box<dyn OwnerCore>,
    class: &'static str,
    development_diagnostics: bool,
}

impl NodeOwner {
    pub(crate) fn new(
        core: impl OwnerCore + 'static,
        class: &'static str,
        development_diagnostics: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            core: Box::new(core),
            class,
            development_diagnostics,
        })
    }

    /// `Class(name)`, for diagnostics.
    fn label(&self) -> String {
        format!("{}({})", self.class, self.core.name().unwrap_or_default())
    }

    fn is_disposed(&self) -> bool {
        self.core.is_disposed()
    }

    fn disposal_started(&self) -> bool {
        self.core.disposal_started()
    }

    /// The key of the owner's queued-announcement count (R9.8).
    fn key(self: &Arc<Self>) -> usize {
        Arc::as_ptr(self) as usize
    }
}

/// The process-wide override of R19.13: 0 unset, 1 off, 2 on.
static DEVELOPMENT_OVERRIDE: AtomicU8 = AtomicU8::new(0);

/// Overrides the development switch for every owner and every drain, in every
/// build (R19.13); `None` returns the decision to R19.11.
pub(crate) fn set_development_diagnostics(enabled: Option<bool>) {
    let stored = match enabled {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    };
    DEVELOPMENT_OVERRIDE.store(stored, Ordering::Relaxed);
}

/// The switch of `owner`, or of a drain whose bound owner is `owner` (R19.11):
/// the override when set, else the owner's switch, else `debug_assertions`.
pub(crate) fn development_diagnostics_for(owner: Option<&NodeOwner>) -> bool {
    match DEVELOPMENT_OVERRIDE.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => owner.map_or(cfg!(debug_assertions), |owner| {
            owner.development_diagnostics
        }),
    }
}

// ── Nodes (R3, R6.8) ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeKind {
    State,
    Signal,
    Computed,
    Memo,
    Announcement,
    Invalidation,
    /// A library property of a view-model (R15.1): a version counter that its
    /// publication point bumps.
    Native,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Clean,
    Check,
    Dirty,
}

/// A node's equality (R6.10): `PartialEq` runs directly, a custom one is user
/// code with its own context.
#[derive(Clone)]
enum Equality {
    PartialEq(fn(&dyn Any, &dyn Any) -> bool),
    Custom(CustomEquality),
}

impl Equality {
    fn partial_eq<T: PartialEq + 'static>() -> Self {
        Self::PartialEq(|a, b| a.downcast_ref::<T>() == b.downcast_ref::<T>())
    }

    fn custom<T: 'static>(equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static) -> Self {
        Self::Custom(Arc::new(move |a: &dyn Any, b: &dyn Any| {
            match (a.downcast_ref::<T>(), b.downcast_ref::<T>()) {
                (Some(a), Some(b)) => equals(a, b),
                _ => false,
            }
        }))
    }
}

enum Observer {
    Derived(Weak<Node>),
    Frame(Weak<Frame>),
}

impl Observer {
    fn is_live(&self) -> bool {
        match self {
            Self::Derived(node) => node.strong_count() > 0,
            Self::Frame(frame) => frame.strong_count() > 0,
        }
    }
}

/// The value and error state of a node when its epoch began (R6.5).
#[derive(Default)]
struct Snapshot {
    epoch: u64,
    value: Option<Value>,
    error: Option<ReactiveError>,
    evaluated: bool,
}

/// The last comparison made in an epoch, reused by the changed set (R6.5).
#[derive(Default)]
struct Comparison {
    epoch: u64,
    pair: Option<(Value, Value)>,
    equal: bool,
}

struct NodeData {
    /// `None` only for a derived node that has no value yet.
    value: Option<Value>,
    error: Option<ReactiveError>,
    /// Grows by one whenever the value or the error state changes (R6.3).
    version: u64,
    height: u32,
    observers: BTreeMap<u64, Observer>,
    snapshot: Snapshot,
    comparison: Comparison,
    sources: Vec<Arc<Node>>,
    color: Color,
    evaluated: bool,
    /// The commit that last changed the node, by `Graph::commits` (R18.2).
    committed: u64,
    /// The settle that last failed the node: a failed node is evaluated again
    /// at most once per settle (R3.9).
    error_settle: u64,
    /// A published computed of an activated view-model (R6.4 i). Phase 1
    /// marks it with this flag; #2126 sets it at activation.
    activated: bool,
    /// The function of a computed or a memo. The graph release drops it once
    /// the node has an outcome (R17.1); a node that was never evaluated keeps
    /// it for its direct reads (R5.6).
    compute: Option<Compute>,
}

/// A node of any kind, with its value type erased.
pub(crate) struct Node {
    index: u64,
    kind: NodeKind,
    owner: Option<Arc<NodeOwner>>,
    name: Cow<'static, str>,
    equality: Equality,
    /// Set by the graph release (R17.1): no edge leads to or from the node,
    /// and a frame that read it during its run does not keep it (R17.2).
    released: AtomicBool,
    data: Mutex<NodeData>,
}

impl Node {
    fn new(
        kind: NodeKind,
        owner: Option<&Arc<NodeOwner>>,
        name: Cow<'static, str>,
        value: Option<Value>,
        equality: Equality,
        compute: Option<Compute>,
    ) -> Arc<Self> {
        Arc::new(Self {
            index: next_index(),
            kind,
            owner: owner.cloned(),
            name,
            equality,
            released: AtomicBool::new(false),
            data: Mutex::new(NodeData {
                value,
                error: None,
                version: 0,
                height: 0,
                observers: BTreeMap::new(),
                snapshot: Snapshot::default(),
                comparison: Comparison::default(),
                sources: Vec::new(),
                color: Color::Dirty,
                evaluated: false,
                committed: 0,
                error_settle: 0,
                activated: false,
                compute,
            }),
        })
    }

    fn is_derived(&self) -> bool {
        matches!(self.kind, NodeKind::Computed | NodeKind::Memo)
    }

    /// The node's function, while the graph release has not dropped it.
    fn compute(&self) -> Option<Compute> {
        lock(&self.data).compute.clone()
    }

    fn is_released(&self) -> bool {
        self.released.load(Ordering::Acquire)
    }

    fn owner_disposed(&self) -> bool {
        self.owner.as_ref().is_some_and(|owner| owner.is_disposed())
    }

    /// A state node, or a computed of an activated view-model, is announced (R3).
    fn is_published(&self) -> bool {
        self.owner.is_some()
            && match self.kind {
                NodeKind::State => true,
                NodeKind::Computed => lock(&self.data).activated,
                _ => false,
            }
    }

    /// `Class(name).node`, or the node name for a node with no owner.
    fn describe(&self) -> String {
        match &self.owner {
            Some(owner) => format!("{}.{}", owner.label(), self.name),
            None => self.name.to_string(),
        }
    }

    fn version(&self) -> u64 {
        lock(&self.data).version
    }

    fn height(&self) -> u32 {
        lock(&self.data).height
    }

    fn color(&self) -> Color {
        lock(&self.data).color
    }

    fn current(&self) -> Value {
        let value = lock(&self.data).value.clone();
        value.expect("a source node has a value")
    }

    fn live_observers<O>(&self, pick: impl Fn(&Observer) -> Option<O>) -> Vec<O> {
        let mut data = lock(&self.data);
        data.observers.retain(|_, observer| observer.is_live());
        data.observers.values().filter_map(pick).collect()
    }

    fn derived_observers(&self) -> Vec<Arc<Node>> {
        self.live_observers(|observer| match observer {
            Observer::Derived(node) => node.upgrade(),
            Observer::Frame(_) => None,
        })
    }

    fn frame_observers(&self) -> Vec<Arc<Frame>> {
        self.live_observers(|observer| match observer {
            Observer::Frame(frame) => frame.upgrade(),
            Observer::Derived(_) => None,
        })
    }
}

fn typed<T: NodeValue>(value: &Value) -> T {
    (**value)
        .downcast_ref::<T>()
        .expect("a node holds values of its handle's type")
        .clone()
}

/// A state node or a signal (R3.1, R3.11).
#[derive(Clone)]
pub(crate) struct Source<T> {
    node: Arc<Node>,
    value: PhantomData<fn() -> T>,
}

impl<T: NodeValue> Source<T> {
    /// A published state node; its equality is `PartialEq` (R3.1).
    pub(crate) fn state(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        initial: T,
    ) -> Self {
        Self::new(
            NodeKind::State,
            owner,
            name,
            initial,
            Equality::partial_eq::<T>(),
        )
    }

    /// A published state node with a custom equality (R3.1, R6.10).
    pub(crate) fn state_with(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        initial: T,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self::new(
            NodeKind::State,
            owner,
            name,
            initial,
            Equality::custom(equals),
        )
    }

    /// A private signal, which is never announced (R3.11).
    pub(crate) fn signal(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        initial: T,
    ) -> Self {
        Self::new(
            NodeKind::Signal,
            owner,
            name,
            initial,
            Equality::partial_eq::<T>(),
        )
    }

    fn new(
        kind: NodeKind,
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        initial: T,
        equality: Equality,
    ) -> Self {
        let initial: Value = Arc::new(initial);
        let node = Node::new(kind, owner, name.into(), Some(initial), equality, None);
        Self {
            node,
            value: PhantomData,
        }
    }

    /// A tracked read (R5.1).
    pub(crate) fn get(&self) -> T {
        typed(&read_source(&self.node))
    }

    /// An untracked read (R5.5).
    pub(crate) fn peek(&self) -> T {
        typed(&self.node.current())
    }

    /// One write (R6.1). Inside an evaluation frame it returns the write error
    /// and applies nothing (R6.2, R16.7).
    pub(crate) fn set(&self, value: T) -> Result<(), ReactiveError> {
        write_sources(vec![self.assign(value)]).map(|_accepted| ())
    }

    /// One key of a multi-node write (R6.1); see `write_sources`.
    pub(crate) fn assign(&self, value: T) -> Assignment {
        Assignment {
            node: Arc::clone(&self.node),
            value: Arc::new(value),
        }
    }
}

/// An announcement or an invalidation node: a version counter (R3.10, R15.3).
#[derive(Clone)]
pub(crate) struct Version {
    node: Arc<Node>,
}

impl Version {
    /// An announcement node for a name of a source that is not a node (R15.3).
    pub(crate) fn announcement(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::new(NodeKind::Announcement, owner, name.into())
    }

    /// The native node `name` of a view-model, or of a library object that
    /// has no owner (R15.1).
    fn native(owner: Option<&Arc<NodeOwner>>, name: &'static str) -> Self {
        Self::new(NodeKind::Native, owner, Cow::Borrowed(name))
    }

    fn new(kind: NodeKind, owner: Option<&Arc<NodeOwner>>, name: Cow<'static, str>) -> Self {
        let value: Value = Arc::new(0_u64);
        let node = Node::new(
            kind,
            owner,
            name,
            Some(value),
            Equality::partial_eq::<u64>(),
            None,
        );
        Self { node }
    }

    /// A tracked read of the version (R5.1).
    pub(crate) fn get(&self) -> u64 {
        typed(&read_source(&self.node))
    }
}

/// A computed or a memo (R3.2, R3.9, R3.11).
#[derive(Clone)]
pub(crate) struct Derived<T> {
    node: Arc<Node>,
    invalidation: Version,
    value: PhantomData<fn() -> T>,
}

impl<T: NodeValue> Derived<T> {
    /// A computed; its equality is `PartialEq` (R3.2).
    pub(crate) fn computed(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
    ) -> Self {
        Self::new(
            NodeKind::Computed,
            owner,
            name,
            Equality::partial_eq::<T>(),
            move |_| evaluate(),
        )
    }

    /// A computed with a custom equality (R3.2, R6.10).
    pub(crate) fn computed_with(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> Self {
        Self::new(
            NodeKind::Computed,
            owner,
            name,
            Equality::custom(equals),
            move |_| evaluate(),
        )
    }

    /// A private memo: evaluated lazily, never announced; its function gets
    /// the previous value (R3.11).
    pub(crate) fn memo(
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        evaluate: impl Fn(Option<&T>) -> T + Send + Sync + 'static,
    ) -> Self {
        Self::new(
            NodeKind::Memo,
            owner,
            name,
            Equality::partial_eq::<T>(),
            evaluate,
        )
    }

    fn new(
        kind: NodeKind,
        owner: Option<&Arc<NodeOwner>>,
        name: impl Into<Cow<'static, str>>,
        equality: Equality,
        evaluate: impl Fn(Option<&T>) -> T + Send + Sync + 'static,
    ) -> Self {
        let name = name.into();
        let invalidation = Version::new(
            NodeKind::Invalidation,
            owner,
            format!("{name}:invalidate").into(),
        );
        let first_read = invalidation.clone();
        let compute: Compute = Arc::new(move |previous: Option<Value>| {
            // Every evaluation reads the invalidation node first (R3.10, R6.1).
            first_read.get();
            let previous = previous
                .as_deref()
                .and_then(|value| value.downcast_ref::<T>());
            let value: Value = Arc::new(evaluate(previous));
            value
        });
        let node = Node::new(kind, owner, name, None, equality, Some(compute));
        Self {
            node,
            invalidation,
            value: PhantomData,
        }
    }

    /// A tracked read (R3.9, R5.4). A node in error state panics with the
    /// error's text (R16.1, R16.7, R16.8).
    pub(crate) fn get(&self) -> T {
        match read_derived(&self.node, true) {
            Ok(value) => typed(&value),
            Err(error) => raise(error),
        }
    }

    /// A tracked read that returns the error state instead of panicking.
    pub(crate) fn try_get(&self) -> Result<T, ReactiveError> {
        read_derived(&self.node, true).map(|value| typed(&value))
    }

    /// An untracked read that still brings the node up to date (R3.11, R5.5).
    pub(crate) fn peek(&self) -> T {
        match read_derived(&self.node, false) {
            Ok(value) => typed(&value),
            Err(error) => raise(error),
        }
    }

    /// One write that bumps the invalidation node (R6.1).
    pub(crate) fn invalidate(&self) -> Result<(), ReactiveError> {
        bump_versions(&[&self.invalidation])
    }

    /// The invalidation node, so that several computeds can be invalidated in
    /// one write (`invalidate(...names)`, R6.1).
    pub(crate) fn invalidation(&self) -> &Version {
        &self.invalidation
    }

    /// Activates the computed at graph level: it becomes published and eager,
    /// and its baseline is evaluated silently (R4.1 step 3, R6.4 i).
    pub(crate) fn activate(&self) {
        activate_node(&self.node);
    }
}

fn activate_node(node: &Arc<Node>) {
    lock(&node.data).activated = true;
    take_baselines(std::slice::from_ref(node));
}

// ── Frames and tracking (R5, R18.7) ──────────────────────────────────────────

#[derive(Clone)]
enum Consumer {
    Derived(Arc<Node>),
    Frame(Arc<Frame>),
}

impl Consumer {
    fn index(&self) -> u64 {
        match self {
            Self::Derived(node) => node.index,
            Self::Frame(frame) => frame.index,
        }
    }

    fn observer(&self) -> Observer {
        match self {
            Self::Derived(node) => Observer::Derived(Arc::downgrade(node)),
            Self::Frame(frame) => Observer::Frame(Arc::downgrade(frame)),
        }
    }
}

/// The reads of one run of a frame (R5.1, R5.2).
struct Tracker {
    consumer: Consumer,
    recorded: Vec<Arc<Node>>,
    /// The version of each read node when the frame first read it (R9.2).
    versions: Vec<u64>,
    seen: HashSet<u64>,
    /// The frame's generation when the run began: a stop or a release during
    /// the run moves it (R12.4, R17.1).
    generation: u64,
    /// The tracker of the enclosing frame, which a command predicate's reads
    /// also count for (R10.2); `None` for every other run.
    enclosing: Option<Box<Tracker>>,
}

impl Tracker {
    fn new(consumer: Consumer) -> Self {
        let generation = match &consumer {
            Consumer::Frame(frame) => lock(&frame.data).begin_run(),
            Consumer::Derived(_) => 0,
        };
        Self {
            consumer,
            recorded: Vec::new(),
            versions: Vec::new(),
            seen: HashSet::new(),
            generation,
            enclosing: None,
        }
    }

    /// Whether the consumer keeps the reads of this run: a frame that was
    /// stopped or released during its run keeps none (R12.4, R17.1), nor does
    /// a released node.
    fn keeps_reads(&self) -> bool {
        match &self.consumer {
            Consumer::Frame(frame) => lock(&frame.data).generation == self.generation,
            Consumer::Derived(node) => !node.is_released(),
        }
    }

    /// Replaces the consumer's sources with the reads of the run and drops the
    /// edges that the run did not renew (R5.2). A node that the graph release
    /// removed while the run read it is not kept (R17.2), and a consumer that
    /// keeps no reads only removes the edges that the run made.
    fn commit(self) {
        // What the step drops is released after it.
        let mut released = Vec::new();
        let structure = structure();
        self.commit_reads(&mut released);
        drop(structure);
    }

    fn commit_reads(self, released: &mut Vec<Arc<Node>>) {
        let keeps = self.keeps_reads();
        let Self {
            consumer,
            mut recorded,
            mut versions,
            seen,
            ..
        } = self;
        if !keeps || recorded.iter().any(|node| node.is_released()) {
            let mut kept = (Vec::new(), Vec::new());
            let mut dropped = Vec::new();
            for (node, version) in recorded.into_iter().zip(versions) {
                if keeps && !node.is_released() {
                    kept.0.push(node);
                    kept.1.push(version);
                } else {
                    dropped.push(node);
                }
            }
            (recorded, versions) = kept;
            let current = match &consumer {
                Consumer::Derived(node) => lock(&node.data).sources.clone(),
                Consumer::Frame(frame) => lock(&frame.data).sources.clone(),
            };
            for node in dropped
                .iter()
                .filter(|node| !current.iter().any(|source| Arc::ptr_eq(source, node)))
            {
                unlink(node, consumer.index());
            }
            released.extend(dropped);
            released.extend(current);
            if !keeps {
                if let Consumer::Frame(frame) = &consumer {
                    lock(&frame.data).end_run();
                }
                return;
            }
        }
        let old = match &consumer {
            Consumer::Derived(node) => std::mem::replace(&mut lock(&node.data).sources, recorded),
            Consumer::Frame(frame) => {
                let mut guard = lock(&frame.data);
                let data = &mut *guard;
                let overlapped = data.end_run();
                match data.union.as_mut() {
                    // A run that overlapped a run of another thread drops no
                    // edge, because the other run may have read the node.
                    None if overlapped => {
                        for (node, version) in recorded.into_iter().zip(versions) {
                            if data.sources.iter().any(|known| Arc::ptr_eq(known, &node)) {
                                released.push(node);
                            } else {
                                data.sources.push(node);
                                data.versions.push(version);
                            }
                        }
                        Vec::new()
                    }
                    // R10.2: a parameterized command keeps the union of the
                    // reads since its last raise, so it drops no edge.
                    Some(union) => {
                        for (node, version) in recorded.into_iter().zip(versions) {
                            if union.insert(node.index) {
                                data.sources.push(node);
                                data.versions.push(version);
                            } else {
                                released.push(node);
                            }
                        }
                        Vec::new()
                    }
                    None => {
                        data.versions = versions;
                        std::mem::replace(&mut data.sources, recorded)
                    }
                }
            }
        };
        for source in old.iter().filter(|source| !seen.contains(&source.index)) {
            unlink(source, consumer.index());
        }
        released.extend(old);
        if let Consumer::Derived(node) = &consumer {
            update_height(node);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RecordKind {
    /// An evaluation frame: a write inside it fails it (R16.7).
    Evaluation,
    /// An equality context: it records nothing to fail (R16.7, Rust case).
    Equality,
    /// A direct call of a function (R5.6): no frame of its own, so a write
    /// inside it belongs to the enclosing frame.
    Direct,
}

/// A running evaluation frame, equality context or direct call on this thread.
struct FrameRecord {
    kind: RecordKind,
    /// The write error that marked the frame failed (R16.7).
    failed: Option<ReactiveError>,
    /// The error that the last failing read in the frame raised.
    raised: Option<ReactiveError>,
    /// The error of the panic that a command caught from its predicate, which
    /// ran in the frame (R19.6).
    caught: Option<ReactiveError>,
}

impl FrameRecord {
    fn new(kind: RecordKind) -> Self {
        Self {
            kind,
            failed: None,
            raised: None,
            caught: None,
        }
    }
}

/// A command caught `payload`, the panic of its predicate, which then reads
/// false: when a read of a node in a write or cycle error raised it, the frame
/// of the predicate keeps the error for its report (R19.6). The panic of an
/// `unwrap()` of `try_get()` has another text, so it is not noted. With
/// tracked predicates off no predicate has a frame.
pub(crate) fn note_caught_predicate(payload: &(dyn Any + Send)) {
    if !tracked_predicates_enabled() {
        return;
    }
    with_local(|local| {
        let Some(record) = local.frames.last_mut() else {
            return;
        };
        if matches!(
            record.raised,
            Some(ReactiveError::Write(_) | ReactiveError::Cycle(_))
        ) {
            record.caught = Some(failure_of(payload, record.raised.clone()));
        }
    });
}

/// Runs `f` with a record of `kind` on this thread's stack and returns the
/// record with the result. `f` must not unwind.
fn with_record<R>(kind: RecordKind, f: impl FnOnce() -> R) -> (R, FrameRecord) {
    with_local(|local| local.frames.push(FrameRecord::new(kind)));
    let result = f();
    let record = with_local(|local| local.frames.pop());
    (result, record.expect("the record pushed for this call"))
}

struct Local {
    /// The frame that records reads; `None` when untracked (R5.1, R5.5).
    tracker: Option<Tracker>,
    /// The running evaluation frames, equality contexts and direct calls,
    /// innermost last.
    frames: Vec<FrameRecord>,
    /// The number of open change scopes (R7.1, R7.2).
    change_depth: usize,
    /// The reactions whose start or run is in progress, innermost last: a
    /// reaction registered during one of them belongs to that run (R12.10).
    runs: Vec<Arc<Reaction>>,
    /// The activations in progress, and the alive reactions that they start
    /// once the outermost one returned (R4.1, R12.5).
    activations: usize,
    alive: Vec<Arc<Reaction>>,
    /// The probe frame that runs, if any (R19.1).
    probe: Option<Box<diagnostics::Probe>>,
    /// Code that the diagnostics call runs: no read is a consumer's (R19.1).
    diagnosing: bool,
    /// The derived nodes whose functions run on this thread, innermost last,
    /// each with the cycle that a read closed through it (R16.8). Another
    /// thread may evaluate the same node at the same time (R18.4).
    evaluating: Vec<(u64, Option<ReactiveError>)>,
    /// How deep the calls of this thread hold the drain gate (`gate`).
    gate_depth: usize,
    /// The open calls whose wait for the gate was refused, with every call
    /// inside them (R18.2).
    refusals: usize,
    /// A refused call committed: its end requests a settle (R18.2).
    ungated_commits: bool,
    /// The library operations of this thread take the gate
    /// (`native::library_gate`).
    gated: bool,
}

impl Local {
    const NEW: Self = Self {
        tracker: None,
        frames: Vec::new(),
        change_depth: 0,
        runs: Vec::new(),
        activations: 0,
        alive: Vec::new(),
        probe: None,
        diagnosing: false,
        evaluating: Vec::new(),
        gate_depth: 0,
        refusals: 0,
        ungated_commits: false,
        gated: false,
    };
}

thread_local! {
    /// Frames, change scopes and the calls that hold the gate are per thread
    /// (R18.7).
    static LOCAL: RefCell<Local> = const { RefCell::new(Local::NEW) };
}

fn with_local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|local| f(&mut local.borrow_mut()))
}

/// Clears the running tracker and restores it on drop, also while unwinding.
pub(crate) struct Untracked(Option<Tracker>);

impl Untracked {
    fn enter() -> Self {
        Self(with_local(|local| local.tracker.take()))
    }
}

impl Drop for Untracked {
    fn drop(&mut self) {
        let saved = self.0.take();
        with_local(|local| local.tracker = saved);
    }
}

/// Runs `f` without recording its reads in the running frame (R5.5). An
/// evaluation frame stays one.
pub(crate) fn untracked<R>(f: impl FnOnce() -> R) -> R {
    let _untracked = Untracked::enter();
    f()
}

/// Installs the edge from `node` to `consumer` and returns the version that
/// the consumer reads.
fn link(node: &Node, consumer: &Consumer) -> u64 {
    let mut data = lock(&node.data);
    data.observers
        .entry(consumer.index())
        .or_insert_with(|| consumer.observer());
    data.version
}

fn unlink(node: &Node, consumer: u64) {
    lock(&node.data).observers.remove(&consumer);
}

/// The graph release of one node (R17.1): every edge to and from `node` goes.
/// Its dependents keep their values and no longer read it, so no frame keeps
/// it, or its source, reachable (R17.2). The node keeps its last value for
/// its readers (R5.6), and a derived node that has an outcome drops its
/// function. Idempotent.
fn release_node(node: &Arc<Node>) {
    // What the step removes is released after it.
    let removed = {
        let _structure = structure();
        remove_edges(node)
    };
    drop(removed);
}

/// The edges and the function that [`release_node`] takes.
struct RemovedEdges {
    _nodes: Vec<Arc<Node>>,
    _frames: Vec<Arc<Frame>>,
    _compute: Option<Compute>,
}

fn remove_edges(node: &Arc<Node>) -> RemovedEdges {
    node.released.store(true, Ordering::Release);
    let (observers, sources, compute) = {
        let mut data = lock(&node.data);
        let compute = if data.evaluated {
            data.compute.take()
        } else {
            None
        };
        (
            std::mem::take(&mut data.observers),
            std::mem::take(&mut data.sources),
            compute,
        )
    };
    for source in &sources {
        unlink(source, node.index);
    }
    let mut removed = RemovedEdges {
        _nodes: sources,
        _frames: Vec::new(),
        _compute: compute,
    };
    for observer in observers.into_values() {
        match observer {
            Observer::Derived(consumer) => {
                if let Some(consumer) = consumer.upgrade() {
                    let mut data = lock(&consumer.data);
                    let index = data.sources.iter().position(|s| Arc::ptr_eq(s, node));
                    let source = index.map(|index| data.sources.remove(index));
                    drop(data);
                    removed._nodes.extend(source);
                    removed._nodes.push(consumer);
                }
            }
            Observer::Frame(frame) => {
                if let Some(frame) = frame.upgrade() {
                    let mut data = lock(&frame.data);
                    if let Some(index) = data.sources.iter().position(|s| Arc::ptr_eq(s, node)) {
                        if index < data.versions.len() {
                            data.versions.remove(index);
                        }
                        if let Some(union) = data.union.as_mut() {
                            union.remove(&node.index);
                        }
                        removed._nodes.push(data.sources.remove(index));
                    }
                    drop(data);
                    removed._frames.push(frame);
                }
            }
        }
    }
    removed
}

/// Records a read of `node` in the running frame and installs the edge (R5.1),
/// and in each enclosing frame that a command predicate's reads pass through
/// to (R10.2). A node never depends on itself (R5.5).
fn track(node: &Arc<Node>) {
    with_local(|local| {
        let mut tracker = local.tracker.as_mut();
        while let Some(current) = tracker {
            if current.consumer.index() != node.index && current.seen.insert(node.index) {
                current.recorded.push(Arc::clone(node));
                // The first read decides: a later change makes the frame run
                // again (R9.2). The edge and the version are one step, and the
                // caller reads the value after it, so a commit of another
                // thread either comes before the read or finds the edge.
                current.versions.push(link(node, &current.consumer));
            }
            tracker = current.enclosing.as_deref_mut();
        }
    });
}

fn update_height(node: &Node) {
    let sources = lock(&node.data).sources.clone();
    let deepest = sources
        .iter()
        .map(|source| source.height())
        .max()
        .unwrap_or(0);
    lock(&node.data).height = deepest + 1;
}

/// The outcome of one run of a frame.
struct FrameRun<T> {
    result: Result<T, Payload>,
    failed: Option<ReactiveError>,
    raised: Option<ReactiveError>,
    caught: Option<ReactiveError>,
}

impl<T> FrameRun<T> {
    /// The outcome of a run with the record that it left.
    fn new(result: Result<T, Payload>, record: FrameRecord) -> Self {
        Self {
            result,
            failed: record.failed,
            raised: record.raised,
            caught: record.caught,
        }
    }

    /// The value, or the error that failed the frame: a write whatever the
    /// function returned (R16.7), or its panic (R16.1).
    fn outcome(self) -> Result<T, ReactiveError> {
        match self.result {
            Ok(value) => self.failed.map_or(Ok(value), Err),
            Err(payload) => Err(failure_of(&*payload, self.raised)),
        }
    }
}

impl FrameRun<bool> {
    /// The result of a command predicate, false when its frame failed
    /// (R16.4), with the error of the write that failed it, or of the panic
    /// that the command caught from it (R19.6). Both make it false.
    fn admission(self) -> (bool, Option<ReactiveError>) {
        let admitted = matches!((&self.result, &self.failed), (Ok(true), None));
        (admitted, self.failed.or(self.caught))
    }
}

/// Runs `f` in the frame of `consumer`; its reads become the consumer's
/// sources, also when it panics (R5.2, R16.4 to R16.6).
fn run_frame<T>(consumer: Consumer, evaluation: bool, f: impl FnOnce() -> T) -> FrameRun<T> {
    run_frame_in(consumer, evaluation, false, f)
}

/// [`run_frame`]; with `pass_through` the reads also count for the running
/// frame, which the run's tracker holds meanwhile (R10.2).
fn run_frame_in<T>(
    consumer: Consumer,
    evaluation: bool,
    pass_through: bool,
    f: impl FnOnce() -> T,
) -> FrameRun<T> {
    let mut tracker = Tracker::new(consumer);
    let saved = with_local(|local| {
        let saved = local.tracker.take();
        if pass_through {
            tracker.enclosing = saved.map(Box::new);
            local.tracker = Some(tracker);
            None
        } else {
            local.tracker = Some(tracker);
            saved
        }
    });
    let run = || catch_unwind(AssertUnwindSafe(f));
    let (result, record) = if evaluation {
        with_record(RecordKind::Evaluation, run)
    } else {
        (run(), FrameRecord::new(RecordKind::Direct))
    };
    let tracker = with_local(|local| {
        let mut tracker = local.tracker.take();
        local.tracker = match tracker.as_mut() {
            Some(tracker) if pass_through => tracker.enclosing.take().map(|enclosing| *enclosing),
            _ => saved,
        };
        tracker
    });
    if let Some(tracker) = tracker {
        tracker.commit();
    }
    FrameRun::new(result, record)
}

/// Refuses a write inside an evaluation frame before anything changes (R6.2,
/// R16.7), and marks the running frame failed unless it is an equality.
fn assert_writable(what: &str) -> Result<(), ReactiveError> {
    with_local(|local| {
        let mut running = local.frames.iter_mut().rev();
        let Some(record) = running.find(|record| record.kind != RecordKind::Direct) else {
            return Ok(());
        };
        let error = ReactiveError::Write(format!(
            "{what} inside an evaluation frame (a computed, a memo, a command predicate, \
             a reaction select or an equality) is not allowed"
        ));
        if record.kind == RecordKind::Evaluation && record.failed.is_none() {
            record.failed = Some(error.clone());
        }
        Err(error)
    })
}

/// A command predicate or a reaction: a frame that a settle affects (R6.6).
pub(crate) struct Frame {
    index: u64,
    owner: Arc<NodeOwner>,
    role: Role,
    data: Mutex<FrameData>,
}

/// What a frame is, and what a settle that affects it queues (R6.6 b, c).
enum Role {
    /// A command: one raise of the callback (`commands`).
    Command(Callback),
    /// A reaction at graph level, for the tests of the graph core: one run of
    /// the callback, named `kind` in the overflow report (R9.6).
    Run(&'static str, Callback),
    /// A reaction of a view-model (R12), named `kind` (R9.6).
    Reaction(&'static str, Weak<Reaction>),
}

#[derive(Default)]
struct FrameData {
    sources: Vec<Arc<Node>>,
    versions: Vec<u64>,
    /// Set by a settle that changed a node the reaction read (R9.2).
    dirty: bool,
    /// Moves at each stop or release, so a run in progress keeps none of its
    /// reads (R12.4, R17.1).
    generation: u64,
    /// The indices of the sources of a parameterized command, which keeps
    /// the union of its reads since its last raise as a set, so that it grows
    /// linearly (R10.2); `None` for every other frame.
    union: Option<HashSet<u64>>,
    /// The runs in progress, on every thread: a command predicate can run on
    /// several at once.
    runs: usize,
    /// Set when a run started during another one, until no run is left.
    overlapped: bool,
}

impl FrameData {
    /// A run starts; returns the generation that it belongs to.
    fn begin_run(&mut self) -> u64 {
        self.overlapped |= self.runs > 0;
        self.runs += 1;
        self.generation
    }

    /// A run ends; returns whether it overlapped another one.
    fn end_run(&mut self) -> bool {
        let overlapped = self.overlapped;
        self.runs -= 1;
        self.overlapped &= self.runs > 0;
        overlapped
    }
}

impl Frame {
    /// A command frame: a settle that changes a node it read queues one
    /// raise of `on_raise` and clears its reads (R6.6 b, R10.3).
    pub(crate) fn command(
        owner: &Arc<NodeOwner>,
        on_raise: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::new(owner, Role::Command(Arc::new(on_raise)))
    }

    /// The frame of a command predicate (R10.2), which raises with `on_raise`;
    /// with `union` it keeps the reads of every evaluation since its last
    /// raise.
    fn predicate(owner: &Arc<NodeOwner>, union: bool, on_raise: Callback) -> Arc<Self> {
        let frame = Self::new(owner, Role::Command(on_raise));
        if union {
            lock(&frame.data).union = Some(HashSet::new());
        }
        frame
    }

    /// A reaction frame of `kind`: a settle that changes a node it read marks
    /// it dirty and queues one run of `run` (R6.6 c, R9.2).
    pub(crate) fn reaction(
        owner: &Arc<NodeOwner>,
        kind: &'static str,
        run: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::new(owner, Role::Run(kind, Arc::new(run)))
    }

    fn new(owner: &Arc<NodeOwner>, role: Role) -> Arc<Self> {
        Arc::new(Self {
            index: next_index(),
            owner: Arc::clone(owner),
            role,
            data: Mutex::new(FrameData::default()),
        })
    }

    fn is_command(&self) -> bool {
        matches!(self.role, Role::Command(_))
    }

    /// `Class(name):command#index` or `Class(name):kind#index` (R9.6).
    fn describe(&self) -> String {
        let kind = match &self.role {
            Role::Command(_) => "command",
            Role::Run(kind, _) | Role::Reaction(kind, _) => kind,
        };
        format!("{}:{kind}#{}", self.owner.label(), self.index)
    }

    /// Runs `f` as an evaluation frame of this frame, such as a command
    /// predicate (R10.2). A panic or a write fails the run, the reads stay,
    /// and the caller's kind decides the result (R16.4).
    pub(crate) fn evaluate<T>(self: &Arc<Self>, f: impl FnOnce() -> T) -> Result<T, ReactiveError> {
        let run = run_frame(Consumer::Frame(Arc::clone(self)), true, f);
        native::commit_deferred();
        run.outcome()
    }

    /// [`Self::evaluate`] for a command predicate: its reads also count for
    /// the running frame, so a computed that calls `can_execute()` depends
    /// on the same nodes (R10.2).
    fn evaluate_predicate(
        self: &Arc<Self>,
        check: impl FnOnce() -> bool,
    ) -> (bool, Option<ReactiveError>) {
        let run = run_frame_in(Consumer::Frame(Arc::clone(self)), true, true, check);
        native::commit_deferred();
        run.admission()
    }

    /// Starts a reaction with its first run as a drain entry (R12.9 at graph
    /// level): the runs that its writes queue come after it.
    pub(crate) fn start(self: &Arc<Self>) -> Result<(), ReactiveError> {
        let _gate = Gate::enter();
        lock(&self.data).dirty = true;
        graph().drain_owner = Some(Arc::clone(&self.owner));
        graph().enqueue(Entry::Run(Arc::clone(self)));
        drain()
    }

    /// A settle changed a node that the frame read: the entry to queue, if any.
    /// A command whose owner started its disposal queues no raise (R9.2).
    fn affected(self: &Arc<Self>) -> Option<Entry> {
        match &self.role {
            Role::Command(_) => {
                self.forget_sources();
                (!self.owner.disposal_started()).then(|| Entry::Raise(Arc::clone(self)))
            }
            Role::Run(..) => {
                lock(&self.data).dirty = true;
                Some(Entry::Run(Arc::clone(self)))
            }
            Role::Reaction(_, reaction) => reaction.upgrade()?.affected(),
        }
    }

    /// Forgets the sources and removes their edges to the frame: a command's
    /// raise (R6.6 b), a reaction's stop (R12.4) or the graph release (R17.1).
    /// A run in progress then keeps none of its reads.
    fn forget_sources(&self) {
        let structure = structure();
        let sources = {
            let mut data = lock(&self.data);
            data.versions.clear();
            data.generation += 1;
            if let Some(union) = data.union.as_mut() {
                union.clear();
            }
            std::mem::take(&mut data.sources)
        };
        for source in &sources {
            unlink(source, self.index);
        }
        drop(structure);
        drop(sources);
    }

    /// True when a node the frame read changed after the frame read it (R9.2).
    fn changed_since_read(&self) -> bool {
        let (sources, versions) = {
            let data = lock(&self.data);
            (data.sources.clone(), data.versions.clone())
        };
        sources
            .iter()
            .zip(versions)
            .any(|(source, version)| source.version() != version)
    }

    /// The skip rule of R9.2 after a run: a reaction marked dirty by its own
    /// writes stays dirty only when a node it read changed after it read it.
    fn settle_dirty(&self) {
        let dirty = lock(&self.data).dirty;
        if dirty && !self.changed_since_read() {
            lock(&self.data).dirty = false;
        }
    }

    /// Takes the dirty flag: whether a run is due (R9.2).
    fn take_dirty(&self) -> bool {
        std::mem::replace(&mut lock(&self.data).dirty, false)
    }

    /// One run entry (R9.2): skipped when the reaction is no longer dirty; the
    /// run clears the flag first, and afterwards the reaction stays dirty only
    /// when a node it read changed after it read it. A view-model's reaction
    /// decides its own run.
    fn process(self: &Arc<Self>) {
        let run = match &self.role {
            Role::Run(_, run) => run,
            Role::Reaction(_, reaction) => {
                if let Some(reaction) = reaction.upgrade() {
                    reaction.process();
                }
                return;
            }
            Role::Command(_) => return,
        };
        if !self.take_dirty() {
            return;
        }
        let run = run_frame(Consumer::Frame(Arc::clone(self)), false, || run());
        if let Err(payload) = run.result {
            resume_unwind(payload);
        }
        self.settle_dirty();
    }
}

// ── Equalities (R6.10) ───────────────────────────────────────────────────────

/// Calls an equality. `PartialEq` runs directly. A custom equality runs
/// untracked, as an evaluation frame that a write does not mark failed, and
/// a panic counts as "not equal" and is reported once (R6.10, R16.11).
fn compare_values(equality: &Equality, a: &Value, b: &Value) -> bool {
    call_equality(equality, a, b).unwrap_or_else(|payload| {
        report_stream_fed(Failure::Payload(payload));
        false
    })
}

/// [`compare_values`] without the report: the panic of a custom equality is
/// returned.
fn call_equality(equality: &Equality, a: &Value, b: &Value) -> Result<bool, Payload> {
    let equals = match equality {
        Equality::PartialEq(equals) => return Ok(equals(&**a, &**b)),
        Equality::Custom(equals) => equals,
    };
    let _untracked = Untracked::enter();
    let (result, _) = with_record(RecordKind::Equality, || {
        catch_unwind(AssertUnwindSafe(|| equals(&**a, &**b)))
    });
    result
}

/// Compares two values of `node` and remembers the pair for the changed set
/// of the open epoch (R6.5).
fn compare_for_node(node: &Node, a: &Value, b: &Value) -> bool {
    let equal = compare_values(&node.equality, a, b);
    let mut released = Dropped::default();
    let step = structure();
    remember_comparison(node, a, b, equal, &mut released);
    drop(step);
    equal
}

/// Call it under `STRUCTURE`.
fn remember_comparison(node: &Node, a: &Value, b: &Value, equal: bool, released: &mut Dropped) {
    let Some(epoch) = current_epoch() else {
        return;
    };
    let comparison = Comparison {
        epoch,
        pair: Some((Arc::clone(a), Arc::clone(b))),
        equal,
    };
    let previous = std::mem::replace(&mut lock(&node.data).comparison, comparison);
    if let Some((a, b)) = previous.pair {
        released.values.extend([a, b]);
    }
}

// ── The process-wide graph state (R9.1) ──────────────────────────────────────

struct Epoch {
    id: u64,
    touched: Vec<Arc<Node>>,
}

/// One entry of the drain queue (R9.1).
#[derive(Clone)]
pub(crate) enum Entry {
    Announce(Arc<Node>),
    Raise(Arc<Frame>),
    Run(Arc<Frame>),
    /// What a thread without the gate left to its holder. The development
    /// bound does not count it, and an overflow does not abandon it.
    Request(Request),
}

/// What a thread without the drain gate leaves to its holder.
#[derive(Clone)]
pub(crate) enum Request {
    /// The settle of what the thread committed (R18.2). It is no
    /// announcement of a view-model (R9.8).
    Settle,
    /// Work of the holder: a send behind the queued announcements of its
    /// view-model (R18.8), or an activation or a reaction's start (R18.5).
    Work(Work),
}

/// The closure of a [`Request::Work`], which runs once.
type Work = Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>;

impl Request {
    fn work(work: impl FnOnce() + Send + 'static) -> Self {
        Self::Work(Arc::new(Mutex::new(Some(Box::new(work)))))
    }

    fn run(&self) {
        match self {
            Self::Settle => {
                if let Err(error) = settle_and_drain() {
                    report_stream_fed(Failure::Error(error));
                }
            }
            Self::Work(work) => {
                let work = lock(work).take();
                if let Some(work) = work {
                    if let Err(payload) = catch_unwind(AssertUnwindSafe(work)) {
                        report_stream_fed(Failure::Payload(payload));
                    }
                }
            }
        }
    }
}

impl Entry {
    fn owner(&self) -> Option<&Arc<NodeOwner>> {
        match self {
            Self::Announce(node) => node.owner.as_ref(),
            Self::Raise(frame) | Self::Run(frame) => Some(&frame.owner),
            Self::Request(_) => None,
        }
    }

    /// The bound counts by this index (R9.6): the node of an announcement, the
    /// frame of a raise or a run.
    fn identity(&self) -> u64 {
        match self {
            Self::Announce(node) => node.index,
            Self::Raise(frame) | Self::Run(frame) => frame.index,
            Self::Request(_) => 0,
        }
    }

    /// Names the entry in the overflow diagnostic (R9.6).
    fn describe(&self) -> String {
        match self {
            Self::Announce(node) => node.describe(),
            Self::Raise(frame) | Self::Run(frame) => frame.describe(),
            Self::Request(_) => "request".to_string(),
        }
    }

    fn run(&self) {
        match self {
            Self::Announce(node) => {
                if let Some(owner) = &node.owner {
                    owner.core.announce(node.name.clone());
                }
            }
            Self::Raise(frame) => {
                if let Role::Command(raise) = &frame.role {
                    raise();
                }
            }
            Self::Run(frame) => frame.process(),
            Self::Request(request) => request.run(),
        }
    }
}

struct Repetition {
    entry: Entry,
    count: usize,
}

struct Graph {
    epoch: Option<Epoch>,
    epoch_counter: u64,
    /// The owner of the first node that the open epoch commits (R19.11).
    epoch_owner: Option<Option<Arc<NodeOwner>>>,
    /// The bound owner of the next drain, set by the settle or the start that
    /// begins it (R19.11).
    drain_owner: Option<Arc<NodeOwner>>,
    settling: bool,
    /// A settle evaluated its nodes and decides its changed set, which may
    /// call an equality: no read is then a consumer's (R19.1).
    comparing: bool,
    settle_counter: u64,
    pending: BTreeMap<u64, Arc<Node>>,
    queue: VecDeque<Option<Entry>>,
    /// The thread that runs the active drain, which holds the gate.
    drainer: Option<ThreadId>,
    /// The thread that holds the drain gate (R18.1), and the threads that
    /// wait for it.
    gate_holder: Option<ThreadId>,
    gate_waiters: usize,
    /// The commits so far. The holder of the gate makes none while it
    /// evaluates, so an evaluation that sees the number change checks whether
    /// another thread changed what it read (R18.2).
    commits: u64,
    /// The settle requests in the queue (R18.2).
    settle_requests: usize,
    /// Set while a settle runs, from its request's delivery or its start until
    /// its entries are queued.
    scheduling: bool,
    /// The sends per owner key that threads left to the holder and that are
    /// not made yet (R18.8).
    pending_sends: BTreeMap<usize, usize>,
    /// Queued announcements per owner key, so that a direct send with nothing
    /// queued costs one lookup (R9.8).
    queued_announcements: BTreeMap<usize, usize>,
    flush_depth: usize,
    /// The deliveries of the active drain per entry identity; `None` while no
    /// drain runs or its bound is off (R9.6).
    repetitions: Option<BTreeMap<u64, Repetition>>,
    /// The most repeated entries, once a delivery passed the bound (R9.6).
    overflow: Option<Vec<(Entry, usize)>>,
}

static GRAPH: Mutex<Graph> = Mutex::new(Graph {
    epoch: None,
    epoch_counter: 0,
    epoch_owner: None,
    drain_owner: None,
    settling: false,
    comparing: false,
    settle_counter: 0,
    pending: BTreeMap::new(),
    queue: VecDeque::new(),
    drainer: None,
    gate_holder: None,
    gate_waiters: 0,
    commits: 0,
    settle_requests: 0,
    scheduling: false,
    pending_sends: BTreeMap::new(),
    queued_announcements: BTreeMap::new(),
    flush_depth: 0,
    repetitions: None,
    overflow: None,
});

fn graph() -> MutexGuard<'static, Graph> {
    lock(&GRAPH)
}

/// See the module documentation: one change of several nodes and frames.
static STRUCTURE: Mutex<()> = Mutex::new(());

fn structure() -> MutexGuard<'static, ()> {
    lock(&STRUCTURE)
}

impl Graph {
    /// Appends an entry to the FIFO drain queue (R9.1).
    fn enqueue(&mut self, entry: Entry) {
        if let (Entry::Announce(_), Some(owner)) = (&entry, entry.owner()) {
            *self.queued_announcements.entry(owner.key()).or_insert(0) += 1;
        }
        if matches!(entry, Entry::Request(Request::Settle)) {
            self.settle_requests += 1;
        }
        self.queue.push_back(Some(entry));
    }

    /// An entry left the queue: delivered, dropped or abandoned.
    fn dequeued(&mut self, entry: &Entry) {
        if matches!(entry, Entry::Request(Request::Settle)) {
            self.settle_requests -= 1;
            self.scheduling = true;
        }
        let (Entry::Announce(_), Some(owner)) = (entry, entry.owner()) else {
            return;
        };
        let key = owner.key();
        if let Some(count) = self.queued_announcements.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                self.queued_announcements.remove(&key);
            }
        }
    }

    /// Whether something comes before a send that a thread without the gate
    /// makes for the owner `key` now (R18.8): a queued announcement or an
    /// earlier send of the owner, or a settle that is requested or runs, which
    /// can queue one.
    fn precedes_send(&self, key: usize) -> bool {
        self.queued_announcements.contains_key(&key)
            || self.pending_sends.contains_key(&key)
            || self.settle_requests > 0
            || self.scheduling
    }

    /// Queues `send`, a send of the owner `key` by a thread without the gate,
    /// behind what comes before it. Returns false when nothing does: the
    /// caller then makes the send.
    fn enqueue_send(&mut self, key: usize, send: &Request) -> bool {
        let follows = self.precedes_send(key);
        *self.pending_sends.entry(key).or_insert(0) += 1;
        if follows {
            self.enqueue(Entry::Request(send.clone()));
        }
        follows
    }

    /// The send of the owner `key` that `enqueue_send` counted was made.
    fn end_send(&mut self, key: usize) {
        if let Some(count) = self.pending_sends.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                self.pending_sends.remove(&key);
            }
        }
    }

    /// Counts one delivery of the active drain, also one that a producer flush
    /// makes (R9.6, R9.8). Returns false when the entry passed the bound.
    fn count_delivery(&mut self, entry: &Entry) -> bool {
        if self.overflow.is_some() {
            return false;
        }
        if matches!(entry, Entry::Request(_)) {
            return true;
        }
        let Some(repetitions) = self.repetitions.as_mut() else {
            return true;
        };
        let repetition = repetitions
            .entry(entry.identity())
            .or_insert_with(|| Repetition {
                entry: entry.clone(),
                count: 0,
            });
        repetition.count += 1;
        if repetition.count <= DRAIN_LIMIT {
            return true;
        }
        let mut repeats: Vec<(Entry, usize)> = repetitions
            .values()
            .filter(|repetition| repetition.count > 1)
            .map(|repetition| (repetition.entry.clone(), repetition.count))
            .collect();
        repeats.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        repeats.truncate(10);
        self.overflow = Some(repeats);
        false
    }
}

fn current_epoch() -> Option<u64> {
    graph().epoch.as_ref().map(|epoch| epoch.id)
}

fn open_epoch() {
    let mut graph = graph();
    if graph.epoch.is_none() {
        graph.epoch_counter += 1;
        let id = graph.epoch_counter;
        graph.epoch = Some(Epoch {
            id,
            touched: Vec::new(),
        });
    }
}

/// The first node that an epoch commits names the owner whose switch decides
/// the drain bound (R19.11).
fn note_commit(node: &Node) -> u64 {
    let mut graph = graph();
    graph.commits += 1;
    if graph.epoch_owner.is_none() && !graph.settling {
        graph.epoch_owner = Some(node.owner.clone());
    }
    graph.commits
}

/// R6.3 in one step: `node` takes `value`, or its version as the value, its
/// version grows by one, and its dependents are marked. `compared` is the old
/// value that an equality found different (R6.5). It runs no user code, so it
/// may run under a library lock.
fn commit_node(node: &Arc<Node>, value: Option<Value>, compared: Option<&Value>) {
    let mut released = Dropped::default();
    let step = structure();
    open_epoch();
    let committed = note_commit(node);
    touch(node, &mut released);
    if let (Some(old), Some(new)) = (compared, &value) {
        remember_comparison(node, old, new, false, &mut released);
    }
    let previous = {
        let mut data = lock(&node.data);
        data.version += 1;
        data.committed = committed;
        let value = value.unwrap_or_else(|| Arc::new(data.version));
        data.value.replace(value)
    };
    released.values.extend(previous);
    mark_observers(node, &mut released);
    drop(step);
    with_local(|local| local.ungated_commits |= local.refusals > 0);
    drop(released);
}

/// What a step under `STRUCTURE` drops, released after it.
#[derive(Default)]
struct Dropped {
    values: Vec<Value>,
    nodes: Vec<Arc<Node>>,
}

fn push_touched(node: &Arc<Node>) {
    if let Some(epoch) = graph().epoch.as_mut() {
        epoch.touched.push(Arc::clone(node));
    }
}

/// Takes the node's snapshot the first time it changes in the open epoch
/// (R6.5 "settled value").
fn touch(node: &Arc<Node>, released: &mut Dropped) {
    let Some(epoch) = current_epoch() else {
        return;
    };
    let previous = {
        let mut data = lock(&node.data);
        if data.snapshot.epoch == epoch {
            return;
        }
        let snapshot = Snapshot {
            epoch,
            value: data.value.clone(),
            error: data.error.clone(),
            evaluated: !node.is_derived() || data.evaluated,
        };
        std::mem::replace(&mut data.snapshot, snapshot)
    };
    released.values.extend(previous.value);
    push_touched(node);
}

/// Makes the current value the settled value inside the open epoch: a
/// baseline is no change (R4.1 step 3).
fn rebase(node: &Arc<Node>) {
    // The previous snapshot is released after the step.
    let _previous;
    let _structure = structure();
    let Some(epoch) = current_epoch() else {
        return;
    };
    let added = {
        let mut data = lock(&node.data);
        let snapshot = Snapshot {
            epoch,
            value: data.value.clone(),
            error: data.error.clone(),
            evaluated: true,
        };
        let added = data.snapshot.epoch != epoch;
        _previous = std::mem::replace(&mut data.snapshot, snapshot);
        added
    };
    if added {
        push_touched(node);
    }
}

/// What decides whether a node changed in an epoch (R6.5): its settled
/// outcome and its outcome at the end of the epoch.
enum Outcome {
    Known(bool),
    Compare(Value, Value),
}

/// Ends the epoch `epoch` for `node`: takes its settled outcome, so that an
/// old value does not outlive the settle, and returns what decides whether the
/// node changed (R6.5). A change to a different error is a change (R16.2).
/// Call it under `STRUCTURE`.
fn take_outcome(node: &Node, epoch: u64, released: &mut Dropped) -> Outcome {
    let mut data = lock(&node.data);
    let snapshot = std::mem::take(&mut data.snapshot);
    let comparison = std::mem::take(&mut data.comparison);
    if let Some((a, b)) = &comparison.pair {
        released.values.extend([Arc::clone(a), Arc::clone(b)]);
    }
    if !snapshot.evaluated || data.error.is_some() != snapshot.error.is_some() {
        released.values.extend(snapshot.value);
        return Outcome::Known(true);
    }
    if data.error.is_some() {
        released.values.extend(snapshot.value);
        return Outcome::Known(data.error != snapshot.error);
    }
    let (Some(settled), Some(current)) = (snapshot.value, data.value.clone()) else {
        return Outcome::Known(true);
    };
    if let (true, Some((a, b))) = (comparison.epoch == epoch, &comparison.pair) {
        if Arc::ptr_eq(a, &settled) && Arc::ptr_eq(b, &current) {
            released.values.push(settled);
            return Outcome::Known(!comparison.equal);
        }
    }
    Outcome::Compare(settled, current)
}

impl Outcome {
    /// Whether the node changed, by its equality, which can be user code.
    fn is_change(&self, node: &Node) -> bool {
        match self {
            Self::Known(changed) => *changed,
            Self::Compare(settled, current) => !compare_values(&node.equality, settled, current),
        }
    }
}

fn mark_pending(node: &Arc<Node>) {
    graph().pending.insert(node.index, Arc::clone(node));
}

/// The node changed: its direct dependents become dirty and their transitive
/// dependents "check" (R6.3). Call it under `STRUCTURE`.
fn mark_observers(node: &Node, released: &mut Dropped) {
    for observer in node.derived_observers() {
        mark_pending(&observer);
        let color = std::mem::replace(&mut lock(&observer.data).color, Color::Dirty);
        if color == Color::Clean {
            propagate_check(&observer, released);
        }
        released.nodes.push(observer);
    }
}

fn propagate_check(node: &Node, released: &mut Dropped) {
    for observer in node.derived_observers() {
        mark_pending(&observer);
        let was_clean = {
            let mut data = lock(&observer.data);
            let clean = data.color == Color::Clean;
            if clean {
                data.color = Color::Check;
            }
            clean
        };
        if was_clean {
            propagate_check(&observer, released);
        }
        released.nodes.push(observer);
    }
}

// ── Evaluation and reads (R3.9, R5.4, R5.6, R16) ─────────────────────────────

/// Runs `f` while `node` is evaluating, so that a read of the node inside it
/// is a cycle (R16.8), and returns the cycle error that such a read recorded.
/// `f` must not unwind.
fn while_evaluating<R>(node: &Node, f: impl FnOnce() -> R) -> (R, Option<ReactiveError>) {
    with_local(|local| local.evaluating.push((node.index, None)));
    let result = f();
    let ended = with_local(|local| local.evaluating.pop());
    (result, ended.and_then(|(_, cycle)| cycle))
}

/// Whether the function of `node` runs on this thread now.
fn is_evaluating(node: &Node) -> bool {
    with_local(|local| {
        local
            .evaluating
            .iter()
            .any(|(index, _)| *index == node.index)
    })
}

/// Leaves a node dirty when a panicking `PartialEq` unwinds out of its
/// comparison, so that a later read evaluates it again.
struct DirtyOnUnwind<'a>(&'a Node);

impl DirtyOnUnwind<'_> {
    fn disarm(self) {
        std::mem::forget(self);
    }
}

impl Drop for DirtyOnUnwind<'_> {
    fn drop(&mut self) {
        lock(&self.0.data).color = Color::Dirty;
    }
}

/// Evaluates a derived node and commits its outcome (R3.9, R6.4, R16.1). Call
/// it on the thread that holds the gate.
fn evaluate(node: &Arc<Node>, report: bool) {
    // A released node has no function; its owner is disposed, so it is never
    // evaluated again (R5.6, R17.1).
    let Some(compute) = node.compute() else {
        return;
    };
    let mut released = Dropped::default();
    let (commits, had_value, had_error, previous) = {
        let _structure = structure();
        touch(node, &mut released);
        let commits = graph().commits;
        let data = lock(&node.data);
        (
            commits,
            data.evaluated,
            data.error.is_some(),
            data.value.clone(),
        )
    };
    let argument = previous.clone();
    let (run, cycle) = while_evaluating(node, || {
        run_frame(Consumer::Derived(Arc::clone(node)), true, || {
            compute(argument)
        })
    });
    // Clean before the equality runs: a read of the node inside it returns the
    // previous value instead of evaluating the node again.
    lock(&node.data).color = Color::Clean;
    match (run.outcome(), cycle) {
        // R16.8: a cycle cannot be hidden, also when the function caught it.
        (Ok(_), Some(cycle)) => fail(node, cycle, had_error, report),
        (Err(error), _) => fail(node, error, had_error, report),
        (Ok(next), None) => {
            let changed = !had_value
                || had_error
                || previous.as_ref().is_none_or(|previous| {
                    let unwinding = DirtyOnUnwind(node);
                    let equal = compare_for_node(node, previous, &next);
                    unwinding.disarm();
                    !equal
                });
            let step = structure();
            {
                let mut data = lock(&node.data);
                data.evaluated = true;
                data.error = None;
                if changed {
                    data.version += 1;
                    released.values.extend(data.value.replace(next));
                }
            }
            if changed {
                mark_observers(node, &mut released);
            }
            drop(step);
        }
    }
    keep_dirty_when_outdated(node, commits);
    drop(released);
    // R15.2: the native commits that this evaluation deferred, once the
    // outermost evaluation returned.
    native::commit_deferred();
}

/// R18.2: a source that another thread committed after the first `commits`
/// commits, during the evaluation of `node`, may not be in the outcome. The
/// node then stays dirty, and the settle that the commit requests evaluates
/// it again.
fn keep_dirty_when_outdated(node: &Node, commits: u64) {
    // The sources are released after the step.
    let sources;
    let _structure = structure();
    if graph().commits == commits {
        return;
    }
    sources = lock(&node.data).sources.clone();
    let outdated = sources.iter().any(|source| {
        let data = lock(&source.data);
        data.committed > commits || (source.is_derived() && data.color != Color::Clean)
    });
    if outdated {
        lock(&node.data).color = Color::Dirty;
    }
}

/// Commits an evaluation that failed with `error` (R16.1 to R16.3).
fn fail(node: &Node, error: ReactiveError, had_error: bool, report: bool) {
    let (settling, settle) = {
        let graph = graph();
        (graph.settling, graph.settle_counter)
    };
    let mut released = Dropped::default();
    let step = structure();
    let changed = {
        let mut data = lock(&node.data);
        data.error_settle = if settling { settle } else { 0 };
        // An error is an outcome, as a value is: without this flag a node that
        // only ever fails would be announced on every settle (R6.5, R16.2).
        data.evaluated = true;
        let changed = !had_error || data.error.as_ref() != Some(&error);
        if changed {
            data.version += 1;
        }
        data.error = Some(error.clone());
        changed
    };
    if changed {
        mark_observers(node, &mut released);
    }
    drop(step);
    // A change into error state, or to a different error, is reported once by
    // the settle that finds it (R16.2, R16.3).
    if changed && report && settling {
        report_stream_fed(Failure::Error(error));
    }
}

/// The error for a node read during its own evaluation; that evaluation then
/// fails with it (R16.8).
fn cycle_error(node: &Node) -> ReactiveError {
    let error = cycle_of(node);
    with_local(|local| {
        let running = local
            .evaluating
            .iter_mut()
            .rev()
            .find(|(index, _)| *index == node.index);
        if let Some((_, cycle)) = running {
            cycle.get_or_insert_with(|| error.clone());
        }
    });
    error
}

fn cycle_of(node: &Node) -> ReactiveError {
    ReactiveError::Cycle(format!(
        "{} was read during its own evaluation",
        node.describe()
    ))
}

/// Brings `node` up to date: verifies "check" sources first, evaluates when
/// dirty (R6.4, R3.9). Call it on the thread that holds the gate.
fn refresh(node: &Arc<Node>, for_read: bool) -> Result<(), ReactiveError> {
    if node.owner_disposed() {
        return Ok(());
    }
    if is_evaluating(node) {
        return Err(cycle_error(node));
    }
    let commits = graph().commits;
    let sources = {
        let data = lock(&node.data);
        if data.color == Color::Check {
            data.sources.clone()
        } else {
            Vec::new()
        }
    };
    for source in sources.iter().filter(|source| source.is_derived()) {
        refresh(source, false)?;
        if node.color() != Color::Check {
            break;
        }
    }
    let dirty = {
        let _structure = structure();
        let (settling, settle, current) = {
            let graph = graph();
            (graph.settling, graph.settle_counter, graph.commits)
        };
        let mut data = lock(&node.data);
        if data.color == Color::Check {
            // A commit of another thread can have marked a source again after
            // its check (R18.2): the node is then evaluated.
            data.color = if current == commits {
                Color::Clean
            } else {
                Color::Dirty
            };
        }
        // A node in error state is evaluated again on every read, at most once
        // per settle (R3.9, R6.4).
        let failed_here = settling && data.error_settle == settle;
        if data.color == Color::Clean && for_read && data.error.is_some() && !failed_here {
            data.color = Color::Dirty;
        }
        data.color == Color::Dirty
    };
    if dirty {
        evaluate(node, true);
    }
    Ok(())
}

/// Takes the baselines of `nodes`, the computeds of a view-model that is
/// being activated, on the thread that holds the gate (R18.1), which does it
/// later when the wait for it was refused (R18.2). A commit in between changes
/// what the nodes were when the activation returned, so each node is then
/// announced once.
fn take_baselines(nodes: &[Arc<Node>]) {
    if nodes.is_empty() {
        return;
    }
    let gate = Gate::enter();
    if gate.is_held() {
        for node in nodes {
            baseline(node, true);
        }
        return;
    }
    let nodes = nodes.to_vec();
    let commits = graph().commits;
    gate::request(Request::work(move || {
        let silent = graph().commits == commits;
        let (taken, _) = with_record(RecordKind::Evaluation, || {
            catch_unwind(AssertUnwindSafe(|| {
                for node in &nodes {
                    baseline(node, silent);
                }
            }))
        });
        let settled = settle_and_drain();
        if let Err(payload) = taken {
            report_stream_fed(Failure::Payload(payload));
        }
        if let Err(error) = settled {
            report_stream_fed(Failure::Error(error));
        }
    }));
}

/// Evaluates the baseline of an activated computed: unreported (R16.3), and
/// no change (R4.1 step 3) or, when not `silent`, a change that the next
/// settle announces.
fn baseline(node: &Arc<Node>, silent: bool) {
    if node.owner_disposed() {
        return;
    }
    if !silent {
        open_epoch();
    }
    let current = {
        let mut data = lock(&node.data);
        let current = data.evaluated && data.color == Color::Clean;
        if !current {
            data.color = Color::Dirty;
        }
        current
    };
    if !current {
        evaluate(node, false);
    }
    if silent {
        rebase(node);
    }
}

/// Records a read of the registered node `node` as its handle's `get` does,
/// whatever value `read`'s getter returns (R15.3): a state or a signal, and
/// an activated computed brought up to date. A computed before activation is
/// a plain call (R3.10) that no node memoizes, so only its getter records
/// its reads.
fn track_registered(node: &Arc<Node>) {
    if !node.is_derived() {
        let _ = read_source(node);
    } else if lock(&node.data).activated {
        let _ = read_derived(node, true);
    }
}

/// A tracked read of a source node. A disposed owner's node records nothing (R5.6).
fn read_source(node: &Arc<Node>) -> Value {
    if !node.owner_disposed() {
        track(node);
    }
    node.current()
}

/// A read of a derived node: brought up to date when dirty, tracked after the
/// pull so the frame records the version it read (R5.4, R9.2), and returns
/// its error state (R16.1). `track_read` false is `peek` (R5.5).
fn read_derived(node: &Arc<Node>, track_read: bool) -> Result<Value, ReactiveError> {
    // R5.6: a disposed owner's node returns its last value or error, with no edge.
    if !node.owner_disposed() {
        if let Some(outcome) = diagnostics::read_in_probe(node, RecordKind::Evaluation) {
            return outcome;
        }
        if is_evaluating(node) {
            // R16.8: the reader that closes a cycle records its edge first, so
            // every node of the cycle recovers when the cycle opens.
            if track_read {
                track(node);
            }
            return Err(cycle_error(node));
        }
        if let Some(value) = up_to_date(node, track_read) {
            return Ok(value);
        }
        let Some(_gate) = Gate::try_enter() else {
            return read_foreign(node, track_read);
        };
        let refreshed = refresh(node, true);
        if track_read {
            track(node);
        }
        refreshed?;
    }
    last_outcome(node).unwrap_or_else(|| call_directly(node, track_read))
}

/// The value of a node that is up to date, on any thread. The read is
/// recorded first, so a commit of another thread finds the frame.
fn up_to_date(node: &Arc<Node>, track_read: bool) -> Option<Value> {
    let value = || {
        let data = lock(&node.data);
        let current = data.evaluated && data.color == Color::Clean && data.error.is_none();
        data.value.clone().filter(|_| current)
    };
    let current = value()?;
    if !track_read || with_local(|local| local.tracker.is_none()) {
        return Some(current);
    }
    track(node);
    // A commit in between is recorded with its version, and the caller then
    // brings the node up to date.
    value()
}

/// R18.4: a read of a node that is not up to date while another thread holds
/// the gate. Its function runs here, and the result is not stored, so no edge
/// and no version changes. A frame that encloses the read records the node
/// first, and the holder is asked to bring the node up to date, which the
/// frame now needs (R6.4).
fn read_foreign(node: &Arc<Node>, track_read: bool) -> Result<Value, ReactiveError> {
    if track_read && with_local(|local| local.tracker.is_some()) {
        track(node);
        gate::request_update(node);
        if let Some(value) = up_to_date(node, false) {
            return Ok(value);
        }
    }
    let Some(compute) = node.compute() else {
        return last_outcome(node).expect("a released node has an outcome");
    };
    let previous = lock(&node.data).value.clone();
    let ((result, record), cycle) = while_evaluating(node, || {
        untracked(|| {
            with_record(RecordKind::Evaluation, || {
                catch_unwind(AssertUnwindSafe(|| compute(previous)))
            })
        })
    });
    native::commit_deferred();
    match (FrameRun::new(result, record).outcome(), cycle) {
        (Ok(_), Some(cycle)) => Err(cycle),
        (outcome, _) => outcome,
    }
}

/// The last value or error of `node`; `None` before its first outcome.
fn last_outcome(node: &Node) -> Option<Result<Value, ReactiveError>> {
    let data = lock(&node.data);
    match (&data.error, &data.value) {
        (Some(error), _) => Some(Err(error.clone())),
        (None, Some(value)) => Some(Ok(Arc::clone(value))),
        (None, None) => None,
    }
}

/// R5.6: a node of a disposed owner that was never evaluated has no last
/// value, so the read calls its function directly, without memoizing (R3.10).
/// The call is no frame of its own, but a read of the node during it is a
/// cycle (R16.8), and an error that a read in it raised keeps its variant.
fn call_directly(node: &Arc<Node>, track_read: bool) -> Result<Value, ReactiveError> {
    let in_probe = || diagnostics::read_in_probe(node, RecordKind::Direct);
    let probed = if track_read {
        in_probe()
    } else {
        untracked(in_probe)
    };
    if let Some(outcome) = probed {
        return outcome;
    }
    if is_evaluating(node) {
        return Err(cycle_error(node));
    }
    // The graph release keeps the function of a node with no outcome.
    let compute = node
        .compute()
        .expect("a derived node with no outcome has a function");
    let call = || catch_unwind(AssertUnwindSafe(|| compute(None)));
    let ((result, record), cycle) = while_evaluating(node, || {
        with_record(RecordKind::Direct, || {
            if track_read {
                call()
            } else {
                untracked(call)
            }
        })
    });
    match (result, cycle) {
        (_, Some(cycle)) => Err(cycle),
        (Ok(value), None) => Ok(value),
        (Err(payload), None) => Err(failure_of(&*payload, record.raised)),
    }
}

// ── Writes, settles and change scopes (R6, R7) ───────────────────────────────

/// One key of a write: a node and its new value (R6.1).
pub(crate) struct Assignment {
    node: Arc<Node>,
    value: Value,
}

/// One write of several source nodes (R6.1, R6.2): values equal to the
/// current ones are skipped. Returns whether the write was accepted; a write
/// that changes nothing settles nothing. A drain over the development bound
/// returns the overflow error (R9.6).
pub(crate) fn write_sources(assignments: Vec<Assignment>) -> Result<bool, ReactiveError> {
    assert_writable("A write")?;
    let gate = Gate::enter();
    let mut accepted = false;
    let mut diagnosed = Vec::new();
    // `PartialEq` runs directly (R6.10), so its panic reaches the writer, but
    // only after the keys committed before it have settled and drained, as a
    // panicking change scope does (R7.3).
    let committed = catch_unwind(AssertUnwindSafe(|| {
        for Assignment { node, value } in assignments {
            if node.owner_disposed() {
                continue;
            }
            let old = node.current();
            // The equality runs before anything changes (R6.2), in its own context (R6.10).
            if compare_values(&node.equality, &old, &value) {
                continue;
            }
            accepted = true;
            commit_node(&node, Some(value), Some(&old));
            diagnosed.extend(diagnosed_owner(&node));
        }
    }));
    let settled = after_commit(&gate, accepted);
    drop(gate);
    diagnosed.iter().for_each(diagnostics::note_write);
    if let Err(payload) = committed {
        resume_unwind(payload);
    }
    settled.map(|()| accepted)
}

/// One write that bumps version nodes; it is always accepted (R6.1, R6.2).
pub(crate) fn bump_versions(versions: &[&Version]) -> Result<(), ReactiveError> {
    assert_writable("An invalidation")?;
    let gate = Gate::enter();
    let mut accepted = false;
    let mut diagnosed = Vec::new();
    for version in versions {
        let node = &version.node;
        if node.owner_disposed() {
            continue;
        }
        accepted = true;
        commit_node(node, None, None);
        diagnosed.extend(diagnosed_owner(node));
    }
    let settled = after_commit(&gate, accepted);
    drop(gate);
    diagnosed.iter().for_each(diagnostics::note_write);
    settled
}

/// The owner of a node that a write changed, when its development switch is
/// on: the write is noted once it settled (R19.7).
fn diagnosed_owner(node: &Node) -> Option<Arc<NodeOwner>> {
    let owner = node.owner.as_ref()?;
    development_diagnostics_for(Some(&**owner)).then(|| Arc::clone(owner))
}

/// Settles and drains after a write that entered `gate`, when it was
/// `accepted`. After a refused wait the end of the call requests the settle
/// instead (R18.2).
fn after_commit(gate: &Gate, accepted: bool) -> Result<(), ReactiveError> {
    if accepted && gate.is_held() {
        settle_and_drain()
    } else {
        Ok(())
    }
}

/// Settles and drains, unless a change scope is open (R6.4, R6.7, R7.1): the
/// end of a write and of a change scope, and a requested settle (R18.2). Call
/// it on the thread that holds the gate.
fn settle_and_drain() -> Result<(), ReactiveError> {
    if with_local(|local| local.change_depth) > 0 {
        return Ok(());
    }
    settle();
    drain()
}

/// Runs `body` as one change (R7.1 to R7.4): its writes commit without
/// settling, and the outermost scope settles and drains once when it exits.
/// A panicking body keeps its writes, and its panic resumes after the drain,
/// whose error does not replace it (R7.3). The scope holds the drain gate, so
/// it waits while another thread does (R18.1). After a refused wait each write
/// commits at once, and one settle is requested when the scope exits (R18.2).
pub(crate) fn change<R>(body: impl FnOnce() -> R) -> Result<R, ReactiveError> {
    assert_writable("change()")?;
    let gate = Gate::enter();
    with_local(|local| local.change_depth += 1);
    if gate.is_held() {
        open_epoch();
    }
    let result = catch_unwind(AssertUnwindSafe(body));
    with_local(|local| local.change_depth -= 1);
    let drained = after_commit(&gate, true);
    drop(gate);
    match result {
        Ok(value) => drained.map(|()| value),
        Err(payload) => resume_unwind(payload),
    }
}

fn is_eager(node: &Node) -> bool {
    if node.owner_disposed() {
        return false;
    }
    let data = lock(&node.data);
    data.activated
        || data
            .observers
            .values()
            .any(|observer| matches!(observer, Observer::Frame(frame) if frame.strong_count() > 0))
}

/// Settles the open epoch and appends its entries to the drain queue (R6.4
/// to R6.6, R8.1). Call it on the thread that holds the gate.
fn settle() {
    let epoch = {
        let mut graph = graph();
        let Some(epoch) = graph.epoch.as_ref().map(|epoch| epoch.id) else {
            graph.scheduling = false;
            return;
        };
        graph.scheduling = true;
        graph.drain_owner = graph.epoch_owner.take().flatten();
        graph.settling = true;
        graph.settle_counter += 1;
        epoch
    };
    let interrupted = Interrupted;
    let mut released = Dropped::default();
    // The settle ends when no node waits: an evaluation, or a commit of a
    // thread without the gate (R18.2), can mark more.
    let touched = loop {
        if let Some(touched) = end_epoch(epoch, &mut released) {
            break touched;
        }
        let pending = std::mem::take(&mut graph().pending);
        let mut batch: Vec<Arc<Node>> = pending
            .into_values()
            .filter(|node| is_eager(node))
            .collect();
        batch.sort_by_cached_key(|node| (node.height(), node.index));
        for node in &batch {
            // Nothing evaluates while a settle starts, so no cycle is found here.
            let _ = refresh(node, false);
        }
    };
    drop(released);
    let changed: Vec<Arc<Node>> = touched
        .into_iter()
        .filter(|(node, outcome)| outcome.is_change(node))
        .map(|(node, _)| node)
        .collect();

    // (a) announcements, by height then index (R6.6 a, R8.1).
    let mut announced: Vec<&Arc<Node>> = changed
        .iter()
        .filter(|node| node.is_published() && !node.owner_disposed())
        .collect();
    announced.sort_by_cached_key(|node| (node.height(), node.index));
    // (b) command raises, then (c) reaction runs, each by index (R6.6 b, c).
    let frames: BTreeMap<u64, Arc<Frame>> = changed
        .iter()
        .flat_map(|node| node.frame_observers())
        .map(|frame| (frame.index, frame))
        .collect();
    let commands = frames.values().filter(|frame| frame.is_command());
    let reactions = frames.values().filter(|frame| !frame.is_command());
    let entries: Vec<Entry> = announced
        .into_iter()
        .map(|node| Entry::Announce(Arc::clone(node)))
        .chain(commands.chain(reactions).filter_map(Frame::affected))
        .collect();
    let mut graph = graph();
    graph.comparing = false;
    graph.scheduling = false;
    for entry in entries {
        graph.enqueue(entry);
    }
    drop(graph);
    interrupted.disarm();
}

/// Ends the epoch `epoch`, which settled, and returns the nodes that it
/// touched with what decides whether each one changed; `None` while a marked
/// node waits.
fn end_epoch(epoch: u64, released: &mut Dropped) -> Option<Vec<(Arc<Node>, Outcome)>> {
    let _structure = structure();
    let touched = {
        let mut graph = graph();
        if !graph.pending.is_empty() {
            return None;
        }
        graph.settling = false;
        graph.comparing = true;
        graph.epoch.take().map(|epoch| epoch.touched)
    };
    let nodes = touched.unwrap_or_default().into_iter();
    Some(
        nodes
            .map(|node| {
                let outcome = take_outcome(&node, epoch, released);
                (node, outcome)
            })
            .collect(),
    )
}

/// Drops the settled values and the remembered comparisons that a settle kept
/// for its changed set, so that an old value does not outlive the settle.
fn release_snapshots(touched: &[Arc<Node>]) {
    for node in touched {
        let released = {
            let mut data = lock(&node.data);
            (data.snapshot.value.take(), data.comparison.pair.take())
        };
        drop(released);
    }
}

/// Ends a settle that a panicking `PartialEq` interrupts (it runs directly,
/// R6.10): the settle flag is cleared, the epoch is closed and nothing stays
/// pending, so the next write settles on its own. The nodes that the settle
/// did not reach stay dirty until a read or a later settle.
struct Interrupted;

impl Interrupted {
    fn disarm(self) {
        std::mem::forget(self);
    }
}

impl Drop for Interrupted {
    fn drop(&mut self) {
        let (epoch, pending) = {
            let mut graph = graph();
            graph.settling = false;
            graph.comparing = false;
            graph.scheduling = false;
            graph.drain_owner = None;
            (graph.epoch.take(), std::mem::take(&mut graph.pending))
        };
        if let Some(epoch) = &epoch {
            release_snapshots(&epoch.touched);
        }
        drop((epoch, pending));
    }
}

// ── The drain and the producer flush (R9) ────────────────────────────────────

/// Appends one entry to the drain queue (R9.1).
pub(crate) fn enqueue(entry: Entry) {
    graph().enqueue(entry);
}

fn overflow_message(repeats: &[(Entry, usize)]) -> String {
    let repeats: Vec<String> = repeats
        .iter()
        .map(|(entry, count)| format!("{} x{count}", entry.describe()))
        .collect();
    format!(
        "Reactive drain processed one entry more than {DRAIN_LIMIT} times; cycle involving: {}",
        repeats.join(", ")
    )
}

fn deliver(entry: &Entry) {
    if entry.owner().is_some_and(|owner| owner.is_disposed()) {
        return;
    }
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| entry.run())) {
        report_stream_fed(Failure::Payload(payload));
    }
}

/// Runs `start`, a reaction's start, as one drain entry (R12.9): at its call
/// site and never queued, untracked, with the drain marked active, so its
/// writes settle at once and only append their entries, and the reaction is
/// never re-entered by its own write. When no drain and no library
/// publication was active and no change scope is open, the queue is drained
/// right after `start`, bound to `owner` (R19.11); otherwise the outer drain,
/// publication or scope delivers those entries. A panic of `start` comes
/// first; an overflow of that drain (R9.6) is returned when `start` succeeded.
fn run_as_drain_entry(
    owner: &Arc<NodeOwner>,
    start: impl FnOnce() -> Result<(), Payload>,
) -> Result<(), StartFailure> {
    /// Ends the entry, also while unwinding.
    struct Entered(bool);
    impl Drop for Entered {
        fn drop(&mut self) {
            if self.0 {
                graph().drainer = None;
            }
        }
    }
    debug_assert!(gate::is_held(), "a start is a drain entry of the holder");
    let entered = {
        let mut graph = graph();
        let free = graph.drainer.is_none() && !native::is_held();
        if free {
            graph.drainer = Some(thread::current().id());
        }
        Entered(free)
    };
    let started = untracked(start).map_err(StartFailure::Panic);
    let drains = entered.0 && with_local(|local| local.change_depth) == 0;
    drop(entered);
    if !drains {
        return started;
    }
    graph().drain_owner = Some(Arc::clone(owner));
    let drained = drain().map_err(StartFailure::Overflow);
    started.and(drained)
}

/// Runs the queue in FIFO order until it is empty (R9.2). A write made while a
/// drain is active only appends its entries (R9.3), so delivery never
/// recurses. While a library publication of this thread delivers, the drain
/// waits until it returns (R15.2). Entries run untracked (R5.8); a failing
/// entry goes to the stream-fed route and the drain continues (R16.10). The
/// bound owner is the owner that the starting write committed (R19.11); a
/// later write does not change it. Past the development bound the rest of the
/// queue is abandoned and the overflow error is returned (R9.6). Call it on the
/// thread that holds the gate (R18.5).
pub(crate) fn drain() -> Result<(), ReactiveError> {
    // R15.2: a library publication of this thread holds the drain.
    if native::drain_held() {
        return Ok(());
    }
    let bound = {
        let mut graph = graph();
        let bound = graph.drain_owner.take();
        if graph.drainer.is_some() || graph.queue.is_empty() {
            return Ok(());
        }
        graph.drainer = Some(thread::current().id());
        bound
    };
    let counted = development_diagnostics_for(bound.as_deref());
    graph().repetitions = counted.then(BTreeMap::new);
    let untracked = Untracked::enter();
    loop {
        let entry = {
            let mut graph = graph();
            let Some(slot) = graph.queue.pop_front() else {
                break;
            };
            let Some(entry) = slot else {
                continue;
            };
            graph.dequeued(&entry);
            if !graph.count_delivery(&entry) {
                break;
            }
            entry
        };
        deliver(&entry);
        drop(entry);
        // A producer flush inside the entry may have passed the bound.
        if graph().overflow.is_some() {
            break;
        }
    }
    drop(untracked);
    // The abandoned rest of the queue and the counts drop after the lock.
    // What another thread left to the holder is not part of the cycle, so it
    // stays queued: the end of the gate runs it.
    let (abandoned, repetitions, overflow) = {
        let mut graph = graph();
        let (requests, abandoned): (Vec<Entry>, Vec<Entry>) = graph
            .queue
            .drain(..)
            .flatten()
            .partition(|entry| matches!(entry, Entry::Request(_)));
        for entry in &abandoned {
            graph.dequeued(entry);
        }
        graph.queue.extend(requests.into_iter().map(Some));
        graph.drainer = None;
        (abandoned, graph.repetitions.take(), graph.overflow.take())
    };
    drop((abandoned, repetitions));
    overflow.map_or(Ok(()), |repeats| {
        Err(ReactiveError::Overflow(overflow_message(&repeats)))
    })
}

/// Producer order (R9.8): before `owner` sends outside the graph, delivers in
/// queue order the queued announcements up to and including the owner's last
/// one. The end is found again after each delivery, so an announcement of
/// `owner` that an observer queues during the flush is delivered too. Raises
/// and runs keep their places. Each delivery counts toward the bound of the
/// active drain; at the bound the entry stays queued and the drain returns
/// the overflow error (R9.6). Flushes nest at most 32 deep. Call it on the
/// thread that holds the gate (R18.8); the send paths call it through
/// `native`.
pub(crate) fn flush_producer(owner: &Arc<NodeOwner>) {
    let key = owner.key();
    {
        let mut graph = graph();
        if !graph.queued_announcements.contains_key(&key) || graph.flush_depth >= FLUSH_DEPTH_LIMIT
        {
            return;
        }
        graph.flush_depth += 1;
    }
    let untracked = Untracked::enter();
    let mut position = 0;
    loop {
        let entry = {
            let mut graph = graph();
            if !graph.queued_announcements.contains_key(&key) {
                break;
            }
            let found = (position..graph.queue.len())
                .find(|&index| matches!(graph.queue[index], Some(Entry::Announce(_))));
            let Some(found) = found else {
                break;
            };
            position = found + 1;
            let Some(entry) = graph.queue[found].take() else {
                break;
            };
            if !graph.count_delivery(&entry) {
                graph.queue[found] = Some(entry);
                break;
            }
            graph.dequeued(&entry);
            entry
        };
        deliver(&entry);
    }
    drop(untracked);
    graph().flush_depth -= 1;
}

// ── Registered state on a view-model (R3, R4, R5.6) ──────────────────────────

/// Maps a reactive error to the crate error: `VmxError::Other` with its text
/// until phase 10 (§7.1). #2166 maps each kind to its own variant.
pub(crate) fn vmx_error(error: ReactiveError) -> VmxError {
    VmxError::Other(error.to_string())
}

/// The owner of a node made after its view-model's disposal started (R3.4),
/// with the view-model's name. It is disposed from the start, so the node is
/// inert: a read returns the initial value (a memo: its function's result,
/// not memoized), a write is ignored, and nothing is announced.
struct Released(Option<String>);

impl OwnerCore for Released {
    fn name(&self) -> Option<String> {
        self.0.clone()
    }

    fn is_disposed(&self) -> bool {
        true
    }

    fn announce(&self, _name: Cow<'static, str>) {}
}

/// What a container or a hierarchical node adds to the reactive part of its
/// core.
pub(crate) trait ContainerPart: Send + Sync {
    /// The container's part of the activation cascade: it activates the
    /// container's current children, in container order (R4.1 step 2).
    fn cascade(&self);

    /// The core of a hierarchical node's parent: a step of the owner chain
    /// (R11.3). A container has none.
    fn hierarchy_parent(&self) -> Option<ComponentCore> {
        None
    }
}

impl<F: Fn() + Send + Sync> ContainerPart for F {
    fn cascade(&self) {
        self();
    }
}

type Part = Arc<dyn ContainerPart>;

/// The reactive part of a component core. The core owns it, so it lives
/// exactly as long as the view-model (R3, R4, R13.3 step 1).
pub(crate) struct CoreReactive {
    /// The class of the view-model type that owns the core, in the labels of
    /// its nodes (`Class(name).node`). A decorator has none of its own: it
    /// labels with the class of the view-model it wraps (R3.8).
    class: &'static str,
    /// The core's key in `CORES`, once it was a container's child.
    child_id: Option<usize>,
    /// Set by the first activation, never reset (R4.3).
    activated: bool,
    /// Set when `dispose()` starts, before anything is disposed (R13.3 step 1).
    disposal_started: bool,
    /// Set when the member walk of the construct in flight is over, and
    /// cleared when a transition starts: a member registered from then on is
    /// constructed at once (R11.4, R13.1 step 4).
    member_walk_over: bool,
    /// The reaction scope is open (R12.1): from the starts of a construct
    /// (R13.1 step 5), or the restart after a destruct that rolled back
    /// (R13.2), until the next transition or the disposal starts. Written
    /// only with native tracking on.
    reaction_scope: bool,
    /// The registrations, from the first one on.
    state: Option<Arc<VmState>>,
    /// A container's part: its part of the cascade, and a hierarchical
    /// node's parent. Set by the container.
    part: Option<Part>,
}

impl CoreReactive {
    pub(crate) fn new(class: &'static str) -> Self {
        Self {
            class,
            child_id: None,
            activated: false,
            disposal_started: false,
            member_walk_over: false,
            reaction_scope: false,
            state: None,
            part: None,
        }
    }

    /// A transition starts: its construct member walk, if any, has not run,
    /// and the reaction scope closes (R13.1, R13.2 step 2).
    pub(crate) fn start_transition(&mut self) {
        self.member_walk_over = false;
        if native_tracking_enabled() {
            self.reaction_scope = false;
        }
    }

    /// Opens the reaction scope (R13.1 step 5, R13.2).
    pub(crate) fn open_reaction_scope(&mut self) {
        if native_tracking_enabled() && !self.disposal_started {
            self.reaction_scope = true;
        }
    }

    /// Closes the reaction scope: a construct whose starts failed rolls back
    /// (R13.1 step 5).
    pub(crate) fn close_reaction_scope(&mut self) {
        self.reaction_scope = false;
    }

    /// Whether the reaction scope is open (R12.2).
    pub(crate) fn reaction_scope(&self) -> bool {
        self.reaction_scope && !self.disposal_started
    }

    /// Whether the view-model is activated (R4).
    pub(crate) fn activated(&self) -> bool {
        self.activated
    }

    /// The construct in flight walks no member, or its member walk is over.
    pub(crate) fn end_member_walk(&mut self) {
        self.member_walk_over = true;
    }

    /// From here nothing is registered or activated, and the reaction scope
    /// is closed (R3.4, R4.3, R13.3 step 1).
    pub(crate) fn start_disposal(&mut self) {
        self.disposal_started = true;
        self.reaction_scope = false;
    }

    /// Whether `dispose()` started (R13.3 step 1).
    pub(crate) fn disposal_started(&self) -> bool {
        self.disposal_started
    }

    /// Marks the view-model activated and returns its activation; `None`
    /// when it is activated already or its disposal started (R4.3).
    fn begin_activation(&mut self) -> Option<Activation> {
        if self.activated || self.disposal_started {
            return None;
        }
        self.activated = true;
        let (computeds, members) = self.state.as_ref().map_or_else(Default::default, |state| {
            let registry = lock(&state.registry);
            (registry.computeds.clone(), registry.members.clone())
        });
        let alive = self
            .state
            .as_ref()
            .map_or_else(Vec::new, |state| reactions::idle_alive(state));
        Some(Activation {
            cascade: self.part.clone(),
            computeds,
            members,
            alive,
        })
    }

    /// The container part of a hierarchical node, for its parent (R11.3).
    pub(crate) fn container_part(&self) -> Option<Part> {
        self.part.clone()
    }

    /// The members registered with `member()`, in registration order
    /// (R11.1).
    pub(crate) fn members(&self) -> Vec<MemberNode> {
        self.state
            .as_ref()
            .map(|state| lock(&state.registry).members.clone())
            .unwrap_or_default()
    }

    /// Whether the view-model has a member registered with `member()`.
    pub(crate) fn has_members(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| !lock(&state.registry).members.is_empty())
    }

    /// Appends `member` to the member list of the registrations made already
    /// (R11.1). Returns whether the member walk of the construct in flight is
    /// over (R11.4), and the registrations when the walks must list them now
    /// (R11.6).
    pub(crate) fn list_member(&mut self, member: MemberNode) -> (bool, Option<Arc<VmState>>) {
        let Some(state) = &self.state else {
            return (self.member_walk_over, None);
        };
        let mut registry = lock(&state.registry);
        registry.members.push(member);
        let first = !std::mem::replace(&mut registry.listed, true);
        (self.member_walk_over, first.then(|| Arc::clone(state)))
    }

    /// Removes the member `member_id` (R11.5), and returns it.
    pub(crate) fn forget_member(&mut self, member_id: usize) -> Option<MemberNode> {
        let state = self.state.as_ref()?;
        let mut registry = lock(&state.registry);
        let index = registry
            .members
            .iter()
            .position(|member| member.id() == member_id)?;
        Some(registry.members.remove(index))
    }

    /// Takes every member: the owner's disposal takes them (spec/02 §7.1).
    pub(crate) fn take_members(&mut self) -> Vec<MemberNode> {
        self.state
            .as_ref()
            .map(|state| std::mem::take(&mut lock(&state.registry).members))
            .unwrap_or_default()
    }

    /// One pass of the construct member walk (R13.1 step 4, R11.4): the
    /// members not in `visited`, which it adds to `visited`. When none is left,
    /// the walk is over, if `current` says that its construct is still in
    /// flight: a member registered from here is constructed at once.
    pub(crate) fn unvisited_members(
        &mut self,
        visited: &mut HashSet<usize>,
        current: bool,
    ) -> Vec<MemberNode> {
        let pending: Vec<MemberNode> = self.state.as_ref().map_or_else(Vec::new, |state| {
            lock(&state.registry)
                .members
                .iter()
                .filter(|member| visited.insert(member.id()))
                .cloned()
                .collect()
        });
        if pending.is_empty() && current {
            self.end_member_walk();
        }
        pending
    }
}

/// What an activation runs (R4.1 steps 2 to 4).
struct Activation {
    cascade: Option<Part>,
    computeds: Vec<Arc<Node>>,
    members: Vec<MemberNode>,
    /// The alive reactions that have not started (R4.1 step 4, R12.5).
    alive: Vec<Arc<Reaction>>,
}

impl Drop for CoreReactive {
    fn drop(&mut self) {
        if let Some(id) = self.child_id {
            let removed = lock(&CORES).remove(&id);
            drop(removed);
        }
    }
}

/// A core that `CORES` reaches by id.
trait Activate: Send + Sync {
    fn activate(&self);
}

impl<D: Dispatcher> Activate for WeakComponentCore<D> {
    fn activate(&self) {
        if let Some(core) = self.upgrade() {
            activate_core(&core);
        }
    }
}

/// The cores of container children by id, held weakly. A container reaches
/// the core of a child whatever the child's type, because a decorator or a
/// wrapper forwards its id and its parent link to the core it wraps (R4.1
/// step 2, R4.2 c). A core enters at its first parent link and leaves when it
/// is dropped, so a view-model that is never a child costs nothing here.
static CORES: Mutex<BTreeMap<usize, Arc<dyn Activate>>> = Mutex::new(BTreeMap::new());

/// Registers `core`, whose id is `id`, when a container first links it as a
/// child.
pub(crate) fn register_child<D: Dispatcher>(core: &ComponentCore<D>, id: usize) {
    if core.with_reactive(|reactive| reactive.child_id.replace(id).is_none()) {
        let target: Arc<dyn Activate> = Arc::new(core.downgrade());
        lock(&CORES).insert(id, target);
    }
}

/// Makes `class` the class of the view-model that owns `core`: a wrapper
/// that makes its own inner view-model names itself (`CoreReactive::class`).
pub(crate) fn set_class<D: Dispatcher>(core: &ComponentCore<D>, class: &'static str) {
    core.with_reactive(|reactive| reactive.class = class);
}

/// Makes `part` the container part of `core`: its part of the activation
/// cascade, and for a hierarchical node its parent. It must hold the
/// container's children, and the node, weakly.
pub(crate) fn set_container_part<D: Dispatcher>(
    core: &ComponentCore<D>,
    part: impl ContainerPart + 'static,
) {
    let part: Part = Arc::new(part);
    core.with_reactive(|reactive| reactive.part = Some(part));
}

/// Set at the first `member()` registration of the process. Until then a
/// view-model has no member, so the walks, the disposals and the lifecycle
/// transitions do not look for one.
static MEMBERS_REGISTERED: AtomicBool = AtomicBool::new(false);

/// The registrations of the view-models that have a member registered with
/// `member()`, by id, held weakly: the walks find a node's members through
/// it (R11.6). A view-model enters at its first member and leaves when its
/// registrations are dropped.
static MEMBER_LISTS: Mutex<BTreeMap<usize, Weak<VmState>>> = Mutex::new(BTreeMap::new());

/// Whether a `member()` registration happened in this process.
pub(crate) fn members_registered() -> bool {
    MEMBERS_REGISTERED.load(Ordering::Acquire)
}

/// Runs `f` as in a process where no `member()` registration happened yet,
/// unless `f` registers one. A test calls it under its serial guard.
#[cfg(test)]
pub(crate) fn as_before_any_member<R>(f: impl FnOnce() -> R) -> R {
    let registered = MEMBERS_REGISTERED.swap(false, Ordering::AcqRel);
    let result = f();
    MEMBERS_REGISTERED.fetch_or(registered, Ordering::AcqRel);
    result
}

/// Lists the registrations `state` of the view-model `id`, at its first
/// member.
pub(crate) fn list_members(id: usize, state: &Arc<VmState>) {
    lock(&MEMBER_LISTS).insert(id, Arc::downgrade(state));
}

fn unlist_members(id: usize) {
    lock(&MEMBER_LISTS).remove(&id);
}

/// Appends to `children`, the children of the node `id`, the node's members
/// in registration order, except those that `children` holds already
/// (R11.6). A walk visits them after the children, depth-first.
pub(crate) fn append_members(id: usize, children: &mut Vec<TreeNodeRef>) {
    if !members_registered() {
        return;
    }
    let state = lock(&MEMBER_LISTS).get(&id).and_then(Weak::upgrade);
    let Some(state) = state else {
        return;
    };
    let members = lock(&state.registry).members.clone();
    // The registrations can be the last ones; they drop with no lock held.
    drop(state);
    for MemberNode(member) in members {
        if !children.iter().any(|child| child.id() == member.id()) {
            children.push(member);
        }
    }
}

/// Activates `vm` (R4.2 e): idempotent, and nothing once its disposal
/// started (R4.3). A forwarding decorator activates the view-model it wraps.
/// Inside an evaluation frame it is refused and activates nothing (R5.7,
/// R16.7).
pub(crate) fn activate(vm: &impl VmClass) {
    if refuse_in_frame("activate()").is_err() {
        return;
    }
    if let Some(core) = vm.handle().core.upgrade() {
        activate_core(&core);
    }
}

/// Activates the container child `child` through `CORES` (R4.1 step 2).
pub(crate) fn activate_child(child: &impl VmNode) {
    let id = child.id();
    let target = lock(&CORES).get(&id).cloned();
    if let Some(target) = target {
        target.activate();
    }
}

/// Whether the view-model of `core` is activated (R4).
pub(crate) fn is_activated<D: Dispatcher>(core: &ComponentCore<D>) -> bool {
    core.with_reactive(|reactive| reactive.activated)
}

/// Trigger (c): `child`, just added to the container whose core is
/// `container`, is activated when the container is (R4.2 c).
pub(crate) fn activate_added<D: Dispatcher>(container: &ComponentCore<D>, child: &impl VmNode) {
    if is_activated(container) {
        activate_child(child);
    }
}

/// The cascade of a hierarchical node: activates `children` and their
/// materialized subtrees, depth-first, each node's members and then its
/// children before its own baselines, with an explicit stack (ADR-0247 D3,
/// R4.1 step 2). A node's own cascade is this walk, so it is not called
/// again. A node that is activated already, or whose disposal started, is
/// skipped with its subtree, as `activate_core` skips it.
pub(crate) fn activate_subtree<N, D: Dispatcher>(
    children: Vec<N>,
    core: impl Fn(&N) -> ComponentCore<D>,
    materialized: impl Fn(&N) -> Vec<N>,
) {
    // Each entry: a node whose activation began, its alive reactions, and the
    // rest of its parent's children.
    type Level<N> = (Vec<Arc<Node>>, Vec<Arc<Reaction>>, std::vec::IntoIter<N>);
    let mut stack: Vec<Level<N>> = Vec::new();
    let mut pending = children.into_iter();
    loop {
        if let Some(child) = pending.next() {
            let begun = core(&child).with_reactive(CoreReactive::begin_activation);
            if let Some(Activation {
                computeds,
                members,
                alive,
                ..
            }) = begun
            {
                for node in &computeds {
                    lock(&node.data).activated = true;
                }
                members.iter().for_each(VmNode::activate_registered_state);
                let rest = std::mem::replace(&mut pending, materialized(&child).into_iter());
                stack.push((computeds, alive, rest));
            }
            continue;
        }
        let Some((computeds, alive, rest)) = stack.pop() else {
            break;
        };
        take_baselines(&computeds);
        // R4.1 step 4: started once the outermost activation returned.
        defer_alive(alive);
        pending = rest;
    }
}

/// Activates the view-model of `core` (R4.1), untracked and as one
/// evaluation frame: first the cascade over its registered members in
/// registration order and then the container's children, depth-first, then
/// the baseline of each registered computed in index order. A baseline is
/// silent and unreported (R16.3), and a computed that an earlier baseline
/// brought up to date is not evaluated again. Then, once the outermost
/// activation of this thread returned, the alive reactions that have not
/// started start, each view-model's in index order (R4.1 step 4, R12.5): a
/// start is a drain entry, so it runs outside the activation's frame
/// (R12.9). Idempotent; nothing once the disposal started (R4.3).
pub(crate) fn activate_core<D: Dispatcher>(core: &ComponentCore<D>) {
    let Some(Activation {
        cascade,
        computeds,
        members,
        alive,
    }) = core.with_reactive(CoreReactive::begin_activation)
    else {
        return;
    };
    let _outside = diagnostics::outside_probe();
    // From here a read of these computeds is memoized, also from the cascade
    // or from an earlier baseline (R3.9).
    for node in &computeds {
        lock(&node.data).activated = true;
    }
    let untracked = Untracked::enter();
    // With native tracking off there is no reaction to start.
    let tracking = native_tracking_enabled();
    if tracking {
        with_local(|local| local.activations += 1);
    }
    let (activation, _) = with_record(RecordKind::Evaluation, || {
        catch_unwind(AssertUnwindSafe(|| {
            members.iter().for_each(VmNode::activate_registered_state);
            if let Some(cascade) = cascade {
                cascade.cascade();
            }
            take_baselines(&computeds);
        }))
    });
    native::commit_deferred();
    let pending = if tracking {
        defer_alive(alive);
        with_local(|local| {
            local.activations -= 1;
            if local.activations == 0 {
                std::mem::take(&mut local.alive)
            } else {
                Vec::new()
            }
        })
    } else {
        Vec::new()
    };
    drop(untracked);
    reactions::start_alive(pending);
    if let Err(payload) = activation {
        resume_unwind(payload);
    }
}

/// Collects `alive`, the alive reactions of a view-model whose baselines were
/// taken, for the outermost activation of this thread to start (R4.1 step 4).
fn defer_alive(alive: Vec<Arc<Reaction>>) {
    if !alive.is_empty() {
        with_local(|local| local.alive.extend(alive));
    }
}

/// The registrations and the native nodes of the view-model of `core`, made
/// at the first call; `None` once its disposal started (R3.4).
fn vm_state<D: Dispatcher>(core: &ComponentCore<D>) -> Option<Arc<VmState>> {
    // R19.11, the owner decision of 2026-12-13: the nodes follow the
    // development switch of the view-model's hub.
    let development_diagnostics = core.hub().development_diagnostics();
    let owner_core = core.downgrade();
    let id = core.id();
    let mut made = false;
    let state = core.with_reactive(|reactive| {
        if reactive.disposal_started {
            return None;
        }
        let class = reactive.class;
        let state = reactive.state.get_or_insert_with(|| {
            made = true;
            Arc::new(VmState {
                id,
                owner: NodeOwner::new(owner_core, class, development_diagnostics),
                registry: Mutex::default(),
                reactions: Reactions::default(),
            })
        });
        Some(Arc::clone(state))
    })?;
    if made {
        native::register_owner(id, &state.owner);
    }
    Some(state)
}

/// The registrations of one view-model (R3).
pub(crate) struct VmState {
    /// The view-model's id: a library object that sends with it as sender
    /// finds the owner through it (R9.8).
    id: usize,
    owner: Arc<NodeOwner>,
    registry: Mutex<Registry>,
    /// The reactions and the flags of the sequences (R12, R13).
    reactions: Reactions,
}

impl Drop for VmState {
    fn drop(&mut self) {
        native::unregister_owner(self.id, &self.owner);
        let registry = self
            .registry
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if registry.listed {
            unlist_members(self.id);
        }
    }
}

#[derive(Default)]
struct Registry {
    /// The members registered with `member()`, in registration order: the
    /// owner holds them strongly, and they hold the owner weakly (R11.1,
    /// #750).
    members: Vec<MemberNode>,
    /// Whether `MEMBER_LISTS` lists this view-model (R11.6).
    listed: bool,
    /// Each registered name; a computed's holds its invalidation node (R3.3,
    /// R6.1).
    names: BTreeMap<String, Option<Version>>,
    /// The node of each registered name: `read` records it (R15.3).
    nodes: BTreeMap<String, Registered>,
    /// The registered computeds, in index order (R3.5, R4.1 step 3).
    computeds: Vec<Arc<Node>>,
    /// The native nodes of the view-model's library properties, made at the
    /// first read inside a frame (R15.1).
    natives: BTreeMap<&'static str, Version>,
    /// The announcement nodes of the names that `read` follows and the source
    /// did not register, made at the first such read inside a frame (R15.3).
    /// The sources are the view-model, layer 0, and each layer of forwarding
    /// decorators around it: two decorators of one layer share their nodes,
    /// because a decorator has no identity of its own.
    announcements: BTreeMap<usize, BTreeMap<String, Version>>,
    /// Releases the announcement nodes when the VM-local stream completes.
    announcement_release: Option<crate::PropertyChangedSubscription>,
    /// The nodes of the signals and memos, held weakly, for the graph
    /// release (R3.11, R17.1). Filled with native tracking on.
    private_nodes: Vec<Weak<Node>>,
    /// The frames of the helper commands, held weakly, for the graph release
    /// (R10.9, R17.1).
    command_frames: Vec<Weak<Frame>>,
}

/// The node of a registered name, held weakly.
struct Registered {
    /// The layer of the source that registered the name: 0 for the
    /// view-model, else a forwarding decorator's (R3.8, R15.3).
    layer: usize,
    node: Weak<Node>,
}

impl VmState {
    /// Registers what `create` makes under `name` for the source of layer
    /// `layer`, or returns why `name` is refused (R3.3). `create` runs under
    /// the registry lock, so it must run no user code; it returns the handle,
    /// its node, and for a computed its invalidation node.
    fn register<R>(
        &self,
        layer: usize,
        name: &str,
        library_names: &[&str],
        create: impl FnOnce(&Arc<NodeOwner>) -> (R, Arc<Node>, Option<Version>),
    ) -> Result<R, &'static str> {
        let mut registry = lock(&self.registry);
        if library_names.contains(&name) {
            return Err("is a member of the VMx library type");
        }
        if registry.names.contains_key(name) {
            return Err("is already registered");
        }
        let (handle, node, invalidation) = create(&self.owner);
        let registered = Registered {
            layer,
            node: Arc::downgrade(&node),
        };
        registry.nodes.insert(name.to_owned(), registered);
        if invalidation.is_some() {
            registry.computeds.push(node);
        }
        registry.names.insert(name.to_owned(), invalidation);
        Ok(handle)
    }

    /// The layer that registered `name` and its node, when `name` is
    /// registered: the node is `None` when it is gone.
    fn registered_node(&self, name: &str) -> Option<(usize, Option<Arc<Node>>)> {
        lock(&self.registry)
            .nodes
            .get(name)
            .map(|registered| (registered.layer, registered.node.upgrade()))
    }

    /// The invalidation nodes of `names`, or the first name that is not a
    /// registered computed (R3.3).
    fn invalidations<'a>(&self, names: &[&'a str]) -> Result<Vec<Version>, &'a str> {
        let registry = lock(&self.registry);
        names
            .iter()
            .map(|name| match registry.names.get(*name) {
                Some(Some(invalidation)) => Ok(invalidation.clone()),
                _ => Err(*name),
            })
            .collect()
    }

    /// The invalidation nodes of every registered computed (R3.13).
    fn every_invalidation(&self) -> Vec<Version> {
        let registry = lock(&self.registry);
        registry.names.values().flatten().cloned().collect()
    }
}

/// The handle of a view-model's registered reactive state, `vm.reactive()`
/// (§4.6). It holds the view-model's core weakly, so it keeps no view-model
/// alive. A forwarding decorator's handle is the one of the view-model it
/// wraps (R3.8): they share their registrations and their activation.
pub(crate) struct Reactive<D: Dispatcher> {
    core: WeakComponentCore<D>,
    /// The class of the view-model, from its core.
    class: &'static str,
    /// The library member names of the type whose `reactive()` made the
    /// handle (R3.3).
    library_names: &'static [&'static str],
    /// The layer of that `vm`: what the handle registers belongs to it
    /// (R3.8, R15.3).
    layer: usize,
}

impl<D: Dispatcher> Clone for Reactive<D> {
    fn clone(&self) -> Self {
        Self {
            core: self.core.clone(),
            class: self.class,
            library_names: self.library_names,
            layer: self.layer,
        }
    }
}

impl<D: Dispatcher> Reactive<D> {
    /// The handle of `vm`, whose core is `core`.
    pub(crate) fn new<V: VmClass<Dispatcher = D>>(vm: &V, core: &ComponentCore<D>) -> Self {
        Self {
            core: core.downgrade(),
            class: core.with_reactive(|reactive| reactive.class),
            library_names: V::LIBRARY_NAMES,
            layer: vm.layer(),
        }
    }

    /// Registers public state `name` (R3.1). A read is tracked, a write is
    /// one write, and the registration announces nothing. On an activated
    /// view-model the registration is one write that evaluates every
    /// registered computed again (R3.13); the state is registered whatever
    /// that write's drain does, so an overflow of the drain (R9.6) goes to
    /// the stream-fed route (R16.10) and the call returns the node. After the
    /// disposal started it registers nothing and returns a released node
    /// (R3.4).
    ///
    /// Errors: the usage error for a library member name or a registered name
    /// (R3.3); inside an evaluation frame, which it marks failed, the write
    /// error (R16.7).
    pub(crate) fn observable<T: NodeValue>(&self, name: &str, initial: T) -> VmxResult<State<T>> {
        self.state(name, initial, Equality::partial_eq::<T>())
    }

    /// [`Self::observable`] with a custom equality (R6.10).
    pub(crate) fn observable_with<T: NodeValue>(
        &self,
        name: &str,
        initial: T,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> VmxResult<State<T>> {
        self.state(name, initial, Equality::custom(equals))
    }

    /// A private signal (R3.11), never announced. Inside an evaluation frame,
    /// which it marks failed, and after the disposal started it is released
    /// (R16.7, R3.4).
    pub(crate) fn signal<T: NodeValue>(&self, initial: T) -> Signal<T> {
        let (owner, state) = self.private_owner("signal()");
        let signal = State(Source::signal(Some(&owner), "signal", initial));
        if let Some(state) = state {
            state.keep_private(&[&signal.0.node]);
        }
        signal
    }

    /// Registers computed `name` (R3.2). Until the view-model is activated a
    /// read calls `evaluate` (R3.10); from then on the computed is memoized
    /// and announced (R3.9). Registered on an activated view-model, it takes
    /// its silent baseline at once (R4.3). After the disposal started it
    /// registers nothing, and a read calls `evaluate` (R3.4).
    ///
    /// Errors: as [`Self::observable`].
    pub(crate) fn computed<T: NodeValue>(
        &self,
        name: &str,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
    ) -> VmxResult<Computed<T>> {
        self.derived(name, Equality::partial_eq::<T>(), evaluate)
    }

    /// [`Self::computed`] with a custom equality (R6.10).
    pub(crate) fn computed_with<T: NodeValue>(
        &self,
        name: &str,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
        equals: impl Fn(&T, &T) -> bool + Send + Sync + 'static,
    ) -> VmxResult<Computed<T>> {
        self.derived(name, Equality::custom(equals), evaluate)
    }

    /// A private memo (R3.11): evaluated lazily, never announced; `evaluate`
    /// gets the previous value. Inside an evaluation frame, which it marks
    /// failed, and after the disposal started it is released: a read calls
    /// `evaluate` and memoizes nothing (R16.7, R3.4).
    pub(crate) fn memo<T: NodeValue>(
        &self,
        evaluate: impl Fn(Option<&T>) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        let (owner, state) = self.private_owner("memo()");
        let memo = Derived::memo(Some(&owner), "memo", evaluate);
        if let Some(state) = state {
            state.keep_private(&[&memo.node, &memo.invalidation.node]);
        }
        Memo(memo)
    }

    /// One write that evaluates the computeds `names` again (R6.1). Each one
    /// that changed is announced, and every frame that read one of them as a
    /// plain call before activation runs again (R3.10).
    ///
    /// Errors: the usage error for a name that is not a registered computed
    /// of this view-model (R3.3); inside an evaluation frame, which it marks
    /// failed, the write error (R16.7). A handle whose view-model is gone
    /// invalidates nothing.
    pub(crate) fn invalidate(&self, names: &[&str]) -> VmxResult<()> {
        assert_writable("invalidate()").map_err(vmx_error)?;
        let Some(core) = self.core.upgrade() else {
            return Ok(());
        };
        let state = core.with_reactive(|reactive| reactive.state.clone());
        let invalidations = match &state {
            Some(state) => state.invalidations(names),
            None => names.first().map_or(Ok(Vec::new()), |name| Err(*name)),
        }
        .map_err(|name| self.usage_error(name, "is not a registered computed"))?;
        bump_versions(&invalidations.iter().collect::<Vec<_>>()).map_err(vmx_error)
    }

    /// Runs `body` as one change (R7): its writes settle and drain once, when
    /// the outermost scope ends.
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error (R16.7); the overflow error of the drain (R9.6).
    pub(crate) fn change<R>(&self, body: impl FnOnce() -> R) -> VmxResult<R> {
        change(body).map_err(vmx_error)
    }

    /// Registers `vm` as a member of this view-model, its owner (R11.1). The
    /// member follows the owner's construct, destruct and dispose (R13), joins
    /// its activation (R4.1, R4.2 c, d), and the walks visit it (R11.6). It
    /// gets no parent link. The call runs untracked. A late registration
    /// follows the owner's status (R11.4): a Constructed owner, or a
    /// Constructing one whose member walk is over, constructs the member at
    /// once and returns that construct's error, and the member stays
    /// registered; an owner whose disposal started disposes it at once. A
    /// view-model whose disposal started registers nothing, and a repeat
    /// changes nothing. A handle whose view-model is gone registers nothing.
    ///
    /// `vm` must be a [`TreeNode`], so that the walks can yield it: a
    /// container whose child type is not one cannot be a member.
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error (R5.7, R16.7); `OwnershipTransactionInProgress` while a
    /// container transaction holds `vm`; `OwnershipCycle` for the owner
    /// itself and for an owner of the owner at any depth (R11.3);
    /// `InvalidArgument` for a view-model that has another owner or a
    /// container or hierarchy parent.
    pub(crate) fn member<N: TreeNode>(&self, vm: &N) -> VmxResult<()> {
        assert_writable("member()").map_err(vmx_error)?;
        untracked(|| self.register_member(vm))
    }

    /// Builds a member with `create`, which receives this view-model's hub
    /// and dispatcher, and registers it as [`Self::member`] does (R11.2).
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error, and `create` is not called (R5.7); a usage error when this
    /// view-model is gone; the errors of [`Self::member`].
    pub(crate) fn member_with<N: TreeNode>(
        &self,
        create: impl FnOnce(MessageHub, D) -> N,
    ) -> VmxResult<N> {
        assert_writable("member_with()").map_err(vmx_error)?;
        let core = self.core.upgrade().ok_or_else(|| {
            VmxError::InvalidArgument(format!("{}: the owner view model is gone", self.class))
        })?;
        let vm = untracked(|| create(core.hub(), core.dispatcher()));
        drop(core);
        self.member(&vm)?;
        Ok(vm)
    }

    /// The checks and the registration of [`Self::member`], in the order of
    /// the prototype's `registerMember`.
    fn register_member<N: TreeNode>(&self, vm: &N) -> VmxResult<()> {
        let Some(core) = self.core.upgrade() else {
            return Ok(());
        };
        let member_id = vm.id();
        let owner_id = core.id();
        // A container transaction that holds `vm` refuses the registration,
        // and the registration excludes one until it is recorded.
        let claim = begin_ownership_claim(member_id)?;
        if member_id == owner_id {
            return Err(VmxError::OwnershipCycle);
        }
        let registered = lock(member_owners())
            .get(&member_id)
            .map(|owner| (owner.owner_id, owner.lifecycle));
        if registered == Some((owner_id, true)) {
            return Ok(());
        }
        // R11.4: an owner whose disposal started disposes the member.
        if core.disposal_started() {
            drop(claim);
            return vm.dispose();
        }
        // R11.4, R11.5: a view-model whose disposal started registers nothing.
        if vm.disposal_started() {
            return Ok(());
        }
        if registered.is_some_and(|(id, _)| id != owner_id) {
            return Err(self.member_refusal(member_id, "it already has an owner"));
        }
        if vm.parent_handle().is_some() || vm.parent_id().is_some() {
            return Err(self.member_refusal(member_id, "it has a container or hierarchy parent"));
        }
        if core.closes_owner_cycle(member_id) {
            return Err(VmxError::OwnershipCycle);
        }
        // The member list is part of the registrations (R3.4).
        if self.open().is_none() {
            drop(claim);
            return vm.dispose();
        }
        let disposal = {
            let vm = vm.clone();
            Box::new(move || vm.dispose())
        };
        // From the first registration on, the walks and the disposals look
        // for members (R11.5, R11.6).
        MEMBERS_REGISTERED.store(true, Ordering::Release);
        let admission = core.admit_member(MemberNode(TreeNodeRef::new(vm.clone())), disposal);
        drop(claim);
        match admission {
            MemberAdmission::DisposeNow => vm.dispose(),
            MemberAdmission::Registered { construct_now } => {
                // R4.2 (c): a member of an activated owner activates.
                if is_activated(&core) {
                    vm.activate_registered_state();
                }
                drop(core);
                // R11.4: a member already constructing or constructed is not
                // started again.
                if construct_now && !construct_started(vm) {
                    vm.construct()
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The usage error of a refused member registration (R11.3).
    fn member_refusal(&self, member_id: usize, reason: &str) -> VmxError {
        let owner = self
            .core
            .upgrade()
            .map(|core| core.name())
            .unwrap_or_default();
        VmxError::InvalidArgument(format!(
            "{}({owner}): cannot register view model {member_id} as a member: {reason}",
            self.class
        ))
    }

    fn state<T: NodeValue>(
        &self,
        name: &str,
        initial: T,
        equality: Equality,
    ) -> VmxResult<State<T>> {
        assert_writable("observable()").map_err(vmx_error)?;
        let make = |owner: &Arc<NodeOwner>| {
            Source::new(
                NodeKind::State,
                Some(owner),
                name.to_owned(),
                initial,
                equality,
            )
        };
        let Some(state) = self.open() else {
            return Ok(State(make(&self.released_owner())));
        };
        let source = state
            .register(self.layer, name, self.library_names, |owner| {
                let source = make(owner);
                let node = Arc::clone(&source.node);
                (source, node, None)
            })
            .map_err(|reason| self.usage_error(name, reason))?;
        if self.is_activated() {
            diagnostics::note_late_state(&state.owner, name);
            // R3.13: one write that evaluates every registered computed again.
            // The state is registered already, so the call does not fail.
            let invalidations = state.every_invalidation();
            if let Err(error) = bump_versions(&invalidations.iter().collect::<Vec<_>>()) {
                report_stream_fed(Failure::Error(error));
            }
        }
        Ok(State(source))
    }

    fn derived<T: NodeValue>(
        &self,
        name: &str,
        equality: Equality,
        evaluate: impl Fn() -> T + Send + Sync + 'static,
    ) -> VmxResult<Computed<T>> {
        assert_writable("computed()").map_err(vmx_error)?;
        let make = |owner: &Arc<NodeOwner>| {
            Derived::new(
                NodeKind::Computed,
                Some(owner),
                name.to_owned(),
                equality,
                move |_| evaluate(),
            )
        };
        let Some(state) = self.open() else {
            return Ok(Computed(make(&self.released_owner())));
        };
        let derived = state
            .register(self.layer, name, self.library_names, |owner| {
                let derived = make(owner);
                let node = Arc::clone(&derived.node);
                let invalidation = derived.invalidation.clone();
                (derived, node, Some(invalidation))
            })
            .map_err(|reason| self.usage_error(name, reason))?;
        // R4.3: registered on an activated view-model, it takes its baseline.
        if self.is_activated() {
            activate_node(&derived.node);
        }
        Ok(Computed(derived))
    }

    /// The view-model's registrations, made at the first registration;
    /// `None` once its disposal started or it is gone (R3.4).
    fn open(&self) -> Option<Arc<VmState>> {
        vm_state(&self.core.upgrade()?)
    }

    fn is_activated(&self) -> bool {
        self.core.upgrade().is_some_and(|core| is_activated(&core))
    }

    fn released_owner(&self) -> Arc<NodeOwner> {
        let name = self.core.upgrade().map(|core| core.name());
        NodeOwner::new(Released(name), self.class, false)
    }

    /// The owner of a signal or a memo, with the registrations that keep its
    /// nodes for the graph release: the view-model's, or a released one
    /// inside an evaluation frame (which `what` marks failed) and after the
    /// disposal started (R16.7, R3.4).
    fn private_owner(&self, what: &str) -> (Arc<NodeOwner>, Option<Arc<VmState>>) {
        match assert_writable(what).ok().and_then(|()| self.open()) {
            Some(state) => (Arc::clone(&state.owner), Some(state)),
            None => (self.released_owner(), None),
        }
    }

    /// The usage error for `name` (R3.3, §4.7): `Class(name): 'x' <reason>`.
    fn usage_error(&self, name: &str, reason: &str) -> VmxError {
        let vm = self
            .core
            .upgrade()
            .map(|core| core.name())
            .unwrap_or_default();
        VmxError::InvalidArgument(format!("{}({vm}): '{name}' {reason}", self.class))
    }
}

/// Registered public state, or a signal (R3.1, R3.11).
#[derive(Clone)]
pub(crate) struct State<T>(Source<T>);

/// A private signal: the shape of a state node, never announced (R3.11).
pub(crate) type Signal<T> = State<T>;

impl<T: NodeValue> State<T> {
    /// A tracked read (R5.1). After Disposed it records nothing (R5.6).
    pub(crate) fn get(&self) -> T {
        self.0.get()
    }

    /// An untracked read (R5.5).
    pub(crate) fn peek(&self) -> T {
        self.0.peek()
    }

    /// One write (R6.1): an equal value changes and announces nothing.
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error, and nothing is written (R16.7); the overflow error of the drain
    /// (R9.6).
    pub(crate) fn set(&self, value: T) -> VmxResult<()> {
        self.0.set(value).map_err(vmx_error)
    }
}

/// A registered computed (R3.2).
#[derive(Clone)]
pub(crate) struct Computed<T>(Derived<T>);

impl<T: NodeValue> Computed<T> {
    /// A tracked read. Before activation it calls the function directly, with
    /// no frame of its own (R3.10); from activation on it is memoized (R3.9).
    /// A computed in error state, a cycle included, panics with the error's
    /// text (R16.1, R16.8).
    pub(crate) fn get(&self) -> T {
        match self.read(true) {
            Ok(value) => typed(&value),
            Err(error) => raise(error),
        }
    }

    /// A tracked read that returns the error state instead of panicking.
    pub(crate) fn try_get(&self) -> VmxResult<T> {
        self.read(true)
            .map(|value| typed(&value))
            .map_err(vmx_error)
    }

    /// An untracked read (R5.5).
    pub(crate) fn peek(&self) -> T {
        match self.read(false) {
            Ok(value) => typed(&value),
            Err(error) => raise(error),
        }
    }

    /// R3.10: before activation the read is a plain call, which also reads
    /// the invalidation node and memoizes nothing, so it stays one after
    /// Disposed (R5.6). An activated computed returns its last value then. In
    /// development a tracked read of an activated computed may queue a
    /// staleness check (R19.1).
    fn read(&self, track: bool) -> Result<Value, ReactiveError> {
        let node = &self.0.node;
        let activated = lock(&node.data).activated;
        if !activated {
            return call_directly(node, track);
        }
        let outcome = read_derived(node, track);
        if track {
            diagnostics::note_read(node);
        }
        outcome
    }
}

/// A private memo (R3.11).
#[derive(Clone)]
pub(crate) struct Memo<T>(Derived<T>);

impl<T: NodeValue> Memo<T> {
    /// A tracked read that brings the memo up to date (R3.11). A memo in
    /// error state panics with the error's text (R16.1).
    pub(crate) fn get(&self) -> T {
        self.0.get()
    }

    /// A tracked read that returns the error state instead of panicking.
    pub(crate) fn try_get(&self) -> VmxResult<T> {
        self.0.try_get().map_err(vmx_error)
    }

    /// An untracked read that still brings the memo up to date (R3.11).
    pub(crate) fn peek(&self) -> T {
        self.0.peek()
    }

    /// One write that makes the memo dirty (R3.11, R6.1).
    ///
    /// Errors: inside an evaluation frame, which it marks failed, the write
    /// error (R16.7).
    pub(crate) fn invalidate(&self) -> VmxResult<()> {
        self.0.invalidate().map_err(vmx_error)
    }
}

// ── View-model types (R3.3) ──────────────────────────────────────────────────

/// What `vm.reactive()` and `activate(vm)` take from the type of `vm`.
pub(crate) trait VmClass {
    /// The dispatcher type of the view-model's core.
    type Dispatcher: Dispatcher;
    /// Every public method name of the type. A registration under one of them
    /// is the usage error: a library property is a native node already
    /// (R3.3, R15.1).
    const LIBRARY_NAMES: &'static [&'static str];
    /// The view-model's handle, `vm.reactive()`.
    fn handle(&self) -> Reactive<Self::Dispatcher>;
    /// The number of forwarding-decorator layers up to and including this
    /// one; 0 for a view-model. A decorator is a source of its own for the
    /// names that it registers and sends (R15.3).
    fn layer(&self) -> usize {
        0
    }
}

macro_rules! vm_class {
    (
        $class:ident<$($param:ident),+> { $($gen:tt)* }
        $dispatcher:ty, $names:ident, $natives:ident $(, $layer:expr)?
    ) => {
        impl<$($gen)*> VmClass for $class<$($param),+> {
            type Dispatcher = $dispatcher;
            const LIBRARY_NAMES: &'static [&'static str] = $names;

            fn handle(&self) -> Reactive<$dispatcher> {
                self.reactive()
            }

            $(fn layer(&self) -> usize {
                $layer(self)
            })?
        }

        impl<$($gen)*> ReadSource for $class<$($param),+> {
            fn track_read(&self, name: &str) -> VmxResult<()> {
                // A forwarding decorator's handle is the one of the
                // view-model it wraps (R3.8).
                if let Some(core) = self.handle().core.upgrade() {
                    native::track_vm_read(&core, $natives, self.layer(), name);
                }
                Ok(())
            }
        }
    };
}

/// A library-name slice: the members of every view-model type, then `$own`.
/// The names are written as identifiers and stringified, so that each list
/// stays as written.
macro_rules! library_names {
    ($($own:ident)*) => {
        names!(
            background_errors can_deselect can_select construct deselect deselect_command destruct
            dispose hint hub id is_constructed is_current name new notify_property_changed
            on_construct on_destruct on_dispose own own_member property_changed reconstruct
            reconstruct_command select select_command select_next_command select_previous_command
            status view_model_type
            $($own)*
        )
    };
}

/// The names of `$name`, stringified.
macro_rules! names {
    ($($name:ident)*) => {
        &[$(stringify!($name)),*]
    };
}

/// The library names of a fixed aggregate with these slot accessors.
macro_rules! aggregate_names {
    ($($slot:ident)*) => {
        library_names!(
            builder collapse expand is_expanded is_selected parent_id toggle_expansion try_new
            try_with_services with_services
            $($slot)*
        )
    };
}

const COMPONENT_VM: &[&str] = library_names!(
    builder collapse construct_with_children create destruct_with_children expand is_expanded
    is_selected model modeled_hint on_construct_children on_destruct_children parent_id
    reconstruct_with_children replace_model republish_model set_model toggle_expansion with_model
    with_model_hint with_services
);
const READONLY_COMPONENT_VM: &[&str] = library_names!(
    builder collapse expand is_expanded is_selected model modeled_hint parent_id republish_model
    toggle_expansion with_model_hint
);
const COMPOSITE_VM: &[&str] = library_names!(
    add batch_update builder can_select_component child_nodes clear collapse collection_changed
    create current deselect_component expand get insert is_empty is_expanded is_expanded_for_walk
    items len move_item on_current_changed parent_id remove remove_at replace select_component
    set_async_selection set_auto_construct_on_add set_current set_current_selector
    set_seal_probe_for_testing toggle_expansion with_destruct_order with_services
);
const MODELED_COMPOSITE_VM: &[&str] = library_names!(
    add as_composite batch_update builder can_select_component clear collapse collection_changed
    current deselect_component expand get insert is_empty is_expanded items len move_item
    on_current_changed parent_id remove remove_at replace select_component set_async_selection
    set_auto_construct_on_add set_current set_current_selector toggle_expansion
);
const KEYED_COMPOSITE_VM: &[&str] = library_names!(
    active_key add as_composite batch_update can_select_component clear close collapse
    collection_changed current deselect_component expand get get_by_key insert is_empty is_expanded
    items len move_item on_current_changed open parent_id reconcile remove remove_at replace
    select_component set_current toggle_expansion
);
const GROUP_VM: &[&str] = library_names!(
    add batch_update builder clear collapse collection_changed create expand get insert is_empty
    is_expanded is_selected items len move_item parent_id remove remove_at replace
    set_auto_construct_on_add set_last_scan_probe_for_testing set_seal_probe_for_testing
    toggle_expansion with_destruct_order with_services
);
const ASYNC_RESOURCE_VM: &[&str] = library_names!(
    cancel cancel_command collapse ensure_loaded_async error expand is_expanded is_selected
    load_async load_command parent_id refresh_async reload_async reload_command reset
    resource_status state toggle_expansion value with_hint with_initial_value with_options
    with_services with_services_and_options
);
const FORWARDING_COMPONENT_VM: &[&str] = library_names!(
    collapse expand inner is_expanded is_selected model modeled_hint parent_id replace_model
    republish_model set_model toggle_expansion with_hint_override with_model_hint wrap
);
const FORWARDING_COMPOSITE_VM: &[&str] = library_names!(
    add batch_update can_select_component clear collapse current deselect_component expand get inner
    insert is_empty is_expanded items len move_item on_current_changed parent_id remove remove_at
    replace select_component set_async_selection set_auto_construct_on_add set_current
    set_current_selector toggle_expansion
);
const HIERARCHICAL_VM: &[&str] = library_names!(
    add_child attach_many builder children compose_expansion depth expansion invalidate_children
    invalidate_subtree is_children_materialized is_first is_last is_leaf is_root
    materialized_subtree model node_data parent parked_attach_count path remove_child reparent_child
    try_children with_children_factory with_node_data
);
/// The native nodes of every view-model type, then `$own` (R15.1): the names
/// that `read` resolves to a native node of a view-model of the type.
macro_rules! native_names {
    ($($own:ident)*) => {
        names!(status is_constructed is_current $($own)*)
    };
}

const COMPONENT_NATIVES: &[&str] = native_names!(is_expanded model modeled_hint);
const COMPOSITE_NATIVES: &[&str] = native_names!(is_expanded current items);
const GROUP_NATIVES: &[&str] = native_names!(is_expanded items);
const ASYNC_RESOURCE_NATIVES: &[&str] = native_names!(is_expanded state);
const HIERARCHICAL_NATIVES: &[&str] = native_names!(children parent);
const AGGREGATE_NATIVES1: &[&str] = native_names!(is_expanded component_1);
const AGGREGATE_NATIVES2: &[&str] = native_names!(is_expanded component_1 component_2);
const AGGREGATE_NATIVES3: &[&str] = native_names!(is_expanded component_1 component_2 component_3);
const AGGREGATE_NATIVES4: &[&str] =
    native_names!(is_expanded component_1 component_2 component_3 component_4);
const AGGREGATE_NATIVES5: &[&str] =
    native_names!(is_expanded component_1 component_2 component_3 component_4 component_5);
const AGGREGATE_NATIVES6: &[&str] = native_names!(
    is_expanded component_1 component_2 component_3 component_4 component_5 component_6
);

const AGGREGATE_VM1: &[&str] = aggregate_names!(component_1 component1);
const AGGREGATE_VM2: &[&str] = aggregate_names!(component_1 component1 component_2 component2);
const AGGREGATE_VM3: &[&str] = aggregate_names!(
    component_1 component1 component_2 component2 component_3 component3
);
const AGGREGATE_VM4: &[&str] = aggregate_names!(
    component_1 component1 component_2 component2 component_3 component3 component_4 component4
);
const AGGREGATE_VM5: &[&str] = aggregate_names!(
    component_1 component1 component_2 component2 component_3 component3 component_4 component4
    component_5 component5
);
const AGGREGATE_VM6: &[&str] = aggregate_names!(
    component_1 component1 component_2 component2 component_3 component3 component_4 component4
    component_5 component5 component_6 component6
);

vm_class!(
    ComponentVm<M, D> { M: Clone + PartialEq + Send + 'static, D: Dispatcher }
    D, COMPONENT_VM, COMPONENT_NATIVES
);
vm_class!(
    ReadonlyComponentVm<M, D> { M: Clone + PartialEq + Send + 'static, D: Dispatcher }
    D, READONLY_COMPONENT_VM, COMPONENT_NATIVES
);
vm_class!(CompositeVm<T, D> { T: VmNode, D: Dispatcher } D, COMPOSITE_VM, COMPOSITE_NATIVES);
vm_class!(
    ModeledCompositeVm<M, T, D> { M: Clone + PartialEq + Send + Sync + 'static, T: VmNode, D: Dispatcher }
    D, MODELED_COMPOSITE_VM, COMPOSITE_NATIVES
);
vm_class!(
    KeyedCompositeVm<K, T, D> {
        K: Eq + std::hash::Hash + Clone + Send + Sync + 'static, T: VmNode, D: Dispatcher
    }
    D, KEYED_COMPOSITE_VM, COMPOSITE_NATIVES
);
vm_class!(GroupVm<T, D> { T: VmNode, D: Dispatcher } D, GROUP_VM, GROUP_NATIVES);
vm_class!(
    AsyncResourceVm<T, D> { T: Clone + Send + 'static, D: Dispatcher }
    D, ASYNC_RESOURCE_VM, ASYNC_RESOURCE_NATIVES
);
vm_class!(
    ForwardingComponentVm<M, D> { M: Clone + PartialEq + Send + 'static, D: Dispatcher }
    D, FORWARDING_COMPONENT_VM, COMPONENT_NATIVES, Self::decorator_layer
);
vm_class!(
    ForwardingCompositeVm<T, D> { T: VmNode, D: Dispatcher }
    D, FORWARDING_COMPOSITE_VM, COMPOSITE_NATIVES, |_| 1
);
vm_class!(
    HierarchicalVm<M, N> { M: Clone + PartialEq + Send + Sync + 'static, N: Send + Sync + 'static }
    NullDispatcher, HIERARCHICAL_VM, HIERARCHICAL_NATIVES
);
vm_class!(AggregateVm1<T1, D> { T1: VmNode, D: Dispatcher } D, AGGREGATE_VM1, AGGREGATE_NATIVES1);
vm_class!(
    AggregateVm2<T1, T2, D> { T1: VmNode, T2: VmNode, D: Dispatcher }
    D, AGGREGATE_VM2, AGGREGATE_NATIVES2
);
vm_class!(
    AggregateVm3<T1, T2, T3, D> { T1: VmNode, T2: VmNode, T3: VmNode, D: Dispatcher }
    D, AGGREGATE_VM3, AGGREGATE_NATIVES3
);
vm_class!(
    AggregateVm4<T1, T2, T3, T4, D> { T1: VmNode, T2: VmNode, T3: VmNode, T4: VmNode, D: Dispatcher }
    D, AGGREGATE_VM4, AGGREGATE_NATIVES4
);
vm_class!(
    AggregateVm5<T1, T2, T3, T4, T5, D> {
        T1: VmNode, T2: VmNode, T3: VmNode, T4: VmNode, T5: VmNode, D: Dispatcher
    }
    D, AGGREGATE_VM5, AGGREGATE_NATIVES5
);
vm_class!(
    AggregateVm6<T1, T2, T3, T4, T5, T6, D> {
        T1: VmNode, T2: VmNode, T3: VmNode, T4: VmNode, T5: VmNode, T6: VmNode, D: Dispatcher
    }
    D, AGGREGATE_VM6, AGGREGATE_NATIVES6
);
