"""Change scopes (R6.2, R7.1 to R7.5, R9.7, R16.7): one settle at the outermost exit, fresh
reads, a raising body, evaluation frames, other asyncio tasks and hub transactions."""

from __future__ import annotations

import asyncio
from typing import Any

import pytest

from tests.unit.reactive.support import (
    GraphVM,
    StubEffect,
    activate_for_test,
    computed_node,
    hub_names,
    peek,
    read,
    record_deliveries,
    state_node,
    write,
)
from vmx._reactive.development import set_development_diagnostics
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import DRAIN_LIMIT, bump_versions, change


def _diamond(vm: GraphVM) -> tuple[Any, Any, list[str]]:
    """A -> B, A -> C, B + C -> D (R6.9); D records each evaluation."""
    evaluations: list[str] = []
    a = state_node(vm, "a", 1)
    b = computed_node(vm, "b", lambda: read(a) + 1)
    c = computed_node(vm, "c", lambda: read(a) * 10)

    def d_value() -> str:
        value = f"{read(b.node)}:{read(c.node)}"
        evaluations.append(value)
        return value

    d = computed_node(vm, "d", d_value)
    activate_for_test(vm)
    return a, d, evaluations


def test_r7_1_r7_2_writes_inside_one_scope_settle_once_and_reads_inside_are_fresh() -> None:
    """R7.1, R7.2: one settle at the outermost exit; a value that changed back is not announced."""
    set_development_diagnostics(False)
    vm = GraphVM("diamond")
    a, d, _evaluations = _diamond(vm)
    names = hub_names(vm.message_hub)
    inside: list[str] = []

    with change():
        write(a, 2)
        inside.append(read(d.node))
        write(a, 3)
        with change():
            write(a, 4)
        assert names == []

    assert inside == ["3:20"]
    assert names == ["diamond.a", "diamond.b", "diamond.c", "diamond.d"]
    assert peek(d.node) == "5:40"

    names.clear()
    with change():
        write(a, 9)
        write(a, 4)
    assert names == []
    assert peek(d.node) == "5:40"


def test_r7_3_a_raising_body_keeps_its_writes_settles_drains_and_reraises() -> None:
    """R7.3: the writes made before the error stay and are announced; the error propagates."""
    vm = GraphVM("throws")
    a, d, _evaluations = _diamond(vm)
    names = hub_names(vm.message_hub)

    with pytest.raises(ValueError, match="body"), change():
        write(a, 7)
        raise ValueError("body")

    assert peek(a) == 7
    assert peek(d.node) == "8:70"
    assert names == ["throws.a", "throws.b", "throws.c", "throws.d"]


def test_r7_3_the_body_error_takes_precedence_over_a_failing_observer_in_the_drain() -> None:
    """R7.3, R16.10: the drain's first failure does not replace the body's error."""
    vm = GraphVM("precedence")
    a = state_node(vm, "a", 1)

    def failing(_name: str) -> None:
        raise RuntimeError("observer")

    vm.property_changed.subscribe(failing)

    with pytest.raises(ValueError, match="body"), change():
        write(a, 2)
        raise ValueError("body")
    assert peek(a) == 2

    with pytest.raises(RuntimeError, match="observer"), change():
        write(a, 3)


def test_r7_3_the_body_error_takes_precedence_over_an_overflow() -> None:
    """R7.3, R9.6: an overflow of the exit's drain does not replace the body's error."""
    set_development_diagnostics(True)
    vm = GraphVM("overflow")
    go = state_node(vm, "go", False)
    count = state_node(vm, "count", 0)

    def body() -> None:
        if read(go) and read(count) <= 2 * DRAIN_LIMIT:
            write(count, read(count) + 1)

    StubEffect(vm.owner, body).start()

    with pytest.raises(ValueError, match="body"), change():
        write(go, True)
        raise ValueError("body")
    assert peek(count) == DRAIN_LIMIT


def test_r7_4_r16_7_change_or_a_write_inside_an_evaluation_frame_raises() -> None:
    """R7.4, R16.7, R6.2: ``change()``, a write and an invalidation raise ``ReactiveWriteError``."""
    vm = GraphVM("frame")
    n = state_node(vm, "n", 1)

    def scoped() -> int:
        with change():
            write(n, 4)
        return 0

    bad_scope = computed_node(vm, "scope", scoped)
    bad_write = computed_node(vm, "writes", lambda: write(n, 5))
    bad_bump = computed_node(vm, "bumps", lambda: bump_versions([n]))
    activate_for_test(vm)
    names = hub_names(vm.message_hub)

    for derived in (bad_scope, bad_write, bad_bump):
        with pytest.raises(ReactiveWriteError, match="inside an evaluation frame"):
            read(derived.node)
    assert (peek(n), n.version) == (1, 0)
    assert names == []


async def test_r7_4_a_write_from_another_task_while_a_scope_is_open_raises() -> None:
    """R7.4: a scope must not contain ``await``; another task's write or scope is a usage error."""
    vm = GraphVM("tasks")
    a = state_node(vm, "a", 1)
    b = state_node(vm, "b", 1)
    names = hub_names(vm.message_hub)
    entered = asyncio.Event()
    release = asyncio.Event()

    async def misuse() -> None:
        with change():
            write(a, 2)
            entered.set()
            await release.wait()  # The misuse that R7.4 names.
            write(a, 3)

    task = asyncio.create_task(misuse())
    await entered.wait()

    with pytest.raises(RuntimeError, match="another asyncio task"):
        write(b, 2)
    with pytest.raises(RuntimeError, match="another asyncio task"):
        bump_versions([b])
    with pytest.raises(RuntimeError, match="another asyncio task"), change():
        pass
    assert (peek(b), b.version) == (1, 0)
    assert names == []

    release.set()
    await task
    assert names == ["tasks.a"]

    write(b, 2)
    assert names == ["tasks.a", "tasks.b"]


def test_r9_7_inside_hub_batch_the_local_names_are_emitted_at_once_and_the_hub_waits() -> None:
    """R9.7, R8.3: the helper is called unchanged; the hub holds its messages until the exit."""
    vm = GraphVM("batch")
    a = state_node(vm, "a", 1)
    computed_node(vm, "b", lambda: read(a))
    activate_for_test(vm)
    events = record_deliveries(vm)

    write(a, 2)
    assert events == ["hub:batch.a", "local:batch.a", "hub:batch.b", "local:batch.b"]
    events.clear()

    with vm.message_hub.batch():
        write(a, 3)
        assert events == ["local:batch.a", "local:batch.b"]
        events.clear()
    assert events == ["hub:batch.a", "hub:batch.b"]


def test_r7_5_a_hub_batch_opens_no_change_scope() -> None:
    """R7.5: two writes inside ``hub.batch`` are two settles."""
    vm = GraphVM("twice")
    a, _d, _evaluations = _diamond(vm)
    names = hub_names(vm.message_hub)

    with vm.message_hub.batch():
        write(a, 2)
        write(a, 3)

    assert names.count("twice.d") == 2


def test_r7_5_a_change_scope_opens_no_hub_batch() -> None:
    """R7.5: a direct send inside a scope is delivered at once; the scope's writes at its exit."""
    vm = GraphVM("direct")
    a, _d, _evaluations = _diamond(vm)
    names = hub_names(vm.message_hub)

    with change():
        write(a, 2)
        vm.announce("manual")
        assert names == ["direct.manual"]

    assert names == ["direct.manual", "direct.a", "direct.b", "direct.c", "direct.d"]
