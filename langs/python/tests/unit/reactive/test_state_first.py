"""State first: a library publication commits before it delivers (R15.2), phase 3a.

The observers of a library message, on the hub or on the VM-local channel and in
either subscription order, read a computed over the published value fresh. A
write that an observer makes during the publication is announced after the
library's own messages (the prototype's ``fix-r2`` "R15.2 state first" second
case), and a selection move is one write (OR4). OR1 to OR3 port the prototype's
``attack-r2-ordering`` cases: OR1 and OR3 with an ``AsyncResourceVM`` that the
item builds, in place of ``keyedResource`` (#2154).
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.native_support import Legacy, Mirror, local, messages, probe
from tests.unit.reactive.vm_support import services
from vmx._reactive.activation import activate
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking")


def _observe_hub(hub: MessageHub, sender: object, read: Callable[[], Any], seen: list[str]) -> None:
    """Record ``<message>=<read()>`` for each hub message of *sender*."""

    def observe(message: object) -> None:
        if getattr(message, "sender", None) is not sender:
            return
        if isinstance(message, PropertyChangedMessage):
            seen.append(f"hub {message.property_name}={read()}")
        elif isinstance(message, ConstructionStatusChangedMessage):
            seen.append(f"hub {ConstructionStatus(message.status).name}={read()}")
        elif isinstance(message, CollectionChangedMessage):
            seen.append(f"hub {message.action}={read()}")

    hub.messages.subscribe(observe)


def _observe_local(vm: ComponentVMBase, read: Callable[[], Any], seen: list[str]) -> None:
    vm._property_changed_subject.subscribe(lambda name: seen.append(f"local {name}={read()}"))


@pytest.mark.parametrize("first", ["observers", "computed"])
def test_r15_2_observers_of_a_model_assignment_read_both_nodes_fresh(first: str) -> None:
    """R15.2, ADR-0282: ``model`` and ``modeled_hint`` commit together, before the model send."""
    hub = MessageHub()
    doc = ComponentVMOf[str](name="doc", model="a", modeled_hinter=str.upper, **services(hub))
    seen: list[str] = []
    holder: dict[str, Any] = {}

    def read() -> Any:
        return holder["probe"].value

    if first == "observers":
        _observe_hub(hub, doc, read, seen)
        _observe_local(doc, read, seen)
    holder["probe"] = probe(hub, lambda: f"{doc.model}/{doc.modeled_hint}")
    if first == "computed":
        _observe_hub(hub, doc, read, seen)
        _observe_local(doc, read, seen)
    doc.model = "b"
    assert sorted(seen) == sorted(
        [
            "hub model=b/B",
            "local model=b/B",
            "hub modeled_hint=b/B",
            "local modeled_hint=b/B",
        ]
    )


@pytest.mark.parametrize("first", ["observers", "computed"])
def test_r15_2_observers_of_constructed_read_a_computed_over_it_fresh(first: str) -> None:
    hub = MessageHub()
    vm = ComponentVM(name="vm", **services(hub))
    seen: list[str] = []
    holder: dict[str, Any] = {}

    def read() -> Any:
        return holder["probe"].value

    if first == "observers":
        _observe_hub(hub, vm, read, seen)
        _observe_local(vm, read, seen)
    holder["probe"] = probe(hub, lambda: vm.is_constructed)
    if first == "computed":
        _observe_hub(hub, vm, read, seen)
        _observe_local(vm, read, seen)
    vm.construct()
    assert seen == [
        "hub CONSTRUCTING=False",
        "local status=False",
        "local is_constructed=False",
        "hub CONSTRUCTED=True",
        "local status=True",
        "local is_constructed=True",
    ]


@pytest.mark.parametrize("first", ["observers", "computed"])
def test_r15_2_observers_of_current_read_a_computed_over_the_selection_fresh(first: str) -> None:
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    row = ComponentVM(name="row", **services(hub))
    container.add(row)
    container.construct()
    seen: list[str] = []
    holder: dict[str, Any] = {}

    def read() -> Any:
        return holder["probe"].value

    if first == "observers":
        _observe_hub(hub, container, read, seen)
        _observe_local(container, read, seen)
    holder["probe"] = probe(
        hub, lambda: (None if container.current is None else container.current.name, row.is_current)
    )
    if first == "computed":
        _observe_hub(hub, container, read, seen)
        _observe_local(container, read, seen)
    container.select_component(row)
    assert seen == ["hub current=('row', True)", "local current=('row', True)"]


@pytest.mark.parametrize("first", ["observers", "computed"])
def test_r15_2_observers_of_a_child_add_read_a_computed_over_the_membership_fresh(
    first: str,
) -> None:
    """R15.2: the membership commits where the list changes, before both sends."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    seen: list[str] = []
    holder: dict[str, Any] = {}

    def read() -> Any:
        return holder["probe"].value

    def observe_local() -> None:
        container.on_collection_changed.subscribe(
            lambda event: seen.append(f"local {event.action}={read()}")
        )

    if first == "observers":
        _observe_hub(hub, container, read, seen)
        observe_local()
    holder["probe"] = probe(hub, lambda: len(container))
    if first == "computed":
        _observe_hub(hub, container, read, seen)
        observe_local()
    container.add(ComponentVM(name="row", **services(hub)))
    assert seen == ["local add=1", "hub add=1"]


