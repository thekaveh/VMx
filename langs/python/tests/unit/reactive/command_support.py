"""Test support for tracked command predicates (R10).

``Gate`` registers state ``open``. ``Raises`` counts the ``can_execute_changed``
values of one command. :func:`dependencies` and :func:`edges` count the two ends
of a command's dependency set.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from tests.unit.reactive.vm_support import node_of, services
from vmx._reactive.command_tracking import CommandFrame, CommandTracking
from vmx._reactive.registration import StateWriter
from vmx.commands.decorator_command import DecoratorCommand
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub


class Gate(ComponentVM):
    """State ``open`` and its writer."""

    open: bool

    def __init__(self, hub: MessageHub | None = None, name: str = "gate", open: bool = True):
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(open=open)


class Raises:
    """Counts the raises of *command*; *on_raise* runs at each one."""

    def __init__(self, command: Any, on_raise: Callable[[], object] = lambda: None) -> None:
        self.count = 0

        def raised(_value: None) -> None:
            self.count += 1
            on_raise()

        self.subscription = command.can_execute_changed.subscribe(raised)

    def take(self) -> int:
        count, self.count = self.count, 0
        return count


def tracking_of(command: Any) -> CommandTracking:
    tracking: CommandTracking = (
        command._disposal.tracking if isinstance(command, DecoratorCommand) else command._tracking
    )
    return tracking


def frame_of(command: Any) -> CommandFrame:
    """The frame of *command*'s predicate."""
    frame = tracking_of(command).frame()
    assert frame is not None
    return frame


def dependencies(command: Any) -> int:
    """The number of nodes in the dependency set (R10.2)."""
    frame = tracking_of(command)._frame
    return 0 if frame is None else len(frame.sources)


def edges(vm: ComponentVMBase, name: str) -> int:
    """The number of consumers that read the registered name *name* of *vm*."""
    return len(node_of(vm, name).observers)
