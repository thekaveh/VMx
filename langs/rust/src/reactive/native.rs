//! Native nodes and library operations (phase 3a, crate-private).
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R15.1 (native nodes), R15.2 (state first), R5.7 (library operations run
//! untracked and are refused inside evaluation frames), R5.8 (deliveries run
//! untracked), R9.5 and R9.8 (producer order at the view-model send paths),
//! and R16.7.
//!
//! A view-model's native nodes live in its registry (`VmState`), keyed by the
//! property name. A node is made at the first read of its property inside a
//! frame, and a commit at the publication point looks it up: a property that
//! no frame read costs one lookup. The nodes hold their dependents weakly
//! (R17.2).
//!
//! Every function here does nothing new while `native_tracking_enabled()` is
//! false: an operation runs its body directly, a getter records nothing and a
//! publication only delivers.
//!
//! Locks: a commit takes the core lock, the registry lock, the graph lock and
//! node locks, one after another, and runs no user code, so it may run under a
//! library lock (the hub lock of a status publication, a container's gate).
//! A flush, a settle and a drain run only at the edges of an operation, with
//! no VMx lock held.

use std::borrow::Cow;
use std::cell::RefCell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe, RefUnwindSafe, UnwindSafe};
use std::sync::Arc;

use super::{
    drain, flush_producer, graph, lock, mark_observers, native_tracking_enabled, note_commit,
    open_epoch, refuse_in_frame, report_stream_fed, settle, touch, vmx_error, with_local, Failure,
    Node, NodeOwner, ReactiveError, RecordKind, Untracked, Value,
};
use crate::component_core::{ComponentCore, WeakComponentCore};
use crate::{Dispatcher, VmxResult};

// ── Per-thread state ─────────────────────────────────────────────────────────

/// The library operations of one thread (R15.2).
struct Library {
    /// The open mutations and publications.
    operations: usize,
    /// The open publications: while one is open, the drain is held.
    holds: usize,
    /// A native commit waits for the settle of the outermost operation.
    pending: bool,
    /// A drain that a held publication deferred.
    deferred_drain: bool,
    /// Native commits made inside an evaluation frame: marked when the
    /// outermost evaluation returns.
    deferred: Vec<Arc<Node>>,
    /// The graph announcement that the drain delivers now: the view-model's
    /// identity and the name (R9.8).
    graph_emission: Option<(usize, Cow<'static, str>)>,
}

thread_local! {
    static LIBRARY: RefCell<Library> = const {
        RefCell::new(Library {
            operations: 0,
            holds: 0,
            pending: false,
            deferred_drain: false,
            deferred: Vec::new(),
            graph_emission: None,
        })
    };
}

fn with_library<R>(f: impl FnOnce(&mut Library) -> R) -> R {
    LIBRARY.with(|library| f(&mut library.borrow_mut()))
}

/// Whether an evaluation frame or an equality runs on this thread.
fn in_evaluation() -> bool {
    with_local(|local| {
        local
            .frames
            .iter()
            .any(|record| record.kind != RecordKind::Direct)
    })
}

/// Whether a frame records reads on this thread (R5.1).
fn is_tracking() -> bool {
    with_local(|local| local.tracker.is_some())
}

// ── Library operations (R5.7, R15.2) ─────────────────────────────────────────

/// The kind of a library operation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OperationKind {
    /// A lifecycle call: untracked (R5.7). Each status publication inside it
    /// settles its own commits, so each transition is one write (R15.2).
    Call,
    /// A library mutation: untracked, and one write of the native nodes that
    /// it commits, settled when the outermost operation returns (R15.2). A
    /// write that user code makes inside it settles at once, with the native
    /// commits made before it.
    Mutation,
    /// A library publication: a mutation that also holds the drain until the
    /// outermost publication returns, so the entries that its observers queue
    /// come after the library's own messages (R15.2).
    Publication,
}

