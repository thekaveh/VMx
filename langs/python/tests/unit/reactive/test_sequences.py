"""Reactions in the construct, destruct and reconstruct sequences (phase 6, R13.1, R13.2).

The paths that the prototype does not have: a background view-model, a hook that
defers its completion, the commit step of a container (spec/06 §5.1, ADR-0484),
a forwarding decorator, a publication that fails, and a lifecycle call from
another thread (ADR-0469).
"""

from __future__ import annotations

import logging
import threading
from typing import Any

import pytest

from tests.unit.reactive.member_support import HookError, pump, statuses, take
from tests.unit.reactive.native_support import Trigger, on_trigger, probe
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.vm_support import Node, Source, node_of, services, state_of
from vmx._reactive import graph
from vmx._reactive.activation import activate
from vmx.components.component_vm import ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.groups.group_vm import GroupVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub
from vmx.testing import ManualDispatcher

pytestmark = pytest.mark.usefixtures("native_tracking")

CONSTRUCTED = ConstructionStatus.CONSTRUCTED
CONSTRUCTING = ConstructionStatus.CONSTRUCTING
DESTRUCTED = ConstructionStatus.DESTRUCTED
DESTRUCTING = ConstructionStatus.DESTRUCTING


# ── Containers (R13.1 step 5, ADR-0484) ──────────────────────────────────────


@pytest.fixture(params=[CompositeVM, GroupVM], ids=["composite", "group"])
def kind(request: pytest.FixtureRequest) -> Any:
    return request.param


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_container_construct_starts_the_reactions_after_the_members_and_before_constructed(
    kind: Any, auto_construct: bool
) -> None:
    """R13.1 steps 4 to 6: a setup reads Constructing; each start runs once."""
    hub = MessageHub()
    log: list[str] = []
    container = kind(name="C", auto_construct_on_add=auto_construct, **services(hub))
    container.add(Host(hub, "child", log=log))
    container._member(Host, name="member", log=log)
    seen = statuses(hub)

    def setup() -> Any:
        log.append(f"setup@{container._status.name}")
        return lambda: log.append("release")

    container._while_constructed(setup)
    container._effect(lambda: log.append(f"effect:{container.is_constructed}"))
    container.construct()
    assert take(log) == [
        *("child.construct", "member.construct", "setup@CONSTRUCTING", "effect:False"),
        "effect:True",
    ]
    assert seen[-1] == "C:CONSTRUCTED"
    container.destruct()
    assert take(log) == ["release", "member.destruct", "child.destruct"]


def test_container_construct_joins_a_late_child_that_a_setup_adds(kind: Any) -> None:
    """R13.1 step 5, ADR-0484: after the starts, and a failing one stops the reactions."""
    for fails in (False, True):
        hub = MessageHub()
        log: list[str] = []
        container = kind(name="C", auto_construct_on_add=True, **services(hub))
        late = Host(hub, "late", log=log, dispatcher=(manual := ManualDispatcher()))
        late._background = True
        if fails:
            late.fails.add("construct")

        def setup(container: Any = container, late: Host = late, log: list[str] = log) -> Any:
            container.add(late)
            return lambda: log.append("release")

        container._while_constructed(setup)
        container.construct()
        assert container._status is CONSTRUCTING
        pump(manual)
        assert container.status is (DESTRUCTED if fails else CONSTRUCTED)
        assert log == ["late.construct", *(["release"] if fails else [])]


def test_container_construct_start_failure_rolls_the_container_back(kind: Any) -> None:
    """R13.1 step 5, R16.6, LIFE-014."""
    hub = MessageHub()
    container = kind(name="C", auto_construct_on_add=True, **services(hub))
    log: list[str] = []
    container._while_constructed(lambda: lambda: log.append("release"))

    def fail() -> None:
        raise HookError("start")

    handle = container._while_constructed(fail)
    seen = statuses(hub)
    with pytest.raises(HookError, match="start"):
        container.construct()
    assert (container.status, log) == (DESTRUCTED, ["release"])
    assert seen == ["C:CONSTRUCTING", "C:DESTRUCTED"], "Constructed was never written"
    handle()
    container.construct()
    assert container.status is CONSTRUCTED


