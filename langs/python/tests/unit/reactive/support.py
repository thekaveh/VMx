"""Test support for the reactive graph core (R3, R8.3, R19.11).

A minimal view-model that owns graph nodes, the graph-level constructors of a
state, a computed and a memo, and stub frames for a command and an effect.
"""

from __future__ import annotations

import operator
from collections.abc import Callable
from dataclasses import dataclass
from functools import partial
from typing import Any, ClassVar

from vmx._reactive import graph
from vmx._reactive.graph import (
    DerivedNode,
    Equality,
    Frame,
    FrameKind,
    NodeOwner,
    QueueEntry,
    ReactionFrame,
    ReactiveNode,
    baseline,
    read_derived,
    read_source,
    run_frame,
    write_sources,
)
from vmx.components.component_vm import ComponentVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


class VMOwner:
    """A view-model's node owner: ``<Class>(<vm name>)``, disposing once Disposed is published."""

    def __init__(self, vm: ComponentVM, development_diagnostics: bool) -> None:
        self._vm = vm
        self.label = f"{type(vm).__name__}({vm.name})"
        self.development_diagnostics = development_diagnostics

    @property
    def disposing(self) -> bool:
        return self._vm.status is ConstructionStatus.DISPOSED


class GateOwner:
    """An owner whose disposal the test sets directly (R6.2, R9.5)."""

    def __init__(self, label: str, *, development_diagnostics: bool = True) -> None:
        self.label = label
        self.development_diagnostics = development_diagnostics
        self.disposing = False


class GraphVM(ComponentVM):
    """A view-model that owns graph nodes, with its owner's switch (R19.11)."""

    def __init__(
        self, name: str, hub: MessageHub | None = None, *, development_diagnostics: bool = True
    ) -> None:
        message_hub = MessageHub() if hub is None else hub
        super().__init__(name=name, hub=message_hub, dispatcher=RxDispatcher.immediate())
        self.message_hub = message_hub
        self.owner = VMOwner(self, development_diagnostics)
        #: The computed nodes in registration order; ``activate_for_test`` baselines them.
        self.computeds: list[DerivedNode] = []

    def announce(self, name: str) -> None:
        """Announce *name* through the helper: the hub message, then the VM-local name (R8.3)."""
        self._notify_property_changed(name)


def state_node(
    vm: GraphVM, name: str, initial: Any, equals: Equality = operator.eq
) -> ReactiveNode:
    """A published state node of *vm*; its publish callback is the helper (R3.1, R8.3)."""
    node = ReactiveNode("state", vm.owner, name, initial, equals)
    node.publish = partial(vm.announce, name)
    return node


def signal_node(owner: NodeOwner | None, name: str, initial: Any) -> ReactiveNode:
    """A private signal: a source node that is never announced (R3.11)."""
    return ReactiveNode("signal", owner, name, initial)


@dataclass(frozen=True)
class Derived:
    """A computed or a memo: its node and the invalidation node that it reads first (R3.10)."""

    node: DerivedNode
    invalidation: ReactiveNode


def _derived(
    kind: Any, vm: GraphVM, name: str, fn: Callable[[Any], Any], equals: Equality
) -> Derived:
    invalidation = ReactiveNode("invalidation", vm.owner, f"{name}:invalidate", 0)

    def compute(previous: Any) -> Any:
        read_source(invalidation)
        return fn(previous)

    return Derived(DerivedNode(kind, vm.owner, name, compute, equals), invalidation)


def computed_node(
    vm: GraphVM, name: str, fn: Callable[[], Any], equals: Equality = operator.eq
) -> Derived:
    """A published computed of *vm* (R3.2): announced when it changes, eager once activated."""
    derived = _derived("computed", vm, name, lambda _previous: fn(), equals)
    derived.node.publish = partial(vm.announce, name)
    vm.computeds.append(derived.node)
    return derived


