"""Internal: collection publication and construct walk shared by containers.

``CompositeVM`` and ``GroupVM`` keep the same collection-change delivery,
batch, auto-construct-on-add, late-child start, population-join and
construct-walk rules. Each rule has its one implementation here; the
containers' members of the same names only forward to it (spec ch. 01 §1.4,
spec/02 §6, spec/06 §5.1, spec/07).
"""

from __future__ import annotations

from collections.abc import Callable, Iterator, Mapping
from contextlib import AbstractContextManager
from threading import Lock
from typing import TYPE_CHECKING, Protocol, TypeVar

from vmx.collections._vm_collection_hub_message import collection_changed_message_for
from vmx.collections.batch import BatchUpdateHandle
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components._late_child_starts import _LateChildStage
from vmx.components.base import _ComponentVMBase
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from reactivex.subject import Subject

    from vmx.components._late_child_starts import _LateChildStarts, _LateWalk, _StartRecord
    from vmx.messages.protocols import Message
    from vmx.services.message_hub import MessageHubProto

VM = TypeVar("VM", bound=_ComponentVMBase)


class ChildContainer(Protocol[VM]):
    """The container state the shared helpers read and update."""

    _hub: MessageHubProto[Message]
    _status: ConstructionStatus
    _auto_construct_on_add: bool
    _collection_changed_subject: Subject[CollectionChangedEvent]
    _batch_depth: int
    _batch_dirty: bool
    _batch_lock: Lock
    _deferred_batch_resets: int
    _membership_transaction_active: bool
    _population_joined: list[VM] | None
    _children: list[VM]
    _member_index: dict[int, VM]
    _late_starts: _LateChildStarts

    @property
    def name(self) -> str: ...

    @property
    def _membership_gate(self) -> AbstractContextManager[object]: ...

    def snapshot(self) -> tuple[VM, ...]: ...

    def _deliver_collection_changed(self, event: CollectionChangedEvent) -> None: ...

    def _exit_batch(self) -> None: ...

    def _maybe_auto_construct(self, child: VM) -> None: ...

    def _disposal_pending_locked(self) -> bool: ...

    def _begin_membership_transaction_locked(self) -> None: ...

    def _end_membership_transaction(self, *, propagate_dispose_failure: bool = True) -> None: ...


def emit_collection_changed(container: ChildContainer[VM], event: CollectionChangedEvent) -> None:
    """Deliver *event* now, or mark an open batch dirty."""
    # reactivex raises on post-dispose on_next (rxjs/Combine no-op); a
    # collection mutation after dispose must be inert, not throw.
    if container._collection_changed_subject.is_disposed:
        return
    with container._batch_lock:
        if container._batch_depth > 0:
            container._batch_dirty = True
            return
    container._deliver_collection_changed(event)


def deliver_collection_changed(
    container: ChildContainer[VM], event: CollectionChangedEvent
) -> None:
    """Deliver one committed change locally, then publish it on the hub.

    Local subscribers see the event first; exactly one
    ``CollectionChangedMessage`` sent by the container then follows on its
    hub (spec ch. 01 §1.4, ADR-0142). Every caller has already released
    the membership gate, and publication uses the hub's ordinary ``send``,
    so a hub transaction defers it. A failing local subscriber does not
    suppress the hub message for the committed change; the first failure
    is re-raised afterwards. A container disposed before or during local
    delivery publishes nothing. So does one whose disposal a local
    subscriber requested, also when that disposal is deferred (ADR-0190).
    """
    subject = container._collection_changed_subject
    first_error: BaseException | None = None
    try:
        subject.on_next(event)
    except BaseException as error:
        first_error = error
    with container._membership_gate:
        disposal_pending = container._disposal_pending_locked()
    if not (subject.is_disposed or subject.is_stopped or disposal_pending):
        try:
            container._hub.send(collection_changed_message_for(container, container.name, event))
        except BaseException as error:
            if first_error is None:
                first_error = error
    if first_error is not None:
        raise first_error


def enter_batch(container: ChildContainer[VM]) -> BatchUpdateHandle:
    """Open one batch level; disposing the handle closes it once."""
    with container._batch_lock:
        container._batch_depth += 1
    return BatchUpdateHandle(container)


