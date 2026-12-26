"""The dispose sequence with reactions, and the graph release (phase 6, R13.3, R17).

Ports ``dispose.test.ts`` of the prototype, with the weak-reference probe of
R17.2: ``weakref.ref`` after ``gc.collect()``, while the former sources change.
"""

from __future__ import annotations

import threading
import weakref
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.member_support import statuses, take
from tests.unit.reactive.native_support import Trigger, messages, on_trigger, probe
from tests.unit.reactive.reaction_support import Host, is_collected, stream_fed
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import Source, hub_names, node_of, services, state_of
from vmx._reactive.activation import activate
from vmx._reactive.graph import run_frame
from vmx._reactive.reactions import release_graph
from vmx._reactive.read import read
from vmx.aggregates.aggregate_vm import AggregateVM1
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.groups.group_vm import GroupVM
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking", "tracked_predicates")

DISPOSED = ConstructionStatus.DISPOSED


# ── The order (R13.3) ────────────────────────────────────────────────────────


def test_teardown_order_reactions_members_disposed_on_dispose_owned_resources() -> None:
    """R13.3 steps 2 to 9."""
    hub = MessageHub()
    vm = Host(hub, "owner")
    vm._member(Host, name="member", log=vm.log)
    command = vm._relay_command(lambda: None)
    vm.set_up("a")
    vm._reaction(lambda: vm.n, lambda _value, _previous: None, alive=True)
    vm.set_up("b")
    vm._own(lambda: vm.log.append("own:first"))
    vm._own(lambda: vm.log.append("own:last"))
    command.can_execute_changed.subscribe(on_completed=lambda: vm.log.append("command"))
    vm.property_changed.subscribe(on_completed=lambda: vm.log.append("streams"))
    vm.construct()
    take(vm.log)
    hub.messages.subscribe(
        lambda message: (
            vm.log.append(f"{getattr(message, 'sender_name', '')}:Disposed")
            if getattr(message, "status", None) is DISPOSED
            else None
        )
    )
    vm.dispose()
    assert vm.log == [
        *("b-", "a-", "member:Disposed", "member.dispose", "owner:Disposed", "owner.dispose"),
        *("own:last", "own:first", "command", "streams"),
    ]


@pytest.mark.parametrize("kind", ["composite", "group", "aggregate"])
def test_teardown_order_a_container_disposes_its_children_after_its_reactions(kind: str) -> None:
    """R13.3 steps 2 and 3."""
    hub = MessageHub()
    child = Host(hub, "child")
    container: Any
    if kind == "aggregate":
        container = AggregateVM1(name="C", component_1=lambda: child, **services(hub))
    else:
        container = (CompositeVM if kind == "composite" else GroupVM)(name="C", **services(hub))
        container.add(child)
    container._while_constructed(lambda: lambda: child.log.append(child.state))
    container.construct()
    if kind != "aggregate":
        child.construct()
    take(child.log)
    container.dispose()
    assert child.log == ["CONSTRUCTED", "child.dispose"]


@pytest.mark.parametrize("kind", [CompositeVM, GroupVM])
def test_deferred_dispose_tears_the_reactions_down_at_the_call(kind: Any) -> None:
    """R13.3 steps 1 and 2: the open transaction defers the rest only."""
    container = kind(name="C", auto_construct_on_add=True, **services())
    container.construct()
    log: list[str] = []
    container._while_constructed(lambda: lambda: log.append("release"))

    def dispose_inside(_event: object) -> None:
        container.dispose()
        log.append(container._status.name)
        container._while_constructed(lambda: log.append("never"))

    container.on_collection_changed.subscribe(dispose_inside)
    container.add(ComponentVM(name="child", **services()))
    assert log == ["release", "CONSTRUCTED"]
    assert container.status is DISPOSED


def test_dispose_during_teardown_returns_at_once() -> None:
    """R13.3 step 2, spec/02 §7.1 rule 5: from the same thread and from another."""
    hub = MessageHub()
    vm = Host(hub)
    seen = statuses(hub)

    def cleanup() -> None:
        for dispose in (vm.dispose, lambda: _on_thread(vm.dispose)):
            dispose()
            vm.log.append(vm.state)

    vm._effect(lambda: cleanup)
    vm.set_up("s")
    vm.construct()
    take(vm.log)
    vm.dispose()
    assert vm.log == ["s-", "CONSTRUCTED", "CONSTRUCTED", "host.dispose"]
    assert seen.count("host:DISPOSED") == 1


def _on_thread(run: Callable[[], object]) -> None:
    thread = threading.Thread(target=run, daemon=True)
    thread.start()
    thread.join(5)
    assert not thread.is_alive()


