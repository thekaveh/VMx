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

Threads (R18): one thread holds the drain (``vmx._reactive.gate``) while it
writes, settles, delivers or stores an evaluation. A write, a change scope, a
library operation and a reaction start take it and wait for it. When that wait
is refused, :class:`_Refused` commits the writes at once and leaves one settle
request in the queue. A read takes the drain only when nobody holds it; otherwise
it returns a clean value, or evaluates the node for itself and stores nothing.
``gate.lock`` guards the values, colors and edges of the nodes and the queue. No
lock is held while user code runs.

Library operations (R5.7, R15.2, phase 3a): :class:`LibraryOperation` runs one
VMx library mutation or publication untracked. Native commits made inside it
(:func:`commit_native`) only mark; the outermost operation settles them once,
and a publication (``hold``) also holds the drain until it returns. Both depths
are per thread, like the frames; the queue they hold stays process-wide.
"""

from __future__ import annotations

import asyncio
import itertools
import logging
import operator
import threading
from abc import ABC, abstractmethod
from collections.abc import Callable, Iterable, Sequence
from contextlib import AbstractContextManager
from dataclasses import dataclass
from types import TracebackType
from typing import Any, ClassVar, Literal, Protocol, TypeVar

from vmx._reactive import gate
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

GraphNodeKind = Literal[
    "state", "signal", "computed", "memo", "announcement", "invalidation", "native"
]
#: The three kinds of drain entry (R9.1).
#: ``settle`` and ``send`` come from a thread that did not get the drain (R18.2, R18.8).
EntryKind = Literal["announce", "raise", "run", "settle", "send"]
_REQUESTS = ("settle", "send")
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
        "__weakref__",
        "cmp_a",
        "cmp_b",
        "cmp_epoch",
        "cmp_equal",
        "constant",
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
        "released",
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
        #: Set by :func:`release_node`: no frame keeps the node again (R17.2).
        self.released = False
        #: A native node whose value never changes: no getter has to be published for it (R19.2).
        self.constant = False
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
        "marks",
        "sources",
        "storing",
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
        #: Grows when a write without the drain marks the node: an evaluation that was open then
        #: leaves it dirty (R18.2).
        self.marks = 0
        #: True from the end of an evaluation until its outcome is stored: another thread does
        #: not take the previous value for a clean one (R18.4).
        self.storing = False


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
        #: The sources as a set, for a parameterized command, whose dependency set is the union
        #: of the reads since its last raise (R10.2); None when a run replaces the sources.
        self.union: set[ReactiveNode] | None = None
        #: Set by :func:`forget_frame`: the frame keeps no source again (R17.1).
        self.released = False
        #: Grows at each stop of a reaction: a run that was open then keeps none of its reads
        #: (R12.4), also when the reaction started again during it.
        self.generation = 0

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

    The graph level of a reaction: a settle that changes a node that the frame
    read marks it dirty and queues one run entry. A failing run reaches the
    writer by the drain rule (R16.10); the reactions of a view-model
    (``vmx._reactive.reactions``) report theirs instead (R16.5).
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
        """Start the frame: its first run is one drain entry (R12.9)."""
        run_as_drain_entry(self.owner, lambda: self._perform(self.body))

    def process(self) -> None:
        """One run entry (R9.2)."""
        if self.dirty:
            self._perform(self.body)

    def _perform(self, run: Callable[[], None]) -> None:
        """One run (R9.2): clear the dirty flag; stay dirty only if a node it read changed.

        A run that raises leaves no pending run (R12.9).
        """
        self.dirty = False
        try:
            run()
        except BaseException:
            self.dirty = False
            raise
        if self.dirty and not self.changed_since_read():
            self.dirty = False

    @abstractmethod
    def body(self) -> None:
        """The user code of one run. It reads and writes through the graph (R5, R6)."""


#: Something that reads nodes: a derived node, or the frame of a command or a reaction.
Consumer = DerivedNode | Frame


# ── Per-thread state (R18.7) ─────────────────────────────────────────────────


class _Tracker:
    """The reads of one run of a frame, or of a probe frame, which has no consumer."""

    __slots__ = ("consumer", "generation", "outer", "recorded", "seen", "versions")

    def __init__(self, consumer: Consumer | None, outer: _Tracker | None = None) -> None:
        self.consumer = consumer
        #: The enclosing tracker that the reads also count for: a command predicate's (R10.2).
        self.outer = outer
        self.generation = consumer.generation if isinstance(consumer, Frame) else 0
        self.recorded: list[ReactiveNode] = []
        self.versions: list[int] = []
        self.seen: set[ReactiveNode] = set()


class ProbeStop(BaseException):
    """Ends a probe frame that would have to change what it reads.

    It is no ``Exception``, so a getter that handles its errors does not catch it.
    """


class Probe:
    """One probe frame (R19.1, R19.2): what it read, and what it keeps instead of a change."""

    __slots__ = ("evaluating", "reads", "result", "values")

    def __init__(self) -> None:
        #: What the function returned; None when it raised.
        self.result: Any = None
        #: The nodes that the function itself read.
        self.reads: list[ReactiveNode] = []
        #: The values of the nodes that were not up to date: each is evaluated once.
        self.values: dict[DerivedNode, Any] = {}
        self.evaluating: set[DerivedNode] = set()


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
        #: The library operations open on this thread (R15.2): their native commits settle
        #: when the outermost one returns.
        self.operation_depth = 0
        #: The library publications open on this thread: the drain waits for them (R15.2).
        self.hold_depth = 0
        #: Native commits made inside evaluation frames, committed when the outermost
        #: evaluation returns (R15.2); None when there are none.
        self.deferred_natives: list[ReactiveNode] | None = None
        #: The node whose announcement the drain or a producer flush delivers now: the
        #: helper call it makes is the graph's own, not a direct send (R8.3, R9.8).
        self.emission: ReactiveNode | None = None
        #: True while a settle runs on this thread, from its start to its scheduling.
        self.in_settle = False
        #: The probe frame that runs on this thread, if any (R19.1).
        self.probe: Probe | None = None
        #: What a read evaluates while another thread holds the drain (R18.4).
        self.foreign: Probe | None = None
        #: The write, scope or operation of this thread that did not get the drain (R18.2).
        self.refused: _Refused | None = None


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
        "drain_counts_open",
        "drain_overflow",
        "drain_owner",
        "drain_owner_held",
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
        #: A drain that a publication holds keeps the bound owner of the first write that
        #: asked for it (R15.2, R19.11).
        self.drain_owner_held = False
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
        #: Set while ``drain_counts`` belongs to the coming drain: a producer flush under a
        #: publication hold delivers entries of the drain the hold defers, so it counts
        #: them for that drain (R9.6, R9.8).
        self.drain_counts_open = False
        #: Set when a delivery of the active drain passed the bound; the drain raises it.
        self.drain_overflow: ReactiveOverflowError | None = None


_graph = _Graph()


# ── The drain and its waits (R18.1, R18.2) ───────────────────────────────────


class _Refused:
    """The writes of this thread while another one holds the drain and waits for it (R18.2).

    Each write commits at once: the value is stored and the dependents are
    marked. The holder settles them in queue order, against the outcomes that
    the nodes had before.
    """

    __slots__ = ("depth", "outcomes")

    def __init__(self) -> None:
        #: How many entries of this thread wait for no drain any more (:func:`enter_drain`).
        self.depth = 1
        #: Each node that a write changed or marked: version, value and error before.
        self.outcomes: dict[ReactiveNode, tuple[int, Any, BaseException | None]] = {}

    def _note(self, node: ReactiveNode) -> None:
        if not isinstance(node, DerivedNode) or node.evaluated:
            self.outcomes.setdefault(node, (node.version, node.value, node.error))

    def commit(self, node: ReactiveNode, value: Any) -> None:
        """Store an accepted value and mark every dependent, also one that is marked (R6.3)."""
        with gate.lock:
            self._note(node)
            node.value = value
            node.version += 1
            seen: set[ReactiveNode] = {node}
            level: list[ReactiveNode] = [node]
            while level:
                below: list[ReactiveNode] = []
                for source in level:
                    for observer in source.observers:
                        if not isinstance(observer, DerivedNode) or observer in seen:
                            continue
                        seen.add(observer)
                        below.append(observer)
                        self._note(observer)
                        observer.marks += 1
                        if source is node:
                            observer.color = _DIRTY
                        elif observer.color == _CLEAN:
                            observer.color = _CHECK
                level = below

    def submit(self) -> None:
        """Queue the settle request, and run it here when the drain is free by now."""
        if self.outcomes:
            enqueue(QueueEntry("settle", None, "a settle request", self, self._settle))
        if _has_requests() and gate.try_acquire():
            leave_drain(True)

    def _settle(self) -> None:
        with gate.lock:
            _open_epoch()
            epoch = _graph.epoch
            assert epoch is not None
            for node, (version, value, error) in self.outcomes.items():
                _note_commit(node)
                if node.snap_epoch != epoch.id:
                    node.snap_epoch = epoch.id
                    node.snap_version, node.snap_value, node.snap_error = version, value, error
                    node.snap_evaluated = True
                    epoch.touched.append(node)
                if isinstance(node, DerivedNode):
                    _graph.pending_derived.add(node)
        _settle_and_drain(None)


def enter_drain() -> bool:
    """Take the drain for one write, scope or operation; end it with :func:`leave_drain`.

    False when the wait for it was refused. The caller then goes on: its writes
    commit through :class:`_Refused`, and settle and drain do nothing. Never call
    it under a lock that the holder can need.
    """
    state = _local
    if state.refused is not None:
        state.refused.depth += 1
        return False
    if gate.acquire():
        return True
    state.refused = _Refused()
    return False


def leave_drain(held: bool) -> None:
    """End what :func:`enter_drain` began; *held* is what it returned.

    The last leave runs what other threads queued meanwhile. That is no part of
    the caller's work: it runs with a thread state of its own, and its failure
    is logged.
    """
    if held:
        failure: BaseException | None = None
        while not gate.release(_has_requests):
            try:
                _drain_requests()
            except BaseException as error:  # KeyboardInterrupt: the drain is still given back.
                failure = error
        if failure is not None:
            raise failure
        return
    state = _local
    refused = state.refused
    assert refused is not None
    refused.depth -= 1
    if refused.depth == 0:
        state.refused = None
        refused.submit()


def is_refused() -> bool:
    """True while this thread goes on without the drain (R18.2)."""
    return _local.refused is not None


def _has_requests() -> bool:
    """True when another thread left an entry in the queue."""
    graph = _graph
    return graph.head < len(graph.queue) and any(
        entry is not None and entry.kind in _REQUESTS for entry in graph.queue[graph.head :]
    )


def _drain_requests() -> None:
    saved = dict(vars(_local))
    _local.__init__()  # type: ignore[misc]
    try:
        drain()
    except Exception as error:
        _report_stream_fed(error, "The drain of a write on another thread raised")
    finally:
        vars(_local).update(saved)


def on_drain(fn: Callable[[], T]) -> T:
    """Run *fn* while this thread holds the drain, or without it when the wait is refused."""
    held = enter_drain()
    try:
        return fn()
    finally:
        leave_drain(held)


def run_on_drainer(label: str, fn: Callable[[], object]) -> None:
    """Run *fn* now, or leave it for the drainer when the wait for the drain is refused (R18.2)."""

    def run() -> None:
        if _local.refused is None:
            fn()
        else:
            enqueue(QueueEntry("settle", None, label, fn, fn))

    on_drain(run)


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
    version: a change after it makes the reading reaction run again (R9.2). The
    reads of a command predicate also count for the frames around it (R10.2).
    """
    tracker = _local.tracker
    while tracker is not None:
        if tracker.consumer is not node and node not in tracker.seen:
            tracker.seen.add(node)
            tracker.recorded.append(node)
            with gate.lock:
                tracker.versions.append(node.version)
                if tracker.consumer is not None:
                    _link(node, tracker.consumer)
        tracker = tracker.outer


