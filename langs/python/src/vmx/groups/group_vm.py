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
from threading import Condition, Lock, RLock
from typing import Generic, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase
from reactivex.subject import Subject
from typing_extensions import deprecated

from vmx._first_failure import run_every_step
from vmx._indexes import _reject_bool_index
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import in_frame
from vmx._refusals import child_is_none
from vmx._renamed_keywords import resolve_optional
from vmx._subscriber_failures import FanOutSubject
from vmx.collections import BatchUpdateHandle, CollectionChangedEvent
from vmx.components._child_walk import transition_container_children
from vmx.components._container_helpers import (
    attach_members,
    attach_population,
    auto_construct_attached,
    begin_membership_transaction,
    begin_membership_transaction_locked,
    construct_walk,
    deliver_collection_changed,
    emit_collection_changed,
    end_membership_transaction,
    enter_batch,
    exit_batch,
    index_add,
    index_clear,
    index_remove,
    is_indexed_member,
    is_member,
    join_if_pending,
    maybe_auto_construct,
    release_membership_transaction_locked,
    run_mutation,
    seal_or_next_late,
    wait_for_foreign_transaction_locked,
)
from vmx.components._late_child_starts import (
    _LateChildStarts,
    _LateWalk,
)
from vmx.components._members import is_registered_member, member_walk
from vmx.components._ownership import _ParentCompositeVM, _ParentTransfer
from vmx.components.base import (
    _ComponentVMBase,
    _leave_selection_scope,
)
from vmx.components.child_order import ChildOrder, _in_destruct_order, _require_child_order
from vmx.components.protocols import ViewModelType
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

    # The stable ``vmx_channel`` of a deferred Reset failure on a failure path (ADR-0408).
    _collection_changed_channel: str = "GroupVM.collection_changed"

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
        # the membership gate (index_add, index_remove, index_clear in _container_helpers).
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

        The backing Subject is sealed behind ``completes_after_dispose`` so external
        callers can only subscribe — never ``on_next``/``dispose`` the internal
        stream. The public type is ``Observable`` (was ``Subject``).
        """
        return completes_after_dispose(self._collection_changed_subject)

    # The membership is one native node of registered reactive state (R15.1):
    # count, len(), iteration, item access, in and snapshot() read it, and
    # index(), index_of() and copy_to() read it through snapshot(). It commits
    # where the children list changes (index_add).

    def snapshot(self) -> tuple[VM, ...]:
        """Return the current ordered child-membership snapshot."""
        if _native.active:
            _native.track(self, "count")
        with self._membership_gate:
            return tuple(self._children)

    def subscribe_membership(self, callback: Callable[[], None]) -> DisposableBase:
        """Subscribe to payload-free structural child-membership pulses."""
        return self.on_collection_changed.subscribe(lambda _event: callback())

    def _reactive_children(self) -> tuple[VM, ...]:
        """The activation cascade visits the children in order (R4.1 step 2).

        It does not call ``snapshot()``, which a subclass may override: a hub
        helper activates its sender (R4.2 f), and it needs no member of it.
        """
        with self._membership_gate:
            return tuple(self._children)

    # ── MutableSequence-like interface ───────────────────────────────────────

    def __len__(self) -> int:
        if _native.active:
            _native.track(self, "count")
        with self._membership_gate:
            return len(self._children)

    def __iter__(self) -> Iterator[VM]:
        return iter(self.snapshot())

    def __contains__(self, item: object) -> bool:
        if _native.active:
            _native.track(self, "count")
        with self._membership_gate:
            return is_indexed_member(self._member_index, item)

    @overload
    def __getitem__(self, index: int) -> VM: ...

    @overload
    def __getitem__(self, index: slice) -> list[VM]: ...

    def __getitem__(self, index: int | slice) -> VM | list[VM]:
        if _native.active:
            _native.track(self, "count")
        with self._membership_gate:
            return self._children[index]

    # Each structural change below is one library mutation while native
    # tracking is on (R5.7, R15.2): refused inside an evaluation frame before it
    # changes anything, run untracked, and settled once when it returns.

    def __setitem__(self, index: int, value: VM) -> None:
        if _native.active:
            run_mutation(self, "__setitem__()", partial(self._set_item, index, value))
            return
        self._set_item(index, value)

    def _set_item(self, index: int, value: VM) -> None:
        _reject_bool_index(index)
        # Emit the actual position; a negative index counts from the end
        # (mirrors insert/remove_at and ObservableList).
        parent = self._as_parent()
        if value is None:
            raise child_is_none()
        replaced: list[VM] = []

        def place_locked() -> list[Callable[[], None]]:
            resolved_index = index + len(self._children) if index < 0 else index
            old = self._children[index]
            replaced.append(old)
            self._children[index] = value
            index_remove(self, old)
            index_add(self, value)
            old._set_parent(None)
            value._set_parent(parent)
            return [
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
            ]

        def undo_locked(_child: VM) -> None:
            # Put the replaced child back in its slot; the value leaves the group.
            old = replaced[0]
            actual_index = next(i for i, child in enumerate(self._children) if child is value)
            self._children[actual_index] = old
            index_remove(self, value)
            index_add(self, old)
            old._set_parent(parent)
            value._set_parent(None)

        attach_members(
            self,
            parent,
            (value,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
            undo_locked=undo_locked,
        )

    def __delitem__(self, index: int) -> None:
        if _native.active:
            run_mutation(self, "__delitem__()", partial(self.remove_at, index))
            return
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
        if _native.active:
            run_mutation(self, "insert()", partial(self._insert, index, item))
            return
        self._insert(index, item)

    def _insert(self, index: int, item: VM) -> None:
        _reject_bool_index(index)
        parent = self._as_parent()
        if item is None:
            raise child_is_none()

        def place_locked() -> list[Callable[[], None]]:
            position = index
            if position < 0:
                position = max(position + len(self._children), 0)
            elif position > len(self._children):
                position = len(self._children)
            self._children.insert(position, item)
            index_add(self, item)
            item._set_parent(parent)
            return [
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=position)
                )
            ]

        attach_members(
            self,
            parent,
            (item,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
        )

    def add(self, item: VM) -> None:
        """Append *item* to the end of the children list."""
        if _native.active:
            run_mutation(self, "add()", partial(self._add, item))
            return
        self._add(item)

    def _add(self, item: VM) -> None:
        parent = self._as_parent()
        if item is None:
            raise child_is_none()

        def place_locked() -> list[Callable[[], None]]:
            position = len(self._children)
            self._children.append(item)
            index_add(self, item)
            item._set_parent(parent)
            return [
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=position)
                )
            ]

        attach_members(
            self,
            parent,
            (item,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
        )

    # Alias: append mirrors Python list convention.
    append = add

    def remove(self, item: VM) -> bool:
        """Remove first occurrence of *item*. Returns True if removed.

        Holds the membership transaction through publication (ADR-0264).
        """
        if _native.active:
            return run_mutation(self, "remove()", partial(self._remove, item))
        return self._remove(item)

    def _remove(self, item: VM) -> bool:
        begin_membership_transaction(self)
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
            end_membership_transaction(self, propagate_dispose_failure=succeeded)
        return True

    def remove_at(self, index: int) -> None:
        """Remove the child at *index*.

        The emitted ``old_index`` is the actual removal position; a negative
        index counts from the end (mirrors :meth:`insert` and
        ``ObservableList.remove_at``). Holds the membership transaction through
        publication (ADR-0264).
        """
        if _native.active:
            run_mutation(self, "remove_at()", partial(self._remove_at, index))
            return
        self._remove_at(index)

    def _remove_at(self, index: int) -> None:
        _reject_bool_index(index)
        begin_membership_transaction(self)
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
            end_membership_transaction(self, propagate_dispose_failure=succeeded)

    def clear(self) -> None:
        """Remove all children. Holds the membership transaction through publication (ADR-0264)."""
        if _native.active:
            run_mutation(self, "clear()", self._clear)
            return
        self._clear()

    def _clear(self) -> None:
        begin_membership_transaction(self)
        succeeded = False
        try:
            with self._membership_gate:
                removed_any = bool(self._children)
                for child in self._children:
                    if child._parent is self._as_parent():
                        child._set_parent(None)
                self._children.clear()
                index_clear(self)
            if removed_any:
                self._emit_collection_changed(CollectionChangedEvent(action="reset"))
            succeeded = True
        finally:
            end_membership_transaction(self, propagate_dispose_failure=succeeded)

    def move(self, from_index: int, to_index: int) -> None:
        """Move an existing peer to its final index without rewiring it.

        Move is a membership change (chapter 07 §1.1), so it holds the membership
        transaction through publication (ADR-0264).
        """
        if _native.active:
            run_mutation(self, "move()", partial(self._move, from_index, to_index))
            return
        self._move(from_index, to_index)

    def _move(self, from_index: int, to_index: int) -> None:
        begin_membership_transaction(self)
        succeeded = False
        try:
            with self._membership_gate:
                self._validate_move_index(from_index)
                self._validate_move_index(to_index)
                if from_index == to_index:
                    succeeded = True
                    return
                item = self._children.pop(from_index)
                index_remove(self, item)
                self._children.insert(to_index, item)
                index_add(self, item)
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
            end_membership_transaction(self, propagate_dispose_failure=succeeded)

    def _remove_at_locked(self, index: int) -> VM:
        item = self._children[index]
        del self._children[index]
        index_remove(self, item)
        if item._parent is self._as_parent():
            item._set_parent(None)
        return item

    # ── Batch + auto-construct (spec/07-group-vm.md §4, §5) ──

    def batch_update(self) -> BatchUpdateHandle:
        """Open a ref-counted batch suppressing per-mutation events.

        Returns a context manager / disposable. When the outermost handle is
        disposed, a single ``CollectionChangedEvent(action='reset')`` is emitted
        iff at least one mutation occurred while any batch was open.
        """
        # R5.7: opening a batch is refused inside an evaluation frame; closing it is not.
        if _native.active:
            return _native.run("batch_update()", partial(enter_batch, self))
        return enter_batch(self)

    def _exit_batch(self) -> None:
        exit_batch(self)

    def _emit_collection_changed(self, event: CollectionChangedEvent) -> None:
        emit_collection_changed(self, event)

    def _deliver_collection_changed(self, event: CollectionChangedEvent) -> None:
        deliver_collection_changed(self, event)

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
        start_reactions = self._reaction_start_for_running_hook()

        def seal() -> VM | None:
            start_reactions()
            return self._seal_or_next_late(joined, visited, walk, commit)

        walking = transition_container_children(
            self._construct_walk(joined, visited, walk),
            construct=True,
            # The members come before the commit step, which only this walk has (R13.1 step 4).
            then=member_walk(self) if self._auto_construct_on_add else None,
            joined=joined,
            join=walk.join,
            seal=seal if self._auto_construct_on_add else None,
            is_member=lambda child: member(child) or is_registered_member(self, child),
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
        # R5.7: refused inside an evaluation frame before anything changes, else untracked.
        if _native.active and in_frame():
            _native.call("dispose()", lambda: GroupVM.dispose(self))
            return
        # Disposal starts here, also when a transaction defers the rest (R3.4, R13.3 steps 1, 2).
        if not self._begin_disposal():
            return
        with self._membership_condition:
            if self._dispose_requested:
                return
            if not wait_for_foreign_transaction_locked(self):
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

    def _disposal_pending_locked(self) -> bool:
        return self._dispose_requested or self._dispose_deferred

    def _transaction_ending_locked(self) -> None:
        """A group stages no change, so ending a transaction resets nothing."""

    def _dispose_gate_open_locked(self) -> bool:
        """A group has no current publication that holds back a deferred dispose."""
        return True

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
        if any(child is None for child in children):
            raise child_is_none()
        if len({id(child._ownership_identity) for child in children}) != len(children):
            raise ValueError(
                "factory population contains a duplicate child identity "
                "(duplicate canonical child identity)"
            )
        attach_population(self, self._as_parent(), children, admission=None)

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
            begin_membership_transaction_locked(self._group)
            index = next((i for i, child in enumerate(self._group._children) if child is vm), -1)
            if index < 0:
                release_membership_transaction_locked(self._group)
                # No link was written, so this close queues nothing (ADR-0242).
                _leave_selection_scope()
                raise RuntimeError("recorded parent does not contain child identity")
            child = self._group._children.pop(index)
            index_remove(self._group, child)

        def commit() -> None:
            succeeded = False
            try:
                self._group._emit_collection_changed(
                    CollectionChangedEvent(action="remove", old_items=(child,), old_index=index)
                )
                succeeded = True
            finally:
                end_membership_transaction(self._group, propagate_dispose_failure=succeeded)

        def rollback() -> None:
            try:
                with self._group._membership_gate:
                    if self._group._dispose_requested:
                        child._set_parent(None)
                        return
                    self._group._children.insert(min(index, len(self._group._children)), child)
                    index_add(self._group, child)
                    child._set_parent(self)
            finally:
                end_membership_transaction(self._group, propagate_dispose_failure=False)

        return _ParentTransfer(commit, rollback)