def memo_node(
    vm: GraphVM, fn: Callable[[Any], Any], equals: Equality = operator.eq, name: str = "memo"
) -> Derived:
    """A private memo of *vm* (R3.11): lazy, never announced; *fn* receives the previous value."""
    return _derived("memo", vm, name, fn, equals)


def activate_for_test(vm: GraphVM) -> None:
    """Make *vm*'s computeds eager and baseline them silently (R4.1 at graph level)."""
    for node in vm.computeds:
        node.eager_published = True
        baseline(node)


def read(node: ReactiveNode) -> Any:
    """A tracked read: a source node, or a derived node brought up to date (R5.1, R5.4)."""
    return read_derived(node) if isinstance(node, DerivedNode) else read_source(node)


def peek(node: ReactiveNode) -> Any:
    """An untracked read (R5.5)."""
    return read_derived(node, False) if isinstance(node, DerivedNode) else node.value


def write(node: ReactiveNode, value: Any) -> bool:
    """One write of one source node (R6.1). True when it is accepted."""
    return write_sources([(node, value)])


class StubCommand(Frame):
    """A command predicate frame: one raise when a settle changes a node it read (R6.6 b)."""

    frame_kind: ClassVar[FrameKind] = "command"

    def __init__(
        self,
        owner: NodeOwner,
        predicate: Callable[[], bool],
        on_raise: Callable[[], object] = lambda: None,
    ) -> None:
        super().__init__()
        self.owner = owner
        self._predicate = predicate
        self._on_raise = on_raise

    def can_execute(self) -> bool:
        """Evaluate the predicate as an evaluation frame (R10.2 at graph level)."""
        return run_frame(self, self._predicate, evaluation=True)

    def affected(self) -> QueueEntry:
        # R6.6 b, R10.3: one raise, then the dependency set is cleared. A run that reads nothing
        # drops every edge of the frame.
        run_frame(self, lambda: None, evaluation=True)
        return QueueEntry(
            "raise", self.owner, f"{self.owner.label}:command#{self.index}", self, self._on_raise
        )


class StubEffect(ReactionFrame):
    """An effect frame: its body reads and writes through a frame with evaluation off (R9.2)."""

    def __init__(self, owner: NodeOwner, fn: Callable[[], object]) -> None:
        super().__init__(owner, "effect")
        self._fn = fn

    def body(self) -> None:
        run_frame(self, self._fn, evaluation=False)


class RecordingFrame(Frame):
    """A frame that only records its reads; a settle that affects it queues nothing (R5.1)."""

    frame_kind: ClassVar[FrameKind] = "reaction"

    def __init__(self) -> None:
        super().__init__()
        self.affected_count = 0

    def affected(self) -> None:
        self.affected_count += 1
        return None


def hub_names(hub: MessageHub) -> list[str]:
    """The ``<sender>.<name>`` of each hub property message, in delivery order."""
    names: list[str] = []

    def on_message(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            names.append(f"{message.sender_name}.{message.property_name}")

    hub.messages.subscribe(on_message)
    return names


def record_deliveries(vm: GraphVM) -> list[str]:
    """*vm*'s hub messages and local names in delivery order: ``hub:<vm>.<name>``, ``local:...``."""
    events: list[str] = []

    def on_message(message: object) -> None:
        if isinstance(message, PropertyChangedMessage):
            events.append(f"hub:{message.sender_name}.{message.property_name}")

    vm.message_hub.messages.subscribe(on_message)
    vm.property_changed.subscribe(lambda name: events.append(f"local:{vm.name}.{name}"))
    return events


def pending_derived() -> int:
    """The number of marked derived nodes that wait for a settle (R6.3)."""
    return len(graph._graph.pending_derived)


def queued_entries() -> int:
    """The number of drain entries not delivered yet (R9.3)."""
    return sum(entry is not None for entry in graph._graph.queue[graph._graph.head :])


def thrown_by(fn: Callable[[], object]) -> BaseException | None:
    """Run *fn* and return the exception it raises, or None."""
    try:
        fn()
    except BaseException as error:
        return error
    return None