def _commit_sources(tracker: _Tracker) -> None:
    with gate.lock:
        _commit_sources_locked(tracker)


def _commit_sources_locked(tracker: _Tracker) -> None:
    """Replace the consumer's sources with the run's reads; drop the edges not renewed (R5.2).

    A parameterized command's reads join its earlier ones instead (R10.2). A
    frame that was released or stopped during the run keeps none of them (R12.4,
    R17.1), and no consumer keeps a node that was released meanwhile (R17.2).
    """
    consumer = tracker.consumer
    assert consumer is not None
    if any(node.released for node in tracker.recorded):
        _drop_released(tracker)
    if isinstance(consumer, Frame):
        if consumer.released or consumer.generation != tracker.generation:
            # A reaction that started again during the run keeps the reads of that start.
            for node in tracker.recorded:
                if node not in consumer.sources:
                    _unlink(node, consumer)
            return
        if consumer.union is not None:
            for node, version in zip(tracker.recorded, tracker.versions, strict=True):
                if node not in consumer.union:
                    consumer.union.add(node)
                    consumer.sources.append(node)
                    consumer.source_versions.append(version)
                _link(node, consumer)
            return
        consumer.source_versions = tracker.versions
        # A raise that another thread queued during the run removed the edges (R10.3).
        for node in tracker.recorded:
            _link(node, consumer)
    for old in consumer.sources:
        if old not in tracker.seen:
            _unlink(old, consumer)
    consumer.sources = tracker.recorded


