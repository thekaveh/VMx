"""Native nodes, announcement nodes and library operations (proposal phases 3a and 3b).

The rules are R5.7 and R5.8 (library operations run untracked and are refused
inside evaluation frames), R9.5 and R9.8 (producer order, also before Disposed),
R15.1 (native nodes), R15.2 (state first, the publication hold, one write per
library mutation and per status transition), R15.3 (announcement nodes) and
R16.7.

Native tracking runs only while the internal switch is on
(:func:`_set_native_tracking`, proposal §7.1). It is off by default, and the
library classes check :data:`active` before they call anything below, so with
the switch off they run exactly as before. #2168 turns it on. Announcement
nodes need no switch: the first one that ``vmx._reactive.read`` makes sets
:data:`sends_tracked`, which the send paths of the view-models check.

A native node is made at the first read of its property inside a frame, so a
commit of a property that no frame read costs one lookup. The nodes of a
view-model live in the ``natives`` table of its record (``VMState``), keyed by
property name. A forwarding decorator forwards these properties, so the nodes
belong to the canonical identity. The graph release of a disposal drops the
table (R17.1). A library object that is no view-model (a collection, a form, a
command) keeps its nodes in its ``_native_nodes`` attribute and drops them when
it is disposed. A table holds the nodes only; their edges to dependents are the
graph's (R17.2).
"""

from __future__ import annotations

import threading
import weakref
from collections.abc import Callable, Iterable
from typing import TYPE_CHECKING, Protocol, TypeVar

from vmx._reactive import gate, graph
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import LibraryOperation, ReactiveNode
from vmx._reactive.graph import enter_drain as enter_drain
from vmx._reactive.graph import leave_drain as leave_drain
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx._reactive.registration import VMState
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")

#: The internal switch of native tracking (proposal §7.1): off by default.
active = False
#: True while a send of a view-model has something to do here: native tracking is on, or a
#: frame made an announcement node (R15.3).
sends_tracked = False
_announcements_used = False


def _set_native_tracking(enabled: bool) -> None:
    """Turn native tracking on or off. Until #2168, only tests turn it on."""
    global active, sends_tracked
    active = enabled
    sends_tracked = enabled or _announcements_used


class _SourceOwner:
    """The owner of the native and announcement nodes of a view-model or a decorator.

    It refers to the source weakly, so no frame keeps a disposed source
    reachable through a node (R15.3, R17.2).
    """

    __slots__ = ("_announcement", "_source")

    def __init__(self, source: ComponentVMBase, announcement: bool = False) -> None:
        self._source = weakref.ref(source)
        self._announcement = announcement

    @property
    def source(self) -> ComponentVMBase | None:
        return self._source()

    @property
    def label(self) -> str:
        source = self._source()
        if source is None:
            return "a collected view-model"
        from vmx._reactive.registration import label_of

        return label_of(source)

    @property
    def disposing(self) -> bool:
        """True once a native node's view-model published Disposed (R5.6, R6.2).

        An announcement node follows the VM-local surface, which can still
        emit between Disposed and its completion; the completion releases it.
        """
        if self._announcement:
            return False
        source = self._source()
        return source is None or source._status is ConstructionStatus.DISPOSED

    @property
    def development_diagnostics(self) -> bool:
        """The switch of the canonical identity's hub (R19.11)."""
        source = self._source()
        if source is None:
            return False
        from vmx._reactive.registration import hub_diagnostics

        return hub_diagnostics(source._ownership_identity)


# ── Native nodes (R15.1) ─────────────────────────────────────────────────────


def track(vm: ComponentVMBase, name: str, *, constant: bool = False) -> None:
    """Record a read of the native node *name* of *vm* in the running frame (R15.1, R5.1).

    The node is made at the first such read. Outside every frame, and once
    the view-model published Disposed (R5.6), nothing is recorded and nothing
    is made. A probe frame records a node that the view-model does not keep
    (R19.1); the probe skips a *constant* property, which never changes (R19.2).
    """
    if not graph.is_tracking():
        return
    identity = vm._ownership_identity
    if identity._status is ConstructionStatus.DISPOSED:
        return
    if graph.is_probing():
        _track_in_probe(_SourceOwner(identity), name, constant)
        return
    state = identity._reactive_state
    if state is None:
        # Imported here: the registration module imports the hub, which imports this one.
        from vmx._reactive.registration import state_of

        state = state_of(identity)
    with gate.lock:
        natives = state.natives
        if natives is None:
            natives = state.natives = {}
        node = natives.get(name)
        if node is None:
            node = natives[name] = ReactiveNode("native", _SourceOwner(identity), name, 0)
        graph.track(node)


