"""COL-099..COL-101 — ``restore`` and ``reset`` of a token pager (spec 21 §6.2, ADR-0454)."""

from __future__ import annotations

import asyncio
from collections.abc import Callable, Iterator

import pytest

from tests.liveness import HANG_GUARD
from vmx.collections.token_paged_composition import TokenPagedComposition
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.components.component_vm import ComponentVM
from vmx.lifecycle.status import ConstructionStatus

Page = tuple[list[int], str | None]
Pager = TokenPagedComposition[int, str]
State = tuple[list[int], str | None, bool]

PROPERTIES = ["items", "current_token", "has_more", "load re-signal", "refresh re-signal"]
REPLACED = ["reset", *PROPERTIES]


class Backend:
    """Serves ``[1, 2]`` first, then ``[3]``, and records each requested token."""

    def __init__(self) -> None:
        self.requested: list[str | None] = []

    async def fetch(self, token: str | None) -> Page:
        self.requested.append(token)
        return ([1, 2], "t1") if token is None else ([3], None)


class Gated:
    """Each fetch waits for the result that the test sets."""

    def __init__(self) -> None:
        self.started = asyncio.Event()
        self.result: asyncio.Future[Page] = asyncio.get_running_loop().create_future()

    async def fetch(self, _token: str | None) -> Page:
        self.started.set()
        return await self.result


def _state(sut: Pager) -> State:
    return sut.items, sut.current_token, sut.has_more


def _trace(sut: Pager) -> list[str]:
    trace: list[str] = []
    sut.on_collection_changed.subscribe(lambda event: trace.append(event.action))
    sut.on_property_changed.subscribe(trace.append)
    sut.load_more_command.can_execute_changed.subscribe(lambda _: trace.append("load re-signal"))
    sut.refresh_command.can_execute_changed.subscribe(lambda _: trace.append("refresh re-signal"))
    return trace


@pytest.mark.conformance("COL-099")
async def test_COL_099_restore_installs_items_and_token_without_a_fetch() -> None:
    api = Backend()
    sut = TokenPagedComposition(api.fetch)
    await sut.load_more_command.execute_async()
    trace = _trace(sut)
    saved = [7, 8]

    sut.restore(saved, "t2")
    saved.append(9)

    assert _state(sut) == ([7, 8], "t2", True)
    assert trace == REPLACED
    assert api.requested == [None]

    await sut.load_more_command.execute_async()
    assert api.requested == [None, "t2"]
    assert _state(sut) == ([7, 8, 3], None, False)


@pytest.mark.conformance("COL-099")
async def test_COL_099_restore_with_a_terminal_token_leaves_nothing_to_load() -> None:
    sut = TokenPagedComposition(Backend().fetch)
    trace = _trace(sut)

    for _ in range(2):  # equal values are announced again
        sut.restore([7], None)
        assert _state(sut) == ([7], None, False)
        assert sut.load_more_command.can_execute() is False
        assert trace == REPLACED
        trace.clear()


@pytest.mark.conformance("COL-099")
async def test_COL_099_restore_of_no_items_into_an_empty_pager_publishes_no_reset() -> None:
    api = Backend()
    sut = TokenPagedComposition(api.fetch)
    trace = _trace(sut)

    sut.restore([], "t5")

    assert _state(sut) == ([], "t5", True)
    assert trace == PROPERTIES
    await sut.load_more_command.execute_async()
    assert api.requested == ["t5"]


@pytest.mark.conformance("COL-099")
async def test_COL_099_a_refresh_compares_with_the_restored_head() -> None:
    sut = TokenPagedComposition(Backend().fetch)
    sut.restore([1, 2, 9], "t9")
    trace = _trace(sut)

    await sut.refresh_command.execute_async()
    assert _state(sut) == ([1, 2, 9], "t9", True)
    assert "reset" not in trace

    sut.restore([5, 2, 9], "t9")
    await sut.refresh_command.execute_async()
    assert _state(sut) == ([1, 2], "t1", True)


@pytest.mark.conformance("COL-099")
async def test_COL_099_restore_does_not_construct_its_items() -> None:
    async def fetch(_token: str | None) -> tuple[list[ComponentVM], str | None]:
        return [], None

    item = ComponentVM.builder().name("item").with_null_services().build()
    sut = TokenPagedComposition(fetch, auto_construct_on_add=True)

    sut.restore([item], None)

    assert sut.items == [item]
    assert item.status == ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("COL-099")
async def test_COL_099_an_iterable_that_raises_changes_nothing() -> None:
    def failing() -> Iterator[int]:
        yield 7
        raise ValueError("half way")

    gated = Gated()
    released: list[int] = []
    sut = TokenPagedComposition(gated.fetch, cleanup_item=released.append)
    sut.restore([1], "t1")
    load = asyncio.create_task(sut.load_more_command.execute_async())
    await asyncio.wait_for(gated.started.wait(), HANG_GUARD)
    trace = _trace(sut)

    with pytest.raises(ValueError, match="half way"):
        sut.restore(failing(), "t2")

    assert _state(sut) == ([1], "t1", True)
    assert (trace, released) == ([], [])
    # The load in flight is not superseded.
    gated.result.set_result(([2], None))
    await asyncio.wait_for(load, HANG_GUARD)
    assert _state(sut) == ([1, 2], None, False)


