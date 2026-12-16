"""Conformance tests: COL-024..COL-031 — token pagination and composite source paging."""

from __future__ import annotations

import asyncio
from collections.abc import Sequence
from dataclasses import dataclass, field

import pytest

from tests.liveness import HANG_GUARD
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.token_paged_composition import TokenPagedComposition
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


@pytest.mark.conformance("COL-024")
def test_COL_024_token_paged_initial_state() -> None:
    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1, 2], "next") if token is None else ([], None)

    sut = TokenPagedComposition(fetch_next=fetch)

    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True
    assert sut.load_more_command.can_execute() is True


@pytest.mark.conformance("COL-025")
async def test_COL_025_load_more_appends_items_and_advances_token() -> None:
    calls: list[str | None] = []

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        calls.append(token)
        return ([1, 2], "two") if token is None else ([3], None)

    sut = TokenPagedComposition(fetch_next=fetch)

    await sut.load_more_command.execute_async()
    assert sut.items == [1, 2]
    assert sut.current_token == "two"
    assert sut.has_more is True

    await sut.load_more_command.execute_async()
    assert sut.items == [1, 2, 3]
    assert sut.current_token is None
    assert sut.has_more is False
    assert calls == [None, "two"]


async def test_load_more_does_not_mutate_or_notify_when_disposed_during_fetch() -> None:
    page: asyncio.Future[tuple[list[int], str | None]] = asyncio.Future()

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return await page

    sut = TokenPagedComposition(fetch_next=fetch)
    collection_events: list[object] = []
    property_events: list[str] = []
    sut.on_collection_changed.subscribe(collection_events.append)
    sut.on_property_changed.subscribe(property_events.append)

    load = asyncio.create_task(sut.load_more_command.execute_async())
    await asyncio.sleep(0)
    sut.dispose()
    page.set_result(([1, 2], "next"))
    await load

    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True
    assert collection_events == []
    assert property_events == []


async def test_auto_construct_reentrant_dispose_does_not_commit_or_fault() -> None:
    sut: TokenPagedComposition[ComponentVM, str] | None = None

    def dispose_pager() -> None:
        assert sut is not None
        sut.dispose()

    child = (
        ComponentVM.builder().name("child").with_null_services().on_construct(dispose_pager).build()
    )

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return ([child], "next")

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)
    collection_events: list[object] = []
    property_events: list[str] = []
    sut.on_collection_changed.subscribe(collection_events.append)
    sut.on_property_changed.subscribe(property_events.append)

    await sut.load_more_command.execute_async()

    assert child.is_constructed is True
    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True
    assert collection_events == []
    assert property_events == []


@pytest.mark.conformance("COL-026")
async def test_COL_026_terminal_token_disables_load_more() -> None:
    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1], None)

    sut = TokenPagedComposition(fetch_next=fetch)

    await sut.load_more_command.execute_async()

    assert sut.has_more is False
    assert sut.load_more_command.can_execute() is False