# ── Background view-models and deferring hooks ───────────────────────────────


def test_background_view_model_starts_its_reactions_on_the_foreground() -> None:
    """R13.1 step 5, R13.2 step 3, spec/11 §4."""
    manual = ManualDispatcher()
    vm = Host(dispatcher=manual, background=True)
    vm.track("e", lambda: vm.state)
    vm.construct()
    manual.flush_background()
    assert take(vm.log) == ["host.construct"]
    manual.flush_foreground()
    assert (take(vm.log), vm.status) == (["e+CONSTRUCTING"], CONSTRUCTED)
    vm.destruct()
    assert take(vm.log) == ["e-CONSTRUCTING"], "the stops run at the call, before the hook"
    pump(manual)
    assert (vm.log, vm.status) == (["host.destruct"], DESTRUCTED)


def test_background_construct_start_failure_reaches_the_scheduler() -> None:
    """R16.6: as a failing background hook does."""
    manual = ManualDispatcher()
    vm = Host(dispatcher=manual, background=True)
    vm._while_constructed(lambda: _raise("start"))
    for _construct in range(2):
        vm.construct()
        assert [str(error) for error in pump(manual)] == ["start"]
        assert vm.status is DESTRUCTED, "and the in-flight guard is clear"


def _raise(text: str) -> None:
    raise HookError(text)


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_deferred_hook_starts_the_reactions_after_the_last_child(auto_construct: bool) -> None:
    """R13.1 steps 4 and 5: the reaction scope stays closed while the walk waits."""
    hub = MessageHub()
    manual = ManualDispatcher()
    log: list[str] = []
    shelf: CompositeVM[Host] = CompositeVM(
        name="C", auto_construct_on_add=auto_construct, hub=hub, dispatcher=manual
    )
    shelf.add(Host(hub, "child", log=log, dispatcher=manual, background=True))
    shelf._member(Host, name="member", log=log, background=True)
    shelf.construct()
    shelf._while_constructed(lambda: log.append(shelf._status.name))
    assert log == []
    pump(manual)
    assert log == ["child.construct", "member.construct", "CONSTRUCTING"]
    assert shelf.status is CONSTRUCTED


@pytest.mark.parametrize("auto_construct", [False, True], ids=["plain", "commit_step"])
def test_deferred_hook_start_failure_is_logged(
    auto_construct: bool, caplog: pytest.LogCaptureFixture
) -> None:
    """R16.6: the ``construct()`` call returned, so the failure has no caller."""
    manual = ManualDispatcher()
    shelf: CompositeVM[Host] = CompositeVM(
        name="C", auto_construct_on_add=auto_construct, hub=MessageHub(), dispatcher=manual
    )
    shelf.add(Host(shelf._hub, "child", dispatcher=manual, background=True))  # type: ignore[arg-type]
    shelf._while_constructed(lambda: _raise("start"))
    shelf.construct()
    with caplog.at_level(logging.ERROR, logger="vmx.components.base"):
        assert pump(manual) == []
    assert shelf.status is DESTRUCTED
    records = [record for record in caplog.records if record.name == "vmx.components.base"]
    assert [getattr(record, "vmx_channel", None) for record in records] == [
        "ComponentVMBase.construct"
    ]
    assert not shelf._in_flight


# ── Reconstruct (R13.1, R13.2) ───────────────────────────────────────────────