def _drop_released(tracker: _Tracker) -> None:
    assert tracker.consumer is not None
    kept = [
        (node, version)
        for node, version in zip(tracker.recorded, tracker.versions, strict=True)
        if not node.released
    ]
    for node in tracker.recorded:
        if node.released:
            _unlink(node, tracker.consumer)
    tracker.recorded = [node for node, _version in kept]
    tracker.versions = [version for _node, version in kept]


def release_consumer(consumer: Consumer) -> None:
    """Forget the consumer's sources and remove their edges to it (R10.3, R17.1)."""
    with gate.lock:
        for source in consumer.sources:
            _unlink(source, consumer)
        consumer.sources = []
        if isinstance(consumer, Frame):
            consumer.source_versions = []
            if consumer.union is not None:
                consumer.union.clear()


def forget_frame(frame: Frame) -> None:
    """Release *frame* for good: no edge remains, also from a run in progress (R17.1)."""
    frame.released = True
    release_consumer(frame)


def release_node(node: ReactiveNode) -> None:
    with gate.lock:
        _release_node_locked(node)


def _release_node_locked(node: ReactiveNode) -> None:
    """Remove every edge to and from *node*; its readers keep its last value (R17.1).

    A derived node drops its function, unless it was never evaluated: a read
    then still calls it (R5.6).
    """
    if node.released:
        return
    node.released = True
    node.publish = None
    for observer in list(node.observers):
        _unlink(node, observer)
        if node in observer.sources:
            position = observer.sources.index(node)
            del observer.sources[position]
            if isinstance(observer, Frame):
                del observer.source_versions[position]
                if observer.union is not None:
                    observer.union.discard(node)
    if isinstance(node, DerivedNode):
        release_consumer(node)
        _graph.pending_derived.discard(node)
        if node.evaluated:
            node.compute = _released_compute


