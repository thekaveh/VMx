"""Keyed resources under key errors, consumer loads, observers that write the key, nested keys.

Ports of the prototype's ``attack-r2-keyed.test.ts`` (R14.3, R14.4). The report of
its KD4 case (R19.8) is #2159.
"""

from __future__ import annotations

import asyncio
from typing import Any

import pytest

from tests.unit.reactive.keyed_support import Loads, Owner, constructed, on_state, ready, settle
from tests.unit.reactive.reaction_support import Host, stream_fed
from tests.unit.reactive.vm_support import services
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking")


async def test_kd1_a_key_that_raises_at_first_loads_once_it_returns(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.3: without any key yet, the driver is not enabled."""

    def key() -> int:
        if vm.other == 0:
            raise ValueError("no key yet")
        return vm.n

    vm = Host()
    loads = Loads()
    resource: AsyncResourceVM[Any] = vm._keyed_resource(key=key, load=loads.load, auto_load=True)
    vm.construct()
    await settle()
    assert (loads.keys, stream_fed(caplog)) == ([], ["no key yet"])
    vm.set(other=1)
    await settle()
    await loads.finish()
    assert (loads.keys, resource.state.value_or(None)) == ([0], "data(0)")


async def test_kd2_a_consumer_load_while_hidden_clears_the_mark() -> None:
    """R14.3: any entry into Loading does, so the show loads nothing."""
    vm = await constructed()
    vm.set(hidden=True)
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    await vm.loads.finish()
    await load
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1", "t1"], "data(t1)")


@pytest.mark.parametrize("consumer", [False, True], ids=["kd3-driver", "kd3c-consumer"])
async def test_kd3_a_key_that_an_observer_of_the_loading_message_writes_is_loaded_once(
    consumer: bool,
) -> None:
    """R14.1, R14.3: the loader reads the key after the observers ran."""
    hub = MessageHub()
    vm = Owner(hub, auto_load=not consumer)
    on_state(vm.query, "Loading", lambda: vm.set(topic="t2"))
    vm.construct()
    load = asyncio.ensure_future(vm.query.load()) if consumer else None
    await settle()
    assert vm.loads.keys == ["t2"]
    await vm.loads.finish()
    assert vm.text == "data(t2)"
    if load is not None:
        await load


async def test_kd3_a_local_observer_that_writes_the_key_after_the_driver_read_it() -> None:
    """R14.1: the start that the write makes finds its key loading, and does nothing."""
    vm = Owner(auto_load=True)

    def on_next(name: str) -> None:
        if name == "state" and vm.query.state.status.value == "Loading":
            vm.set(topic="t2")

    vm.query._property_changed_subject.subscribe(on_next)
    vm.construct()
    await settle()
    assert (vm.loads.keys, vm.text) == (["t2"], "Loading")


async def test_kd4_a_nested_key_loads_at_each_show_when_its_equality_finds_a_difference() -> None:
    """R14.4 rule 1: the equality decides."""

    class Filtered(ComponentVM):
        ids: list[int]
        hidden: bool

        def __init__(self) -> None:
            super().__init__(name="filtered", **services())
            self.set = self._observable(ids=[1, 2], hidden=False)
            self.loads = Loads()
            self._keyed_resource(
                key=lambda: {"ids": [str(i) for i in self.ids]},
                enabled=lambda: not self.hidden,
                equals=lambda a, b: a["ids"] is b["ids"],
                load=self.loads.load,
                auto_load=True,
            )

    vm = Filtered()
    vm.construct()
    await settle()
    await vm.loads.finish()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == [{"ids": ["1", "2"]}] * 2


async def test_kd5_a_key_change_during_a_consumer_load_loads_the_new_key() -> None:
    """R14.4 rule 2."""
    vm = await constructed(auto_load=False)
    vm.loads.stubborn = True
    load = asyncio.ensure_future(vm.query.load())
    await settle()
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]
    await vm.loads.finish(0)
    assert vm.text == "Loading"
    await vm.loads.finish(1)
    assert vm.text == "data(t2)"
    await load


async def test_kd6_a_ready_resource_that_is_hidden_and_shown_loads_nothing() -> None:
    """R14.4 rule 4: the data is current for its key."""
    vm = await ready()
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")