class Item(ComponentVM):
    """An item whose computed derives from the state of a resource it builds (OR1, OR3)."""

    def __init__(self, hub: MessageHub) -> None:
        super().__init__(name="item", **services(hub))
        self.result: asyncio.Future[str] | None = None
        self.query = AsyncResourceVM[str](name="query", loader=self._load, **services(hub))
        self._computed("status_text")

    async def _load(self) -> str:
        assert self.result is not None
        return await self.result

    @property
    def status_text(self) -> str:
        return self.query.state.status.name


async def _load_item(item: Item) -> None:
    """Construct, start ``load()``, let it publish Loading, resolve the loader, await the load."""
    item.result = asyncio.get_running_loop().create_future()
    item.construct()
    item.query.construct()
    task = asyncio.ensure_future(item.query.load())
    await asyncio.sleep(0)
    assert item.query.state.status.name == "LOADING"
    item.result.set_result("data")
    await task


async def test_or1_a_hub_observer_of_the_state_message_reads_the_owner_computed_fresh() -> None:
    """``attack-r2-ordering`` OR1: the resource state commits before its message."""
    hub = MessageHub()
    item = Item(hub)
    activate(item)
    seen: list[str] = []

    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is item.query
            and message.property_name == "state"
        ):
            seen.append(f"state={item.query.state.status.name} status_text={item.status_text}")

    hub.messages.subscribe(observe)
    await _load_item(item)
    assert seen == ["state=LOADING status_text=LOADING", "state=READY status_text=READY"]


def test_or2_a_hub_observer_of_a_status_message_reads_a_computed_over_is_constructed_fresh() -> (
    None
):
    """``attack-r2-ordering`` OR2."""
    hub = MessageHub()

    class Lamp(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="lamp", **services(hub))
            self._computed("label")

        @property
        def label(self) -> str:
            return "on" if self.is_constructed else "off"

    lamp = Lamp()
    activate(lamp)
    seen: list[str] = []

    def observe(message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage) and message.sender is lamp:
            status = ConstructionStatus(message.status).name
            seen.append(f"{status}: is_constructed={lamp.is_constructed} label={lamp.label}")

    hub.messages.subscribe(observe)
    lamp.construct()
    lamp.destruct()
    assert seen == [
        "CONSTRUCTING: is_constructed=False label=off",
        "CONSTRUCTED: is_constructed=True label=on",
        "DESTRUCTING: is_constructed=False label=off",
        "DESTRUCTED: is_constructed=False label=off",
    ]


async def test_or3_a_local_observer_that_subscribed_before_the_owner_activated_reads_it_fresh() -> (
    None
):
    """``attack-r2-ordering`` OR3: the view binds the resource first and the item second."""
    hub = MessageHub()
    item = Item(hub)
    seen: list[str] = []
    item.query._property_changed_subject.subscribe(
        lambda name: (
            seen.append(f"state={item.query.state.status.name} status_text={item.status_text}")
            if name == "state"
            else None
        )
    )
    activate(item)
    await _load_item(item)
    assert seen == ["state=LOADING status_text=LOADING", "state=READY status_text=READY"]