def _released_compute(_previous: Any) -> Any:
    raise RuntimeError("the function of a released node")


def _update_height(node: DerivedNode) -> None:
    """One more than the highest current dependency, or 1 with none (R6.8)."""
    node.height = max((source.height for source in node.sources), default=0) + 1


def is_tracking() -> bool:
    """True inside a frame that records reads."""
    return _local.tracker is not None


def is_recorded(node: ReactiveNode) -> bool:
    """True when the running frame recorded a read of *node*."""
    tracker = _local.tracker
    return tracker is not None and node in tracker.seen


def in_evaluation() -> bool:
    """True inside an evaluation frame: a write raises ``ReactiveWriteError`` there (R6.2)."""
    return _local.evaluation_depth > 0


def in_frame() -> bool:
    """True inside a frame, tracking or evaluating: a library call there runs untracked (R5.7)."""
    state = _local
    return state.tracker is not None or state.evaluation_depth > 0


def is_consumer_read() -> bool:
    """True for a read from outside the graph: no frame and no settle (R19.1 "consumer read").

    A probe frame is an evaluation frame.
    """
    state = _local
    return state.tracker is None and state.evaluation_depth == 0 and not _graph.settling


def is_probing() -> bool:
    """True inside a probe frame: a read then makes no node, and no edge (R19.1)."""
    return _local.probe is not None


def run_frame(
    consumer: Consumer, fn: Callable[[], T], *, evaluation: bool, pass_through: bool = False
) -> T:
    """Run *fn* in the frame of *consumer*: its reads become the consumer's sources (R5.2).

    An evaluation frame must not write (R6.2, R16.7); every frame is one except an
    effect run. With *pass_through*, the reads also count for the running frame (R10.2).
    """
    state = _local
    previous = state.tracker
    tracker = _Tracker(consumer, previous if pass_through else None)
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
        elif evaluation and state.deferred_natives is not None:
            # A derived node leaves its evaluation once its outcome is stored (_evaluate).
            _left_evaluation()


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
        if state.deferred_natives is not None:
            _left_evaluation()


def probe(fn: Callable[[], Any]) -> Probe:
    """Run *fn*, user code that a diagnostic calls, in a probe frame (R19.1, R19.2).

    It is an evaluation frame that records reads and installs no edge. What *fn*
    reads changes no node: one that is not up to date is evaluated for the probe
    only, a native node that nobody read yet is not made, a command keeps its
    dependency set, and a hierarchical node without children ends the probe
    (:class:`ProbeStop`). Its errors are ignored.
    """
    state = _local
    saved = (state.tracker, state.probe)
    frame = Probe()
    tracker = _Tracker(None)
    state.tracker, state.probe = tracker, frame
    try:
        frame.result = as_evaluation(fn)
    except (Exception, ProbeStop):
        pass
    finally:
        state.tracker, state.probe = saved
        frame.reads = tracker.recorded
    return frame


