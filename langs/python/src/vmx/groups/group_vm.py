"""GroupVM — ordered peer-child container with no selection slot.

GroupVM<VM> is a container of peers: an ordered list of child VMs with no
``current`` selection and no child-navigation commands. It is identical to
CompositeVM minus the Current slot and minus selection-related members.

Children ARE constructed/destructed in concert (parallel within synchronous
execution), matching CompositeVM's orchestration contract.

See spec/07-group-vm.md.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator
from functools import partial
from threading import Condition, Lock, RLock, get_ident
from typing import Generic, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase
from reactivex.subject import Subject
from typing_extensions import deprecated

from vmx._first_failure import run_every_step
from vmx._indexes import _reject_bool_index
from vmx._late_subscription import completes_after_dispose
from vmx._refusals import child_is_none, container_disposing, transaction_in_progress
from vmx._renamed_keywords import resolve_optional
from vmx._subscriber_failures import FanOutSubject
from vmx._wait_for_graph import WAITS
from vmx.collections import BatchUpdateHandle, CollectionChangedEvent
from vmx.components._container_helpers import (
    attach_late_start_locked,
    auto_construct_attached,
    claim_deferred_batch_reset,
    compensate_auto_construct,
    construct_walk,
    deliver_collection_changed,
    emit_collection_changed,
    enter_batch,
    exit_batch,
    finish_add_start,
    is_indexed_member,
    is_member,
    join_if_pending,
    maybe_auto_construct,
    seal_or_next_late,
)
from vmx.components._late_child_starts import (
    _LateChildStarts,
    _LateWalk,
    _StartRecord,
)
from vmx.components.base import (
    _begin_parent_transfer,
    _commit_parent_transfer,
    _ComponentVMBase,
    _enter_selection_scope,
    _leave_selection_scope,
    _ownership_reservation_batch,
    _ParentCompositeVM,
    _ParentTransfer,
)
from vmx.components.child_order import ChildOrder, _in_destruct_order, _require_child_order
from vmx.components.protocols import ViewModelType
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

VM = TypeVar("VM", bound=_ComponentVMBase)


# ---------------------------------------------------------------------------
# GroupVM[VM]
# ---------------------------------------------------------------------------


class GroupVM(Generic[VM], _ComponentVMBase):
    """Ordered peer-child container viewmodel.

    Children are added via the builder's ``children`` factory (evaluated lazily
    on the first ``construct()``) or by calling ``add()`` / ``insert()``
    manually before construction.

    Key differences from CompositeVM:
    - No ``current`` property.
    - No ``select_next_command`` / ``select_previous_command`` for navigating
      children (children are peers — these commands are always-False no-ops
      inherited from the ComponentVMProto baseline in ``_ComponentVMBase``).
    - No ``select_component`` / ``deselect_component`` / ``can_select_component``.
    - ``select_command`` / ``deselect_command`` ARE present (operate on the
      group's own selection within its parent).

    Implements ``MutableSequence``-like interface: ``__getitem__``, ``__setitem__``,
    ``__delitem__``, ``__len__``, ``__iter__``, ``__contains__``, ``insert``,
    ``append`` / ``add``, ``remove``, ``remove_at`` / ``__delitem__``, ``clear``.

    Observable ``on_collection_changed`` emits :class:`CollectionChangedEvent`
    on every structural change.

    Type identifier: ``ViewModelType.GROUP``.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        auto_construct_on_add: bool = False,
        children: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    @overload
    @deprecated("children_factory is deprecated; use children (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        auto_construct_on_add: bool = False,
        children_factory: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        auto_construct_on_add: bool = False,
        children: Callable[[], Iterable[VM]] | None = None,
        children_factory: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None:
        resolved_children = resolve_optional(
            "GroupVM", "children", children, "children_factory", children_factory
        )
        # Checked before any state exists: an unknown order is a caller error.
        _require_child_order(destruct_order)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
            on_construct=on_construct,
            on_destruct=on_destruct,
        )
        self._auto_construct_on_add: bool = auto_construct_on_add
        # Fixed at build time: the destruct walk and dispose cascade order (ADR-0161).
        self._destruct_order: ChildOrder = destruct_order
        self._children: list[VM] = []
        # The identity index of _children (#2503): each member, keyed by the id
        # of its ownership identity. Every write to _children updates it under
        # the membership gate (_index_add, _index_remove, _index_clear).
        self._member_index: dict[int, VM] = {}
        self._children_factory: Callable[[], Iterable[VM]] | None = resolved_children
        self._populated: bool = False
        # Collects the children population started constructing (see _on_construct).
        self._population_joined: list[VM] | None = None
        self._batch_depth: int = 0
        self._batch_dirty: bool = False
        # Guards the depth and the dirty flag; never held while delivering.
        self._batch_lock: Lock = Lock()
        # Batch Resets deferred behind an open membership transaction (ADR-0266).
        self._deferred_batch_resets: int = 0
        self._dispose_requested: bool = False
        self._dispose_deferred: bool = False
        self._membership_transaction_active: bool = False
        self._membership_transaction_owner: int | None = None
        self._membership_gate = RLock()
        # Start records of the children an auto-construct add attaches while
        # Constructing; the construct walk waits on them (spec/06 §5.1).
        self._late_starts = _LateChildStarts()
        self._membership_condition = Condition(self._membership_gate)

        # Observable collection-change stream.
        self._collection_changed_subject: Subject[CollectionChangedEvent] = FanOutSubject()

        # Single cached parent adaptor reused for every child op (VMX-077):
        # a fresh _GroupParent per add/insert was wasteful and gave children an
        # unstable parent identity. Lazily created on first use.
        self._group_parent: _GroupParent[VM] | None = None

    # ── ViewModelType ────────────────────────────────────────────────────────

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.GROUP

    # ── Collection-change observable ─────────────────────────────────────────

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        """Observable that emits :class:`CollectionChangedEvent` on structural changes.

        The backing Subject is sealed behind ``as_observable`` so external
        callers can only subscribe — never ``on_next``/``dispose`` the internal
        stream. The public type is ``Observable`` (was ``Subject``).
        """
        return completes_after_dispose(self._collection_changed_subject)

    def snapshot(self) -> tuple[VM, ...]:
        """Return the current ordered child-membership snapshot."""
        with self._membership_gate:
            return tuple(self._children)

    def subscribe_membership(self, callback: Callable[[], None]) -> DisposableBase:
        """Subscribe to payload-free structural child-membership pulses."""
        return self.on_collection_changed.subscribe(lambda _event: callback())

    # ── MutableSequence-like interface ───────────────────────────────────────

    def __len__(self) -> int:
        with self._membership_gate:
            return len(self._children)

    def __iter__(self) -> Iterator[VM]:
        return iter(self.snapshot())

    def __contains__(self, item: object) -> bool:
        with self._membership_gate:
            return is_indexed_member(self._member_index, item)

    @overload
    def __getitem__(self, index: int) -> VM: ...

    @overload
    def __getitem__(self, index: slice) -> list[VM]: ...

    def __getitem__(self, index: int | slice) -> VM | list[VM]:
        with self._membership_gate:
            return self._children[index]

    def __setitem__(self, index: int, value: VM) -> None:
        _reject_bool_index(index)
        # Emit the actual position; a negative index counts from the end
        # (mirrors insert/remove_at and ObservableList).
        parent = self._as_parent()
        if value is None:
            raise child_is_none()
        self._begin_membership_transaction()
        transfer: _ParentTransfer | None = None
        old: VM | None = None
        original_status: ConstructionStatus | None = None
        record: _StartRecord | None = None
        succeeded = False
        try:
            original_status = value.status
            transfer = _begin_parent_transfer(value, parent)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
                resolved_index = index + len(self._children) if index < 0 else index
                old = self._children[index]
                self._children[index] = value
                self._index_remove(old)
                self._index_add(value)
                old._set_parent(None)
                value._set_parent(parent)
                record = self._attach_late_start_locked(value)
            self._auto_construct_attached(value, record)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
        except BaseException as original_error:
            compensation_error: BaseException | None = None
            with self._membership_gate:
                if old is not None and is_indexed_member(self._member_index, value):
                    actual_index = next(
                        i for i, child in enumerate(self._children) if child is value
                    )
                    self._children[actual_index] = old
                    self._index_remove(value)
                    self._index_add(old)
                    old._set_parent(parent)
                    value._set_parent(None)
                self._late_starts.remove(value, record)
            compensation_error = compensate_auto_construct(value, original_status)
            if transfer is not None:
                transfer.rollback()
            if compensation_error is not None:
                raise compensation_error from original_error
            raise
        else:
            commit_error = _commit_parent_transfer(transfer)

            def raise_commit_error() -> None:
                if commit_error is not None:
                    raise commit_error

            # The change is committed: every publication step runs even when an
            # earlier one raises, and the first failure is re-raised (#727).
            run_every_step(
                raise_commit_error,
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(
                        action="remove", old_items=(old,), old_index=resolved_index
                    )
                ),
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(
                        action="add", new_items=(value,), new_index=resolved_index
                    )
                ),
            )
            succeeded = True
        finally:
            try:
                self._end_membership_transaction(propagate_dispose_failure=succeeded)
            finally:
                # After the transaction ends (ADR-0218).
                finish_add_start(record)

    def __delitem__(self, index: int) -> None:
        self.remove_at(index)

    def index(self, value: VM, start: int = 0, stop: int | None = None) -> int:
        """Return the index of *value* in the group, raising ``ValueError`` on a miss."""
        children = self.snapshot()
        effective_stop = len(children) if stop is None else stop
        for index in range(*slice(start, effective_stop).indices(len(children))):
            if children[index] is value:
                return index
        raise ValueError(f"{value!r} is not in group")

    def index_of(self, item: VM) -> int:
        """Return the index of *item*, or ``-1`` if not found."""
        return next(
            (index for index, child in enumerate(self.snapshot()) if child is item),
            -1,
        )

    def copy_to(self, target: list[VM], array_index: int) -> None:
        """Copy the children into *target* starting at *array_index*.

        Validates first, like ``List<T>.CopyTo``: a negative index or a target
        too small for every child raises before anything is written.
        """
        children = self.snapshot()
        if isinstance(array_index, bool) or array_index < 0:
            raise IndexError(f"array_index {array_index!r} must be a non-negative int")
        if array_index + len(children) > len(target):
            raise IndexError("target is too small for the children")
        for i, child in enumerate(children):
            target[array_index + i] = child

    def insert(self, index: int, item: VM) -> None:
        """Insert *item* at *index*, shifting existing children right.

        The emitted ``new_index`` is the actual insertion position (stdlib
        semantics: negatives count from the end, out-of-range clamps).
        """
        _reject_bool_index(index)
        parent = self._as_parent()
        if item is None:
            raise child_is_none()
        self._begin_membership_transaction()
        transfer: _ParentTransfer | None = None
        attached = False
        original_status: ConstructionStatus | None = None
        record: _StartRecord | None = None
        succeeded = False
        try:
            original_status = item.status
            transfer = _begin_parent_transfer(item, parent)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
                if index < 0:
                    index = max(index + len(self._children), 0)
                elif index > len(self._children):
                    index = len(self._children)
                self._children.insert(index, item)
                self._index_add(item)
                item._set_parent(parent)
                attached = True
                record = self._attach_late_start_locked(item)
            self._auto_construct_attached(item, record)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
        except BaseException as original_error:
            compensation_error: BaseException | None = None
            with self._membership_gate:
                if attached and is_indexed_member(self._member_index, item):
                    self._remove_member_locked(item)
                    item._set_parent(None)
                self._late_starts.remove(item, record)
            compensation_error = compensate_auto_construct(item, original_status)
            if transfer is not None:
                transfer.rollback()
            if compensation_error is not None:
                raise compensation_error from original_error
            raise
        else:
            commit_error = _commit_parent_transfer(transfer)

            def raise_commit_error() -> None:
                if commit_error is not None:
                    raise commit_error

            # The add is committed: it publishes even when the transfer commit
            # failed, and the commit error re-raises first, as in the indexer
            # and population paths (#727, #1054).
            run_every_step(
                raise_commit_error,
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=index)
                ),
            )
            succeeded = True
        finally:
            try:
                self._end_membership_transaction(propagate_dispose_failure=succeeded)
            finally:
                # After the transaction ends (ADR-0218).
                finish_add_start(record)

    def add(self, item: VM) -> None:
        """Append *item* to the end of the children list."""
        parent = self._as_parent()
        if item is None:
            raise child_is_none()
        self._begin_membership_transaction()
        transfer: _ParentTransfer | None = None
        attached = False
        original_status: ConstructionStatus | None = None
        record: _StartRecord | None = None
        succeeded = False
        try:
            original_status = item.status
            transfer = _begin_parent_transfer(item, parent)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
                idx = len(self._children)
                self._children.append(item)
                self._index_add(item)
                item._set_parent(parent)
                attached = True
                record = self._attach_late_start_locked(item)
            self._auto_construct_attached(item, record)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
        except BaseException as original_error:
            compensation_error: BaseException | None = None
            with self._membership_gate:
                if attached and is_indexed_member(self._member_index, item):
                    self._remove_member_locked(item)
                    item._set_parent(None)
                self._late_starts.remove(item, record)
            compensation_error = compensate_auto_construct(item, original_status)
            if transfer is not None:
                transfer.rollback()
            if compensation_error is not None:
                raise compensation_error from original_error
            raise
        else:
            commit_error = _commit_parent_transfer(transfer)

            def raise_commit_error() -> None:
                if commit_error is not None:
                    raise commit_error

            # The add is committed: it publishes even when the transfer commit
            # failed, and the commit error re-raises first, as in the indexer
            # and population paths (#727, #1054).
            run_every_step(
                raise_commit_error,
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=idx)
                ),
            )
            succeeded = True
        finally:
            try:
                self._end_membership_transaction(propagate_dispose_failure=succeeded)
            finally:
                # After the transaction ends (ADR-0218).
                finish_add_start(record)

    # Alias: append mirrors Python list convention.
    append = add

    def remove(self, item: VM) -> bool:
        """Remove first occurrence of *item*. Returns True if removed.

        Holds the membership transaction through publication (ADR-0264).
        """
        self._begin_membership_transaction()
        succeeded = False
        try:
            with self._membership_gate:
                idx = next((i for i, child in enumerate(self._children) if child is item), -1)
                if idx < 0:
                    succeeded = True
                    return False
                removed = self._remove_at_locked(idx)
            self._emit_collection_changed(
                CollectionChangedEvent(action="remove", old_items=(removed,), old_index=idx)
            )
            succeeded = True
        finally:
            self._end_membership_transaction(propagate_dispose_failure=succeeded)
        return True

    def remove_at(self, index: int) -> None:
        """Remove the child at *index*.

        The emitted ``old_index`` is the actual removal position; a negative
        index counts from the end (mirrors :meth:`insert` and
        ``ObservableList.remove_at``). Holds the membership transaction through
        publication (ADR-0264).
        """
        _reject_bool_index(index)
        self._begin_membership_transaction()
        succeeded = False
        try:
            with self._membership_gate:
                resolved_index = index + len(self._children) if index < 0 else index
                item = self._remove_at_locked(index)
            self._emit_collection_changed(
                CollectionChangedEvent(action="remove", old_items=(item,), old_index=resolved_index)
            )
            succeeded = True
        finally:
            self._end_membership_transaction(propagate_dispose_failure=succeeded)

    def clear(self) -> None:
        """Remove all children. Holds the membership transaction through publication (ADR-0264)."""
        self._begin_membership_transaction()
        succeeded = False
        try:
            with self._membership_gate:
                removed_any = bool(self._children)
                for child in self._children:
                    if child._parent is self._as_parent():
                        child._set_parent(None)
                self._children.clear()
                self._index_clear()
            if removed_any:
                self._emit_collection_changed(CollectionChangedEvent(action="reset"))
            succeeded = True
        finally:
            self._end_membership_transaction(propagate_dispose_failure=succeeded)

    def move(self, from_index: int, to_index: int) -> None:
        """Move an existing peer to its final index without rewiring it.

        Move is a membership change (chapter 07 §1.1), so it holds the membership
        transaction through publication (ADR-0264).
        """
        self._begin_membership_transaction()
        succeeded = False
        try:
            with self._membership_gate:
                self._validate_move_index(from_index)
                self._validate_move_index(to_index)
                if from_index == to_index:
                    succeeded = True
                    return
                item = self._children.pop(from_index)
                self._index_remove(item)
                self._children.insert(to_index, item)
                self._index_add(item)
            self._emit_collection_changed(
                CollectionChangedEvent(
                    action="move",
                    new_items=(item,),
                    new_index=to_index,
                    old_items=(item,),
                    old_index=from_index,
                )
            )
            succeeded = True
        finally:
            self._end_membership_transaction(propagate_dispose_failure=succeeded)

    def _remove_at_locked(self, index: int) -> VM:
        item = self._children[index]
        del self._children[index]
        self._index_remove(item)
        if item._parent is self._as_parent():
            item._set_parent(None)
        return item

    # The identity index of _children (#2503). Callers hold the membership gate
    # and call these right after the write to _children that each one mirrors.

    def _index_add(self, child: VM) -> None:
        self._member_index[id(child._ownership_identity)] = child

    def _index_remove(self, child: VM) -> None:
        key = id(child._ownership_identity)
        if self._member_index.get(key) is child:
            del self._member_index[key]

    def _index_clear(self) -> None:
        self._member_index.clear()

    def _remove_member_locked(self, child: VM) -> None:
        """Remove *child* by identity (``list.remove`` compares with ``==``)."""
        position = next(i for i, member in enumerate(self._children) if member is child)
        del self._children[position]
        self._index_remove(child)

    # ── Batch + auto-construct (spec/07-group-vm.md §4, §5) ──

    def batch_update(self) -> BatchUpdateHandle:
        """Open a ref-counted batch suppressing per-mutation events.

        Returns a context manager / disposable. When the outermost handle is
        disposed, a single ``CollectionChangedEvent(action='reset')`` is emitted
        iff at least one mutation occurred while any batch was open.
        """
        return enter_batch(self)

    def _exit_batch(self) -> None:
        exit_batch(self)

    def _emit_collection_changed(self, event: CollectionChangedEvent) -> None:
        emit_collection_changed(self, event)

    def _deliver_collection_changed(self, event: CollectionChangedEvent) -> None:
        deliver_collection_changed(self, event)

    def _attach_late_start_locked(self, child: VM) -> _StartRecord | None:
        return attach_late_start_locked(self, child)

    def _auto_construct_attached(self, child: VM, record: _StartRecord | None) -> None:
        auto_construct_attached(self, child, record)

    def _maybe_auto_construct(self, child: VM) -> None:
        maybe_auto_construct(self, child)

    def _construct_walk(
        self, joined: list[VM], visited: dict[int, VM], walk: _LateWalk
    ) -> Iterator[VM]:
        return construct_walk(self, joined, visited, walk)

    def _seal_or_next_late(
        self,
        joined: list[VM],
        visited: dict[int, VM],
        walk: _LateWalk,
        commit: Callable[[], None],
    ) -> VM | None:
        return seal_or_next_late(self, joined, visited, walk, commit)

    def _validate_move_index(self, index: int) -> None:
        _reject_bool_index(index)
        if index < 0 or index >= len(self._children):
            raise IndexError(f"move index {index} out of range for {len(self._children)} children")

    # ── Lifecycle overrides ──────────────────────────────────────────────────

    def _on_construct(self) -> None:
        """Populate from factory (once) then construct every child."""
        # Invoke the builder's on_construct callback first.
        if self._on_construct_cb is not None:
            self._on_construct_cb()
        if not self._populated and self._population_superseded():
            return
        # Children whose construct population started are joined, not restarted.
        joined: list[VM] = []
        self._population_joined = joined
        try:
            self._populate_children()
        finally:
            self._population_joined = None
        # This walk's scope of start records, begun before its snapshot.
        # The walk counts members only (ADR-0186).
        member = partial(is_member, self)
        walk = self._late_starts.begin_walk(self, member)
        visited: dict[int, VM] = {}
        # The commit step is bound to this hook's walk (ADR-0186, #1374).
        commit = self._construct_commit_for_running_hook()
        walking = self._transition_container_children(
            self._construct_walk(joined, visited, walk),
            construct=True,
            joined=joined,
            join=walk.join,
            seal=(
                (lambda: self._seal_or_next_late(joined, visited, walk, commit))
                if self._auto_construct_on_add
                else None
            ),
            is_member=member,
        )

        # A failed walk ends its own scope when it fails, not at a later GC.
        walking.add_done_callback(lambda _: walk.end())
        self._complete_lifecycle_hook_after(walking)

    def _on_destruct(self) -> None:
        """Destruct every child in the destruct order, then invoke the on_destruct callback."""
        self._complete_lifecycle_hook_after(
            self._transition_children(
                _in_destruct_order(self.snapshot(), self._destruct_order),
                construct=False,
                after=self._on_destruct_cb,
            )
        )

    def dispose(self) -> None:
        """Dispose cascade (LIFE-013): depth-first dispose each child, then self."""
        with self._membership_condition:
            if self._dispose_requested:
                return
            if not self._wait_for_foreign_transaction_locked():
                return
            if self._membership_transaction_active:
                self._dispose_deferred = True
                return
            self._dispose_requested = True
            snapshot = _in_destruct_order(self._children, self._destruct_order)
        # The cascade runs at the base's admitted-hook boundary (LIFE-015): a
        # foreign dispose cleans no child while this container's hook runs. No
        # lock is held here, so the hook can finish while this call waits.
        self._dispose_with_children(snapshot)

    def _population_superseded(self) -> bool:
        """Whether a dispose() superseded the construct hook before population.

        Factory population is a post-hook container action. A superseded hook
        calls no children factory and attaches nothing, and construct()
        returns without an error (spec/02 §2.4, LIFE-015, ADR-0218).
        """
        with self._membership_gate:
            if self._dispose_requested:
                return True
        return self._is_disposed()

    def _require_child_admission(self) -> None:
        if self._dispose_requested or self._dispose_deferred:
            raise container_disposing()
        if self._membership_transaction_active:
            raise transaction_in_progress()

    def _begin_membership_transaction_locked(self) -> None:
        self._require_child_admission()
        self._membership_transaction_active = True
        self._membership_transaction_owner = get_ident()
        WAITS.acquire(self._membership_gate, get_ident())
        # The transaction is a selection-input scope (ADR-0242). Its end closes it.
        _enter_selection_scope()

    def _release_membership_transaction_locked(self) -> None:
        self._membership_transaction_active = False
        self._membership_transaction_owner = None
        WAITS.release(self._membership_gate)
        self._membership_condition.notify_all()

    def _wait_for_foreign_transaction_locked(self) -> bool:
        """Wait while another thread owns the membership transaction (ADR-0122).

        A wait that would close a wait-for cycle records the disposal for the
        transaction owner instead, which disposes this container when its
        transaction ends (ADR-0153). Return False when the caller has nothing
        left to do.
        """
        caller = get_ident()
        while self._membership_transaction_active and self._membership_transaction_owner != caller:
            if not WAITS.try_begin_wait(self._membership_gate, caller):
                self._dispose_deferred = True
                return False
            try:
                self._membership_condition.wait()
            finally:
                WAITS.end_wait(caller)
            if self._dispose_requested:
                return False
        return True

    def _require_transaction_can_continue_locked(self) -> None:
        if self._dispose_requested or self._dispose_deferred:
            raise container_disposing()

    def _disposal_pending_locked(self) -> bool:
        return self._dispose_requested or self._dispose_deferred

    def _begin_membership_transaction(self) -> None:
        with self._membership_gate:
            self._begin_membership_transaction_locked()

    def _end_membership_transaction(self, *, propagate_dispose_failure: bool = True) -> None:
        """End the transaction and run a deferred dispose().

        The caller passes whether its operation succeeded as an explicit flag.
        ``sys.exc_info()`` cannot tell: it also reports an exception that a
        caller frame handles, such as an ``except`` block or the child walk
        around an on_destruct hook (#1152). A failed operation keeps its own
        error as the first failure (spec/06 §4.2).

        A batch Reset deferred behind this transaction is raised first, while
        the transaction is still held (ADR-0266). A failure of that Reset is
        raised only when the operation succeeded, as a deferred dispose is.
        """
        reset_failure: BaseException | None = None
        while True:
            with self._membership_condition:
                if not claim_deferred_batch_reset(self):
                    self._release_membership_transaction_locked()
                    # The deferral stays set until dispose() admits it, so no other
                    # thread's transaction starts between this release and dispose(),
                    # as in CompositeVM (#1064, #1153).
                    dispose = self._dispose_deferred
                    break
            try:
                self._deliver_collection_changed(CollectionChangedEvent(action="reset"))
            except BaseException as error:
                if reset_failure is None:
                    reset_failure = error
        # Closes the scope after the gate is released: a queued Select and
        # Deselect notification runs with no container lock held (ADR-0242).
        try:
            _leave_selection_scope()
        finally:
            if dispose:
                try:
                    self.dispose()
                except BaseException:
                    if propagate_dispose_failure:
                        raise
        if reset_failure is not None and propagate_dispose_failure:
            raise reset_failure

    def _on_dispose(self) -> None:
        subject = self._collection_changed_subject
        if not subject.is_disposed:
            # A raising completion observer must not skip the dispose (#1072).
            run_every_step(subject.on_completed, subject.dispose)

    def _join_if_pending(self, child: VM) -> None:
        join_if_pending(self, child)

    def _populate_children(self) -> None:
        """Evaluate the children factory (idempotent: runs at most once)."""
        if self._populated or self._children_factory is None:
            return
        children = list(self._children_factory())
        if len({id(child._ownership_identity) for child in children}) != len(children):
            raise ValueError(
                "factory population contains a duplicate child identity "
                "(duplicate canonical child identity)"
            )
        parent = self._as_parent()
        self._begin_membership_transaction()
        transfers: list[_ParentTransfer | None] = []
        original_statuses: list[ConstructionStatus] = []
        succeeded = False
        try:
            with _ownership_reservation_batch(children):
                for child in children:
                    transfer = _begin_parent_transfer(child, parent)
                    transfers.append(transfer)
                    original_statuses.append(child.status)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
                for child in children:
                    self._children.append(child)
                    self._index_add(child)
                    child._set_parent(parent)

            # Make the entire factory snapshot visible before any child hook,
            # but do not run user lifecycle code while holding the gate.
            for child in children:
                if (
                    self.status is ConstructionStatus.CONSTRUCTING
                    and child.status is not ConstructionStatus.CONSTRUCTED
                ):
                    child.construct()
                    # A child population left pending is joined, never restarted.
                    self._join_if_pending(child)
                else:
                    self._maybe_auto_construct(child)
            with self._membership_gate:
                self._require_transaction_can_continue_locked()
        except BaseException as original_error:
            compensation_error: BaseException | None = None
            for child, original_status in reversed(
                list(zip(children, original_statuses, strict=False))
            ):
                with self._membership_gate:
                    if is_indexed_member(self._member_index, child):
                        self._remove_member_locked(child)
                # Detached first: a deferred compensation destructs only a
                # child with no parent (ADR-0218 rule 7).
                if child._parent is parent:
                    child._set_parent(None)
                error = compensate_auto_construct(child, original_status)
                if compensation_error is None:
                    compensation_error = error
            for staged_transfer in reversed(transfers):
                if staged_transfer is not None:
                    staged_transfer.rollback()
            if compensation_error is not None:
                raise compensation_error from original_error
            raise
        else:
            commit_error: BaseException | None = None
            for staged_transfer in transfers:
                commit_failure = _commit_parent_transfer(staged_transfer)
                if commit_error is None:
                    commit_error = commit_failure
            self._populated = True
            population_error = commit_error

            def raise_commit_error() -> None:
                if population_error is not None:
                    raise population_error

            def publish_add(child: VM) -> None:
                with self._membership_gate:
                    index = next(
                        i for i, candidate in enumerate(self._children) if candidate is child
                    )
                self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(child,), new_index=index)
                )

            # Every committed child publishes, even after a raising subscriber;
            # the first failure is re-raised (#727).
            run_every_step(
                raise_commit_error,
                *(lambda child=child: publish_add(child) for child in children),
            )
            succeeded = True
        finally:
            self._end_membership_transaction(propagate_dispose_failure=succeeded)

    # ── Internal helpers ─────────────────────────────────────────────────────

    def _as_parent(self) -> _GroupParent[VM]:
        """Return the cached _ParentCompositeVM adaptor for child.set_parent() calls."""
        if self._group_parent is None:
            self._group_parent = _GroupParent(self)
        return self._group_parent

    # ── count property alias ─────────────────────────────────────────────────

    @property
    def count(self) -> int:
        """Number of children (alias for ``len(group)``)."""
        return len(self)

    @classmethod
    def create(
        cls,
        *,
        name: str | None = None,
        hub: MessageHubProto[Message] | None = None,
        dispatcher: Dispatcher | None = None,
        children: Callable[[], Iterable[VM]] | None = None,
        hint: str = "",
        auto_construct_on_add: bool = False,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> GroupVM[VM]:
        """Construct a :class:`GroupVM` from keyword options in one call.

        An additive alternative to :class:`~vmx.groups.builders.GroupVMBuilder`
        (ADR-0055; spec/10-builders.md §7). Delegates to that builder, so required-field
        validation (``BuilderValidationError`` on a missing
        ``name``/``hub``/``dispatcher``/``children``) and the resulting VM are identical to
        the fluent path. ``children`` is required (pass ``lambda: ()`` for an
        initially empty group).
        """
        from vmx.groups.builders import GroupVMBuilder

        builder: GroupVMBuilder[VM] = GroupVMBuilder()
        builder = (
            builder.hint(hint)
            .auto_construct_on_add(auto_construct_on_add)
            .destruct_order(destruct_order)
        )
        if children is not None:
            builder = builder.children(children)
        if name is not None:
            builder = builder.name(name)
        if hub is not None:
            builder = builder._option_hub(hub)
        if dispatcher is not None:
            builder = builder._option_dispatcher(dispatcher)
        if on_construct is not None:
            builder = builder.on_construct(on_construct)
        if on_destruct is not None:
            builder = builder.on_destruct(on_destruct)
        return builder.build()


# ---------------------------------------------------------------------------
# _GroupParent — adaptor implementing _ParentCompositeVM for GroupVM
# ---------------------------------------------------------------------------


class _GroupParent(_ParentCompositeVM, Generic[VM]):
    """Thin adaptor so children can call ``_set_parent(parent)`` correctly.

    GroupVM has no selection: ``current_child`` is always ``None`` and
    ``select_child`` / ``deselect_child`` are deliberate no-ops.
    """

    def __init__(self, group: GroupVM[VM]) -> None:
        self._group = group

    @property
    def owner(self) -> _ComponentVMBase:
        return self._group

    @property
    def owner_parent(self) -> _ParentCompositeVM | None:
        return self._group._parent

    @property
    def current_child(self) -> object | None:
        return None

    @property
    def supports_child_selection(self) -> bool:
        # GroupVM has no selection slot — a group child's select() is a no-op,
        # so its select_command must report can_execute == False (VMX-077).
        return False

    def select_child(self, vm: _ComponentVMBase) -> None:
        """No-op: GroupVM has no selection concept."""

    def deselect_child(self, vm: _ComponentVMBase) -> None:
        """No-op: GroupVM has no selection concept."""

    def contains_child(self, vm: _ComponentVMBase) -> bool:
        with self._group._membership_gate:
            return id(vm._ownership_identity) in self._group._member_index

    def detach_for_transfer(self, vm: _ComponentVMBase) -> _ParentTransfer:
        with self._group._membership_gate:
            self._group._begin_membership_transaction_locked()
            index = next((i for i, child in enumerate(self._group._children) if child is vm), -1)
            if index < 0:
                self._group._release_membership_transaction_locked()
                # No link was written, so this close queues nothing (ADR-0242).
                _leave_selection_scope()
                raise RuntimeError("recorded parent does not contain child identity")
            child = self._group._children.pop(index)
            self._group._index_remove(child)

        def commit() -> None:
            succeeded = False
            try:
                self._group._emit_collection_changed(
                    CollectionChangedEvent(action="remove", old_items=(child,), old_index=index)
                )
                succeeded = True
            finally:
                self._group._end_membership_transaction(propagate_dispose_failure=succeeded)

        def rollback() -> None:
            try:
                with self._group._membership_gate:
                    if self._group._dispose_requested:
                        child._set_parent(None)
                        return
                    self._group._children.insert(min(index, len(self._group._children)), child)
                    self._group._index_add(child)
                    child._set_parent(self)
            finally:
                self._group._end_membership_transaction(propagate_dispose_failure=False)

        return _ParentTransfer(commit, rollback)