def test_reconstruct_runs_both_sequences() -> None:
    """R13.1, R13.2 (LC5)."""
    vm = Host()
    for name in ("a", "b"):
        vm._member(Host, name=name, log=vm.log)
    vm.set_up("s")
    vm.construct()
    take(vm.log)
    vm.reconstruct()
    assert vm.log == [
        *("s-", "b.destruct", "a.destruct", "host.destruct"),
        *("host.construct", "a.construct", "b.construct", "s+"),
    ]


def test_reconstruct_whose_start_fails_ends_destructed() -> None:
    """R13.1 step 5."""
    vm = Host()
    vm._while_constructed(lambda: _raise("start") if vm.n else None)
    vm.construct()
    vm.set(n=1)
    with pytest.raises(HookError, match="start"):
        vm.reconstruct()
    assert vm.status is DESTRUCTED
    vm.set(n=0)
    vm.construct()
    assert vm.status is CONSTRUCTED


def test_an_effect_that_reconstructs_its_own_view_model_stays_live() -> None:
    """R12.3, R12.4: the run that started again owns the reads and the cleanup."""
    vm = Host()

    def run() -> Any:
        n = vm.n
        vm.log.append(f"run:{n}")
        if n == 1:
            vm.set(n=2)
            vm.reconstruct()
        return lambda: vm.log.append(f"cleanup:{n}")

    vm._effect(run)
    vm.construct()
    take(vm.log)
    vm.set(n=1)
    assert take(vm.log) == [
        *("cleanup:0", "run:1", "host.destruct", "host.construct", "run:2"),
        "cleanup:1",
    ]
    vm.set(other=1)
    vm.set(n=3)
    assert take(vm.log) == ["cleanup:2", "run:3"]
    vm.destruct()
    assert vm.log == ["cleanup:3", "host.destruct"]


def test_an_effect_that_destructs_its_own_view_model_keeps_no_dependency() -> None:
    """R12.4: a stop during a run forgets the reads of that run too."""
    source = Host(name="source")
    vm = Host()

    def run() -> None:
        vm.log.append(f"run:{source.n}")
        if source.n == 1:
            vm.log.append(f"other:{source.other}")
            vm.destruct()

    vm._effect(run)
    vm.construct()
    source.set(n=1)
    assert vm.status is DESTRUCTED
    assert [node_of(source, name).observers for name in ("n", "other")] == [{}, {}]
    source.set(n=2, other=1)
    assert vm.log == ["host.construct", "run:0", "run:1", "other:0", "host.destruct"]


# ── Destruct (R13.2) ─────────────────────────────────────────────────────────


def test_destruct_order_the_publication_runs_no_effect_and_a_new_reaction_waits() -> None:
    """R13.2 steps 2 and 3 (T2, L2): also one that a status observer registers."""
    vm = Host()
    seen: list[str] = []
    vm._effect(lambda: seen.append(f"{vm.is_constructed}@{vm.state}"))
    vm.on["destruct"] = lambda: vm.track("new", lambda: vm.state)

    def register(name: str) -> None:
        if name == "status" and vm._status is DESTRUCTING:
            vm.track("observer", lambda: vm.state)

    vm._property_changed_subject.subscribe(register)
    vm.construct()
    vm.destruct()
    assert seen == ["False@CONSTRUCTING", "True@CONSTRUCTED"]
    assert vm.log == ["host.construct", "host.destruct"]


def test_destructing_publication_failure_leaves_the_reactions_running() -> None:
    """R13.2 step 2: a change that came during the pause is delivered after the restore."""
    vm = Host()
    vm.track("e", lambda: vm.n)
    vm.construct()
    take(vm.log)

    def write_and_fail(name: str) -> None:
        if name == "status" and vm._status is DESTRUCTING:
            vm.set(n=7)
            raise HookError("observer")

    subscription = vm._property_changed_subject.subscribe(write_and_fail)
    with pytest.raises(HookError, match="observer"):
        vm.destruct()
    subscription.dispose()
    assert (vm.status, take(vm.log)) == (CONSTRUCTED, ["e-0", "e+7"])
    vm.set(n=8)
    assert take(vm.log) == ["e-7", "e+8"]
    vm.destruct()
    assert vm.log == ["e-8", "host.destruct"]