def outside_probe(fn: Callable[[], T]) -> T:
    """Run *fn*, an activation that a probe causes: what it evaluates belongs to the graph."""
    state = _local
    saved, state.probe = state.probe, None
    try:
        return fn()
    finally:
        state.probe = saved


def _read_in_probe(frame: Probe, node: DerivedNode, track_read: bool) -> Any:
    """A read of *node* inside a probe: its value, or the one that its function gives the probe."""
    if track_read and not _owner_disposing(node):
        track(node)
    if is_memoized(node) or (node.evaluated and node.error is None and _owner_disposing(node)):
        return node.value
    if node in frame.values:
        return frame.values[node]
    if node in frame.evaluating:
        raise ReactiveCycleError(f"{_describe(node)} was read during its own evaluation")
    frame.evaluating.add(node)
    try:
        value = untracked(lambda: node.compute(node.value))
    finally:
        frame.evaluating.discard(node)
    frame.values[node] = value
    return value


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
            if state.deferred_natives is not None:
                _left_evaluation()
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
        if state.deferred_natives is not None:
            _left_evaluation()


def _remember_comparison(node: ReactiveNode, a: Any, b: Any, equal: bool) -> None:
    epoch = _graph.epoch
    if epoch is None or _local.refused is not None:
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
    if graph.epoch is None and _local.refused is None:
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
    with gate.lock:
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
    """Evaluate a derived node and commit its outcome (R3.9, R6.4, R16.1).

    After the outcome is stored, the native commits that a library change
    deferred inside the evaluation are committed, so they can mark the node
    again (R15.2).
    """
    try:
        _evaluate_now(node, report)
    finally:
        if _local.deferred_natives is not None:
            _left_evaluation()


def _evaluate_now(node: DerivedNode, report: bool) -> None:
    try:
        _evaluate_and_store(node, report)
    finally:
        node.storing = False


def _evaluate_and_store(node: DerivedNode, report: bool) -> None:
    marks = node.marks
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
    with gate.lock:
        node.storing = True
        # A write without the drain that came meanwhile needs one more evaluation (R18.2).
        node.color = _CLEAN if node.marks == marks else _DIRTY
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
    with gate.lock:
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
        marks = node.marks
        for source in node.sources:
            if isinstance(source, DerivedNode):
                _refresh(source, False)
            if node.color != _CHECK:
                break
        with gate.lock:
            if node.color == _CHECK and node.marks == marks:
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


def take_baselines(nodes: Sequence[DerivedNode]) -> None:
    """Evaluate the baselines of *nodes* in order, on the drainer (R4.1 step 3, R18.2)."""

    def run() -> None:
        for node in nodes:
            baseline(node)

    if nodes:
        run_on_drainer("baselines", lambda: as_evaluation(run))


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
    probe_frame = _local.probe
    if probe_frame is not None:
        return _read_in_probe(probe_frame, node, track_read)
    if not gate.holds():
        return _read_without_drain(node, track_read)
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


def _read_without_drain(node: DerivedNode, track_read: bool) -> Any:
    """A read on a thread that does not hold the drain (R18.4).

    A clean value needs no drain. When nobody holds it, the read takes it without
    a wait and stores what it evaluates. While another thread holds it, the
    function runs here: it stores no value, no version and no edge of *node*, and
    the frame around the read still records *node*.
    """
    if _owner_disposing(node):
        if node.evaluated:
            if node.error is not None:
                raise node.error.with_traceback(node.error_traceback)
            return node.value
    elif is_memoized(node):
        if track_read:
            track(node)
        return node.value
    state = _local
    if state.foreign is not None:
        return _read_in_probe(state.foreign, node, track_read)
    if gate.try_acquire():
        try:
            return read_derived(node, track_read)
        finally:
            leave_drain(True)
    foreign = state.foreign = Probe()
    try:
        return as_evaluation(lambda: _read_in_probe(foreign, node, track_read))
    finally:
        state.foreign = None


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
    """True when a read returns the value of *node* without calling its function (R3.9)."""
    return node.evaluated and node.error is None and node.color == _CLEAN and not node.storing


# ── Writes and change scopes (R6, R7) ────────────────────────────────────────


def _commit(node: ReactiveNode, value: Any) -> None:
    """Store an accepted value: one more version, dependents marked (R6.3)."""
    refused = _local.refused
    if refused is not None:
        refused.commit(node, value)
        return
    with gate.lock:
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
    return on_drain(lambda: _write_sources(changes))


def _write_sources(changes: Iterable[tuple[ReactiveNode, Any]]) -> bool:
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
    on_drain(lambda: _bump_versions(nodes))


