//! Development diagnostics (phase 8, crate-private): the report sink with its
//! "once" memory, the later task on the diagnostics scheduler, the checks,
//! the probe frame that a check evaluates user code in, and [`explain`].
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3.17:
//! R19.1 (staleness), R19.3 (hand-written notification), R19.4 (`explain`),
//! R19.6 (errors in predicates), R19.7 (writes to a view-model that is not
//! activated), R19.8 (equal keys), R19.9 (late state), and R19.12 (reports and
//! later tasks). The switch of R19.11 and its override of R19.13 are
//! `development_diagnostics_for`, which each report and each later task reads
//! for the view-model concerned, so with it off nothing is reported or
//! scheduled. The bound of R19.5 is the drain's. R19.2 has no Rust case (Rust
//! has no runtime list of getters), nor have R19.10 (an effect takes only a
//! synchronous closure) and the default-equality case of R19.8.
//!
//! A diagnostic changes no value, announcement, raise or evaluation count of a
//! synchronous call, as long as a computed's function only reads: a check
//! calls it again, on a later task. A report names the class of the
//! view-model, which is the VMx type of its owner label (`ComponentVm`): the
//! library does not see the consumer's struct that holds the view-model.
//!
//! Locks: [`STATE`] is a leaf lock. No user code runs and no user value drops
//! while it is held: a report builds its text and calls the sink after it.

use std::any::{Any, TypeId};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use super::{
    call_equality, cycle_of, development_diagnostics_for, graph, lock, native,
    native_tracking_enabled, untracked, with_local, with_record, Color, Equality, FrameRun, Node,
    NodeKind, NodeOwner, NodeValue, ReactiveError, RecordKind, Value, VmClass, VmState,
};
use crate::{Scheduler, SystemScheduler};

/// Receives each development report (R19.12, §4.6).
pub(crate) type ReportSink = Box<dyn Fn(&str) + Send + Sync>;

/// What a report is about. Each report is made once per kind, class and name
/// (R19.12); the name is empty for a report about the class.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Stale,
    HandWritten,
    Predicate,
    Inactive,
    EqualKey,
    LateState,
}

/// The process-wide state of the diagnostics.
struct State {
    /// `None` is the default, `eprintln!`.
    sink: Option<Arc<ReportSink>>,
    /// `None` is the default, [`SystemScheduler`] after [`DEFAULT_DELAY`].
    scheduler: Option<Arc<dyn Scheduler>>,
    /// The names that were reported, per kind and class.
    reported: BTreeMap<(Kind, &'static str), BTreeSet<String>>,
    waiting: Waiting,
    /// A later task is scheduled and has not started.
    scheduled: bool,
}

/// What the next later task does. The checks hold their node or view-model
/// weakly, so they keep nothing alive (R17.2).
struct Waiting {
    /// The computeds to check (R19.1), by index: at most one check per node.
    stale: BTreeMap<u64, Weak<Node>>,
    /// The view-models to check (R19.7), by the index of their first computed.
    inactive: BTreeMap<u64, Weak<NodeOwner>>,
    /// The reports made inside an evaluation or a settle, with their owner.
    reports: Vec<(String, Arc<NodeOwner>)>,
    /// The checks of dropped nodes and view-models go when this many wait, so
    /// a scheduler that never runs its task keeps no more than the live ones.
    prune_at: usize,
}

const PRUNE_FLOOR: usize = 64;

impl Waiting {
    const fn new() -> Self {
        Self {
            stale: BTreeMap::new(),
            inactive: BTreeMap::new(),
            reports: Vec::new(),
            prune_at: PRUNE_FLOOR,
        }
    }

    fn checks(&self) -> usize {
        self.stale.len() + self.inactive.len()
    }