class _TerminalAfterAdmissionHarness:
    """Pages [1] and [101] load, then a held refresh returns the terminal page.

    Regression harness for #1161 (spec 21 §6.2, ADR-0169): a load admitted while
    ``has_more`` is True must fetch nothing when a terminal token has landed by
    the time its body starts.
    """

    def __init__(self) -> None:
        self.calls: list[str | None] = []
        self.refresh_page: asyncio.Future[tuple[list[int], str | None]] | None = None
        self.held: asyncio.Future[tuple[list[int], str | None]] | None = None
        self.refresh_entered = asyncio.Event()
        self.resets = 0
        self.sut: TokenPagedComposition[int, str] = TokenPagedComposition(fetch_next=self.fetch)
        self.sut.on_collection_changed.subscribe(lambda _event: self._count_reset())

    def _count_reset(self) -> None:
        self.resets += 1

    async def fetch(self, token: str | None) -> tuple[list[int], str | None]:
        self.calls.append(token)
        if token is None and self.refresh_page is not None:
            page = self.refresh_page
            self.refresh_page = None
            self.refresh_entered.set()
            return await page
        if token is None:
            # Page 1. Before the fix a gated-out load refetched it here.
            return ([1], "1")
        return ([101], "2")

    async def load_two_pages(self) -> None:
        await asyncio.wait_for(self.sut.load_more_command.execute_async(), HANG_GUARD)
        await asyncio.wait_for(self.sut.load_more_command.execute_async(), HANG_GUARD)
        assert self.sut.items == [1, 101]
        assert self.sut.current_token == "2"

    async def start_held_refresh(self) -> asyncio.Task[None]:
        self.held = asyncio.get_running_loop().create_future()
        self.refresh_page = self.held
        refresh = asyncio.create_task(self.sut.refresh_command.execute_async())
        await asyncio.wait_for(self.refresh_entered.wait(), HANG_GUARD)
        self.resets = 0
        return refresh

    async def wait_idle(self) -> None:
        async def idle() -> None:
            while self.sut.load_more_command.is_executing or self.sut.refresh_command.is_executing:
                await asyncio.sleep(0)

        await asyncio.wait_for(idle(), HANG_GUARD)

    def assert_single_terminal_prefix(self, calls_before_commit: int) -> None:
        assert self.sut.items == [1, 101, 555]
        assert self.sut.current_token is None
        assert self.sut.has_more is False
        # Only the refresh fetched; the gated-out load fetched nothing.
        assert self.calls[calls_before_commit:] == [None]
        assert self.resets == 1


@pytest.mark.conformance("COL-026")
async def test_COL_026_execute_in_the_tick_a_terminal_refresh_lands_fetches_nothing() -> None:
    harness = _TerminalAfterAdmissionHarness()
    await harness.load_two_pages()
    calls_before_commit = len(harness.calls)
    refresh = await harness.start_held_refresh()
    future = harness.held
    assert future is not None

    # The refresh resumes before the scheduled load body runs.
    future.set_result(([1, 101, 555], None))
    assert harness.sut.load_more_command.can_execute() is True
    harness.sut.load_more_command.execute()

    await asyncio.wait_for(refresh, HANG_GUARD)
    await harness.wait_idle()
    harness.assert_single_terminal_prefix(calls_before_commit)


@pytest.mark.conformance("COL-026")
async def test_COL_026_execute_async_admitted_before_a_terminal_refresh_fetches_nothing() -> None:
    harness = _TerminalAfterAdmissionHarness()
    await harness.load_two_pages()
    calls_before_commit = len(harness.calls)
    refresh = await harness.start_held_refresh()
    future = harness.held
    assert future is not None

    # The load task is admitted first; the refresh commits before its body starts.
    load = asyncio.create_task(harness.sut.load_more_command.execute_async())
    future.set_result(([1, 101, 555], None))

    await asyncio.wait_for(load, HANG_GUARD)
    await asyncio.wait_for(refresh, HANG_GUARD)
    await harness.wait_idle()
    harness.assert_single_terminal_prefix(calls_before_commit)


