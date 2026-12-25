"""Test support for registered reactive state on view-models (R3, R4).

Recorders, and the view-models of the prototype tests: ``Source`` registers
state ``n``; ``Reader`` registers the computed ``twice``, which reads a
``Source`` and logs each evaluation.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from typing import Any

from vmx._reactive.registration import StateWriter, VMState
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import Dispatcher, RxDispatcher
from vmx.services.message_hub import MessageHub


def services(hub: MessageHub | None = None) -> dict[str, Any]:
    """The keyword arguments of a VM's services: a ``MessageHub`` and an immediate dispatcher."""
    return {"hub": MessageHub() if hub is None else hub, "dispatcher": RxDispatcher.immediate()}


def hub_names(hub: MessageHub) -> list[str]:
    """A live list of the ``<sender name>.<property>`` of each hub property message."""
    names: list[str] = []

    def on_message(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            names.append(f"{message.sender_name}.{message.property_name}")

    hub.messages.subscribe(on_message)
    return names


def hub_senders(hub: MessageHub) -> list[tuple[object, str]]:
    """A live list of the ``(sender, property)`` of each hub property message."""
    senders: list[tuple[object, str]] = []

    def on_message(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            senders.append((message.sender, message.property_name))

    hub.messages.subscribe(on_message)
    return senders


def local_names(vm: ComponentVMBase) -> list[str]:
    """A live list of *vm*'s local names, read from its subject: no activation (R4.2 b)."""
    names: list[str] = []
    vm._property_changed_subject.subscribe(names.append)
    return names


def is_activated(vm: ComponentVMBase) -> bool:
    return vm._reactive_activated


def state_of(vm: ComponentVMBase) -> VMState:
    """The record of *vm*: the owner of its nodes (R3, R19.11)."""
    state = vm._reactive_state
    assert state is not None
    return state


def node_of(vm: ComponentVMBase, name: str) -> Any:
    """The node of the registered name *name*."""
    return state_of(vm).entries[name].node


class Source(ComponentVM):
    """State ``n`` and its writer."""

    n: int

    def __init__(self, hub: MessageHub, name: str = "source", n: int = 1) -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(n=n)


class Reader(ComponentVM):
    """The computed ``twice`` over a source; it logs each evaluation and ``_on_construct``."""

    def __init__(
        self,
        hub: MessageHub,
        source: Source,
        name: str = "reader",
        log: list[str] | None = None,
        dispatcher: Dispatcher | None = None,
        background: bool = False,
    ) -> None:
        super().__init__(
            name=name,
            hub=hub,
            dispatcher=RxDispatcher.immediate() if dispatcher is None else dispatcher,
            background=background,
        )
        self.source = source
        self.log: list[str] = [] if log is None else log
        self._computed("twice")

    @property
    def twice(self) -> int:
        self.log.append(f"eval:{self.name}:{self.source.n}")
        return self.source.n * 2

    def _on_construct(self) -> None:
        self.log.append(f"on_construct:{self.name}")
        super()._on_construct()


class Node(HierarchicalVM[str, "Node"]):
    """A tree node whose computed ``twice`` reads a source; children come from *kids*."""

    def __init__(
        self,
        hub: MessageHub,
        source: Source,
        name: str,
        kids: Callable[[Node], Iterable[Node]] = lambda _node: (),
        log: list[str] | None = None,
    ) -> None:
        super().__init__(name, kids, name=name, **services(hub))
        self.source = source
        self.log: list[str] = [] if log is None else log
        self._computed("twice")

    @property
    def twice(self) -> int:
        self.log.append(f"eval:{self.name}")
        return self.source.n * 2


def status_name(vm: ComponentVMBase) -> str:
    return ConstructionStatus(vm.status).name
