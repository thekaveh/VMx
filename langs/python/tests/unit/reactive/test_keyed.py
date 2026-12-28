"""Keyed resources (R14.1 to R14.7): ``_keyed_resource``, ``_follow_key`` and their driver.

The prototype's ``keyed.test.ts``, then the policy options, the error route, a
consumer ``reset()`` and what only a scheduled start can show: its start window.
"""

from __future__ import annotations

import asyncio
import gc
import logging
import sys
import weakref
from collections.abc import Callable, Coroutine
from concurrent.futures import Future
from typing import Any

import pytest

from tests.unit.reactive.keyed_support import (
    Loads,
    Owner,
    constructed,
    loaded,
    on_state,
    ready,
    settle,
    text,
)
from tests.unit.reactive.native_support import Probe, messages, probe
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.vm_support import is_activated, node_of, services, state_of
from vmx._reactive.errors import ReactiveWriteError
from vmx.forwarding.component import ForwardingComponentVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub
from vmx.state import async_resource_vm
from vmx.state.async_resource_vm import AsyncResourceRetention, AsyncResourceStatus, AsyncResourceVM
from vmx.tree.walk import walk

pytestmark = pytest.mark.usefixtures("native_tracking")


def _resource(loader: Callable[[], Any], name: str = "resource") -> AsyncResourceVM[Any]:
    return AsyncResourceVM(name=name, loader=loader, **services())


def _following(vm: Host, loads: Loads, **options: Any) -> AsyncResourceVM[Any]:
    """A resource of *vm* whose loader reads ``n``, with a driver that follows it."""
    resource = vm._member(_resource(lambda: loads.load(vm.n)))
    vm._follow_key(resource, **{"key": lambda: vm.n, "auto_load": True, **options})
    return resource


def _other_tasks() -> list[asyncio.Task[Any]]:
    """The tasks of the loop that did not end, without the test's own."""
    return [task for task in asyncio.all_tasks() if task is not asyncio.current_task()]


# ── The keyed resource (R14.1, R14.5) ────────────────────────────────────────


def test_keyed_resource_member_has_the_services_and_the_name_of_its_owner() -> None:
    """R14.1, R11.1."""
    vm = Owner()
    assert type(vm.query) is AsyncResourceVM
    assert (vm.query.name, vm.query.hint) == ("owner:resource", "")
    assert vm.query.hub is vm.hub
    assert vm.query._dispatcher is vm._dispatcher
    assert vm.query in list(walk(vm))
    vm.construct()
    assert vm.query.status is ConstructionStatus.CONSTRUCTED
    vm.dispose()
    assert vm.query.status is ConstructionStatus.DISPOSED


async def test_keyed_resource_member_takes_its_name_retention_and_cleanup() -> None:
    """R14.1."""
    cleaned: list[str] = []
    vm = await ready(
        name="pages",
        retention=AsyncResourceRetention.RETAIN_PREVIOUS,
        cleanup_value=cleaned.append,
    )
    assert vm.query.name == "pages"
    vm.set(topic="t2")
    await settle()
    assert vm.query.state.value_or(None) == "data(t1)"
    await vm.loads.finish()
    assert (vm.text, cleaned) == ("data(t2)", ["data(t1)"])


async def test_keyed_resource_on_demand_then_the_key_drives_reloads_and_the_latest_wins() -> None:
    """R14.4 rule 2, R14.5."""
    vm = await constructed(auto_load=False)
    vm.set(topic="t0")
    await settle()
    assert vm.loads.keys == []
    vm.set(topic="t1")
    vm.loads.stubborn = True
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    await vm.loads.finish()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")
    vm.set(topic="t2")
    await settle()
    vm.set(topic="t3")
    await settle()
    assert vm.loads.keys == ["t1", "t2", "t3"]
    await vm.loads.finish(1)
    assert vm.text == "Loading"
    await vm.loads.finish(2)
    assert vm.text == "data(t3)"
    await load


async def test_keyed_resource_auto_load_loads_at_construct_and_its_state_is_tracked() -> None:
    """R14.4 rule 1, R15.1."""
    hub = MessageHub()
    vm = Owner(hub, auto_load=True)
    vm.query.construct()
    await settle()
    assert vm.loads.keys == []
    log = messages(hub, "owner")
    vm.construct()
    await settle()
    assert vm.loads.keys == ["t1"]
    await vm.loads.finish()
    assert vm.text == "data(t1)"
    assert "owner.text" in log


