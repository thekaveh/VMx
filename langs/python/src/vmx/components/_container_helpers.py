"""Internal: collection publication and construct walk shared by containers.

``CompositeVM`` and ``GroupVM`` keep the same collection-change delivery,
batch, auto-construct-on-add, late-child start, population-join and
construct-walk rules. Each rule has its one implementation here; the
containers' members of the same names only forward to it (spec ch. 01 §1.4,
spec/02 §6, spec/06 §5.1, spec/07).
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Iterator, Mapping, Sequence
from contextlib import AbstractContextManager
from threading import Condition, Lock, get_ident
from typing import TYPE_CHECKING, Protocol, TypeVar, cast

from vmx._first_failure import run_every_step
from vmx._reactive import native as _native
from vmx._reactive.activation import activate_attached
from vmx._refusals import container_disposing, transaction_in_progress
from vmx._subscriber_failures import log_stream_fed_failure
from vmx._wait_for_graph import WAITS
from vmx.collections._vm_collection_hub_message import collection_changed_message_for
from vmx.collections.batch import BatchUpdateHandle
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components._late_child_starts import _LateChildStage
from vmx.components._ownership import (
    _begin_parent_transfer,
    _commit_parent_transfer,
    _ownership_reservation_batch,
    _ParentCompositeVM,
    _ParentTransfer,
)
from vmx.components.base import (
    _ComponentVMBase,
    _enter_selection_scope,
    _leave_selection_scope,
)
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from reactivex.subject import Subject

    from vmx.components._late_child_starts import _LateChildStarts, _LateWalk, _StartRecord
    from vmx.messages.protocols import Message
    from vmx.services.message_hub import MessageHubProto

_logger = logging.getLogger(__name__)

VM = TypeVar("VM", bound=_ComponentVMBase)
T = TypeVar("T")
# Contravariant: a method that takes a child sequence is what the protocol needs.
VM_IN = TypeVar("VM_IN", bound=_ComponentVMBase, contravariant=True)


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
    _membership_transaction_owner: int | None
    _membership_condition: Condition
    _dispose_requested: bool
    _dispose_deferred: bool
    _populated: bool
    _population_joined: list[VM] | None
    _children: list[VM]
    _member_index: dict[int, VM]
    _late_starts: _LateChildStarts
    # The stable ``vmx_channel`` of a deferred Reset failure on a failure path (ADR-0408).
    _collection_changed_channel: str
    _reactive_activated: bool
    _reactive_disposal_started: bool

    @property
    def name(self) -> str: ...

    @property
    def status(self) -> ConstructionStatus: ...

    @property
    def _membership_gate(self) -> AbstractContextManager[object]: ...

    def snapshot(self) -> tuple[VM, ...]: ...

    def _deliver_collection_changed(self, event: CollectionChangedEvent) -> None: ...

    def _exit_batch(self) -> None: ...

    def _maybe_auto_construct(self, child: VM) -> None: ...

    def _disposal_pending_locked(self) -> bool: ...

    def _transaction_ending_locked(self) -> None: ...

    def _dispose_gate_open_locked(self) -> bool: ...

    def dispose(self) -> None: ...


class AdmissionStaging(Protocol[VM_IN]):
    """The composite's admission staging (spec/06 §4.3), which an attach stages and admits."""

    def _stage_admission_locked(self, children: Sequence[VM_IN]) -> None: ...

    def _unstage_admission_locked(self) -> None: ...

    def _admit_after_transfer_commit(self) -> None: ...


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

    While native tracking is on, the delivery is a publication of the
    container: its queued announcements go first, and the local event and the
    hub message hold the drain (R9.8, R15.2). The change committed the
    membership node where it changed the children list (``index_add``).
    """
    if _native.active:
        _native.publish(_as_vm(container), (), lambda: _deliver(container, event))
        return
    _deliver(container, event)


def _deliver(container: ChildContainer[VM], event: CollectionChangedEvent) -> None:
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

    While native tracking is on, the outermost close is one library operation,
    with or without a Reset: it settles the native commits of the mutations
    made inside the batch (R15.2).
    """
    with container._batch_lock:
        container._batch_depth -= 1
        outermost = container._batch_depth == 0
        emit_reset = (
            outermost
            and container._batch_dirty
            and not container._collection_changed_subject.is_disposed
        )
        if emit_reset:
            container._batch_dirty = False
    if outermost and _native.active:
        _native.run(None, lambda: _close_batch(container, emit_reset))
    else:
        _close_batch(container, emit_reset)


