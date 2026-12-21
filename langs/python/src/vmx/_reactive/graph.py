"""The reactive graph core: nodes and versions, tracking frames, writes and settles, change scopes,
the drain queue and the producer flush (proposal R5 to R9, R16, R18.7, R19.11).

The graph knows nothing about view-models. An owner supplies its state through
:class:`NodeOwner`, a published node through its ``publish`` callback, and a
command or a reaction through :class:`Frame`.

Algorithm (informative): push-pull coloring with an equality cut-off. A write
commits, marks its direct dependents dirty and their transitive dependents
"check", and then settles: every marked node that is eager (an activated
published computed, or a node that a command or a reaction reads) is brought up
to date at most once, lowest height first. The changed set is computed against
a snapshot that each node takes the first time the epoch touches it, so a value
that changed and changed back inside one change scope is not a change. Every
node carries a version that grows whenever its value changes; a frame records
the version of each node it reads, the first read deciding, so a reaction can
tell whether a node changed after it read it (R9.2).

Frames and the open change scope are per thread (``threading.local``, R18.7).
The queue, the index counter and the per-owner counts are process-wide (R9.1).
This phase assumes one thread; #2163 adds the threading of the drain. No lock is
held while user code runs.
"""

from __future__ import annotations

import asyncio
import itertools
import logging
import operator
import threading
from abc import ABC, abstractmethod
from collections.abc import Callable, Iterable
from contextlib import AbstractContextManager
from dataclasses import dataclass
from types import TracebackType
from typing import Any, ClassVar, Literal, Protocol, TypeVar

from vmx._reactive.development import development_diagnostics_for
from vmx._reactive.equality import errors_equal
from vmx._reactive.errors import ReactiveCycleError, ReactiveOverflowError, ReactiveWriteError

T = TypeVar("T")

_logger = logging.getLogger(__name__)
#: The ``vmx_channel`` of the graph's stream-fed records (ADR-0279).
_CHANNEL = "ReactiveGraph"

#: The development bound: one entry processed this often in one drain (R9.6).
DRAIN_LIMIT = 10_000
#: Producer flushes deliver synchronously; this bounds their nesting (R9.8).
FLUSH_DEPTH_LIMIT = 32

GraphNodeKind = Literal["state", "signal", "computed", "memo", "announcement", "invalidation"]
#: The three kinds of drain entry (R9.1).
EntryKind = Literal["announce", "raise", "run"]
#: Commands are raised before reactions run (R6.6, R8.1).
FrameKind = Literal["command", "reaction"]
#: The equality of two values of one node. ``operator.eq`` is the default and runs directly (R6.10).
Equality = Callable[[Any, Any], bool]

_CLEAN = 0
_CHECK = 1
_DIRTY = 2


class NodeOwner(Protocol):
    """The owner of a node, a command or a reaction: a view-model's registered state (R3)."""

    @property
    def label(self) -> str:
        """``<Class>(<vm name>)``, which names the owner's entries (R9.6)."""
        ...

    @property
    def disposing(self) -> bool:
        """True once Disposed is published: writes are ignored, entries dropped (R6.2, R9.5)."""
        ...

    @property
    def development_diagnostics(self) -> bool:
        """The owner's development switch: the switch of its hub (R19.11)."""
        ...


_index_counter = itertools.count(1)


def next_index() -> int:
    """One process-wide creation-order counter for nodes, commands and reactions (R3.5)."""
    return next(_index_counter)


@dataclass(frozen=True, eq=False)
class QueueEntry:
    """One entry of the drain queue (R9.1)."""

    kind: EntryKind
    #: The entry is dropped once this owner has published Disposed (R9.2, R9.5).
    owner: NodeOwner | None
    #: Names the entry in the overflow diagnostic (R9.6).
    key: str
    #: The bound counts repetitions by this object (R9.6): the node of an announcement,
    #: the frame of a raise or a run.
    identity: object
    #: The delivery.
    run: Callable[[], object]


class ReactiveNode:
    """A source or derived value with an equality and a version (proposal §2)."""

    __slots__ = (
        "cmp_a",
        "cmp_b",
        "cmp_epoch",
        "cmp_equal",
        "equals",
        "error",
        "error_traceback",
        "height",
        "index",
        "kind",
        "name",
        "observers",
        "owner",
        "publish",
        "snap_epoch",
        "snap_error",
        "snap_evaluated",
        "snap_value",
        "snap_version",
        "value",
        "version",
    )

    def __init__(
        self,
        kind: GraphNodeKind,
        owner: NodeOwner | None,
        name: str,
        value: Any,
        equals: Equality = operator.eq,
    ) -> None:
        self.kind = kind
        self.owner = owner
        self.name = name
        self.equals = equals
        self.index = next_index()
        #: The derived nodes and frames that read the node, as an ordered set (R5.1).
        self.observers: dict[Consumer, None] = {}
        #: 0 for a source; one more than the highest dependency for a derived node (R6.8).
        self.height = 0
        self.value = value
        #: The error of a derived node in error state (R16.1); None otherwise.
        self.error: BaseException | None = None
        #: The traceback of :attr:`error` when it was caught: each rethrow starts from it, so
        #: repeated reads do not grow the traceback.
        self.error_traceback: TracebackType | None = None
        #: Grows by one whenever the value or the error state changes (R6.3, R9.2).
        self.version = 0
        #: Announces the node; set for published nodes (state and computed) only (R8.3).
        self.publish: Callable[[], object] | None = None
        # The settled outcome of the open epoch (R6.5), released when its settle ends.
        self.snap_epoch = 0
        self.snap_version = 0
        self.snap_value: Any = None
        self.snap_error: BaseException | None = None
        self.snap_evaluated = False
        # The last comparison made in the open epoch, reused by the changed-set check, so a
        # write calls an equality at most once for one pair of values (R6.5).
        self.cmp_epoch = 0
        self.cmp_a: Any = None
        self.cmp_b: Any = None
        self.cmp_equal = False


