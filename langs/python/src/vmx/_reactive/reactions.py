"""Construct-scoped reactions and the graph release (proposal phase 6: R12, R13, R16.5, R17).

The bodies of ``_effect``, ``_reaction`` and ``_while_constructed`` of
``ComponentVMBase``, the three reaction kinds, and the steps that the construct,
destruct and dispose sequences of the component base call. A constructed-kind
reaction is active from step 5 of the construct (R13.1) until the destruct
pauses it (R13.2); an alive one from the activation until the disposal starts
(R12.5).

The reactions of a view-model live in its record (``VMState.reactions``), in
index order. The reaction scope and the pause are flags of the view-model
(``_reaction_scope_open``, ``_reactions_paused``), which the sequences keep.

A registration installs a reaction only while native tracking is on, as in the
other flavors (proposal §7.1): an effect reads native nodes.

No lock is held while user code runs. The runs happen on the holder of the drain;
a stop runs its teardown on the thread that stops, so the two exchange a cleanup
under ``gate.lock`` (R18.3).
"""

from __future__ import annotations

import inspect
import operator
import threading
from abc import abstractmethod
from collections.abc import Callable
from typing import TYPE_CHECKING, Any, Literal, TypeVar

from vmx._reactive import gate, native
from vmx._reactive.graph import (
    Equality,
    ReactionFrame,
    _report_stream_fed,
    assert_writable,
    compare_values,
    enqueue_and_drain,
    forget_frame,
    release_consumer,
    release_node,
    run_as_drain_entry,
    run_frame,
    untracked,
)
from vmx._reactive.registration import _ComputedEntry, _disposal_started, state_of

if TYPE_CHECKING:
    from vmx._reactive.registration import VMState
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")

Cleanup = Callable[[], object]
#: The handle that removes a reaction (R12.10, §4.4).
Handle = Callable[[], None]
#: How long a reaction stays registered (R12.10): until the disposal, until the construct that
#: registered it ends, or until the run of another reaction that registered it ends.
Scope = Literal["instance", "construct", "run"]

_UNSET: Any = object()


class _Runs(threading.local):
    """The reactions whose start or run is in progress on this thread, innermost last (R12.10)."""

    def __init__(self) -> None:
        self.stack: list[Reaction] = []


_runs = _Runs()


class Reaction(ReactionFrame):
    """A reaction of a view-model: its start, its runs, its stop and its removal (R12)."""

    def __init__(self, owner: VMState, kind: str, alive: bool = False) -> None:
        super().__init__(owner, kind)
        self.state = owner
        #: Active in every status until the disposal starts (R12.5).
        self.alive = alive
        self.started = False
        self.removed = False
        self.scope: Scope = "instance"
        #: The reaction whose run registered this one (scope ``run``).
        self.parent: Reaction | None = None
        #: The reactions that the current run registered.
        self.children: list[Reaction] = []

    # ── Runs (R9.2) ──────────────────────────────────────────────────────────

    @property
    def active(self) -> bool:
        """Started, not removed, and the disposal did not start (R13.3 step 1)."""
        identity = self.state.identity
        return self.started and not self.removed and not identity._reactive_disposal_started

    @property
    def paused(self) -> bool:
        """Between R13.2 steps 2 and 3, a change marks the reaction and runs nothing."""
        return not self.alive and self.state.identity._reactions_paused

    def process(self) -> None:
        """One run: dropped when inactive or paused, skipped when no longer dirty (R9.2)."""
        if not self.dirty or not self.active or self.paused:
            return
        # R12.10: what the previous run registered ends before the next run.
        self.remove_children()
        self._perform(self.body)

    def start(self) -> None:
        """Start as one drain entry (R12.9). An error of the first run propagates (R12.12)."""
        if self.started or self.removed:
            return
        run_as_drain_entry(self.state, self._start_now)

    def _start_now(self) -> None:
        with gate.lock:
            # A disposal on another thread began while this start waited for the drain.
            if self.started or self.removed or self.state.identity._reactive_disposal_started:
                return
            self.started = True
        self._perform(self.first_run)

    def _perform(self, run: Callable[[], None]) -> None:
        _runs.stack.append(self)
        try:
            super()._perform(run)
        finally:
            _runs.stack.pop()

    @abstractmethod
    def first_run(self) -> None:
        """The user code of a start."""

    # ── Stop and removal (R12.4, R12.8, R12.10) ──────────────────────────────

    def stop(self) -> None:
        """Run the teardown once and forget the dependencies; the reaction can start again."""
        with gate.lock:
            if not self.started:
                return
            self.started = False
            self.dirty = False
            self.generation += 1
        self.remove_children()
        untracked(self.tear_down)
        release_consumer(self)

    @abstractmethod
    def tear_down(self) -> None:
        """The cleanup or the resource release of the last run. It raises nothing (R12.8)."""

    def remove(self) -> None:
        """Remove the reaction for good (R12.10). Idempotent."""
        if self.removed:
            return
        self.removed = True
        self.release()
        if self.parent is not None and self in self.parent.children:
            self.parent.children.remove(self)
        self.parent = None
        with gate.lock:
            if self in self.state.reactions:
                self.state.reactions.remove(self)

    def remove_children(self) -> None:
        """Remove what the current run registered, last in first out (R12.7, R12.10)."""
        children, self.children = self.children, []
        for child in reversed(children):
            child.remove()

    def release(self) -> None:
        """Stop, release the edges and drop the user's functions (R17.1)."""
        self.removed = True
        self.stop()
        forget_frame(self)
        self.drop_functions()

    @abstractmethod
    def drop_functions(self) -> None: ...


