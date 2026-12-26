"""Tracked command predicates and the create-and-own helpers (phase 4, R10).

A predicate runs in its command's frame and raises the command once per settle
that changes a node it read (R10.2, R10.3). A frame that calls ``can_execute()``
or ``blocked_reason()`` follows the raises of the command (R10.7). The helpers
create and own a command (R10.1, R10.9). The combinators are in
``test_command_combinators.py`` and the library commands in
``test_library_commands.py``. Ports ``commands.test.ts``, the command cases of
``fix-r1.test.ts`` and ``fix-r2.test.ts``, and K1 to K3 of
``attack-r1-commands.test.ts`` of the prototype.
"""

from __future__ import annotations

import asyncio
import gc
import logging
import weakref
from collections.abc import Callable
from typing import Any

import pytest
from reactivex.subject import Subject

from tests.unit.reactive.command_support import (
    Gate,
    Raises,
    dependencies,
    edges,
    frame_of,
    tracking_of,
)
from tests.unit.reactive.native_support import Probe, probe
from tests.unit.reactive.support import GraphVM, StubEffect, thrown_by
from tests.unit.reactive.vm_support import hub_names, node_of, services, state_of
from vmx._reactive.activation import activate
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.errors import ReactiveCycleError, ReactiveOverflowError, ReactiveWriteError
from vmx._reactive.graph import DRAIN_LIMIT, _graph
from vmx._reactive.registration import StateWriter
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.composite_command import CompositeCommand
from vmx.commands.confirmation_decorator_command import ConfirmationDecoratorCommand
from vmx.commands.decorator_command import DecoratorCommand
from vmx.commands.protocols import Command
from vmx.commands.relay_command import RelayCommand, RelayCommandOf
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking", "tracked_predicates")


class Editor(ComponentVM):
    """The prototype's ``Editor``: registered state and one helper command of each kind."""

    text: str
    locked: bool
    note: str

    def __init__(self, hub: MessageHub | None = None, name: str = "editor") -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(text="", locked=False, note="")
        self.external: Subject[object] = Subject()
        self.predicate_calls = 0
        self.save = self._relay_command(lambda: None, self._can_save)
        self.pick: RelayCommandOf[str] = self._relay_command_of(
            lambda _choice: None,
            lambda choice: bool(self.text) if choice == "a" else not self.locked,
        )
        self.raising = self._relay_command(lambda: None, self._can_run_raising)
        self.triggered = self._relay_command(lambda: None, triggers=(self.external,))
        self.started = asyncio.Event()
        self.run = self._async_relay_command(
            self._wait_for_ever, lambda: not self.locked, throw_on_cancel=True
        )

    def _can_save(self) -> bool:
        self.predicate_calls += 1
        return bool(self.text) and not self.locked

    def _can_run_raising(self) -> bool:
        if self.locked:
            raise ValueError("locked")
        return self.text == "go"

    async def _wait_for_ever(self) -> None:
        self.started.set()
        await asyncio.Event().wait()


# ── Tracked predicates (R10.2 to R10.4) ──────────────────────────────────────


def _with_helper(editor: Editor, predicate: Callable[[], bool]) -> RelayCommand:
    return editor._relay_command(lambda: None, predicate)


def _with_builder(_editor: Editor, predicate: Callable[[], bool]) -> RelayCommand:
    return RelayCommand.builder().predicate(predicate).build()


def _with_constructor(_editor: Editor, predicate: Callable[[], bool]) -> RelayCommand:
    return RelayCommand(None, predicate, [])