def test_keyed_resource_inside_a_computed_raises_and_builds_nothing() -> None:
    """R12.10, R16.7."""
    vm: Probe = probe(MessageHub(), lambda: vm._keyed_resource(key=lambda: 1, load=Loads().load))
    with pytest.raises(ReactiveWriteError, match="_keyed_resource"):
        _ = vm.value
    assert vm._registered_members() == []


def test_keyed_resource_after_the_disposal_started_is_disposed_and_gets_no_driver() -> None:
    """R11.4, R12.2."""
    vm = Host()
    vm.dispose()
    resource: AsyncResourceVM[Any] = vm._keyed_resource(key=lambda: vm.n, load=Loads().load)
    assert resource.status is ConstructionStatus.DISPOSED
    assert state_of(vm).reactions == []


async def test_keyed_resource_with_native_tracking_off_loads_only_on_demand(
    native_tracking_off: None,
) -> None:
    """Proposal §7.1: the driver is a reaction; the resource works without one."""
    vm = await constructed()
    assert (vm.loads.keys, state_of(vm).reactions) == ([], [])
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    await vm.loads.finish()
    await load
    assert (vm.loads.keys, text(vm.query)) == (["t1"], "data(t1)")


# ── The destruct and construct cycle (R14.2 to R14.4) ────────────────────────


async def test_follow_key_a_disable_cancels_a_load_and_the_enable_loads_again() -> None:
    """R14.4 rules 1 and 3."""
    vm = await constructed()
    assert vm.text == "Loading"
    vm.set(hidden=True)
    assert vm.text == "Idle"
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]


async def test_follow_key_a_key_change_while_disabled_loads_at_the_enable() -> None:
    """R14.4 rules 1 and 4."""
    vm = await ready()
    vm.set(hidden=True)
    vm.set(topic="t2")
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_follow_key_a_destruct_cancels_and_a_construct_follows_the_key_again() -> None:
    """R14.4 rules 1 and 3, R13.2 step 3."""
    vm = await constructed()
    vm.destruct()
    assert vm.text == "Idle"
    vm.construct()
    await settle()
    assert vm.loads.keys == ["t1", "t1"]
    await vm.loads.finish()
    vm.destruct()
    vm.set(topic="t3")
    await settle()
    assert vm.loads.keys == ["t1", "t1"]
    vm.construct()
    await settle()
    assert vm.loads.keys == ["t1", "t1", "t3"]


async def test_follow_key_an_error_loads_again_at_the_enable() -> None:
    """R14.4 rule 1."""
    vm = await constructed()
    await vm.loads.fail()
    assert vm.text == "Error"
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]


async def test_follow_key_without_cancel_when_disabled_keeps_the_load() -> None:
    """R14.4 rule 3."""
    vm = await constructed(cancel_when_disabled=False)
    vm.set(hidden=True)
    await settle()
    assert vm.text == "Loading"
    await vm.loads.finish()
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")


async def test_follow_key_a_resource_that_is_not_idle_reloads_at_its_first_enable() -> None:
    """R14.3: the started key is unset, also for a seeded resource."""
    vm = Host()
    loads = Loads()
    resource: AsyncResourceVM[Any] = AsyncResourceVM(
        name="seeded", loader=lambda: loads.load(vm.n), initial_value="seed", **services()
    )
    vm._follow_key(vm._member(resource), key=lambda: vm.n)
    vm.construct()
    await settle()
    assert (loads.keys, text(resource)) == ([0], "Loading")


async def test_follow_key_takes_the_key_of_a_consumer_load_at_its_loading_entry() -> None:
    """R14.3: whoever started the load."""
    vm = Host()
    loads = Loads()
    resource = _following(vm, loads, auto_load=False)
    vm.construct()
    vm.set(n=1)
    load = asyncio.ensure_future(resource.load())
    await settle()
    await loads.finish()
    vm.destruct()
    vm.construct()
    await settle()
    assert loads.keys == [1]
    vm.set(n=2)
    await settle()
    assert loads.keys == [1, 2]
    await load


async def test_follow_key_keeps_the_started_key_when_key_raises_at_a_loading_entry() -> None:
    """R14.4 rule 6: the load of a consumer, while ``key()`` raises."""

    def key() -> int:
        if vm.other:
            raise ValueError("no key")
        return vm.n

    vm = Host()
    loads = Loads()
    resource = _following(vm, loads, key=key)
    vm.construct()
    await settle()
    vm.set(other=1)
    reload = asyncio.ensure_future(resource.reload())
    await settle()
    await loads.finish()
    vm.set(other=0)
    await settle()
    assert loads.keys == [0, 0]
    await reload