def _track_in_probe(owner: _SourceOwner | None, name: str, constant: bool = False) -> None:
    node = ReactiveNode("native", owner, name, 0)
    node.constant = constant
    graph.track(node)


def _commit(vm: ComponentVMBase, names: tuple[str, ...], publication: bool) -> None:
    state = vm._ownership_identity._reactive_state
    natives = None if state is None else state.natives
    if natives is None:
        return
    nodes = [node for name in names if (node := natives.get(name)) is not None]
    if nodes:
        graph.commit_native(nodes, publication=publication)


def commit(vm: ComponentVMBase, *names: str) -> None:
    """Commit the native nodes *names* of *vm* where the library stores their values (R15.2).

    It only marks dependents, so it may run under a library lock; the library
    operation around it settles. A property that no frame read has no node.
    """
    _commit(vm, names, False)


class _Sends(threading.local):
    """What this thread knows of the next helper call or local raise of a view-model."""

    def __init__(self) -> None:
        #: ``(identity, name)``: the helper or local raise of *name* that the library calls
        #: now commits nothing more (R15.2); None otherwise.
        self.committed: tuple[object, str] | None = None
        #: ``(identity, name, decorator)``: a forwarding decorator passes its send of *name*
        #: on to *identity*, so the decorator is the source of that emission (R15.3).
        self.forwarded: tuple[object, str, ComponentVMBase] | None = None


_sends = _Sends()


def send_committed(vm: ComponentVMBase, name: str, send: Callable[[str], None]) -> None:
    """Call *send* (the helper or the local raise of *vm*) for a node committed where stored.

    The library calls the overridable method, so a subclass override still runs;
    the base method then commits nothing more (R15.2).
    """
    saved = _sends.committed
    _sends.committed = (vm._ownership_identity, name)
    try:
        send(name)
    finally:
        _sends.committed = saved


def _take_committed(vm: ComponentVMBase, name: str) -> bool:
    marker = _sends.committed
    if marker is None or marker[1] != name or marker[0] is not vm._ownership_identity:
        return False
    _sends.committed = None
    return True


def drop_table(vm: ComponentVMBase) -> None:
    """Drop the native nodes of *vm* at its Disposed publication: later reads record nothing."""
    state = vm._reactive_state
    if state is not None:
        state.natives = None


# ── Announcement nodes (R15.3) ───────────────────────────────────────────────


class Announcements:
    """The announcement nodes of one canonical identity and of its forwarding decorators.

    A node belongs to (source, name), and a decorator is a source of its own. A
    decorator emits on the VM-local surface of the view-model that it wraps
    (ADR-0221); such an emission bumps the decorator's node only, because the
    property of the view-model itself did not change. The nodes of a decorator
    go with it: it is held weakly. No node subscribes, so none activates its
    source.
    """

    __slots__ = ("decorators", "own")

    def __init__(self) -> None:
        self.own: dict[str, ReactiveNode] = {}
        #: By ``id`` of the decorator, because its class may define ``__eq__``.
        self.decorators: dict[
            int, tuple[weakref.ref[ComponentVMBase], dict[str, ReactiveNode]]
        ] = {}

    def of(self, decorator: ComponentVMBase) -> dict[str, ReactiveNode] | None:
        """The nodes of *decorator* by name, or None when no frame made one."""
        held = self.decorators.get(id(decorator))
        return held[1] if held is not None and held[0]() is decorator else None

    def add(self, decorator: ComponentVMBase) -> dict[str, ReactiveNode]:
        """A new table for *decorator*, dropped when the decorator is collected."""
        key = id(decorator)
        decorators = self.decorators

        def forget(ref: weakref.ref[ComponentVMBase]) -> None:
            current = decorators.get(key)
            if current is not None and current[0] is ref:
                del decorators[key]

        table: dict[str, ReactiveNode] = {}
        decorators[key] = (weakref.ref(decorator, forget), table)
        return table


