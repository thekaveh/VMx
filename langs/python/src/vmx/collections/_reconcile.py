"""``reconcile`` — apply a keyed snapshot to a container of view-models.

See spec/06-composite-vm.md §4.5 and ADR-0451. The helper uses only the shared
VM collection capability, so it works on a ``CompositeVM``, a ``GroupVM`` and a
``ForwardingCompositeVM``.
"""

from __future__ import annotations

from collections.abc import Callable, Hashable, Iterable, Iterator
from contextlib import contextmanager
from functools import partial
from threading import Lock
from typing import Generic, TypeVar

from vmx._first_failure import first_failure, run_every_step
from vmx._reactive import native as _native
from vmx.collections.protocols import VmCollectionProto
from vmx.components._unowned_candidates import has_owner
from vmx.components.protocols import ComponentVMProto
from vmx.lifecycle.status import ConstructionStatus

VM = TypeVar("VM", bound=ComponentVMProto)
ItemT = TypeVar("ItemT")
K = TypeVar("K", bound=Hashable)

#: The ``id`` of the ownership identity of each collection that a call reconciles
#: now. An id is enough: the call keeps its collection alive. The class of a
#: collection may define ``__eq__``, so the objects themselves are not compared.
_reconciling: set[int] = set()
_reconciling_lock = Lock()


def reconcile(
    collection: VmCollectionProto[VM],
    items: Iterable[ItemT],
    *,
    item_key: Callable[[ItemT], K],
    child_key: Callable[[VM], K],
    create: Callable[[ItemT], VM],
    update: Callable[[VM, ItemT], None] | None = None,
) -> None:
    """Make the children of *collection* equal the snapshot *items*, matched by key.

    A child whose key is missing from *items* is removed. A child whose key is in
    *items* keeps its instance, moves to the place of its item, and *update*
    receives both. *create* makes the child of a new key. Everything runs in one
    batch, so the collection publishes one ``reset`` when its members or their
    order changed, and nothing otherwise. ``current`` stays, unless its child is
    removed. After the batch, each removed child is destructed when it is
    Constructed, and then disposed.

    Every key is read once, before the first change. *item_key* and *child_key*
    must return hashable values.

    Raises :class:`ValueError` when two items or two children have one key, and
    :class:`RuntimeError` when *collection* is disposed or already runs a
    reconcile. In these cases nothing changed. When *create*, *update* or a
    change of the collection fails, the call stops there and keeps the changes
    that it made. It publishes them, disposes the removed children, and then
    raises that failure. A child that *create* returned and the collection
    refused stays the caller's (spec/06 §4.5, ADR-0451).
    """
    run = partial(_reconcile, collection, items, item_key, child_key, create, update)
    # R5.7: refused inside an evaluation frame before anything changes, else untracked.
    # Each change of the collection is a library mutation of its own open batch (R15.2).
    if _native.active:
        _native.call("reconcile()", run)
        return
    run()


def _reconcile(
    collection: VmCollectionProto[VM],
    items: Iterable[ItemT],
    item_key: Callable[[ItemT], K],
    child_key: Callable[[VM], K],
    create: Callable[[ItemT], VM],
    update: Callable[[VM, ItemT], None] | None,
) -> None:
    _require_not_disposed(collection)
    with _exclusive(collection):
        snapshot = list(items)
        keyed_items = _by_key(snapshot, item_key, "items")
        children = list(collection)
        keyed_children = _by_key(children, child_key, "children")
        # The key functions are caller code: they must not have changed the collection.
        work = _Pass(collection, len(children))
        work.require_children(children)
        batch = collection.batch_update()

        def apply() -> None:
            kept = work.remove_missing(keyed_children, keyed_items)
            work.place(keyed_items, kept, create, update)

        failure = first_failure(
            apply,
            batch.dispose,
            lambda: run_every_step(*(partial(_retire, child) for child in work.removed)),
        )
        if failure is not None:
            raise failure


