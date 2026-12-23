"""ChangeSet — keyed change marks that coalesce until the host takes them.

:class:`ChangeSet` collects ``added``, ``changed`` and ``removed`` marks per key
between two :meth:`ChangeSet.take` calls, so a host does one expensive action,
such as one redraw, for many changes. It is a standalone helper: it publishes
nothing on a message hub, observes no source and keeps no values or history.
Marks of one key coalesce by the table in spec/21-collections.md §10.1.
:meth:`ChangeSet.take` returns the pending changes and empties the set, and
:attr:`ChangeSet.pending` emits when a mark makes an empty set non-empty. See
ADR-0309.
"""

from __future__ import annotations

import threading
from dataclasses import dataclass
from functools import partial
from typing import Generic, Literal, TypeVar

from reactivex import Observable

from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject

K = TypeVar("K")

_Kind = Literal["added", "changed", "removed"]


@dataclass(frozen=True)
class ChangeSetDiff(Generic[K]):
    """The changes taken from a :class:`ChangeSet`, each tuple in first-mark order."""

    added: tuple[K, ...]
    changed: tuple[K, ...]
    removed: tuple[K, ...]


def _coalesce(previous: _Kind | None, mark: _Kind) -> _Kind | None:
    """The pending kind of a key after ``mark``; ``None`` means no pending change (§10.1)."""
    if previous is None:
        return mark
    if previous == "added":
        return None if mark == "removed" else "added"
    if previous == "changed":
        return "removed" if mark == "removed" else "changed"
    return "changed" if mark == "added" else "removed"


class ChangeSet(Generic[K]):
    """Keyed change marks between two takes; marks of one key coalesce (spec/21 §10).

    Every member is safe from any thread and runs under one internal lock.
    :attr:`pending` emits on the marking thread after the lock is released, so
    a subscriber may call :meth:`take` or mark again without deadlocking.
    """

    # The number of keys is one native node of registered reactive state,
    # ``count`` (R15.1): count and is_empty read it. A change is refused inside
    # an evaluation frame (R5.7), and commits the node after the lock is
    # released and before ``pending`` emits (R15.2).

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._entries: dict[K, _Kind] = {}
        self._pending: FanOutSubject[None] = FanOutSubject()
        self._disposed = False

    @property
    def count(self) -> int:
        """The number of keys with a pending change."""
        if _native.active:
            _native.track_object(self, "count")
        with self._lock:
            return len(self._entries)

    @property
    def is_empty(self) -> bool:
        """True when no key has a pending change."""
        if _native.active:
            _native.track_object(self, "count")
        with self._lock:
            return not self._entries

    @property
    def pending(self) -> Observable[None]:
        """A hot stream, without replay, that emits when a mark makes the set non-empty.

        It completes on :meth:`dispose`.
        """
        return completes_after_dispose(self._pending)

    def mark_added(self, key: K) -> None:
        """Mark ``key`` as added since the last take."""
        if _native.active:
            _native.refuse("mark_added()")
        self._mark(key, "added")

    def mark_changed(self, key: K) -> None:
        """Mark ``key`` as changed since the last take."""
        if _native.active:
            _native.refuse("mark_changed()")
        self._mark(key, "changed")

    def mark_removed(self, key: K) -> None:
        """Mark ``key`` as removed since the last take."""
        if _native.active:
            _native.refuse("mark_removed()")
        self._mark(key, "removed")

    def take(self) -> ChangeSetDiff[K]:
        """Return the pending changes, each list in the set's order, and empty the set.

        A mark made after this call belongs to the next take.
        """
        if _native.active:
            _native.refuse("take()")
        with self._lock:
            entries = self._entries
            self._entries = {}
        if _native.active and entries:
            _native.commit_object(self, "count")
        return ChangeSetDiff(
            added=tuple(key for key, kind in entries.items() if kind == "added"),
            changed=tuple(key for key, kind in entries.items() if kind == "changed"),
            removed=tuple(key for key, kind in entries.items() if kind == "removed"),
        )

    def dispose(self) -> None:
        """Clear the pending changes and complete :attr:`pending`. Idempotent."""
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        with self._lock:
            if self._disposed:
                return
            self._disposed = True
            emptied = bool(self._entries)
            self._entries = {}
        if _native.active:
            _native.release_object(self, *(("count",) if emptied else ()))
        self._pending.on_completed()

    def _mark(self, key: K, mark: _Kind) -> None:
        if _native.active:
            _native.mutate(None, partial(self.__store_mark, key, mark))
            return
        self.__store_mark(key, mark)

    def __store_mark(self, key: K, mark: _Kind) -> None:
        was_empty = False
        with self._lock:
            if self._disposed:
                return
            count = len(self._entries)
            next_kind = _coalesce(self._entries.get(key), mark)
            if next_kind is None:
                self._entries.pop(key, None)
            else:
                # Assigning a known key keeps its position in the order.
                was_empty = not self._entries
                self._entries[key] = next_kind
            count_changed = len(self._entries) != count
        if count_changed and _native.active:
            _native.commit_object(self, "count")
        if was_empty:
            self._pending.on_next(None)