@pytest.mark.conformance("COL-026")
async def test_COL_026_gated_out_load_does_not_supersede_a_later_refresh() -> None:
    """A gated-out load supersedes no refresh that started after the terminal commit.

    #1161 / spec 21 §6.2 (ADR-0169), as the C# and Rust tests check. The load is
    admitted while ``has_more`` is True. In its admission notification a refresh
    commits a terminal page, and then a later refresh starts and holds its fetch
    before the load body runs. The refresh command refuses a second run while
    the first one executes, so the later refresh drives the refresh body. The
    asyncio ready queue runs the terminal refresh's commit, then the later
    refresh's start, then the load body.
    """
    loop = asyncio.get_running_loop()
    terminal: asyncio.Future[tuple[list[int], str | None]] = loop.create_future()
    later: asyncio.Future[tuple[list[int], str | None]] = loop.create_future()
    held = [terminal, later]
    terminal_entered = asyncio.Event()
    later_entered = asyncio.Event()
    entered = [terminal_entered, later_entered]
    calls: list[str | None] = []
    holding = False

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        calls.append(token)
        if token is None and holding and held:
            page = held.pop(0)
            entered.pop(0).set()
            return await page
        # Page 1. Before the fix the gated-out load refetched it here.
        return ([1], "1") if token is None else ([101], "2")

    sut: TokenPagedComposition[int, str] = TokenPagedComposition(fetch_next=fetch)
    await asyncio.wait_for(sut.load_more_command.execute_async(), HANG_GUARD)
    await asyncio.wait_for(sut.load_more_command.execute_async(), HANG_GUARD)
    assert sut.items == [1, 101]
    assert sut.current_token == "2"

    holding = True
    calls_before = len(calls)
    terminal_refresh = asyncio.create_task(sut.refresh_command.execute_async())
    await asyncio.wait_for(terminal_entered.wait(), HANG_GUARD)

    resets: list[object] = []
    sut.on_collection_changed.subscribe(resets.append)
    later_refresh: list[asyncio.Task[None]] = []

    def in_admission(_: None) -> None:
        if later_refresh or not sut.load_more_command.is_executing:
            return
        # The terminal refresh resumes first; the later refresh starts next.
        terminal.set_result(([1, 101, 555], None))
        later_refresh.append(asyncio.ensure_future(sut._refresh()))

    sut.load_more_command.can_execute_changed.subscribe(in_admission)

    await asyncio.wait_for(sut.load_more_command.execute_async(), HANG_GUARD)
    await asyncio.wait_for(terminal_refresh, HANG_GUARD)
    assert later_refresh, "the load was not admitted"
    assert later_entered.is_set(), "the later refresh did not start before the load body"
    assert sut.items == [1, 101, 555]
    assert sut.current_token is None
    assert sut.has_more is False
    # Only the two refreshes fetched; the gated-out load fetched nothing.
    assert calls[calls_before:] == [None, None]
    assert len(resets) == 1

    later.set_result(([7], "x"))
    await asyncio.wait_for(later_refresh[0], HANG_GUARD)
    assert sut.items == [7]
    assert sut.current_token == "x"
    assert sut.has_more is True
    assert len(resets) == 2


@pytest.mark.conformance("COL-027")
async def test_COL_027_refresh_clears_and_refetches_first_page() -> None:
    pages = [([1, 2], "next"), ([9], None)]

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        assert token is None
        return pages.pop(0)

    sut = TokenPagedComposition(fetch_next=fetch)

    await sut.load_more_command.execute_async()
    await sut.refresh_command.execute_async()

    assert sut.items == [9]
    assert sut.current_token is None
    assert sut.has_more is False


async def test_refresh_supersedes_an_older_in_flight_load_more() -> None:
    entered = [asyncio.Event(), asyncio.Event()]
    release = [asyncio.Event(), asyncio.Event()]
    calls = 0

    async def fetch(token: str | None) -> tuple[list[str], str | None]:
        nonlocal calls
        index = calls
        calls += 1
        entered[index].set()
        await release[index].wait()
        return ([f"page-{index}"], f"token-{index}")

    sut = TokenPagedComposition(fetch_next=fetch)
    load = asyncio.create_task(sut.load_more_command.execute_async())
    await asyncio.wait_for(entered[0].wait(), HANG_GUARD)

    refresh = asyncio.create_task(sut.refresh_command.execute_async())
    await asyncio.wait_for(entered[1].wait(), HANG_GUARD)
    release[1].set()
    await asyncio.wait_for(refresh, HANG_GUARD)
    assert sut.items == ["page-1"]

    release[0].set()
    await asyncio.wait_for(load, HANG_GUARD)

    assert sut.items == ["page-1"]
    assert sut.current_token == "token-1"