def _swallow(cleanup: Cleanup) -> None:
    """R12.8: a failing cleanup is isolated, as the resources of ``_own`` are (spec/02 §2.3)."""
    try:
        cleanup()
    except BaseException:
        pass


def _refuse_awaitable(result: object, what: str) -> None:
    """R12.3 for Python: a coroutine runs nothing until it is awaited, so it is refused."""
    if not inspect.isawaitable(result):
        return
    if inspect.iscoroutine(result):
        result.close()
    raise RuntimeError(f"{what} returned an awaitable; it must be a synchronous function")


class EffectReaction(Reaction):
    """``_effect(fn)`` (R12.3): *fn* runs in the frame, the one frame that may write."""

    def __init__(self, owner: VMState, fn: Callable[[], object]) -> None:
        super().__init__(owner, "effect")
        self._fn: Callable[[], object] | None = fn
        self._cleanup: Cleanup | None = None

    def first_run(self) -> None:
        fn = self._fn
        if fn is None:
            return
        run = self.generation
        result = run_frame(self, fn, evaluation=False)
        _refuse_awaitable(result, "an effect function")
        cleanup = result if callable(result) else None
        with gate.lock:
            current = self.generation == run
            if current:
                self._cleanup = cleanup
        if not current and cleanup is not None:
            # The run stopped or removed its own reaction, so its cleanup runs at once.
            untracked(lambda: _swallow(cleanup))

    def body(self) -> None:
        run = self.generation
        untracked(self.tear_down)
        if self.generation != run:
            return
        try:
            self.first_run()
        except Exception as error:
            # R16.5: the effect stays active with the reads it made.
            _report_stream_fed(error, "%s raised", self.key)

    def tear_down(self) -> None:
        with gate.lock:
            cleanup, self._cleanup = self._cleanup, None
        if cleanup is not None:
            _swallow(cleanup)

    def drop_functions(self) -> None:
        self._fn = None