def _bump_versions(nodes: Iterable[ReactiveNode]) -> None:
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


def commit_native(nodes: Iterable[ReactiveNode], *, publication: bool = False) -> None:
    """Commit native nodes at their publication point (R15.1, R15.2).

    Each one changes, so its dependents are marked; it settles nothing: the
    library operation around the commit settles. A node of an owner that
    published Disposed is skipped. Inside an evaluation frame nothing can be
    marked: a library change that runs there (a lazy children factory that a
    computed calls) defers the commit until the outermost evaluation returns,
    and a *publication* commits nothing (R16.7).
    """
    state = _local
    if state.evaluation_depth == 0:
        for node in nodes:
            if not _owner_disposing(node):
                _open_epoch()
                _commit(node, node.value + 1)
    elif not publication:
        deferred = state.deferred_natives
        if deferred is None:
            state.deferred_natives = list(nodes)
        else:
            deferred.extend(nodes)


def _left_evaluation() -> None:
    """Commit the deferred native commits once no evaluation runs on this thread (R15.2).

    They are one library operation: inside a settle they join it, otherwise
    they settle as one write. A failure of its drain goes to the stream-fed
    route, as the evaluation that deferred them has returned.
    """
    state = _local
    nodes = state.deferred_natives
    if nodes is None or state.evaluation_depth != 0:
        return
    if state.in_settle and _graph.epoch is None:
        # An equality of the changed-set check: the settle commits them when it ends.
        return
    state.deferred_natives = None
    try:
        with LibraryOperation():
            commit_native(nodes)
    except Exception as error:
        _report_stream_fed(error, "The drain of deferred native commits raised")


class LibraryOperation(AbstractContextManager[None]):
    """One VMx library operation (R5.7, R5.8, R15.2): ``with LibraryOperation(): ...``.

    The body runs untracked: its reads are no dependency of the running frame.
    It is one write of the native nodes it commits: they settle once, when the
    outermost operation exits, after the library's own messages and callbacks.
    A write that user code makes during it (a hub observer, ``on_model_changed``)
    is its own write and settles at once, together with the native commits made
    before it. Inside a change scope the scope settles (R7.1); inside an
    evaluation frame or a settle nothing settles.

    *hold* makes it a publication: the drain also waits until it exits, so the
    entries that observers queue while the library delivers its own messages
    come after them. *batched* is a mutation inside an open container batch:
    its commits settle when the batch closes, or with a write before. The body
    error takes precedence over a failure of the drain (R7.3); with *stream_fed*,
    a drain failure goes to the stream-fed route instead of the caller.
    """

    __slots__ = ("batched", "held", "hold", "saved", "stream_fed")

    def __init__(
        self, *, hold: bool = False, batched: bool = False, stream_fed: bool = False
    ) -> None:
        self.hold = hold
        self.batched = batched
        self.stream_fed = stream_fed
        self.saved: _Tracker | None = None
        self.held = False

    def __enter__(self) -> None:
        self.held = enter_drain()
        state = _local
        self.saved = state.tracker
        state.tracker = None
        state.operation_depth += 1
        if self.hold:
            state.hold_depth += 1

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: TracebackType | None,
    ) -> None:
        state = _local
        state.operation_depth -= 1
        if self.hold:
            state.hold_depth -= 1
        state.tracker = self.saved
        self.saved = None
        try:
            self._settle(exc)
        finally:
            leave_drain(self.held)

    def _settle(self, exc: BaseException | None) -> None:
        state = _local
        graph = _graph
        if state.change_depth or state.evaluation_depth or state.in_settle or graph.settling:
            return
        try:
            if state.operation_depth == 0 and not self.batched:
                _settle()
            if state.hold_depth == 0 and (
                graph.head < len(graph.queue)
                or graph.drain_owner is not None
                or graph.drain_counts_open
            ):
                drain()
        except BaseException as error:
            if exc is not None:
                return
            if self.stream_fed and isinstance(error, Exception):
                _report_stream_fed(error, "The drain of a library publication raised")
                return
            raise


def library_operation(
    fn: Callable[[], T],
    *,
    hold: bool = False,
    operation: str | None = None,
    batched: bool = False,
    stream_fed: bool = False,
) -> T:
    """Run *fn* as one library operation (:class:`LibraryOperation`) and return its result.

    With an *operation* name, it first raises ``ReactiveWriteError`` inside an
    evaluation frame, before anything changes (R5.7, R16.7).
    """
    if operation is not None:
        assert_writable(operation)
    with LibraryOperation(hold=hold, batched=batched, stream_fed=stream_fed):
        return fn()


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
    __slots__ = ("held",)

    held: bool

    def __enter__(self) -> None:
        assert_writable("change()")
        state = _local
        if state.change_depth > 0:
            _assert_scope_task("change()")
        self.held = enter_drain()
        if state.change_depth == 0:
            state.scope_task = _current_task()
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
        try:
            if state.change_depth == 0:
                state.scope_task = None
                _settle_and_drain(exc)
        finally:
            leave_drain(self.held)