def track_announcement(identity: ComponentVMBase, source: ComponentVMBase, name: str) -> None:
    """Record a read of the announcement node of (*source*, *name*) in the running frame (R15.3).

    *source* is the canonical view-model *identity* or a forwarding decorator of
    it. Every emission of *name* that *source* makes on the VM-local surface
    bumps the node before it delivers. Once *identity* published Disposed,
    nothing is recorded (R5.6). The caller checked that a frame records reads.
    """
    global _announcements_used, sends_tracked
    if identity._status is ConstructionStatus.DISPOSED:
        return
    if graph.is_probing():
        _track_in_probe(_SourceOwner(source, announcement=True), name)
        return
    from vmx._reactive.registration import state_of

    state = state_of(identity)
    with gate.lock:
        announcements = state.announcements
        if announcements is None:
            announcements = state.announcements = Announcements()
            _announcements_used = sends_tracked = True
        if source is identity:
            table = announcements.own
        else:
            table = announcements.of(source) or announcements.add(source)
        node = table.get(name)
        if node is None:
            owner = _SourceOwner(source, announcement=True)
            node = table[name] = ReactiveNode("announcement", owner, name, 0)
        graph.track(node)


def _announced(
    identity: ComponentVMBase, source: ComponentVMBase, names: Iterable[str]
) -> list[ReactiveNode]:
    """The announcement nodes of (*source*, each of *names*) that a frame made (R15.3)."""
    state = identity._reactive_state
    announcements = None if state is None else state.announcements
    if announcements is None:
        return []
    table = announcements.own if source is identity else announcements.of(source)
    return [] if table is None else [node for name in names if (node := table.get(name))]


def drop_announcements(vm: ComponentVMBase) -> None:
    """Release the announcement nodes of *vm* and its decorators: its stream completes (R15.3)."""
    state = vm._reactive_state
    if state is not None and state.announcements is not None:
        state.announcements.decorators.clear()
        state.announcements = None


def registered(decorator: ComponentVMBase, names: Iterable[str]) -> None:
    """The forwarding decorator *decorator* registered *names* (R3.8, R15.3).

    A frame that read one of them through it before follows what is below it.
    One write evaluates such a frame again, and it then follows the registered
    node (proposal §6 question 1). The registration stands whatever the drain of
    that write does, as for a late state (R3.13).
    """
    nodes = _announced(decorator._ownership_identity, decorator, names)
    if not nodes:
        return
    try:
        with LibraryOperation():
            graph.commit_native(nodes)
    except Exception as error:
        graph._report_stream_fed(error, "The followers of a decorator's registration failed")


def forward(decorator: ComponentVMBase, name: str, send: Callable[[str], None]) -> None:
    """*decorator* passes its helper call or local raise of *name* on to what it wraps (ADR-0221).

    The outermost decorator that sends is the source of the emission.
    """
    identity = getattr(decorator, "_ownership_identity", None)
    saved = _sends.forwarded
    if saved is None or saved[0] is not identity or saved[1] != name:
        _sends.forwarded = (identity, name, decorator)
    try:
        send(name)
    finally:
        _sends.forwarded = saved


def source_of(vm: ComponentVMBase, name: str) -> ComponentVMBase:
    """The source of the emission of *name* that *vm* makes now: a decorator, or *vm* itself."""
    marker = _sends.forwarded
    return vm if marker is None or marker[0] is not vm or marker[1] != name else marker[2]


def _take_source(vm: ComponentVMBase, name: str) -> ComponentVMBase:
    """:func:`source_of`; the emission takes the mark of a decorator."""
    source = source_of(vm, name)
    if source is not vm:
        _sends.forwarded = None
    return source


# ── Native nodes of the library objects that are no view-model (R15.1) ───────