@pytest.mark.parametrize("make", [_with_helper, _with_builder, _with_constructor])
def test_a_change_of_a_read_node_raises_once_and_evaluates_nothing(
    make: Callable[[Editor, Callable[[], bool]], RelayCommand],
) -> None:
    """R10.2, R10.3: one raise per settle; the library never calls the predicate."""
    editor = Editor()
    calls = 0

    def predicate() -> bool:
        nonlocal calls
        calls += 1
        return bool(editor.text) and not editor.locked

    command = make(editor, predicate)
    raises = Raises(command)
    assert command.can_execute() is False
    editor.set(text="x", locked=True)
    assert (raises.count, calls) == (1, 1)
    # The set was cleared at the raise: no new evaluation, no further raise.
    editor.set(locked=False)
    assert raises.count == 1
    assert command.can_execute() is True
    editor.set(note="unread")
    assert raises.count == 1
    editor.set(text="xy")
    assert raises.count == 2


def test_a_change_that_changes_back_raises_nothing() -> None:
    """R7.1, R7.2, R10.3."""
    editor = Editor()
    editor.set(text="x")
    assert editor.save.can_execute() is True
    raises = Raises(editor.save)
    with editor._change():
        editor.set(locked=True)
        editor.set(locked=False)
    assert raises.count == 0
    with editor._change():
        editor.set(locked=True)
        editor.set(text="y")
    assert raises.count == 1


def test_a_raising_predicate_reads_false_and_keeps_the_reads_it_made() -> None:
    """R10.4, R16.4."""
    editor = Editor()
    editor.set(locked=True)
    assert editor.raising.can_execute() is False
    raises = Raises(editor.raising)
    editor.set(text="go")
    assert raises.count == 0, "text was not read before the raise"
    editor.set(locked=False)
    assert raises.count == 1
    assert editor.raising.can_execute() is True


def test_a_parameterized_command_tracks_the_union_of_its_reads_since_its_last_raise() -> None:
    """R10.2, R10.3."""
    editor = Editor()
    raises = Raises(editor.pick)
    for change in ({"locked": True}, {"text": "z"}):
        assert editor.pick.can_execute("a") is False
        editor.pick.can_execute("b")
        assert dependencies(editor.pick) == 2
        editor.set(**change)
        assert raises.take() == 1
        assert dependencies(editor.pick) == 0, "the set was cleared at the raise"
        editor.set(locked=False, text="")
        assert raises.take() == 0


def test_the_union_over_many_rows_keeps_one_entry_per_row() -> None:
    """R10.2 (K3): the union is a set, so a second pass adds nothing."""
    rows = [Gate(name=f"row{index}") for index in range(200)]
    command: RelayCommandOf[Gate] = (
        RelayCommandOf[Gate].builder().predicate(lambda row: row.open).build()
    )
    for _pass in range(2):
        for row in rows:
            assert command.can_execute(row)
    assert dependencies(command) == len(rows)
    raises = Raises(command)
    rows[7].set(open=False)
    assert raises.count == 1
    assert [edges(row, "open") for row in rows] == [0] * len(rows)


def test_the_check_inside_execute_runs_in_the_frame() -> None:
    """R10.2: the admission check of ``execute()`` arms the set."""
    gate = Gate()
    ran: list[str] = []
    command = (
        RelayCommand.builder().predicate(lambda: gate.open).task(lambda: ran.append("x")).build()
    )
    raises = Raises(command)
    command.execute()
    assert ran == ["x"]
    gate.set(open=False)
    assert raises.count == 1


def test_a_reason_function_is_tracked_with_its_predicate() -> None:
    """R10.2 for the reason function (ADR-0330): one frame, one raise for a reason input."""
    gate = Gate()
    reason = Gate(name="reason")

    def closed() -> str | None:
        return None if reason.open else "closed"

    async def task() -> None: ...

    commands: list[Any] = [
        RelayCommand.builder().predicate(lambda: gate.open).blocked_reason(closed).build(),
        RelayCommandOf[object].builder().blocked_reason(lambda _parameter: closed()).build(),
        AsyncRelayCommand.builder().task(task).blocked_reason(closed).build(),
    ]
    counters = [Raises(command) for command in commands]
    assert [command.can_execute(None) for command in commands] == [True] * 3
    assert dependencies(commands[0]) == 2
    reason.set(open=False)
    assert [counter.count for counter in counters] == [1, 1, 1]
    assert [command.can_execute(None) for command in commands] == [False] * 3
    assert commands[0].blocked_reason() == "closed"