class DerivedNode(ReactiveNode):
    """A computed or a memo: a node that is also a consumer of the nodes it reads."""

    __slots__ = (
        "color",
        "compute",
        "cycle",
        "eager_published",
        "error_settle",
        "evaluated",
        "evaluating",
        "frame_observers",
        "sources",
    )

    def __init__(
        self,
        kind: Literal["computed", "memo"],
        owner: NodeOwner | None,
        name: str,
        compute: Callable[[Any], Any],
        equals: Equality = operator.eq,
    ) -> None:
        super().__init__(kind, owner, name, None, equals)
        #: Receives the previous value (None before the first evaluation, R3.11).
        self.compute = compute
        #: The nodes that the last evaluation read, in read order (R5.2).
        self.sources: list[ReactiveNode] = []
        self.color = _DIRTY
        #: True once the node has an outcome, a value or an error (R6.5, R16.2).
        self.evaluated = False
        #: True while the function runs: a read of the node then closes a cycle (R16.8).
        self.evaluating = False
        #: The settle that last failed the node: evaluated again at most once per settle (R3.9).
        self.error_settle = 0
        #: A cycle closed through the node during its evaluation, which fails with it (R16.8).
        self.cycle: ReactiveCycleError | None = None
        #: A published computed of an activated view-model (R6.4 i).
        self.eager_published = False
        #: The number of command and reaction frames that read the node (R6.4 ii, iii).
        self.frame_observers = 0


class Frame(ABC):
    """The frame of a command predicate or of a reaction, which a settle can affect (R6.6)."""

    frame_kind: ClassVar[FrameKind]

    def __init__(self) -> None:
        #: The nodes that the last run read, in read order (R5.2).
        self.sources: list[ReactiveNode] = []
        #: The version of each source when the frame first read it, parallel to ``sources`` (R9.2).
        self.source_versions: list[int] = []
        #: The process-wide creation order (R3.5): affected frames are queued by it (R6.6).
        self.index = next_index()

    @abstractmethod
    def affected(self) -> QueueEntry | None:
        """A settle changed a node that the frame read: the entry to queue, or None (R6.6 b, c)."""

    def changed_since_read(self) -> bool:
        """True when a node that the frame read changed after the frame read it (R9.2)."""
        return any(
            source.version != version
            for source, version in zip(self.sources, self.source_versions, strict=True)
        )


class ReactionFrame(Frame):
    """A frame whose user code runs as a run entry of the drain (R6.6 c, R9.2).

    The graph level of an effect or a reaction: a settle that changes a node that
    the frame read marks it dirty and queues one run entry. Phase 1 scaffolding:
    the start and the failure routes of a reaction (R12.9, R16.5, R16.6) are
    completed by #2149; until then a failing run reaches the writer by the drain
    rule (R16.10), and :meth:`start` only queues its run while a drain is active.
    """

    frame_kind: ClassVar[FrameKind] = "reaction"

    def __init__(self, owner: NodeOwner, kind: str) -> None:
        super().__init__()
        self.owner = owner
        #: The reaction kind in the run entry's name (R9.6): ``effect``, ``reaction``, ...
        self.kind = kind
        #: Set by a settle that changed a node the frame read; cleared before each run (R9.2).
        self.dirty = False

    @property
    def key(self) -> str:
        """``<Class>(<vm name>):<kind>#<index>``: the run entry's name (R9.6)."""
        return f"{self.owner.label}:{self.kind}#{self.index}"

    def affected(self) -> QueueEntry:
        self.dirty = True
        return self.run_entry()

    def run_entry(self) -> QueueEntry:
        """The run entry: skipped when the frame is no longer dirty (R9.2)."""
        return QueueEntry("run", self.owner, self.key, self, self.process)

    def start(self) -> None:
        """Start the frame: its first run is a drain entry bound to the frame's owner (R19.11)."""
        self.dirty = True
        run_as_drain_entry(self.run_entry())

    def process(self) -> None:
        """One run (R9.2): clear the dirty flag; stay dirty only if a node it read changed."""
        if not self.dirty:
            return
        self.dirty = False
        self.body()
        if self.dirty and not self.changed_since_read():
            self.dirty = False

    @abstractmethod
    def body(self) -> None:
        """The user code of one run. It reads and writes through the graph (R5, R6)."""


#: Something that reads nodes: a derived node, or the frame of a command or a reaction.
Consumer = DerivedNode | Frame


# ── Per-thread state (R18.7) ─────────────────────────────────────────────────


class _Tracker:
    """The reads of one run of a frame."""

    __slots__ = ("consumer", "recorded", "seen", "versions")

    def __init__(self, consumer: Consumer) -> None:
        self.consumer = consumer
        self.recorded: list[ReactiveNode] = []
        self.versions: list[int] = []
        self.seen: set[ReactiveNode] = set()