async def test_follow_key_a_change_that_is_no_key_change_loads_nothing() -> None:
    """R14.4 rule 2: in Error and in Idle too, where no data is current."""
    vm = Host()
    loads = Loads()
    resource = _following(vm, loads, enabled=lambda: vm.other >= 0)
    vm.construct()
    await settle()
    await loads.fail()
    vm.set(other=1)
    await settle()
    resource.reset()
    vm.set(other=2)
    await settle()
    assert loads.keys == [0]


async def test_follow_key_a_destruct_while_disabled_keeps_a_consumer_load() -> None:
    """R14.4 rule 3: only when E turns false."""
    vm = await constructed(auto_load=False)
    vm.set(hidden=True)
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    vm.destruct()
    assert vm.query.state.status is AsyncResourceStatus.LOADING
    await vm.loads.finish()
    await load


async def test_follow_key_on_subclass_drives_the_resource_itself() -> None:
    """R14.2: a view-model that subclasses the resource; the driver does not activate it."""

    class Page(AsyncResourceVM[str]):
        range: str

        def __init__(self) -> None:
            super().__init__(name="page", loader=lambda: loads.load(self.range), **services())
            self.set = self._observable(range="a")
            self._follow_key(self, key=lambda: self.range, auto_load=True)

    loads = Loads()
    page = Page()
    assert not is_activated(page)
    page.construct()
    await settle()
    await loads.finish()
    page.set(range="b")
    await settle()
    await loads.finish()
    assert (loads.keys, text(page)) == (["a", "b"], "data(b)")
    page.dispose()


async def test_follow_key_a_driver_of_on_construct_ends_with_that_construct() -> None:
    """R12.10: one driver per construct."""
    vm = Host()
    loads = Loads()
    resource = vm._member(_resource(lambda: loads.load(vm.n)))
    vm.on["construct"] = lambda: vm._follow_key(resource, key=lambda: vm.n, auto_load=True)
    vm.construct()
    await settle()
    vm.destruct()
    vm.construct()
    vm.set(n=1)
    await settle()
    assert (loads.keys, len(state_of(vm).reactions)) == ([0, 1], 1)


# ── The policy options (R14.6) ───────────────────────────────────────────────


async def test_policy_retry_on_enable_false_keeps_an_error_until_the_key_changes() -> None:
    """R14.6."""
    vm = await constructed(retry_on_enable=False)
    await vm.loads.fail()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Error")
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_policy_resume_cancelled_first_load_false_keeps_the_first_load_on_demand() -> None:
    """R14.6: until a load enters Loading, neither the enable nor a key change loads."""
    vm = await constructed(auto_load=False, resume_cancelled_first_load=False)
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    vm.set(hidden=True)
    vm.set(hidden=False)
    vm.set(topic="t2")
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Idle")
    again = asyncio.ensure_future(vm.query.load())
    await settle()
    await vm.loads.finish()
    vm.set(topic="t3")
    await settle()
    assert vm.loads.keys == ["t1", "t2", "t3"]
    await load
    await again


async def test_policy_resume_cancelled_first_load_false_still_resumes_a_later_load() -> None:
    """R14.6: a load that superseded the first one, or came after it, is no first load."""
    options: dict[str, Any] = {"auto_load": False, "resume_cancelled_first_load": False}
    first = await constructed(**options)
    load = asyncio.ensure_future(first.query.load())
    await settle()
    first.set(topic="t2")
    await settle()
    first.set(hidden=True)
    first.set(hidden=False)
    await settle()
    assert first.loads.keys == ["t1", "t2", "t2"]
    # The same while the superseding load waits for its start.
    vm = await constructed(**options)
    other = asyncio.ensure_future(vm.query.load())
    await settle()
    vm.set(topic="t2")
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t2"]
    await load
    await other


async def test_policy_with_auto_load_a_cancelled_first_load_starts_again() -> None:
    """R14.6: ``auto_load`` still loads a resource that counts as never started."""
    vm = await constructed(resume_cancelled_first_load=False)
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]


async def test_policy_the_default_resumes_a_cancelled_first_load() -> None:
    """R14.6: also without ``auto_load``."""
    vm = await constructed(auto_load=False)
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]
    await load