/// Runs `body` as a library operation of `kind` on this thread. Call it
/// holding no VMx lock: the outermost operation settles and drains when it
/// returns, also when `body` panics, and then the panic resumes. An overflow
/// of that drain goes to the stream-fed route (R16.10). With the switch off it
/// runs `body` directly.
pub(crate) fn library_operation<R>(kind: OperationKind, body: impl FnOnce() -> R) -> R {
    if !native_tracking_enabled() {
        return body();
    }
    let untracked = Untracked::enter();
    if kind == OperationKind::Call {
        return body();
    }
    let holding = kind == OperationKind::Publication;
    with_library(|library| {
        library.operations += 1;
        if holding {
            library.holds += 1;
        }
    });
    let result = catch_unwind(AssertUnwindSafe(body));
    let (outermost, released) = with_library(|library| {
        library.operations -= 1;
        if holding {
            library.holds -= 1;
        }
        (library.operations == 0, library.holds == 0)
    });
    let finished = finish_operation(outermost, released);
    drop(untracked);
    match result {
        Ok(value) => {
            if let Err(error) = finished {
                report_stream_fed(Failure::Error(error));
            }
            value
        }
        Err(payload) => resume_unwind(payload),
    }
}

/// The end of an operation: the outermost one settles the native commits of
/// this thread, and the drain runs once no publication holds it. Inside a
/// change scope or an evaluation the scope or the frame decides (R7.1). Only
/// this thread's flags decide, so an operation that committed nothing touches
/// no graph state.
fn finish_operation(outermost: bool, released: bool) -> Result<(), ReactiveError> {
    if with_local(|local| local.change_depth > 0) || in_evaluation() {
        return Ok(());
    }
    let settles = outermost && with_library(|library| std::mem::take(&mut library.pending));
    if settles {
        settle();
    }
    let drains =
        released && (settles | with_library(|library| std::mem::take(&mut library.deferred_drain)));
    if drains {
        drain()
    } else {
        Ok(())
    }
}

/// True while a publication of this thread holds the drain; the drain that
/// asked is then deferred to the publication's end (R15.2).
pub(super) fn drain_held() -> bool {
    native_tracking_enabled()
        && with_library(|library| {
            let held = library.holds > 0;
            library.deferred_drain |= held;
            held
        })
}

/// A fallible library operation (R5.7, R16.7): inside an evaluation frame it
/// is refused before it changes anything, with the write error, which marks
/// the frame failed; otherwise `body` runs as a mutation.
pub(crate) fn mutation<R>(operation: &str, body: impl FnOnce() -> VmxResult<R>) -> VmxResult<R> {
    refuse_in_frame(operation).map_err(vmx_error)?;
    library_operation(OperationKind::Mutation, body)
}

/// An infallible library operation: refused inside an evaluation frame, it
/// returns `refused` and changes nothing (R16.7).
pub(crate) fn mutation_or<R>(operation: &str, refused: R, body: impl FnOnce() -> R) -> R {
    if refuse_in_frame(operation).is_err() {
        return refused;
    }
    library_operation(OperationKind::Mutation, body)
}

/// A lifecycle call (R5.7, R16.7): refused inside an evaluation frame with the
/// write error; otherwise `body` runs untracked.
pub(crate) fn lifecycle<R>(operation: &str, body: impl FnOnce() -> VmxResult<R>) -> VmxResult<R> {
    refuse_in_frame(operation).map_err(vmx_error)?;
    library_operation(OperationKind::Call, body)
}

/// The deliveries of a hub run untracked (R5.8): `None` with the switch off.
pub(crate) fn untracked_delivery() -> Option<Untracked> {
    native_tracking_enabled().then(Untracked::enter)
}

/// R16.7: a library publication inside an evaluation frame (a getter that
/// calls the helper) still delivers, commits nothing and reports the write
/// error on the stream-fed route.
pub(crate) fn report_publication_in_frame(sender: impl FnOnce() -> String) {
    if native_tracking_enabled() && in_evaluation() {
        report_stream_fed(Failure::Error(ReactiveError::Write(format!(
            "A library publication of {} inside an evaluation frame (a computed, a memo, a \
             command predicate, a reaction select or an equality) commits nothing",
            sender()
        ))));
    }
}