    fn prune(&mut self) {
        if self.checks() < self.prune_at {
            return;
        }
        self.stale.retain(|_, node| node.strong_count() > 0);
        self.inactive.retain(|_, owner| owner.strong_count() > 0);
        self.prune_at = PRUNE_FLOOR.max(2 * self.checks());
    }
}

/// How long a later task waits on the default scheduler, which is a timer
/// thread. With no delay a check could run between two statements of the
/// caller and report correct code (R19.12).
pub(crate) const DEFAULT_DELAY: Duration = Duration::from_millis(100);

static STATE: Mutex<State> = Mutex::new(State {
    sink: None,
    scheduler: None,
    reported: BTreeMap::new(),
    waiting: Waiting::new(),
    scheduled: false,
});

impl State {
    fn is_reported(&self, kind: Kind, class: &'static str, name: &str) -> bool {
        self.reported
            .get(&(kind, class))
            .is_some_and(|names| names.contains(name))
    }
}

// ── The settings (R19.12) ────────────────────────────────────────────────────

/// Passes every development report to `sink`; `None` restores the default,
/// `eprintln!`. The sink runs untracked and outside every VMx lock, and its
/// panic is ignored. A report made inside an evaluation frame or a settle
/// reaches it on the later task, so the sink may write registered state.
pub(crate) fn set_report_sink(sink: Option<ReportSink>) {
    let sink = sink.map(Arc::new);
    let replaced = std::mem::replace(&mut lock(&STATE).sink, sink);
    drop(replaced);
}

/// Forgets which reports were made, so each can be made again.
pub(crate) fn reset_reports() {
    lock(&STATE).reported.clear();
}

/// Runs the later tasks as zero-delay actions of `scheduler`; `None` restores
/// the default, [`SystemScheduler`] after [`DEFAULT_DELAY`]. Its thread, which
/// also runs the library's delayed work, runs a check beside the threads that
/// use the view-models. So a check sees a thread-local of its own, and it can
/// still see a change before its announcement: when the caller pauses longer
/// than the delay, or when the check joins a task that is about to start. The
/// checks that wait stay, and the next one schedules a task on the
/// new scheduler, also when the replaced one never runs its task.
pub(crate) fn set_diagnostics_scheduler(scheduler: Option<Arc<dyn Scheduler>>) {
    let replaced = {
        let mut state = lock(&STATE);
        state.scheduled = false;
        std::mem::replace(&mut state.scheduler, scheduler)
    };
    drop(replaced);
}

/// Drops what waits for the later task (tests only).
#[cfg(test)]
pub(crate) fn drop_waiting() {
    let waiting = std::mem::replace(&mut lock(&STATE).waiting, Waiting::new());
    drop(waiting);
}

/// The number of checks that wait for the later task (tests only).
#[cfg(test)]
pub(crate) fn waiting_checks() -> usize {
    lock(&STATE).waiting.checks()
}

// ── Reports (R19.12) ─────────────────────────────────────────────────────────

/// Reports `message` about the view-model of `owner`, once per `kind`, class
/// and `name` in the process, while the view-model's switch is on (R19.11).
/// `message` runs only for a report that is made.
fn report_once(owner: &Arc<NodeOwner>, kind: Kind, name: &str, message: impl FnOnce() -> String) {
    if !development_diagnostics_for(Some(&**owner)) {
        return;
    }
    let first = lock(&STATE)
        .reported
        .entry((kind, owner.class))
        .or_default()
        .insert(name.to_owned());
    if !first {
        return;
    }
    let message = message();
    if runs_in_graph() {
        // A write of the sink would fail the frame (R16.7), or join the
        // settle: the later task calls the sink.
        let mut state = lock(&STATE);
        state.waiting.reports.push((message, Arc::clone(owner)));
        schedule(state);
    } else {
        send(&message);
    }
}

/// Whether an evaluation frame or an equality runs on this thread, or a settle
/// is in progress, with the comparisons that decide its changed set.
fn runs_in_graph() -> bool {
    // Only the thread that holds the drain gate settles.
    native::in_evaluation()
        || super::gate::is_held() && {
            let graph = graph();
            graph.settling || graph.comparing
        }
}

fn send(message: &str) {
    let sink = lock(&STATE).sink.clone();
    isolated(|| match &sink {
        Some(sink) => sink(message),
        None => eprintln!("{message}"),
    });
}

/// Runs `f`, code that the diagnostics call: untracked, with its panic
/// ignored, and with no read a consumer's, so that what a check, a sink or a
/// scheduler reads queues no further check.
fn isolated(f: impl FnOnce()) {
    let outer = with_local(|local| std::mem::replace(&mut local.diagnosing, true));
    let _ignored = catch_unwind(AssertUnwindSafe(|| untracked(f)));
    with_local(|local| local.diagnosing = outer);
}

// ── The later task (R19.12) ──────────────────────────────────────────────────

/// Runs `action` on the diagnostics scheduler: with no delay on one that
/// [`set_diagnostics_scheduler`] set, and after [`DEFAULT_DELAY`] on the
/// default. A panic of `action`, or of the scheduler, is ignored.
pub(crate) fn later(action: impl FnOnce() + Send + 'static) {
    let scheduler = lock(&STATE).scheduler.clone();
    let action = Box::new(move || isolated(action));
    isolated(|| {
        match &scheduler {
            Some(scheduler) => scheduler.schedule(Duration::ZERO, action),
            None => SystemScheduler.schedule(DEFAULT_DELAY, action),
        };
    });
}

/// The scheduled later task: dropped when the task starts, or when a scheduler
/// that failed or ended drops the task. The next check then schedules one.
struct Scheduled;

impl Drop for Scheduled {
    fn drop(&mut self) {
        lock(&STATE).scheduled = false;
    }
}

/// Schedules the later task for what waits in `state`, unless one is
/// scheduled.
fn schedule(mut state: MutexGuard<'_, State>) {
    state.waiting.prune();
    let scheduled = std::mem::replace(&mut state.scheduled, true);
    drop(state);
    if !scheduled {
        let task = Scheduled;
        later(move || {
            drop(task);
            run_waiting();
        });
    }
}

/// The later task: makes the reports and the checks that wait, each for the
/// switch at this time. When a scheduler runs it inside an evaluation, all of
/// it waits for the next task: the sink may write.
fn run_waiting() {
    if native::in_evaluation() {
        return;
    }
    let waiting = std::mem::replace(&mut lock(&STATE).waiting, Waiting::new());
    // On the thread that holds the drain gate, so that no check runs during a
    // settle of another thread (R18.1, R19.12).
    super::gate::perform(move || run_checks(waiting));
}

fn run_checks(waiting: Waiting) {
    for (message, owner) in waiting.reports {
        if development_diagnostics_for(Some(&*owner)) {
            send(&message);
        }
    }
    for node in waiting.stale.into_values() {
        isolated(|| {
            if let Some(node) = node.upgrade() {
                check_staleness(&node);
            }
        });
    }
    for owner in waiting.inactive.into_values() {
        if let Some(owner) = owner.upgrade() {
            check_activation(&owner);
        }
    }
}

// ── R19.1 Staleness ──────────────────────────────────────────────────────────

/// The registered computed `node` was read. A consumer read, one outside every
/// frame, settle and probe, of a memoized value queues one check of the node.
/// The diagnostics are no consumer: a value whose `Drop` reads a computed
/// would otherwise queue a check in each check.
pub(super) fn note_read(node: &Arc<Node>) {
    let Some(owner) = &node.owner else {
        return;
    };
    if !development_diagnostics_for(Some(&**owner))
        || with_local(|local| local.diagnosing || local.tracker.is_some())
        || runs_in_graph()
        || Memoized::of(node).is_none()
    {
        return;
    }
    let mut state = lock(&STATE);
    if state.is_reported(Kind::Stale, owner.class, &node.name) {
        return;
    }
    state
        .waiting
        .stale
        .entry(node.index)
        .or_insert_with(|| Arc::downgrade(node));
    schedule(state);
}

/// What a read of a node that is up to date returns without evaluating it
/// (R3.9).
struct Memoized {
    value: Value,
    version: u64,
}

impl Memoized {
    fn of(node: &Node) -> Option<Self> {
        let data = lock(&node.data);
        let memoized = data.evaluated && data.color == Color::Clean && data.error.is_none();
        let value = data.value.as_ref();
        let value = value.filter(|_| memoized && !node.is_released())?;
        Some(Self {
            value: Arc::clone(value),
            version: data.version,
        })
    }

