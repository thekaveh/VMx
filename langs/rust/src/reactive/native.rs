//! Native nodes, library operations and `read()` (phases 3a and 3b,
//! crate-private).
//!
//! Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3:
//! R15.1 (native nodes), R15.2 (state first), R5.7 (library operations run
//! untracked and are refused inside evaluation frames), R5.8 (deliveries run
//! untracked), R9.5 and R9.8 (producer order at the view-model send paths
//! and, by the sender's id, at the sends of the other library classes),
//! R10.5, R15.3 and R15.4 (`read()` and announcement nodes), and R16.7.
//!
//! A view-model's native nodes live in its registry (`VmState`), keyed by the
//! property name; a library object that is not a view-model keeps its own
//! table (`Natives`). A node is made at the first read of its property inside
//! a frame, and a commit at the publication point looks it up: a property
//! that no frame read costs one lookup. The nodes hold their dependents
//! weakly (R17.2).
//!
//! Every function here does nothing new while `native_tracking_enabled()` is
//! false: an operation runs its body directly, a getter records nothing and a
//! publication only delivers.
//!
//! Locks: a commit takes the core lock, the registry lock, the graph lock and
//! node locks, one after another, and runs no user code, so it may run under a
//! library lock (the hub lock of a status publication, a container's gate).
//! A flush, a settle and a drain run only at the edges of an operation, with
//! no VMx lock held, on the thread that holds the drain gate (R18.8).

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe, RefUnwindSafe, UnwindSafe};
use std::sync::{Arc, Mutex, Weak};

use super::{
    commit_node, diagnostics, drain, flush_producer, gate, graph, lock, native_tracking_enabled,
    refuse_in_frame, report_stream_fed, settle, vmx_error, with_local, Failure, Gate, Node,
    NodeOwner, ReactiveError, RecordKind, Request, Untracked, Version,
};
use crate::component_core::{ComponentCore, WeakComponentCore};
use crate::{Dispatcher, VmxError, VmxResult};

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
    static LIBRARY: RefCell<Library> = const { RefCell::new(Library::NEW) };
}

impl Library {
    const NEW: Self = Self {
        operations: 0,
        holds: 0,
        pending: false,
        deferred_drain: false,
        deferred: Vec::new(),
        graph_emission: None,
    };
}

/// The library operations of this thread, taken while it delivers what other
/// threads left to it (`gate`).
pub(super) struct Operations(Library);

pub(super) fn clear_operations() -> Operations {
    Operations(with_library(|library| {
        std::mem::replace(library, Library::NEW)
    }))
}

pub(super) fn restore_operations(operations: Operations) {
    let cleared = with_library(|library| std::mem::replace(library, operations.0));
    drop(cleared);
}

/// Whether a library operation of this thread takes the drain gate, so that it
/// waits while another thread holds it (R18.8). In the unit tests, where
/// native tracking is on for every test, only a thread that a reactive test
/// marked does: the other tests run at the same time in the same process, and
/// several block inside an observer. #2168 removes the mark with the switch.
fn library_gate() -> bool {
    native_tracking_enabled() && with_local(|local| local.gated)
}

fn with_library<R>(f: impl FnOnce(&mut Library) -> R) -> R {
    LIBRARY.with(|library| f(&mut library.borrow_mut()))
}

