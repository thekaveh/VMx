"""Ownership of child view-models: the reservation, the parent interface and the parent transfer.

A child's ownership lock is held by one ownership transaction, an add or a
transfer. ``_ParentCompositeVM`` is the parent interface that the containers
and the forwarding decorators implement, and ``_begin_parent_transfer`` stages
a child's move from one parent to another. ``vmx.components.base`` re-exports
the names that its own code and the tests use.
"""

from __future__ import annotations

import threading
from abc import ABC, abstractmethod
from collections.abc import Callable, Iterable, Iterator
from contextlib import contextmanager
from typing import TYPE_CHECKING

from vmx._wait_for_graph import WAITS

if TYPE_CHECKING:
    from vmx.components.base import _ComponentVMBase


# Ownership tokens retain their child reservation through construction and
# commit/rollback. The coordinator serializes only non-blocking lock-set
# attempts; no thread may wait for a child identity while retaining it.
_OWNERSHIP_TRANSACTION_GATE = threading.RLock()


def _hold_ownership_identity(identity: _ComponentVMBase) -> bool:
    """Take one hold of *identity*'s ownership lock without waiting.

    The first hold records the calling thread as the lock's holder in the
    wait-for graph, so a thread that waits for the lock can see the cycle
    (spec/03 §4.1, #1155). The lock is recursive, so the count keeps the
    holder recorded until its last hold is released.
    """
    if not identity._ownership_lock.acquire(blocking=False):
        return False
    identity._ownership_holds += 1
    if identity._ownership_holds == 1:
        WAITS.acquire(identity._ownership_lock, threading.get_ident())
    return True


def _release_ownership_identity(identity: _ComponentVMBase) -> None:
    """Release one hold; the last one clears the holder before it wakes waiters."""
    identity._ownership_holds -= 1
    if identity._ownership_holds == 0:
        WAITS.release(identity._ownership_lock)
    identity._ownership_lock.release()


def _wait_for_ownership_identity(identity: _ComponentVMBase) -> None:
    """Wait until another thread releases *identity*'s ownership lock.

    The wait records an edge in the wait-for graph. When that edge would close
    a cycle, raise ``RuntimeError`` before any mutation instead of waiting
    (spec/03 §4.1, ADR-0172).
    """
    caller = threading.get_ident()
    if not WAITS.try_begin_wait(identity._ownership_lock, caller):
        raise RuntimeError(
            "ownership transaction is in progress on a thread that waits for this "
            "one; waiting would deadlock"
        )
    try:
        identity._ownership_lock.acquire()
        identity._ownership_lock.release()
    finally:
        WAITS.end_wait(caller)


def _acquire_ownership_identities(
    identities: Iterable[_ComponentVMBase],
) -> list[_ComponentVMBase]:
    """Acquire a complete identity set without hold-and-wait deadlocks."""
    ordered = sorted({id(identity): identity for identity in identities}.values(), key=id)
    while True:
        acquired: list[_ComponentVMBase] = []
        blocked: _ComponentVMBase | None = None
        with _OWNERSHIP_TRANSACTION_GATE:
            for identity in ordered:
                if _hold_ownership_identity(identity):
                    acquired.append(identity)
                else:
                    blocked = identity
                    break
            if blocked is None:
                return acquired
            for identity in reversed(acquired):
                _release_ownership_identity(identity)

        # Wait outside the coordinator and without retaining any child that
        # this call acquired. Once the blocker moves, retry the complete set
        # atomically.
        _wait_for_ownership_identity(blocked)


@contextmanager
def _ownership_reservation_batch(children: Iterable[_ComponentVMBase]) -> Iterator[None]:
    """Pre-acquire a multi-child identity set without waiting under the coordinator."""
    identities = _acquire_ownership_identities(child._ownership_identity for child in children)
    try:
        yield
    finally:
        for identity in reversed(identities):
            _release_ownership_identity(identity)


@contextmanager
def _exclusive_ownership_reservation_batch(
    children: Iterable[_ComponentVMBase],
) -> Iterator[None]:
    """Reserve identities and reject same-thread nested ownership mutations."""
    identities = _acquire_ownership_identities(child._ownership_identity for child in children)
    if any(identity._ownership_in_progress for identity in identities):
        for identity in reversed(identities):
            _release_ownership_identity(identity)
        raise RuntimeError("ownership transaction is already in progress")
    for identity in identities:
        identity._ownership_in_progress = True
    try:
        yield
    finally:
        for identity in identities:
            identity._ownership_in_progress = False
        for identity in reversed(identities):
            _release_ownership_identity(identity)


# ---------------------------------------------------------------------------
# Internal parent interface (mirrors C# IParentCompositeVM)
# ---------------------------------------------------------------------------


