"""Ordered serviced collection with captured, unique-key lookup.

See spec/21-collections.md sections 2.8-2.14 and ADR-0097.
"""

from __future__ import annotations

from collections.abc import Callable, Hashable, Iterable
from functools import partial
from typing import Generic, TypeVar, overload

from vmx._indexes import _reject_bool_index
from vmx._reactive import native as _native
from vmx._subscriber_failures import FanOutSubject
from vmx.collections._serviced_base import _ServicedCollectionBase
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.message_hub import MessageHubProto

TKey = TypeVar("TKey", bound=Hashable)
T = TypeVar("T")


class KeyedServicedObservableCollection(_ServicedCollectionBase[T], Generic[TKey, T]):
    """A caller-owned ordered collection with expected-O(1) key lookup.

    ``key_of`` runs only when a candidate membership is introduced or
    explicitly replaced. Its result is captured for that membership, so later
    lookup, movement, and removal never reproject stored items.
    """

    # Each mutation runs user code before its change (the projector, or the
    # ``==`` and ``hash`` of keys and items), so while native tracking is on it
    # runs whole as a library operation (R5.7, R15.2).

    def __init__(
        self,
        key_of: Callable[[T], TKey],
        hub: MessageHubProto[CollectionChangedMessage[T]] | None = None,
    ) -> None:
        self._key_of = key_of
        self._hub = hub
        self._items = []
        self._keys: list[TKey] = []
        self._index_by_key: dict[TKey, int] = {}
        self._subject = FanOutSubject()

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
        if not isinstance(index, slice):
            new_item: T = value  # type: ignore[assignment]
            self.replace(index, new_item)
            return

        inserted: Iterable[T] = value  # type: ignore[assignment]
        inserted_items = list(inserted)
        if not inserted_items and not self._items[index]:
            return  # An empty slice with nothing inserted changes nothing.
        inserted_keys = [self._key_of(item) for item in inserted_items]
        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()

        # Native list assignment performs slice normalization and enforces
        # extended-slice cardinality entirely on disposable candidate state.
        candidate_items[index] = inserted_items
        candidate_keys[index] = inserted_keys
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_reset(self))

    def __delitem__(self, index: int | slice) -> None:
        if _native.active:
            _native.mutate("item deletion", partial(self.__delete_index, index))
            return
        self.__delete_index(index)

    def __delete_index(self, index: int | slice) -> None:
        if not isinstance(index, slice):
            self.remove_at(index)
            return
        if not self._items[index]:
            return  # Deleting an empty slice changes nothing.

        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()
        del candidate_items[index]
        del candidate_keys[index]
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_reset(self))

    def get(self, key: TKey) -> T | None:
        """Return the item captured under ``key``, or ``None`` on a miss."""
        if _native.active:
            _native.track_object(self, "items")
        index = self._index_by_key.get(key)
        return None if index is None else self._items[index]

    def contains_key(self, key: TKey) -> bool:
        """Return whether a membership captured ``key``."""
        if _native.active:
            _native.track_object(self, "items")
        return key in self._index_by_key

    def insert(self, index: int, value: T) -> None:
        """Insert using native ``list.insert`` index normalization."""
        if _native.active:
            _native.mutate("insert()", partial(self.__insert, index, value))
            return
        self.__insert(index, value)

    def __insert(self, index: int, value: T) -> None:
        _reject_bool_index(index)
        resolved_index = self._normalize_insert_index(index)
        key = self._key_of(value)
        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()
        candidate_items.insert(resolved_index, value)
        candidate_keys.insert(resolved_index, key)
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_add(self, value, resolved_index))

    def append(self, value: T) -> None:
        """Append one uniquely keyed membership."""
        if _native.active:
            _native.mutate("append()", partial(self.__append, value))
            return
        self.__append(value)

    def __append(self, value: T) -> None:
        key = self._key_of(value)
        self._append_projected(value, key)

    def extend(self, values: Iterable[T]) -> None:
        """Append every value atomically, as ``self[len(self):] = values`` does.

        The input is materialized and every key is projected and validated
        before any change. A duplicate key, a projector failure or an input
        iteration failure changes nothing and emits nothing. On success one
        Reset is emitted; empty input emits nothing (spec/21 §2.10, ADR-0214).
        """
        self[len(self._items) :] = values

    def __iadd__(self, values: Iterable[T]) -> KeyedServicedObservableCollection[TKey, T]:
        """``+=`` is :meth:`extend`."""
        self.extend(values)
        return self

    def clear(self) -> None:
        """Remove every membership without managing any item lifecycle."""
        if _native.active:
            _native.refuse("clear()")
        if not self._items:
            return
        self._commit([], [], {})
        self._emit(CollectionChangedMessage.for_reset(self))

    def remove(self, value: T) -> None:
        """Remove the first equal item, using its captured key."""
        if _native.active:
            _native.mutate("remove()", partial(self.__remove, value))
            return
        self.__remove(value)

    def __remove(self, value: T) -> None:
        self.remove_at(self._items.index(value))

    def remove_at(self, index: int) -> T:
        """Remove and return one item using Python integer-index semantics."""
        if _native.active:
            return _native.mutate("remove_at()", partial(self.__remove_at, index))
        return self.__remove_at(index)

    def __remove_at(self, index: int) -> T:
        resolved_index = self._resolve_index(index)
        item = self._items[resolved_index]
        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()
        del candidate_items[resolved_index]
        del candidate_keys[resolved_index]
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_remove(self, item, resolved_index))
        return item

    def pop(self, index: int = -1) -> T:
        """Remove and return the item at *index*, by default the last one."""
        return self.remove_at(index)

    def replace(self, index: int, new_item: T) -> T:
        """Replace one membership, explicitly recapturing its projected key."""
        if _native.active:
            return _native.mutate("replace()", partial(self.__replace, index, new_item))
        return self.__replace(index, new_item)

    def __replace(self, index: int, new_item: T) -> T:
        resolved_index = self._resolve_index(index)
        old_item = self._items[resolved_index]
        new_key = self._key_of(new_item)
        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()
        candidate_items[resolved_index] = new_item
        candidate_keys[resolved_index] = new_key
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_replace(self, new_item, old_item, resolved_index))
        return old_item

    def replace_all(self, values: Iterable[T]) -> None:
        """Atomically install a fully materialized, uniquely keyed snapshot."""
        if _native.active:
            _native.mutate("replace_all()", partial(self.__replace_all, values))
            return
        self.__replace_all(values)

    def __replace_all(self, values: Iterable[T]) -> None:
        replacement = list(values)
        replacement_keys = [self._key_of(item) for item in replacement]
        replacement_index = self._build_index(replacement_keys)
        if not self._items and not replacement:
            return

        self._commit(replacement, replacement_keys, replacement_index)
        self._emit(CollectionChangedMessage.for_reset(self))

    def move(self, from_index: int, to_index: int) -> None:
        """Move one item between strict, non-negative pre-move indices."""
        if _native.active:
            _native.mutate("move()", partial(self.__move, from_index, to_index))
            return
        self.__move(from_index, to_index)

    def __move(self, from_index: int, to_index: int) -> None:
        _reject_bool_index(from_index, to_index)
        count = len(self._items)
        if from_index < 0 or from_index >= count or to_index < 0 or to_index >= count:
            raise IndexError("collection move index out of range")
        if from_index == to_index:
            return

        candidate_items = self._items.copy()
        candidate_keys = self._keys.copy()
        item = candidate_items.pop(from_index)
        key = candidate_keys.pop(from_index)
        candidate_items.insert(to_index, item)
        candidate_keys.insert(to_index, key)
        candidate_index = self._build_index(candidate_keys)

        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_move(self, item, from_index, to_index))

    def reverse(self) -> None:
        """Reverse memberships atomically without reprojecting captured keys."""
        if _native.active:
            _native.mutate("reverse()", self.__reverse)
            return
        self.__reverse()

    def __reverse(self) -> None:
        if len(self._items) < 2:
            return
        candidate_items = list(reversed(self._items))
        candidate_keys = list(reversed(self._keys))
        candidate_index = self._build_index(candidate_keys)
        self._commit(candidate_items, candidate_keys, candidate_index)
        self._emit(CollectionChangedMessage.for_reset(self))

    def upsert(self, item: T) -> bool:
        """Append a missing key or replace its stable position.

        Returns ``True`` for Add and ``False`` for Replace.
        """
        if _native.active:
            return _native.mutate("upsert()", partial(self.__upsert, item))
        return self.__upsert(item)

    def __upsert(self, item: T) -> bool:
        key = self._key_of(item)
        index = self._index_by_key.get(key)
        if index is None:
            self._append_projected(item, key, key_is_missing=True)
            return True

        old_item = self._items[index]
        old_key = self._keys[index]
        # ``dict[key] = index`` alone retains the former equal key object.
        # Removing it first makes this an explicit recapture operation while
        # preserving expected-O(1) present-key replacement.
        del self._index_by_key[old_key]
        self._index_by_key[key] = index
        self._items[index] = item
        self._keys[index] = key
        self._emit(CollectionChangedMessage.for_replace(self, item, old_item, index))
        return False

    def delete(self, key: TKey) -> bool:
        """Delete a captured key, returning whether it existed."""
        if _native.active:
            return _native.mutate("delete()", partial(self.__delete_key, key))
        return self.__delete_key(key)

    def __delete_key(self, key: TKey) -> bool:
        index = self._index_by_key.get(key)
        if index is None:
            return False
        self.remove_at(index)
        return True

    def _normalize_insert_index(self, index: int) -> int:
        if index < 0:
            return max(index + len(self._items), 0)
        return min(index, len(self._items))

    def _resolve_index(self, index: int) -> int:
        # Indexing first preserves Python's exact bounds behavior and ensures an
        # invalid target never invokes the user projector.
        _reject_bool_index(index)
        self._items[index]
        return index + len(self._items) if index < 0 else index

    def _append_projected(
        self,
        item: T,
        key: TKey,
        *,
        key_is_missing: bool = False,
    ) -> None:
        if not key_is_missing and key in self._index_by_key:
            raise ValueError("duplicate key in KeyedServicedObservableCollection")
        index = len(self._items)
        self._items.append(item)
        self._keys.append(key)
        self._index_by_key[key] = index
        self._emit(CollectionChangedMessage.for_add(self, item, index))

    def _build_index(self, keys: list[TKey]) -> dict[TKey, int]:
        result: dict[TKey, int] = {}
        for index, key in enumerate(keys):
            if key in result:
                raise ValueError("duplicate key in KeyedServicedObservableCollection")
            result[key] = index
        return result

    def _commit(
        self,
        items: list[T],
        keys: list[TKey],
        index_by_key: dict[TKey, int],
    ) -> None:
        self._items = items
        self._keys = keys
        self._index_by_key = index_by_key
