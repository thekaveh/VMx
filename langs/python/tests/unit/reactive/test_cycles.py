"""Cycles (R16.8): a node read during its own evaluation raises ``ReactiveCycleError``, the
cycle cannot be hidden, and every node of a cycle recovers when it opens."""

from __future__ import annotations

import logging
from typing import Any

import pytest

from tests.unit.reactive.support import (
    Derived,
    GraphVM,
    StubCommand,
    activate_for_test,
    computed_node,
    hub_names,
    memo_node,
    peek,
    read,
    state_node,
    write,
)
from vmx._reactive.errors import ReactiveCycleError
from vmx._reactive.graph import untracked, write_sources
from vmx.services.message_hub import MessageHub

_LOGGER = "vmx._reactive.graph"


def _cycle_reports(caplog: pytest.LogCaptureFixture) -> list[type[BaseException]]:
    return [record.exc_info[0] for record in caplog.records if record.exc_info]  # type: ignore[misc]


def test_r16_8_a_node_read_during_its_own_evaluation_raises_and_its_evaluation_fails() -> None:
    """R16.8: ping reads pong reads ping; both reads raise ``ReactiveCycleError``."""
    vm = GraphVM("loop")
    holder: dict[str, Derived] = {}
    holder["ping"] = computed_node(vm, "ping", lambda: read(holder["pong"].node) + 1)
    holder["pong"] = computed_node(vm, "pong", lambda: read(holder["ping"].node) + 1)
    activate_for_test(vm)

    with pytest.raises(ReactiveCycleError, match=r"GraphVM\(loop\)\.ping was read"):
        read(holder["ping"].node)
    with pytest.raises(ReactiveCycleError):
        read(holder["pong"].node)


def test_r16_8_a_memo_that_reads_itself_raises() -> None:
    """R16.8: a memo's own read closes a cycle."""
    vm = GraphVM("self")
    holder: dict[str, Derived] = {}
    holder["memo"] = memo_node(vm, lambda _previous: read(holder["memo"].node) + 1)

    with pytest.raises(ReactiveCycleError, match="memo was read during its own evaluation"):
        read(holder["memo"].node)


def test_r16_8_a_self_read_through_untracked_is_still_a_cycle() -> None:
    """R16.8, R5.5: untracked() records nothing but does not hide the cycle."""
    vm = GraphVM("self")
    holder: dict[str, Derived] = {}
    holder["value"] = computed_node(
        vm, "value", lambda: untracked(lambda: read(holder["value"].node)) + 1
    )
    activate_for_test(vm)

    with pytest.raises(ReactiveCycleError):
        read(holder["value"].node)


def test_r16_8_a_cycle_through_a_predicate_that_reads_false_still_fails() -> None:
    """R16.8, R16.4: a predicate that catches the cycle reads false; the computed fails anyway."""
    vm = GraphVM("sharer")
    enabled = state_node(vm, "enabled", True)
    holder: dict[str, Any] = {}

    def predicate() -> bool:
        try:
            return bool(read(enabled) and read(holder["shows"].node))
        except ReactiveCycleError:
            return False  # A command predicate that throws reads as false (R16.4).

    command = StubCommand(vm.owner, predicate)
    holder["shows"] = computed_node(vm, "shows_share", command.can_execute)
    activate_for_test(vm)

    with pytest.raises(ReactiveCycleError):
        read(holder["shows"].node)
    write(enabled, False)
    write(enabled, True)
    with pytest.raises(ReactiveCycleError):
        read(holder["shows"].node)