async def test_refresh_does_not_mutate_or_notify_when_disposed_during_fetch() -> None:
    page: asyncio.Future[tuple[list[int], str | None]] = asyncio.Future()

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return await page

    sut = TokenPagedComposition(fetch_next=fetch)
    collection_events: list[object] = []
    property_events: list[str] = []
    sut.on_collection_changed.subscribe(collection_events.append)
    sut.on_property_changed.subscribe(property_events.append)

    refresh = asyncio.create_task(sut.refresh_command.execute_async())
    await asyncio.sleep(0)
    sut.dispose()
    page.set_result(([9], None))
    await refresh

    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True
    assert collection_events == []
    assert property_events == []


async def test_refresh_comparer_reentrant_dispose_does_not_commit_or_fault() -> None:
    sut: TokenPagedComposition[int, str] | None = None

    def pages_equal(left: Sequence[int], right: Sequence[int]) -> bool:
        assert sut is not None
        sut.dispose()
        return left == right

    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1], "next")

    sut = TokenPagedComposition(fetch_next=fetch, pages_equal=pages_equal)

    await sut.refresh_command.execute_async()

    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True


@pytest.mark.conformance("COL-028")
async def test_COL_028_refresh_dedup_guard_suppresses_redundant_mutation() -> None:
    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1, 2], "next")

    sut = TokenPagedComposition(fetch_next=fetch)
    seen: list[object] = []
    sut.on_collection_changed.subscribe(seen.append)

    await sut.load_more_command.execute_async()
    await sut.refresh_command.execute_async()

    assert sut.items == [1, 2]
    assert len(seen) == 1


@pytest.mark.conformance("COL-029")
async def test_COL_029_token_paged_collection_changed_events_use_reset() -> None:
    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1, 2], None)

    sut = TokenPagedComposition(fetch_next=fetch)
    actions: list[str] = []
    sut.on_collection_changed.subscribe(lambda e: actions.append(e.action))

    await sut.load_more_command.execute_async()

    assert actions == ["reset"]


async def test_collection_observer_reentrant_dispose_stops_later_notifications() -> None:
    async def fetch(token: str | None) -> tuple[list[int], str | None]:
        return ([1], None)

    sut = TokenPagedComposition(fetch_next=fetch)
    property_events: list[str] = []
    sut.on_collection_changed.subscribe(lambda _: sut.dispose())
    sut.on_property_changed.subscribe(property_events.append)

    await sut.load_more_command.execute_async()

    assert sut.items == [1]
    assert property_events == []


@pytest.mark.conformance("COL-030")
async def test_COL_030_token_paged_auto_constructs_added_component_vms() -> None:
    child = ComponentVM.builder().name("child").with_null_services().build()

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return ([child], None)

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)
    constructed_at_reset: list[bool] = []
    sut.on_collection_changed.subscribe(
        lambda e: constructed_at_reset.append(child.is_constructed) if e.action == "reset" else None
    )

    await sut.load_more_command.execute_async()

    assert constructed_at_reset, "subscribers must observe the reset event"
    assert constructed_at_reset == [True] * len(constructed_at_reset), (
        "added component VMs are constructed before subscribers observe the reset"
    )
    assert child.is_constructed is True


def _fail_construct() -> None:
    raise RuntimeError("construct failed")


def _fail_destruct() -> None:
    raise RuntimeError("destruct failed")


@pytest.mark.conformance("COL-075")
async def test_COL_075_failed_auto_construct_load_rolls_back_the_page() -> None:
    first = ComponentVM.builder().name("first").with_null_services().build()
    second = (
        ComponentVM.builder()
        .name("second")
        .with_null_services()
        .on_construct(_fail_construct)
        .build()
    )
    third = ComponentVM.builder().name("third").with_null_services().build()
    page = [first, second, third]

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return (page, "next")

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)
    notifications: list[str] = []
    sut.on_collection_changed.subscribe(lambda e: notifications.append(e.action))
    sut.on_property_changed.subscribe(notifications.append)

    with pytest.raises(RuntimeError, match="construct failed"):
        await sut.load_more_command.execute_async()

    assert sut.items == []
    assert sut.current_token is None
    assert sut.has_more is True
    assert notifications == []
    assert [vm.status for vm in page] == [ConstructionStatus.DESTRUCTED] * 3