class _ThreadState(threading.local):
    """The running frame and the open change scope of one thread (R18.7)."""

    def __init__(self) -> None:
        self.tracker: _Tracker | None = None
        #: The number of evaluation frames open on this thread (R6.10, R16.7).
        self.evaluation_depth = 0
        #: The number of change scopes open on this thread (R7.1, R7.2).
        self.change_depth = 0
        #: The asyncio task that opened the outermost scope, or None outside a task (R7.4).
        self.scope_task: object | None = None


_local = _ThreadState()


# ── Process-wide state (R9.1) ────────────────────────────────────────────────


class _Epoch:
    """The nodes that one write, or one change scope, touches."""

    __slots__ = ("id", "touched")

    def __init__(self, epoch_id: int) -> None:
        self.id = epoch_id
        self.touched: list[ReactiveNode] = []


class _Repetition:
    """How often the active drain processed one entry (R9.6)."""

    __slots__ = ("count", "identity", "key")

    def __init__(self, key: str, identity: object) -> None:
        self.key = key
        # Held so that the identity's id() is not reused while the drain counts it.
        self.identity = identity
        self.count = 0


class _Graph:
    """The process-wide state of the graph and its drain."""

    __slots__ = (
        "drain_counts",
        "drain_overflow",
        "drain_owner",
        "draining",
        "epoch",
        "epoch_counter",
        "epoch_owner",
        "epoch_owner_set",
        "flush_depth",
        "head",
        "pending_derived",
        "queue",
        "queued_announcements",
        "settle_counter",
        "settling",
    )

    def __init__(self) -> None:
        self.epoch: _Epoch | None = None
        self.epoch_counter = 0
        self.settling = False
        self.settle_counter = 0
        self.pending_derived: set[DerivedNode] = set()
        #: The owner of the first node that the open epoch commits (R19.11).
        self.epoch_owner: NodeOwner | None = None
        self.epoch_owner_set = False
        #: The bound owner of the next drain, set by the settle that starts it (R19.11).
        self.drain_owner: NodeOwner | None = None
        self.queue: list[QueueEntry | None] = []
        self.head = 0
        self.draining = False
        #: Queued announcement entries per owner id, so that a send with nothing queued
        #: costs one lookup (R9.8). The queued entries keep each counted owner alive.
        self.queued_announcements: dict[int, int] = {}
        self.flush_depth = 0
        #: The repetitions of the active drain by entry identity; None while no drain
        #: runs or its bound is off (R9.6).
        self.drain_counts: dict[int, _Repetition] | None = None
        #: Set when a delivery of the active drain passed the bound; the drain raises it.
        self.drain_overflow: ReactiveOverflowError | None = None


_graph = _Graph()


# ── Tracking (R5) ────────────────────────────────────────────────────────────


def _link(node: ReactiveNode, consumer: Consumer) -> None:
    if consumer in node.observers:
        return
    node.observers[consumer] = None
    if isinstance(consumer, Frame) and isinstance(node, DerivedNode):
        node.frame_observers += 1


def _unlink(node: ReactiveNode, consumer: Consumer) -> None:
    if consumer not in node.observers:
        return
    del node.observers[consumer]
    if isinstance(consumer, Frame) and isinstance(node, DerivedNode):
        node.frame_observers -= 1


def track(node: ReactiveNode) -> None:
    """Record a read of *node* in the running frame and install the edge (R5.1).

    A node never depends on itself (R5.5). The first read decides the recorded
    version: a change after it makes the reading reaction run again (R9.2).
    """
    tracker = _local.tracker
    if tracker is None or tracker.consumer is node or node in tracker.seen:
        return
    tracker.seen.add(node)
    tracker.recorded.append(node)
    tracker.versions.append(node.version)
    _link(node, tracker.consumer)


def _commit_sources(tracker: _Tracker) -> None:
    """Replace the consumer's sources with the run's reads; drop the edges not renewed (R5.2)."""
    consumer = tracker.consumer
    for old in consumer.sources:
        if old not in tracker.seen:
            _unlink(old, consumer)
    consumer.sources = tracker.recorded
    if isinstance(consumer, Frame):
        consumer.source_versions = tracker.versions


def _update_height(node: DerivedNode) -> None:
    """One more than the highest current dependency, or 1 with none (R6.8)."""
    node.height = max((source.height for source in node.sources), default=0) + 1


def is_tracking() -> bool:
    """True inside a frame that records reads."""
    return _local.tracker is not None


def in_evaluation() -> bool:
    """True inside an evaluation frame: a write raises ``ReactiveWriteError`` there (R6.2)."""
    return _local.evaluation_depth > 0


def is_consumer_read() -> bool:
    """True for a read from outside the graph: no frame and no settle (R19.1 "consumer read").

    The development probe of #2159 adds its own depth to this check.
    """
    state = _local
    return state.tracker is None and state.evaluation_depth == 0 and not _graph.settling