def test_r16_8_after_a_transient_cycle_is_broken_every_node_recovers_and_is_announced(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.8, R16.3: the closing reader keeps its edge, so the cycle's nodes recover."""
    hub = MessageHub()
    a = GraphVM("a", hub)
    b = GraphVM("b", hub)
    flag = state_node(a, "flag", False)
    bx = state_node(a, "bx", 0)
    fallback = state_node(a, "fallback", 0)
    holder: dict[str, Derived] = {}
    c = computed_node(a, "c", lambda: read(holder["d"].node) if read(flag) else read(fallback))
    holder["d"] = computed_node(b, "d", lambda: read(bx) + read(c.node) + 1)
    activate_for_test(a)
    activate_for_test(b)
    names = hub_names(hub)

    with caplog.at_level(logging.ERROR, logger=_LOGGER):
        # One write closes the cycle (flag) and dirties the inner node directly (bx).
        write_sources([(flag, True), (bx, 1)])
        assert sorted(names) == ["a.bx", "a.c", "a.flag", "b.d"]
        names.clear()

        # The cycle is broken: c = fallback = 0, so d = 1 + 0 + 1 = 2.
        write(flag, False)
        assert names == ["a.flag", "a.c", "b.d"]
        assert peek(holder["d"].node) == 2
        names.clear()

        write(fallback, 5)
        assert names == ["a.fallback", "a.c", "b.d"]
        assert peek(holder["d"].node) == 7

    reports = _cycle_reports(caplog)
    assert reports
    assert all(report is ReactiveCycleError for report in reports)


@pytest.mark.parametrize("reads", [("ping", "pong"), ("ping",)], ids=["ping-and-pong", "ping"])
def test_r16_8_a_cycle_closed_by_a_flag_announces_both_nodes_when_it_opens(
    reads: tuple[str, ...],
) -> None:
    """R16.8: after reading the closed cycle, opening it announces ping and pong."""
    vm = GraphVM("loop")
    closed = state_node(vm, "closed", False)
    n = state_node(vm, "n", 1)
    nodes: dict[str, Derived] = {}
    nodes["ping"] = computed_node(
        vm, "ping", lambda: read(nodes["pong"].node) + 1 if read(closed) else read(n)
    )
    nodes["pong"] = computed_node(vm, "pong", lambda: read(nodes["ping"].node) + 1)
    activate_for_test(vm)
    assert peek(nodes["pong"].node) == 2

    write(closed, True)
    for name in reads:
        with pytest.raises(ReactiveCycleError):
            read(nodes[name].node)
    names = hub_names(vm.message_hub)
    write(closed, False)

    assert names == ["loop.closed", "loop.ping", "loop.pong"]


def test_r16_8_a_cycle_through_a_memo_of_one_vm_and_a_computed_of_another_recovers() -> None:
    """R16.8: a cycle across view-models through a private memo raises and recovers."""
    hub = MessageHub()
    left = GraphVM("left", hub)
    right = GraphVM("right", hub)
    linked = state_node(left, "linked", False)
    base = state_node(left, "base", 1)
    holder: dict[str, Derived] = {}
    mirror = memo_node(
        left, lambda _previous: read(holder["total"].node) if read(linked) else read(base)
    )
    holder["total"] = computed_node(right, "total", lambda: read(mirror.node) + 10)
    activate_for_test(right)
    total = holder["total"].node
    assert peek(total) == 11

    write(linked, True)
    with pytest.raises(ReactiveCycleError):
        read(total)
    names = hub_names(hub)

    write(linked, False)
    assert peek(total) == 11
    assert [name for name in names if name.startswith("right.")] == ["right.total"]

    write(base, 2)
    assert peek(total) == 12


def test_r16_8_a_cycle_through_a_never_evaluated_node_of_a_disposed_owner_raises() -> None:
    """R16.8, R5.6: the direct call of a never-evaluated node also detects a cycle."""
    vm = GraphVM("disposed")
    holder: dict[str, Derived] = {}
    holder["memo"] = memo_node(vm, lambda _previous: read(holder["memo"].node) + 1)

    def caught(_previous: Any) -> Any:
        try:
            return read(holder["hiding"].node)
        except ReactiveCycleError:
            return 0

    holder["hiding"] = memo_node(vm, caught, name="hiding")
    vm.dispose()

    with pytest.raises(ReactiveCycleError):
        read(holder["memo"].node)
    with pytest.raises(ReactiveCycleError):
        read(holder["hiding"].node)
    assert not holder["memo"].node.evaluating
    assert not holder["hiding"].node.evaluating