class ValueReaction(Reaction):
    """``_reaction(select, handler, ...)`` (R12.4, R12.5)."""

    def __init__(
        self,
        owner: VMState,
        select: Callable[[], Any],
        handler: Callable[[Any, Any], object],
        equals: Equality,
        immediate: bool,
        alive: bool,
    ) -> None:
        super().__init__(owner, "alive-reaction" if alive else "reaction", alive)
        self._select: Callable[[], Any] | None = select
        self._handler: Callable[[Any, Any], object] | None = handler
        self._equals = equals
        # An alive reaction has no immediate run (R12.5).
        self._immediate = immediate and not alive
        #: The value that the next one is compared with; unset while stopped (R12.4).
        self._reference: Any = _UNSET
        #: The last delivered value, kept across a stop for ``previous``.
        self._delivered: Any = _UNSET

    def first_run(self) -> None:
        try:
            value = self._evaluate()
        except Exception as error:
            # The first run that succeeds makes the start's delivery (R12.4, R16.5).
            _report_stream_fed(error, "the select of %s raised", self.key)
            return
        self._start_with(value)

    def body(self) -> None:
        try:
            value = self._evaluate()
            reference = self._reference
            if reference is _UNSET:
                self._start_with(value)
                return
            if compare_values(self._equals, reference, value):
                return
            # Before the handler runs, so a failing handler does not loop (R16.5).
            self._reference = self._delivered = value
            self._call(value, reference)
        except Exception as error:
            _report_stream_fed(error, "%s raised", self.key)

    def _evaluate(self) -> Any:
        assert self._select is not None
        return run_frame(self, self._select, evaluation=True)

    def _start_with(self, value: Any) -> None:
        self._reference = value
        if self._immediate:
            previous = value if self._delivered is _UNSET else self._delivered
            self._delivered = value
            self._call(value, previous)

    def _call(self, value: Any, previous: Any) -> None:
        handler = self._handler
        if handler is not None:
            _refuse_awaitable(untracked(lambda: handler(value, previous)), "a reaction handler")

    def tear_down(self) -> None:
        self._reference = _UNSET

    def drop_functions(self) -> None:
        self._select = self._handler = None
        self._delivered = _UNSET


class SetupReaction(Reaction):
    """``_while_constructed(setup)`` (R12.6): *setup* runs untracked, once per start."""

    def __init__(self, owner: VMState, setup: Callable[[], Any]) -> None:
        super().__init__(owner, "whileConstructed")
        self._setup: Callable[[], Any] | None = setup
        self._resource: Any = None

    def first_run(self) -> None:
        setup = self._setup
        if setup is None:
            return
        run = self.generation
        resource = setup()
        with gate.lock:
            current = self.generation == run
            if current:
                self._resource = resource
        if not current:
            self._release_resource(resource)

    def body(self) -> None:
        """A setup records no dependency, so it never runs again before its stop."""

    def tear_down(self) -> None:
        with gate.lock:
            resource, self._resource = self._resource, None
        self._release_resource(resource)

    def _release_resource(self, resource: Any) -> None:
        if resource is not None:
            _swallow(resource if callable(resource) else lambda: resource.dispose())

    def drop_functions(self) -> None:
        self._setup = None


# ── Registration (R12.2, R12.10, §4.4) ───────────────────────────────────────


def _inert() -> None:
    """The handle of a registration that installed nothing (R12.2)."""


def register(vm: ComponentVMBase, what: str, make: Callable[[VMState], Reaction]) -> Handle:
    """Register the reaction that *make* builds on the ownership identity of *vm* (R3.8).

    It starts at once while its window is open (R12.2), and an error of that
    start reaches the caller; the reaction stays registered (R12.12).
    """
    assert_writable(what)
    identity = vm._ownership_identity
    if not native.active or _disposal_started(identity):
        return _inert

    def install() -> Handle:
        state = state_of(identity)
        reaction = make(state)
        state.reactions.append(reaction)
        running = _runs.stack[-1] if _runs.stack else None
        if running is not None and running.state is state and running.started:
            reaction.scope = "run"
            reaction.parent = running
            running.children.append(reaction)
        elif not reaction.alive and identity._is_constructing():
            reaction.scope = "construct"
        if identity._reactive_activated if reaction.alive else identity._reaction_scope_open:
            reaction.start()
        return _handle(reaction)

    return untracked(install)


def _handle(reaction: Reaction) -> Handle:
    def remove() -> None:
        assert_writable("A reaction handle")
        untracked(reaction.remove)

    return remove


