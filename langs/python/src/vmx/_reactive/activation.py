"""Activation of registered reactive state (proposal R3.8, R4.1 to R4.6).

Activation turns a view-model's registered computeds into memoized, announced
nodes: each takes a silent baseline (R4.1 step 3). It runs untracked and as one
evaluation frame, so a write or a registration inside it raises
``ReactiveWriteError`` (R4.4, R5.7). It is idempotent, and a view-model whose
disposal started is never activated (R4.3).

The triggers (R4.2) live in the library classes: (a) the first construct, (b) the
first subscription to ``property_changed``, (c) the addition of a child to an
activated container, (d) the cascade of this module, (e) :func:`activate` and
(f) a subscription to a hub helper that names the view-model as the sender
(:func:`activate_sender`).

The cascade (R4.1 step 2) reaches a view-model's registered members in
registration order, then its materialized container children in container order,
then the forwarding decorators that registered on its identity (R3.8). It uses an
explicit stack, so a deep hierarchy does not recurse per level (ADR-0247 D3). A
view-model's baselines run after its cascade: the members' first, then the
children's, then the decorators', then its own (R4.1). The alive reactions of
all of them start after the evaluation frame closed (step 4, R12.5). Then the
development check of the getters is queued (step 5, R19.2). Step 1 (the
shadowing check, R3.12) is TypeScript only.

No lock is held while a baseline runs, except an aggregate's slot lock, which
already wraps its slot factories and constructs. The activation flags are plain
attributes. The baselines run on the drainer (R18.1).
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Sequence
from typing import TYPE_CHECKING, Any, Protocol, TypeVar

from reactivex import Observable
from reactivex.abc import DisposableBase, ObserverBase, SchedulerBase

from vmx._reactive import gate, native
from vmx._reactive.graph import (
    DerivedNode,
    _report_stream_fed,
    as_evaluation,
    assert_writable,
    outside_probe,
    take_baselines,
    untracked,
)

if TYPE_CHECKING:
    from vmx._reactive.reactions import Reaction
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")


class _Container(Protocol):
    """The activation flags of a container (``ComponentVMBase`` has them)."""

    _reactive_activated: bool
    _reactive_disposal_started: bool


class _Level:
    """One view-model being activated: its computeds, its alive reactions and the rest of its
    cascade."""

    __slots__ = ("alive", "cascade", "computeds", "next")

    def __init__(
        self,
        computeds: Sequence[DerivedNode],
        cascade: list[ComponentVMBase],
        alive: list[Reaction],
    ) -> None:
        self.computeds = computeds
        self.cascade = cascade
        self.alive = alive
        self.next = 0


def _begin(target: ComponentVMBase, activated: list[ComponentVMBase]) -> _Level | None:
    """Mark *target* activated and return its level, or None when nothing is left to activate.

    A view-model that is activated already returns only the decorators that
    registered on it since, also when a cascade reaches it (R3.8, R4.3).
    """
    state = target._reactive_state
    identity = target if state is None else state.identity
    if identity._reactive_disposal_started:
        return None
    with gate.lock:
        # Two threads can reach one view-model; one of them activates it (R4.3).
        activated_before = target._reactive_activated
        target._reactive_activated = True
    if activated_before:
        if state is None or not state.pending_decorators:
            return None
        return _Level((), state.take_decorators(), [])
    activated.append(target)
    computeds: tuple[DerivedNode, ...] = ()
    if state is not None:
        computeds = tuple(entry.node for entry in state.computeds)
        # From here a read is memoized, also from the cascade or an earlier baseline (R3.9).
        for node in computeds:
            node.eager_published = True
    cascade: list[ComponentVMBase] = []
    if target is identity:
        cascade.extend(member._ownership_identity for member in target._registered_members())
    cascade.extend(child._ownership_identity for child in target._reactive_children())
    alive: list[Reaction] = []
    if state is not None:
        cascade.extend(state.take_decorators())
        alive = [reaction for reaction in state.reactions if reaction.alive]
    return _Level(computeds, cascade, alive)


def _activate_tree(root: ComponentVMBase) -> tuple[list[ComponentVMBase], list[Reaction]]:
    """Activate *root* and its cascade (R4.1 steps 2 and 3).

    Return the view-models that it activated and the alive reactions to start.
    """
    activated: list[ComponentVMBase] = []
    alive: list[Reaction] = []
    level = _begin(root, activated)
    if level is None:
        return activated, alive
    stack = [level]
    while stack:
        top = stack[-1]
        if top.next < len(top.cascade):
            nested = _begin(top.cascade[top.next], activated)
            top.next += 1
            if nested is not None:
                stack.append(nested)
            continue
        stack.pop()
        # R4.1 step 3: index order, each in its own evaluation frame. A computed that an
        # earlier baseline pulled is not evaluated again; a failing one becomes an error
        # node with no report and no announcement (R16.3).
        take_baselines(top.computeds)
        alive.extend(top.alive)
    return activated, alive


def activate_identity(vm: ComponentVMBase) -> None:
    """Activate the canonical view-model *vm*, or the decorators that registered on it since.

    The internal activation of every trigger. It runs untracked as one
    evaluation frame (R4.1, R5.7), it is never refused inside a frame, and a
    failing baseline is an error node, so a getter that reads ``children`` may
    activate the children it materializes (R4.2 c).
    """
    if vm._reactive_activated:
        state = vm._reactive_state
        if state is None or not state.pending_decorators:
            return
    elif vm._reactive_disposal_started:
        return

    def run() -> None:
        activated, alive = as_evaluation(lambda: _activate_tree(vm))
        for reaction in alive:
            reaction.start()
        if activated:
            from vmx._reactive.diagnostics import note_activation

            for target in activated:
                note_activation(target)

    outside_probe(lambda: untracked(run))


def activate(vm: ComponentVMBase) -> None:
    """Trigger (e): activate *vm*, or for a forwarding decorator its identity (R4.2 e, R3.8).

    Idempotent, and a no-op once the disposal of *vm* started (R4.3). While
    native tracking is on, it raises ``ReactiveWriteError`` inside an evaluation
    frame (R5.7); the internal activation of the other triggers is not refused.
    """
    if native.active:
        assert_writable("activate()")
    activate_identity(vm._ownership_identity)


def activate_sender(identity: object) -> None:
    """Trigger (f): activate the view-model that a hub helper names as the sender (R4.2 f).

    *identity* is the canonical sender (``canonical_sender``). A sender that is
    no VMx view-model activates nothing: its type decides, because a mock
    synthesizes every attribute. As trigger (b), it is not refused inside a frame.

    The subscription needs only the identity of the sender, so an activation
    never fails it. A view-model whose base initializer has not run is left to a
    later trigger. A failure, which only a partly built container causes, goes to
    the stream-fed route.
    """
    from vmx.components.base import ComponentVMBase

    if not issubclass(type(identity), ComponentVMBase) or "_status" not in vars(identity):
        return
    vm: Any = identity
    try:
        activate_identity(vm)
    except Exception as error:
        _report_stream_fed(error, "The activation of the sender of a hub helper failed")


class ActivatingObservable(Observable[T]):
    """The stream of a hub helper: each subscription first activates the sender (R4.2 f).

    The activation of a direct ``subscribe()`` runs before the subscription
    enters reactivex. Under ``reactivex.defer`` it would run inside the
    current-thread trampoline, which queues the work of a baseline that reads a
    cold observable itself, so such a baseline would take a wrong value. A
    subscription through an operator enters reactivex first, so it keeps that
    limit, as trigger (b) does.
    """

    def __init__(self, identity: object, source: Observable[T]) -> None:
        super().__init__()
        self._identity = identity
        self._source = source

    def subscribe(
        self,
        on_next: ObserverBase[T] | Callable[[T], None] | None = None,
        on_error: Callable[[Exception], None] | None = None,
        on_completed: Callable[[], None] | None = None,
        *,
        scheduler: SchedulerBase | None = None,
    ) -> DisposableBase:
        activate_sender(self._identity)
        subscribe: Any = self._source.subscribe
        subscription: DisposableBase = subscribe(
            on_next, on_error, on_completed, scheduler=scheduler
        )
        return subscription


def activate_attached(container: _Container, children: Iterable[ComponentVMBase]) -> None:
    """Trigger (c): activate *children*, which *container* committed, when it is activated.

    The container calls it after the attach committed, with no container lock
    held, also when the attach's publication failed.
    """
    if not container._reactive_activated or container._reactive_disposal_started:
        return
    for child in children:
        activate_identity(child._ownership_identity)


def baseline_late(nodes: Sequence[DerivedNode]) -> None:
    """R4.3: computeds registered on an activated view-model take their silent baselines at once."""

    for node in nodes:
        node.eager_published = True
    untracked(lambda: as_evaluation(lambda: take_baselines(nodes)))