class _ParentCompositeVM(ABC):
    """Minimal parent interface used by a child VM for selection delegation.

    Implemented by composite and group base classes. Not part of the public API.
    """

    @property
    @abstractmethod
    def owner(self) -> _ComponentVMBase: ...

    @property
    @abstractmethod
    def owner_parent(self) -> _ParentCompositeVM | None: ...

    @property
    @abstractmethod
    def current_child(self) -> object | None: ...

    @property
    def supports_child_selection(self) -> bool:
        """Whether a child of this parent can meaningfully be selected.

        ``True`` for composites (which own a Current slot); ``False`` for
        groups, whose children are peers with no selection slot. A child uses
        this to keep ``can_select`` honest — a group child reported
        ``can_select == True`` while ``select()`` was an inert no-op.
        """
        return True

    @abstractmethod
    def select_child(self, vm: _ComponentVMBase) -> None: ...

    @abstractmethod
    def deselect_child(self, vm: _ComponentVMBase) -> None: ...

    def _child_disposed(self, vm: _ComponentVMBase) -> None:  # noqa: B027
        """Called once after *vm* published Disposed from its own ``dispose()``.

        A composite clears ``current`` while *vm* is still current (spec/06
        §4.3 rule 9, ADR-0189). Other parents keep this no-op.
        """

    @abstractmethod
    def contains_child(self, vm: _ComponentVMBase) -> bool: ...

    @abstractmethod
    def detach_for_transfer(self, vm: _ComponentVMBase) -> _ParentTransfer: ...


class _ParentTransfer:
    """One-shot staged removal that can be committed or rolled back."""

    def __init__(self, commit: Callable[[], None], rollback: Callable[[], None]) -> None:
        self._commit = commit
        self._rollback = rollback
        self._finished = False

    def commit(self) -> None:
        if self._finished:
            raise RuntimeError("parent transfer is already finished")
        self._finished = True
        self._commit()

    def rollback(self) -> None:
        if self._finished:
            raise RuntimeError("parent transfer is already finished")
        self._finished = True
        self._rollback()


def _commit_parent_transfer(transfer: _ParentTransfer | None) -> BaseException | None:
    """Commit ownership, retaining a late failure until destination publication."""
    if transfer is None:
        return None
    try:
        transfer.commit()
    except BaseException as error:
        return error
    return None


def _begin_parent_transfer(
    child: _ComponentVMBase, destination: _ParentCompositeVM
) -> _ParentTransfer:
    """Validate exclusive ownership/cycles and stage any old-parent removal."""
    identity = child._ownership_identity
    _acquire_ownership_identities((identity,))
    if identity._ownership_in_progress:
        _release_ownership_identity(identity)
        raise RuntimeError(f"Cannot transfer {child.name!r}: ownership transaction is in progress")
    identity._ownership_in_progress = True
    try:
        if destination.contains_child(child):
            raise ValueError(
                f"Cannot add {child.name!r}: destination already contains that identity"
            )
        if identity._member_owner is not None:
            raise ValueError(f"Cannot add {child.name!r}: it already has an owner")

        # The owner walk of the registration (spec/02 §7.1 rule 1) also refuses a
        # cycle that runs through a member owner (LIFE-027, ADR-0510).
        if destination.owner._ownership_identity is identity or would_close_owner_cycle(
            destination.owner, identity
        ):
            raise ValueError(f"Cannot add {child.name!r}: operation would create a parent cycle")

        ownership_parent = child._ownership_parent
        staged = None if ownership_parent is None else ownership_parent.detach_for_transfer(child)
    except BaseException:
        identity._ownership_in_progress = False
        _release_ownership_identity(identity)
        raise

    def finish(commit: bool) -> None:
        try:
            if staged is not None:
                (staged.commit if commit else staged.rollback)()
        finally:
            identity._ownership_in_progress = False
            _release_ownership_identity(identity)

    return _ParentTransfer(lambda: finish(True), lambda: finish(False))


def would_close_owner_cycle(owner: _ComponentVMBase, identity: _ComponentVMBase) -> bool:
    """True when *identity* is an owner above *owner*, at any depth (spec/02 §7.1, R11.3).

    From each view-model the walk goes up to the owner of its container, else
    to its parent in a hierarchy, else to the view-model that registered it.
    """
    cursor: _ComponentVMBase | None = owner
    visited: set[int] = set()
    while cursor is not None and id(cursor) not in visited:
        visited.add(id(cursor))
        link = cursor._ownership_parent
        parent: _ComponentVMBase | None = getattr(cursor, "_hierarchical_parent", None)
        if link is not None:
            cursor = link.owner._ownership_identity
        elif parent is not None:
            cursor = parent._ownership_identity
        else:
            cursor = cursor._member_owner
        if cursor is identity:
            return True
    return False