@pytest.mark.conformance("COL-075")
async def test_COL_075_failed_auto_construct_refresh_keeps_the_accumulator() -> None:
    kept = ComponentVM.builder().name("kept").with_null_services().build()
    fresh = [
        ComponentVM.builder().name("fresh-1").with_null_services().build(),
        ComponentVM.builder()
        .name("fresh-2")
        .with_null_services()
        .on_construct(_fail_construct)
        .build(),
        ComponentVM.builder().name("fresh-3").with_null_services().build(),
    ]
    pages: list[tuple[list[ComponentVM], str | None]] = [([kept], "next"), (fresh, None)]

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return pages.pop(0)

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)
    await sut.load_more_command.execute_async()
    notifications: list[str] = []
    sut.on_collection_changed.subscribe(lambda e: notifications.append(e.action))
    sut.on_property_changed.subscribe(notifications.append)

    with pytest.raises(RuntimeError, match="construct failed"):
        await sut.refresh_command.execute_async()

    assert sut.items == [kept]
    assert sut.current_token == "next"
    assert notifications == []
    assert [vm.status for vm in fresh] == [ConstructionStatus.DESTRUCTED] * 3
    assert kept.status is ConstructionStatus.CONSTRUCTED


@pytest.mark.conformance("COL-075")
async def test_COL_075_failed_auto_construct_load_keeps_a_prior_construct() -> None:
    prior = ComponentVM.builder().name("prior").with_null_services().build()
    prior.construct()
    fresh = ComponentVM.builder().name("fresh").with_null_services().build()
    bad = (
        ComponentVM.builder().name("bad").with_null_services().on_construct(_fail_construct).build()
    )
    page = [prior, fresh, bad]

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return (page, None)

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)

    with pytest.raises(RuntimeError, match="construct failed"):
        await sut.load_more_command.execute_async()

    assert sut.items == []
    assert prior.status is ConstructionStatus.CONSTRUCTED
    assert fresh.status is ConstructionStatus.DESTRUCTED
    assert bad.status is ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("COL-075")
async def test_COL_075_failed_rollback_raises_the_rollback_failure_once() -> None:
    stuck = (
        ComponentVM.builder().name("stuck").with_null_services().on_destruct(_fail_destruct).build()
    )
    bad = (
        ComponentVM.builder().name("bad").with_null_services().on_construct(_fail_construct).build()
    )

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return ([stuck, bad], "next")

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)

    with pytest.raises(RuntimeError, match="destruct failed") as raised:
        await sut.load_more_command.execute_async()

    assert isinstance(raised.value.__cause__, RuntimeError)
    assert str(raised.value.__cause__) == "construct failed"
    assert sut.items == []
    assert sut.current_token is None


@pytest.mark.conformance("COL-031")
def test_COL_031_paged_composition_observes_composite_collection_changes() -> None:
    composite: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("source")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    sut = PagedComposition(composite, page_size=2)
    seen: list[str] = []
    sut.on_property_changed.subscribe(seen.append)

    composite.add(ComponentVM.builder().name("a").with_null_services().build())

    assert sut.page_count == 1
    assert "items" in seen


@pytest.mark.conformance("COL-077")
async def test_COL_077_token_pager_never_disposes_the_items_it_holds() -> None:
    a1 = ComponentVM.builder().name("a1").with_null_services().build()
    a2 = ComponentVM.builder().name("a2").with_null_services().build()
    b1 = ComponentVM.builder().name("b1").with_null_services().build()
    b2 = ComponentVM.builder().name("b2").with_null_services().build()
    pages: list[tuple[list[ComponentVM], str | None]] = [([a1, a2], "next"), ([b1, b2], None)]

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return pages.pop(0)

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True)
    await sut.load_more_command.execute_async()
    await sut.refresh_command.execute_async()

    assert a1.status == ConstructionStatus.CONSTRUCTED
    assert a2.status == ConstructionStatus.CONSTRUCTED
    sut.dispose()
    sut.dispose()
    assert [vm.status for vm in (a1, a2, b1, b2)] == [ConstructionStatus.CONSTRUCTED] * 4