def run_frame(consumer: Consumer, fn: Callable[[], T], *, evaluation: bool) -> T:
    """Run *fn* in the frame of *consumer*: its reads become the consumer's sources (R5.2).

    An evaluation frame must not write (R6.2, R16.7); every frame is one except an
    effect run.
    """
    tracker = _Tracker(consumer)
    state = _local
    previous = state.tracker
    state.tracker = tracker
    if evaluation:
        state.evaluation_depth += 1
    try:
        return fn()
    finally:
        state.tracker = previous
        if evaluation:
            state.evaluation_depth -= 1
        _commit_sources(tracker)
        if isinstance(consumer, DerivedNode):
            _update_height(consumer)


def untracked(fn: Callable[[], T]) -> T:
    """Run *fn* without recording its reads (R5.5). An evaluation frame stays one."""
    state = _local
    previous = state.tracker
    state.tracker = None
    try:
        return fn()
    finally:
        state.tracker = previous


def as_evaluation(fn: Callable[[], T]) -> T:
    """Run *fn* as an evaluation frame that records nothing (an activation, R4.1)."""
    state = _local
    state.evaluation_depth += 1
    try:
        return fn()
    finally:
        state.evaluation_depth -= 1


def assert_writable(what: str) -> None:
    """Raise ``ReactiveWriteError`` inside an evaluation frame, before any change (R6.2, R16.7)."""
    if _local.evaluation_depth > 0:
        raise ReactiveWriteError(
            f"{what} inside an evaluation frame (a computed, a memo, a command predicate, "
            "a reaction select or an equality) is not allowed"
        )


def _current_task() -> object | None:
    try:
        return asyncio.current_task()
    except RuntimeError:
        return None


def _assert_scope_task(what: str) -> None:
    """R7.4: while a scope is open, a write from another asyncio task is a usage error."""
    state = _local
    if state.change_depth > 0 and _current_task() is not state.scope_task:
        raise RuntimeError(
            f"{what} from another asyncio task while a change scope is open; "
            "a `with change():` block must not contain `await`"
        )


# ── Equalities (R6.10) ───────────────────────────────────────────────────────


def _report_stream_fed(error: BaseException, msg: str, *args: object) -> None:
    """The Python stream-fed route: ``logger.exception`` with a stable channel (ADR-0279)."""
    _logger.exception(msg, *args, exc_info=error, extra={"vmx_channel": _CHANNEL})


def compare_values(equals: Equality, a: Any, b: Any) -> bool:
    """Call a node's equality (R6.10).

    The default, ``operator.eq``, runs directly, so its error reaches the caller.
    A user ``__eq__`` still cannot write: a write would start a nested settle in
    the middle of a write or a settle (R6.2). Any other equality is user code and
    runs in its own context: untracked, so its reads are no dependency of the
    frame that caused the comparison; as an evaluation frame, so a write inside it
    raises ``ReactiveWriteError``; and an ``Exception`` counts as "not equal" and
    is logged once per call (R16.11).
    """
    state = _local
    if equals is operator.eq:
        state.evaluation_depth += 1
        try:
            return bool(a == b)
        finally:
            state.evaluation_depth -= 1
    previous = state.tracker
    state.tracker = None
    state.evaluation_depth += 1
    try:
        return bool(equals(a, b))
    except Exception as error:
        _report_stream_fed(error, "A reactive equality raised; it counts as not equal")
        return False
    finally:
        state.evaluation_depth -= 1
        state.tracker = previous


def _remember_comparison(node: ReactiveNode, a: Any, b: Any, equal: bool) -> None:
    epoch = _graph.epoch
    if epoch is None:
        return
    node.cmp_epoch = epoch.id
    node.cmp_a = a
    node.cmp_b = b
    node.cmp_equal = equal


def _compare_for_node(node: ReactiveNode, a: Any, b: Any) -> bool:
    """Compare two values of *node* and remember the pair for the changed-set check (R6.5)."""
    equal = compare_values(node.equals, a, b)
    _remember_comparison(node, a, b, equal)
    return equal


# ── Epochs, marking and evaluation (R6) ──────────────────────────────────────


def _open_epoch() -> None:
    graph = _graph
    if graph.epoch is None:
        graph.epoch_counter += 1
        graph.epoch = _Epoch(graph.epoch_counter)


def _note_commit(node: ReactiveNode) -> None:
    """The first node that an epoch commits names the bound owner of its drain (R19.11)."""
    graph = _graph
    if not graph.epoch_owner_set:
        graph.epoch_owner_set = True
        graph.epoch_owner = node.owner


def _snapshot(node: ReactiveNode, evaluated: bool) -> None:
    node.snap_version = node.version
    node.snap_value = node.value
    node.snap_error = node.error
    node.snap_evaluated = evaluated


def _touch(node: ReactiveNode) -> None:
    """Take the node's snapshot the first time the open epoch touches it (R6.5 "settled value")."""
    epoch = _graph.epoch
    if epoch is None or node.snap_epoch == epoch.id:
        return
    node.snap_epoch = epoch.id
    _snapshot(node, not isinstance(node, DerivedNode) or node.evaluated)
    epoch.touched.append(node)


def _rebase(node: ReactiveNode) -> None:
    """Make the current outcome the settled one: a baseline is no change (R4.1)."""
    epoch = _graph.epoch
    if epoch is None:
        return
    if node.snap_epoch != epoch.id:
        node.snap_epoch = epoch.id
        epoch.touched.append(node)
    _snapshot(node, True)


def _release_snapshot(node: ReactiveNode) -> None:
    """Drop the settled outcome and the remembered comparison when the settle ends (R6.5)."""
    node.snap_value = None
    node.snap_error = None
    node.cmp_a = None
    node.cmp_b = None