def _close_batch(container: ChildContainer[VM], emit_reset: bool) -> None:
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
            begin_membership_transaction_locked(container)
    if not opened:
        container._deliver_collection_changed(CollectionChangedEvent(action="reset"))
        return
    succeeded = False
    try:
        container._deliver_collection_changed(CollectionChangedEvent(action="reset"))
        succeeded = True
    finally:
        end_membership_transaction(container, propagate_dispose_failure=succeeded)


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


def require_child_admission(container: ChildContainer[VM]) -> None:
    if container._dispose_requested or container._dispose_deferred:
        raise container_disposing()
    if container._membership_transaction_active:
        raise transaction_in_progress()


def begin_membership_transaction_locked(container: ChildContainer[VM]) -> None:
    """Open the membership transaction; the caller holds the membership gate."""
    require_child_admission(container)
    container._membership_transaction_active = True
    container._membership_transaction_owner = get_ident()
    WAITS.acquire(container._membership_gate, get_ident())
    # The transaction is a selection-input scope (ADR-0242). Its end closes it.
    _enter_selection_scope()


def release_membership_transaction_locked(container: ChildContainer[VM]) -> None:
    container._membership_transaction_active = False
    container._membership_transaction_owner = None
    WAITS.release(container._membership_gate)
    container._membership_condition.notify_all()


def wait_for_foreign_transaction_locked(container: ChildContainer[VM]) -> bool:
    """Wait while another thread owns the membership transaction (ADR-0122).

    A wait that would close a wait-for cycle records the disposal for the
    transaction owner instead, which disposes this container when its
    transaction ends (ADR-0153). Return False when the caller has nothing
    left to do.
    """
    caller = get_ident()
    while (
        container._membership_transaction_active
        and container._membership_transaction_owner != caller
    ):
        if not WAITS.try_begin_wait(container._membership_gate, caller):
            container._dispose_deferred = True
            return False
        try:
            container._membership_condition.wait()
        finally:
            WAITS.end_wait(caller)
        if container._dispose_requested:
            return False
    return True


def require_transaction_can_continue_locked(container: ChildContainer[VM]) -> None:
    if container._dispose_requested or container._dispose_deferred:
        raise container_disposing()


def begin_membership_transaction(container: ChildContainer[VM]) -> None:
    with container._membership_gate:
        begin_membership_transaction_locked(container)


def end_membership_transaction(
    container: ChildContainer[VM], *, propagate_dispose_failure: bool = True
) -> None:
    """End the transaction and run a deferred dispose().

    The caller passes whether its operation succeeded as an explicit flag.
    ``sys.exc_info()`` cannot tell: it also reports an exception that a
    caller frame handles, such as an ``except`` block or the child walk
    around an on_destruct hook (#1152). A failed operation keeps its own
    error as the first failure (spec/06 §4.2).

    A batch Reset deferred behind this transaction is raised first, while
    the transaction is still held (ADR-0266). A failure of that Reset is
    raised only when the operation succeeded, as a deferred dispose is. On a
    failure path the operation's own error is raised, and the Reset failure
    is logged on the stream-fed route instead (spec/03 §3.6 rule 4, ADR-0408).
    The container's hooks run under the gate: ``_transaction_ending_locked``
    before each release attempt, and ``_dispose_gate_open_locked`` decides
    whether a deferred dispose runs after the release (spec/06 §4.2, #1064).
    """
    reset_failure: BaseException | None = None
    while True:
        with container._membership_condition:
            container._transaction_ending_locked()
            if not claim_deferred_batch_reset(container):
                release_membership_transaction_locked(container)
                # The deferral stays set until dispose() admits it, so no transaction
                # or selection starts between this release and dispose() (#1064, #1153).
                dispose = container._dispose_deferred and container._dispose_gate_open_locked()
                break
        try:
            container._deliver_collection_changed(CollectionChangedEvent(action="reset"))
        except BaseException as error:
            if not propagate_dispose_failure:
                log_stream_fed_failure(
                    _logger,
                    container._collection_changed_channel,
                    "%s deferred Reset failed after the operation failed; logging per ADR-0408",
                    container._collection_changed_channel,
                )
            elif reset_failure is None:
                reset_failure = error
    # Closes the scope after the gate is released: a queued Select and
    # Deselect notification runs with no container lock held (ADR-0242).
    try:
        _leave_selection_scope()
    finally:
        if dispose:
            try:
                container.dispose()
            except BaseException:
                if propagate_dispose_failure:
                    raise
    if reset_failure is not None and propagate_dispose_failure:
        raise reset_failure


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