@pytest.mark.conformance("COL-078")
async def test_COL_078_empty_token_page_publishes_no_reset() -> None:
    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return ([], None)

    sut = TokenPagedComposition(fetch_next=fetch)
    events: list[str] = []
    sut.on_collection_changed.subscribe(lambda event: events.append(event.action))
    sut.on_property_changed.subscribe(events.append)

    await sut.load_more_command.execute_async()

    assert events == ["items", "current_token", "has_more"]
    assert sut.has_more is False


@dataclass
class _Vm:
    """A fetched item. Equal by name, so a refresh can retain it; `tag` names the fetch."""

    name: str
    tag: str = field(compare=False)


@pytest.mark.conformance("COL-079")
async def test_COL_079_cleanup_item_runs_once_for_each_displaced_and_held_item() -> None:
    log: list[str] = []
    pages: list[tuple[list[_Vm], str | None]] = [
        ([_Vm("a", "a1"), _Vm("b", "a2")], "next"),
        ([_Vm("c", "b1"), _Vm("d", "b2")], None),
    ]

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        return pages.pop(0)

    sut = TokenPagedComposition(
        fetch_next=fetch, cleanup_item=lambda vm: log.append(f"released {vm.tag}")
    )
    sut.on_collection_changed.subscribe(lambda event: log.append(f"event {event.action}"))
    await sut.load_more_command.execute_async()
    log.clear()

    await sut.refresh_command.execute_async()
    assert log == ["event reset", "released a1", "released a2"]

    sut.dispose()
    assert log[3:] == ["released b1", "released b2"]
    sut.dispose()
    assert len(log) == 5


@pytest.mark.conformance("COL-079")
async def test_COL_079_without_cleanup_item_refresh_and_dispose_run_unchanged() -> None:
    pages: list[tuple[list[_Vm], str | None]] = [
        ([_Vm("a", "a1")], "next"),
        ([_Vm("b", "b1")], None),
    ]

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        return pages.pop(0)

    sut = TokenPagedComposition(fetch_next=fetch)
    await sut.load_more_command.execute_async()
    await sut.refresh_command.execute_async()

    assert [vm.tag for vm in sut.items] == ["b1"]
    sut.dispose()
    sut.dispose()
    assert [vm.tag for vm in sut.items] == ["b1"]


@pytest.mark.conformance("COL-080")
async def test_COL_080_refresh_page_that_keeps_the_accumulator_is_released() -> None:
    released: list[str] = []
    pages: list[tuple[list[_Vm], str | None]] = [
        ([_Vm("a", "held-a"), _Vm("b", "held-b")], "next"),
        ([_Vm("a", "fresh-a"), _Vm("b", "fresh-b")], None),
    ]

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        return pages.pop(0)

    sut = TokenPagedComposition(fetch_next=fetch, cleanup_item=lambda vm: released.append(vm.tag))
    await sut.load_more_command.execute_async()
    await sut.refresh_command.execute_async()

    assert [vm.tag for vm in sut.items] == ["held-a", "held-b"]
    assert sut.current_token is None
    assert released == ["fresh-a", "fresh-b"]


@pytest.mark.conformance("COL-080")
async def test_COL_080_load_page_that_a_later_refresh_supersedes_is_released() -> None:
    released: list[str] = []
    gate: asyncio.Future[tuple[list[_Vm], str | None]] = asyncio.get_running_loop().create_future()
    started = asyncio.Event()
    calls = 0

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        nonlocal calls
        calls += 1
        if calls == 1:
            return ([_Vm("a", "first")], "t1")
        if calls == 2:
            started.set()
            return await gate
        return ([_Vm("b", "refresh")], None)

    sut = TokenPagedComposition(fetch_next=fetch, cleanup_item=lambda vm: released.append(vm.tag))
    await sut.load_more_command.execute_async()
    stale_load = asyncio.create_task(sut.load_more_command.execute_async())
    await started.wait()
    await sut.refresh_command.execute_async()
    gate.set_result(([_Vm("c", "stale")], None))
    await stale_load

    assert [vm.tag for vm in sut.items] == ["refresh"]
    assert released == ["first", "stale"]