def exit_batch(container: ChildContainer[VM]) -> None:
    """Close one batch level; the outermost close of a dirty batch emits one reset.

    The Reset is raised while the membership transaction is held (ADR-0266).
    The outermost close opens that transaction when none is open and ends it
    after the publication. When another transaction is open, the Reset is
    deferred: that transaction's end raises it before it releases the
    transaction (see ``claim_deferred_batch_reset``).
    """
    with container._batch_lock:
        container._batch_depth -= 1
        emit_reset = (
            container._batch_depth == 0
            and container._batch_dirty
            and not container._collection_changed_subject.is_disposed
        )
        if emit_reset:
            container._batch_dirty = False
    if not emit_reset:
        return
    with container._membership_gate:
        if container._membership_transaction_active:
            container._deferred_batch_resets += 1
            return
        # A requested disposal admits no transaction. Its Reset stays local,
        # and the hub suppresses it as for any other change (ADR-0190).
        opened = not container._disposal_pending_locked()
        if opened:
            container._begin_membership_transaction_locked()
    if not opened:
        container._deliver_collection_changed(CollectionChangedEvent(action="reset"))
        return
    succeeded = False
    try:
        container._deliver_collection_changed(CollectionChangedEvent(action="reset"))
        succeeded = True
    finally:
        container._end_membership_transaction(propagate_dispose_failure=succeeded)


def claim_deferred_batch_reset(container: ChildContainer[VM]) -> bool:
    """Claim one batch Reset that a completion deferred behind the transaction.

    The caller holds the membership gate, and it releases the transaction in
    the same gated section once no claim is left. A completion that arrives
    after that section finds the transaction released and opens its own
    (ADR-0266).
    """
    if container._deferred_batch_resets == 0:
        return False
    container._deferred_batch_resets -= 1
    return True


def maybe_auto_construct(container: ChildContainer[VM], child: VM) -> None:
    """Construct an added *child* when auto-construct-on-add applies."""
    if not container._auto_construct_on_add:
        return
    # While Constructing, only an add with a start record starts its
    # child; any other child is in the construct walk's snapshot.
    if container._status != ConstructionStatus.CONSTRUCTED:
        return
    if child.status == ConstructionStatus.CONSTRUCTED:
        return
    child.construct()


def attach_late_start_locked(container: ChildContainer[VM], child: VM) -> _StartRecord | None:
    """Called under the gate as an add attaches *child*.

    An add that will auto-start the child while the container is
    Constructing registers a start record the construct walk waits on.
    """
    return container._late_starts.attach_locked(
        child,
        will_start=container._auto_construct_on_add
        and container._status is ConstructionStatus.CONSTRUCTING,
    )


def auto_construct_attached(
    container: ChildContainer[VM], child: VM, record: _StartRecord | None
) -> None:
    """The add's auto-construct of a child it attached with *record*."""
    if record is None:
        container._maybe_auto_construct(child)
        return
    # The construct walk never starts a late child; it waits for this
    # attempt, then joins the child (spec/06 §5.1). The add marks the record
    # done only after it ends its membership transaction, on success and on
    # failure (``finish_add_start``, ADR-0218). After a failure, the walk
    # then resumes only after the child left the container (ADR-0186).
    try:
        container._late_starts.probe(child, _LateChildStage.ATTACHED)
        if child.status is ConstructionStatus.DESTRUCTED:
            start_unless_constructing(child)
    finally:
        if container._status is not ConstructionStatus.CONSTRUCTING:
            container._late_starts.remove(child, record)


def start_unless_constructing(child: VM) -> None:
    """Construct *child*, unless another caller started its construct meanwhile.

    The construct walk may start a child that this add attached before the
    walk's snapshot. When it does so between the add's status read and this
    call, the add leaves the construct to the walk and does not wait for it
    (spec/06 §5.1, ADR-0218). A child whose own construction fails still
    fails the add.
    """
    try:
        child.construct()
    except StatusTransitionError:
        if child._join_raced_transition(construct=True) is None:
            raise


def finish_add_start(record: _StartRecord | None) -> None:
    """Mark an add's start attempt done, after the add ended its transaction.

    Call it after ``_end_membership_transaction``, on success and on
    failure (ADR-0218). A walk that waits on the attempt resumes only then,
    so the container publishes Constructed outside this add's transaction.
    After a failure, the undo counts as a removal (ADR-0186): the walk reads
    the child as a non-member and does not join it.
    """
    if record is not None:
        record.mark_done()