# Every write to the children list calls one of the three index helpers below
# under the membership gate, in the same locked section. While native tracking is
# on, each also commits the membership node there: ``count``, ``len()``,
# iteration, item access, ``in`` and ``snapshot()`` read it (R15.1). It only
# marks; the library operation around the change settles (R15.2).


def index_add(container: ChildContainer[VM], child: VM) -> None:
    """Record *child* in the member index. The caller holds the membership gate (#2503)."""
    container._member_index[id(child._ownership_identity)] = child
    if _native.active:
        _native.commit(_as_vm(container), "count")


def index_remove(container: ChildContainer[VM], child: VM) -> None:
    key = id(child._ownership_identity)
    if container._member_index.get(key) is child:
        del container._member_index[key]
    if _native.active:
        _native.commit(_as_vm(container), "count")


def index_clear(container: ChildContainer[VM]) -> None:
    cleared = bool(container._member_index)
    container._member_index.clear()
    if cleared and _native.active:
        _native.commit(_as_vm(container), "count")


def _as_vm(container: ChildContainer[VM]) -> _ComponentVMBase:
    """Every container is a view-model; the protocol only names what the helpers use."""
    return cast(_ComponentVMBase, container)


def run_mutation(container: ChildContainer[VM], operation: str | None, fn: Callable[[], T]) -> T:
    """Run *fn* as one library mutation of *container* (R5.7, R15.2). Native tracking is on.

    With an *operation* name it raises ``ReactiveWriteError`` inside an
    evaluation frame, before anything changes. It runs untracked. Inside an
    open batch its native commits keep reads fresh and settle when the batch
    closes, or with a write that settles before.
    """
    with container._batch_lock:
        batched = container._batch_depth > 0
    return _native.run(operation, fn, batched=batched)


def remove_member_locked(container: ChildContainer[VM], child: VM) -> None:
    """Remove *child* by identity (``list.remove`` compares with ``==``)."""
    position = next(i for i, member in enumerate(container._children) if member is child)
    del container._children[position]
    index_remove(container, child)


def attach_members(
    container: ChildContainer[VM],
    parent: _ParentCompositeVM,
    children: Sequence[VM],
    *,
    place_locked: Callable[[], list[Callable[[], None]]],
    start: Callable[[VM, _StartRecord | None], None],
    late_start: bool,
    admission: AdmissionStaging[VM] | None = None,
    undo_locked: Callable[[VM], None] | None = None,
) -> None:
    """Attach *children* as one membership transaction, then publish the change.

    This is the one attach body of both containers (spec/06 §4.2-4.3, spec/07
    §1.1, ADR-0218). Under the membership gate, ``place_locked`` places the
    children and returns the publication steps of the committed change. Its
    ``admission`` (composite only) is staged after the placement and admitted
    after the transfers commit. ``start`` then runs for each child, outside
    the gate. With ``late_start``, each child also gets an add start record
    in the placement's gated section (single attaches only).

    On failure, each attempted child is undone under the gate, by
    ``undo_locked`` or by removing it, and compensated (ADR-0218). Then the
    staged transfers roll back. The publication steps run after the commit,
    and every one runs even when an earlier one raises (#727).

    Once the attach committed, an activated container activates the children
    after its transaction ended, also when a publication step raised
    (registered reactive state, R4.2 c).
    """
    begin_membership_transaction(container)
    # Set once this attempt placed the children. A refused attach can leave a
    # child that is already a member of this container, and it is not undone.
    placed = False
    statuses: list[ConstructionStatus] = []
    transfers: list[_ParentTransfer] = []
    records: list[_StartRecord | None] = [None] * len(children)
    committed = False
    succeeded = False
    try:
        with _ownership_reservation_batch(children):
            for child in children:
                statuses.append(child.status)
                transfers.append(_begin_parent_transfer(child, parent))
        with container._membership_gate:
            require_transaction_can_continue_locked(container)
            publication = place_locked()
            placed = True
            if admission is not None:
                admission._stage_admission_locked(children)
            if late_start:
                for index, child in enumerate(children):
                    records[index] = attach_late_start_locked(container, child)
        for child, record in zip(children, records, strict=True):
            start(child, record)
        with container._membership_gate:
            require_transaction_can_continue_locked(container)
    except BaseException as original_error:
        compensation_error: BaseException | None = None
        for index in reversed(range(len(statuses))):
            child = children[index]
            with container._membership_gate:
                if placed and is_indexed_member(container._member_index, child):
                    if undo_locked is None:
                        remove_member_locked(container, child)
                        # Detached first: a deferred compensation destructs only a
                        # child with no parent (ADR-0218 rule 7).
                        if child._parent is parent:
                            child._set_parent(None)
                    else:
                        undo_locked(child)
                container._late_starts.remove(child, records[index])
            error = compensate_auto_construct(child, statuses[index])
            if compensation_error is None:
                compensation_error = error
        if admission is not None:
            with container._membership_gate:
                admission._unstage_admission_locked()
        for transfer in reversed(transfers):
            transfer.rollback()
        if compensation_error is not None:
            raise compensation_error from original_error
        raise
    else:
        committed = True
        commit_error: BaseException | None = None
        for transfer in transfers:
            commit_failure = _commit_parent_transfer(transfer)
            if commit_error is None:
                commit_error = commit_failure
        if admission is not None:
            admission._admit_after_transfer_commit()

        def raise_commit_error() -> None:
            if commit_error is not None:
                raise commit_error

        # The change is committed: every publication step runs even when an
        # earlier one raises, and the first failure is re-raised (#727, #1054).
        run_every_step(raise_commit_error, *publication)
        succeeded = True
    finally:
        try:
            end_membership_transaction(container, propagate_dispose_failure=succeeded)
        finally:
            try:
                if committed:
                    activate_attached(container, children)
            finally:
                # After the transaction ends (ADR-0218).
                for record in records:
                    finish_add_start(record)