class _Pass(Generic[VM]):
    """The structural changes of one reconcile, and what the collection must hold after each."""

    __slots__ = ("_collection", "_count", "removed")

    def __init__(self, collection: VmCollectionProto[VM], count: int) -> None:
        self._collection = collection
        self._count = count
        #: The children that this pass took out of the collection, in removal order.
        self.removed: list[VM] = []

    def remove_missing(self, children: dict[K, VM], wanted: dict[K, ItemT]) -> dict[K, VM]:
        """Remove every child whose key is not wanted, in child order, and return the others."""
        kept: dict[K, VM] = {}
        for key, child in children.items():
            if key in wanted:
                kept[key] = child
                continue
            position = len(kept)
            self._require(position, child)
            try:
                self._collection.remove_at(position)
            finally:
                # A failing subscriber of the removal raises after the child has left.
                if not self._holds(position, child):
                    self.removed.append(child)
                    self._count -= 1
            self._require()
        return kept

    def place(
        self,
        items: dict[K, ItemT],
        kept: dict[K, VM],
        create: Callable[[ItemT], VM],
        update: Callable[[VM, ItemT], None] | None,
    ) -> None:
        """Bring the child of each item to the item's index: a kept child or a new one."""
        ranks = {key: rank for rank, key in enumerate(kept)}
        # Which kept children, by rank, are not at their final index yet. They
        # stand after the placed ones, in their old order.
        waiting = bytearray(b"\x01" * len(kept))
        placed: list[VM] = []
        for index, (key, item) in enumerate(items.items()):
            rank = ranks.get(key)
            if rank is None:
                child = create(item)
                self._require()
                self._collection.insert(index, child)
                self._count += 1
                self._require(index, child)
            else:
                child = kept[key]
                if not self._holds(index, child):
                    source = index + waiting.count(1, 0, rank)
                    self._require(source, child)
                    self._collection.move(source, index)
                    self._require(index, child)
                waiting[rank] = 0
                if update is not None:
                    update(child, item)
                    self._require(index, child)
            placed.append(child)
        self.require_children(placed)

    def require_children(self, expected: list[VM]) -> None:
        """Raise unless the collection holds exactly *expected*, in order."""
        actual = list(self._collection)
        if len(actual) != len(expected) or any(
            child is not wanted for child, wanted in zip(actual, expected, strict=True)
        ):
            _require_not_disposed(self._collection)
            raise _changed_unexpectedly()

    def _require(self, index: int | None = None, child: VM | None = None) -> None:
        """Raise unless the collection is as this pass left it (rule 6)."""
        _require_not_disposed(self._collection)
        if len(self._collection) != self._count or (
            index is not None and child is not None and not self._holds(index, child)
        ):
            raise _changed_unexpectedly()

    def _holds(self, index: int, child: VM) -> bool:
        try:
            return self._collection[index] is child
        except IndexError:
            return False


def _by_key(values: Iterable[ItemT], key_of: Callable[[ItemT], K], kind: str) -> dict[K, ItemT]:
    """Map each value to its key, in order. Each key is read once (ADR-0097)."""
    keyed: dict[K, ItemT] = {}
    for value in values:
        key = key_of(value)
        if key in keyed:
            raise ValueError(f"reconcile: two {kind} have the key {key!r}")
        keyed[key] = value
    return keyed


def _retire(child: ComponentVMProto) -> None:
    """End the life of a removed child, unless it has an owner again (rule 9)."""
    if has_owner(child):
        return
    destruct = child.destruct if child.status is ConstructionStatus.CONSTRUCTED else _nothing
    run_every_step(destruct, child.dispose)


def _nothing() -> None:
    return None


@contextmanager
def _exclusive(collection: object) -> Iterator[None]:
    """Refuse a second reconcile of *collection*, or of a decorator of it, while one runs."""
    key = id(getattr(collection, "_ownership_identity", collection))
    with _reconciling_lock:
        if key in _reconciling:
            raise RuntimeError("reconcile: this collection is already being reconciled")
        _reconciling.add(key)
    try:
        yield
    finally:
        with _reconciling_lock:
            _reconciling.discard(key)


def _require_not_disposed(collection: ComponentVMProto) -> None:
    if collection.status is ConstructionStatus.DISPOSED:
        raise RuntimeError("reconcile: the collection is disposed")


def _changed_unexpectedly() -> RuntimeError:
    return RuntimeError("reconcile: the collection changed during the call")