def test_a_teardown_can_start_no_lifecycle_transition() -> None:
    """R13.3, spec/02 §7.2: as during the member cascade."""
    vm = Host()
    errors: list[BaseException] = []

    def cleanup() -> None:
        for call in (vm.destruct, vm.construct):
            try:
                call()
            except StatusTransitionError as error:
                errors.append(error)

    vm._effect(lambda: cleanup)
    vm.construct()
    vm.dispose()
    assert (len(errors), vm.status) == (2, DISPOSED)
    assert "host.destruct" not in vm.log


def test_cleanup_write_announced_before_disposed() -> None:
    """R9.5, R13.3 step 4: also inside a drain, where the announcement only queues."""
    for inside_a_drain in (False, True):
        hub = MessageHub()
        vm = Host(hub)
        vm._effect(lambda: lambda: vm.set(n=5))  # noqa: B023
        vm.construct()
        seen = messages(hub, "host")
        if inside_a_drain:
            trigger = Trigger(hub)
            on_trigger(hub, trigger, vm.dispose)
            trigger.set(go=True)
        else:
            vm.dispose()
        assert seen == ["host.n", "host:DISPOSED"]
        assert vm.n == 5


def test_no_reaction_of_a_disposing_view_model_runs() -> None:
    """R13.3 step 1: neither an effect nor an alive reaction."""
    vm = Host()
    seen: list[int] = []
    vm._reaction(lambda: vm.n, lambda value, _previous: seen.append(value), alive=True)
    vm._effect(lambda: lambda: vm.set(n=1))
    vm._effect(lambda: seen.append(vm.other))
    vm._member(Host, name="member").on["dispose"] = lambda: vm.set(n=2, other=2)
    vm.construct()
    vm.dispose()
    assert (seen, vm.n) == ([0], 2)


# ── Nodes after the disposal (R5.6, R17.1, R17.4) ────────────────────────────


def test_a_disposal_publishes_nothing_and_the_nodes_keep_their_last_values() -> None:
    """R5.6, R17.1: a reader of the disposed view-model keeps its value too."""
    hub = MessageHub()
    settings = Source(hub, "settings", n=1)
    item = probe(hub, lambda: settings.n * 10, "item")
    reader = probe(hub, lambda: item.value + 1, "reader")
    item._own(lambda: settings.set(n=2))
    names = hub_names(hub)
    item.dispose()
    assert names == ["settings.n"]
    settings.set(n=3)
    assert (item.value, reader.value, names) == (10, 11, ["settings.n"] * 2)
    assert (node_of(settings, "n").observers, node_of(item, "value").observers) == ({}, {})
    assert [source.kind for source in node_of(reader, "value").sources] == ["invalidation"]


def test_change_scope_a_view_model_disposed_inside_announces_none_of_its_writes() -> None:
    """R17.4 (D3)."""
    hub = MessageHub()
    vm = Host(hub)
    activate(vm)
    reader = probe(hub, lambda: vm.n, "reader")
    names = hub_names(hub)
    with vm._change():
        vm.set(n=1)
        vm.dispose()
        vm.set(other=2)
    assert names == ["reader.value"]
    assert (vm.n, vm.other, reader.value) == (1, 0, 1)


def test_a_status_read_follows_a_disposal_inside_a_change_scope() -> None:
    """R15.2, R17.1: the release keeps the edges of the native nodes for the open settle."""
    vm = Host()
    other = Host(name="other")
    seen: list[str] = []
    other._effect(lambda: seen.append(vm.status.name))
    other.construct()
    with other._change():
        vm.dispose()
    assert seen == ["DESTRUCTED", "DISPOSED"]


def test_a_node_released_during_a_run_is_not_kept_by_it() -> None:
    """R17.2: an effect that disposes the view-model it read (D1)."""
    owner = Host(name="owner")
    child = Host(name="child")
    held: list[Host] = [child]

    def run() -> None:
        if held and held[0].n:
            held.pop().dispose()

    owner._effect(run)
    owner.construct()
    child.set(n=1)
    assert state_of(owner).reactions[0].sources == []
    ref = weakref.ref(child)
    del child
    assert is_collected(ref)


def test_a_release_takes_a_command_frame_and_the_private_nodes() -> None:
    """R17.1: before the owned commands are disposed (R13.3 steps 7 and 8)."""
    gate = Host(name="gate")
    vm = Host()
    command = vm._relay_command(lambda: None, lambda: gate.n == 0)
    memo = vm._memo(lambda _previous: gate.other)
    signal = vm._signal(3)
    reader = probe(MessageHub(), lambda: signal.value)
    assert (command.can_execute(), memo.value) == (True, 0)
    found: list[tuple[int, int, bool]] = []
    vm._own(
        lambda: found.append(
            (len(_observers(gate, "n")), len(_observers(gate, "other")), command.can_execute())
        )
    )
    vm.dispose()
    assert found == [(0, 0, True)]
    assert (memo.value, signal.value, reader.value) == (0, 3, 3)
    gate.set(other=1)
    assert memo.value == 0


