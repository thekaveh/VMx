"""Tracked predicates through the command combinators (phase 4, R10.7 and R10.8).

A ``DecoratorCommand`` raises once for a change of its extra predicate's input
and forwards the raises of its inner command; ``CompositeCommand`` and
``ConfirmationDecoratorCommand`` only forward. A frame that asks a combinator
follows its raises. Ports the decorator case of ``fix-r2.test.ts``, CM1 to CM4
of ``attack-r2-commands.test.ts`` and K4 of ``attack-r1-commands.test.ts``, with
an ``AsyncResourceVM`` that the item owns in place of ``keyedResource``.
"""

from __future__ import annotations

import asyncio
import gc
from collections.abc import Callable
from typing import Any

import pytest
import reactivex as rx
from reactivex.subject import Subject

from tests.unit.reactive.command_support import Gate, Raises, dependencies, edges
from tests.unit.reactive.native_support import Probe, probe
from tests.unit.reactive.vm_support import Source, services
from vmx._reactive.activation import activate
from vmx._subscriber_failures import FanOutSubject
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.confirmation_decorator_command import ConfirmationDecoratorCommand
from vmx.commands.fluent import confirm, succeed_with, wrap_with
from vmx.commands.protocols import Command
from vmx.commands.relay_command import RelayCommand
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking", "tracked_predicates")


class Item(ComponentVM):
    """Owns the resource ``query``, whose loader waits for :attr:`release`."""

    def __init__(self) -> None:
        super().__init__(name="item", **services())
        self.release = asyncio.Event()

        async def load() -> str:
            await self.release.wait()
            return "data"

        self.query: AsyncResourceVM[str] = self._own_member(
            AsyncResourceVM(name="query", loader=load, hub=self.hub, dispatcher=self._dispatcher)
        )

    async def load(self) -> None:
        self.release.set()
        await self.query.load()


async def _confirmed() -> bool:
    return True


# ── DecoratorCommand (R10.8) ─────────────────────────────────────────────────


def test_a_decorator_forwards_its_inner_raise_once_and_raises_once_for_its_own_predicate() -> None:
    """R10.8."""
    gate = Gate()
    other = Gate(name="other")
    item = ComponentVM(name="item", **services())
    save = item._relay_command(lambda: None, lambda: gate.open)
    guarded = wrap_with(save, lambda: other.open)
    raises = Raises(guarded, guarded.can_execute)
    assert guarded.can_execute() is True
    assert dependencies(guarded) == 1, "the reads of the extra predicate only"
    other.set(open=False)
    assert raises.take() == 1, "its own predicate"
    gate.set(open=False)
    assert raises.take() == 1, "the inner raise, forwarded once"


def test_a_computed_over_a_decorator_follows_an_inner_input_through_the_forwarded_raise() -> None:
    """R10.7, R10.8: the inner command is evaluated untracked."""
    hub = MessageHub()
    gate = Gate()
    other = Gate(name="other")
    inner = RelayCommand.builder().predicate(lambda: gate.open).build()
    guarded = wrap_with(inner, lambda: other.open)
    reader = probe(hub, guarded.can_execute)
    log: list[str] = []
    reader.property_changed.subscribe(log.append)
    Raises(guarded, lambda: log.append("raise"))
    assert reader.value is True
    other.set(open=False)
    assert log == ["value", "raise"], "announced in the settle of the write"
    other.set(open=True)
    log.clear()
    gate.set(open=False)
    assert log == ["raise", "value"], "announced after the forwarded raise"
    assert reader.value is False


def test_a_raising_extra_predicate_reads_false_and_keeps_its_reads() -> None:
    """R10.4, R10.8."""
    gate = Gate()

    def extra() -> bool:
        if gate.open:
            raise ValueError("open")
        return True

    guarded = wrap_with(RelayCommand.builder().build(), extra)
    assert guarded.can_execute() is False
    raises = Raises(guarded)
    gate.set(open=False)
    assert raises.count == 1
    assert guarded.can_execute() is True


def test_a_disposed_decorator_keeps_no_edge_and_makes_no_own_raise() -> None:
    """R10.8, R10.9: the inner command stays with its creator."""
    gate = Gate()
    inner = RelayCommand.builder().build()
    guarded = wrap_with(inner, lambda: gate.open)
    raises = Raises(guarded)
    assert guarded.can_execute() is True
    assert edges(gate, "open") == 1
    guarded.dispose()
    assert (raises.take(), edges(gate, "open")) == (1, 0)
    gate.set(open=False)
    assert raises.count == 0
    assert inner.can_execute() is True