    /// [`Self::of`] while no write is open: until its settle evaluated the
    /// nodes that read a new value, they may look up to date.
    fn settled(node: &Node) -> Option<Self> {
        let open = graph().epoch.is_some();
        Self::of(node).filter(|_| !open)
    }
}

/// The check of R19.1: `node` is reported when its function returns another
/// value than the memoized one, by the node's equality, although no node that
/// it read changed. It decides nothing when the function or `PartialEq`
/// panics, when a write or a cycle fails the frame, while a write is open, or
/// when the node changed meanwhile on another thread. A change that another
/// thread made and has not announced yet, of plain data or of a library
/// property, looks like a missed one.
///
/// Rust has no reflection, so there is no structural pass. The node's equality
/// finds a fresh `Arc` compared by identity, or a NaN, different although
/// nothing changed, so a difference counts only when the function gives one
/// value twice: a second call then equals the first.
fn check_staleness(node: &Arc<Node>) {
    let Some(owner) = &node.owner else {
        return;
    };
    if !development_diagnostics_for(Some(&**owner)) || owner.disposal_started() {
        return;
    }
    let Some(Memoized { value, version }) = Memoized::settled(node) else {
        return;
    };
    let changed = evaluate_against(node, &value)
        .filter(|(_, equal)| !equal)
        .and_then(|(first, _)| evaluate_against(node, &first))
        .is_some_and(|(_, equal)| equal);
    let undisturbed = Memoized::settled(node).is_some_and(|now| now.version == version);
    if changed && undisturbed {
        report_once(owner, Kind::Stale, &node.name, || {
            format!(
                "{}.{} changed without a tracked dependency",
                owner.class, node.name
            )
        });
    }
}

/// Calls the function of `node` in a probe frame of its own and compares the
/// result with `value` there: the result and whether it is equal, or `None`
/// when one of them failed. A panicking custom equality is not reported again:
/// it reads as "not equal".
fn evaluate_against(node: &Arc<Node>, value: &Value) -> Option<(Value, bool)> {
    // The result drops after the frame closed: its `Drop` may write state.
    let mut fresh = None;
    let equal = probe(|| {
        let result = evaluate_in_probe(node, RecordKind::Evaluation)?.ok()?;
        let result = fresh.insert(result);
        Some(call_equality(&node.equality, value, result).unwrap_or(false))
    });
    Some((fresh?, equal??))
}

// ── R19.3 Hand-written notification ──────────────────────────────────────────

/// The view-model of `state` calls the helper for `name`, and the graph did
/// not make the call. The graph announces a registered name, so the call is
/// reported. A forwarding decorator shares the registrations of the
/// view-model it wraps (R3.8), so a name that either registers counts.
pub(super) fn note_helper_call(state: &VmState, name: &str) {
    let owner = &state.owner;
    if !development_diagnostics_for(Some(&**owner)) {
        return;
    }
    let registered = lock(&state.registry).names.contains_key(name);
    if registered {
        report_once(owner, Kind::HandWritten, name, || {
            format!(
                "{}.{name}: hand-written notify_property_changed of a registered name; delete it",
                owner.class
            )
        });
    }
}

// ── R19.6 Reactive errors in predicates ──────────────────────────────────────

/// `error` made the predicate of a helper command of `owner` read as false
/// (R16.7, R16.8).
pub(super) fn note_predicate_failure(owner: &Arc<NodeOwner>, error: &ReactiveError) {
    let kind = match error {
        ReactiveError::Write(_) => "ReactiveWrite",
        ReactiveError::Cycle(_) => "ReactiveCycle",
        ReactiveError::Overflow(_) | ReactiveError::Panic(_) => return,
    };
    report_once(owner, Kind::Predicate, kind, || {
        format!(
            "{}: a command predicate raised {kind} ({error}); it reads as false",
            owner.class
        )
    });
}

// ── R19.7 Writes to a view-model that is not activated ───────────────────────

/// A write of a node of `owner`, whose switch is on, was accepted. When the
/// view-model has registered computeds and is not activated, the later task
/// checks it again: a construct before that task runs activates it in time.
pub(super) fn note_write(owner: &Arc<NodeOwner>) {
    let computeds = owner.core.unannounced();
    let Some(first) = computeds.first() else {
        return;
    };
    let mut state = lock(&STATE);
    if state.is_reported(Kind::Inactive, owner.class, "") {
        return;
    }
    state
        .waiting
        .inactive
        .entry(first.index)
        .or_insert_with(|| Arc::downgrade(owner));
    schedule(state);
}

fn check_activation(owner: &Arc<NodeOwner>) {
    let computeds = owner.core.unannounced();
    if computeds.is_empty() {
        return;
    }
    report_once(owner, Kind::Inactive, "", || {
        let names: Vec<&str> = computeds.iter().map(|node| &*node.name).collect();
        format!(
            "{}: registered state changed while the view-model was not activated, so its \
             computeds ({}) were not announced; construct, bind, own or contain it, or call \
             activate()",
            owner.class,
            names.join(", ")
        )
    });
}

// ── R19.8 Equal keys ─────────────────────────────────────────────────────────

/// A keyed driver of `owner` loads only because its custom equality finds
/// `key` and `started`, the key of its last load, different. Keys that are
/// equal by `PartialEq`, which runs in a probe frame, are reported.
pub(super) fn note_equal_key<K: NodeValue>(owner: &Arc<NodeOwner>, started: &Value, key: &Value) {
    if !development_diagnostics_for(Some(&**owner)) {
        return;
    }
    let reported = lock(&STATE).is_reported(Kind::EqualKey, owner.class, "");
    let equality = Equality::partial_eq::<K>();
    if reported || probe(|| call_equality(&equality, started, key).unwrap_or(false)) != Some(true) {
        return;
    }
    report_once(owner, Kind::EqualKey, "", || {
        format!(
            "{}: a keyed resource reloaded with a key that is structurally equal to the key of \
             its last load, because its equals reported a difference; pass an equality that \
             compares the nested values, or a primitive key",
            owner.class
        )
    });
}

// ── R19.9 Late state ─────────────────────────────────────────────────────────

/// State `name` was registered on the activated view-model of `owner` (R3.13).
pub(super) fn note_late_state(owner: &Arc<NodeOwner>, name: &str) {
    report_once(owner, Kind::LateState, "", || {
        format!(
            "{}: state {name} registered after activation; readers in other view-models that read \
             it before are not refreshed. Register state in the constructor",
            owner.class
        )
    });
}

// ── The probe frame (R19.1) ──────────────────────────────────────────────────

/// What a probe frame keeps instead of changing the graph and the tree. The
/// later task may run on another thread than the view-models, so what a probe
/// finds out of date never becomes visible outside it.
#[derive(Default)]
pub(super) struct Probe {
    /// The values of the nodes that were not up to date, by index: each that a
    /// read outside a probe would memoize is evaluated once.
    values: BTreeMap<u64, Value>,
    /// The nodes whose functions run now, and whether a read closed a cycle
    /// through them (R16.8).
    evaluating: BTreeMap<u64, bool>,
    /// What library objects keep here instead of changing: the children that
    /// a hierarchical node makes for the probe, and their parent links.
    kept: BTreeMap<(usize, TypeId), Box<dyn Any>>,
}

fn with_probe<R>(f: impl FnOnce(&mut Probe) -> R) -> Option<R> {
    with_local(|local| local.probe.as_deref_mut().map(f))
}

/// Whether this thread runs in a probe frame, for the library objects: with
/// native tracking off they ask nothing more than this constant.
pub(crate) fn is_probing() -> bool {
    native_tracking_enabled() && with_local(|local| local.probe.is_some())
}

/// Runs `body`, user code that a diagnostic calls, in a probe frame: an
/// evaluation frame of no node. A write inside it fails it, and its reads
/// install no edge; they are not recorded either, because the check that reads
/// the record, R19.2, has no Rust case. A read inside it is no consumer read,
/// and what `body` reads changes neither the graph nor the tree:
///
/// - a node that is not up to date is evaluated for the probe only
///   ([`read_in_probe`]);
/// - a command keeps its dependency set and makes no frame (`commands`);
/// - a hierarchical node with no children yet stays without (`probed`);
/// - a library property makes no native node.
///
/// Any other effect of `body` happens again, such as a value that it is the
/// first to build in a `OnceLock`. Returns `None` when `body` panicked or its
/// frame failed.
fn probe<R>(body: impl FnOnce() -> R) -> Option<R> {
    let outer = with_local(|local| local.probe.replace(Box::default()));
    let run = run_in_probe(RecordKind::Evaluation, body);
    let ended = with_local(|local| std::mem::replace(&mut local.probe, outer));
    // What an activation that `body` caused committed is the graph's.
    native::commit_deferred();
    // The user's values and nodes drop after the frame.
    drop(ended);
    match (run.result, run.failed) {
        (Ok(result), None) => Some(result),
        _ => None,
    }
}

/// Runs `f`, a function that the running probe reaches, in a record of `kind`:
/// its own frame, or a plain call (`Direct`), which reads as its caller does.
pub(super) fn run_in_probe<T>(kind: RecordKind, f: impl FnOnce() -> T) -> FrameRun<T> {
    let run = || with_record(kind, || catch_unwind(AssertUnwindSafe(f)));
    let (result, record) = if kind == RecordKind::Direct {
        run()
    } else {
        untracked(run)
    };
    FrameRun::new(result, record)
}

/// Runs what an activation evaluates outside the probe that causes it, until
/// the guard drops: it belongs to the graph.
pub(super) fn outside_probe() -> OutsideProbe {
    OutsideProbe(with_local(|local| local.probe.take()))
}

pub(super) struct OutsideProbe(Option<Box<Probe>>);

impl Drop for OutsideProbe {
    fn drop(&mut self) {
        let probe = self.0.take();
        with_local(|local| local.probe = probe);
    }
}

/// A read of the derived node `node` inside a probe; `None` outside one, and
/// for a released node, which a read does not evaluate (R17.1). A node that is
/// up to date gives its value. Any other one is evaluated for the probe: once
/// and in an own frame (`Evaluation`) where a read outside a probe would
/// memoize it, and at each read as a plain call of the caller's frame
/// (`Direct`, R3.10) where it would not.
pub(super) fn read_in_probe(
    node: &Arc<Node>,
    kind: RecordKind,
) -> Option<Result<Value, ReactiveError>> {
    enum Known {
        Value(Value),
        Cycle,
        Nothing,
    }
    with_probe(|_| ())?;
    if let Some(Memoized { value, .. }) = Memoized::of(node) {
        return Some(Ok(value));
    }
    let known = with_probe(|probe| {
        if let Some(value) = probe.values.get(&node.index) {
            return Known::Value(Arc::clone(value));
        }
        match probe.evaluating.get_mut(&node.index) {
            Some(cycle) => {
                *cycle = true;
                Known::Cycle
            }
            None => Known::Nothing,
        }
    });
    match known? {
        Known::Value(value) => Some(Ok(value)),
        Known::Cycle => Some(Err(cycle_of(node))),
        Known::Nothing => {
            let outcome = evaluate_in_probe(node, kind)?;
            if let (Ok(value), RecordKind::Evaluation) = (&outcome, kind) {
                with_probe(|probe| probe.values.insert(node.index, Arc::clone(value)));
            }
            Some(outcome)
        }
    }
}

/// Calls the function of `node` for the running probe, and commits nothing;
/// `None` for a released node.
fn evaluate_in_probe(node: &Arc<Node>, kind: RecordKind) -> Option<Result<Value, ReactiveError>> {
    let compute = node.compute()?;
    let previous = lock(&node.data).value.clone();
    with_probe(|probe| probe.evaluating.insert(node.index, false));
    let run = run_in_probe(kind, || compute(previous));
    let cycle = with_probe(|probe| probe.evaluating.remove(&node.index));
    Some(match cycle {
        // R16.8: a cycle cannot be hidden, also when the function caught it.
        Some(Some(true)) => Err(cycle_of(node)),
        _ => run.outcome(),
    })
}

/// What the running probe keeps under type `T` for the library object with
/// key `object`, instead of a change of the object; `None` outside a probe.
pub(crate) fn probed<T: Clone + 'static>(object: usize) -> Option<T> {
    if !native_tracking_enabled() {
        return None;
    }
    with_probe(|probe| {
        let kept = probe.kept.get(&(object, TypeId::of::<T>()))?;
        kept.downcast_ref::<T>().cloned()
    })?
}