def compensate_auto_construct(
    child: VM, original_status: ConstructionStatus | None
) -> BaseException | None:
    """Return a child that a failed attempt auto-constructed to Destructed.

    Only a child that was Destructed before the attempt is compensated
    (spec/06 §4.2). A Constructed child is destructed now, and the failure
    of that call is returned. A child whose construct is still in flight (a
    background child) is not waited for. Once its construct settles at
    Constructed with no parent, it is destructed. The failed operation does
    not report a failure of that later call (ADR-0218).
    """
    if original_status is not ConstructionStatus.DESTRUCTED:
        return None
    if child.status is ConstructionStatus.CONSTRUCTED:
        try:
            child.destruct()
        except BaseException as error:
            return error
        return None
    if child.status is ConstructionStatus.CONSTRUCTING:
        settled = child._join_transition_future(construct=True)

        def destruct_if_detached(_: object) -> None:
            # A failure of this call reaches the future's callback logger,
            # not the failed operation.
            if child.status is ConstructionStatus.CONSTRUCTED and child._parent is None:
                child.destruct()

        settled.add_done_callback(destruct_if_detached)
    return None


def is_indexed_member(member_index: Mapping[int, _ComponentVMBase], child: object) -> bool:
    """Whether *child* is the member that *member_index* holds for its identity.

    A container's identity index maps the ``id`` of each member's ownership
    identity to that member (#2503). Identities are unique among members, so
    one key lookup finds the only member that *child* can be, and the
    reference comparison decides. The caller holds the membership gate.
    """
    if not isinstance(child, _ComponentVMBase):
        return False
    return member_index.get(id(child._ownership_identity)) is child


def is_member(container: ChildContainer[VM], child: object) -> bool:
    """Whether *child* is a member now, read under the membership gate.

    The construct walk counts members only: it reads this before it starts
    or joins a child, and again after the child settles (ADR-0186).
    """
    with container._membership_gate:
        return is_indexed_member(container._member_index, child)


def join_if_pending(container: ChildContainer[VM], child: VM) -> None:
    """Record a child population left pending: the child walk joins it."""
    joined = container._population_joined
    if joined is not None and child.status not in (
        ConstructionStatus.CONSTRUCTED,
        ConstructionStatus.DISPOSED,
    ):
        joined.append(child)


def construct_walk(
    container: ChildContainer[VM],
    joined: list[VM],
    visited: dict[int, VM],
    walk: _LateWalk,
) -> Iterator[VM]:
    """Yield the construct walk's children, extended by late additions.

    The membership snapshot comes first. With auto-construct-on-add, each
    child added while the walk runs follows when its add registered a
    start record in this walk's scope: it is joined like a population
    child after that add's start attempt. The walk never starts a late child;
    one without a record was not started by an add, so it is skipped. The
    scope stays open after the last scan: ``_seal_or_next_late`` joins a
    child added after it, then commits Constructed under the membership
    gate and ends the scope; a failed walk ends it from ``_on_construct``
    (spec/02 §6, spec/06 §5.1). The walk skips a yielded child that is no
    longer a member (ADR-0186).
    """
    snapshot = list(container.snapshot())
    # Keyed by id but holding each child, so a freed child's id is never
    # reused by a new member while this walk runs.
    visited.update((id(child), child) for child in snapshot)
    yield from snapshot
    if not container._auto_construct_on_add:
        walk.end()
        return
    while True:
        late = next((c for c in container.snapshot() if visited.get(id(c)) is not c), None)
        if late is None:
            return
        visited[id(late)] = late
        if walk.take(late):
            joined.append(late)
            yield late


def seal_or_next_late(
    container: ChildContainer[VM],
    joined: list[VM],
    visited: dict[int, VM],
    walk: _LateWalk,
    commit: Callable[[], None],
) -> VM | None:
    """The construct walk's commit step (spec/02 §6, spec/06 §5.1).

    Under the membership gate, return the next unvisited member that an
    add started (it has a start record in this walk's scope), which the
    walk then joins. Without one, ``commit`` the Constructed state in the
    same gated section, so an add reads either Constructing (and is joined)
    or Constructed, then end the walk's scope. ``commit`` is bound to the
    hook that started this walk (ADR-0186).
    """
    container._late_starts.probe(container, _LateChildStage.SEALING)
    with container._membership_gate:
        for child in container._children:
            if visited.get(id(child)) is child:
                continue
            visited[id(child)] = child
            if walk.take(child):
                joined.append(child)
                return child
        commit()
    walk.end()
    return None
