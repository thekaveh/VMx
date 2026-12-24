"""KeyedCompositeVM — a composite that opens one child per key.

See spec/06-composite-vm.md §10, ADR-0452 and KEYED-001..KEYED-005.
"""

from __future__ import annotations

from collections.abc import Callable, Hashable
from enum import Enum
from functools import partial
from threading import get_ident
from typing import Generic, TypeVar

from vmx._first_failure import first_failure
from vmx._reactive import native as _native
from vmx.components._unowned_candidates import dispose_unowned_candidates, retire
from vmx.components.base import _ComponentVMBase
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

VM = TypeVar("VM", bound=_ComponentVMBase)
K = TypeVar("K", bound=Hashable)


class KeyedRetention(str, Enum):
    """What :meth:`KeyedCompositeVM.open` does with the child that was active before it."""

    #: The previous keyed child leaves: it is removed, destructed when Constructed, and disposed.
    DISPOSE_INACTIVE = "dispose_inactive"
    #: The previous child stays a member and keeps its key.
    RETAIN_ALL = "retain_all"


class _Operation(Generic[K, VM]):
    """A running ``open`` or ``close``, and what the member hooks told it.

    The hooks run on the thread that changes the members, which can be another one.
    """

    __slots__ = (
        "_thread",
        "acting",
        "adding",
        "admitted",
        "child",
        "failure",
        "kept",
        "key",
        "previous",
        "selected",
    )

    def __init__(self, key: K, previous: VM | None) -> None:
        self._thread = get_ident()
        self.key = key
        #: The child that was active when the call started.
        self.previous = previous
        #: The child that ``open`` selects.
        self.child: VM | None = None
        #: The new child that ``open`` adds now, until the add admits it.
        self.adding: VM | None = None
        #: The child with a key that the call selects or removes now, until the change commits.
        self.acting: VM | None = None
        #: Whether ``acting`` still had its key where that change commits.
        self.kept = False
        self.admitted = False
        self.selected = False
        #: The first failure of a step.
        self.failure: BaseException | None = None

    def attempt(self, step: Callable[[], object]) -> bool:
        """Run *step* and keep its failure. Return False when it failed."""
        failure = first_failure(step)
        if self.failure is None:
            self.failure = failure
        return failure is None

    def is_own(self, expected: VM | None, child: VM) -> bool:
        """Whether a change of *child* on this thread is the call's own change."""
        return expected is child and self._thread == get_ident()

    def raise_failure(self) -> None:
        if self.failure is not None:
            raise self.failure