# ── The error route (R14.7) ──────────────────────────────────────────────────


class _Routes:
    """What reaches the two ``errors`` channels, the loop's handler and the graph's log."""

    def __init__(self, vm: Owner) -> None:
        self.log: list[str] = []
        for name in ("load", "reload"):
            command = getattr(vm.query, f"{name}_command")
            command.errors.subscribe(lambda error, name=name: self.log.append(f"{name}: {error}"))
        asyncio.get_running_loop().set_exception_handler(
            lambda _loop, context: self.log.append(f"loop: {context['message']}")
        )


def _fail_once(vm: Owner, status: AsyncResourceStatus, then: Callable[[], None]) -> None:
    """A ``can_execute_changed`` observer that raises once, at the publication of *status*."""
    failed = False

    def on_next(_: None) -> None:
        nonlocal failed
        if vm.query.state.status is status and not failed:
            failed = True
            then()
            raise RuntimeError("observer")

    vm.query.cancel_command.can_execute_changed.subscribe(on_next)


async def test_error_route_goes_to_the_command_whose_intent_ran(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.7, spec/04 §10.4."""
    vm = Owner(auto_load=True)
    routes = _Routes(vm)
    _fail_once(vm, AsyncResourceStatus.READY, lambda: None)
    vm.construct()
    await settle()
    await vm.loads.finish()
    assert (vm.text, routes.log) == ("data(t1)", ["load: observer"])
    _fail_once(vm, AsyncResourceStatus.READY, lambda: None)
    vm.set(topic="t2")
    await settle()
    await vm.loads.finish()
    gc.collect()
    await settle()
    assert (vm.text, routes.log) == ("data(t2)", ["load: observer", "reload: observer"])
    assert caplog.records == []


async def test_error_route_of_a_failing_loading_observer_is_the_log(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """ADR-0276: the Loading publication is stream-fed, so the intent does not fail."""
    vm = Owner(auto_load=True)
    routes = _Routes(vm)
    _fail_once(vm, AsyncResourceStatus.LOADING, lambda: None)
    vm.construct()
    await settle()
    await vm.loads.finish()
    assert (vm.text, routes.log) == ("data(t1)", [])
    assert [record.levelno for record in caplog.records] == [logging.ERROR]


async def test_error_route_after_dispose_drops_the_failure(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.7: the observer disposes the resource, then fails the intent."""
    vm = Owner(auto_load=True)
    routes = _Routes(vm)
    _fail_once(vm, AsyncResourceStatus.READY, vm.query.dispose)
    vm.construct()
    await settle()
    await vm.loads.finish()
    gc.collect()
    await settle()
    assert (vm.query.status, routes.log) == (ConstructionStatus.DISPOSED, [])
    assert caplog.records == []


async def test_error_route_skips_a_cancellation() -> None:
    """R14.7: a cancelled start and a cancelled load are no failure."""
    vm = await constructed()
    routes = _Routes(vm)
    vm.set(hidden=True)
    vm.set(hidden=False)
    vm.set(hidden=True)
    await settle()
    assert (vm.loads.keys, routes.log) == (["t1"], [])


def test_error_route_of_a_start_that_cannot_be_scheduled(
    monkeypatch: pytest.MonkeyPatch, recwarn: pytest.WarningsRecorder
) -> None:
    """R14.7: it goes to the command whose intent would have run, and leaves no start waiting."""

    def refuse(_coroutine: Coroutine[Any, Any, None]) -> Future[None]:
        raise RuntimeError("no thread")

    monkeypatch.setattr(async_resource_vm, "submit_background", refuse)
    vm = Host()
    resources: list[AsyncResourceVM[Any]] = [
        AsyncResourceVM(name="new", loader=lambda: Loads().load(1), **services()),
        AsyncResourceVM(
            name="seeded", loader=lambda: Loads().load(1), initial_value=1, **services()
        ),
    ]
    errors: list[str] = []
    for resource in resources:
        for name in ("load", "reload"):
            command = getattr(resource, f"{name}_command")
            command.errors.subscribe(lambda error, name=name: errors.append(f"{name}: {error}"))
        vm._follow_key(resource, key=lambda: vm.n, auto_load=True)
    vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert errors == ["load: no thread", "reload: no thread"]
    vm.set(n=1)
    assert errors == ["load: no thread", "reload: no thread", "reload: no thread"]
    gc.collect()
    assert [str(warning.message) for warning in recwarn] == []


# ── A consumer reset() ───────────────────────────────────────────────────────


async def test_reset_after_a_driver_load_starts_no_load_until_the_key_changes() -> None:
    """R14.3 with ADR-0303: as a consumer ``cancel()``, it changes no driver state."""
    vm = await ready()
    vm.query.reset()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Idle")
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_reset_during_a_driver_load_is_no_cancelled_first_load() -> None:
    """R14.6: the resource still counts as started, so a key change loads."""
    vm = await constructed(resume_cancelled_first_load=False, auto_load=True)
    vm.query.reset()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Idle")
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


# ── The start window (R14.4 rules 2, 3 and 5) ────────────────────────────────


async def test_start_window_a_disable_cancels_a_start_that_waits() -> None:
    """R14.4 rule 3: it counts as a load in flight, so the enable loads."""
    hub = MessageHub()
    vm = Owner(hub, auto_load=True)
    log = messages(hub, "owner:resource")
    vm.construct()
    [start] = _other_tasks()
    vm.set(hidden=True)
    del log[:]
    await settle()
    assert (start.cancelled(), vm.loads.keys, vm.text, log) == (True, [], "Idle", [])
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1"]


async def test_start_window_a_disable_of_a_reload_that_waits_marks_it_outdated() -> None:
    """R14.4 rule 3: as in the other flavors, where the load entered Loading already."""
    vm = await ready()
    vm.set(topic="t2")
    vm.set(hidden=True)
    vm.set(topic="t1")
    await settle()
    assert vm.text == "data(t1)"
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]