class NodeSource(Protocol):
    """A library object that keeps its native nodes itself: a collection, a form, a command."""

    #: The nodes by name: a class default of None until a frame reads one of them.
    _native_nodes: dict[str, ReactiveNode] | None


#: The table of a disposed object: it stays empty, and later reads record nothing (R5.6).
_RELEASED: dict[str, ReactiveNode] = {}


def track_object(source: NodeSource, name: str) -> None:
    """Record a read of the native node *name* of *source* in the running frame (R15.1, R5.1)."""
    if not graph.is_tracking():
        return
    if graph.is_probing():
        if source._native_nodes is not _RELEASED:
            _track_in_probe(None, name)
        return
    with gate.lock:
        nodes = source._native_nodes
        if nodes is None:
            nodes = source._native_nodes = {}
        elif nodes is _RELEASED:
            return
        node = nodes.get(name)
        if node is None:
            node = nodes[name] = ReactiveNode("native", None, name, 0)
        graph.track(node)


class _ObjectCommit(LibraryOperation):
    """A library operation of *source* that first commits its native nodes *names* (R15.2)."""

    __slots__ = ("names", "source")

    def __init__(
        self,
        source: NodeSource,
        names: tuple[str, ...],
        *,
        hold: bool = False,
        batched: bool = False,
        stream_fed: bool = False,
    ) -> None:
        super().__init__(hold=hold, batched=batched, stream_fed=stream_fed)
        self.source = source
        self.names = names

    def __enter__(self) -> None:
        super().__enter__()
        nodes = self.source._native_nodes
        if nodes:
            graph.commit_native(
                [node for name in self.names if (node := nodes.get(name)) is not None]
            )


def publication(source: NodeSource, *names: str, stream_fed: bool = False) -> LibraryOperation:
    """``with publication(self, "count"): <deliver>``: one library send of *source* (R15.2).

    The nodes *names*, whose values the caller stored, commit first; the body
    then delivers untracked and holds the drain. Inside an evaluation frame the
    commit waits until the evaluation returns. With *stream_fed*, a failure of
    the drain goes to the stream-fed route: a source or a task caused the send.
    """
    return _ObjectCommit(source, names, hold=True, stream_fed=stream_fed)


def commit_object(source: NodeSource, *names: str, batched: bool = False) -> None:
    """Commit the native nodes *names* of *source* where their values are stored (R15.2).

    The library operation around the call settles them; a *batched* commit
    without one settles when the batch closes.
    """
    with _ObjectCommit(source, names, batched=batched):
        pass


def release_object(source: NodeSource, *names: str) -> None:
    """*source* is disposed: commit *names*, which that changed, and drop its nodes (R15.1)."""
    commit_object(source, *names)
    source._native_nodes = _RELEASED


def flush_object(sender: object) -> None:
    """R9.8: deliver what *sender* queued before it sends to the hub.

    A form or a collection announces nothing through the graph, so it is one lookup.
    """
    graph.flush_producer(sender)


# ── Producer order (R9.5, R9.8) ──────────────────────────────────────────────


def flush(vm: ComponentVMBase) -> None:
    """Deliver the queued announcements of *vm* before it sends outside the graph (R9.8).

    The announcements of the forwarding decorators that send through *vm*
    come too (R3.8). With nothing queued it costs one lookup.
    """
    for owner in _owners(vm):
        graph.flush_producer(owner)


def has_queued(vm: ComponentVMBase) -> bool:
    """True when an announcement of *vm*, or of a decorator that sends through it, is queued."""
    return any(graph.has_queued_announcements(owner) for owner in _owners(vm))


def _owners(vm: ComponentVMBase) -> list[VMState]:
    """The records whose announcements *vm* sends: its own and its decorators' (R3.8)."""
    if not graph.has_queued_announcements():
        return []
    state: VMState | None = vm._ownership_identity._reactive_state
    if state is None:
        return []
    owners = [state]
    for ref in state.decorators:
        decorator = ref()
        own = None if decorator is None else decorator._reactive_state
        if own is not None:
            owners.append(own)
    return owners


