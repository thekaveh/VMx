"""ObservableList — granular per-mutation event observable list.

See spec/21-collections.md §3 and ADR-0026.
"""

from __future__ import annotations

from collections.abc import Callable, Generator, Iterable, Iterator
from contextlib import contextmanager
from functools import partial
from typing import Generic, TypeVar, overload

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._indexes import _reject_bool_index
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject
from vmx.collections.collection_changed import CollectionChangedEvent

T = TypeVar("T")

# The any-change signal carries no items and no indexes (spec/21 §3.2, ADR-0304).
_COLLECTION_RESET = CollectionChangedEvent("reset")


class ObservableList(Generic[T]):
    """An observable list that raises granular per-mutation events.

    Four granular observables are exposed:

    - ``on_item_added``    — ``Observable[tuple[T, int]]`` emits ``(item, index)``
    - ``on_item_removed``  — ``Observable[tuple[T, int]]`` emits ``(item, index)``
      (index is position before removal)
    - ``on_item_replaced`` — ``Observable[tuple[T, T, int]]`` emits ``(new_item, old_item, index)``
    - ``on_reset``         — ``Observable[None]``

    ``on_collection_changed`` is the any-change stream under the name of the
    sibling container types. It emits ``CollectionChangedEvent("reset")`` once for
    each effective change, after the granular event and before ``Count``
    (spec/21 §3.2, ADR-0304).

    A ``PropertyChanged("Count")`` signal is emitted via ``on_property_changed``
    **after** the granular event for every mutation that changes Count (add and
    remove; not replace). This ordering is normative per spec §3.3 and ADR-0026.

    Inside a ``batch_update()`` context manager, granular events are suppressed.
    A single ``Reset`` fires when the outermost batch exits (ref-counted), and
    ``on_collection_changed`` fires once with it.

    A raising subscriber does not stop the delivery: every subscriber receives
    the event, the ``Count`` notification still follows, and the first
    failure is re-raised to the caller after the last step (spec §3.3).

    See spec/21-collections.md §3 and ADR-0026.
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(self) -> None:
        self._items: list[T] = []
        self._batch_depth: int = 0
        self._mutated_in_batch: bool = False
        self._count_at_batch_start: int = 0
        self._disposed: bool = False

        # Granular event subjects. A raising subscriber does not stop the
        # delivery to the later subscribers (spec/21 §3.3).
        self._added_subject: Subject[tuple[T, int]] = FanOutSubject()
        self._removed_subject: Subject[tuple[T, int]] = FanOutSubject()
        self._replaced_subject: Subject[tuple[T, T, int]] = FanOutSubject()
        self._reset_subject: Subject[None] = FanOutSubject()
        # Any-change subject: one CollectionChangedEvent("reset") per effective change
        self._collection_changed_subject: Subject[CollectionChangedEvent] = FanOutSubject()
        # Property-changed subject (emits the property name as a string)
        self._prop_changed_subject: Subject[str] = FanOutSubject()

    # ── Observable properties ─────────────────────────────────────────────────
    # Each Subject is sealed behind ``as_observable`` so external subscribers
    # can only subscribe — never ``on_next``/``dispose`` the internal stream and
    # corrupt other subscribers (VMX-013).

    @property
    def on_item_added(self) -> rx.Observable[tuple[T, int]]:
        """Hot observable: emits ``(item, index)`` on every add/insert."""
        return completes_after_dispose(self._added_subject)

    @property
    def on_item_removed(self) -> rx.Observable[tuple[T, int]]:
        """Hot observable: emits ``(item, index)`` (index before removal) on remove."""
        return completes_after_dispose(self._removed_subject)

    @property
    def on_item_replaced(self) -> rx.Observable[tuple[T, T, int]]:
        """Hot observable: emits ``(new_item, old_item, index)`` on replace."""
        return completes_after_dispose(self._replaced_subject)

    @property
    def on_reset(self) -> rx.Observable[None]:
        """Hot observable: emits ``None`` on clear or batch completion."""
        return completes_after_dispose(self._reset_subject)

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        """Hot observable: emits ``CollectionChangedEvent("reset")`` once per effective change.

        It fires after the granular event and before ``Count``, and it fires
        once for a batch, at the outermost exit that mutated the list. A call
        that changes nothing fires nothing (spec/21 §3.2, ADR-0304).
        """
        return completes_after_dispose(self._collection_changed_subject)

    @property
    def on_property_changed(self) -> rx.Observable[str]:
        """Hot observable: emits the property name on every property change."""
        return completes_after_dispose(self._prop_changed_subject)

    # ── Count / indexing ──────────────────────────────────────────────────────
    # The contents are one native node of registered reactive state, ``count``
    # (R15.1): every query here reads it.

    @property
    def count(self) -> int:
        """Number of items in the list."""
        if _native.active:
            _native.track_object(self, "count")
        return len(self._items)

    def __len__(self) -> int:
        if _native.active:
            _native.track_object(self, "count")
        return len(self._items)

    def __iter__(self) -> Iterator[T]:
        if _native.active:
            _native.track_object(self, "count")
        return iter(self._items)

    @overload
    def __getitem__(self, index: int) -> T: ...

    @overload
    def __getitem__(self, index: slice) -> list[T]: ...

    def __getitem__(self, index: int | slice) -> T | list[T]:
        if _native.active:
            _native.track_object(self, "count")
        return self._items[index]

    # ── Mutations ─────────────────────────────────────────────────────────────
    # Each mutation is refused inside an evaluation frame while native tracking
    # is on (R5.7). One that runs user code before its change (an iterable, an
    # ``==``) runs whole as a library operation. A mutation inside a batch
    # commits the native node too, so reads stay fresh, and settles when the
    # batch closes (R15.2).

    def add(self, item: T) -> None:
        """Append *item* to the end of the list (alias for :meth:`append`)."""
        self.append(item)

    def append(self, item: T) -> None:
        """Append *item* to the end of the list."""
        if _native.active:
            _native.refuse("append()")
        index = len(self._items)
        self._items.append(item)
        self._on_added(item, index)

    def insert(self, index: int, item: T) -> None:
        """Insert *item* at *index* (stdlib semantics: negative indexes count
        from the end; out-of-range indexes clamp like :meth:`list.insert`).
        """
        if _native.active:
            _native.refuse("insert()")
        _reject_bool_index(index)
        # Normalize before emitting: spec/21 §3.2 mandates the payload carry
        # the actual insertion index — a raw -1 (or an out-of-range 99 that
        # stdlib silently clamps to len) violates the contract.
        if index < 0:
            index = max(index + len(self._items), 0)
        elif index > len(self._items):
            index = len(self._items)
        self._items.insert(index, item)
        self._on_added(item, index)

    def remove(self, item: T) -> bool:
        """Remove the first occurrence of *item*. Returns ``True`` if removed."""
        if _native.active:
            batched = self._batch_depth > 0
            return _native.mutate("remove()", partial(self.__remove, item), batched=batched)
        return self.__remove(item)

    def __remove(self, item: T) -> bool:
        try:
            idx = self._items.index(item)
        except ValueError:
            return False
        del self._items[idx]
        self._on_removed(item, idx)
        return True

    def remove_at(self, index: int) -> None:
        """Remove the item at *index* (negative indexes count from the end)."""
        if _native.active:
            _native.refuse("remove_at()")
        _reject_bool_index(index)
        # Normalize before emitting: spec/21 §3.2 mandates the payload carry
        # the index *before removal* — a raw -1 violates the contract even
        # though negative indexing itself is Python-idiomatic (ADR-0006).
        if index < 0:
            index += len(self._items)
            if index < 0:
                raise IndexError("list index out of range")
        item = self._items[index]
        del self._items[index]
        self._on_removed(item, index)

    def replace(self, index: int, new_item: T) -> None:
        """Replace the item at *index* (negative indexes count from the end)."""
        if _native.active:
            _native.refuse("replace()")
        _reject_bool_index(index)
        if index < 0:
            index += len(self._items)
            if index < 0:
                raise IndexError("list index out of range")
        old_item = self._items[index]
        self._items[index] = new_item
        self._on_replaced(new_item, old_item, index)

    def replace_all(self, items: Iterable[T]) -> None:
        """Replace all contents from a snapshot and emit one reset.

        Empty-to-empty is the only no-op. Equal-length and element-for-element
        identical non-empty inputs still emit Reset without comparing elements.
        """
        if _native.active:
            batched = self._batch_depth > 0
            _native.mutate("replace_all()", partial(self.__replace_all, items), batched=batched)
            return
        self.__replace_all(items)

    def __replace_all(self, items: Iterable[T]) -> None:
        snapshot = list(items)
        old_count = len(self._items)
        if old_count == 0 and not snapshot:
            return

        self._items[:] = snapshot
        self._on_reset(count_changed=old_count != len(snapshot))

    def clear(self) -> None:
        """Remove all items, emitting Reset then ``Count`` — but only when the
        list was non-empty. Clearing an already-empty list changes nothing and
        emits nothing (ADR-0037 §2.2, mirroring the empty-batch precedent)."""
        if _native.active:
            _native.refuse("clear()")
        count_changed = bool(self._items)
        self._items.clear()
        # Clearing an empty list is a no-op: emit neither Reset nor Count.
        # spec/21 §3.3: PropertyChanged("Count") fires after every mutation
        # that changes Count. Inside a batch the batch-exit path emits it.
        if count_changed:
            self._on_reset(count_changed=True)

    # ── Batch update ──────────────────────────────────────────────────────────

    @contextmanager
    def batch_update(self) -> Generator[None, None, None]:
        """Context manager that suppresses granular events during the block.

        On exit of the outermost batch (ref-counted), a single ``Reset`` is
        emitted if any mutations occurred. If the count actually changed during
        the batch, a ``PropertyChanged("Count")`` is also emitted (spec §3.3).
        """
        # R5.7: opening a batch is refused inside an evaluation frame; closing it is not.
        if _native.active:
            _native.refuse("batch_update()")
        if self._batch_depth == 0:
            self._count_at_batch_start = len(self._items)
        self._batch_depth += 1
        try:
            yield
        finally:
            self._batch_depth -= 1
            if self._batch_depth == 0:
                if _native.active:
                    # Also without a Reset, it settles what the batch committed (R15.2).
                    _native.mutate(None, self.__close_batch)
                else:
                    self.__close_batch()

    def __close_batch(self) -> None:
        if self._mutated_in_batch and not self._disposed:
            final_count = len(self._items)
            self._mutated_in_batch = False
            # Emit Count notification only if count actually changed (spec §3.3).
            self._notify(
                lambda: self._reset_subject.on_next(None),
                final_count != self._count_at_batch_start,
            )

    # ── Disposal ──────────────────────────────────────────────────────────────

    def dispose(self) -> None:
        """Complete and dispose every backing Subject. Idempotent (spec/01-concepts.md §4).

        After disposal the list no longer emits; subscribing to the (now
        completed) streams behaves like any disposed reactivex Subject.
        """
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        if _native.active:
            _native.release_object(self)
        # Every subject completes and disposes even when an observer raises;
        # the first failure is re-raised afterwards.
        _run_disposal_steps(
            *(
                step
                for subject in (
                    self._added_subject,
                    self._removed_subject,
                    self._replaced_subject,
                    self._reset_subject,
                    self._collection_changed_subject,
                    self._prop_changed_subject,
                )
                for step in (subject.on_completed, subject.dispose)
            )
        )

    # ── Internal helpers ──────────────────────────────────────────────────────

    def _on_added(self, item: T, index: int) -> None:
        if self._disposed:
            return
        if self._batch_depth > 0:
            self._mutated_in_batch = True
            if _native.active:
                _native.commit_object(self, "count", batched=True)
            return
        self._notify(lambda: self._added_subject.on_next((item, index)), True)

    def _on_removed(self, item: T, index: int) -> None:
        if self._disposed:
            return
        if self._batch_depth > 0:
            self._mutated_in_batch = True
            if _native.active:
                _native.commit_object(self, "count", batched=True)
            return
        self._notify(lambda: self._removed_subject.on_next((item, index)), True)

    def _on_replaced(self, new_item: T, old_item: T, index: int) -> None:
        if self._disposed:
            return
        if self._batch_depth > 0:
            self._mutated_in_batch = True
            if _native.active:
                _native.commit_object(self, "count", batched=True)
            return
        # Count does not change on replace — no PropertyChanged("Count")
        self._notify(
            lambda: self._replaced_subject.on_next((new_item, old_item, index)),
            count_changed=False,
        )

    def _on_reset(self, *, count_changed: bool) -> None:
        if self._disposed:
            return
        if self._batch_depth > 0:
            self._mutated_in_batch = True
            if _native.active:
                _native.commit_object(self, "count", batched=True)
            return
        self._notify(lambda: self._reset_subject.on_next(None), count_changed)

    def _notify(self, deliver: Callable[[], None], count_changed: bool) -> None:
        """Deliver the granular event, then the any-change signal, then ``Count``.

        The any-change signal follows the granular event and precedes ``Count``
        (spec/21 §3.2, ADR-0304). ``Count`` follows only when it changed
        (spec/21 §3.3). Every step runs even when an earlier one raises, and the
        first failure is re-raised after the last step. A subscriber that
        disposes the list stops the remaining steps that would fire after it.
        """

        def signal_collection_changed() -> None:
            if not self._disposed:
                self._collection_changed_subject.on_next(_COLLECTION_RESET)

        def raise_count() -> None:
            if count_changed and not self._disposed:
                self._prop_changed_subject.on_next("Count")

        if _native.active:
            # R15.2: one publication, which commits the native node before it delivers.
            with _native.publication(self, "count"):
                _run_disposal_steps(deliver, signal_collection_changed, raise_count)
            return
        _run_disposal_steps(deliver, signal_collection_changed, raise_count)


class ReadOnlyObservableList(Generic[T]):
    """Read-only facade over an :class:`ObservableList`.

    Exposes the query surface (``count``, length, iteration, indexing,
    containment) and the granular observable streams, but **none** of the
    mutation methods. A consumer handed this view can observe the list but
    cannot mutate it — so it cannot desync state the owner maintains in lockstep.
    The view reads through to the live source, so it always reflects
    the current contents. A view-model may wrap a list it owns; create one
    facade per list (spec/21 §3.7).
    """

    __slots__ = ("_source",)

    def __init__(self, source: ObservableList[T]) -> None:
        self._source = source

    # The view keeps no native node of registered reactive state: each query reads the
    # node of its source (R15.1), also when ``vmx._reactive.read`` records it.
    @property
    def _native_nodes(self) -> dict[str, ReactiveNode] | None:
        return self._source._native_nodes

    @_native_nodes.setter
    def _native_nodes(self, nodes: dict[str, ReactiveNode] | None) -> None:
        self._source._native_nodes = nodes

    # ── Query surface ─────────────────────────────────────────────────────────

    @property
    def count(self) -> int:
        """Number of items currently in the underlying list."""
        return self._source.count

    def __len__(self) -> int:
        return len(self._source)

    def __iter__(self) -> Iterator[T]:
        return iter(self._source)

    @overload
    def __getitem__(self, index: int) -> T: ...

    @overload
    def __getitem__(self, index: slice) -> list[T]: ...

    def __getitem__(self, index: int | slice) -> T | list[T]:
        return self._source[index]

    def __contains__(self, item: object) -> bool:
        # Identity first, then ==, like dict keys (a NaN key is found).
        return any(item is existing or item == existing for existing in self._source)

    # ── Observable surface (delegated; already sealed by the source) ───────────

    @property
    def on_item_added(self) -> rx.Observable[tuple[T, int]]:
        """Hot observable: emits ``(item, index)`` on every add/insert."""
        return self._source.on_item_added

    @property
    def on_item_removed(self) -> rx.Observable[tuple[T, int]]:
        """Hot observable: emits ``(item, index)`` on every remove."""
        return self._source.on_item_removed

    @property
    def on_item_replaced(self) -> rx.Observable[tuple[T, T, int]]:
        """Hot observable: emits ``(new_item, old_item, index)`` on replace."""
        return self._source.on_item_replaced

    @property
    def on_reset(self) -> rx.Observable[None]:
        """Hot observable: emits ``None`` on clear or batch completion."""
        return self._source.on_reset

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedEvent]:
        """Hot observable: emits ``CollectionChangedEvent("reset")`` once per effective change."""
        return self._source.on_collection_changed

    @property
    def on_property_changed(self) -> rx.Observable[str]:
        """Hot observable: emits the property name on every property change."""
        return self._source.on_property_changed
