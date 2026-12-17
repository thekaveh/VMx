"""Recorders that keep the change messages a test asserts on."""

from __future__ import annotations

from collections.abc import Collection
from types import TracebackType
from typing import Any

from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.protocols import Message
from vmx.services.message_hub import MessageHubProto


class PropertyChangeRecorder:
    """Keeps the property-change messages that match a sender and a name.

    Each filter is optional. Disposing the recorder, or leaving its ``with``
    block, stops it from recording later messages.
    """

    def __init__(
        self,
        hub: MessageHubProto[Any],
        *,
        sender: object | None = None,
        property_name: str | None = None,
    ) -> None:
        self._sender = sender
        self._property_name = property_name
        self._records: list[PropertyChangedMessage[Any]] = []
        self._disposed = False
        self._subscription = hub.messages.subscribe(self._on_message)

    @property
    def records(self) -> list[PropertyChangedMessage[Any]]:
        return list(self._records)

    @property
    def property_names(self) -> list[str]:
        return [record.property_name for record in self._records]

    def clear(self) -> None:
        self._records.clear()

    def dispose(self) -> None:
        """Stop recording. Calling it again does nothing."""
        if not self._disposed:
            self._disposed = True
            self._subscription.dispose()

    def __enter__(self) -> PropertyChangeRecorder:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        self.dispose()

    def _on_message(self, message: Message) -> None:
        if self._disposed or not isinstance(message, PropertyChangedMessage):
            return
        if self._sender is not None and message.sender is not self._sender:
            return
        if self._property_name is not None and message.property_name != self._property_name:
            return
        self._records.append(message)


class CollectionChangeRecorder:
    """Keeps the collection-change messages that match a sender and actions.

    ``actions`` takes the action names to keep (``"add"``, ``"remove"``,
    ``"replace"``, ``"move"`` or ``"reset"``). Disposing the recorder, or
    leaving its ``with`` block, stops it from recording later messages.
    """

    def __init__(
        self,
        hub: MessageHubProto[Any],
        *,
        sender: object | None = None,
        actions: Collection[str] | None = None,
    ) -> None:
        self._sender = sender
        self._actions = frozenset(actions) if actions is not None else None
        self._records: list[CollectionChangedMessage[Any]] = []
        self._disposed = False
        self._subscription = hub.messages.subscribe(self._on_message)

    @property
    def records(self) -> list[CollectionChangedMessage[Any]]:
        return list(self._records)

    @property
    def actions(self) -> list[str]:
        return [record.action for record in self._records]

    def clear(self) -> None:
        self._records.clear()

    def dispose(self) -> None:
        """Stop recording. Calling it again does nothing."""
        if not self._disposed:
            self._disposed = True
            self._subscription.dispose()

    def __enter__(self) -> CollectionChangeRecorder:
        return self

    def __exit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        self.dispose()

    def _on_message(self, message: Message) -> None:
        if self._disposed or not isinstance(message, CollectionChangedMessage):
            return
        if self._sender is not None and message.sender is not self._sender:
            return
        if self._actions is not None and message.action not in self._actions:
            return
        self._records.append(message)


def record_property_changes(
    hub: MessageHubProto[Any],
    *,
    sender: object | None = None,
    property_name: str | None = None,
) -> PropertyChangeRecorder:
    """Start a ``PropertyChangeRecorder`` on *hub*."""
    return PropertyChangeRecorder(hub, sender=sender, property_name=property_name)


def record_collection_changes(
    hub: MessageHubProto[Any],
    *,
    sender: object | None = None,
    actions: Collection[str] | None = None,
) -> CollectionChangeRecorder:
    """Start a ``CollectionChangeRecorder`` on *hub*."""
    return CollectionChangeRecorder(hub, sender=sender, actions=actions)