def test_or4_a_selection_move_settles_once_and_an_unchanged_computed_is_not_announced() -> None:
    """``attack-r2-ordering`` OR4, R15.2: ``current`` and both ``is_current`` are one write."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    a = ComponentVM(name="a", **services(hub))
    b = ComponentVM(name="b", **services(hub))
    container.add(a)
    container.add(b)
    container.construct()
    container.select_component(a)
    summary = probe(
        hub,
        lambda: (
            (container.current is not None)
            + sum(container.current is row for row in (a, b))
            + sum(row.is_current for row in (a, b))
        ),
        "summary",
    )
    assert summary.value == 3
    evaluations = summary.evaluations
    announced = messages(hub, "summary")
    container.select_component(b)
    assert summary.value == 3
    assert summary.evaluations == evaluations + 1
    assert announced == []


def test_fix_r2_a_write_by_a_hub_observer_is_announced_after_the_library_local_emission() -> None:
    """``fix-r2`` "R15.2 state first" second case: the publication holds the drain."""
    hub = MessageHub()
    mirror = Mirror(hub)
    legacy = Legacy(hub)
    order: list[str] = []

    def observe(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.sender is legacy:
            mirror.set(copy=legacy.count)

    hub.messages.subscribe(observe)
    local(legacy, order)
    local(mirror, order)
    legacy.bump()
    assert order == ["legacy:count", "mirror:copy"]


def test_fix_r2_a_write_during_a_status_publication_is_announced_after_its_local_raises() -> None:
    """R15.2: a status transition holds the drain across the hub message and both raises."""
    hub = MessageHub()
    mirror = Mirror(hub)
    vm = ComponentVM(name="vm", **services(hub))
    order: list[str] = []

    def observe(message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage) and message.sender is vm:
            mirror.set(copy=ConstructionStatus(message.status).name)

    hub.messages.subscribe(observe)
    local(vm, order)
    local(mirror, order)
    vm.construct()
    assert order == [
        "vm:status",
        "vm:is_constructed",
        "mirror:copy",
        "vm:status",
        "vm:is_constructed",
        "mirror:copy",
    ]


def test_fix_r2_a_write_during_a_collection_publication_is_announced_after_both_sends() -> None:
    """R15.2: the container's local event and hub message hold the drain."""
    hub = MessageHub()
    mirror = Mirror(hub)
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    order: list[str] = []
    container.on_collection_changed.subscribe(lambda event: order.append(f"local {event.action}"))

    def write(message: object) -> None:
        if isinstance(message, CollectionChangedMessage) and message.sender is container:
            mirror.set(copy=len(container))

    def record(message: object) -> None:
        if isinstance(message, CollectionChangedMessage) and message.sender is container:
            order.append(f"hub {message.action}")

    # The writing observer comes first: without the hold its write would be announced
    # before the recording observer sees the hub message.
    hub.messages.subscribe(write)
    hub.messages.subscribe(record)
    mirror._property_changed_subject.subscribe(lambda name: order.append(f"mirror {name}"))
    container.add(ComponentVM(name="row", **services(hub)))
    assert order == ["local add", "hub add", "mirror copy"]


# ── Where the state is stored (R15.2) ────────────────────────────────────────


def test_r15_2_removing_the_current_child_commits_the_membership_before_current_publishes() -> None:
    """(10): the membership commits where the children list changes."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    a = ComponentVM(name="a", **services(hub))
    container.add(a)
    container.add(ComponentVM(name="b", **services(hub)))
    container.construct()
    container.select_component(a)
    rows = probe(hub, lambda: len(container), "rows")
    seen: list[int] = []

    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is container
            and message.property_name == "current"
        ):
            seen.append(rows.value)

    hub.messages.subscribe(observe)
    container.remove(a)
    assert seen == [1]


def test_r15_2_an_auto_construct_add_commits_the_membership_before_the_child_constructs() -> None:
    """(10): the child's status messages come before the collection message."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", auto_construct_on_add=True, **services(hub))
    container.construct()
    rows = probe(hub, lambda: len(container), "rows")
    row = ComponentVM(name="row", **services(hub))
    seen: list[str] = []

    def observe(message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage) and message.sender is row:
            seen.append(f"{ConstructionStatus(message.status).name}={rows.value}")

    hub.messages.subscribe(observe)
    container.add(row)
    assert seen == ["CONSTRUCTING=1", "CONSTRUCTED=1"]


async def test_r15_2_a_completed_load_commits_state_before_the_user_cleanup_runs() -> None:
    """(11): the cleanup of the previous value reads a computed over the new state fresh."""
    from vmx.state.async_resource_vm import AsyncResourceRetention

    hub = MessageHub()
    seen: list[str] = []
    holder: dict[str, Any] = {}

    async def load() -> str:
        return "new"

    def cleanup(value: str) -> None:
        seen.append(f"cleanup {value}: {holder['probe'].value}")

    resource = AsyncResourceVM[str](
        name="res",
        loader=load,
        retention=AsyncResourceRetention.RETAIN_PREVIOUS,
        cleanup_value=cleanup,
        initial_value="old",
        **services(hub),
    )
    resource.construct()
    holder["probe"] = probe(hub, lambda: resource.state.status.name)
    await resource.reload()
    assert seen == ["cleanup old: READY"]