def test_a_decorators_stream_still_completes_with_its_inner_command() -> None:
    """R10.8, spec/04 §8.4."""
    inner = RelayCommand.builder().build()
    guarded = wrap_with(inner, lambda: True)
    events: list[str] = []
    guarded.can_execute_changed.subscribe(
        on_next=lambda _: events.append("raise"), on_completed=lambda: events.append("completed")
    )
    guarded.can_execute()
    inner.dispose()
    assert events == ["raise", "completed"]


async def test_a_decorator_over_a_library_command_is_raised_for_its_own_predicate() -> None:
    """R10.8, R10.10 (CM1)."""
    gate = Gate()
    item = Item()
    retry = wrap_with(item.query.reload_command, lambda: gate.open)
    await item.load()
    assert retry.can_execute() is True
    raises = Raises(retry)
    gate.set(open=False)
    assert retry.can_execute() is False
    assert raises.count == 1


# ── Predicates that delegate to a command (R10.7) ────────────────────────────


async def test_a_helper_command_over_a_library_command_and_state_is_raised() -> None:
    """R10.2, R10.7 (CM2)."""
    gate = Gate()
    item = Item()
    query = item.query
    retry = item._async_relay_command(
        query.reload, lambda: query.reload_command.can_execute() and gate.open
    )
    await item.load()
    assert retry.can_execute() is True
    raises = Raises(retry)
    gate.set(open=False)
    assert raises.count == 1
    assert retry.can_execute() is False


async def test_a_predicate_that_delegates_to_a_library_command_is_raised_when_it_raises() -> None:
    """R10.7, R10.10 (K4)."""
    item = Item()
    query = item.query
    retry = item._relay_command(query.reload_command.execute, query.reload_command.can_execute)
    raises = Raises(retry)
    assert retry.can_execute() is False, "idle: nothing to reload"
    loading = asyncio.create_task(query.load())
    await asyncio.sleep(0)
    assert raises.take() == 1, "Loading"
    retry.can_execute()
    item.release.set()
    await loading
    assert raises.take() == 1, "Ready"
    assert retry.can_execute() is True


def test_a_predicate_over_a_computed_of_a_view_model_activated_later_keeps_raising() -> None:
    """R3.10, R4.4, R10.2 (CM4)."""

    class Positive(Source):
        def __init__(self, hub: MessageHub) -> None:
            super().__init__(hub, n=0)
            self._computed("positive")

        @property
        def positive(self) -> bool:
            return self.n > 0

    source = Positive(MessageHub())
    consumer = ComponentVM(name="consumer", **services())
    go = consumer._relay_command(lambda: None, lambda: source.positive)
    raises = Raises(go, go.can_execute)
    assert go.can_execute() is False, "a plain getter: the frame reads n"
    activate(source)
    source.set(n=1)
    assert raises.take() == 1
    source.set(n=2)
    source.set(n=0)
    assert raises.take() == 1, "positive stayed true at 2"
    assert go.can_execute() is False


# ── CompositeCommand and ConfirmationDecoratorCommand (R10.8) ────────────────


def test_succeed_with_forwards_each_tracked_raise_of_its_commands() -> None:
    """R10.8 (CM3)."""
    first = Gate(name="first")
    second = Gate(name="second")
    toolbar = ComponentVM(name="toolbar", **services())
    both = succeed_with(
        toolbar._relay_command(lambda: None, lambda: first.open),
        toolbar._relay_command(lambda: None, lambda: second.open),
    )

    def ask_both() -> None:
        # ``any`` stops at the first command that can execute, so ask each one.
        for command in both._inner:
            command.can_execute()

    raises = Raises(both, ask_both)
    ask_both()
    first.set(open=False)
    second.set(open=False)
    assert raises.count == 2
    assert both.can_execute() is False


def test_a_confirmation_decorator_forwards_the_tracked_and_the_imperative_raise() -> None:
    """R10.8."""
    gate = Gate()
    inner = RelayCommand.builder().predicate(lambda: gate.open).build()
    confirmed = ConfirmationDecoratorCommand(inner, _confirmed)
    raises = Raises(confirmed)
    assert confirmed.can_execute() is True
    gate.set(open=False)
    assert raises.take() == 1
    inner.raise_can_execute_changed()
    assert raises.take() == 1


