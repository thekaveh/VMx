"""CompositeVM (non-modeled) and CompositeVMOf[M, VM] (modeled composite).

See spec/06-composite-vm.md.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, Sequence
from functools import partial
from threading import Condition, Lock, RLock, get_ident
from typing import TYPE_CHECKING, Generic, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase, SchedulerBase
from reactivex.subject import Subject
from typing_extensions import deprecated

from vmx._first_failure import run_every_step
from vmx._indexes import _reject_bool_index
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import in_frame
from vmx._refusals import child_is_none, transaction_in_progress
from vmx._renamed_keywords import UNSET, _Unset, resolve_optional, resolve_required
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
from vmx.components._unowned_candidates import dispose_unowned_candidates
from vmx.components.base import (
    _ComponentVMBase,
    _leave_selection_scope,
    _notify_committed,
)
from vmx.components.child_order import ChildOrder, _in_destruct_order, _require_child_order
from vmx.components.protocols import ViewModelType
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

if TYPE_CHECKING:
    from vmx.composites.builders import CompositeVMBuilder, CompositeVMOfBuilder

VM = TypeVar("VM", bound=_ComponentVMBase)
M = TypeVar("M")

_current_change_coordinator = RLock()

# The kinds of _CompositeVMBase._apply_current_change (spec/06 §4.3).
_CALL = "call"
_CHILD = "child"
_DELIVERY = "delivery"
_CLEAR = "clear"
_DISPOSE_CLEAR = "dispose-clear"


def _selection_while_disposing() -> RuntimeError:
    return RuntimeError("cannot select a child while the container is disposing")


def _cannot_select(vm: object) -> ValueError:
    """The ``select_component`` predicate error (spec/06 §3.1)."""
    return ValueError(
        f"Cannot select '{getattr(vm, 'name', vm)!r}': can_select_component returned False."
    )


# ---------------------------------------------------------------------------
# _CompositeVMBase
# ---------------------------------------------------------------------------


class _CompositeVMBase(Generic[VM], _ComponentVMBase, _ParentCompositeVM):
    """Abstract base for all CompositeVM variants.

    Extends _ComponentVMBase with:
    - Ordered children list (MutableSequence semantics)
    - ``current`` selection slot
    - ``on_collection_changed`` Observable
    - Coordinated construct / destruct / dispose for child hierarchy
    """

    # The stable ``vmx_channel`` of a deferred Reset failure on a failure path (ADR-0408).
    _collection_changed_channel: str = "CompositeVM.collection_changed"

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current_selector: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None:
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
        self._async_selection: bool = async_selection
        self._auto_construct_on_add: bool = auto_construct_on_add
        # Fixed at build time: the destruct walk and dispose cascade order (ADR-0161).
        self._destruct_order: ChildOrder = destruct_order
        self._children: list[VM] = []
        # The identity index of _children (#2503): each member, keyed by the id
        # of its ownership identity. Every write to _children updates it under
        # the membership gate (index_add, index_remove, index_clear in _container_helpers).
        self._member_index: dict[int, VM] = {}
        self._current: VM | None = None
        self._collection_changed_subject: Subject[CollectionChangedEvent] = FanOutSubject()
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
        self._active_current_publications: int = 0
        # The threads that publish a current change under the lease above. A
        # dispose from one of them defers to the lease: waiting there for
        # another thread's transaction could deadlock the selection
        # (spec/06 §3.2, #1064).
        self._current_publication_threads: list[int] = []
        self._membership_transaction_active: bool = False
        self._membership_transaction_owner: int | None = None
        # The children an in-flight add, insert, replacement or population attached
        # and has not admitted yet: a rollback may still remove them (#1064). Such
        # a child is not a member for selection (spec/06 §4.3 rule 2, ADR-0173).
        self._staged_population: tuple[VM, ...] | None = None
        # Set while the open membership transaction is uncommitted: its
        # rollback could still undo a staged attach, population or transfer
        # detach. The owner thread's selection calls are refused in that
        # window (spec/06 §4.3 rule 4). Cleared at the commit and when the
        # transaction ends.
        self._transaction_staged: bool = False
        self._membership_gate = RLock()
        # Start records of the children an auto-construct add attaches while
        # Constructing; the construct walk waits on them (spec/06 §5.1).
        self._late_starts = _LateChildStarts()
        self._membership_condition = Condition(self._membership_gate)
        self._current_selector: Callable[[Iterable[VM]], VM | None] | None = current_selector
        self._on_current_changed: Callable[[VM | None], None] | None = on_current_changed
        # Test-only seam: runs at the entry of _detach_clearing_current, before
        # the coordination lane (#1406). Production code never sets it.
        self._detach_probe_for_testing: Callable[[VM], None] | None = None

    # ── ViewModelType ─────────────────────────────────────────────────────────

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.COMPOSITE

    # ── IParentCompositeVM implementation ─────────────────────────────────────

    @property
    def owner(self) -> _ComponentVMBase:
        return self

    @property
    def owner_parent(self) -> _ParentCompositeVM | None:
        return self._parent

    @property
    def current_child(self) -> object | None:
        # The current native node, read through the parent surface (R15.1, R5.3).
        if _native.active:
            _native.track(self, "current")
        with self._membership_gate:
            return self._current

    def select_child(self, vm: _ComponentVMBase) -> None:
        """The child ``select()`` path: every refusal is silent (ADR-0188).

        It runs the checks of ``select_component`` (spec/05 §6, spec/06 §3.1).
        A non-member, a member that is not Constructed, the caller's own
        uncommitted transaction, pending disposal and a check that fails at
        the commit change nothing and raise nothing. An async delivery drops
        a child that is no longer valid (#1220).
        """
        if isinstance(vm, _ComponentVMBase):
            for child in self.snapshot():
                if child is vm:
                    if child.status is not ConstructionStatus.CONSTRUCTED:
                        return
                    self._set_current(
                        child,
                        async_sel=self._async_selection,
                        require_constructed=True,
                        silent=True,
                    )
                    return

    def deselect_child(self, vm: _ComponentVMBase) -> None:
        """The child ``deselect()`` path: every refusal is silent (ADR-0188)."""
        if self.current is vm:
            self._set_current(None, async_sel=self._async_selection, silent=True)

    def _child_disposed(self, vm: _ComponentVMBase) -> None:
        """Clear ``current`` after the current child published Disposed.

        The dispose clear of spec/06 §4.3 rule 9 (ADR-0189). It clears only
        while that child is still current, compared by ownership identity so
        a forwarding decorator matches. It never runs during this composite's
        own disposal: requested, deferred or Disposed. The commit checks that
        again, because the composite's dispose can start in between.
        """
        identity = vm._ownership_identity
        with self._membership_gate:
            if self._disposal_pending_locked() or self._status is ConstructionStatus.DISPOSED:
                return
            current = self._current
            if current is None or current._ownership_identity is not identity:
                return
        self._apply_current_change(None, kind=_DISPOSE_CLEAR, only_replacing=current)

    def contains_child(self, vm: _ComponentVMBase) -> bool:
        with self._membership_gate:
            return id(vm._ownership_identity) in self._member_index

    def detach_for_transfer(self, vm: _ComponentVMBase) -> _ParentTransfer:
        with self._membership_gate:
            begin_membership_transaction_locked(self)
            index = next((i for i, child in enumerate(self._children) if child is vm), -1)
            if index < 0:
                release_membership_transaction_locked(self)
                # No link was written, so this close queues nothing (ADR-0242).
                _leave_selection_scope()
                raise RuntimeError("recorded parent does not contain child identity")
            child = self._children.pop(index)
            index_remove(self, child)
            was_current = self._current is child
            # The detach is staged until the transfer commits or rolls back
            # (spec/06 §4.3 rule 4).
            self._transaction_staged = True

        def commit() -> None:
            first_error: BaseException | None = None
            with self._membership_gate:
                self._transaction_staged = False
                self._member_left_locked(child)
            try:
                if was_current:
                    self._apply_current_change(None, kind=_CLEAR, only_replacing=child)
            except BaseException as error:
                first_error = error
            try:
                self._emit_collection_changed(
                    CollectionChangedEvent(action="remove", old_items=(child,), old_index=index)
                )
            except BaseException as error:
                if first_error is None:
                    first_error = error
            try:
                end_membership_transaction(self, propagate_dispose_failure=first_error is None)
            except BaseException as error:
                if first_error is None:
                    first_error = error
            if first_error is not None:
                raise first_error

        def rollback() -> None:
            try:
                with self._membership_gate:
                    if self._dispose_requested:
                        child._set_parent(None)
                        return
                    self._children.insert(min(index, len(self._children)), child)
                    index_add(self, child)
                    child._set_parent(self)
            finally:
                end_membership_transaction(self, propagate_dispose_failure=False)

        return _ParentTransfer(commit, rollback)

    # ── on_collection_changed ─────────────────────────────────────────────────

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        """Observable that emits a CollectionChangedEvent on every mutation.

        The backing Subject is sealed behind ``completes_after_dispose`` so external
        callers can only subscribe — never ``on_next``/``dispose`` the internal
        stream.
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

    # ── current property ─────────────────────────────────────────────────────

    @property
    def current(self) -> VM | None:
        """The currently selected child, or None."""
        if _native.active:
            _native.track(self, "current")
        with self._membership_gate:
            return self._current

    @current.setter
    def current(self, value: VM | None) -> None:
        """Set current selection without a membership transaction (spec/06 §4.3).

        - None is legal, also while disposal is pending.
        - Non-None must be an admitted child; raises ValueError otherwise.
          A child that an add or population attached but has not admitted is
          not a member yet.
        - Non-None raises RuntimeError while disposal is pending.
        - Any value raises RuntimeError inside the caller's own uncommitted
          membership transaction.
        - A Disposed child is not a member: it raises the non-member
          ValueError (ADR-0189).
        - After those checks, a non-None value while this composite is
          Destructing changes nothing and raises nothing (ADR-0188).
        - Another thread's membership transaction never fails or delays it.
        - If async_selection is True, validates now, then dispatches via the
          foreground scheduler; the delivery validates again.
        """
        # R5.7, R15.2: a library mutation while native tracking is on.
        if _native.active:
            _native.run(
                "current assignment",
                lambda: self._set_current(value, async_sel=self._async_selection),
            )
            return
        self._set_current(value, async_sel=self._async_selection)

    # ── Selection methods ─────────────────────────────────────────────────────

    def select_component(self, vm: VM) -> None:
        """Select *vm* as current.  Raises if ``can_select_component`` is False.

        A call that only the Destructing rule refuses changes nothing and
        raises nothing (spec/06 §3.1, §4.3 rule 8, ADR-0188).
        """
        if _native.active:
            _native.run("select_component()", partial(self._select_component, vm))
            return
        self._select_component(vm)

    def _select_component(self, vm: VM) -> None:
        if not self._can_select_component(vm, destructing_refuses=False):
            raise _cannot_select(vm)
        # The commit checks Constructed again under its locks, so a destruct
        # on another thread after this check cannot pass it (#1220).
        self._set_current(vm, async_sel=self._async_selection, require_constructed=True)

    def deselect_component(self, vm: VM) -> None:
        """Deselect *vm*.  Raises if *vm* is not the current selection."""
        if _native.active:
            _native.run("deselect_component()", partial(self._deselect_component, vm))
            return
        self._deselect_component(vm)

    def _deselect_component(self, vm: VM) -> None:
        with self._membership_gate:
            # Every selection call fails inside the caller's own uncommitted
            # transaction (spec/06 §4.3 rule 4).
            if self._caller_owns_uncommitted_transaction_locked():
                raise transaction_in_progress()
            if self._current is not vm:
                raise ValueError(
                    f"Cannot deselect '{getattr(vm, 'name', vm)!r}': "
                    "it is not the current selection."
                )
        self.current = None

    def can_select_component(self, vm: VM) -> bool:
        """Return True iff ``select_component(vm)`` would succeed now.

        *vm* is an admitted child and Constructed, no disposal of this
        composite is pending, the composite is not Destructing, and the caller
        is not inside its own uncommitted membership transaction (spec/06
        §3.1, ADR-0173, ADR-0188).
        """
        # A query over the membership is transparent (R5.3): it reads the membership node.
        if _native.active:
            _native.track(self, "count")
        return self._can_select_component(vm, destructing_refuses=True)

    def _can_select_component(self, vm: VM | None, *, destructing_refuses: bool) -> bool:
        # A None vm from unchecked code is never a child (spec/06 §3.1, #1467).
        if vm is None or vm.status != ConstructionStatus.CONSTRUCTED:
            return False
        with self._membership_gate:
            return (
                not self._caller_owns_uncommitted_transaction_locked()
                and not self._disposal_pending_locked()
                and self._is_committed_member_locked(vm)
                and not (destructing_refuses and self._selection_silenced_locked(vm))
            )

    # ── MutableSequence-like collection API ───────────────────────────────────

    @property
    def count(self) -> int:
        """Number of children."""
        if _native.active:
            _native.track(self, "count")
        with self._membership_gate:
            return len(self._children)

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
        # (mirrors insert and ObservableList).
        if value is None:
            raise child_is_none()
        replaced: list[VM] = []

        def place_locked() -> list[Callable[[], None]]:
            resolved_index = index + len(self._children) if index < 0 else index
            # *old* keeps this composite as its parent until the commit,
            # which frees it and clears current in one locked section. No
            # other container can adopt it while it is still current here
            # (COMP-006), and a rollback can always put it back (#1219).
            old = self._children[index]
            replaced.append(old)
            self._children[index] = value
            index_remove(self, old)
            index_add(self, value)
            value._set_parent(self)
            return [
                lambda: self._detach_clearing_current(old),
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
            # Put the replaced child back in its slot; the value leaves the composite.
            old = replaced[0]
            actual_index = next(i for i, child in enumerate(self._children) if child is value)
            self._children[actual_index] = old
            index_remove(self, value)
            index_add(self, old)
            value._set_parent(None)

        attach_members(
            self,
            self,
            (value,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
            admission=self,
            undo_locked=undo_locked,
        )

    def __delitem__(self, index: int) -> None:
        self._remove_at(index, "__delitem__()")

    def index(self, value: VM, start: int = 0, stop: int | None = None) -> int:
        """Return the index of *value* in children."""
        children = self.snapshot()
        effective_stop = len(children) if stop is None else stop
        for index in range(*slice(start, effective_stop).indices(len(children))):
            if children[index] is value:
                return index
        raise ValueError(f"{value!r} is not in composite")

    def index_of(self, item: VM) -> int:
        """Return the index of *item*, or ``-1`` if not found."""
        return next(
            (index for index, child in enumerate(self.snapshot()) if child is item),
            -1,
        )

    def insert(self, index: int, item: VM) -> None:
        """Insert *item* before *index*, emitting a collection-changed event
        whose ``new_index`` is the actual insertion position (stdlib
        semantics: negatives count from the end, out-of-range clamps).
        """
        if _native.active:
            run_mutation(self, "insert()", partial(self._insert, index, item))
            return
        self._insert(index, item)

    def _insert(self, index: int, item: VM) -> None:
        _reject_bool_index(index)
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
            item._set_parent(self)
            return [
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=position)
                )
            ]

        attach_members(
            self,
            self,
            (item,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
            admission=self,
        )

    def append(self, item: VM) -> None:
        """Append *item*, emitting a collection-changed event."""
        if _native.active:
            run_mutation(self, "append()", partial(self._append, item))
            return
        self._append(item)

    def _append(self, item: VM) -> None:
        if item is None:
            raise child_is_none()

        def place_locked() -> list[Callable[[], None]]:
            position = len(self._children)
            self._children.append(item)
            index_add(self, item)
            item._set_parent(self)
            return [
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="add", new_items=(item,), new_index=position)
                )
            ]

        attach_members(
            self,
            self,
            (item,),
            place_locked=place_locked,
            start=lambda child, record: auto_construct_attached(self, child, record),
            late_start=True,
            admission=self,
        )

    def add(self, item: VM) -> None:
        """Alias for ``append``."""
        if _native.active:
            run_mutation(self, "add()", partial(self.append, item))
            return
        self.append(item)

    def remove(self, item: VM) -> bool:
        """Remove first occurrence of *item*.  Returns True on success."""
        if _native.active:
            return run_mutation(self, "remove()", partial(self._remove, item))
        return self._remove(item)

    def _remove(self, item: VM) -> bool:
        begin_membership_transaction(self)
        succeeded = False
        try:
            with _current_change_coordinator:
                with self._membership_gate:
                    idx = next((i for i, child in enumerate(self._children) if child is item), -1)
                    if idx < 0 or self._lost_key_locked(item):
                        succeeded = True
                        return False
                    removed, was_current = self._remove_at_locked(idx)
                if was_current:
                    previous_flag_changed = removed._commit_is_current(False)

            def finish_current() -> None:
                if was_current:
                    self._finish_current_change(
                        removed,
                        None,
                        previous_flag_changed=previous_flag_changed,
                        value_flag_changed=False,
                    )

            # The removal is committed: the collection event is emitted even
            # when on_current_changed raises; the first failure is re-raised.
            run_every_step(
                finish_current,
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(action="remove", old_items=(removed,), old_index=idx)
                ),
            )
            succeeded = True
        finally:
            end_membership_transaction(self, propagate_dispose_failure=succeeded)
        return True

    def remove_at(self, index: int) -> None:
        """Remove child at *index*."""
        self._remove_at(index, "remove_at()")

    def clear(self) -> None:
        """Remove all children, emitting a Reset event. An empty clear emits nothing."""
        if _native.active:
            run_mutation(self, "clear()", self._clear)
            return
        self._clear()

    def _clear(self) -> None:
        begin_membership_transaction(self)
        succeeded = False
        try:
            with _current_change_coordinator:
                with self._membership_gate:
                    previous = self._current
                    self._current = None
                    removed_any = bool(self._children)
                    for child in self._children:
                        if child._parent is self:
                            child._set_parent(None)
                        self._member_left_locked(child)
                    self._children.clear()
                    index_clear(self)
                if previous is not None:
                    previous_flag_changed = previous._commit_is_current(False)

            def finish_current() -> None:
                if previous is not None:
                    self._finish_current_change(
                        previous,
                        None,
                        previous_flag_changed=previous_flag_changed,
                        value_flag_changed=False,
                    )

            # The clear is committed: the reset is emitted even when
            # on_current_changed raises; the first failure is re-raised.
            if removed_any:
                run_every_step(
                    finish_current,
                    lambda: self._emit_collection_changed(CollectionChangedEvent(action="reset")),
                )
            succeeded = True
        finally:
            end_membership_transaction(self, propagate_dispose_failure=succeeded)

    def move(self, from_index: int, to_index: int) -> None:
        """Move an existing child to its final index without rewiring it.

        Move is a membership change (spec/06 §4.2), so it holds the membership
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

    def copy_to(self, target: list[VM], array_index: int) -> None:
        """Copy children into *target* starting at *array_index*.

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

    def _remove_at(self, index: int, operation: str | None = None) -> None:
        # A rollback of the population calls it with no operation name: not refused.
        if _native.active:
            run_mutation(self, operation, partial(self._remove_child_at, index))
            return
        self._remove_child_at(index)

    def _remove_child_at(self, index: int) -> None:
        _reject_bool_index(index)
        begin_membership_transaction(self)
        succeeded = False
        try:
            with _current_change_coordinator:
                with self._membership_gate:
                    resolved_index = index + len(self._children) if index < 0 else index
                    item, was_current = self._remove_at_locked(index)
                if was_current:
                    previous_flag_changed = item._commit_is_current(False)

            def finish_current() -> None:
                if was_current:
                    self._finish_current_change(
                        item,
                        None,
                        previous_flag_changed=previous_flag_changed,
                        value_flag_changed=False,
                    )

            # The removal is committed: the collection event is emitted even
            # when on_current_changed raises; the first failure is re-raised.
            run_every_step(
                finish_current,
                lambda: self._emit_collection_changed(
                    CollectionChangedEvent(
                        action="remove", old_items=(item,), old_index=resolved_index
                    )
                ),
            )
            succeeded = True
        finally:
            end_membership_transaction(self, propagate_dispose_failure=succeeded)

    def _remove_at_locked(self, index: int) -> tuple[VM, bool]:
        item = self._children[index]
        del self._children[index]
        index_remove(self, item)
        if item._parent is self:
            item._set_parent(None)
        self._member_left_locked(item)
        was_current = self._current is item
        if was_current:
            self._current = None
        return item, was_current

    # ── Batch + auto-construct (spec/06-composite-vm.md §4.1, §5.1) ──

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

    # ── Lifecycle overrides ───────────────────────────────────────────────────

    def _on_construct(self) -> None:
        """Populate children (once) then call construct() on each.

        After all children reach Constructed, apply the optional initial-current
        selector (spec/06 §3.2, ADR-0042). The composite is still in Constructing
        here; every child is Constructed. The result goes through the
        non-raising validated assignment (ADR-0050, ADR-0165). None or a value
        that is not a committed member leaves current at its prior value
        (initially None), with no notification. So does a disposing composite.
        """
        super()._on_construct()
        # Children whose construct population started are joined, not restarted.
        joined: list[VM] = []
        if not self._populated:
            if self._population_superseded():
                return
            initial_count = len(self._children)
            self._population_joined = joined
            try:
                self._populate_children()
            except Exception:
                if not self._populated:
                    while len(self._children) > initial_count:
                        self._remove_at(len(self._children) - 1)
                raise
            finally:
                self._population_joined = None
            self._populated = True

        def apply_initial_current() -> None:
            if self._current_selector is None:
                return
            initial = self._current_selector(self)
            if initial is not None:
                self._apply_selector_result(initial)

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
            after=apply_initial_current,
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
        """Set current=None then destruct all children in the destruct order.

        The clear opens no membership transaction and is never refused, so it
        also runs while another thread holds a transaction, inside this
        composite's own transaction and while disposal is deferred
        (spec/06 §5, ADR-0173).
        """
        self._apply_current_change(None, kind=_CLEAR)
        if self._is_disposed():
            # A disposal from the clear's callbacks ran when the lease ended.
            # Like a C# walk whose owner is disposed, the walk destructs no
            # child and the user on_destruct does not run after dispose (#735).
            return
        self._complete_lifecycle_hook_after(
            self._transition_children(
                _in_destruct_order(self.snapshot(), self._destruct_order),
                construct=False,
                after=super()._on_destruct,
            )
        )

    def dispose(self) -> None:
        """Dispose cascade (LIFE-013): depth-first dispose each child, then self."""
        # R5.7: refused inside an evaluation frame before anything changes, else untracked.
        if _native.active and in_frame():
            _native.call("dispose()", lambda: _CompositeVMBase.dispose(self))
            return
        # Disposal starts here, also when a transaction defers the rest (R3.4, R13.3 steps 1, 2).
        if not self._begin_disposal():
            return
        with self._membership_condition:
            if self._dispose_requested:
                return
            if get_ident() in self._current_publication_threads:
                self._dispose_deferred = True
                return
            if not wait_for_foreign_transaction_locked(self):
                return
            if self._membership_transaction_active or self._active_current_publications > 0:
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

    def _transaction_ending_locked(self) -> None:
        # The transaction ends, so no staged change remains uncommitted.
        self._transaction_staged = False

    def _dispose_gate_open_locked(self) -> bool:
        """A deferred dispose waits while a Current change is being published (#1064)."""
        return self._active_current_publications == 0

    def _end_current_publication(self, *, propagate_dispose_failure: bool) -> None:
        with self._membership_condition:
            self._active_current_publications -= 1
            self._current_publication_threads.remove(get_ident())
            dispose = (
                self._active_current_publications == 0
                and not self._membership_transaction_active
                and self._dispose_deferred
            )
            # The deferral stays set until dispose() admits it (#1064).
            self._membership_condition.notify_all()
        if dispose:
            try:
                self.dispose()
            except BaseException:
                if propagate_dispose_failure:
                    raise

    def _on_dispose(self) -> None:
        """Complete and dispose the collection_changed subject."""
        subject = self._collection_changed_subject
        if not subject.is_disposed:
            # A raising completion observer must not skip the dispose (#1072).
            run_every_step(subject.on_completed, subject.dispose)

    # ── Factory hook (overridden by subclasses) ───────────────────────────────

    def _populate_children(self) -> None:
        """Called once during construct() to add children from factory.

        Default: no-op (children were added manually via append/insert/etc.).
        Subclasses override to evaluate their factory.
        """

    def _join_if_pending(self, child: VM) -> None:
        join_if_pending(self, child)

    def _attach_population(self, children: Iterable[VM], *, dispose_refused: bool = False) -> None:
        """Attach one factory population as an all-or-nothing transaction.

        Until the population commits, its candidates are not members for
        selection: the ``current`` setter raises ValueError and the construct
        walk's assignment ignores them (spec/06 §4.3, ADR-0173).

        With ``dispose_refused``, a refusal before the first candidate's construct
        starts disposes the candidates nobody owns. A failure after a construct
        starts rolls back and disposes nothing, so the population stays retryable
        (spec/06 §6, ADR-0224, COMP-040).
        """
        candidates = list(children)
        hooks_started = False

        def mark_hooks_started() -> None:
            nonlocal hooks_started
            hooks_started = True

        try:
            if any(child is None for child in candidates):
                raise child_is_none()
            if len({id(child._ownership_identity) for child in candidates}) != len(candidates):
                raise ValueError(
                    "factory population contains a duplicate child identity "
                    "(duplicate canonical child identity)"
                )
            attach_population(
                self, self, candidates, admission=self, on_hooks_started=mark_hooks_started
            )
        finally:
            # Runs after the transaction ends, on failure and on success (ADR-0218).
            if dispose_refused and candidates and not hooks_started:
                dispose_unowned_candidates(self, candidates)

    # ── Member hooks (overridden by KeyedCompositeVM) ─────────────────────────
    #
    # Each one runs under the membership gate, in the section that commits the
    # change and before anything publishes it. It must not call back.

    def _member_admitted_locked(self, child: VM) -> None:
        """An add, insert, replacement or population admitted *child*."""

    def _member_left_locked(self, child: VM) -> None:
        """*child* left for good. The rollback of a failed change is no leave."""

    def _current_committed_locked(self, value: VM | None) -> None:
        """A selection or a clear made *value* current. The leave of a child reports itself."""

    def _lost_key_locked(self, child: VM) -> bool:
        """Whether the running call of a ``KeyedCompositeVM`` must not select or remove *child*.

        The child then lost its key after the call found it. The section that commits the
        change asks first.
        """
        return False

    # ── Private helpers ───────────────────────────────────────────────────────

    def _stage_admission_locked(self, children: Sequence[VM]) -> None:
        """Mark *children* attached but not admitted (spec/06 §4.3 rules 2 and 4)."""
        self._staged_population = tuple(children)
        self._transaction_staged = True

    def _unstage_admission_locked(self) -> None:
        """Drop the staging of a failed attach, before its transfers roll back."""
        self._staged_population = None

    def _admit_locked(self) -> None:
        """Admit the staged child or population (spec/06 §4.3 rules 2 and 4).

        It becomes a member for selection before collection-changed
        publishes, and the owner thread may select again.
        """
        staged = self._staged_population
        self._staged_population = None
        self._transaction_staged = False
        for child in staged or ():
            self._member_admitted_locked(child)

    def _admit_after_transfer_commit(self) -> None:
        """Admit the staged child or population after the transfer commits.

        It runs after the old parents' detach commits and before
        collection-changed (spec/06 §4.3 rule 2). An earlier admission would
        let another thread select a moved child here while the old parent's
        detach clear can still reset its ``is_current`` flag (COMP-006).
        """
        with self._membership_gate:
            self._admit_locked()

    def _disposal_pending_locked(self) -> bool:
        return self._dispose_requested or self._dispose_deferred

    def _is_committed_member_locked(self, value: VM) -> bool:
        """Contained, and not staged by an add or population (rule 2)."""
        staged = self._staged_population
        return (
            staged is None or not any(child is value for child in staged)
        ) and is_indexed_member(self._member_index, value)

    def _caller_owns_uncommitted_transaction_locked(self) -> bool:
        """The caller owns this composite's uncommitted transaction (rule 4)."""
        return (
            self._transaction_staged
            and self._membership_transaction_active
            and self._membership_transaction_owner == get_ident()
        )

    def _selection_refusal_locked(
        self, value: VM | None, *, disposed: bool, require_constructed: bool = False
    ) -> Exception | None:
        """The refusal of a selection of *value*, or None (spec/06 §4.3 rules 2-4).

        *require_constructed* (``select_component`` and ``select_child``) also
        refuses a child that is not Constructed now, with the predicate error
        (spec/06 §3.1). The check runs at the commit, so a destruct after the
        entry check cannot pass it (#1220, #1229).

        *disposed* keeps the post-dispose behavior: a null clear that would
        change a disposed composite raises, as it always has (chapter 01 §4).
        After Disposed, re-assigning the child that is already current changes
        nothing and stays the no-op it always was; while disposal is only
        requested or deferred, it is refused like any non-null selection
        (rule 3).
        """
        if self._caller_owns_uncommitted_transaction_locked():
            return transaction_in_progress()
        if value is None:
            return _selection_while_disposing() if disposed and self._current is not None else None
        if self._disposal_pending_locked():
            return None if disposed and value is self._current else _selection_while_disposing()
        # A Disposed child is not a member for selection (spec/06 §4.3 rule 2,
        # ADR-0189).
        if (
            not self._is_committed_member_locked(value)
            or value.status is ConstructionStatus.DISPOSED
        ):
            return ValueError(
                f"Cannot set current to '{getattr(value, 'name', value)!r}': "
                "it is not a member of this composite."
            )
        if require_constructed and value.status is not ConstructionStatus.CONSTRUCTED:
            return _cannot_select(value)
        return None

    def _selection_silenced_locked(self, value: VM | None) -> bool:
        """A non-null selection while this composite is Destructing (rule 8).

        Checked after the refusals of rules 2, 3 and 4, which keep their
        errors. It changes nothing and raises nothing (ADR-0188). The status
        is Destructing before the destruct clear runs, so this read under the
        membership gate never lets a selection outlive the clear.
        """
        return value is not None and self._status is ConstructionStatus.DESTRUCTING

    def _set_current(
        self,
        value: VM | None,
        *,
        async_sel: bool,
        require_constructed: bool = False,
        silent: bool = False,
    ) -> None:
        """Apply the current change, optionally dispatching via foreground.

        *silent* (the child ``select`` and ``deselect`` paths) turns every
        refusal into a no-op (ADR-0188).
        """
        if not async_sel:
            self._apply_current_change(
                value, kind=_CHILD if silent else _CALL, require_constructed=require_constructed
            )
            return
        # The call validates now and raises as the synchronous setter does;
        # the delivery validates again (spec/06 §4.3 rule 7).
        disposed = self._is_disposed()
        with self._membership_gate:
            refusal = self._selection_refusal_locked(
                value, disposed=disposed, require_constructed=require_constructed
            )
            silenced = self._selection_silenced_locked(value)
        if refusal is not None:
            if silent:
                return
            raise refusal
        if silenced:
            return
        captured = value

        def _dispatch(scheduler: SchedulerBase, state: object | None) -> None:
            self._apply_current_change(
                captured, kind=_DELIVERY, require_constructed=require_constructed
            )

        self._dispatcher.foreground.schedule(_dispatch)

    def _apply_current_change(
        self,
        value: VM | None,
        *,
        kind: str,
        only_replacing: VM | None = None,
        require_constructed: bool = False,
    ) -> None:
        """Change ``current`` without a membership transaction (spec/06 §4.3).

        Validation and the commit of ``current`` and both ``is_current`` flags
        run under the coordination lane and the membership gate; another
        thread's transaction neither fails nor delays it. The publication runs
        after both are released, under the current-publication lease, so a
        dispose from the callbacks is deferred until they return. *kind* is
        ``_CALL`` (a refusal raises), ``_CHILD`` (the child ``select`` and
        ``deselect`` paths: a refusal is a silent no-op, ADR-0188),
        ``_DELIVERY`` (an async delivery or the walk's assignment: a refusal
        is a silent no-op), ``_CLEAR`` (the destruct or detach clear: never
        refused) or ``_DISPOSE_CLEAR`` (the dispose clear: skipped while this
        composite's own disposal is pending or done, ADR-0189 rule 6). A
        non-null selection while the composite is Destructing changes nothing
        for every kind (rule 8). With *only_replacing*, the change applies
        only while that child is still current: a transaction clears the child
        it detached, never a selection made after the detach (#1064).
        """
        clear = kind in (_CLEAR, _DISPOSE_CLEAR)
        if clear:
            # A clear with nothing to clear skips the global lane.
            with self._membership_gate:
                if self._current is None:
                    return
        disposed = not clear and self._is_disposed()
        with _current_change_coordinator:
            with self._membership_gate:
                if kind == _DISPOSE_CLEAR and (
                    self._disposal_pending_locked() or self._status is ConstructionStatus.DISPOSED
                ):
                    return
                if not clear:
                    if value is not None and self._lost_key_locked(value):
                        return
                    refusal = self._selection_refusal_locked(
                        value, disposed=disposed, require_constructed=require_constructed
                    )
                    if refusal is not None:
                        if kind == _CALL:
                            raise refusal
                        return
                    if self._selection_silenced_locked(value):
                        return
                previous = self._current
                if previous is value or (
                    only_replacing is not None and previous is not only_replacing
                ):
                    return
                self._current = value
                self._current_committed_locked(value)
                previous_flag_changed = (
                    previous._commit_is_current(False) if previous is not None else False
                )
                value_flag_changed = value._commit_is_current(True) if value is not None else False
                self._active_current_publications += 1
                self._current_publication_threads.append(get_ident())
        try:
            self._finish_current_change(
                previous,
                value,
                previous_flag_changed=previous_flag_changed,
                value_flag_changed=value_flag_changed,
            )
        except BaseException:
            self._end_current_publication(propagate_dispose_failure=False)
            raise
        # An explicit flag: callers such as the walk run inside an except
        # clause, so sys.exc_info() cannot tell success from failure (#1152).
        self._end_current_publication(propagate_dispose_failure=True)

    def _detach_clearing_current(self, detached: VM) -> None:
        """Free *detached* and clear it as current in one locked section (#1219).

        Under the coordination lane and the membership gate, *detached* loses
        this composite as its parent and, while it is still current, the same
        section clears ``current`` and its flag (spec/06 §4.3 rule 6). No
        other composite can adopt and select the child in between, so the
        clear never resets the flag of a selection elsewhere (COMP-006). The
        publication runs after both locks are released, under the
        current-publication lease, as in :meth:`_apply_current_change`.
        """
        probe = self._detach_probe_for_testing
        if probe is not None:
            probe(detached)
        with _current_change_coordinator:
            with self._membership_gate:
                if detached._parent is self:
                    detached._set_parent(None)
                self._member_left_locked(detached)
                if self._current is not detached:
                    return
                self._current = None
                previous_flag_changed = detached._commit_is_current(False)
                self._active_current_publications += 1
                self._current_publication_threads.append(get_ident())
        try:
            self._finish_current_change(
                detached,
                None,
                previous_flag_changed=previous_flag_changed,
                value_flag_changed=False,
            )
        except BaseException:
            self._end_current_publication(propagate_dispose_failure=False)
            raise
        self._end_current_publication(propagate_dispose_failure=True)

    def _apply_selector_result(self, value: VM) -> None:
        """Assign the Current(selector) result of a construct walk (#1064).

        The non-raising validated assignment of spec/06 §3.2 (ADR-0165,
        ADR-0173). It is a silent no-op while the composite is disposing,
        when *value* is not a committed member (not contained, or staged by an
        add or population whose rollback could still remove it), and on a
        thread that owns this composite's uncommitted transaction.
        """
        self._apply_current_change(value, kind=_DELIVERY)

    def _finish_current_change(
        self,
        previous: VM | None,
        value: VM | None,
        *,
        previous_flag_changed: bool,
        value_flag_changed: bool,
    ) -> None:
        """Publish one committed selection change outside the membership gate.

        While native tracking is on, a selection move is one library mutation:
        ``current`` and both ``is_current`` flags commit before the first
        delivery and settle once, after the callback (R15.2).
        """
        if not _native.active:
            self._publish_current_change(previous, value, previous_flag_changed, value_flag_changed)
            return

        def move() -> None:
            _native.commit(self, "current")
            if previous is not None and previous_flag_changed:
                _native.commit(previous, "is_current")
            if value is not None and value_flag_changed:
                _native.commit(value, "is_current")
            self._publish_current_change(previous, value, previous_flag_changed, value_flag_changed)

        # Outside a public selection call (a destruct or dispose clear, the walk's
        # selector) it is the outermost operation, inside a hook: its drain failure
        # is stream-fed. Inside a public call, that call's operation settles.
        _native.run(None, move, stream_fed=True)

    def _publish_current_change(
        self,
        previous: VM | None,
        value: VM | None,
        previous_flag_changed: bool,
        value_flag_changed: bool,
    ) -> None:
        # Update IsCurrent on affected children.
        if previous is not None and previous_flag_changed:
            previous._publish_is_current()
        if value is not None and value_flag_changed:
            value._publish_is_current()

        # Emit PropertyChangedMessage("current") on the hub; the move committed it.
        _notify_committed(self, "current")

        # Invoke the optional builder-registered on_current_changed callback
        # AFTER state update + hub publish + INPC raise so every observer sees
        # the new value consistently (spec/06 §3.2, ADR-0042 §5.2).
        if self._on_current_changed is not None:
            self._on_current_changed(value)


