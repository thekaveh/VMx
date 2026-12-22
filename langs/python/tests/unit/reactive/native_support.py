"""Test support for native nodes, producer order and library operations (phase 3a).

``Probe`` registers one computed, ``value``, over a function of library state,
and counts its evaluations. ``Mirror`` registers state ``copy``. ``Legacy``
announces through the helper and the local-only raise by hand, as a view-model
that registers nothing does. ``Trigger`` registers state ``go``: a write of it
starts a graph drain, so writes that its hub observers make only queue.
``messages`` records the hub messages of named senders in delivery order.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from tests.unit.reactive.vm_support import services
from vmx._reactive.activation import activate
from vmx._reactive.registration import StateWriter
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.tree_structure_changed import TreeStructureChangedMessage
from vmx.services.message_hub import MessageHub


class Probe(ComponentVM):
    """The computed ``value`` over *read*; ``evaluations`` counts its evaluations."""

    def __init__(self, hub: MessageHub, read: Callable[[], Any], name: str = "probe") -> None:
        super().__init__(name=name, **services(hub))
        self._read = read
        self.evaluations = 0
        self._computed("value")

    @property
    def value(self) -> Any:
        self.evaluations += 1
        return self._read()


def probe(hub: MessageHub, read: Callable[[], Any], name: str = "probe") -> Probe:
    """An activated :class:`Probe`: its computed is memoized and announced (R4)."""
    created = Probe(hub, read, name)
    activate(created)
    return created


class Mirror(ComponentVM):
    """State ``copy`` and its writer."""

    copy: Any

    def __init__(self, hub: MessageHub, name: str = "mirror", copy: Any = 0) -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(copy=copy)


class Legacy(ComponentVM):
    """A hand-written view-model: ``count`` is announced through the helper."""

    def __init__(self, hub: MessageHub, name: str = "legacy") -> None:
        super().__init__(name=name, **services(hub))
        self.count = 0

    def bump(self) -> None:
        self.count += 1
        self._notify_property_changed("count")

    def ping(self) -> None:
        self._notify_property_changed("ping")

    def raise_local(self, name: str) -> None:
        self._raise_property_changed(name)


class Trigger(ComponentVM):
    """State ``go``: its write starts a drain in which observers' writes only queue (R9.3)."""

    go: bool

    def __init__(self, hub: MessageHub, name: str = "trigger") -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(go=False)


def on_trigger(hub: MessageHub, trigger: Trigger, action: Callable[[], None]) -> None:
    """Run *action* from a hub observer of ``trigger.go``, inside the graph drain of its write."""

    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is trigger
            and message.property_name == "go"
        ):
            action()

    hub.messages.subscribe(observe)


def describe(message: object) -> str | None:
    """``<sender>.<property>``, ``<sender>:<STATUS>``, ``<sender>#<change>`` or None."""
    if isinstance(message, PropertyChangedMessage):
        return f"{message.sender_name}.{message.property_name}"
    if isinstance(message, ConstructionStatusChangedMessage):
        return f"{message.sender_name}:{ConstructionStatus(message.status).name}"
    if isinstance(message, CollectionChangedMessage):
        return f"{message.sender_name}#{message.action}"
    if isinstance(message, TreeStructureChangedMessage):
        return f"{message.sender_name}#{message.change.name}"
    return None


def messages(hub: MessageHub, *senders: str) -> list[str]:
    """A live list of the described hub messages of *senders* (every sender when none)."""
    seen: list[str] = []

    def record(message: object) -> None:
        text = describe(message)
        if text is not None and (not senders or getattr(message, "sender_name", None) in senders):
            seen.append(text)

    hub.messages.subscribe(record)
    return seen


def local(vm: ComponentVMBase, log: list[str], label: str | None = None) -> None:
    """Record *vm*'s local names in *log* as ``<label>:<name>``, read from its subject."""
    prefix = vm.name if label is None else label
    vm._property_changed_subject.subscribe(lambda name: log.append(f"{prefix}:{name}"))


def collection_events(log: list[str], label: str) -> Callable[[CollectionChangedEvent], None]:
    """A collection-changed observer that records ``<label>@<action>``."""
    return lambda event: log.append(f"{label}@{event.action}")