/// Whether an evaluation frame or an equality runs on this thread.
pub(super) fn in_evaluation() -> bool {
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
///
/// A mutation and a publication hold the drain gate as a write does, so they
/// wait while another thread has it (R18.8). After a refused wait the
/// operation leaves its settle to the holder (R18.2).
pub(crate) fn library_operation<R>(kind: OperationKind, body: impl FnOnce() -> R) -> R {
    library_operation_with(kind, native_tracking_enabled(), body)
}

/// [`library_operation`] with the switch `tracking`.
pub(super) fn library_operation_with<R>(
    kind: OperationKind,
    tracking: bool,
    body: impl FnOnce() -> R,
) -> R {
    if !tracking {
        return body();
    }
    let untracked = Untracked::enter();
    if kind == OperationKind::Call {
        return body();
    }
    let gate = library_gate().then(Gate::enter);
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
    drop(gate);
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
    let drains =
        released && (settles | with_library(|library| std::mem::take(&mut library.deferred_drain)));
    if !settles && !drains {
        return Ok(());
    }
    let gate = Gate::enter();
    if !gate.is_held() {
        // The commits settle on the holder, once the refused call ended.
        with_local(|local| local.ungated_commits = true);
        return Ok(());
    }
    if settles {
        settle();
    }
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

/// True while a publication of this thread holds the drain (R15.2), without
/// deferring a drain: a reaction's start then only appends its entries
/// (R12.9).
pub(super) fn is_held() -> bool {
    native_tracking_enabled() && with_library(|library| library.holds > 0)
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
        .or_insert_with(|| super::Version::native(Some(&state.owner), name));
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

/// Commits the native nodes `names` of the view-model of `core` that exist,
/// where a container's commit step stores the status that a later publication
/// of this thread announces (R15.2). It only marks dependents, so it may run
/// under the container's gate; the next operation of this thread that ends
/// outermost, the publication at the latest, settles them.
pub(crate) fn commit_ahead<D: Dispatcher>(core: &ComponentCore<D>, names: &[&'static str]) {
    if !native_tracking_enabled() {
        return;
    }
    let nodes = native_nodes(core, names);
    if !nodes.is_empty() {
        mark(&nodes);
        with_library(|library| library.pending = true);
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
    for node in nodes {
        commit_node(node, None, None);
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
    if gate::is_held() && graph().settling {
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
        flush_owner(&owner);
    }
}

/// Delivers the queued announcements of `owner` on the thread that holds the
/// gate. After a refused wait they stay queued, and the send goes behind them
/// ([`send_in_order`]).
fn flush_owner(owner: &Arc<NodeOwner>) {
    if !graph().queued_announcements.contains_key(&owner.key()) {
        return;
    }
    let gate = Gate::enter();
    if gate.is_held() {
        flush_producer(owner);
    }
}

/// Runs `send`, a send of the view-model of `core` outside the graph, after
/// its queued announcements (R9.8, R18.8). A thread that does not hold the
/// gate waits for it as a write does. After a refused wait the send goes
/// behind the queued announcements, and this returns before it is made; with
/// none queued it is made at once. `send` makes the flush of its own path.
pub(crate) fn send_in_order<D: Dispatcher>(
    core: &ComponentCore<D>,
    send: impl FnOnce() + Send + 'static,
) {
    if !library_gate() {
        return send();
    }
    let Some(owner) = owner_of(core) else {
        return send();
    };
    let gate = Gate::enter();
    if gate.is_held() {
        return send();
    }
    let key = owner.key();
    // The owner lives until the send is made, so its key names no other one.
    let request = Request::work(move || {
        send();
        drop(owner);
        graph().end_send(key);
    });
    let queued = graph().enqueue_send(key, &request);
    if !queued {
        request.run();
    }
}

/// Whether [`send_in_order`] queues a send of the view-model of `core` by this
/// thread now: the wait for the gate is refused, and something comes before
/// the send (R18.8).
pub(crate) fn defers_send<D: Dispatcher>(core: &ComponentCore<D>) -> bool {
    if !library_gate() {
        return false;
    }
    let Some(owner) = owner_of(core) else {
        return false;
    };
    let gate = Gate::enter();
    !gate.is_held() && graph().precedes_send(owner.key())
}

/// Before the helper of the view-model of `core` sends `name` by a call that
/// the graph did not make: the report of a registered name (R19.3), then the
/// producer flush (R9.8).
pub(crate) fn before_helper_call<D: Dispatcher>(core: &ComponentCore<D>, name: &str) {
    if !native_tracking_enabled() {
        return;
    }
    if let Some(state) = core.with_reactive(|reactive| reactive.state.clone()) {
        diagnostics::note_helper_call(&state, name);
        flush_owner(&state.owner);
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
/// operation returns. Call it holding no VMx lock. After a refused wait for
/// the gate (R18.8) the commit and the delivery are made at once: `deliver`
/// borrows from its caller, so it cannot go behind the queued announcements.
/// The helper sends that it makes do, and a caller whose message is a send of
/// its own passes the publication to [`send_in_order`].
pub(crate) fn publication<D: Dispatcher, R>(
    core: &ComponentCore<D>,
    names: &[&'static str],
    deliver: impl FnOnce() -> R,
) -> R {
    if !native_tracking_enabled() {
        return deliver();
    }
    let _gate = library_gate().then(Gate::enter);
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

// ── Library objects that are not view-models (R15.1, phase 3b) ───────────────

/// The native nodes of one library object that is not a view-model (R15.1),
/// keyed by the property name and shared by the object's clones. A node is
/// made at the first read of its property inside a frame and holds its
/// dependents weakly (R17.2). The object releases the table at its disposal,
/// or drops it with its last clone.
#[derive(Clone, Default)]
pub(crate) struct Natives {
    /// Limited to the unit tests, where native tracking can be on, so that
    /// an object does not grow with it off; #2168 removes the gate with the
    /// switch.
    #[cfg(test)]
    table: Arc<Mutex<NativeTable>>,
}

#[derive(Default)]
struct NativeTable {
    nodes: BTreeMap<&'static str, Version>,
    /// Set at the object's disposal: from then on a read records nothing.
    released: bool,
}

impl Natives {
    fn table(&self) -> Option<&Mutex<NativeTable>> {
        #[cfg(test)]
        return Some(&self.table);
        #[cfg(not(test))]
        None
    }

    /// The node `name`, made at the first call; `None` once released.
    fn node(&self, name: &'static str) -> Option<Arc<Node>> {
        let mut table = lock(self.table()?);
        if table.released {
            return None;
        }
        let version = table
            .nodes
            .entry(name)
            .or_insert_with(|| Version::native(None, name));
        Some(Arc::clone(&version.node))
    }

    /// Records a read of the native node `name` in the running frame (R15.1,
    /// R5.1). A read outside every frame costs no lookup.
    pub(crate) fn track(&self, name: &'static str) {
        if !native_tracking_enabled() || !is_tracking() {
            return;
        }
        if let Some(node) = self.node(name) {
            let _ = super::read_source(&node);
        }
    }

    /// Commits the nodes `names` that exist (R15.2), as `commit_native` does
    /// for a view-model: call it inside a library operation.
    pub(crate) fn commit(&self, names: &[&'static str]) {
        if !native_tracking_enabled() {
            return;
        }
        let Some(table) = self.table() else {
            return;
        };
        let nodes = {
            let table = lock(table);
            names
                .iter()
                .filter_map(|name| table.nodes.get(name))
                .map(|version| Arc::clone(&version.node))
                .collect()
        };
        commit_nodes(nodes);
    }

    /// A library publication of the object (R15.2): commits `names`, then
    /// runs `deliver` with the drain held; the outermost operation settles
    /// and drains. Call it holding no VMx lock.
    pub(crate) fn publish<R>(&self, names: &[&'static str], deliver: impl FnOnce() -> R) -> R {
        if !native_tracking_enabled() {
            return deliver();
        }
        library_operation(OperationKind::Publication, || {
            self.commit(names);
            deliver()
        })
    }

    /// Whether the table holds the node `name`: a frame read it.
    pub(crate) fn has(&self, name: &'static str) -> bool {
        native_tracking_enabled()
            && self
                .table()
                .is_some_and(|table| lock(table).nodes.contains_key(name))
    }

    /// Drops the nodes `names` from the table without releasing their edges:
    /// a consumer that read one keeps it until its next run, so a commit made
    /// just before still reaches it when it settles later, inside a change
    /// scope or after an evaluation (R10.9, R15.2).
    pub(crate) fn forget(&self, names: &[&'static str]) {
        if !native_tracking_enabled() {
            return;
        }
        let Some(table) = self.table() else {
            return;
        };
        let forgotten: Vec<Version> = {
            let mut table = lock(table);
            names
                .iter()
                .filter_map(|name| table.nodes.remove(name))
                .collect()
        };
        drop(forgotten);
    }

    /// Whether the object's disposal released the table (tests only).
    #[cfg(test)]
    pub(crate) fn is_released(&self) -> bool {
        lock(&self.table).released
    }

    /// The release at the object's disposal (R15.1, R17.1): the nodes lose
    /// their edges, and a later read records nothing.
    pub(crate) fn release(&self) {
        if !native_tracking_enabled() {
            return;
        }
        let Some(table) = self.table() else {
            return;
        };
        let nodes = {
            let mut table = lock(table);
            table.released = true;
            std::mem::take(&mut table.nodes)
        };
        for version in nodes.values() {
            super::release_node(&version.node);
        }
    }

    /// `read` of `name` on the object of class `class`, whose native nodes
    /// are `names` (R15.3): the usage error when `name` is none of them.
    pub(crate) fn track_read(
        &self,
        class: &str,
        names: &[&'static str],
        name: &str,
    ) -> VmxResult<()> {
        let Some(native) = names.iter().find(|native| **native == name) else {
            return Err(VmxError::InvalidArgument(format!(
                "read(): {class} has no change stream for '{name}' (not a view-model)"
            )));
        };
        self.track(native);
        Ok(())
    }
}

// ── Producer order of library objects (R9.8) ─────────────────────────────────

/// The owners of the view-models with registrations or native nodes, by
/// view-model id, held weakly: a library object that sends with the id as
/// its sender finds the owner to flush (R9.8).
static OWNERS: Mutex<BTreeMap<usize, Weak<NodeOwner>>> = Mutex::new(BTreeMap::new());

pub(super) fn register_owner(id: usize, owner: &Arc<NodeOwner>) {
    let previous = lock(&OWNERS).insert(id, Arc::downgrade(owner));
    drop(previous);
}

pub(super) fn unregister_owner(id: usize, owner: &Arc<NodeOwner>) {
    let mut owners = lock(&OWNERS);
    if owners
        .get(&id)
        .is_some_and(|known| std::ptr::eq(known.as_ptr(), Arc::as_ptr(owner)))
    {
        owners.remove(&id);
    }
}

/// R9.8: before a library object sends a message whose sender is the
/// view-model `id`, that view-model's queued announcements are delivered. A
/// send of a view-model with nothing queued costs one lookup.
pub(crate) fn flush_sender(id: usize) {
    if !native_tracking_enabled() {
        return;
    }
    let owner = lock(&OWNERS).get(&id).and_then(Weak::upgrade);
    if let Some(owner) = owner {
        flush_owner(&owner);
    }
}

// ── read() and announcement nodes (R15.3, R15.4) ─────────────────────────────

/// A source that [`read`] takes (R15.3): a view-model, or a library object
/// with native nodes. A plain Rust value does not implement it, so the
/// compiler rejects `read` of a plain object: that is the Rust form of
/// R15.3's usage error. It must stay sealed, by a private supertrait, when
/// #2166 or #2168 makes `read` public.
pub(crate) trait ReadSource {
    /// Records, in the running frame, the node that `name` resolves to.
    ///
    /// Errors: the usage error for a library object that has no native node
    /// `name`.
    fn track_read(&self, name: &str) -> VmxResult<()>;
}

/// Returns `get()`, and inside a frame records a dependency on `name` of
/// `source` (R15.3, R15.4). The name resolves at every call: the node of a
/// registered state or computed of a view-model, whatever `get` reads; else
/// a native node of the source; else, for a view-model, the announcement
/// node of (source, name), which every emission of `name` that the source
/// makes on its VM-local surface outside an evaluation frame bumps. A
/// computed that is not activated yet is a plain call (R3.10), so only `get`
/// records its reads. A view-model that published Disposed records nothing
/// (R5.6). A forwarding decorator can change a property or pass it on, so a
/// read through one records its announcement node and what the layer below
/// gives, down to the first layer that registered the name.
///
/// Errors: the usage error for a library object that has no native node
/// `name`; `get` is then not called.
pub(crate) fn read<S: ReadSource + ?Sized, T>(
    source: &S,
    name: &str,
    get: impl FnOnce() -> T,
) -> VmxResult<T> {
    source.track_read(name)?;
    Ok(get())
}

/// `read` of `name` on the view-model of `core`, whose native nodes are
/// `natives`, or on the decorator of layer `layer` around it (R15.3).
pub(crate) fn track_vm_read<D: Dispatcher>(
    core: &ComponentCore<D>,
    natives: &[&'static str],
    layer: usize,
    name: &str,
) {
    if !native_tracking_enabled() || !is_tracking() {
        return;
    }
    // R5.6: once its disposal started, a view-model's names record nothing.
    let Some(state) = super::vm_state(core) else {
        return;
    };
    // A name that a layer above the source registered is not the source's:
    // the wrapped property of that name is another one.
    let registered = state.registered_node(name);
    for layer in (0..=layer).rev() {
        if let Some((_, node)) = registered.as_ref().filter(|(by, _)| *by == layer) {
            // A registered state or computed: that node, also when the getter
            // reads a copy of its value (R15.3, R15.4).
            if let Some(node) = node {
                super::track_registered(node);
            }
            return;
        }
        let native = natives.iter().find(|native| **native == name);
        if let (0, Some(native)) = (layer, native) {
            track_native(core, native);
        } else if let Some(node) = announcement_node(core, &state, layer, name) {
            let _ = super::read_source(&node);
        }
    }
}

/// The announcement node of (source, `name`), made at the first call; the
/// source is the view-model, or a decorator layer around it.
/// The first one registers the release of every announcement node of the
/// view-model when its VM-local stream completes (R15.3, R17.1); that
/// registration is no subscription, so it does not activate the view-model
/// (R4.2 b).
fn announcement_node<D: Dispatcher>(
    core: &ComponentCore<D>,
    state: &Arc<super::VmState>,
    layer: usize,
    name: &str,
) -> Option<Arc<Node>> {
    let (node, first) = {
        let mut registry = lock(&state.registry);
        let first = registry.announcements.is_empty();
        let nodes = registry.announcements.entry(layer).or_default();
        if let Some(version) = nodes.get(name) {
            return Some(Arc::clone(&version.node));
        }
        let version = Version::announcement(Some(&state.owner), name.to_owned());
        let node = Arc::clone(&version.node);
        nodes.insert(name.to_owned(), version);
        (node, first)
    };
    if first {
        let weak = Arc::downgrade(state);
        let release = core.on_local_completion(move || {
            if let Some(state) = weak.upgrade() {
                release_announcements(&state);
            }
        });
        let previous = lock(&state.registry).announcement_release.replace(release);
        drop(previous);
    }
    Some(node)
}

/// Releases the announcement nodes of a view-model whose VM-local stream
/// completed (R15.3, R17.1).
pub(super) fn release_announcements(state: &super::VmState) {
    let (nodes, release) = {
        let mut registry = lock(&state.registry);
        (
            std::mem::take(&mut registry.announcements),
            registry.announcement_release.take(),
        )
    };
    for version in nodes.values().flat_map(BTreeMap::values) {
        super::release_node(&version.node);
    }
    drop((nodes, release));
}

/// Commits the nodes that follow an emission of `name` on the VM-local
/// surface of the view-model of `core`, as one write of the publication that
/// makes it (R15.3): the announcement node of the source, when one exists.
/// `sender` is the layer that called the helper, or `None` for the graph's own
/// announcement, which bumps the node of the layer that registered `name` (§6
/// question 1). An emission of a decorator does not bump the node of the
/// view-model it wraps: a computed of the decorator over the wrapped property
/// of its name would otherwise evaluate itself again without end. A decorator
/// that sends a native name by hand changes what it shows, so that send
/// commits the native node. A publication inside an evaluation frame commits
/// nothing (R16.7), and a frame applies no write (R6.2), so a getter that
/// notifies cannot re-run its own readers.
pub(crate) fn commit_emission<D: Dispatcher>(
    core: &ComponentCore<D>,
    name: &str,
    sender: Option<usize>,
) {
    if !native_tracking_enabled() || in_evaluation() {
        return;
    }
    let Some(state) = core.with_reactive(|reactive| reactive.state.clone()) else {
        return;
    };
    let nodes = {
        let registry = lock(&state.registry);
        let layer = sender.unwrap_or_else(|| {
            let registered = registry.nodes.get(name);
            registered.map_or(0, |registered| registered.layer)
        });
        let announcement = registry
            .announcements
            .get(&layer)
            .and_then(|nodes| nodes.get(name));
        let native = sender
            .filter(|layer| *layer > 0)
            .and_then(|_| registry.natives.get(name));
        let nodes = announcement.into_iter().chain(native);
        nodes.map(|version| Arc::clone(&version.node)).collect()
    };
    commit_nodes(nodes);
}