def test_a_predicate_that_writes_reads_false_and_applies_nothing() -> None:
    """R10.2, R16.7."""
    editor = Editor()

    def predicate() -> bool:
        editor.set(text="written")
        return True

    command = RelayCommand.builder().predicate(predicate).build()
    assert command.can_execute() is False
    assert editor.text == ""


def test_a_predicate_that_closes_a_cycle_reads_false_and_the_computed_fails() -> None:
    """R10.4, R16.8: a predicate cannot hide a cycle, and it raises when the cycle opens."""
    hub = MessageHub()
    gate = Gate(hub, open=False)
    holder: list[Probe] = []
    command = RelayCommand.builder().predicate(lambda: gate.open or bool(holder[0].value)).build()
    holder.append(Probe(hub, command.can_execute))
    activate(holder[0])
    assert isinstance(thrown_by(lambda: holder[0].value), ReactiveCycleError)
    assert command.can_execute() is False
    raises = Raises(command)
    gate.set(open=True)
    assert raises.count == 1
    assert holder[0].value is True


# ── The raise node (R10.7, R15.2) ────────────────────────────────────────────


def test_a_computed_that_calls_can_execute_depends_on_the_same_nodes() -> None:
    """R10.2, R10.7: the write's own settle announces the computed, before the raise (R6.6)."""

    class Toolbar(ComponentVM):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(name="toolbar", **services(hub))
            self.editor = self._own_member(Editor(hub))
            self._computed("save_visible")

        @property
        def save_visible(self) -> bool:
            return self.editor.save.can_execute()

    hub = MessageHub()
    toolbar = Toolbar(hub)
    activate(toolbar)
    log: list[str] = []
    toolbar.property_changed.subscribe(log.append)
    raises = Raises(toolbar.editor.save, lambda: log.append("raise"))
    toolbar.editor.set(text="a")
    assert log == ["save_visible", "raise"]
    assert toolbar.save_visible is True
    assert raises.count == 1


def test_a_computed_over_a_built_in_command_of_another_view_model_follows_its_raises() -> None:
    """R10.7, R10.10."""
    hub = MessageHub()
    rows: CompositeVM[ComponentVM] = CompositeVM(name="list", **services(hub))
    row = ComponentVM(name="row", **services(hub))
    rows.add(row)
    picker = probe(hub, lambda: row.select_command.can_execute(), "picker")
    assert picker.value is False
    names = hub_names(hub)
    rows.construct()
    assert names.count("picker.value") == 1
    assert picker.value is True


def test_a_computed_over_a_command_follows_trigger_and_imperative_raises() -> None:
    """R10.6, R10.7: inputs outside the graph."""
    hub = MessageHub()
    ready = False
    trigger: Subject[object] = Subject()
    vm = ComponentVM(name="vm", **services(hub))
    save = vm._relay_command(lambda: None, lambda: ready, triggers=[trigger])
    toolbar = probe(hub, save.can_execute, "toolbar")
    names = hub_names(hub)
    ready = True
    save.raise_can_execute_changed()
    assert (names, toolbar.value) == (["toolbar.value"], True)
    ready = False
    trigger.on_next(None)
    assert (names, toolbar.value) == (["toolbar.value"] * 2, False)


def test_a_raise_commits_before_delivery_so_a_listener_that_subscribed_first_reads_fresh() -> None:
    """R10.7, R15.1, R15.2."""
    hub = MessageHub()
    ready = False
    save = RelayCommand.builder().predicate(lambda: ready).build()
    toolbar = Probe(hub, save.can_execute, "toolbar")
    seen: list[bool] = []
    Raises(save, lambda: seen.append(toolbar.value))
    activate(toolbar)
    ready = True
    save.raise_can_execute_changed()
    assert seen == [True]