def _is_changed(node: ReactiveNode, epoch_id: int) -> bool:
    """R6.5: the node changed when its outcome differs from its settled outcome.

    A change from one error to a different error is a change (R16.2); the same
    error again is not.
    """
    if not node.snap_evaluated:
        return True
    if (node.error is None) != (node.snap_error is None):
        return True
    if node.error is not None:
        return not errors_equal(node.snap_error, node.error)
    if node.version == node.snap_version:
        return False
    if node.cmp_epoch == epoch_id and node.cmp_a is node.snap_value and node.cmp_b is node.value:
        return not node.cmp_equal
    return not compare_values(node.equals, node.snap_value, node.value)


def _propagate_check(node: DerivedNode) -> None:
    for observer in node.observers:
        if not isinstance(observer, DerivedNode):
            continue
        _graph.pending_derived.add(observer)
        if observer.color == _CLEAN:
            observer.color = _CHECK
            _propagate_check(observer)


def _mark_observers(node: ReactiveNode) -> None:
    """The node changed: its direct dependents become dirty, its transitive ones "check" (R6.3)."""
    for observer in node.observers:
        if not isinstance(observer, DerivedNode):
            continue
        _graph.pending_derived.add(observer)
        was_clean = observer.color == _CLEAN
        observer.color = _DIRTY
        if was_clean:
            _propagate_check(observer)


def _owner_disposing(node: ReactiveNode) -> bool:
    return node.owner is not None and node.owner.disposing


def _describe(node: ReactiveNode) -> str:
    """``<Class>(<vm name>).<name>``: the announcement's name in diagnostics (R9.6)."""
    return node.name if node.owner is None else f"{node.owner.label}.{node.name}"


def _evaluate(node: DerivedNode, report: bool) -> None:
    """Evaluate a derived node and commit its outcome (R3.9, R6.4, R16.1)."""
    _touch(node)
    had_value = node.evaluated
    had_error = node.error is not None
    previous = node.value
    failure: Exception | None = None
    next_value: Any = None
    node.cycle = None
    node.evaluating = True
    try:
        next_value = run_frame(node, lambda: node.compute(previous), evaluation=True)
    except Exception as error:
        failure = error
    finally:
        node.evaluating = False
    # R16.8: a cycle cannot be hidden. A function that caught the cycle error still fails with it.
    cycle = node.cycle
    node.cycle = None
    if failure is None:
        failure = cycle
    # Clean before the equality runs, with the previous value: an equality that reads the node,
    # or a node downstream of it, gets the previous value instead of evaluating it again (R6.10).
    node.color = _CLEAN
    if failure is not None:
        _fail(node, failure, had_error, report)
        return
    changed = not had_value or had_error
    if not changed:
        try:
            changed = not _compare_for_node(node, previous, next_value)
        except BaseException:
            # ``==`` runs directly and raised (R6.10): the node keeps its value and stays dirty,
            # so a later read evaluates it again.
            node.color = _DIRTY
            raise
    node.evaluated = True
    node.error = None
    node.error_traceback = None
    if changed:
        node.value = next_value
        node.version += 1
        _mark_observers(node)


def _fail(node: DerivedNode, error: Exception, had_error: bool, report: bool) -> None:
    """Commit an evaluation that failed with *error* (R16.1 to R16.3)."""
    graph = _graph
    node.error_settle = graph.settle_counter if graph.settling else 0
    # An error is an outcome, as a value is. Without this flag a node that only ever fails has
    # no settled outcome, so every settle would announce it again (R6.5, R16.2).
    node.evaluated = True
    previous = node.error
    node.error = error
    node.error_traceback = error.__traceback__
    if had_error and errors_equal(previous, error):
        return
    # R16.2, R16.3: a change into error state, or to a different error, is a change, reported
    # once by the settle that finds it. A direct read outside a settle raises to its reader.
    node.version += 1
    _mark_observers(node)
    if report and graph.settling:
        _report_stream_fed(error, "%s entered an error state", _describe(node))


def _cycle_error(node: DerivedNode) -> ReactiveCycleError:
    """The error of a read during the node's own evaluation, which fails with it (R16.8)."""
    error = ReactiveCycleError(f"{_describe(node)} was read during its own evaluation")
    if node.cycle is None:
        node.cycle = error
    return error


def _refresh(node: DerivedNode, for_read: bool) -> None:
    """Bring *node* up to date: verify "check" sources first, evaluate when dirty (R6.4, R3.9)."""
    if _owner_disposing(node):
        return
    if node.evaluating:
        raise _cycle_error(node)
    if node.color == _CHECK:
        for source in node.sources:
            if isinstance(source, DerivedNode):
                _refresh(source, False)
            if node.color != _CHECK:
                break
        if node.color == _CHECK:
            node.color = _CLEAN
    # A node in error state is evaluated again on every read, at most once per settle (R3.9).
    graph = _graph
    if (
        node.color == _CLEAN
        and for_read
        and node.error is not None
        and not (graph.settling and node.error_settle == graph.settle_counter)
    ):
        node.color = _DIRTY
    if node.color == _DIRTY:
        _evaluate(node, True)


