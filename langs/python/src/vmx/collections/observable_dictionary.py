"""ObservableDictionary — two-key observable dictionary.

See spec/21-collections.md §4 and ADR-0025.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator
from functools import partial
from typing import Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._first_failure import first_failure
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import FanOutSubject
from vmx.collections._delivery import deliver_then_publish, notify_then_raise
from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.message_hub import MessageHubProto

TKey1 = TypeVar("TKey1")
TKey2 = TypeVar("TKey2")
TValue = TypeVar("TValue")


def _same_key(a: object, b: object) -> bool:
    """Dictionary-key equality: identity first, then ``==`` (spec/21 §4.1).

    Python ``dict`` matches a key by identity before ``==``, so one ``NaN``
    object is one key; the axis views use the same rule.
    """
    return a is b or a == b


class ObservableDictionary(Generic[TKey1, TKey2, TValue]):
    """A two-key observable dictionary with distinct-key observable views.

    Entries are stored in insertion order. Four observables surface mutations:

    - ``on_item_added``    — ``Observable[tuple[TKey1, TKey2, TValue]]``
    - ``on_item_removed``  — ``Observable[tuple[TKey1, TKey2, TValue]]``
    - ``on_item_replaced`` — ``Observable[tuple[TKey1, TKey2, TValue, TValue]]``
      emits ``(key1, key2, new_value, old_value)``
    - ``on_reset``         — ``Observable[None]`` — fired by :meth:`clear`

    ``keys1`` and ``keys2`` are live, read-only
    :class:`~vmx.collections.ReadOnlyObservableList` views of the distinct
    Key1 / Key2 values currently present, in insertion order of their first
    appearance (ADR-0193).

    Null (``None``) keys are not permitted; a :class:`TypeError` is raised.

    When *hub* is provided every mutation also publishes a
    :class:`~vmx.messages.collection_changed.CollectionChangedMessage` to the hub
    (local granular event fires first, then hub publication — same thread).

    See spec/21-collections.md §4 and ADR-0025.
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self, hub: MessageHubProto[CollectionChangedMessage[object]] | None = None
    ) -> None:
        # Optional hub — a MessageHub-compatible pub/sub sink.
        self._hub = hub
        self._disposed: bool = False

        # Insertion-ordered backing: list for order, dict for O(1) lookup.
        self._key_order: list[tuple[TKey1, TKey2]] = []
        self._data: dict[tuple[TKey1, TKey2], TValue] = {}
        # Changes on every add, remove, and clear, so an add can tell whether a
        # key-view subscriber changed the entries during its notification.
        self._version = 0
        # Counts the removes and clears that notify keys2 now. keys1 can then
        # still list a key that no entry uses, so an add checks keys1 first
        # (#1075).
        self._removals_notifying_keys2 = 0

        # Distinct-key observable views (mutated internally to stay in lockstep
        # with the entries). The public ``keys1``/``keys2`` hand out read-only
        # facades so a caller cannot mutate them and desync the key axis
        # (VMX-014).
        self._keys1: ObservableList[TKey1] = ObservableList()
        self._keys2: ObservableList[TKey2] = ObservableList()
        self._keys1_view: ReadOnlyObservableList[TKey1] = ReadOnlyObservableList(self._keys1)
        self._keys2_view: ReadOnlyObservableList[TKey2] = ReadOnlyObservableList(self._keys2)

        # Event subjects
        self._added_subject: Subject[tuple[TKey1, TKey2, TValue]] = FanOutSubject()
        self._removed_subject: Subject[tuple[TKey1, TKey2, TValue]] = FanOutSubject()
        self._replaced_subject: Subject[tuple[TKey1, TKey2, TValue, TValue]] = FanOutSubject()
        self._reset_subject: Subject[None] = FanOutSubject()

    # ── Observable properties ─────────────────────────────────────────────────
    # Each Subject is sealed behind ``completes_after_dispose`` so external subscribers can
    # only subscribe — never ``on_next``/``dispose`` the internal stream
    # (VMX-013).

    @property
    def on_item_added(self) -> rx.Observable[tuple[TKey1, TKey2, TValue]]:
        """Hot observable: emits ``(key1, key2, value)`` on every insert."""
        return completes_after_dispose(self._added_subject)

    @property
    def on_item_removed(self) -> rx.Observable[tuple[TKey1, TKey2, TValue]]:
        """Hot observable: emits ``(key1, key2, value)`` on every remove."""
        return completes_after_dispose(self._removed_subject)

    @property
    def on_item_replaced(
        self,
    ) -> rx.Observable[tuple[TKey1, TKey2, TValue, TValue]]:
        """Hot observable: emits ``(key1, key2, new_value, old_value)`` on replace."""
        return completes_after_dispose(self._replaced_subject)

    @property
    def on_reset(self) -> rx.Observable[None]:
        """Hot observable: emits ``None`` on :meth:`clear`."""
        return completes_after_dispose(self._reset_subject)

    # ── Distinct-key views ────────────────────────────────────────────────────

    @property
    def keys1(self) -> ReadOnlyObservableList[TKey1]:
        """Read-only observable view of distinct Key1 values, in insertion order.

        The view reflects the live key axis but exposes no mutators, so a caller
        cannot desync it from the entries.
        """
        return self._keys1_view

    @property
    def keys2(self) -> ReadOnlyObservableList[TKey2]:
        """Read-only observable view of distinct Key2 values, in insertion order.

        The view reflects the live key axis but exposes no mutators, so a caller
        cannot desync it from the entries.
        """
        return self._keys2_view

    # ── Count / containment ───────────────────────────────────────────────────
    # The entries are one native node of registered reactive state, ``count``
    # (R15.1): every query of them reads it. A key view reads the node of its
    # own list.

    @property
    def count(self) -> int:
        """Total number of entries."""
        if _native.active:
            _native.track_object(self, "count")
        return len(self._data)

    def __len__(self) -> int:
        if _native.active:
            _native.track_object(self, "count")
        return len(self._data)

    def contains_key(self, key1: TKey1, key2: TKey2) -> bool:
        """Return ``True`` if an entry exists for ``(key1, key2)``."""
        if key1 is None:
            raise TypeError("key1 must not be None")
        if key2 is None:
            raise TypeError("key2 must not be None")
        if _native.active:
            _native.track_object(self, "count")
        return (key1, key2) in self._data

    def __contains__(self, key: object) -> bool:
        """Support ``(k1, k2) in d`` membership test."""
        if not isinstance(key, tuple) or len(key) != 2:
            return False
        k1, k2 = key
        if k1 is None:
            raise TypeError("key1 must not be None")
        if k2 is None:
            raise TypeError("key2 must not be None")
        if _native.active:
            _native.track_object(self, "count")
        return (k1, k2) in self._data

    # ── Item access ───────────────────────────────────────────────────────────

    def get(self, key1: TKey1, key2: TKey2) -> TValue:
        """Return the value for ``(key1, key2)``.

        Raises :class:`KeyError` if absent.
        """
        if key1 is None:
            raise TypeError("key1 must not be None")
        if key2 is None:
            raise TypeError("key2 must not be None")
        if _native.active:
            _native.track_object(self, "count")
        return self._data[(key1, key2)]

    def try_get_value(self, key1: TKey1, key2: TKey2) -> tuple[bool, TValue | None]:
        """Try to get the value for ``(key1, key2)``.

        Returns ``(True, value)`` if found, ``(False, None)`` if absent.
        Equivalent to :meth:`get` plus try/except but without raising.
        """
        if key1 is None:
            raise TypeError("key1 must not be None")
        if key2 is None:
            raise TypeError("key2 must not be None")
        if _native.active:
            _native.track_object(self, "count")
        value = self._data.get((key1, key2))
        if value is not None or (key1, key2) in self._data:
            return True, value
        return False, None

    def __getitem__(self, key: tuple[TKey1, TKey2]) -> TValue:
        k1, k2 = key
        if k1 is None:
            raise TypeError("key1 must not be None")
        if k2 is None:
            raise TypeError("key2 must not be None")
        if _native.active:
            _native.track_object(self, "count")
        return self._data[(k1, k2)]

    def __setitem__(self, key: tuple[TKey1, TKey2], value: TValue) -> None:
        if _native.active:
            _native.mutate("item assignment", partial(self.__set, key, value))
            return
        self.__set(key, value)

    def __set(self, key: tuple[TKey1, TKey2], value: TValue) -> None:
        k1, k2 = key
        if k1 is None:
            raise TypeError("key1 must not be None")
        if k2 is None:
            raise TypeError("key2 must not be None")
        if (k1, k2) in self._data:
            old = self._data[(k1, k2)]
            self._data[(k1, k2)] = value
            self._on_replaced(k1, k2, value, old)
        else:
            self._internal_add(k1, k2, value)

    # ── Mutations ─────────────────────────────────────────────────────────────
    # While native tracking is on, each mutation is one library operation with
    # the changes of its key views: it is refused inside an evaluation frame
    # (R5.7), and its dependents settle once, after its events and its hub
    # message. The entries commit before a key view notifies, and at each
    # publication of the entries (R15.2); each key view commits its own list.

    def add(self, key1: TKey1, key2: TKey2, value: TValue) -> None:
        """Insert a new entry.

        Raises :class:`ValueError` if ``(key1, key2)`` already exists, as the
        keyed collection does for a duplicate key (spec/21 §4.1, ADR-0214).
        Nothing changes and nothing is emitted.
        """
        if _native.active:
            _native.mutate("add()", partial(self.__add, key1, key2, value))
            return
        self.__add(key1, key2, value)

    def __add(self, key1: TKey1, key2: TKey2, value: TValue) -> None:
        if key1 is None:
            raise TypeError("key1 must not be None")
        if key2 is None:
            raise TypeError("key2 must not be None")
        if (key1, key2) in self._data:
            raise ValueError(f"Key ({key1!r}, {key2!r}) already exists")
        self._internal_add(key1, key2, value)

    def remove(self, key1: TKey1, key2: TKey2) -> bool:
        """Remove entry for ``(key1, key2)``.

        Returns ``True`` if the entry was found and removed, ``False`` otherwise.
        """
        if _native.active:
            return _native.mutate("remove()", partial(self.__remove, key1, key2))
        return self.__remove(key1, key2)

    def __remove(self, key1: TKey1, key2: TKey2) -> bool:
        if key1 is None:
            raise TypeError("key1 must not be None")
        if key2 is None:
            raise TypeError("key2 must not be None")
        if (key1, key2) not in self._data:
            return False

        value = self._data.pop((key1, key2))
        # The pre-removal position (spec/21 §4.7, ADR-0193).
        index = self._key_order.index((key1, key2))
        del self._key_order[index]
        self._version += 1
        if _native.active:
            _native.commit_object(self, "count")

        # Decide both axes before either key view notifies: drop a key only
        # when no other entry uses it.
        drop_key1 = not self._uses_key1(key1)
        drop_key2 = not any(_same_key(k2, key2) for _, k2 in self._key_order)

        # Keys2 first, so a keys1 subscriber sees the updated keys2, as on add
        # (#1075). A raising key-view subscriber skips neither the other key
        # view nor the dictionary's events and hub message; its failure is
        # re-raised after them (#1430).
        key_view_failure = first_failure(
            lambda: self._notify_keys2(lambda: self._keys2.remove(key2)) if drop_key2 else None,
            lambda: self._remove_key1(key1) if drop_key1 else None,
        )
        notify_then_raise(key_view_failure, lambda: self._on_removed(key1, key2, value, index))
        return True

    def __delitem__(self, key: tuple[TKey1, TKey2]) -> None:
        k1, k2 = key
        if not self.remove(k1, k2):
            raise KeyError(key)

    def clear(self) -> None:
        """Remove all entries and emit on_reset. Does NOT fire per-entry events.

        An empty clear emits nothing.
        """
        if _native.active:
            _native.mutate("clear()", self.__clear)
            return
        self.__clear()

    def __clear(self) -> None:
        if not self._data:
            return
        self._data.clear()
        self._key_order.clear()
        self._version += 1
        if _native.active:
            _native.commit_object(self, "count")
        # Keys2 first, so a keys1 subscriber sees the cleared keys2, as on add
        # (#1075). A raising key-view subscriber skips neither the other key
        # view nor the dictionary's events and hub message (#1430).
        key_view_failure = first_failure(
            lambda: self._notify_keys2(self._keys2.clear),
            self._clear_keys1,
        )
        notify_then_raise(key_view_failure, self._on_reset)

    # ── Enumeration ───────────────────────────────────────────────────────────

    def __iter__(self) -> Iterator[tuple[TKey1, TKey2, TValue]]:
        """Iterate entries as ``(key1, key2, value)`` triples in insertion order."""
        # Recorded at this call: the generator below runs at its first step.
        if _native.active:
            _native.track_object(self, "count")
        return self.__entries()

    def __entries(self) -> Iterator[tuple[TKey1, TKey2, TValue]]:
        for k1, k2 in self._key_order:
            yield k1, k2, self._data[(k1, k2)]

    def items(self) -> Iterator[tuple[TKey1, TKey2, TValue]]:
        """Iterate entries as ``(key1, key2, value)`` triples in insertion order."""
        return iter(self)

    # ── Disposal ──────────────────────────────────────────────────────────────

    def dispose(self) -> None:
        """Complete and dispose every backing Subject (and the key views).

        Idempotent (spec/01-concepts.md §4).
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
        # Every subject and key view is released even when an observer
        # raises; the first failure is re-raised afterwards.
        _run_disposal_steps(
            *(
                step
                for subject in (
                    self._added_subject,
                    self._removed_subject,
                    self._replaced_subject,
                    self._reset_subject,
                )
                for step in (subject.on_completed, subject.dispose)
            ),
            self._keys1.dispose,
            self._keys2.dispose,
        )

    # ── Internal helpers ──────────────────────────────────────────────────────

    def _internal_add(self, key1: TKey1, key2: TKey2, value: TValue) -> None:
        self._key_order.append((key1, key2))
        # Capture the position now: a key-view or local subscriber may add another entry.
        index = len(self._key_order) - 1
        self._data[(key1, key2)] = value
        self._version += 1
        if _native.active:
            _native.commit_object(self, "count")
        version = self._version

        # Update key-axis views on first appearance only. Keys2 first, so a
        # Keys1 subscriber sees the new key2 and cannot put keys2 out of
        # first-appearance order (#772).
        # Decide by the entries, not by keys1: a pending key1 is not listed yet.
        new_key1 = not any(_same_key(k1, key1) for k1, _ in self._key_order[:-1])
        new_key2 = not self._keys2_contains(key2)
        # A raising key-view subscriber skips neither the other key view nor
        # the dictionary's events and hub message; its failure is re-raised
        # after them (#1430).
        key_view_failure = first_failure(
            lambda: self._keys2.add(key2) if new_key2 else None,
            lambda: self._add_key1(key1, version) if new_key1 else None,
        )
        notify_then_raise(key_view_failure, lambda: self._on_added(key1, key2, value, index))

    def _add_key1(self, key1: TKey1, version: int) -> None:
        # Append key1 unless a keys2 subscriber changed the entries, or a
        # remove or clear notifies keys2 now. Then _list_key1 decides.
        if version == self._version and not self._removals_notifying_keys2:
            self._keys1.add(key1)
            return
        self._list_key1(key1)

    def _list_key1(self, key1: TKey1) -> None:
        # List key1 only while an entry still uses it and keys1 does not list
        # it yet, at _key1_position.
        if self._keys1_contains(key1) or not self._uses_key1(key1):
            return
        self._keys1.insert(self._key1_position(key1), key1)

    def _remove_key1(self, key1: TKey1) -> None:
        # Unlist key1 when no entry uses it. If a keys2 subscriber added an
        # entry with key1, key1 stays listed and moves to _key1_position
        # (#1075).
        if not self._uses_key1(key1):
            self._keys1.remove(key1)
            return
        listed = next(
            (index for index, k in enumerate(self._keys1) if _same_key(k, key1)),
            -1,
        )
        if listed == self._key1_position(key1):
            return
        if listed >= 0:
            self._keys1.remove_at(listed)
        # The removal notifies keys1, and a subscriber can change the entries.
        self._list_key1(key1)

    def _clear_keys1(self) -> None:
        # Empty keys1 unless a keys2 subscriber added entries. Then keys1
        # lists their key1 values in first-appearance order, with at most
        # one reset (#1075).
        if not self._key_order:
            self._keys1.clear()
            return
        keys: list[TKey1] = []
        for k1, _ in self._key_order:
            if not any(_same_key(k, k1) for k in keys):
                keys.append(k1)
        if list(self._keys1) != keys:
            self._keys1.replace_all(keys)

    def _key1_position(self, key1: TKey1) -> int:
        # The keys1 index for key1, counted without key1: after every listed
        # key that has an entry before key1's first entry.
        earlier: set[TKey1] = set()
        for k1, _ in self._key_order:
            if _same_key(k1, key1):
                break
            earlier.add(k1)
        position = 0
        index = 0
        for listed in self._keys1:
            if _same_key(listed, key1):
                continue
            index += 1
            if listed in earlier:
                position = index
        return position

    def _notify_keys2(self, change: Callable[[], object]) -> None:
        # Run a keys2 change of a remove or clear. keys1 can lag behind it.
        self._removals_notifying_keys2 += 1
        try:
            change()
        finally:
            self._removals_notifying_keys2 -= 1

    def _uses_key1(self, key1: TKey1) -> bool:
        return any(_same_key(k1, key1) for k1, _ in self._key_order)

    def _keys1_contains(self, key1: TKey1) -> bool:
        # ObservableList does not expose __contains__; iterate to check.
        return any(_same_key(k, key1) for k in self._keys1)

    def _keys2_contains(self, key2: TKey2) -> bool:
        return any(_same_key(k, key2) for k in self._keys2)

    def _publish_to_hub(self, msg: CollectionChangedMessage[object]) -> None:
        """Send *msg* to the hub if one is wired and the dictionary is live.

        A local subscriber may dispose the dictionary during delivery. A
        disposed dictionary publishes nothing (spec/01 §1.4, #1431).
        """
        if self._hub is not None and not self._disposed:
            if _native.active:
                _native.flush_object(self)
            self._hub.send(msg)

    def __deliver(self, deliver: Callable[[], None], publish: Callable[[], None]) -> None:
        if _native.active:
            with _native.publication(self, "count"):
                deliver_then_publish(deliver, publish)
            return
        deliver_then_publish(deliver, publish)

    def _on_added(self, key1: TKey1, key2: TKey2, value: TValue, index: int) -> None:
        if self._disposed:
            return
        # Local granular event first, then the hub; a failing local subscriber
        # does not suppress the hub message (ADR-0171). The index is read
        # after local delivery, which may have moved the entry.
        self.__deliver(
            lambda: self._added_subject.on_next((key1, key2, value)),
            lambda: self._publish_to_hub(
                CollectionChangedMessage.for_add(
                    self, (key1, key2, value), self._current_index(key1, key2, index)
                )
            ),
        )

    def _current_index(self, key1: TKey1, key2: TKey2, index: int) -> int:
        """The entry's position now: a subscriber may have removed an entry or cleared."""
        if index < len(self._key_order) and self._key_order[index] == (key1, key2):
            return index
        return self._index_of(key1, key2)

    def _index_of(self, key1: TKey1, key2: TKey2) -> int:
        """The entry's position in enumeration order, or -1 when it is gone."""
        try:
            return self._key_order.index((key1, key2))
        except ValueError:
            return -1

    def _on_removed(self, key1: TKey1, key2: TKey2, value: TValue, index: int) -> None:
        if self._disposed:
            return
        # Local granular event first, then the hub (ADR-0171).
        self.__deliver(
            lambda: self._removed_subject.on_next((key1, key2, value)),
            lambda: self._publish_to_hub(
                CollectionChangedMessage.for_remove(self, (key1, key2, value), index)
            ),
        )

    def _on_replaced(self, key1: TKey1, key2: TKey2, new_value: TValue, old_value: TValue) -> None:
        if self._disposed:
            return

        # The hub message reads the entry's position when it is sent, as an Add
        # does: a local subscriber may have moved or removed it (ADR-0193).
        def publish() -> None:
            self._publish_to_hub(
                CollectionChangedMessage.for_replace(
                    self,
                    (key1, key2, new_value),
                    (key1, key2, old_value),
                    self._index_of(key1, key2),
                )
            )

        # Local granular event first, then the hub (ADR-0171).
        self.__deliver(
            lambda: self._replaced_subject.on_next((key1, key2, new_value, old_value)),
            publish,
        )

    def _on_reset(self) -> None:
        if self._disposed:
            return
        # Local event first, then the hub (ADR-0171).
        self.__deliver(
            lambda: self._reset_subject.on_next(None),
            lambda: self._publish_to_hub(CollectionChangedMessage.for_reset(self)),
        )
