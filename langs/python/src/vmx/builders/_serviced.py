"""Private base of the builders for serviced view models (issue #1931).

Every builder of a component, composite, group, aggregate or hierarchical view
model collects the same ``name``, ``hint`` and ``services`` settings. This base
declares that state and those setters once, so a new common option is added here
once. The public builders derive from it and keep their names, setters and
build validation.

The module is private to ``vmx.builders``; ``_ServicedBuilder`` is not public API.
"""

from __future__ import annotations

import dataclasses
from typing import TypeVar

from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

# Python 3.10 has no ``typing.Self``, so each setter is typed with this bound
# TypeVar. A chain keeps the concrete builder type, for example
# ``ComponentVMOfBuilder[int]().name("x")`` is a ``ComponentVMOfBuilder[int]``.
B = TypeVar("B", bound="_ServicedBuilder")


@dataclasses.dataclass(frozen=True, slots=True)
class _ServicedBuilder:
    """Common state and setters of the serviced view-model builders.

    Each setter returns a NEW builder via ``dataclasses.replace`` (BLD-001).
    Subclasses declare their own fields after these four, so their generated
    ``__init__`` starts with ``_name``, ``_hint``, ``_hub`` and ``_dispatcher``.
    """

    __orig_class__: object = dataclasses.field(init=False, repr=False, compare=False)
    _name: str | None = dataclasses.field(default=None)
    _hint: str = dataclasses.field(default="")
    _hub: MessageHubProto[Message] | None = dataclasses.field(default=None)
    _dispatcher: Dispatcher | None = dataclasses.field(default=None)

    def name(self: B, value: str) -> B:
        """Set the ``name`` field."""
        return dataclasses.replace(self, _name=value)

    def hint(self: B, value: str) -> B:
        """Set the ``hint`` field (default: empty string)."""
        return dataclasses.replace(self, _hint=value)

    def services(self: B, hub: MessageHubProto[Message], dispatcher: Dispatcher) -> B:
        """Set the hub and dispatcher."""
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def _option_hub(self: B, hub: MessageHubProto[Message]) -> B:
        """Retain a hub supplied through the options factory until build validation."""
        return dataclasses.replace(self, _hub=hub)

    def _option_dispatcher(self: B, dispatcher: Dispatcher) -> B:
        """Retain a dispatcher supplied through the options factory until build validation."""
        return dataclasses.replace(self, _dispatcher=dispatcher)
