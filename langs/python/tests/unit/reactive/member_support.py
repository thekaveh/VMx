"""Test support for members registered with an owner (R11).

``Leaf`` and ``Shelf`` (a composite) log their hooks as ``<name>.construct``,
``<name>.destruct`` and ``<name>.dispose``, and run an optional step inside each.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable
from typing import Any

from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.components.protocols import ComponentVMProto
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.testing import ManualDispatcher


class HookError(Exception):
    """The failure of a hook, with the name of its view-model."""


class _Hooks:
    """The logging hooks; mixed in before a view-model class."""

    def __init__(self, *, log: list[str], **options: Any) -> None:
        self.log = log
        self.fails: set[str] = set()
        self.on: dict[str, Callable[[], object]] = {}
        super().__init__(**options)

    def _step(self, step: str) -> None:
        name: str = getattr(self, "name")  # noqa: B009 - the view-model's property
        self.log.append(f"{name}.{step}")
        action = self.on.get(step)
        if action is not None:
            action()
        if step in self.fails:
            raise HookError(name)


class Leaf(_Hooks, ComponentVM):
    def _on_construct(self) -> None:
        self._step("construct")
        super()._on_construct()

    def _on_destruct(self) -> None:
        self._step("destruct")
        super()._on_destruct()

    def _on_dispose(self) -> None:
        self._step("dispose")
        super()._on_dispose()


class Shelf(_Hooks, CompositeVM[ComponentVMBase]):
    def _on_construct(self) -> None:
        self._step("construct")
        super()._on_construct()

    def _on_destruct(self) -> None:
        self._step("destruct")
        super()._on_destruct()


def take(log: list[str]) -> list[str]:
    entries = log[:]
    log.clear()
    return entries


def names(vms: Iterable[ComponentVMProto]) -> list[str]:
    return [vm.name for vm in vms]


def pump(dispatcher: ManualDispatcher) -> list[HookError]:
    """Run background hooks and their foreground completions until both queues are empty.

    Return the failures that the scheduled hooks raised.
    """
    raised: list[HookError] = []
    while dispatcher.queued_count:
        for flush in (dispatcher.flush_background, dispatcher.flush_foreground):
            try:
                flush()
            except HookError as error:
                raised.append(error)
    return raised


def statuses(hub: MessageHub) -> list[str]:
    """A live list of the ``<sender>:<STATUS>`` of each status message."""
    seen: list[str] = []

    def record(message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage):
            seen.append(f"{message.sender_name}:{ConstructionStatus(message.status).name}")

    hub.messages.subscribe(record)
    return seen