def baseline(node: DerivedNode) -> None:
    """Evaluate an activated computed's baseline: no change and no report (R4.1, R16.3)."""
    if _owner_disposing(node):
        return
    # An earlier baseline of the same activation may have pulled this node already (R6.4).
    if not (node.evaluated and node.color == _CLEAN):
        node.color = _DIRTY
        _evaluate(node, False)
    _rebase(node)


def read_source(node: ReactiveNode) -> Any:
    """A tracked read of a source node: state, signal, announcement or invalidation (R5.1).

    A node of an owner that published Disposed records nothing (R5.6).
    """
    if not _owner_disposing(node):
        track(node)
    return node.value


def read_derived(node: DerivedNode, track_read: bool = True) -> Any:
    """A read of a derived node; ``track_read=False`` is ``peek`` (R5.4, R5.5).

    The node is brought up to date and the edge is recorded after the pull, so the
    frame records the version it read (R9.2). A node in error state raises its
    error (R16.1).
    """
    if _owner_disposing(node):
        # R5.6: the last outcome, and nothing recorded. A node that was never evaluated has
        # no last value: the read calls its function directly, without memoizing.
        if not node.evaluated:
            return _call_directly(node, track_read)
    elif node.evaluating:
        # R16.8: the reader that closes a cycle records its edge before the error, so every
        # node of the cycle recovers when the cycle opens.
        if track_read:
            track(node)
        raise _cycle_error(node)
    else:
        try:
            _refresh(node, True)
        finally:
            if track_read:
                track(node)
    error = node.error
    if error is not None:
        raise error.with_traceback(node.error_traceback)
    return node.value


def _call_directly(node: DerivedNode, track_read: bool) -> Any:
    """R5.6, R3.10: call the function of a never-evaluated node of a disposed owner.

    The call is no frame of its own: its reads belong to the reader's frame
    (none for a peek). A read of the node during the call closes a cycle (R16.8).
    """
    if node.evaluating:
        raise _cycle_error(node)
    result: Any = None
    failure: Exception | None = None
    node.cycle = None
    node.evaluating = True
    try:
        result = node.compute(None) if track_read else untracked(lambda: node.compute(None))
    except Exception as error:
        failure = error
    finally:
        node.evaluating = False
    cycle = node.cycle
    node.cycle = None
    if cycle is not None:
        raise cycle
    if failure is not None:
        raise failure
    return result


def is_memoized(node: DerivedNode) -> bool:
    """True when the node is clean and holds a memoized value (read by the R19.1 check)."""
    return node.evaluated and node.error is None and node.color == _CLEAN


# ── Writes and change scopes (R6, R7) ────────────────────────────────────────


def _commit(node: ReactiveNode, value: Any) -> None:
    """Store an accepted value: one more version, dependents marked (R6.3)."""
    _note_commit(node)
    _touch(node)
    node.value = value
    node.version += 1
    _mark_observers(node)


def write_sources(changes: Iterable[tuple[ReactiveNode, Any]]) -> bool:
    """One write of several source nodes (R6.1, R6.2). Return True when it is accepted.

    A value equal to the current one by the node's equality is skipped, and so
    is a node of an owner that published Disposed. A write that changes nothing
    is not accepted and settles nothing. An accepted write settles, and its
    entries are delivered before it returns unless a drain is active (R6.7).
    When ``==`` raises, the keys committed before it settle and drain, and then
    its error is raised, as a throwing change scope does (R7.3).
    """
    assert_writable("A write")
    _assert_scope_task("A write")
    accepted = False
    failure: BaseException | None = None
    try:
        for node, value in changes:
            if _owner_disposing(node):
                continue
            old = node.value
            # The equality runs before anything changes (R6.2), in its own context (R6.10).
            if compare_values(node.equals, old, value):
                continue
            if not accepted:
                _open_epoch()
                accepted = True
            _remember_comparison(node, old, value, False)
            _commit(node, value)
    except BaseException as error:
        failure = error
    if accepted:
        _after_commit(failure)
    elif failure is not None:
        raise failure
    return accepted


def bump_versions(nodes: Iterable[ReactiveNode]) -> None:
    """One write that bumps version nodes (``invalidate``), always accepted (R6.1, R6.2).

    The nodes of an owner that published Disposed are skipped.
    """
    assert_writable("An invalidation")
    _assert_scope_task("An invalidation")
    accepted = False
    failure: BaseException | None = None
    try:
        for node in nodes:
            if _owner_disposing(node):
                continue
            if not accepted:
                _open_epoch()
                accepted = True
            _commit(node, node.value + 1)
    except BaseException as error:
        failure = error
    if accepted:
        _after_commit(failure)
    elif failure is not None:
        raise failure


def _after_commit(failure: BaseException | None) -> None:
    """Settle and drain after an accepted write, unless a change scope is open (R6.4, R6.7, R7.1).

    A *failure* of the write itself is raised afterwards, as a raising scope body is (R7.3).
    """
    if _local.change_depth == 0:
        _settle_and_drain(failure)
    if failure is not None:
        raise failure


def _settle_and_drain(earlier: BaseException | None) -> None:
    """Settle the open epoch and drain; an *earlier* error wins over the drain's (R7.3, R16.10)."""
    try:
        _settle()
        drain()
    except BaseException:
        if earlier is None:
            raise


