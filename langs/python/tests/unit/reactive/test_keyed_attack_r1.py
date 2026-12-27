"""Keyed resources under rapid key changes and enables (R14.3, R14.4).

Ports of the prototype's ``attack-r1-keyed.test.ts``. TypeScript enters Loading
at the call, Python when the scheduled start runs, so a test first lets a load
enter Loading where the case is about a load in flight.
"""

from __future__ import annotations

import logging
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.keyed_support import Loads, constructed, ready, settle
from tests.unit.reactive.vm_support import services
from vmx.components.component_vm import ComponentVM
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking")


async def test_kr1_two_key_changes_inside_one_drain_start_one_load_with_the_latest_key() -> None:
    """R14.4 rule 2: a hub observer writes the second key."""
    hub = MessageHub()
    vm = await ready(hub)

    def on_next(message: object) -> None:
        if getattr(message, "property_name", None) == "topic" and vm.topic == "t2":
            vm.set(topic="t3")

    hub.messages.subscribe(on_next)
    vm.set(topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t3"]


async def test_kr2_superseded_loads_that_end_late_never_replace_the_latest_one(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R14.4 rule 2, spec/23 §6: their values are cleaned up."""
    cleaned: list[str] = []
    vm = await constructed(cleanup_value=cleaned.append)
    vm.loads.stubborn = True
    for topic in ("t2", "t3"):
        vm.set(topic=topic)
        await settle()
    assert vm.loads.keys == ["t1", "t2", "t3"]
    await vm.loads.finish(2)
    await vm.loads.finish(1)
    await vm.loads.finish(0)
    assert (vm.text, cleaned) == ("data(t3)", ["data(t2)", "data(t1)"])
    assert caplog.records == []


async def test_kr3_each_hide_cancels_and_each_show_loads_again() -> None:
    """R14.4 rules 1 and 3."""
    vm = await constructed()
    vm.loads.stubborn = True
    for hidden in (True, False, True, False):
        vm.set(hidden=hidden)
        await settle()
    assert vm.loads.keys == ["t1", "t1", "t1"]
    for index in range(3):
        await vm.loads.finish(index)
    assert vm.text == "data(t1)"
    vm.loads.stubborn = False
    # Without a pause the starts that wait are cancelled, and the last one runs.
    for hidden in (True, False, True, False):
        vm.set(hidden=hidden, topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t1", "t1", "t2"]


async def test_kr4_a_show_and_a_key_change_in_one_patch_start_one_load() -> None:
    """R14.4 rule 1: with the new key."""
    vm = await ready()
    vm.set(hidden=True)
    vm.set(hidden=False, topic="t2")
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_kr5_a_hide_and_a_key_change_in_one_patch_start_no_load() -> None:
    """R14.4 rules 1 and 4: the show loads the new key."""
    vm = await ready()
    vm.set(hidden=True, topic="t2")
    await settle()
    assert vm.loads.keys == ["t1"]
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t2"]


async def test_kr6_a_hide_and_a_show_inside_one_change_scope_are_no_change() -> None:
    """R7, R14.4."""
    vm = await constructed()
    with vm._change():
        vm.set(hidden=True)
        vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "Loading")
    await vm.loads.finish()
    assert vm.text == "data(t1)"


async def test_kr7_after_the_disposal_a_write_starts_nothing_and_reports_nothing(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """R13.3 step 2."""
    vm = await constructed()
    vm.dispose()
    vm.set(topic="t2")
    vm.set(hidden=True)
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1"]
    assert [record for record in caplog.records if record.levelno >= logging.WARNING] == []


async def test_kr8_an_equal_dict_key_starts_no_load_and_an_identity_equality_does() -> None:
    """R19.1: the default equality is ``==``."""

    class Paged(ComponentVM):
        page: int
        viewers: int

        def __init__(self, equals: Callable[[Any, Any], bool] | None) -> None:
            super().__init__(name="paged", **services())
            self.set = self._observable(page=1, viewers=1)
            self.loads = Loads()
            self._keyed_resource(
                key=lambda: {"page": self.page},
                enabled=lambda: self.viewers > 0,
                load=self.loads.load,
                equals=equals,
                auto_load=True,
            )

    vms = [Paged(None), Paged(lambda a, b: a is b)]
    for vm in vms:
        vm.construct()
        await settle()
        await vm.loads.finish()
        vm.set(viewers=2)  # Still enabled, and the page did not change.
        await settle()
    assert [vm.loads.keys for vm in vms] == [[{"page": 1}], [{"page": 1}, {"page": 1}]]


async def test_kr9_a_key_that_changes_and_changes_back_while_hidden_loads_nothing() -> None:
    """R14.4 rule 4."""
    vm = await ready()
    vm.set(hidden=True)
    vm.set(topic="t2")
    vm.set(topic="t1")
    vm.set(hidden=False)
    await settle()
    assert (vm.loads.keys, vm.text) == (["t1"], "data(t1)")


async def test_kr9b_a_load_that_a_hide_cancelled_runs_again_after_a_key_round_trip() -> None:
    """R14.4 rules 1 and 3."""
    vm = await constructed()
    vm.set(hidden=True)
    vm.set(topic="t2")
    vm.set(topic="t1")
    vm.set(hidden=False)
    await settle()
    assert vm.loads.keys == ["t1", "t1"]
    await vm.loads.finish()
    assert vm.text == "data(t1)"