class ForeignCommand:
    """A ``Command`` that VMx did not make: its raises are values of its own stream."""

    def __init__(self) -> None:
        self.allowed = False
        self.changes: Subject[None] = FanOutSubject()

    def can_execute(self, parameter: object = None) -> bool:
        return self.allowed

    def execute(self, parameter: object = None) -> None:
        return None

    @property
    def can_execute_changed(self) -> rx.Observable[None]:
        return self.changes


WRAPPERS: dict[str, Callable[[Command], Any]] = {
    "decorator": wrap_with,
    "composite": lambda inner: succeed_with(inner, RelayCommand(None, lambda: False, [])),
    "confirmation": lambda inner: confirm(inner, _confirmed),
}


@pytest.mark.parametrize("wrap", WRAPPERS.values(), ids=list(WRAPPERS))
@pytest.mark.parametrize("foreign", [True, False])
def test_a_computed_over_a_wrapper_follows_its_forwarded_raises(
    wrap: Callable[[Command], Any], foreign: bool
) -> None:
    """R10.7, R15.2: with and without a subscriber, which reads fresh in any order."""
    inner = ForeignCommand()
    ready = False
    relay = RelayCommand.builder().predicate(lambda: ready).build()
    wrapper = wrap(inner if foreign else relay)
    reader = Probe(MessageHub(), wrapper.can_execute)
    seen: list[bool] = []
    raises = Raises(wrapper, lambda: seen.append(reader.value))
    activate(reader)

    def turn(on: bool) -> None:
        nonlocal ready
        inner.allowed = ready = on
        inner.changes.on_next(None) if foreign else relay.raise_can_execute_changed()

    turn(True)
    assert seen == [True]
    raises.subscription.dispose()
    turn(False)
    assert reader.value is False


@pytest.mark.parametrize("wrap", WRAPPERS.values(), ids=list(WRAPPERS))
def test_a_computed_over_a_wrapper_follows_its_disposal(wrap: Callable[[Command], Any]) -> None:
    """R10.7, R10.9."""
    wrapper = wrap(RelayCommand.builder().build())
    reader = probe(MessageHub(), wrapper.can_execute)
    assert reader.value is True
    wrapper.dispose()
    assert reader.value is False


@pytest.mark.parametrize("disposed", [True, False])
def test_a_wrapper_that_a_frame_read_leaves_no_subscription_behind(disposed: bool) -> None:
    """R10.9, R17.2: the inner command keeps no observer of a wrapper that is gone."""
    inner = ForeignCommand()
    wrapper = wrap_with(inner)
    reader = probe(MessageHub(), lambda: held[0].can_execute() if held else None)
    held = [wrapper]
    reader._invalidate("value")
    assert reader.value is False
    assert len(inner.changes.observers) == 1
    if disposed:
        wrapper.dispose()
    else:
        held.clear()
        del wrapper
        gc.collect()
    assert inner.changes.observers == []


def test_a_wrappers_blocked_reason_follows_the_inner_command() -> None:
    """R10.7 for ``blocked_reason()``: a decorator reads its inner reason untracked."""
    gate = Gate()
    inner = RelayCommand.builder().blocked_reason(lambda: None if gate.open else "closed").build()
    for wrapper in (wrap_with(inner), succeed_with(inner, inner), confirm(inner, _confirmed)):
        reader = probe(MessageHub(), wrapper.blocked_reason)
        gate.set(open=True)
        inner.can_execute()
        assert reader.value is None
        gate.set(open=False)
        assert reader.value == "closed"


async def test_an_awaited_run_of_a_wrapped_async_command_is_followed() -> None:
    """R10.7, R10.8: the execution-state raises are forwarded."""
    release = asyncio.Event()

    async def task() -> None:
        await release.wait()

    guarded = wrap_with(command := AsyncRelayCommand.builder().task(task).build())
    reader = probe(MessageHub(), guarded.can_execute)
    running = asyncio.create_task(command.execute_async())
    await asyncio.sleep(0)
    assert reader.value is False
    release.set()
    await running
    assert reader.value is True
