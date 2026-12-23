"""SelectionSet[K] — keyed multi-selection beside a container's ``Current`` item.

:class:`SelectionSet` holds the selected keys of a collection in selection
order. It is a standalone helper: it has no source, publishes nothing on a
message hub, and never changes ``Current`` or ``IsCurrent``. It names keys,
not view-models, so a recycled or disposed view-model carries no stale
selection. See spec/21-collections.md §11 and ADR-0324.
"""

from __future__ import annotations

from collections import deque
from collections.abc import Callable, Iterable
from functools import partial
from typing import Generic, TypeVar

from reactivex import Observable

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject

K = TypeVar("K")


class SelectionSet(Generic[K]):
    """A set of selected keys that keeps selection order (spec/21 §11).

    :attr:`items` lists the selected keys in selection order: a newly selected
    key goes last, and a key that stays selected keeps its place. Every
    operation that changes the keys or their order emits the new items once on
    :attr:`changed`. An operation that changes nothing emits nothing.

    Changes are delivered in order. A subscriber that changes the set while it
    receives a value queues its change behind that value, so every subscriber
    sees the values in the order they happened.

    :meth:`dispose` empties the set without emitting, completes
    :attr:`changed`, and turns every later operation into a no-op.

    The helper is used from one thread and takes no locks.
    """

    # The keys are one native node of registered reactive state, ``items``
    # (R15.1). An operation is refused inside an evaluation frame and runs
    # untracked, with the ``==`` and ``hash`` of the keys (R5.7). It commits the
    # node before it emits or queues its value (R15.2).

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(self) -> None:
        # Insertion order is selection order. A dict keeps each key once, and a
        # key that is removed and selected again moves to the end.
        self._keys: dict[K, None] = {}
        self._disposed = False
        # Every subscriber gets each change, even after one raises, and none is
        # detached (spec/03 §3.6, ADR-0191).
        self._changes: FanOutSubject[tuple[K, ...]] = FanOutSubject()
        # Values waiting for delivery. A subscriber that changes the set while a
        # value is delivered queues its value behind that one.
        self._pending: deque[tuple[K, ...]] = deque()
        self._emitting = False

    @property
    def items(self) -> tuple[K, ...]:
        """The selected keys in selection order. Empty after :meth:`dispose`."""
        if _native.active:
            _native.track_object(self, "items")
        return tuple(self._keys)

    @property
    def count(self) -> int:
        """The number of selected keys."""
        if _native.active:
            _native.track_object(self, "items")
        return len(self._keys)

    @property
    def changed(self) -> Observable[tuple[K, ...]]:
        """Hot stream of the new :attr:`items`, one value per effective operation.

        It replays nothing to a new subscriber. It completes without a value
        when the set is disposed.
        """
        return completes_after_dispose(self._changes)

    def contains(self, key: K) -> bool:
        """Return whether *key* is selected."""
        if _native.active:
            _native.track_object(self, "items")
        return key in self._keys

    def add(self, key: K) -> bool:
        """Select *key* last. Return True when it was not selected before.

        Returns False and changes nothing when *key* is already selected, and
        after :meth:`dispose`.
        """
        if _native.active:
            return _native.mutate("add()", partial(self.__add, key))
        return self.__add(key)

    def __add(self, key: K) -> bool:
        if self._disposed or key in self._keys:
            return False
        self._keys[key] = None
        self._emit(tuple(self._keys))
        return True

    def remove(self, key: K) -> bool:
        """Deselect *key*. Return True when it was selected before.

        Returns False and changes nothing when *key* is not selected, and after
        :meth:`dispose`.
        """
        if _native.active:
            return _native.mutate("remove()", partial(self.__remove, key))
        return self.__remove(key)

    def __remove(self, key: K) -> bool:
        if self._disposed or key not in self._keys:
            return False
        del self._keys[key]
        self._emit(tuple(self._keys))
        return True

    def toggle(self, key: K) -> bool:
        """Flip the selection of *key*. Return the new state: True when selected.

        Returns False after :meth:`dispose`.
        """
        if _native.active:
            return _native.mutate("toggle()", partial(self.__toggle, key))
        return self.__toggle(key)

    def __toggle(self, key: K) -> bool:
        if self._disposed:
            return False
        if key in self._keys:
            return not self.remove(key)
        return self.add(key)

    def add_range(self, keys: Iterable[K]) -> None:
        """Select each key of *keys* that is not selected yet, in the order given.

        The whole union is one operation: it emits once, and only when a key
        was added.
        """
        if _native.active:
            _native.mutate("add_range()", partial(self.__add_range, keys))
            return
        self.__add_range(keys)

    def __add_range(self, keys: Iterable[K]) -> None:
        if self._disposed:
            return
        # Read every key before the first change, so an iterable that raises
        # leaves the set as it was.
        incoming = dict.fromkeys(keys)
        added = [key for key in incoming if key not in self._keys]
        if not added:
            return
        for key in added:
            self._keys[key] = None
        self._emit(tuple(self._keys))

    def replace(self, keys: Iterable[K]) -> None:
        """Make *keys* the whole selection, in their order. A repeated key counts once.

        Emits only when the new selection differs from the current one in its
        keys or in their order.
        """
        if _native.active:
            _native.mutate("replace()", partial(self.__replace, keys))
            return
        self.__replace(keys)

    def __replace(self, keys: Iterable[K]) -> None:
        if self._disposed:
            return
        incoming: dict[K, None] = dict.fromkeys(keys)
        if list(incoming) == list(self._keys):
            return
        self._keys = incoming
        self._emit(tuple(self._keys))

    def retain(self, keep: Callable[[K], bool]) -> None:
        """Deselect each selected key for which *keep* returns False.

        *keep* runs once for each selected key, in selection order, before any
        key is removed. When it raises, the selection is unchanged.
        """
        if _native.active:
            _native.mutate("retain()", partial(self.__retain, keep))
            return
        self.__retain(keep)

    def __retain(self, keep: Callable[[K], bool]) -> None:
        if self._disposed:
            return
        dropped = [key for key in tuple(self._keys) if not keep(key)]
        removed = False
        for key in dropped:
            if key in self._keys:
                del self._keys[key]
                removed = True
        if removed:
            self._emit(tuple(self._keys))

    def clear(self) -> None:
        """Deselect every key. Does nothing when nothing is selected or after dispose."""
        if _native.active:
            _native.refuse("clear()")
        if self._disposed or not self._keys:
            return
        self._keys = {}
        self._emit(())

    def dispose(self) -> None:
        """Empty the set without emitting, and complete :attr:`changed`.

        Idempotent. Every later operation does nothing.
        """
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        emptied = bool(self._keys)
        self._keys = {}
        if _native.active:
            _native.release_object(self, *(("items",) if emptied else ()))
        self._pending.clear()
        _run_disposal_steps(self._changes.on_completed, self._changes.dispose)

    # ── Internal helpers ─────────────────────────────────────────────────────

    def _emit(self, value: tuple[K, ...]) -> None:
        """Deliver *value* after the values already being delivered.

        A raising subscriber does not stop later queued values. The first
        failure is re-raised once the queue is drained.
        """
        if _native.active:
            with _native.publication(self, "items"):
                self.__deliver(value)
            return
        self.__deliver(value)

    def __deliver(self, value: tuple[K, ...]) -> None:
        self._pending.append(value)
        if self._emitting:
            return
        self._emitting = True
        first_error: BaseException | None = None
        try:
            while self._pending and not self._disposed:
                try:
                    self._changes.on_next(self._pending.popleft())
                except BaseException as error:
                    if first_error is None:
                        first_error = error
        finally:
            self._emitting = False
            if self._disposed:
                self._pending.clear()
        if first_error is not None:
            raise first_error