# ---------------------------------------------------------------------------
# CompositeVM — non-modeled composite
# ---------------------------------------------------------------------------


class CompositeVM(Generic[VM], _CompositeVMBase[VM]):
    """Non-modeled composite viewmodel.

    Children are supplied by an optional factory ``() -> Iterable[VM]``
    evaluated lazily on the first ``construct()``.

    Use ``CompositeVM.builder()`` to create instances.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    @overload
    @deprecated(
        "children_factory and current_selector are deprecated; use children and current (#1593)."
    )
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children_factory: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current_selector: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children: Callable[[], Iterable[VM]] | None = None,
        children_factory: Callable[[], Iterable[VM]] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current: Callable[[Iterable[VM]], VM | None] | None = None,
        current_selector: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None:
        resolved_children = resolve_optional(
            "CompositeVM", "children", children, "children_factory", children_factory
        )
        resolved_current = resolve_optional(
            "CompositeVM", "current", current, "current_selector", current_selector
        )
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
            async_selection=async_selection,
            auto_construct_on_add=auto_construct_on_add,
            on_construct=on_construct,
            on_destruct=on_destruct,
            current_selector=resolved_current,
            on_current_changed=on_current_changed,
            destruct_order=destruct_order,
        )
        self._children_factory: Callable[[], Iterable[VM]] | None = resolved_children

    @staticmethod
    def builder() -> CompositeVMBuilder[VM]:
        """Return a new immutable builder for :class:`CompositeVM`."""
        from vmx.composites.builders import CompositeVMBuilder

        return CompositeVMBuilder()

    @classmethod
    def create(
        cls,
        *,
        name: str | None = None,
        hub: MessageHubProto[Message] | None = None,
        dispatcher: Dispatcher | None = None,
        children: Callable[[], Iterable[VM]] | None = None,
        hint: str = "",
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        current: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> CompositeVM[VM]:
        """Construct a :class:`CompositeVM` from keyword options in one call.

        An additive alternative to :meth:`builder` (ADR-0055; spec/10-builders.md §7).
        Delegates to :class:`CompositeVMBuilder`, so required-field validation
        (``BuilderValidationError`` on a missing ``name``/``hub``/``dispatcher``/
        ``children``)
        and the resulting VM are identical to the fluent path. ``children`` is
        required (pass ``lambda: ()`` for an initially empty composite).
        """
        from vmx.composites.builders import CompositeVMBuilder

        builder: CompositeVMBuilder[VM] = CompositeVMBuilder()
        builder = (
            builder.hint(hint)
            .async_selection(async_selection)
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
        if current is not None:
            builder = builder.current(current)
        if on_current_changed is not None:
            builder = builder.on_current_changed(on_current_changed)
        if on_construct is not None:
            builder = builder.on_construct(on_construct)
        if on_destruct is not None:
            builder = builder.on_destruct(on_destruct)
        return builder.build()

    def _populate_children(self) -> None:
        if self._children_factory is None:
            return
        self._attach_population(self._children_factory())


# ---------------------------------------------------------------------------
# CompositeVMOf — modeled composite
# ---------------------------------------------------------------------------


class CompositeVMOf(Generic[M, VM], _CompositeVMBase[VM]):
    """Modeled composite viewmodel.

    Children are produced by:
    1. Evaluating ``children_models()`` to get an ``Iterable[M]``.
    2. Mapping each ``M`` via ``child_model_to_child_view_model(m)`` to a ``VM``.

    Use ``CompositeVMOf.builder()`` to create instances.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children_models: Callable[[], Iterable[M]],
        child_model_to_child_view_model: Callable[[M], VM],
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    @overload
    @deprecated(
        "child_model_to_child_vm and current_selector are deprecated; "
        "use child_model_to_child_view_model and current (#1593)."
    )
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children_models: Callable[[], Iterable[M]],
        child_model_to_child_vm: Callable[[M], VM],
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current_selector: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        async_selection: bool = False,
        auto_construct_on_add: bool = False,
        children_models: Callable[[], Iterable[M]],
        child_model_to_child_view_model: Callable[[M], VM] | _Unset = UNSET,
        child_model_to_child_vm: Callable[[M], VM] | _Unset = UNSET,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        current: Callable[[Iterable[VM]], VM | None] | None = None,
        current_selector: Callable[[Iterable[VM]], VM | None] | None = None,
        on_current_changed: Callable[[VM | None], None] | None = None,
        destruct_order: ChildOrder = ChildOrder.INSERTION,
    ) -> None:
        mapper = resolve_required(
            "CompositeVMOf",
            "child_model_to_child_view_model",
            child_model_to_child_view_model,
            "child_model_to_child_vm",
            child_model_to_child_vm,
        )
        resolved_current = resolve_optional(
            "CompositeVMOf", "current", current, "current_selector", current_selector
        )
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
            async_selection=async_selection,
            auto_construct_on_add=auto_construct_on_add,
            on_construct=on_construct,
            on_destruct=on_destruct,
            current_selector=resolved_current,
            on_current_changed=on_current_changed,
            destruct_order=destruct_order,
        )
        self._children_models: Callable[[], Iterable[M]] = children_models
        self._child_model_to_child_vm: Callable[[M], VM] = mapper

    @staticmethod
    def builder() -> CompositeVMOfBuilder[M, VM]:
        """Return a new immutable builder for :class:`CompositeVMOf`."""
        from vmx.composites.builders import CompositeVMOfBuilder

        return CompositeVMOfBuilder()

    def _populate_children(self) -> None:
        # A projector that raises disposes the children it already built
        # (#1324); the composite keeps no children.
        children: list[VM] = []
        try:
            for model in self._children_models():
                children.append(self._child_model_to_child_vm(model))
        except BaseException:
            dispose_unowned_candidates(self, children)
            raise
        # A projector that raises, or a population that the preflight refuses,
        # disposes the children nobody owns (spec/06 §6, ADR-0224); the composite
        # keeps no children.
        self._attach_population(children, dispose_refused=True)