def effect(vm: ComponentVMBase, fn: Callable[[], object]) -> Handle:
    return register(vm, "_effect()", lambda state: EffectReaction(state, fn))


def reaction(
    vm: ComponentVMBase,
    select: Callable[[], T],
    handler: Callable[[T, T], object],
    equals: Callable[[T, T], bool] | None,
    immediate: bool,
    alive: bool,
) -> Handle:
    equality: Equality = equals or operator.eq
    return register(
        vm,
        "_reaction()",
        lambda state: ValueReaction(state, select, handler, equality, immediate, alive),
    )


def while_constructed(vm: ComponentVMBase, setup: Callable[[], Any]) -> Handle:
    return register(vm, "_while_constructed()", lambda state: SetupReaction(state, setup))


# ── The steps of the sequences (R13) ─────────────────────────────────────────


def _reactions(vm: ComponentVMBase) -> list[Reaction]:
    state = vm._reactive_state
    return [] if state is None else list(state.reactions)


def start_constructed(vm: ComponentVMBase) -> None:
    """R13.1 step 5: start the constructed-kind reactions in index order, each a drain entry."""
    for reaction in _reactions(vm):
        if not reaction.alive:
            reaction.start()


def stop_constructed(vm: ComponentVMBase) -> None:
    """R13.2 step 3: stop them, last in first out (R12.7)."""
    for reaction in reversed(_reactions(vm)):
        if not reaction.alive:
            reaction.stop()


def resume(vm: ComponentVMBase) -> None:
    """R13.2 after a rollback: start the stopped reactions again; a failure is logged.

    A reaction that a failed Destructing publication left running gets the runs
    that the pause held back.
    """
    waiting = [r.run_entry() for r in _reactions(vm) if r.started and r.dirty and not r.alive]
    if waiting:
        _isolated(lambda: enqueue_and_drain(waiting), vm)
    for reaction in _reactions(vm):
        if not reaction.alive:
            _isolated(reaction.start, vm)


def _isolated(run: Callable[[], None], vm: ComponentVMBase) -> None:
    try:
        run()
    except Exception as error:
        _report_stream_fed(error, "a reaction of %s failed after a rollback", vm.name)


def remove_construct_scoped(vm: ComponentVMBase) -> None:
    """R12.10, R13.2 step 6: Destructed ends the construct that registered them."""
    for reaction in reversed(_reactions(vm)):
        if reaction.scope == "construct":
            reaction.remove()


def has_started(vm: ComponentVMBase) -> bool:
    return any(reaction.started for reaction in _reactions(vm))


def tear_down(vm: ComponentVMBase) -> None:
    """R13.3 step 2: stop every started reaction, alive ones too, last in first out."""
    for reaction in reversed(_reactions(vm)):
        reaction.stop()


# ── The graph release (R17.1) ────────────────────────────────────────────────


def release_graph(vm: ComponentVMBase) -> None:
    """R13.3 step 7: release every edge to and from the nodes and frames of *vm*.

    The nodes keep their last values, and later reads record nothing (R5.6). A
    view-model that depended on them keeps its own values. The native and the
    announcement nodes refer to *vm* weakly; the tables are dropped and the
    edges end at the next run of their readers, so a commit that settles later
    still reaches them. The decorators that follow *vm* are released too (R3.8).
    """
    state = vm._reactive_state
    if state is None:
        return
    for reaction in reversed(list(state.reactions)):
        reaction.release()
    state.reactions.clear()
    for frame in [ref() for ref in state.command_frames]:
        if frame is not None:
            forget_frame(frame)
    state.command_frames = []
    for entry in state.entries.values():
        release_node(entry.node)
        if isinstance(entry, _ComputedEntry):
            release_node(entry.invalidation)
    for node in list(state.private_nodes):
        release_node(node)
    native.drop_table(vm)
    native.drop_announcements(vm)
    for ref in state.decorators:
        decorator = ref()
        if decorator is not None:
            release_graph(decorator)