class _ChangeScope(AbstractContextManager[None]):
    __slots__ = ()

    def __enter__(self) -> None:
        assert_writable("change()")
        state = _local
        if state.change_depth == 0:
            state.scope_task = _current_task()
        else:
            _assert_scope_task("change()")
        state.change_depth += 1
        _open_epoch()

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        state = _local
        state.change_depth -= 1
        if state.change_depth > 0:
            return
        state.scope_task = None
        _settle_and_drain(exc)


def change() -> AbstractContextManager[None]:
    """One change (R7.1 to R7.4): ``with change(): ...``.

    Writes inside the block commit without settling, and a read inside it is
    fresh. The outermost scope settles and drains once when it exits, normally or
    by an exception; nested scopes flatten. A raising body keeps its writes, and
    its error takes precedence over the drain's (R7.3). The block must not
    contain ``await``: while it is open, a write from another asyncio task raises
    ``RuntimeError`` (R7.4). Inside an evaluation frame it raises
    ``ReactiveWriteError`` (R16.7).
    """
    return _ChangeScope()


def _is_eager(node: DerivedNode) -> bool:
    return not _owner_disposing(node) and (node.eager_published or node.frame_observers > 0)


def _height_then_index(node: ReactiveNode) -> tuple[int, int]:
    return (node.height, node.index)


def _settle() -> None:
    """Settle the open epoch and append its entries to the drain queue (R6.4 to R6.6).

    A directly run ``==`` that raises stops the settle (R6.10). The graph is then left with
    no open epoch or settle, nothing pending and nothing queued by it; the nodes
    the settle did not reach stay marked until a read evaluates them.
    """
    graph = _graph
    epoch = graph.epoch
    if epoch is None:
        return
    graph.drain_owner = graph.epoch_owner
    graph.epoch_owner = None
    graph.epoch_owner_set = False
    graph.settling = True
    graph.settle_counter += 1
    settled = False
    try:
        _refresh_eager_nodes()
        graph.settling = False
        graph.epoch = None
        changed = [node for node in epoch.touched if _is_changed(node, epoch.id)]
        for entry in _schedule(changed):
            enqueue(entry)
        settled = True
    finally:
        graph.settling = False
        graph.epoch = None
        for node in epoch.touched:
            _release_snapshot(node)
        if not settled:
            graph.pending_derived.clear()
            graph.drain_owner = None


def _refresh_eager_nodes() -> None:
    """Bring each marked eager node up to date, at most once, by height, then index (R6.4, R6.8)."""
    pending = _graph.pending_derived
    while pending:
        batch = sorted((node for node in pending if _is_eager(node)), key=_height_then_index)
        pending.clear()
        for node in batch:
            _refresh(node, False)


def _schedule(changed: list[ReactiveNode]) -> list[QueueEntry]:
    """The entries of one settle (R6.6, R8.1).

    (a) One announcement per changed published node, by height, then index;
    (b) command raises, then (c) reaction runs, each by index. The edges are
    installed at read time, so the observers of a changed node include a frame
    that is running now (an effect that wrote what it read).
    """
    entries: list[QueueEntry] = []
    for node in sorted(changed, key=_height_then_index):
        publish = node.publish
        if publish is not None and not _owner_disposing(node):
            entries.append(QueueEntry("announce", node.owner, _describe(node), node, publish))
    affected = {
        observer for node in changed for observer in node.observers if isinstance(observer, Frame)
    }
    frames = sorted(affected, key=lambda frame: frame.index)
    for kind in ("command", "reaction"):
        for frame in frames:
            if frame.frame_kind == kind:
                entry = frame.affected()
                if entry is not None:
                    entries.append(entry)
    return entries


# ── The drain (R9) ───────────────────────────────────────────────────────────


def enqueue(entry: QueueEntry) -> None:
    """Append an entry to the FIFO drain queue (R9.1)."""
    graph = _graph
    graph.queue.append(entry)
    if entry.kind == "announce" and entry.owner is not None:
        key = id(entry.owner)
        graph.queued_announcements[key] = graph.queued_announcements.get(key, 0) + 1


def _dequeued(entry: QueueEntry) -> None:
    """An entry left the queue: delivered, dropped or abandoned."""
    if entry.kind != "announce" or entry.owner is None:
        return
    counts = _graph.queued_announcements
    key = id(entry.owner)
    count = counts.get(key, 0) - 1
    if count > 0:
        counts[key] = count
    else:
        counts.pop(key, None)


def _overflow_message(repetitions: Iterable[_Repetition]) -> str:
    """The R9.6 message: the repeated entries, most repeated first, ten at most."""
    repeats = sorted(
        (repetition for repetition in repetitions if repetition.count > 1),
        key=lambda repetition: repetition.count,
        reverse=True,
    )[:10]
    return (
        f"Reactive drain processed one entry more than {DRAIN_LIMIT} times; cycle involving: "
        + ", ".join(f"{repetition.key} x{repetition.count}" for repetition in repeats)
    )


def _count_delivery(entry: QueueEntry) -> bool:
    """Count one delivery of the active drain (R9.6, R9.8). False when it passed the bound."""
    graph = _graph
    if graph.drain_overflow is not None:
        return False
    counts = graph.drain_counts
    if counts is None:
        return True
    repetition = counts.get(id(entry.identity))
    if repetition is None:
        repetition = _Repetition(entry.key, entry.identity)
        counts[id(entry.identity)] = repetition
    repetition.count += 1
    if repetition.count <= DRAIN_LIMIT:
        return True
    graph.drain_overflow = ReactiveOverflowError(_overflow_message(counts.values()))
    return False