/// Keeps `value` for the running probe, as [`probed`] returns it. A `value`
/// that a later object must not find under the same key keeps `object` alive.
pub(crate) fn keep_probed<T: 'static>(object: usize, value: T) {
    let key = (object, TypeId::of::<T>());
    let replaced = with_probe(|probe| probe.kept.insert(key, Box::new(value)));
    drop(replaced);
}

// ── explain (R19.4) ──────────────────────────────────────────────────────────

/// One node that the last evaluation of a computed read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExplainEntry {
    /// The name of the view-model that owns the node; empty for a node with no
    /// owner (a property of a library object that is not a view-model, or a
    /// command), or whose view-model is gone.
    pub(crate) owner: String,
    pub(crate) name: String,
}

/// The nodes that the last evaluation of the registered computed `name` of
/// `vm` read, in read order, without the invalidation node (R19.4,
/// informative). Empty for any other name, and for a computed that is not
/// activated. It evaluates and records nothing, and works with the
/// diagnostics off.
pub(crate) fn explain(vm: &impl VmClass, name: &str) -> Vec<ExplainEntry> {
    let node = vm
        .handle()
        .core
        .upgrade()
        .and_then(|core| core.with_reactive(|reactive| reactive.state.clone()))
        .and_then(|state| state.registered_node(name)?.1);
    let sources = node.map_or_else(Vec::new, |node| lock(&node.data).sources.clone());
    sources
        .iter()
        .filter(|source| source.kind != NodeKind::Invalidation)
        .map(|source| ExplainEntry {
            owner: source
                .owner
                .as_ref()
                .and_then(|owner| owner.core.name())
                .unwrap_or_default(),
            name: source.name.to_string(),
        })
        .collect()
}