async def _await_ignoring_cancel(
    future: asyncio.Future[tuple[list[_Vm], str | None]],
) -> tuple[list[_Vm], str | None]:
    """Await a page even when the caller is cancelled, like a fetch that cannot abort.

    `dispose()` cancels the in-flight load, so only a fetch that ignores cancellation
    hands the composition a page after dispose.
    """
    while True:
        try:
            return await asyncio.shield(future)
        except asyncio.CancelledError:
            continue


@pytest.mark.conformance("COL-080")
async def test_COL_080_load_page_that_completes_after_dispose_is_released() -> None:
    released: list[str] = []
    gate: asyncio.Future[tuple[list[_Vm], str | None]] = asyncio.get_running_loop().create_future()
    started = asyncio.Event()
    calls = 0

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        nonlocal calls
        calls += 1
        if calls == 1:
            return ([_Vm("a", "held")], "t1")
        started.set()
        return await _await_ignoring_cancel(gate)

    sut = TokenPagedComposition(fetch_next=fetch, cleanup_item=lambda vm: released.append(vm.tag))
    await sut.load_more_command.execute_async()
    load = asyncio.create_task(sut.load_more_command.execute_async())
    await started.wait()
    sut.dispose()
    gate.set_result(([_Vm("b", "late")], None))
    await load

    assert [vm.tag for vm in sut.items] == ["held"]
    assert released == ["held", "late"]


@pytest.mark.conformance("COL-080")
async def test_COL_080_auto_construct_page_that_rolls_back_is_released_after_the_rollback() -> None:
    first = ComponentVM.builder().name("first").with_null_services().build()
    second = (
        ComponentVM.builder()
        .name("second")
        .with_null_services()
        .on_construct(_fail_construct)
        .build()
    )
    third = ComponentVM.builder().name("third").with_null_services().build()
    page = [first, second, third]
    released: list[ComponentVM] = []
    statuses_at_release: list[ConstructionStatus] = []

    def cleanup(vm: ComponentVM) -> None:
        released.append(vm)
        statuses_at_release.append(vm.status)

    async def fetch(token: str | None) -> tuple[list[ComponentVM], str | None]:
        return (page, "next")

    sut = TokenPagedComposition(fetch_next=fetch, auto_construct_on_add=True, cleanup_item=cleanup)

    with pytest.raises(RuntimeError, match="construct failed"):
        await sut.load_more_command.execute_async()

    assert sut.items == []
    assert released == [first, second, third]
    assert statuses_at_release == [ConstructionStatus.DESTRUCTED] * 3


@pytest.mark.conformance("COL-081")
async def test_COL_081_failing_cleanup_item_skips_no_later_cleanup() -> None:
    seen: list[str] = []
    events: list[str] = []
    pages: list[tuple[list[_Vm], str | None]] = [
        ([_Vm("a", "a1"), _Vm("b", "a2")], "next"),
        ([_Vm("c", "b1")], None),
    ]

    async def fetch(token: str | None) -> tuple[list[_Vm], str | None]:
        return pages.pop(0)

    def cleanup(vm: _Vm) -> None:
        seen.append(vm.tag)
        if vm.tag == "a1":
            raise RuntimeError("cleanup failed")

    sut = TokenPagedComposition(fetch_next=fetch, cleanup_item=cleanup)
    sut.on_collection_changed.subscribe(lambda event: events.append(event.action))
    sut.on_property_changed.subscribe(events.append)
    await sut.load_more_command.execute_async()
    events.clear()

    await sut.refresh_command.execute_async()

    assert seen == ["a1", "a2"]
    assert events == ["reset", "items", "current_token", "has_more"]
    assert [vm.tag for vm in sut.items] == ["b1"]