def _observers(vm: Host, name: str) -> dict[Any, None]:
    observers: dict[Any, None] = node_of(vm, name).observers
    return observers


def test_a_release_covers_the_decorators_of_the_view_model() -> None:
    """R3.8, R17.1."""
    source = Host(name="source")

    class Face(ForwardingComponentVM[int]):
        def __init__(self, inner: ComponentVMOf[int]) -> None:
            super().__init__(inner)
            self._computed("doubled")

        @property
        def doubled(self) -> int:
            return source.n * 2

    face = Face(ComponentVMOf(name="inner", model=0, **services()))
    activate(face)
    assert len(_observers(source, "n")) == 1
    face.dispose()
    assert (len(_observers(source, "n")), face.doubled) == (0, 0)


def test_a_release_twice_or_of_a_view_model_without_state_does_nothing() -> None:
    """R17.1."""
    plain = ComponentVM(name="plain", **services())
    release_graph(plain)
    assert plain._reactive_state is None
    vm = Host()
    vm.dispose()
    release_graph(vm)
    assert vm.n == 0


# ── Retention (R17.2, R17.3) ─────────────────────────────────────────────────


def test_no_retention_of_a_disposed_view_model_while_its_sources_change() -> None:
    """R17.2 (dispose case 4, DD2): every kind of edge."""
    hub = MessageHub()
    settings = Host(hub, "settings")
    save = settings._relay_command(lambda: None, lambda: settings.n < 5)
    settings.construct()

    class Item(Host):
        def __init__(self) -> None:
            super().__init__(hub, "item")
            self.shade = self._memo(lambda _previous: settings.n)
            self.command = self._relay_command(lambda: None, lambda: settings.n > 0)
            self._computed("label")
            self._effect(lambda: self.log.append(self.label))
            self._reaction(lambda: settings.n, lambda _value, _previous: None, alive=True)
            self._while_constructed(lambda: lambda: None)

        @property
        def label(self) -> str:
            return (
                f"{self.shade.value}{save.can_execute()}{read(settings, 'mode')}{settings.status}"
            )

    item = Item()
    item.construct()
    item.command.can_execute()
    settings.set(n=1)
    ref = weakref.ref(item)
    holder = [item]
    reader = probe(hub, lambda: holder[0].label if holder else "", "reader")
    assert reader.value == item.label
    item.dispose()
    holder.clear()
    del item
    settings.set(n=2)
    assert is_collected(ref)
    settings.set(n=6, mode="b")


def test_no_retention_of_a_member_that_its_owner_disposed() -> None:
    """R11.5, R17.5 (DD1)."""
    shell = Host(name="shell")
    shell.construct()
    page = shell._member(Host, name="page")
    page.dispose()
    ref = weakref.ref(page)
    del page
    assert is_collected(ref)


def test_a_live_view_model_stays_reachable_from_what_it_read() -> None:
    """R17.3: the control of the probes above."""
    settings = Host(name="settings")
    log: list[str] = []

    def make() -> weakref.ref[Host]:
        vm = Host()
        vm._effect(lambda: log.append(f"{vm.mode}{settings.n}"))
        vm.construct()
        return weakref.ref(vm)

    assert not is_collected(make())
    settings.set(n=1)
    assert log == ["a0", "a1"]


def test_an_effect_that_disposes_its_own_view_model_keeps_no_edge(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R12.3, R17.1 (dispose case 3)."""
    settings = Host(name="settings")
    vm = Host()
    runs: list[int] = []

    def run() -> Callable[[], None]:
        runs.append(settings.n)
        if settings.n:
            # A dependency that is new in this run, read before the disposal.
            assert settings.other == 0
            vm.dispose()
        return lambda: vm.log.append("cleanup")

    vm._effect(run)
    vm.construct()
    take(vm.log)
    settings.set(n=1)
    settings.set(n=2, other=1)
    assert (runs, vm.log) == ([0, 1], ["cleanup", "host.dispose", "cleanup"])
    assert (_observers(settings, "n"), _observers(settings, "other")) == ({}, {})
    assert stream_fed(caplog) == []


def test_a_frame_that_reads_a_disposed_view_model_records_nothing() -> None:
    """R5.6: registered and native names."""
    vm = Host()
    vm.dispose()
    frame = RecordingFrame()
    run_frame(frame, lambda: (vm.n, vm.status, read(vm, "mode")), evaluation=True)
    assert frame.sources == []
