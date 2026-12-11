"""Unit tests for the blocked reason of relay and async commands (spec/04 §5.1, ADR-0330).

Rule 4: a reason function that raises is treated like a failing predicate, so
``can_execute`` is False, ``blocked_reason`` is None, and nothing propagates. The
other tests cover how a reason gates execution, the order of the predicate and the
reason, the builder steps, and the protocol export.
"""

from __future__ import annotations

import pytest

from vmx import ReasonedCommand as TopLevelReasonedCommand
from vmx.commands import AsyncRelayCommand, ReasonedCommand, RelayCommand, RelayCommandOf


class ReasonError(Exception):
    """Raised by the reason functions under test."""


def _raising_reason() -> str | None:
    raise ReasonError


def test_relay_command_failing_reason_blocks_and_reports_no_reason() -> None:
    cmd = RelayCommand.builder().blocked_reason(_raising_reason).build()
    assert cmd.can_execute() is False
    assert cmd.blocked_reason() is None


def test_relay_command_of_failing_reason_blocks_and_reports_no_reason() -> None:
    cmd = RelayCommandOf[str].builder().blocked_reason(lambda _: _raising_reason()).build()
    assert cmd.can_execute("x") is False
    assert cmd.blocked_reason("x") is None


def test_async_relay_command_failing_reason_blocks_and_reports_no_reason() -> None:
    cmd = AsyncRelayCommand.builder().blocked_reason(_raising_reason).build()
    assert cmd.can_execute() is False
    assert cmd.blocked_reason() is None


def test_failing_reason_keeps_relay_execute_from_running_the_task() -> None:
    ran: list[int] = []
    cmd = RelayCommand.builder().task(lambda: ran.append(1)).blocked_reason(_raising_reason).build()
    cmd.execute()
    assert ran == []


@pytest.mark.asyncio
async def test_non_null_reason_gates_async_execution() -> None:
    ran: list[int] = []

    async def task() -> None:
        ran.append(1)

    cmd = AsyncRelayCommand.builder().task(task).blocked_reason(lambda: "busy").build()
    await cmd.execute_async()
    assert ran == []
    cmd.execute()
    assert cmd.is_executing is False
    assert ran == []


def test_reason_is_not_called_by_can_execute_when_the_predicate_is_false() -> None:
    calls: list[int] = []

    def reason() -> str | None:
        calls.append(1)
        return "busy"

    cmd = RelayCommand.builder().predicate(lambda: False).blocked_reason(reason).build()
    assert cmd.can_execute() is False
    assert calls == []
    assert cmd.blocked_reason() == "busy"
    assert calls == [1]


def test_blocked_reason_builder_steps_return_new_builders() -> None:
    relay = RelayCommand.builder()
    relay_of = RelayCommandOf[str].builder()
    async_relay = AsyncRelayCommand.builder()
    assert relay.blocked_reason(lambda: None) is not relay
    assert relay_of.blocked_reason(lambda _: None) is not relay_of
    assert async_relay.blocked_reason(lambda: None) is not async_relay


def test_reasoned_command_protocol_is_exported_and_implemented() -> None:
    assert TopLevelReasonedCommand is ReasonedCommand
    assert isinstance(RelayCommand.builder().build(), ReasonedCommand)
    assert isinstance(RelayCommandOf[int].builder().build(), ReasonedCommand)
    assert isinstance(AsyncRelayCommand.builder().build(), ReasonedCommand)