async def test_start_window_a_destruct_cancels_a_start_that_waits() -> None:
    """R13.2 step 3."""
    vm = Owner(auto_load=True)
    vm.construct()
    vm.destruct()
    await settle()
    assert vm.loads.keys == []
    vm.construct()
    await settle()
    assert vm.loads.keys == ["t1"]


async def test_start_window_without_cancel_when_disabled_the_start_runs() -> None:
    """R14.4 rule 3."""
    vm = Owner(auto_load=True, cancel_when_disabled=False)
    vm.construct()
    vm.set(hidden=True)
    await settle()
    assert vm.loads.keys == ["t1"]


async def test_start_window_two_key_changes_start_one_load_with_the_latest_key() -> None:
    """R14.4 rule 2, R14.1."""
    vm = await ready()
    vm.set(topic="t2")
    vm.set(topic="t3")
    assert len(_other_tasks()) == 1
    await settle()
    assert vm.loads.keys == ["t1", "t3"]


async def test_start_window_a_key_that_changes_back_starts_no_load() -> None:
    """R14.4 rule 4: the data is current, or its load is in flight."""
    vm = await ready()
    vm.set(topic="t2")
    vm.set(topic="t1")
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")
    vm.set(topic="t2")
    await settle()
    vm.set(topic="t3")
    vm.set(topic="t2")
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1", "t2"], "Loading")