// ── Native nodes (R15.1) ─────────────────────────────────────────────────────

/// The native node `name` of the view-model of `core`, made at the first call.
/// `None` once the view-model's disposal started and it has no registry.
fn native_node<D: Dispatcher>(core: &ComponentCore<D>, name: &'static str) -> Option<Arc<Node>> {
    let state = super::vm_state(core)?;
    let mut registry = lock(&state.registry);
    let node = registry
        .natives
        .entry(name)
        .or_insert_with(|| super::Version::native(&state.owner, name));
    Some(Arc::clone(&node.node))
}

/// The existing native nodes `names` of the view-model of `core`.
fn native_nodes<D: Dispatcher>(core: &ComponentCore<D>, names: &[&'static str]) -> Vec<Arc<Node>> {
    let Some(state) = core.with_reactive(|reactive| reactive.state.clone()) else {
        return Vec::new();
    };
    let registry = lock(&state.registry);
    names
        .iter()
        .filter_map(|name| registry.natives.get(name))
        .map(|version| Arc::clone(&version.node))
        .collect()
}

/// The owner of the graph nodes of the view-model of `core`, when it has any.
fn owner_of<D: Dispatcher>(core: &ComponentCore<D>) -> Option<Arc<NodeOwner>> {
    core.with_reactive(|reactive| {
        reactive
            .state
            .as_ref()
            .map(|state| Arc::clone(&state.owner))
    })
}

/// Records a read of the native node `name` of the view-model of `core` in
/// the running frame (R15.1, R5.1). A read outside every frame costs no
/// lookup; a read of a view-model that published Disposed records nothing
/// (R5.6).
pub(crate) fn track_native<D: Dispatcher>(core: &ComponentCore<D>, name: &'static str) {
    if !native_tracking_enabled() || !is_tracking() {
        return;
    }
    if let Some(node) = native_node(core, name) {
        let _ = super::read_source(&node);
    }
}

/// Commits the native nodes `names` of the view-model of `core` that exist
/// (R15.2): see [`commit_nodes`].
pub(crate) fn commit_native<D: Dispatcher>(core: &ComponentCore<D>, names: &[&'static str]) {
    if native_tracking_enabled() {
        commit_nodes(native_nodes(core, names));
    }
}

/// Commits `nodes`: bumps each one and marks its dependents, running no user
/// code. The outermost library operation of this thread settles them (R15.2).
/// Inside an evaluation frame (a lazy children factory that a computed runs)
/// they are marked when the outermost evaluation returns.
fn commit_nodes(nodes: Vec<Arc<Node>>) {
    if nodes.is_empty() {
        return;
    }
    if in_evaluation() {
        with_library(|library| library.deferred.extend(nodes));
        return;
    }
    debug_assert!(
        with_library(|library| library.operations > 0),
        "a native commit outside a library operation"
    );
    mark(&nodes);
    with_library(|library| library.pending = true);
}

/// One commit of version nodes: each one changes, so its dependents are
/// marked (R6.3).
fn mark(nodes: &[Arc<Node>]) {
    open_epoch();
    for node in nodes {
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
}

/// Marks the native commits that evaluations of this thread deferred, once
/// the outermost evaluation returned: inside a settle they join it, otherwise
/// they are one write of their own (R15.2).
pub(super) fn commit_deferred() {
    if !native_tracking_enabled() || in_evaluation() {
        return;
    }
    let nodes = with_library(|library| std::mem::take(&mut library.deferred));
    if nodes.is_empty() {
        return;
    }
    if graph().settling {
        mark(&nodes);
        return;
    }
    library_operation(OperationKind::Mutation, || commit_nodes(nodes));
}

// ── Publications and producer order (R9.5, R9.8, R15.2) ──────────────────────

/// R9.8: delivers the queued announcements of the view-model of `core`, up to
/// and including its last one, before it sends outside the graph.
pub(crate) fn flush<D: Dispatcher>(core: &ComponentCore<D>) {
    if !native_tracking_enabled() {
        return;
    }
    if let Some(owner) = owner_of(core) {
        flush_producer(&owner);
    }
}

/// R9.5: whether the view-model of `core` has queued announcements, so that a
/// flush before Disposed runs observers.
pub(crate) fn has_queued_announcements<D: Dispatcher>(core: &ComponentCore<D>) -> bool {
    native_tracking_enabled()
        && owner_of(core)
            .is_some_and(|owner| graph().queued_announcements.contains_key(&owner.key()))
}

/// A library publication of the view-model of `core` (R9.8, R15.2), in this
/// order: the producer flush; the commit of the native nodes `names`; the
/// delivery with the drain held; the settle and the drain when the outermost
/// operation returns. Call it holding no VMx lock.
pub(crate) fn publication<D: Dispatcher, R>(
    core: &ComponentCore<D>,
    names: &[&'static str],
    deliver: impl FnOnce() -> R,
) -> R {
    if !native_tracking_enabled() {
        return deliver();
    }
    flush(core);
    library_operation(OperationKind::Publication, || {
        commit_native(core, names);
        deliver()
    })
}

/// Runs `announce` while the drain delivers the graph announcement of `name`
/// of the view-model `identity` (R9.8). The helper takes the mark, so a send
/// that an observer makes during the delivery is a direct send.
pub(super) fn as_graph_emission(identity: usize, name: Cow<'static, str>, announce: impl FnOnce()) {
    if !native_tracking_enabled() {
        return announce();
    }
    struct Restore(Option<(usize, Cow<'static, str>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let saved = self.0.take();
            with_library(|library| library.graph_emission = saved);
        }
    }
    let saved = with_library(|library| library.graph_emission.replace((identity, name)));
    let _restore = Restore(saved);
    announce();
}

/// True when the drain is delivering the graph announcement of `name` of the
/// view-model `identity` now: that is no send outside the graph, so it
/// flushes nothing (R9.8). The mark is taken.
pub(crate) fn take_graph_emission(identity: usize, name: &str) -> bool {
    native_tracking_enabled()
        && with_library(|library| match &library.graph_emission {
            Some((emitter, emitted)) if *emitter == identity && emitted == name => {
                library.graph_emission = None;
                true
            }
            _ => false,
        })
}

// ── Container lists (R15.1, R15.2) ───────────────────────────────────────────

/// The view-model that owns a container's list: the list's delivery is its
/// publication, which flushes the owner and commits its membership node
/// before the granular events (R9.8, R15.2).
///
/// It is unwind-safe, so the public list types keep their auto traits when
/// the list's owner field is no longer limited to the unit tests (#2168).
pub(crate) trait ListOwner: Send + Sync + UnwindSafe + RefUnwindSafe {
    /// Runs `deliver` as a publication of the owner's membership.
    fn publish_membership(&self, deliver: &mut dyn FnMut());

    /// Commits the owner's membership node for a change that an open batch
    /// holds back: it is marked now, and settles with the batch.
    fn commit_membership(&self);
}

impl<D: Dispatcher> ListOwner for WeakComponentCore<D> {
    fn publish_membership(&self, deliver: &mut dyn FnMut()) {
        match self.upgrade() {
            Some(core) => publication(&core, &[MEMBERSHIP], deliver),
            None => deliver(),
        }
    }

    fn commit_membership(&self) {
        if let Some(core) = self.upgrade() {
            commit_native(&core, &[MEMBERSHIP]);
        }
    }
}

/// The native node of a container's children: `items`, `get`, `len` and
/// `is_empty` read it.
pub(crate) const MEMBERSHIP: &str = "items";

/// The owner of the list of the container whose core is `core`; `None` with
/// the switch off, so a list costs nothing then.
pub(crate) fn list_owner<D: Dispatcher>(core: &ComponentCore<D>) -> Option<Arc<dyn ListOwner>> {
    native_tracking_enabled().then(|| Arc::new(core.downgrade()) as Arc<dyn ListOwner>)
}