def drain() -> None:
    """Run the queue in FIFO order until it is empty (R9.2).

    A write made while a drain is active only appends its entries and returns
    (R9.3), so delivery never recurses on the call stack. Entries run untracked
    (R5.8). An entry of an owner that published Disposed is dropped (R9.5).

    R16.10 for Python: a failing entry does not stop the drain. When the queue is
    empty, the first failure is raised from this call, as a hand-written setter's
    caller sees it. A ``BaseException`` that is no ``Exception``, such as
    ``KeyboardInterrupt``, abandons the rest of the queue at once.

    The drain's bound owner is the owner of the first node that its starting write
    committed (R19.11); a write made during the drain does not change it. When the
    bound is on and one entry is processed more than :data:`DRAIN_LIMIT` times, the
    rest of the queue is abandoned and ``ReactiveOverflowError`` is raised instead
    (R9.6).
    """
    graph = _graph
    bound = graph.drain_owner
    graph.drain_owner = None
    if graph.draining:
        return
    queue = graph.queue
    if graph.head >= len(queue):
        queue.clear()
        graph.head = 0
        return
    # R9.6: a cycle detector counts repetitions of one entry. One write that fans out to many
    # distinct entries is finite and never cut; an entry that keeps coming back is.
    counts: dict[int, _Repetition] | None = {} if development_diagnostics_for(bound) else None
    graph.draining = True
    graph.drain_counts = counts
    state = _local
    saved_tracker = state.tracker
    state.tracker = None
    first_failure: Exception | None = None
    overflow: ReactiveOverflowError | None = None
    try:
        while graph.head < len(queue):
            entry = queue[graph.head]
            queue[graph.head] = None
            graph.head += 1
            if entry is None:
                continue
            _dequeued(entry)
            if not _count_delivery(entry):
                break
            if entry.owner is not None and entry.owner.disposing:
                continue
            try:
                entry.run()
            except Exception as error:
                if first_failure is None:
                    first_failure = error
            # A producer flush inside the run passed the bound (R9.8).
            if graph.drain_overflow is not None:
                break
    finally:
        overflow = graph.drain_overflow
        graph.drain_counts = None
        graph.drain_overflow = None
        # An abandoned rest of the queue (the development overflow) leaves no pending count behind.
        for abandoned in queue[graph.head :]:
            if abandoned is not None:
                _dequeued(abandoned)
        queue.clear()
        graph.head = 0
        graph.draining = False
        state.tracker = saved_tracker
    if overflow is not None:
        raise overflow
    if first_failure is not None:
        raise first_failure


def run_as_drain_entry(entry: QueueEntry) -> None:
    """Queue *entry* and drain it with the entry's owner as the bound owner (R19.11).

    Phase 1 scaffolding for the start of a reaction: while a drain is active the
    entry is only queued. #2149 completes R12.9.
    """
    _graph.drain_owner = entry.owner
    enqueue(entry)
    drain()


def enqueue_and_drain(entries: Iterable[QueueEntry]) -> None:
    """Queue entries outside a settle (R13.2) and drain them unless a change scope is open.

    The first entry's owner is the bound owner of that drain (R19.11). Inside a
    scope, the scope's exit drains them under its own bound owner.
    """
    queued = list(entries)
    for entry in queued:
        enqueue(entry)
    if _local.change_depth == 0:
        _graph.drain_owner = queued[0].owner if queued else None
        drain()


def flush_producer(owner: NodeOwner) -> None:
    """Producer order (R9.8): deliver the queued announcements up to *owner*'s last one.

    Before *owner* sends a message outside the graph, the announcements queued
    before its last one are delivered in queue order. The end is found again after
    each delivery, so an announcement of *owner* that an observer queues during the
    flush also precedes the send. Command raises and reaction runs keep their
    places. With nothing of *owner* queued it costs one lookup.

    The deliveries run untracked (R5.8). Each counts toward the bound of the
    active drain; at the bound the entry stays queued and the drain raises the
    overflow (R9.6). A failing delivery is logged on the stream-fed route,
    because the flush runs inside the send of its owner, which is no caller of
    the delivery. Flushes nest at most :data:`FLUSH_DEPTH_LIMIT` deep; past that
    depth the entries keep their queue order for the drain.
    """
    graph = _graph
    key = id(owner)
    if key not in graph.queued_announcements or graph.flush_depth >= FLUSH_DEPTH_LIMIT:
        return
    state = _local
    saved_tracker = state.tracker
    state.tracker = None
    graph.flush_depth += 1
    try:
        # One entry at a time: a nested flush (a delivery that makes another send) sees the rest
        # in order.
        queue = graph.queue
        position = graph.head
        while position < len(queue) and key in graph.queued_announcements:
            entry = queue[position]
            position += 1
            if entry is None or entry.kind != "announce":
                continue
            if not _count_delivery(entry):
                break
            queue[position - 1] = None
            _dequeued(entry)
            if entry.owner is not None and entry.owner.disposing:
                continue
            try:
                entry.run()
            except Exception as error:
                _report_stream_fed(error, "A producer-flush delivery of %s raised", entry.key)
    finally:
        graph.flush_depth -= 1
        state.tracker = saved_tracker