class KeyedCompositeVM(CompositeVM[VM], Generic[K, VM]):
    """A composite that opens one child per key: a tab, a mode or a selected kind.

    :meth:`open` selects the child of a key, or creates, adds, constructs and selects a new
    one. The retention policy says what happens to the child that was active before. The
    composite always constructs an added child while it is Constructed, and it selects
    synchronously.

    The inherited operations stay available. A child that they add has no key, and a keyed
    child that they take out loses its key and is not disposed. Selecting through ``current``
    disposes nothing. ``builder()`` and ``create()`` make a plain :class:`CompositeVM`.

    Keys are hashable and must keep a stable equality and hash (spec/06 §10).
    """

    def __init__(
        self,
        name: str,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        *,
        retention: KeyedRetention = KeyedRetention.DISPOSE_INACTIVE,
    ) -> None:
        super().__init__(
            name=name,
            hub=hub,
            dispatcher=dispatcher,
            auto_construct_on_add=True,
            current=lambda _children: self._last_active,
        )
        self._retention = KeyedRetention(retention)
        # The keyed children, and the key of each one by its id: a child class may define
        # ``__eq__``. Both change under the membership gate, in the member hooks.
        self._child_of_key: dict[K, VM] = {}
        self._key_of_child: dict[int, K] = {}
        self._operation: _Operation[K, VM] | None = None
        # The keyed child that a reconstruct selects again (rule 8).
        self._last_active: VM | None = None

    # The keys change only with the members, and ``active_key`` changes only with ``current``,
    # so both read those native nodes (R15.1).

    @property
    def active_key(self) -> K | None:
        """The key of ``current``, or None when nothing or a child without a key is current."""
        if _native.active:
            _native.track(self, "current")
            _native.track(self, "status")
        with self._membership_gate:
            if self._current is None or self._status is ConstructionStatus.DISPOSED:
                return None
            return self._key_of_child.get(id(self._current))

    def get(self, key: K) -> VM | None:
        """The child of *key*, or None."""
        if _native.active:
            _native.track(self, "count")
            _native.track(self, "status")
        with self._membership_gate:
            return (
                None if self._status is ConstructionStatus.DISPOSED else self._child_of_key.get(key)
            )

    def open(self, key: K, create: Callable[[K], VM]) -> VM:
        """Make the child of *key* current and return it.

        A key without a child gets the one that *create* returns: it is added, constructed
        while this composite is Constructed, and then selected. With
        ``KeyedRetention.DISPOSE_INACTIVE``, the child that was active before then leaves.

        The new child is constructed before the previous one leaves. When *create*, the add or
        the construct fails, the previous child stays current, a new child that nobody owns is
        disposed, and the failure is raised. A failure after the selection, such as a raising
        destruct of the previous child, is raised when the switch is complete.

        Raises :class:`RuntimeError` while another ``open`` or ``close`` of this composite
        runs. Nothing changes then.
        """
        # R5.7: refused inside an evaluation frame, else untracked. Each change inside is a
        # library mutation (R15.2).
        if _native.active:
            return _native.call("open()", partial(self._open, key, create))
        return self._open(key, create)

    def _open(self, key: K, create: Callable[[K], VM]) -> VM:
        operation = self._begin(key)
        try:
            child = self.get(key)
            refused = False
            if child is not None:
                self._expect(operation, child)
                select = partial(self._set_current, child, async_sel=False)
                refused = not self._attempt_keyed(child, operation, select)
                if not refused and not operation.kept:
                    child = None  # It lost the key after the lookup (rule 2).
            if child is None:
                child = create(key)
                self._expect(operation, child, adding=child)
                operation.attempt(partial(self.add, child))
                if not operation.admitted:
                    dispose_unowned_candidates(self, (child,))
                    operation.raise_failure()
                refused = not operation.attempt(partial(self._set_current, child, async_sel=False))
            leaving = self._leaving_after_selection(child, operation, refused=refused)
            if leaving is not None:
                self._leave(leaving, operation)
            operation.raise_failure()
            return child
        finally:
            self._operation = None

    def _expect(self, operation: _Operation[K, VM], child: VM, *, adding: VM | None = None) -> None:
        """Set the child that ``open`` selects, which it adds first when it is new."""
        with self._membership_gate:
            operation.child = child
            operation.adding = adding
            operation.selected = False

    def _attempt_keyed(
        self, child: VM, operation: _Operation[K, VM], change: Callable[[], object]
    ) -> bool:
        """Attempt this call's own selection or removal of *child*.

        The change does nothing when the child has lost its key by then
        (:meth:`_lost_key_locked`).
        """
        operation.kept = False
        operation.acting = child
        try:
            return operation.attempt(change)
        finally:
            operation.acting = None

    def _leaving_after_selection(
        self, child: VM, operation: _Operation[K, VM], *, refused: bool
    ) -> VM | None:
        """The child that leaves once *child* was selected or *refused*, if one does.

        It is the child that was active before a switch (rule 4), or a new child that the setter
        refused (rule 3).
        """
        with self._membership_gate:
            leaving: VM | None = None
            if operation.selected or self._last_active is child:
                # A callback can have made the previous child active again.
                if (
                    self._retention is KeyedRetention.DISPOSE_INACTIVE
                    and operation.previous is not child
                    and operation.previous is not self._last_active
                ):
                    leaving = operation.previous
            elif refused and operation.admitted:
                leaving = child
            return leaving if id(leaving) in self._key_of_child else None

    def close(self, key: K) -> bool:
        """End the child of *key*, under either retention policy.

        It leaves this composite, is destructed when it is Constructed, and is disposed. Return
        False when the key has no child.

        Raises :class:`RuntimeError` while another ``open`` or ``close`` of this composite
        runs. Nothing changes then.
        """
        if _native.active:
            return _native.call("close()", partial(self._close, key))
        return self._close(key)

    def _close(self, key: K) -> bool:
        operation = self._begin(key)
        try:
            child = self.get(key)
            if child is None:
                return False
            left = self._leave(child, operation)
            operation.raise_failure()
            return left
        finally:
            self._operation = None

    def _begin(self, key: K) -> _Operation[K, VM]:
        """Rule 1: one ``open`` or ``close`` at a time, on any thread."""
        with self._membership_gate:
            if self._operation is not None:
                raise RuntimeError(f"{self.name!r} is already opening or closing a key")
            operation: _Operation[K, VM] = _Operation(key, self._last_active)
            self._operation = operation
        return operation

    def _leave(self, child: VM, operation: _Operation[K, VM]) -> bool:
        """Remove *child* and end its life. Return False when this call did not remove it."""
        # ``remove`` also raises when a subscriber fails after the child has left, so only the
        # check under the gate tells: a child that kept its key until there left in the same
        # section.
        self._attempt_keyed(child, operation, partial(self.remove, child))
        left = operation.kept
        if left:
            operation.attempt(partial(retire, child))
        return left

    # ── Member hooks (under the membership gate) ──────────────────────────────

    def _member_admitted_locked(self, child: VM) -> None:
        # Only the add of the running ``open`` gives a key, and only once (rule 7).
        operation = self._operation
        if operation is None or not operation.is_own(operation.adding, child):
            return
        operation.adding = None
        operation.admitted = True
        self._child_of_key[operation.key] = child
        self._key_of_child[id(child)] = operation.key
        self._commit_keys_locked()

    def _member_left_locked(self, child: VM) -> None:
        if id(child) in self._key_of_child:
            del self._child_of_key[self._key_of_child.pop(id(child))]
            self._commit_keys_locked()
        if self._last_active is child:
            self._last_active = None

    def _lost_key_locked(self, child: VM) -> bool:
        operation = self._operation
        if operation is None or not operation.is_own(operation.acting, child):
            return False
        operation.acting = None
        operation.kept = id(child) in self._key_of_child
        return not operation.kept

    def _current_committed_locked(self, value: VM | None) -> None:
        operation = self._operation
        if operation is not None and value is not None and operation.child is value:
            operation.selected = True
        # The clear of a destruct keeps the child, so that the next construct selects it again.
        if value is None and self._status is ConstructionStatus.DESTRUCTING:
            return
        keyed = value is not None and id(value) in self._key_of_child
        self._last_active = value if keyed else None

    def _commit_keys_locked(self) -> None:
        """Commit the membership node again, which ``get()`` reads (R15.2).

        A key can change later than the children list.
        """
        if _native.active:
            _native.commit(self, "count")