def test_destruct_order_a_run_that_was_queued_before_the_pause_is_dropped() -> None:
    """R9.2, R13.2 step 2."""
    hub = MessageHub()
    vm = Host(hub)
    vm.track("e", lambda: vm.n)
    vm.construct()
    take(vm.log)

    def write_and_destruct() -> None:
        vm.set(n=1)
        vm.destruct()

    trigger = Trigger(hub)
    on_trigger(hub, trigger, write_and_destruct)
    trigger.set(go=True)
    assert vm.log == ["e-0", "host.destruct"]


# ── Decorators and threads ───────────────────────────────────────────────────


def test_decorator_reactions_follow_the_wrapped_view_model() -> None:
    """R3.8, R12.2."""
    inner = ComponentVMOf(name="inner", model=0, **services())
    face = ForwardingComponentVM(inner)
    log: list[str] = []

    def setup() -> Any:
        log.append("setup")
        return lambda: log.append("release")

    face._while_constructed(setup)
    assert len(state_of(inner).reactions) == 1
    inner.construct()
    inner.destruct()
    face.construct()
    face.dispose()
    assert log == ["setup", "release"] * 2


def test_a_lifecycle_call_from_another_thread_waits_for_the_restart() -> None:
    """ADR-0469, R13.2: the settled status is delivered until the restarts returned."""
    vm = Host()
    called = threading.Event()
    outcome: list[object] = []

    def destruct_elsewhere() -> None:
        called.set()
        try:
            vm.fails.clear()
            vm.destruct()
            outcome.append(vm.status)
        except Exception as error:
            outcome.append(error)

    starts: list[str] = []
    other = threading.Thread(target=destruct_elsewhere, daemon=True)

    def setup() -> Any:
        starts.append(vm.state)
        if vm.state == "CONSTRUCTED":
            other.start()
            assert called.wait(5)
        return lambda: starts.append("release")

    vm._while_constructed(setup)
    vm.fails.add("destruct")
    vm.construct()
    with pytest.raises(HookError):
        vm.destruct()
    other.join(5)
    assert not other.is_alive()
    assert outcome == [DESTRUCTED]
    assert starts == ["CONSTRUCTING", "release", "CONSTRUCTED", "release"]


def test_no_restart_failure_reaches_the_caller(caplog: pytest.LogCaptureFixture) -> None:
    """R13.2: a paused run whose delivery fails is logged."""
    vm = Host()
    vm._effect(lambda: _raise("run") if vm.n else None)
    vm.construct()

    def write_and_fail(name: str) -> None:
        if name == "status" and vm._status is DESTRUCTING:
            vm.set(n=7)
            raise HookError("observer")

    vm._property_changed_subject.subscribe(write_and_fail)
    with pytest.raises(HookError, match="observer"):
        vm.destruct()
    assert stream_fed(caplog) == ["run"]


def test_an_alive_reaction_that_starts_inside_a_settle_leaves_its_drain_alone(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """R12.9, R19.11: the write that settles still owns the bound of the drain."""
    hub = MessageHub()
    source = Source(hub)
    root = Node(hub, source, "root", lambda _node: [child])
    child = Node(hub, source, "child")
    child._reaction(lambda: child.source.n, lambda _value, _previous: None, alive=True)
    bound: list[object] = []
    opened = graph._open_counts

    def open_counts(owner: Any) -> None:
        bound.append(owner)
        opened(owner)

    monkeypatch.setattr(graph, "_open_counts", open_counts)
    activate(root)
    lazy = probe(hub, lambda: len(root.children) if source.n > 1 else 0, "lazy")
    source.set(n=2)
    assert lazy.value == 1
    assert state_of(child).reactions[0].started
    assert bound == [state_of(source)]