@pytest.mark.conformance("COL-100")
async def test_COL_100_reset_returns_to_the_never_loaded_state() -> None:
    api = Backend()
    sut = TokenPagedComposition(api.fetch)
    await sut.load_more_command.execute_async()
    await sut.load_more_command.execute_async()
    assert sut.load_more_command.can_execute() is False
    trace = _trace(sut)

    sut.reset()

    assert _state(sut) == ([], None, True)
    assert trace == REPLACED
    assert sut.load_more_command.can_execute() is True

    await sut.load_more_command.execute_async()
    assert api.requested == [None, "t1", None]
    assert _state(sut) == ([1, 2], "t1", True)


@pytest.mark.conformance("COL-100")
def test_COL_100_reset_of_a_never_loaded_pager_publishes_no_reset() -> None:
    sut = TokenPagedComposition(Backend().fetch)
    trace = _trace(sut)

    sut.reset()

    assert trace == PROPERTIES
    assert _state(sut) == ([], None, True)


def _restore(sut: Pager) -> None:
    sut.restore([7], "t2")


#: One of the two operations, and the state that it leaves.
CASES = pytest.mark.parametrize(
    ("operation", "expected"),
    [(_restore, ([7], "t2", True)), (Pager.reset, ([], None, True))],
    ids=["restore", "reset"],
)


@pytest.mark.conformance("COL-101")
@CASES
@pytest.mark.parametrize("command_name", ["load_more_command", "refresh_command"])
@pytest.mark.parametrize("fails", [False, True], ids=["page", "failure"])
async def test_COL_101_an_operation_in_flight_is_superseded(
    operation: Callable[[Pager], None], expected: State, command_name: str, fails: bool
) -> None:
    gated = Gated()
    released: list[int] = []
    errors: list[BaseException] = []
    sut = TokenPagedComposition(gated.fetch, cleanup_item=released.append)
    sut.restore([1], "t1")
    command: AsyncRelayCommand = getattr(sut, command_name)
    command.errors.subscribe(errors.append)
    command.execute()
    await asyncio.wait_for(gated.started.wait(), HANG_GUARD)
    trace = _trace(sut)
    # The callback runs after the re-signal step.
    sut.refresh_command.can_execute_changed.subscribe(
        lambda _: trace.append(f"released {len(released)}")
    )

    operation(sut)

    assert _state(sut) == expected
    assert trace == [*REPLACED, "released 0"]
    assert released == [1]
    # VMx does not cancel the superseded run, so its command stays in flight.
    assert command.is_executing is True

    trace.clear()
    if fails:
        gated.result.set_exception(RuntimeError("offline"))
    else:
        gated.result.set_result(([4], "t4"))

    async def ended() -> None:
        while command.is_executing or (fails and not errors):
            await asyncio.sleep(0)

    await asyncio.wait_for(ended(), HANG_GUARD)

    assert _state(sut) == expected
    # The superseded command signals its own end, and nothing else is published.
    own_end = "load re-signal" if command is sut.load_more_command else "refresh re-signal"
    assert [entry for entry in trace if not entry.startswith("released")] == [own_end]
    assert released == ([1] if fails else [1, 4])
    assert [str(error) for error in errors] == (["offline"] if fails else [])


@pytest.mark.conformance("COL-101")
@CASES
async def test_COL_101_a_call_from_the_fetch_function_supersedes_its_own_load(
    operation: Callable[[Pager], None], expected: State
) -> None:
    async def fetch(_token: str | None) -> Page:
        operation(sut)
        return [4], "t4"

    sut: Pager = TokenPagedComposition(fetch)
    await sut.load_more_command.execute_async()

    assert _state(sut) == expected


@pytest.mark.conformance("COL-101")
@CASES
@pytest.mark.parametrize("step", ["reset", "items", "current_token", "has_more"])
async def test_COL_101_a_call_from_a_notification_commits(
    operation: Callable[[Pager], None], expected: State, step: str
) -> None:
    released: list[int] = []
    sut: Pager = TokenPagedComposition(Backend().fetch, cleanup_item=released.append)
    sut.restore([1], "t1")
    ran: list[str] = []

    def nested(name: str) -> None:
        if name == step and not ran:
            ran.append(name)
            operation(sut)

    sut.on_collection_changed.subscribe(lambda event: nested(event.action))
    sut.on_property_changed.subscribe(nested)

    sut.restore([5, 6], "t5")

    assert ran == [step]
    assert _state(sut) == expected
    assert sorted(released) == [1, 5, 6]


@pytest.mark.conformance("COL-101")
async def test_COL_101_both_calls_are_inert_after_dispose() -> None:
    released: list[int] = []
    sut = TokenPagedComposition(Backend().fetch, cleanup_item=released.append)
    await sut.load_more_command.execute_async()
    trace = _trace(sut)
    before = _state(sut)
    sut.dispose()
    trace.clear()

    sut.restore([7, 8], "t2")
    sut.reset()

    assert _state(sut) == before
    assert trace == []
    # The pager holds none of the given items, so it releases them at once.
    assert released == [1, 2, 7, 8]


async def test_a_failing_subscriber_skips_no_later_step_and_reaches_the_caller() -> None:
    """The rule of COL-073, for a synchronous call (spec 03 §3.6 rule 5)."""

    def fail(_event: object) -> None:
        raise RuntimeError("subscriber failed")

    released: list[int] = []
    sut = TokenPagedComposition(Backend().fetch, cleanup_item=released.append)
    sut.restore([1], "t1")
    sut.on_collection_changed.subscribe(fail)
    trace = _trace(sut)

    with pytest.raises(RuntimeError, match="subscriber failed"):
        sut.reset()

    assert trace == REPLACED
    assert released == [1]
    assert _state(sut) == ([], None, True)