def publish_population_add(container: ChildContainer[VM], child: VM) -> None:
    """Publish the add of a population child, unless it is no longer a member (spec/06 §4.3)."""
    with container._membership_gate:
        index = next(
            (i for i, candidate in enumerate(container._children) if candidate is child),
            -1,
        )
    if index >= 0:
        emit_collection_changed(
            container,
            CollectionChangedEvent(action="add", new_items=(child,), new_index=index),
        )


def attach_population(
    container: ChildContainer[VM],
    parent: _ParentCompositeVM,
    children: Sequence[VM],
    *,
    admission: AdmissionStaging[VM] | None,
    on_hooks_started: Callable[[], None] | None = None,
) -> None:
    """Attach one factory population as an all-or-nothing transaction (ADR-0173).

    Until the population commits, its candidates are not members for
    selection: the composite's admission staging keeps them unselectable
    (spec/06 §4.3). The population sets ``_populated`` after the commit, and
    publishes each child that is still a member. ``on_hooks_started`` runs
    before the first child's lifecycle hook, so a caller can tell whether a
    failure came before any hook ran.
    """

    def mark_populated() -> None:
        container._populated = True

    def place_locked() -> list[Callable[[], None]]:
        for child in children:
            container._children.append(child)
            index_add(container, child)
            child._set_parent(parent)
        return [
            mark_populated,
            *((lambda child=child: publish_population_add(container, child)) for child in children),
        ]

    def start(child: VM, _record: _StartRecord | None) -> None:
        if on_hooks_started is not None:
            on_hooks_started()
        # Populate the complete snapshot before invoking any child hook, but
        # never run user lifecycle code while holding the gate.
        if (
            container.status is ConstructionStatus.CONSTRUCTING
            and child.status is not ConstructionStatus.CONSTRUCTED
        ):
            child.construct()
            # A child population left pending is joined, never restarted.
            join_if_pending(container, child)
        else:
            maybe_auto_construct(container, child)

    def attach() -> None:
        attach_members(
            container,
            parent,
            children,
            place_locked=place_locked,
            start=start,
            late_start=False,
            admission=admission,
        )

    # R15.2: while native tracking is on, a population is one write. It runs inside a
    # construct hook, so a failure of its drain goes to the stream-fed route, as a
    # status transition's does: a failing observer of a dependent fails no construct.
    if _native.active:
        _native.run(None, attach, stream_fed=True)
    else:
        attach()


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