# ── Library operations and publications (R5.7, R5.8, R15.2, R16.7) ───────────


def call(operation: str, fn: Callable[[], T]) -> T:
    """A lifecycle call or a command execution inside a frame (R5.7).

    It is refused inside an evaluation frame, else untracked. It opens no
    library operation: each status transition is its own, and the writes of a
    command's task settle as they happen (R15.2).
    """
    graph.assert_writable(operation)
    return graph.untracked(fn)


def run(
    operation: str | None,
    fn: Callable[[], T],
    *,
    batched: bool = False,
    stream_fed: bool = False,
) -> T:
    """One library mutation (R5.7, R15.2).

    With an *operation* name it is refused inside an evaluation frame.
    """
    return graph.library_operation(fn, operation=operation, batched=batched, stream_fed=stream_fed)


def mutate(
    operation: str | None, fn: Callable[[], T], *, batched: bool = False, stream_fed: bool = False
) -> T:
    """One mutation of a library object that is no view-model (R5.7, R15.2).

    As :func:`run`, and the whole call holds the drain, so what user code writes
    during it (a validator, a key function, an observer) is announced after the
    object's own notifications.
    """
    return graph.library_operation(
        fn, hold=True, operation=operation, batched=batched, stream_fed=stream_fed
    )


def refuse(operation: str) -> None:
    """R5.7: raise ``ReactiveWriteError`` inside an evaluation frame, before anything changes.

    For a mutation that runs no user code before its publication.
    """
    graph.assert_writable(operation)


def publish(vm: ComponentVMBase, names: tuple[str, ...], deliver: Callable[[], object]) -> None:
    """A library send of *vm* outside the graph (R9.8, R15.2).

    The native nodes *names*, whose state the caller stored, commit first; then
    the producer flush, whose observers read them fresh; then *deliver* runs as
    a publication that holds the drain, untracked (R5.8). Inside an evaluation
    frame the commit marks nothing (R16.7). All of it runs on the drainer
    (R18.8).
    """
    held = enter_drain()
    try:
        if names:
            _commit(vm, names, True)
        _flush_and_deliver(vm, deliver, stream_fed=False)
    finally:
        leave_drain(held)


def _flush_and_deliver(
    vm: ComponentVMBase, deliver: Callable[[], object], *, stream_fed: bool
) -> None:
    """The producer flush, then *deliver* as a publication (R9.8, R15.2).

    A thread whose wait for the drain was refused leaves the send behind the
    announcements that *vm* has queued, for the drainer (R18.8).
    """
    flush(vm)
    if graph.is_refused() and has_queued(vm):
        graph.send_later(f"a send of {vm._name}", deliver)
        return
    with LibraryOperation(hold=True, stream_fed=stream_fed):
        deliver()


def _report_in_frame(vm: ComponentVMBase, name: str) -> None:
    """R16.7: a library publication inside an evaluation frame goes to the stream-fed route."""
    if graph.in_evaluation():
        graph._report_stream_fed(
            ReactiveWriteError(
                f"A library publication of {type(vm).__name__}({vm._name}).{name} inside an "
                "evaluation frame commits no native node"
            ),
            "A library publication inside an evaluation frame",
        )


def _graph_emission(vm: ComponentVMBase, name: str) -> ComponentVMBase | None:
    """The source of this call when it is the graph's own announcement of *name* (R8.3), or None.

    The call is taken: a later send of *name* is a direct one.
    """
    if not is_graph_emission(vm, name):
        return None
    node = graph.current_emission()
    graph.end_emission()
    source: ComponentVMBase = getattr(node and node.owner, "vm", vm)
    return source


def is_graph_emission(vm: ComponentVMBase, name: str) -> bool:
    """True when the graph makes the send of *name* on *vm* that runs now (R8.3).

    The node of a registered name belongs to the record of *vm* or of a decorator
    of it; a node of another owner is matched by its name alone.
    """
    node = graph.current_emission()
    if node is None or node.name != name:
        return False
    identity = getattr(node.owner, "identity", None)
    return identity is None or identity is vm._ownership_identity


