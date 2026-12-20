//! The reactive graph core of registered reactive state (phase 1,
//! crate-private): nodes and versions, per-thread tracking frames, writes and
//! settles, change scopes, the drain and the producer-flush primitive.
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R5.1 to R5.6 (tracking), R6 (writes and settles), R7 (change scopes), R8
//! (ordering), R9 (the drain; for R9.5 and R9.8 only the producer flush), R16
//! (errors), R18.7 (frames are per thread), R19.11 and R19.13 (the development
//! switch and its override).
//!
//! The graph knows no view-model type. A node's owner supplies its label, its
//! disposal and its announcement through `NodeOwner`; a command or a reaction
//! supplies its callback through `Frame`.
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

use std::any::Any;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::marker::PhantomData;
use std::panic::{catch_unwind, panic_any, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::{self, ThreadId};

use crate::component_core::WeakComponentCore;
use crate::{lock, ConstructionStatus, Dispatcher};

#[cfg(test)]
mod tests;

/// The value bound of every node (§4.6).
pub(crate) trait NodeValue: Clone + PartialEq + Send + Sync + 'static {}
impl<T: Clone + PartialEq + Send + Sync + 'static> NodeValue for T {}

type Value = Arc<dyn Any + Send + Sync>;
type Payload = Box<dyn Any + Send>;
type Compute = Box<dyn Fn(Option<Value>) -> Value + Send + Sync>;
type Callback = Arc<dyn Fn() + Send + Sync>;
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
            .is_none_or(|core| core.status() == ConstructionStatus::Disposed)
    }

    fn announce(&self, name: Cow<'static, str>) {
        if let Some(core) = self.upgrade() {
            core.notify_property_changed(name);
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

/// The switch of a drain whose bound owner is `owner` (R19.11): the override
/// when set, else the owner's switch, else `debug_assertions`.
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Color {
    Clean,
    Check,
    Dirty,
}

/// A node's equality (R6.10): `PartialEq` runs directly, a custom one is user
/// code with its own context.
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
    evaluating: bool,
    /// The settle that last failed the node: a failed node is evaluated again
    /// at most once per settle (R3.9).
    error_settle: u64,
    /// A cycle closed through the node during its evaluation (R16.8).
    cycle: Option<ReactiveError>,
    /// A published computed of an activated view-model (R6.4 i). Phase 1
    /// marks it with this flag; #2126 sets it at activation.
    activated: bool,
}

/// A node of any kind, with its value type erased.
pub(crate) struct Node {
    index: u64,
    kind: NodeKind,
    owner: Option<Arc<NodeOwner>>,
    name: Cow<'static, str>,
    equality: Equality,
    /// The function of a computed or a memo.
    compute: Option<Compute>,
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
            compute,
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
                evaluating: false,
                error_settle: 0,
                cycle: None,
                activated: false,
            }),
        })
    }

    fn is_derived(&self) -> bool {
        self.compute.is_some()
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
        let compute: Compute = Box::new(move |previous: Option<Value>| {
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
        activate(&self.node);
    }
}

fn activate(node: &Arc<Node>) {
    lock(&node.data).activated = true;
    baseline(node);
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
}

impl Tracker {
    /// Replaces the consumer's sources with the reads of the run and drops the
    /// edges that the run did not renew (R5.2).
    fn commit(self) {
        let Self {
            consumer,
            recorded,
            versions,
            seen,
        } = self;
        let old = match &consumer {
            Consumer::Derived(node) => std::mem::replace(&mut lock(&node.data).sources, recorded),
            Consumer::Frame(frame) => {
                let mut data = lock(&frame.data);
                data.versions = versions;
                std::mem::replace(&mut data.sources, recorded)
            }
        };
        for source in old.iter().filter(|source| !seen.contains(&source.index)) {
            unlink(source, consumer.index());
        }
        drop(old);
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
}

impl FrameRecord {
    fn new(kind: RecordKind) -> Self {
        Self {
            kind,
            failed: None,
            raised: None,
        }
    }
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
}

thread_local! {
    /// Frames and change scopes are per thread (R18.7).
    static LOCAL: RefCell<Local> = const {
        RefCell::new(Local {
            tracker: None,
            frames: Vec::new(),
            change_depth: 0,
        })
    };
}

fn with_local<R>(f: impl FnOnce(&mut Local) -> R) -> R {
    LOCAL.with(|local| f(&mut local.borrow_mut()))
}

/// Clears the running tracker and restores it on drop, also while unwinding.
struct Untracked(Option<Tracker>);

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

fn link(node: &Node, consumer: &Consumer) {
    lock(&node.data)
        .observers
        .entry(consumer.index())
        .or_insert_with(|| consumer.observer());
}

fn unlink(node: &Node, consumer: u64) {
    lock(&node.data).observers.remove(&consumer);
}

/// Records a read of `node` in the running frame and installs the edge (R5.1).
/// A node never depends on itself (R5.5).
fn track(node: &Arc<Node>) {
    let consumer = with_local(|local| {
        let tracker = local.tracker.as_mut()?;
        if tracker.consumer.index() == node.index || !tracker.seen.insert(node.index) {
            return None;
        }
        tracker.recorded.push(Arc::clone(node));
        // The first read decides: a later change makes the frame run again (R9.2).
        tracker.versions.push(node.version());
        Some(tracker.consumer.clone())
    });
    if let Some(consumer) = consumer {
        link(node, &consumer);
    }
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
}

/// Runs `f` in the frame of `consumer`; its reads become the consumer's
/// sources, also when it panics (R5.2, R16.4 to R16.6).
fn run_frame<T>(consumer: Consumer, evaluation: bool, f: impl FnOnce() -> T) -> FrameRun<T> {
    let tracker = Tracker {
        consumer,
        recorded: Vec::new(),
        versions: Vec::new(),
        seen: HashSet::new(),
    };
    let saved = with_local(|local| local.tracker.replace(tracker));
    let run = || catch_unwind(AssertUnwindSafe(f));
    let (result, record) = if evaluation {
        let (result, record) = with_record(RecordKind::Evaluation, run);
        (result, Some(record))
    } else {
        (run(), None)
    };
    let tracker = with_local(|local| std::mem::replace(&mut local.tracker, saved));
    if let Some(tracker) = tracker {
        tracker.commit();
    }
    let (failed, raised) = record.map_or((None, None), |record| (record.failed, record.raised));
    FrameRun {
        result,
        failed,
        raised,
    }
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
    /// `None` for a command; the reaction kind of R9.6 for a reaction.
    reaction: Option<&'static str>,
    /// A command's raise or a reaction's run (R6.6 b, c). #2141 and #2151
    /// supply the command and reaction kinds.
    callback: Callback,
    data: Mutex<FrameData>,
}

#[derive(Default)]
struct FrameData {
    sources: Vec<Arc<Node>>,
    versions: Vec<u64>,
    /// Set by a settle that changed a node the reaction read (R9.2).
    dirty: bool,
}

impl Frame {
    /// A command frame: a settle that changes a node it read queues one
    /// raise of `on_raise` and clears its reads (R6.6 b, R10.3).
    pub(crate) fn command(
        owner: &Arc<NodeOwner>,
        on_raise: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::new(owner, None, Arc::new(on_raise))
    }

    /// A reaction frame of `kind`: a settle that changes a node it read marks
    /// it dirty and queues one run of `run` (R6.6 c, R9.2).
    pub(crate) fn reaction(
        owner: &Arc<NodeOwner>,
        kind: &'static str,
        run: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Self> {
        Self::new(owner, Some(kind), Arc::new(run))
    }

    fn new(
        owner: &Arc<NodeOwner>,
        reaction: Option<&'static str>,
        callback: Callback,
    ) -> Arc<Self> {
        Arc::new(Self {
            index: next_index(),
            owner: Arc::clone(owner),
            reaction,
            callback,
            data: Mutex::new(FrameData::default()),
        })
    }

    /// `Class(name):command#index` or `Class(name):kind#index` (R9.6).
    fn describe(&self) -> String {
        let kind = self.reaction.unwrap_or("command");
        format!("{}:{kind}#{}", self.owner.label(), self.index)
    }

    /// Runs `f` as an evaluation frame of this frame, such as a command
    /// predicate (R10.2). A panic or a write fails the run, the reads stay,
    /// and the caller's kind decides the result (R16.4).
    pub(crate) fn evaluate<T>(self: &Arc<Self>, f: impl FnOnce() -> T) -> Result<T, ReactiveError> {
        let run = run_frame(Consumer::Frame(Arc::clone(self)), true, f);
        match run.result {
            Ok(value) => run.failed.map_or(Ok(value), Err),
            Err(payload) => Err(failure_of(&*payload, run.raised)),
        }
    }

    /// Starts a reaction with its first run as a drain entry (R12.9 at graph
    /// level): the runs that its writes queue come after it.
    pub(crate) fn start(self: &Arc<Self>) -> Result<(), ReactiveError> {
        lock(&self.data).dirty = true;
        graph().drain_owner = Some(Arc::clone(&self.owner));
        graph().enqueue(Entry::Run(Arc::clone(self)));
        drain()
    }

    /// A settle changed a node that the frame read: the entry to queue.
    fn affected(self: &Arc<Self>) -> Entry {
        if self.reaction.is_some() {
            lock(&self.data).dirty = true;
            return Entry::Run(Arc::clone(self));
        }
        let sources = {
            let mut data = lock(&self.data);
            data.versions.clear();
            std::mem::take(&mut data.sources)
        };
        for source in &sources {
            unlink(source, self.index);
        }
        Entry::Raise(Arc::clone(self))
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

    /// One run entry (R9.2): skipped when the reaction is no longer dirty; the
    /// run clears the flag first, and afterwards the reaction stays dirty only
    /// when a node it read changed after it read it.
    fn process(self: &Arc<Self>) {
        let dirty = std::mem::replace(&mut lock(&self.data).dirty, false);
        if !dirty {
            return;
        }
        let run = run_frame(Consumer::Frame(Arc::clone(self)), false, || {
            (self.callback)()
        });
        if let Err(payload) = run.result {
            resume_unwind(payload);
        }
        let dirty = lock(&self.data).dirty;
        if dirty && !self.changed_since_read() {
            lock(&self.data).dirty = false;
        }
    }
}

// ── Equalities (R6.10) ───────────────────────────────────────────────────────

/// Calls an equality. `PartialEq` runs directly. A custom equality runs
/// untracked, as an evaluation frame that a write does not mark failed, and
/// a panic counts as "not equal" and is reported once (R6.10, R16.11).
fn compare_values(equality: &Equality, a: &Value, b: &Value) -> bool {
    let equals = match equality {
        Equality::PartialEq(equals) => return equals(&**a, &**b),
        Equality::Custom(equals) => equals,
    };
    let _untracked = Untracked::enter();
    let (result, _) = with_record(RecordKind::Equality, || {
        catch_unwind(AssertUnwindSafe(|| equals(&**a, &**b)))
    });
    result.unwrap_or_else(|payload| {
        report_stream_fed(Failure::Payload(payload));
        false
    })
}

/// Compares two values of `node` and remembers the pair for the changed set
/// of the open epoch (R6.5).
fn compare_for_node(node: &Node, a: &Value, b: &Value) -> bool {
    let equal = compare_values(&node.equality, a, b);
    remember_comparison(node, a, b, equal);
    equal
}

fn remember_comparison(node: &Node, a: &Value, b: &Value, equal: bool) {
    let Some(epoch) = current_epoch() else {
        return;
    };
    let comparison = Comparison {
        epoch,
        pair: Some((Arc::clone(a), Arc::clone(b))),
        equal,
    };
    let previous = std::mem::replace(&mut lock(&node.data).comparison, comparison);
    drop(previous);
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
}

impl Entry {
    fn owner(&self) -> Option<&Arc<NodeOwner>> {
        match self {
            Self::Announce(node) => node.owner.as_ref(),
            Self::Raise(frame) | Self::Run(frame) => Some(&frame.owner),
        }
    }

    /// The bound counts by this index (R9.6): the node of an announcement, the
    /// frame of a raise or a run.
    fn identity(&self) -> u64 {
        match self {
            Self::Announce(node) => node.index,
            Self::Raise(frame) | Self::Run(frame) => frame.index,
        }
    }

    /// Names the entry in the overflow diagnostic (R9.6).
    fn describe(&self) -> String {
        match self {
            Self::Announce(node) => node.describe(),
            Self::Raise(frame) | Self::Run(frame) => frame.describe(),
        }
    }

    fn run(&self) {
        match self {
            Self::Announce(node) => {
                if let Some(owner) = &node.owner {
                    owner.core.announce(node.name.clone());
                }
            }
            Self::Raise(frame) => (frame.callback)(),
            Self::Run(frame) => frame.process(),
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
    settle_counter: u64,
    pending: BTreeMap<u64, Arc<Node>>,
    queue: VecDeque<Option<Entry>>,
    /// The thread that runs the active drain.
    drainer: Option<ThreadId>,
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
    settle_counter: 0,
    pending: BTreeMap::new(),
    queue: VecDeque::new(),
    drainer: None,
    queued_announcements: BTreeMap::new(),
    flush_depth: 0,
    repetitions: None,
    overflow: None,
});

fn graph() -> MutexGuard<'static, Graph> {
    lock(&GRAPH)
}

impl Graph {
    /// Appends an entry to the FIFO drain queue (R9.1).
    fn enqueue(&mut self, entry: Entry) {
        if let (Entry::Announce(_), Some(owner)) = (&entry, entry.owner()) {
            *self.queued_announcements.entry(owner.key()).or_insert(0) += 1;
        }
        self.queue.push_back(Some(entry));
    }

    /// An entry left the queue: delivered, dropped or abandoned.
    fn dequeued(&mut self, entry: &Entry) {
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

    /// Counts one delivery of the active drain, also one that a producer flush
    /// makes (R9.6, R9.8). Returns false when the entry passed the bound.
    fn count_delivery(&mut self, entry: &Entry) -> bool {
        if self.overflow.is_some() {
            return false;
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
fn note_commit(node: &Node) {
    let mut graph = graph();
    if graph.epoch_owner.is_none() {
        graph.epoch_owner = Some(node.owner.clone());
    }
}

fn push_touched(node: &Arc<Node>) {
    if let Some(epoch) = graph().epoch.as_mut() {
        epoch.touched.push(Arc::clone(node));
    }
}

/// Takes the node's snapshot the first time it changes in the open epoch
/// (R6.5 "settled value").
fn touch(node: &Arc<Node>) {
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
    drop(previous);
    push_touched(node);
}

/// Makes the current value the settled value inside the open epoch: a
/// baseline is no change (R4.1 step 3).
fn rebase(node: &Arc<Node>) {
    let Some(epoch) = current_epoch() else {
        return;
    };
    let (added, previous) = {
        let mut data = lock(&node.data);
        let snapshot = Snapshot {
            epoch,
            value: data.value.clone(),
            error: data.error.clone(),
            evaluated: true,
        };
        let added = data.snapshot.epoch != epoch;
        (added, std::mem::replace(&mut data.snapshot, snapshot))
    };
    drop(previous);
    if added {
        push_touched(node);
    }
}

/// R6.5: the node changed in the epoch when its outcome differs from its
/// settled outcome. A change to a different error is a change (R16.2).
fn is_changed(node: &Node, epoch: u64) -> bool {
    let (settled, current) = {
        let data = lock(&node.data);
        let snapshot = &data.snapshot;
        if !snapshot.evaluated || data.error.is_some() != snapshot.error.is_some() {
            return true;
        }
        if data.error.is_some() {
            return data.error != snapshot.error;
        }
        let (Some(settled), Some(current)) = (&snapshot.value, &data.value) else {
            return true;
        };
        let comparison = &data.comparison;
        if let (true, Some((a, b))) = (comparison.epoch == epoch, &comparison.pair) {
            if Arc::ptr_eq(a, settled) && Arc::ptr_eq(b, current) {
                return !comparison.equal;
            }
        }
        (Arc::clone(settled), Arc::clone(current))
    };
    !compare_values(&node.equality, &settled, &current)
}

fn mark_pending(node: &Arc<Node>) {
    graph().pending.insert(node.index, Arc::clone(node));
}

/// The node changed: its direct dependents become dirty and their transitive
/// dependents "check" (R6.3).
fn mark_observers(node: &Node) {
    for observer in node.derived_observers() {
        mark_pending(&observer);
        let color = std::mem::replace(&mut lock(&observer.data).color, Color::Dirty);
        if color == Color::Clean {
            propagate_check(&observer);
        }
    }
}

fn propagate_check(node: &Node) {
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
            propagate_check(&observer);
        }
    }
}

// ── Evaluation and reads (R3.9, R5.4, R5.6, R16) ─────────────────────────────

/// Runs `f` while `node` is evaluating, so that a read of the node inside it
/// is a cycle (R16.8), and returns the cycle error that such a read recorded.
/// `f` must not unwind.
fn while_evaluating<R>(node: &Node, f: impl FnOnce() -> R) -> (R, Option<ReactiveError>) {
    {
        let mut data = lock(&node.data);
        data.cycle = None;
        data.evaluating = true;
    }
    let result = f();
    let mut data = lock(&node.data);
    data.evaluating = false;
    (result, data.cycle.take())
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

/// Evaluates a derived node and commits its outcome (R3.9, R6.4, R16.1).
fn evaluate(node: &Arc<Node>, report: bool) {
    touch(node);
    let (had_value, had_error, previous) = {
        let data = lock(&node.data);
        (data.evaluated, data.error.is_some(), data.value.clone())
    };
    let compute = node
        .compute
        .as_ref()
        .expect("a derived node has a function");
    let argument = previous.clone();
    let (run, cycle) = while_evaluating(node, || {
        run_frame(Consumer::Derived(Arc::clone(node)), true, || {
            compute(argument)
        })
    });
    // Clean before the equality runs: a read of the node inside it returns the
    // previous value instead of evaluating the node again.
    lock(&node.data).color = Color::Clean;
    let outcome = match run.result {
        // R16.7: a frame that a write marked failed ends in error state
        // whatever its function returned.
        Ok(next) => run.failed.map_or(Ok(next), Err),
        Err(payload) => Err(failure_of(&*payload, run.raised)),
    };
    match (outcome, cycle) {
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
            let replaced = {
                let mut data = lock(&node.data);
                data.evaluated = true;
                data.error = None;
                if changed {
                    data.version += 1;
                    data.value.replace(next)
                } else {
                    None
                }
            };
            drop(replaced);
            if changed {
                mark_observers(node);
            }
        }
    }
}

/// Commits an evaluation that failed with `error` (R16.1 to R16.3).
fn fail(node: &Node, error: ReactiveError, had_error: bool, report: bool) {
    let (settling, settle) = {
        let graph = graph();
        (graph.settling, graph.settle_counter)
    };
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
    // A change into error state, or to a different error, is reported once by
    // the settle that finds it (R16.2, R16.3).
    if changed {
        if report && settling {
            report_stream_fed(Failure::Error(error));
        }
        mark_observers(node);
    }
}

/// The error for a node read during its own evaluation; that evaluation then
/// fails with it (R16.8).
fn cycle_error(node: &Node) -> ReactiveError {
    let error = ReactiveError::Cycle(format!(
        "{} was read during its own evaluation",
        node.describe()
    ));
    lock(&node.data).cycle.get_or_insert_with(|| error.clone());
    error
}

/// Brings `node` up to date: verifies "check" sources first, evaluates when
/// dirty (R6.4, R3.9).
fn refresh(node: &Arc<Node>, for_read: bool) -> Result<(), ReactiveError> {
    if node.owner_disposed() {
        return Ok(());
    }
    let (evaluating, sources) = {
        let data = lock(&node.data);
        let sources = if data.color == Color::Check {
            data.sources.clone()
        } else {
            Vec::new()
        };
        (data.evaluating, sources)
    };
    if evaluating {
        return Err(cycle_error(node));
    }
    for source in sources.iter().filter(|source| source.is_derived()) {
        refresh(source, false)?;
        if node.color() != Color::Check {
            break;
        }
    }
    let (settling, settle) = {
        let graph = graph();
        (graph.settling, graph.settle_counter)
    };
    let dirty = {
        let mut data = lock(&node.data);
        if data.color == Color::Check {
            data.color = Color::Clean;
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

/// Evaluates the baseline of an activated computed: silent and unreported
/// (R4.1 step 3, R16.3).
fn baseline(node: &Arc<Node>) {
    if node.owner_disposed() {
        return;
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
    rebase(node);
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
        let evaluating = lock(&node.data).evaluating;
        if evaluating {
            // R16.8: the reader that closes a cycle records its edge first, so
            // every node of the cycle recovers when the cycle opens.
            if track_read {
                track(node);
            }
            return Err(cycle_error(node));
        }
        let refreshed = refresh(node, true);
        if track_read {
            track(node);
        }
        refreshed?;
    }
    let last = {
        let data = lock(&node.data);
        match (&data.error, &data.value) {
            (Some(error), _) => Some(Err(error.clone())),
            (None, Some(value)) => Some(Ok(Arc::clone(value))),
            (None, None) => None,
        }
    };
    last.unwrap_or_else(|| call_directly(node, track_read))
}

/// R5.6: a node of a disposed owner that was never evaluated has no last
/// value, so the read calls its function directly, without memoizing (R3.10).
/// The call is no frame of its own, but a read of the node during it is a
/// cycle (R16.8), and an error that a read in it raised keeps its variant.
fn call_directly(node: &Arc<Node>, track_read: bool) -> Result<Value, ReactiveError> {
    let evaluating = lock(&node.data).evaluating;
    if evaluating {
        return Err(cycle_error(node));
    }
    let compute = node
        .compute
        .as_ref()
        .expect("a derived node has a function");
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
    let mut accepted = false;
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
            if !accepted {
                open_epoch();
                accepted = true;
            }
            note_commit(&node);
            touch(&node);
            remember_comparison(&node, &old, &value, false);
            let previous = {
                let mut data = lock(&node.data);
                data.version += 1;
                data.value.replace(value)
            };
            drop(previous);
            mark_observers(&node);
        }
    }));
    let settled = if accepted { after_commit() } else { Ok(()) };
    if let Err(payload) = committed {
        resume_unwind(payload);
    }
    settled.map(|()| accepted)
}

/// One write that bumps version nodes; it is always accepted (R6.1, R6.2).
pub(crate) fn bump_versions(versions: &[&Version]) -> Result<(), ReactiveError> {
    assert_writable("An invalidation")?;
    let mut accepted = false;
    for version in versions {
        let node = &version.node;
        if node.owner_disposed() {
            continue;
        }
        if !accepted {
            open_epoch();
            accepted = true;
        }
        note_commit(node);
        touch(node);
        let previous = {
            let mut data = lock(&node.data);
            data.version += 1;
            let value: Value = Arc::new(data.version);
            data.value.replace(value)
        };
        drop(previous);
        mark_observers(node);
    }
    if accepted {
        after_commit()?;
    }
    Ok(())
}

/// Settles and drains after an accepted write, unless a change scope is open
/// (R6.4, R6.7, R7.1).
fn after_commit() -> Result<(), ReactiveError> {
    if with_local(|local| local.change_depth) > 0 {
        return Ok(());
    }
    settle();
    drain()
}

/// Runs `body` as one change (R7.1 to R7.4): its writes commit without
/// settling, and the outermost scope settles and drains once when it exits.
/// A panicking body keeps its writes, and its panic resumes after the drain,
/// whose error does not replace it (R7.3).
pub(crate) fn change<R>(body: impl FnOnce() -> R) -> Result<R, ReactiveError> {
    assert_writable("change()")?;
    with_local(|local| local.change_depth += 1);
    open_epoch();
    let result = catch_unwind(AssertUnwindSafe(body));
    let outermost = with_local(|local| {
        local.change_depth -= 1;
        local.change_depth == 0
    });
    let drained = if outermost {
        settle();
        drain()
    } else {
        Ok(())
    };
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
/// to R6.6, R8.1).
fn settle() {
    let epoch = {
        let mut graph = graph();
        let Some(epoch) = graph.epoch.as_ref().map(|epoch| epoch.id) else {
            return;
        };
        graph.drain_owner = graph.epoch_owner.take().flatten();
        graph.settling = true;
        graph.settle_counter += 1;
        epoch
    };
    let interrupted = Interrupted;
    loop {
        let pending = std::mem::take(&mut graph().pending);
        let mut batch: Vec<Arc<Node>> = pending
            .into_values()
            .filter(|node| is_eager(node))
            .collect();
        if batch.is_empty() {
            break;
        }
        batch.sort_by_cached_key(|node| (node.height(), node.index));
        for node in &batch {
            // Nothing evaluates while a settle starts, so no cycle is found here.
            let _ = refresh(node, false);
        }
    }
    let touched = {
        let mut graph = graph();
        graph.settling = false;
        graph
            .epoch
            .take()
            .map(|epoch| epoch.touched)
            .unwrap_or_default()
    };
    let changed: Vec<Arc<Node>> = touched
        .iter()
        .filter(|node| is_changed(node, epoch))
        .cloned()
        .collect();
    release_snapshots(&touched);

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
    let commands = frames.values().filter(|frame| frame.reaction.is_none());
    let reactions = frames.values().filter(|frame| frame.reaction.is_some());
    let entries: Vec<Entry> = announced
        .into_iter()
        .map(|node| Entry::Announce(Arc::clone(node)))
        .chain(commands.chain(reactions).map(Frame::affected))
        .collect();
    let mut graph = graph();
    for entry in entries {
        graph.enqueue(entry);
    }
    drop(graph);
    interrupted.disarm();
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

/// Runs the queue in FIFO order until it is empty (R9.2). A write made while a
/// drain is active only appends its entries (R9.3), so delivery never
/// recurses. Entries run untracked (R5.8); a failing entry goes to the
/// stream-fed route and the drain continues (R16.10). The bound owner is the
/// owner that the starting write committed (R19.11); a later write does not
/// change it. Past the development bound the rest of the queue is abandoned
/// and the overflow error is returned (R9.6).
pub(crate) fn drain() -> Result<(), ReactiveError> {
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
    let (abandoned, repetitions, overflow) = {
        let mut graph = graph();
        let abandoned: Vec<Entry> = graph.queue.drain(..).flatten().collect();
        for entry in &abandoned {
            graph.dequeued(entry);
        }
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
/// the overflow error (R9.6). Flushes nest at most 32 deep. No send path
/// calls it yet; #2131 adds the calls.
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