async def test_start_window_a_key_that_raises_when_the_start_runs_skips_nothing(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.1: the start runs, and its loader fails the load with the error."""
    broken = False

    def key() -> str:
        if broken:
            raise ValueError("no key")
        return vm.topic

    vm = Owner(auto_load=True, key=key, equals=lambda a, b: a[0] == b[0] and a[1] == b[1])
    await loaded(vm)
    vm.set(topic="t2")
    broken = True
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Error")
    assert stream_fed(caplog) == []


async def test_start_window_an_outdated_start_runs_also_for_the_started_key() -> None:
    """R14.4 rule 1: a kept value of the same key does not end the start."""
    vm = await ready(retention=AsyncResourceRetention.RETAIN_PREVIOUS)
    reload = asyncio.ensure_future(vm.query.reload())
    await settle()
    vm.set(hidden=True)
    assert vm.text == "data(t1)"
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1", "t1", "t1"], "Loading")
    await reload


async def test_start_window_another_callers_load_takes_the_place_of_the_start() -> None:
    """R14.3: its Loading entry clears the marks, and one load runs."""
    vm = Owner(auto_load=True)
    load = asyncio.ensure_future(vm.query.load())
    vm.construct()
    await settle()
    assert vm.loads.keys == ["t1"]
    await vm.loads.finish()
    # A disable then cancels that load, and the start that it replaced does not run.
    vm = Owner(auto_load=True)
    other = asyncio.ensure_future(vm.query.load())
    on_state(vm.query, "Loading", lambda: vm.set(hidden=True))
    vm.construct()
    await settle()
    assert (vm.loads.keys, vm.text) == ([], "Idle")
    await load
    await other


async def test_start_window_a_replaced_start_compares_no_key() -> None:
    """R14.3: the entry of the other load ended it, also when no two keys are equal."""
    entries: list[str] = []
    vm: Owner = Owner(auto_load=True, key=lambda: [vm.topic], equals=lambda a, b: a is b)
    on_state(vm.query, "Loading", lambda: entries.append(vm.topic))
    load = asyncio.ensure_future(vm.query.load())
    vm.construct()
    await settle()
    assert (vm.loads.keys, entries) == ([["t1"]], ["t1"])
    await vm.loads.finish()
    await load


@pytest.mark.parametrize("show", [False, True])
async def test_start_window_a_disable_while_the_old_value_is_released(show: bool) -> None:
    """R14.4 rule 3: the intent runs, and the resource is not Loading yet."""

    def hide(_value: str) -> None:
        vm.set(hidden=True)
        if show:
            vm.set(hidden=False)

    vm = await ready(cleanup_value=hide)
    vm.set(topic="t2")
    await settle()
    if not show:
        assert (vm.loads.keys, vm.text) == (["t1"], "Idle")
        vm.set(hidden=False)
        await settle()
    assert vm.loads.keys == ["t1", "t2"]
    await vm.loads.finish()
    assert vm.text == "data(t2)"


async def test_start_window_a_key_change_while_the_old_value_is_released() -> None:
    """R14.1: the start that runs reads the latest key; it starts no second one."""
    vm: Owner = await ready(cleanup_value=lambda _value: vm.set(topic="t3"))
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t3"]


async def test_start_window_a_key_change_after_a_reset_of_the_running_start_loads() -> None:
    """R14.4 rule 2: a reset while the old value is released ends the start without a load."""

    def reset(_value: str) -> None:
        vm.query.reset()
        if vm.topic == "t2":
            vm.set(topic="t3")

    vm: Owner = await ready(cleanup_value=reset)
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t3"]


async def test_start_window_a_cancelled_start_without_a_loading_entry_takes_no_other_load() -> None:
    """R14.4 rule 3: the load of a consumer that follows it stays."""

    def reset(_value: str) -> None:
        vm.query.reset()
        vm.set(hidden=True)
        loads.append(asyncio.ensure_future(vm.query.load()))

    loads: list[asyncio.Future[None]] = []
    vm: Owner = await ready(cleanup_value=reset)
    vm.set(topic="t2")
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1", "t2"], "Loading")


async def test_start_window_a_start_that_someone_else_cancelled_leaves_nothing_behind() -> None:
    """R14.4 rule 5: as at the end of an event loop."""
    vm = await ready()
    vm.set(topic="t2")
    for task in _other_tasks():
        task.cancel()
    await settle()
    assert vm.loads.keys == ["t1"]
    vm.set(topic="t3")
    await settle()
    assert vm.loads.keys == ["t1", "t3"]


async def test_start_window_a_start_that_ends_keeps_the_one_that_waits() -> None:
    """R14.4 rule 2: an observer of the Ready message changes the key."""
    vm = await constructed()
    on_state(vm.query, "Ready", lambda: vm.set(topic="t2"))
    await vm.loads.finish()
    assert vm.loads.keys == ["t1", "t2"]


async def test_start_window_the_start_of_a_removed_driver_still_runs_when_it_keeps_loads() -> None:
    """R14.4 rule 3 without ``cancel_when_disabled``: it counts as a load in flight."""
    vm = Host()
    loads = Loads()
    resource = vm._member(_resource(lambda: loads.load(vm.n)))
    remove = vm._follow_key(resource, key=lambda: vm.n, auto_load=True, cancel_when_disabled=False)
    vm.construct()
    await settle()
    await loads.finish()
    vm.set(n=1)
    remove()
    await settle()
    assert loads.keys == [0, 1]


def _run_tasks_eagerly() -> None:
    eager: Any = getattr(asyncio, "eager_task_factory")  # noqa: B009 (Python 3.12 has it)
    asyncio.get_running_loop().set_task_factory(eager)


@pytest.mark.skipif(sys.version_info < (3, 12), reason="eager tasks need Python 3.12")
@pytest.mark.parametrize("hide", [False, True])
async def test_start_window_an_eager_task_enters_loading_at_the_start(hide: bool) -> None:
    """R14.4 rule 5: the intent runs before the resource returned its task."""

    def on_cleanup(_value: str) -> None:
        if hide:
            vm.set(hidden=True)

    vm = await ready(cleanup_value=on_cleanup)
    _run_tasks_eagerly()
    vm.set(topic="t2")
    assert (vm.loads.keys, vm.text) == (["t1", "t2"], "Idle" if hide else "Loading")
    await settle()
    assert vm.text == ("Idle" if hide else "Loading")


@pytest.mark.skipif(sys.version_info < (3, 12), reason="eager tasks need Python 3.12")
async def test_start_window_an_eager_load_of_an_effect_makes_the_key_no_dependency() -> None:
    """R14.1: the loader reads ``key()`` untracked."""
    vm = Owner()
    runs: list[asyncio.Future[None]] = []
    vm._effect(lambda: runs.append(asyncio.ensure_future(vm.query.load())))
    _run_tasks_eagerly()
    vm.construct()
    assert (vm.loads.keys, len(runs)) == (["t1"], 1)
    vm.set(topic="t2")
    assert len(runs) == 1


@pytest.mark.skipif(sys.version_info < (3, 12), reason="eager tasks need Python 3.12")
async def test_start_window_an_eager_loader_reports_the_key_of_its_load() -> None:
    """R14.3: a key that an observer of the Loading message writes is loaded, not lost."""
    vm = await ready()
    on_state(vm.query, "Loading", lambda: vm.set(topic="t3"))
    _run_tasks_eagerly()
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2", "t3"]


# ── No event loop ────────────────────────────────────────────────────────────


def test_no_loop_the_start_goes_to_the_background_loop(monkeypatch: pytest.MonkeyPatch) -> None:
    """R14.4 (table): as ``AsyncRelayCommand.execute()`` does."""
    submitted: list[Future[None]] = []

    def submit(coroutine: Coroutine[Any, Any, None]) -> Future[None]:
        coroutine.close()
        submitted.append(Future())
        return submitted[-1]

    monkeypatch.setattr(async_resource_vm, "submit_background", submit)
    resource = _resource(lambda: Loads().load(1))
    assert resource._start_for_driver() is submitted[0]
    resource.dispose()
    assert resource._start_for_driver() is None
    assert len(submitted) == 1


# ── Failures of the selectors (R14.1, R14.4 rule 6) ──────────────────────────


async def test_throwing_key_keeps_the_last_key_and_is_reported_once(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.4 rule 6, R16.5: once per transition into error."""

    def key() -> int:
        if vm.n < 0:
            raise ValueError(f"bad page {vm.n}")
        return vm.n

    vm = Host()
    loads = Loads()
    _following(vm, loads, key=key)
    vm.construct()
    await settle()
    await loads.finish()
    vm.set(n=-1)
    vm.set(n=-2)
    vm.set(n=2)
    await settle()
    assert (loads.keys, stream_fed(caplog)) == ([0, 2], ["bad page -1"])
    vm.set(n=-3)
    assert stream_fed(caplog) == ["bad page -3"]


async def test_throwing_enabled_reads_as_false_and_is_reported_once(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.3, R14.4 rule 6."""

    def enabled() -> bool:
        if vm.other > 0:
            raise ValueError(f"no session {vm.other}")
        return True

    vm = Host()
    loads = Loads()
    resource = _following(vm, loads, enabled=enabled)
    vm.construct()
    await settle()
    vm.set(other=1)
    vm.set(other=2)
    await settle()
    assert (text(resource), stream_fed(caplog)) == ("Idle", ["no session 1"])
    vm.set(other=0)
    await settle()
    vm.set(other=3)
    assert (loads.keys, stream_fed(caplog)) == ([0, 0], ["no session 3"])


async def test_throwing_key_and_enabled_that_write_are_failures(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.7: both run in an evaluation frame."""
    vm = Host()
    loads = Loads()

    def write() -> Any:
        vm.set(other=1)

    _following(vm, loads, key=write)
    _following(vm, loads, enabled=write)
    vm.construct()
    await settle()
    assert (loads.keys, vm.other, len(stream_fed(caplog))) == ([], 0, 2)


async def test_loader_key_error_fails_that_load(caplog: pytest.LogCaptureFixture) -> None:
    """R14.1, spec/23 §7: the resource enters Error, and the last key still counts."""
    broken = False

    def key() -> str:
        if broken:
            raise ValueError("no key")
        return vm.topic

    vm = Owner(auto_load=True, key=key)
    await loaded(vm)
    broken = True
    reload = asyncio.ensure_future(vm.query.reload())
    await settle()
    await reload
    assert (vm.loads.keys, vm.text) == (["t1"], "Error")
    assert stream_fed(caplog) == []
    broken = False
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_an_equality_that_raises_counts_as_a_difference(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R16.11: the default one, and a custom one."""

    class Key:
        __hash__ = None  # type: ignore[assignment]

        def __eq__(self, other: object) -> bool:
            raise ValueError("incomparable")

    def equals(_a: object, _b: object) -> bool:
        raise ValueError("incomparable")

    vm = Host()
    loads = Loads()
    _following(vm, loads, key=lambda: (vm.n, Key())[1])
    _following(vm, loads, equals=equals)
    vm.construct()
    await settle()
    assert (loads.keys, stream_fed(caplog)) == ([0, 0], [])
    vm.set(n=1)
    await settle()
    assert loads.keys == [0, 0, 1, 1]
    assert set(stream_fed(caplog)) == {"incomparable"}


# ── The handle and the registration (R12.10, R14.2, R17) ─────────────────────


def test_follow_key_api_refuses_what_is_no_resource() -> None:
    """R14.2."""
    vm = Host()
    with pytest.raises(TypeError, match="Host"):
        vm._follow_key(vm, key=lambda: vm.n)  # type: ignore[arg-type]
    assert vm._reactive_state is None or state_of(vm).reactions == []


def test_follow_key_api_inside_a_computed_raises_and_installs_nothing() -> None:
    """R12.10, R16.7."""
    resource = _resource(lambda: Loads().load(1))
    vm: Probe = probe(MessageHub(), lambda: vm._follow_key(resource, key=lambda: 1))
    with pytest.raises(ReactiveWriteError, match="_follow_key"):
        _ = vm.value
    assert state_of(vm).reactions == []


async def test_follow_key_api_the_handle_removes_the_driver_once() -> None:
    """R12.10, R17.1: a load in flight is cancelled, and nothing refers to the driver."""
    vm = Host()
    loads = Loads()
    resource = vm._member(_resource(lambda: loads.load(vm.n)))
    observers = len(resource._property_changed_subject.observers)

    class Key:
        def __call__(self) -> int:
            return vm.n

    key = Key()
    kept = weakref.ref(key)
    remove = vm._follow_key(resource, key=key, auto_load=True)
    del key
    assert len(resource._property_changed_subject.observers) == observers + 1
    vm.construct()
    await settle()
    assert text(resource) == "Loading"
    remove()
    assert text(resource) == "Idle"
    load = asyncio.ensure_future(resource.load())
    await settle()
    remove()
    vm.set(n=1)
    await settle()
    assert (loads.keys, text(resource)) == ([0, 0], "Loading")
    assert len(resource._property_changed_subject.observers) == observers
    assert node_of(vm, "n").observers == {}
    gc.collect()
    assert kept() is None
    resource.cancel()
    await load


def test_follow_key_api_after_the_disposal_the_handle_is_inert() -> None:
    """R12.2; a resource that is disposed itself is followed without an error."""
    vm = Host()
    resource = _resource(lambda: Loads().load(1))
    vm.dispose()
    remove = vm._follow_key(resource, key=lambda: vm.n)
    remove()
    assert state_of(vm).reactions == []
    other = Host()
    resource.dispose()
    other._follow_key(resource, key=lambda: other.n, auto_load=True)()


async def test_a_disposal_cancels_the_load_and_keeps_nothing_alive() -> None:
    """R13.3 step 2, R17.1."""
    vm = await constructed()
    vm.dispose()
    assert vm.query.state.status is AsyncResourceStatus.IDLE
    await settle()
    ref = weakref.ref(vm)
    del vm
    gc.collect()
    assert ref() is None


def test_a_decorator_registers_on_the_view_model_it_wraps() -> None:
    """R3.8."""
    inner: Any = Host()
    outer: ForwardingComponentVM[Any] = ForwardingComponentVM(inner)
    resource: AsyncResourceVM[Any] = outer._keyed_resource(key=lambda: inner.n, load=Loads().load)
    assert (resource.name, len(state_of(inner).reactions)) == ("host:resource", 1)
    assert inner._registered_members() == [resource]
