"""Producer order before Disposed (R9.5, R9.8), phase 3a.

A view-model that a hub observer disposes inside a graph drain delivers its
queued announcements before its Disposed message, and nothing of it follows
Disposed. Hook admission closes before that flush, so an observer that the
flush runs starts no lifecycle transition (spec/02 §7.2). The Disposed
publication is a status transition: a failing dependent observer does not skip
the disposal cleanup.
"""

from __future__ import annotations

import logging

import pytest

from tests.unit.reactive.native_support import Trigger, messages, on_trigger, probe
from tests.unit.reactive.vm_support import Source, services
from vmx._reactive.registration import StateWriter
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub

pytestmark = pytest.mark.usefixtures("native_tracking")


class Counter(ComponentVM):
    """State ``n``, and the computed ``double`` over it and a source's ``n``."""

    n: int

    def __init__(self, hub: MessageHub, source: Source, name: str = "vm") -> None:
        super().__init__(name=name, **services(hub))
        self.source = source
        self.set: StateWriter = self._observable(n=0)
        self._computed("double")

    @property
    def double(self) -> int:
        return (self.n + self.source.n) * 2


def test_r9_5_queued_announcements_come_before_disposed_and_nothing_after_it() -> None:
    hub = MessageHub()
    source = Source(hub)
    vm = Counter(hub, source)
    vm.construct()
    trigger = Trigger(hub)

    def dispose_from_observer() -> None:
        vm.set(n=1)  # queued: vm.n and vm.double wait for the drain
        vm.dispose()
        source.set(n=5)  # vm.double depends on it, but vm published Disposed

    on_trigger(hub, trigger, dispose_from_observer)
    log = messages(hub, "vm", "source")
    trigger.set(go=True)
    assert log == ["vm.n", "vm.double", "vm:DISPOSED", "source.n"]


def test_r9_5_a_container_disposed_from_an_observer_flushes_before_its_disposed() -> None:
    hub = MessageHub()

    class Tagged(CompositeVM[ComponentVM]):
        tag: int

        def __init__(self) -> None:
            super().__init__(name="list", **services(hub))
            self.set: StateWriter = self._observable(tag=0)

    container = Tagged()
    container.add(ComponentVM(name="row", **services(hub)))
    container.construct()
    trigger = Trigger(hub)

    def dispose_from_observer() -> None:
        container.set(tag=1)
        container.dispose()

    on_trigger(hub, trigger, dispose_from_observer)
    log = messages(hub, "list", "row")
    trigger.set(go=True)
    assert log == ["list.tag", "row:DISPOSED", "list:DISPOSED"]


def test_r9_5_hook_admission_closes_before_the_flush_of_a_leaf_disposal() -> None:
    """(3): an observer that the flush runs cannot start a transition of the disposing VM."""
    hub = MessageHub()
    source = Source(hub)
    vm = Counter(hub, source)
    trigger = Trigger(hub)
    refused: list[BaseException] = []

    def construct_again(name: str) -> None:
        if name != "n":
            return
        try:
            vm.construct()
        except StatusTransitionError as error:
            refused.append(error)

    vm._property_changed_subject.subscribe(construct_again)

    def dispose_from_observer() -> None:
        vm.set(n=1)
        vm.dispose()

    on_trigger(hub, trigger, dispose_from_observer)
    log = messages(hub, "vm")
    trigger.set(go=True)
    assert len(refused) == 1
    assert vm.status is ConstructionStatus.DISPOSED
    assert log == ["vm.n", "vm:DISPOSED"]


def test_r16_10_a_failing_dependent_observer_does_not_skip_the_disposal_cleanup(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """The Disposed transition sends a failure of its drain to the stream-fed route."""
    hub = MessageHub()
    vm = ComponentVM(name="vm", **services(hub))
    watcher = probe(hub, lambda: vm.status.name)

    def fail(name: str) -> None:
        if name == "value":
            raise RuntimeError("observer failed")

    watcher._property_changed_subject.subscribe(fail)
    cleaned: list[str] = []
    vm._own(lambda: cleaned.append("resource"))
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        vm.dispose()
    assert vm.status is ConstructionStatus.DISPOSED
    assert cleaned == ["resource"]
    assert vm._trigger_disposed
    assert any(
        record.exc_info is not None and isinstance(record.exc_info[1], RuntimeError)
        for record in caplog.records
    )


def test_r9_5_only_the_view_model_own_queued_announcements_close_hook_admission() -> None:
    """A dispose with unrelated announcements queued behaves as with the switch off."""
    hub = MessageHub()
    source = Source(hub)
    vm = ComponentVM(name="vm", **services(hub))
    trigger = Trigger(hub)
    closed: list[bool] = []

    def dispose_from_observer() -> None:
        source.set(n=3)  # queued, but not vm's
        vm.dispose()
        closed.append(vm._hook_admission_closed)

    on_trigger(hub, trigger, dispose_from_observer)
    trigger.set(go=True)
    assert closed == [False]