def change() -> AbstractContextManager[None]:
    """One change (R7.1 to R7.4): ``with change(): ...``.

    Writes inside the block commit without settling, and a read inside it is
    fresh. The outermost scope settles and drains once when it exits, normally or
    by an exception; nested scopes flatten. A raising body keeps its writes, and
    its error takes precedence over the drain's (R7.3). The block must not
    contain ``await``: while it is open, a write from another asyncio task raises
    ``RuntimeError`` (R7.4). Inside an evaluation frame it raises
    ``ReactiveWriteError`` (R16.7). The scope holds the drain, so another thread
    writes after it (R18.1). When its wait for the drain is refused, each write
    in it commits at once, and one settle request follows it (R18.2).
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
    if epoch is None or _local.refused is not None:
        return
    # A drain that a publication holds keeps the bound owner of the first write that asked
    # for it (R19.11).
    if not graph.drain_owner_held:
        graph.drain_owner = graph.epoch_owner
    graph.epoch_owner = None
    graph.epoch_owner_set = False
    graph.settling = True
    graph.settle_counter += 1
    state = _local
    state.in_settle = True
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
        state.in_settle = False
        graph.settling = False
        graph.epoch = None
        # A deferred native commit that joined this settle names no owner for the next
        # epoch (R19.11).
        graph.epoch_owner = None
        graph.epoch_owner_set = False
        for node in epoch.touched:
            _release_snapshot(node)
        if not settled:
            graph.pending_derived.clear()
            graph.drain_owner = None
    if state.deferred_natives is not None:
        _left_evaluation()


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
    with gate.lock:
        affected = {
            observer
            for node in changed
            for observer in node.observers
            if isinstance(observer, Frame)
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
    with gate.lock:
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
    with gate.lock:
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


def _open_counts(bound: NodeOwner | None) -> None:
    """Open the repetition counts of the coming drain, bound to *bound*, unless open (R9.6)."""
    graph = _graph
    if graph.drain_counts_open:
        return
    graph.drain_counts = {} if development_diagnostics_for(bound) else None
    graph.drain_counts_open = True


def _close_counts() -> None:
    graph = _graph
    graph.drain_counts = None
    graph.drain_overflow = None
    graph.drain_counts_open = False


def _run_entry(entry: QueueEntry) -> None:
    """Run one entry; the helper call of an announcement is the graph's own (R8.3, R9.8)."""
    state = _local
    saved = state.emission
    identity = entry.identity
    state.emission = (
        identity if entry.kind == "announce" and isinstance(identity, ReactiveNode) else None
    )
    try:
        entry.run()
    finally:
        state.emission = saved


def current_emission() -> ReactiveNode | None:
    """The node whose announcement the drain or a producer flush runs on this thread (R8.3)."""
    return _local.emission


def end_emission() -> None:
    """The running announcement's helper call took it: a later send of its name is direct."""
    _local.emission = None


