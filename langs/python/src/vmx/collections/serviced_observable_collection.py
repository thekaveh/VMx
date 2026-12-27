"""ServicedObservableCollection — observable list that optionally publishes to a hub.

See spec/21-collections.md §2 and ADR-0024.
"""

from __future__ import annotations

from collections.abc import Iterable
from functools import partial
from typing import TypeVar, overload

from typing_extensions import Self

from vmx._indexes import _reject_bool_index
from vmx._reactive import native as _native
from vmx._subscriber_failures import FanOutSubject
from vmx.collections._serviced_base import _ServicedCollectionBase
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.message_hub import MessageHubProto

T = TypeVar("T")


class ServicedObservableCollection(_ServicedCollectionBase[T]):
    """An observable list that optionally publishes :class:`CollectionChangedMessage`
    events to an :any:`MessageHub`-compatible hub.

    When *hub* is ``None`` the class behaves like a plain observable list — local
    ``on_collection_changed`` subscribers are notified on every mutation, but nothing
    is published to a hub.

    Ownership stays with the caller: removing, replacing, or clearing an item does
    not call ``dispose``/``destruct`` on that item.

    Parameters
    ----------
    hub:
        Optional hub.  Any object that exposes ``.send(message)`` is accepted.
        Pass ``None`` for standalone (no-publication) mode.
    """

    def __init__(
        self,
        hub: MessageHubProto[CollectionChangedMessage[T]] | None = None,
    ) -> None:
        self._hub = hub
        self._items = []
        self._subject = FanOutSubject()

    # ── MutableSequence ABC ───────────────────────────────────────────────────
    # Each mutation is refused inside an evaluation frame while native tracking
    # is on (R5.7). One that runs user code before its change (an iterable, an
    # ``==``) runs whole as a library operation.

    @overload
    def __setitem__(self, index: int, value: T) -> None: ...

    @overload
    def __setitem__(self, index: slice, value: Iterable[T]) -> None: ...

    def __setitem__(self, index: int | slice, value: T | Iterable[T]) -> None:
        if _native.active:
            _native.mutate("item assignment", partial(self.__set, index, value))
            return
        self.__set(index, value)

    def __set(self, index: int | slice, value: T | Iterable[T]) -> None:
        _reject_bool_index(index)
        if isinstance(index, slice):
            # Slice replacement: emit reset (coarse-grained)
            items: Iterable[T] = value  # type: ignore[assignment]
            inserted = list(items)
            if not inserted and not self._items[index]:
                return  # An empty slice with nothing inserted changes nothing.
            self._items[index] = inserted
            self._emit(CollectionChangedMessage.for_reset(self))
        else:
            new_item: T = value  # type: ignore[assignment]
            self.replace(index, new_item)

    def __delitem__(self, index: int | slice) -> None:
        if _native.active:
            _native.refuse("item deletion")
        if isinstance(index, slice):
            if not self._items[index]:
                return  # Deleting an empty slice changes nothing.
            del self._items[index]
            self._emit(CollectionChangedMessage.for_reset(self))
        else:
            self.remove_at(index)

    def insert(self, index: int, value: T) -> None:
        """Insert *value* before *index* (stdlib semantics: negative indexes
        count from the end; out-of-range indexes clamp like
        :meth:`list.insert`). The emitted payload carries the actual
        insertion index (spec/21 §3.2).
        """
        if _native.active:
            _native.refuse("insert()")
        _reject_bool_index(index)
        if index < 0:
            index = max(index + len(self._items), 0)
        elif index > len(self._items):
            index = len(self._items)
        self._items.insert(index, value)
        self._emit(CollectionChangedMessage.for_add(self, value, index))

    # Override append/clear for direct index access (insert would work too)

    def append(self, value: T) -> None:
        """Append *value* to the end of the collection."""
        if _native.active:
            _native.refuse("append()")
        index = len(self._items)
        self._items.append(value)
        self._emit(CollectionChangedMessage.for_add(self, value, index))

    def extend(self, values: Iterable[T]) -> None:
        """Append every value of *values* in order, each with its own Add event."""
        if _native.active:
            _native.mutate("extend()", partial(super().extend, values))
            return
        super().extend(values)

    def __iadd__(self, values: Iterable[T]) -> Self:
        """``+=`` is :meth:`extend`."""
        self.extend(values)
        return self

    def clear(self) -> None:
        """Remove all items and emit a Reset event."""
        if _native.active:
            _native.refuse("clear()")
        if not self._items:
            return
        self._items.clear()
        self._emit(CollectionChangedMessage.for_reset(self))

    def remove(self, value: T) -> None:
        """Remove the first occurrence of *value*."""
        if _native.active:
            _native.mutate("remove()", partial(self.__remove, value))
            return
        self.__remove(value)

    def __remove(self, value: T) -> None:
        index = self._items.index(value)
        item = self._items[index]
        del self._items[index]
        self._emit(CollectionChangedMessage.for_remove(self, item, index))

    def remove_at(self, index: int) -> T:
        """Remove and return the item at *index* using Python index semantics."""
        if _native.active:
            _native.refuse("remove_at()")
        _reject_bool_index(index)
        item = self._items[index]
        resolved_index = index + len(self._items) if index < 0 else index
        del self._items[index]
        self._emit(CollectionChangedMessage.for_remove(self, item, resolved_index))
        return item

    def pop(self, index: int = -1) -> T:
        """Remove and return the item at *index*, by default the last one."""
        return self.remove_at(index)

    def replace(self, index: int, new_item: T) -> T:
        """Replace the item at *index* and return the former item."""
        if _native.active:
            _native.refuse("replace()")
        _reject_bool_index(index)
        old_item = self._items[index]
        resolved_index = index + len(self._items) if index < 0 else index
        self._items[index] = new_item
        self._emit(CollectionChangedMessage.for_replace(self, new_item, old_item, resolved_index))
        return old_item

    def replace_all(self, values: Iterable[T]) -> None:
        """Replace all contents with a fully materialized snapshot of *values*."""
        if _native.active:
            _native.mutate("replace_all()", partial(self.__replace_all, values))
            return
        self.__replace_all(values)

    def __replace_all(self, values: Iterable[T]) -> None:
        replacement = list(values)
        if not self._items and not replacement:
            return
        self._items = replacement
        self._emit(CollectionChangedMessage.for_reset(self))

    def move(self, from_index: int, to_index: int) -> None:
        """Move one item between strict pre-move indices."""
        if _native.active:
            _native.refuse("move()")
        _reject_bool_index(from_index, to_index)
        count = len(self._items)
        if from_index < 0 or from_index >= count or to_index < 0 or to_index >= count:
            raise IndexError("collection move index out of range")
        if from_index == to_index:
            return
        item = self._items.pop(from_index)
        self._items.insert(to_index, item)
        self._emit(CollectionChangedMessage.for_move(self, item, from_index, to_index))

    def reverse(self) -> None:
        """Reverse the items atomically and emit one Reset.

        Zero or one item is a no-op. Observers never see an interim order
        (spec/21 §2.3.6, ADR-0193).
        """
        if _native.active:
            _native.refuse("reverse()")
        if len(self._items) < 2:
            return
        self._items.reverse()
        self._emit(CollectionChangedMessage.for_reset(self))
