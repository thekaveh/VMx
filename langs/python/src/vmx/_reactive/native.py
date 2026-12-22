"""Native nodes and library operations of the view-model classes (proposal phase 3a).

The rules are R5.7 and R5.8 (library operations run untracked and are refused
inside evaluation frames), R9.5 and R9.8 (producer order, also before Disposed),
R15.1 (native nodes), R15.2 (state first, the publication hold, one write per
library mutation and per status transition) and R16.7.

Everything here runs only while the internal switch is on
(:func:`_set_native_tracking`, proposal §7.1). It is off by default, and the
view-model classes check :data:`active` before they call anything below, so
with the switch off they run exactly as before. #2168 turns it on.

Each view-model's native nodes live in the ``natives`` table of its record
(``VMState``), keyed by property name. A node is made at the first read of its
property inside a frame, so a commit of a property that no frame read costs one
lookup. A forwarding decorator forwards these properties, so the nodes belong to
the canonical identity. The Disposed publication drops the table (#2149 moves
the drop into the graph release of R17.1).
"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import TYPE_CHECKING, TypeVar

from vmx._reactive import graph
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import LibraryOperation, ReactiveNode
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx._reactive.registration import VMState
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")

#: The internal switch of native tracking (proposal §7.1): off by default.
active = False


def _set_native_tracking(enabled: bool) -> None:
    """Turn native tracking on or off. Until #2168, only tests turn it on."""
    global active
    active = enabled


# ── Native nodes (R15.1) ─────────────────────────────────────────────────────


def track(vm: ComponentVMBase, name: str) -> None:
    """Record a read of the native node *name* of *vm* in the running frame (R15.1, R5.1).

    The node is made at the first such read. Outside every frame, and once
    the view-model published Disposed (R5.6), nothing is recorded and nothing
    is made.
    """
    if not graph.is_tracking():
        return
    identity = vm._ownership_identity
    if identity._status is ConstructionStatus.DISPOSED:
        return
    state = identity._reactive_state
    if state is None:
        # Imported here: the registration module imports the hub, which imports this one.
        from vmx._reactive.registration import state_of

        state = state_of(identity)
    natives = state.natives
    if natives is None:
        natives = state.natives = {}
    node = natives.get(name)
    if node is None:
        node = natives[name] = ReactiveNode("native", state, name, 0)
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
    """The library send that runs on this thread for a node the library committed."""

    def __init__(self) -> None:
        #: ``(identity, name)``: the helper or local raise of *name* that the library calls
        #: now commits nothing more (R15.2); None otherwise.
        self.committed: tuple[object, str] | None = None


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
    """A lifecycle call inside a frame (R5.7): refused inside an evaluation frame, else untracked.

    It opens no library operation: each status transition is its own.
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


def publish(vm: ComponentVMBase, names: tuple[str, ...], deliver: Callable[[], object]) -> None:
    """A library send of *vm* outside the graph (R9.8, R15.2).

    The native nodes *names*, whose state the caller stored, commit first; then
    the producer flush, whose observers read them fresh; then *deliver* runs as
    a publication that holds the drain, untracked (R5.8). Inside an evaluation
    frame the commit marks nothing (R16.7).
    """
    if names:
        _commit(vm, names, True)
    flush(vm)
    with LibraryOperation(hold=True):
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


def _graph_emission(vm: ComponentVMBase, name: str) -> bool:
    """True when this helper call is the graph's own announcement of *name* (R8.3); it is taken.

    The node of a registered name belongs to the record of *vm* or of a decorator
    of it; a node of another owner is matched by its name alone.
    """
    node = graph.current_emission()
    if node is None or node.name != name:
        return False
    identity = getattr(node.owner, "identity", None)
    if identity is not None and identity is not vm._ownership_identity:
        return False
    graph.end_emission()
    return True


def notify(vm: ComponentVMBase, name: str, deliver: Callable[[ComponentVMBase, str], None]) -> None:
    """The helper ``_notify_property_changed`` of *vm* (R8.3, R9.8, R15.2, R16.7).

    The graph's own announcement is delivered as it is: no commit and no
    flush. Any other call is a direct send: it commits the native node *name*,
    unless the library committed it where it stored the value
    (:func:`send_committed`), flushes, and delivers as a publication. Inside an
    evaluation frame it still delivers, commits nothing and is reported.
    """
    if _graph_emission(vm, name):
        deliver(vm, name)
        return
    commit = not _take_committed(vm, name)
    if vm._status is ConstructionStatus.DISPOSED or vm._trigger_disposed:
        return
    _report_in_frame(vm, name)
    publish(vm, (name,) if commit else (), lambda: deliver(vm, name))


def raise_local(vm: ComponentVMBase, name: str, emit: Callable[[], None]) -> None:
    """The local-only raise of *vm* (R9.8, R15.2): as the helper, with the local half only.

    The raises of a status transition commit nothing more: the transition
    committed ``status`` and ``is_constructed`` (:func:`send_committed`).
    """
    commit = not _take_committed(vm, name)
    if vm._trigger_disposed:
        return
    if commit:
        _report_in_frame(vm, name)
    publish(vm, (name,) if commit else (), emit)


def begin_status(vm: ComponentVMBase, status: ConstructionStatus) -> LibraryOperation:
    """Open the status transition of *vm* to *status* (R15.2): one write that holds the drain.

    Call it under the lifecycle lock, right before the status is assigned. It
    commits ``status``, and ``is_constructed`` when it changes. A container's
    commit step assigns Constructed before it is published and commits nothing
    there, so a change from either the stored or the published status counts:
    a computed may have read either. :func:`end_status` closes the transition
    after the lock is released and the status is published, and settles. A
    failure of that drain goes to the stream-fed route, so an observer of a
    dependent neither fails nor rolls back the transition.
    """
    operation = LibraryOperation(hold=True, stream_fed=True)
    operation.__enter__()
    constructed = ConstructionStatus.CONSTRUCTED
    stored = vm._status
    before = (
        (ConstructionStatus.CONSTRUCTING, stored)
        if vm._construct_publication_pending
        else (stored,)
    )
    names: list[str] = []
    if any(old is not status for old in before):
        names.append("status")
    if any((old is constructed) != (status is constructed) for old in before):
        names.append("is_constructed")
    if names:
        _commit(vm, tuple(names), False)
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
    flush(vm)
    with LibraryOperation(hold=True, stream_fed=True):
        deliver()