def has_queued_announcements(owner: NodeOwner | None = None) -> bool:
    """True when an announcement, of *owner* when given, is queued (R9.8)."""
    counts = _graph.queued_announcements
    return bool(counts) if owner is None else id(owner) in counts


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

    While a library publication on this thread holds the drain, the drain waits
    until it exits (R15.2); the held drain keeps the bound owner of the first
    write that asked for it.

    The caller holds the drain; a thread that did not get it drains nothing (R18.2).
    """
    graph = _graph
    state = _local
    if state.refused is not None:
        return
    if graph.draining:
        graph.drain_owner = None
        return
    if state.hold_depth > 0:
        if graph.drain_owner is not None:
            graph.drain_owner_held = True
        return
    bound = graph.drain_owner
    graph.drain_owner = None
    graph.drain_owner_held = False
    queue = graph.queue
    if graph.head >= len(queue):
        _take_rest()
        _close_counts()
        return
    # R9.6: a cycle detector counts repetitions of one entry. One write that fans out to many
    # distinct entries is finite and never cut; an entry that keeps coming back is. A producer
    # flush under the publication hold that deferred this drain counted for it already.
    _open_counts(bound)
    graph.draining = True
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
                _run_entry(entry)
            except Exception as error:
                if first_failure is None:
                    first_failure = error
            # A producer flush inside the run passed the bound (R9.8).
            if graph.drain_overflow is not None:
                break
    finally:
        overflow = graph.drain_overflow
        _close_counts()
        # The development overflow abandons the rest of the queue.
        _take_rest()
        graph.draining = False
        state.tracker = saved_tracker
    if overflow is not None:
        raise overflow
    if first_failure is not None:
        raise first_failure


def _take_rest() -> None:
    """Empty the queue. What another thread left in it stays: nobody would repeat it (R18.2)."""
    graph = _graph
    with gate.lock:
        rest = [entry for entry in graph.queue[graph.head :] if entry is not None]
        for entry in rest:
            _dequeued(entry)
        graph.queue[:] = [entry for entry in rest if entry.kind in _REQUESTS]
        graph.head = 0


def send_later(label: str, send: Callable[[], object]) -> None:
    """Queue *send*, a direct send of a thread that did not get the drain (R18.8).

    It comes after the announcements that its view-model has queued.
    """
    enqueue(QueueEntry("send", None, label, object(), send))


def run_as_drain_entry(owner: NodeOwner, run: Callable[[], None]) -> None:
    """Run *run*, the start of a reaction of *owner*, as one drain entry (R12.9).

    It runs at the call site, untracked, and is never queued. While it runs the
    drain counts as active, so its writes settle at once and only append their
    entries. When no drain and no publication was active, the queue is drained
    after it, with *owner* as the bound owner (R19.11); inside a change scope, a
    settle or an evaluation, what is open then drains it. An error of *run* takes
    precedence over an error of that drain.
    """
    on_drain(lambda: _run_as_drain_entry(owner, run))


def _run_as_drain_entry(owner: NodeOwner, run: Callable[[], None]) -> None:
    graph = _graph
    state = _local
    if state.refused is not None or graph.draining or state.hold_depth > 0:
        untracked(run)
        return
    failure: BaseException | None = None
    graph.draining = True
    try:
        untracked(run)
    except BaseException as error:
        failure = error
    finally:
        graph.draining = False
    if not (state.change_depth or state.evaluation_depth or state.in_settle):
        graph.drain_owner = owner
        try:
            drain()
        except BaseException:
            if failure is None:
                raise
    if failure is not None:
        raise failure


def enqueue_and_drain(entries: Iterable[QueueEntry]) -> None:
    """Queue entries outside a settle (R13.2) and drain them unless a change scope is open.

    The first entry's owner is the bound owner of that drain (R19.11). Inside a
    scope, the scope's exit drains them under its own bound owner.
    """
    queued = list(entries)

    def run() -> None:
        for entry in queued:
            enqueue(entry)
        if _local.change_depth == 0:
            _graph.drain_owner = queued[0].owner if queued else None
            drain()

    run_on_drainer("queued runs", run)


def flush_producer(owner: object) -> None:
    """Producer order (R9.8): deliver the queued announcements up to *owner*'s last one.

    Before *owner* sends a message outside the graph, the announcements queued
    before its last one are delivered in queue order. The end is found again after
    each delivery, so an announcement of *owner* that an observer queues during the
    flush also precedes the send. Command raises and reaction runs keep their
    places. With nothing of *owner* queued it costs one lookup. A form or a collection
    announces nothing through the graph, so it never has an entry.

    The deliveries run untracked (R5.8). Each counts toward the bound of the
    active drain, or of the drain that a publication on this thread holds; at the
    bound the entry stays queued and the drain raises the overflow (R9.6). A
    failing delivery is logged on the stream-fed route, because the flush runs
    inside the send of its owner, which is no caller of the delivery. Flushes
    nest at most :data:`FLUSH_DEPTH_LIMIT` deep; past that depth the entries
    keep their queue order for the drain.

    The flush runs on the drainer (R18.8): another thread waits for it, and
    delivers nothing when that wait is refused.
    """
    if id(owner) in _graph.queued_announcements:
        on_drain(lambda: _flush_producer(owner))


def _flush_producer(owner: object) -> None:
    graph = _graph
    key = id(owner)
    if (
        _local.refused is not None
        or key not in graph.queued_announcements
        or graph.flush_depth >= FLUSH_DEPTH_LIMIT
    ):
        return
    state = _local
    if not graph.draining and state.hold_depth > 0:
        # The entries belong to the drain that the hold defers (R9.6, #3022).
        _open_counts(graph.drain_owner)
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
                _run_entry(entry)
            except Exception as error:
                _report_stream_fed(error, "A producer-flush delivery of %s raised", entry.key)
    finally:
        graph.flush_depth -= 1
        state.tracker = saved_tracker
