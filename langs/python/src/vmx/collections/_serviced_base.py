"""Shared read surface and emit path of the two serviced collections.

``ServicedObservableCollection`` and ``KeyedServicedObservableCollection``
(ADR-0097) both publish each committed change to local observers and then to
an optional hub. The keyed type stays a distinct public type, so this base is
private and neither public type derives from the other.

See spec/21-collections.md §2 and ADR-0171.
"""

from __future__ import annotations

from collections.abc import Callable, Iterator, MutableSequence
from typing import Generic, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase
from reactivex.subject import Subject

from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode
from vmx.collections._delivery import deliver_then_publish
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.message_hub import MessageHubProto

T = TypeVar("T")


class _ServicedCollectionBase(MutableSequence[T], Generic[T]):
    """The read surface and emit path that both serviced collections share.

    A subclass sets ``_hub``, ``_items`` and ``_subject`` in its ``__init__``.

    The contents are one native node of registered reactive state, ``items``
    (R15.1): every query here reads it, and :meth:`_emit` commits it before it
    delivers (R15.2). A mutation is refused inside an evaluation frame (R5.7).
    The collection has no ``dispose()``, so its nodes live as long as it does.
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    _hub: MessageHubProto[CollectionChangedMessage[T]] | None
    _items: list[T]
    _subject: Subject[CollectionChangedMessage[T]]

    @property
    def on_collection_changed(self) -> rx.Observable[CollectionChangedMessage[T]]:
        """Hot observable of :class:`CollectionChangedMessage` events.

        The backing Subject is sealed behind ``completes_after_dispose`` so external
        subscribers can only subscribe — never ``on_next``/``dispose`` the
        internal stream.
        """
        return completes_after_dispose(self._subject)

    def snapshot(self) -> tuple[T, ...]:
        """Return the current ordered membership snapshot."""
        if _native.active:
            _native.track_object(self, "items")
        return tuple(self._items)

    def subscribe_membership(self, callback: Callable[[], None]) -> DisposableBase:
        """Subscribe to payload-free structural membership pulses."""
        return self.on_collection_changed.subscribe(lambda _message: callback())

    def __len__(self) -> int:
        if _native.active:
            _native.track_object(self, "items")
        return len(self._items)

    def __iter__(self) -> Iterator[T]:
        if _native.active:
            _native.track_object(self, "items")
        return iter(self._items)

    @overload
    def __getitem__(self, index: int) -> T: ...

    @overload
    def __getitem__(self, index: slice) -> list[T]: ...

    def __getitem__(self, index: int | slice) -> T | list[T]:
        if _native.active:
            _native.track_object(self, "items")
        return self._items[index]

    def _emit(self, message: CollectionChangedMessage[T]) -> None:
        """Notify local observers then publish to hub (if present).

        A failing local subscriber does not suppress the hub message; the
        first failure is re-raised after publication (ADR-0171).
        """
        if _native.active:
            with _native.publication(self, "items"):
                _deliver(self, message)
            return
        _deliver(self, message)

    def _publish(self, message: CollectionChangedMessage[T]) -> None:
        if self._hub is not None:
            if _native.active:
                _native.flush_object(self)
            self._hub.send(message)


def _deliver(collection: _ServicedCollectionBase[T], message: CollectionChangedMessage[T]) -> None:
    deliver_then_publish(
        lambda: collection._subject.on_next(message), lambda: collection._publish(message)
    )