def notify(vm: ComponentVMBase, name: str, deliver: Callable[[ComponentVMBase, str], None]) -> None:
    """The helper ``_notify_property_changed`` of *vm*, the canonical view-model (R15.2, R15.3)."""
    _send(vm, name, lambda: deliver(vm, name), disposed=vm._status is ConstructionStatus.DISPOSED)


def raise_local(vm: ComponentVMBase, name: str, emit: Callable[[], None]) -> None:
    """The local-only raise of *vm*: as the helper, with the local half only.

    The raises of a status transition commit nothing more: the transition
    committed ``status`` and ``is_constructed`` (:func:`send_committed`).
    """
    _send(vm, name, emit, disposed=False)


def _send(vm: ComponentVMBase, name: str, deliver: Callable[[], None], *, disposed: bool) -> None:
    """One emission of *name* on the VM-local surface of *vm* (R8.3, R9.8, R15.2, R15.3, R16.7).

    It bumps the announcement node of its source: *vm*, or the forwarding
    decorator that passed the send on. The graph's own announcement is then
    delivered: no flush, and no commit of a native node, also when a decorator
    registered the name of a native property below it. That property did not
    change, and a computed of the decorator over it would mark itself again
    without end. Any other call is a direct send. While native tracking is on,
    it commits the native node *name*, unless the library committed it where it
    stored the value (:func:`send_committed`), flushes, and delivers as a
    publication. Inside an evaluation frame it still delivers, commits nothing
    and is reported.
    """
    source = _take_source(vm, name)
    announcing = _graph_emission(vm, name)
    if announcing is not None:
        followed = _announced(vm, announcing, (name,))
        if not followed:
            deliver()
            return
        with LibraryOperation(hold=True):
            # Inside an evaluation frame the commit waits: the graph did change the value.
            graph.commit_native(followed)
            deliver()
        return
    committed = _take_committed(vm, name)
    if disposed or vm._trigger_disposed:
        return
    followed = [] if committed else _announced(vm, source, (name,))
    if not active and not followed:
        deliver()
        return
    if not committed:
        _report_in_frame(vm, name)
    held = enter_drain()
    try:
        if followed:
            graph.commit_native(followed, publication=True)
        if active:
            publish(vm, () if committed else (name,), deliver)
            return
        with LibraryOperation(hold=True):
            deliver()
    finally:
        leave_drain(held)


def commit_status(vm: ComponentVMBase, status: ConstructionStatus) -> None:
    """Commit ``status`` of *vm*, and ``is_constructed`` when it changes (R15.2).

    Call it under the lifecycle lock, right before *status* is assigned. A
    status that is assigned already commits nothing. It only marks dependents:
    a container's commit step calls it alone, and the publication of
    Constructed that follows settles them.
    """
    stored = vm._status
    if stored is status:
        return
    constructed = ConstructionStatus.CONSTRUCTED
    changes = (stored is constructed) != (status is constructed)
    _commit(vm, ("status", "is_constructed") if changes else ("status",), False)


def begin_status(vm: ComponentVMBase, status: ConstructionStatus) -> LibraryOperation:
    """Open the status transition of *vm* to *status* (R15.2): one write that holds the drain.

    Call it under the lifecycle lock, right before the status is assigned: it
    commits the change (:func:`commit_status`). :func:`end_status` closes the
    transition after the lock is released and the status is published, and
    settles. A failure of that drain goes to the stream-fed route, so an
    observer of a dependent neither fails nor rolls back the transition.
    """
    operation = LibraryOperation(hold=True, stream_fed=True)
    operation.__enter__()
    commit_status(vm, status)
    return operation


def end_status(operation: LibraryOperation) -> None:
    """Close a status transition that :func:`begin_status` opened, and settle it."""
    operation.__exit__(None, None, None)


def deliver_status(vm: ComponentVMBase, deliver: Callable[[], None]) -> None:
    """One queued status publication of *vm* (R9.8, R15.2).

    The queued announcements of *vm* go before its status message, then the
    delivery holds the drain. A failure of the drain goes to the stream-fed
    route.
    """
    graph.on_drain(lambda: _flush_and_deliver(vm, deliver, stream_fed=True))