def test_a_computed_over_blocked_reason_follows_the_command() -> None:
    """R10.7 for ``blocked_reason()`` (ADR-0330 §2 rule 6): its reads and its raises."""
    hub = MessageHub()
    gate = Gate(hub)
    outside: str | None = None

    async def task() -> None: ...

    def reason() -> str | None:
        return outside if gate.open else "closed"

    commands: list[Any] = [
        RelayCommand.builder().blocked_reason(reason).build(),
        RelayCommandOf[object].builder().blocked_reason(lambda _parameter: reason()).build(),
        AsyncRelayCommand.builder().task(task).blocked_reason(reason).build(),
    ]
    for command in commands:
        outside = None
        shown = probe(hub, lambda command=command: command.blocked_reason(None), "shown")  # type: ignore[misc]
        assert shown.value is None
        outside = "busy"
        command.raise_can_execute_changed()
        assert shown.value == "busy"
        gate.set(open=False)
        assert shown.value == "closed"
        gate.set(open=True)
        command.dispose()
        assert shown.value is None, "the final notification reaches it"


def test_a_raise_inside_a_computed_delivers_and_commits_nothing(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.7: the computed does not evaluate itself again; the error is logged."""
    hub = MessageHub()
    command = RelayCommand.builder().build()
    raises = Raises(command)

    def read() -> bool:
        allowed = command.can_execute()
        command.raise_can_execute_changed()
        return allowed

    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        reader = probe(hub, read)
    assert (reader.value, reader.evaluations, raises.count) == (True, 1, 1)
    errors = [record.exc_info[1] for record in caplog.records if record.exc_info]
    assert [type(error) for error in errors] == [ReactiveWriteError]


def test_a_predicate_that_delegates_to_another_command_follows_its_raises() -> None:
    """R10.7."""
    ready = False
    inner = RelayCommand.builder().predicate(lambda: ready).build()
    outer = RelayCommand.builder().predicate(inner.can_execute).build()
    raises = Raises(outer)
    assert outer.can_execute() is False
    ready = True
    inner.raise_can_execute_changed()
    assert raises.count == 1
    assert outer.can_execute() is True


# ── AsyncRelayCommand (R10.2, R10.5) ─────────────────────────────────────────


async def test_an_async_command_tracks_at_admission_and_re_arms_after_its_completion() -> None:
    """R10.2, R10.5 (K2): ``is_executing`` is not in the dependency set."""
    gate = Gate()
    release = asyncio.Event()

    async def task() -> None:
        await release.wait()

    job = ComponentVM(name="job", **services())
    start = job._async_relay_command(task, lambda: gate.open)
    raises = Raises(start, start.can_execute)
    running = asyncio.create_task(start.execute_async())
    await asyncio.sleep(0)
    assert start.is_executing
    assert raises.take() == 1, "the start"
    assert dependencies(start) == 1, "armed by the admission alone"
    # In flight the view asks again, and the command answers without its predicate.
    gate.set(open=False)
    assert raises.take() == 1
    release.set()
    await running
    assert raises.take() == 1, "the completion"
    assert dependencies(start) == 1
    gate.set(open=True)
    assert raises.take() == 1
    assert start.can_execute() is True


async def test_a_computed_over_an_async_commands_can_execute_follows_its_run() -> None:
    """R10.5, R10.7."""
    hub = MessageHub()
    release = asyncio.Event()

    async def task() -> None:
        await release.wait()

    command = AsyncRelayCommand.builder().task(task).build()
    reader = probe(hub, command.can_execute)
    running = asyncio.create_task(command.execute_async())
    await asyncio.sleep(0)
    assert reader.value is False
    release.set()
    await running
    assert reader.value is True


# ── The helpers (R10.1, R10.6, R10.9) ────────────────────────────────────────


def test_disposing_the_view_model_disposes_its_helper_commands() -> None:
    """R10.1, R10.9."""
    editor = Editor()
    editor.set(text="x")
    ran: list[str] = []
    task = editor._relay_command(lambda: ran.append("ran"))
    assert editor.save.can_execute() is True
    editor.dispose()
    commands: list[Command] = [editor.save, editor.triggered, editor.run, task]
    assert [command.can_execute() for command in commands] == [False] * 4
    assert editor.pick.can_execute("b") is False
    task.execute()
    assert ran == []


async def test_the_helpers_pass_triggers_and_throw_on_cancel_through() -> None:
    """R10.1."""
    editor = Editor()
    raises = Raises(editor.triggered)
    editor.external.on_next(None)
    assert raises.count == 1
    running = asyncio.create_task(editor.run.execute_async())
    await editor.started.wait()
    editor.run.cancel()
    with pytest.raises(asyncio.CancelledError):
        await running
    assert editor.run.is_executing is False


def _relay(vm: ComponentVM) -> object:
    return vm._relay_command(lambda: None)


def _relay_of(vm: ComponentVM) -> object:
    return vm._relay_command_of(lambda _value: None)


def _async_relay(vm: ComponentVM) -> object:
    async def task() -> None: ...

    return vm._async_relay_command(task)


@pytest.mark.parametrize("create", [_relay, _relay_of, _async_relay])
def test_a_helper_inside_a_computed_raises_and_builds_nothing(
    create: Callable[[ComponentVM], object],
) -> None:
    """R3.3, R5.7, R16.7."""
    vm = ComponentVM(name="vm", **services())
    reader = probe(MessageHub(), lambda: create(vm))
    assert isinstance(thrown_by(lambda: reader.value), ReactiveWriteError)
    assert vm._owned_resources == []


def test_a_helper_of_a_disposed_view_model_returns_a_disposed_command() -> None:
    """R3.4, R10.1."""
    vm = ComponentVM(name="vm", **services())
    vm.dispose()
    assert vm._relay_command(lambda: None).can_execute() is False


@pytest.mark.parametrize("decorator_first", [True, False])
def test_a_forwarding_decorators_helper_commands_belong_to_the_wrapped_view_model(
    decorator_first: bool,
) -> None:
    """R3.8, R10.1, R10.9."""
    inner = ComponentVMOf(name="inner", model="m", **services())
    face = ForwardingComponentVM(inner)
    save = face._relay_command(lambda: None)
    assert save.can_execute() is True
    assert frame_of(save).owner is state_of(inner)
    (face if decorator_first else inner).dispose()
    assert save.can_execute() is False


def test_a_task_is_no_change_scope() -> None:
    """R10.6: its writes settle as they happen."""

    class Adder(ComponentVM):
        a: int
        b: int

        def __init__(self, hub: MessageHub) -> None:
            super().__init__(name="adder", **services(hub))
            self.set: StateWriter = self._observable(a=0, b=0)
            self._computed("total")
            self.add = self._relay_command(self._add)

        @property
        def total(self) -> int:
            return self.a + self.b

        def _add(self) -> None:
            self.set(a=self.a + 1)
            self.set(b=self.b + 1)

    hub = MessageHub()
    adder = Adder(hub)
    activate(adder)
    names = hub_names(hub)
    adder.add.execute()
    assert names == ["adder.a", "adder.total", "adder.b", "adder.total"]


def test_a_helper_commands_frame_is_listed_on_its_owner() -> None:
    """R10.9, R17.1: the graph release of the owner finds it; a dropped frame leaves the list."""
    vm = ComponentVM(name="vm", **services())
    save = vm._relay_command(lambda: None, lambda: True)
    frames = state_of(vm).command_frames
    assert [ref() for ref in frames] == [frame_of(save)]
    vm._owned_resources.clear()
    del save
    gc.collect()
    other = vm._relay_command(lambda: None)
    assert [ref() for ref in state_of(vm).command_frames] == [frame_of(other)]


# ── Disposal and retention (R10.9, R17.2) ────────────────────────────────────


def test_a_disposed_command_keeps_no_edge_and_raises_nothing() -> None:
    """R10.9."""
    gate = Gate()
    command = RelayCommand.builder().predicate(lambda: gate.open).build()
    raises = Raises(command)
    assert command.can_execute() is True
    assert edges(gate, "open") == 1
    command.dispose()
    assert (raises.take(), edges(gate, "open")) == (1, 0)
    gate.set(open=False)
    assert raises.count == 0


@pytest.mark.parametrize("disposed", [True, False])
def test_a_command_is_collected_while_what_it_read_lives(disposed: bool) -> None:
    """R17.2; an edge is no strong reference to a command that nothing else holds (R17.3)."""
    hub = MessageHub()
    gate = Gate(hub)
    command = RelayCommand.builder().predicate(lambda: gate.open).build()
    held = [command]
    reader = probe(hub, lambda: held[0].can_execute() if held else None)
    assert reader.value is True
    core = weakref.ref(command._core)
    if disposed:
        command.dispose()
    held.clear()
    del command
    gc.collect()
    assert core() is None
    gate.set(open=False)


def test_a_predicate_over_a_disposed_view_model_raises_nothing_more() -> None:
    """R5.6, R10.3 (K1)."""
    gate = Gate()
    door = ComponentVM(name="door", **services())
    open_door = door._relay_command(lambda: None, lambda: gate.open)
    raises = Raises(open_door, open_door.can_execute)
    assert open_door.can_execute() is True
    gate.set(open=False)
    gate.set(open=True)
    assert raises.take() == 2
    gate.dispose()
    gate.set(open=False)
    assert raises.count == 0
    assert open_door.can_execute() is True, "the last value of the disposed gate"
    assert dependencies(open_door) == 0


def test_a_disposal_whose_commit_settles_later_still_raises_the_commands_over_it() -> None:
    """R10.7, R10.9: inside a change scope, and inside another command's raise."""
    vm = ComponentVM(name="vm", **services())
    inner = RelayCommand.builder().build()
    outer = RelayCommand.builder().predicate(inner.can_execute).build()
    raises = Raises(outer)
    assert outer.can_execute() is True
    with vm._change():
        inner.dispose()
    assert raises.count == 1
    assert outer.can_execute() is False

    first = RelayCommand.builder().build()
    reader = RelayCommand.builder().predicate(first.can_execute).build()
    trigger = RelayCommand.builder().build()
    Raises(trigger, first.dispose)
    raises = Raises(reader)
    assert reader.can_execute() is True
    trigger.raise_can_execute_changed()
    assert raises.count == 1


def _disposable_commands() -> dict[str, Any]:
    async def task() -> None: ...

    async def confirm() -> bool:
        return True

    inner = RelayCommand.builder().build
    return {
        "relay": inner(),
        "relay_of": RelayCommandOf[object].builder().build(),
        "async": AsyncRelayCommand.builder().task(task).build(),
        "composite": CompositeCommand(inner()),
        "decorator": DecoratorCommand(inner()),
        "confirmation": ConfirmationDecoratorCommand(inner(), confirm),
    }


@pytest.mark.parametrize("name", list(_disposable_commands()))
def test_each_command_can_be_disposed_inside_a_computed(name: str) -> None:
    """R5.7, ADR-0479: the disposal takes effect and sends the final notification."""
    command = _disposable_commands()[name]
    raises = Raises(command)

    def read() -> bool:
        command.dispose()
        allowed: bool = command.can_execute(None)
        return allowed

    reader = probe(MessageHub(), read)
    assert (reader.value, raises.count) == (False, 1)


@pytest.mark.parametrize("native_on", [True, False])
def test_a_reader_follows_a_disposal_that_the_predicate_makes(
    native_on: bool, request: pytest.FixtureRequest
) -> None:
    """R10.9: the commit of the raise node waits until the evaluation returns.

    The released frame keeps no read of the run that disposed it.
    """
    if not native_on:
        request.getfixturevalue("native_tracking_off")
    armed = False
    gate = Gate()

    def predicate() -> bool:
        if armed:
            command.dispose()
        return gate.open

    command = RelayCommand.builder().predicate(predicate).build()
    outer = RelayCommand.builder().predicate(command.can_execute).build()
    raises = Raises(outer)
    assert outer.can_execute() is True
    armed = True
    assert command.can_execute() is False
    assert raises.count == 1
    assert outer.can_execute() is False
    assert edges(gate, "open") == 0


# ── The drain (R9.2, R9.6, R16.10) ───────────────────────────────────────────


def test_a_queued_raise_of_a_disposed_owner_is_dropped() -> None:
    """R9.2, R10.9: an announcement queued before the raise disposes the owner."""
    gate = Gate()
    door = ComponentVM(name="door", **services())
    command = door._relay_command(lambda: None, lambda: gate.open)
    entry = frame_of(command).affected()
    assert entry.owner is state_of(door)
    assert frame_of(RelayCommand.builder().build()).affected().owner is None
    raises = Raises(command)
    assert command.can_execute() is True
    gate.property_changed.subscribe(lambda _name: door.dispose())
    gate.set(open=False)
    assert raises.count == 1, "only the final notification of the disposal"
    assert door.status is ConstructionStatus.DISPOSED


def test_two_failing_handlers_do_not_stop_the_drain_and_the_first_failure_is_raised() -> None:
    """R16.10."""
    gate = Gate()

    def fail(text: str) -> Callable[[], None]:
        def handler() -> None:
            raise ValueError(text)

        return handler

    commands = [RelayCommand.builder().predicate(lambda: gate.open).build() for _ in range(3)]
    counters = [
        Raises(commands[0], fail("first")),
        Raises(commands[1], fail("second")),
        Raises(commands[2]),
    ]
    for command in commands:
        command.can_execute()
    with pytest.raises(ValueError, match="first"):
        gate.set(open=False)
    assert [counter.count for counter in counters] == [1, 1, 1]
    assert _graph.queue == []


def test_a_listener_that_keeps_changing_the_input_overflows_and_names_the_command() -> None:
    """R9.6, R10.3."""
    set_development_diagnostics(True)
    gate = Gate()

    class Door(ComponentVM):
        pass

    door = Door(name="door", **services())
    command = door._relay_command(lambda: None, lambda: gate.open)

    def ask_and_toggle() -> None:
        command.can_execute()
        gate.set(open=not gate.open)

    raises = Raises(command, ask_and_toggle)
    command.can_execute()
    with pytest.raises(ReactiveOverflowError, match=r"Door\(door\):command#\d+ x"):
        gate.set(open=False)
    assert raises.count == DRAIN_LIMIT


# ── Executions, and the switch ───────────────────────────────────────────────


def test_an_execution_inside_an_effect_runs_untracked() -> None:
    """R5.7: neither the predicate check nor the task is a dependency of the effect."""
    vm = GraphVM("host")
    gate = Gate()
    other = Gate(name="other")
    read: list[bool] = []
    command = (
        RelayCommand.builder()
        .predicate(lambda: gate.open)
        .task(lambda: read.append(other.open))
        .build()
    )
    effect = StubEffect(vm.owner, command.execute)
    effect.start()
    assert read == [True]
    assert effect.sources == []
    assert dependencies(command) == 1


def test_with_the_switch_off_nothing_is_made(tracked_predicates_off: None) -> None:
    """Proposal §7.1: the helpers still build and own."""
    gate = Gate()
    vm = ComponentVM(name="vm", **services())
    command = vm._relay_command(lambda: None, lambda: gate.open)
    reader = probe(MessageHub(), command.can_execute)
    raises = Raises(command)
    command.raise_can_execute_changed()
    gate.set(open=False)
    assert raises.count == 1, "no tracked raise"
    assert reader.value is False
    tracking = tracking_of(command)
    assert (tracking._frame, tracking._node) == (None, None)
    assert len(node_of(gate, "open").observers) == 1, "only the computed reads the gate"
    vm.dispose()
    assert command.can_execute() is False
