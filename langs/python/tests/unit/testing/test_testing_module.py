"""Tests for ``vmx.testing`` (ADR for #367)."""

from __future__ import annotations

import subprocess
import sys
from collections.abc import Callable

import pytest
from reactivex.scheduler import ImmediateScheduler

from vmx.components.component_vm import ComponentVMOf
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.protocols import Message
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub
from vmx.testing import (
    ManualDispatcher,
    TestServices,
    create_test_services,
    record_collection_changes,
    record_property_changes,
)


def _append(log: list[str], item: str) -> None:
    log.append(item)


def test_foreground_work_waits_for_flush_foreground() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []
    dispatcher.foreground.schedule(lambda _s, _st: _append(ran, "a"))

    assert ran == []
    dispatcher.flush_foreground()
    assert ran == ["a"]


@pytest.mark.parametrize("queue", ["foreground", "background"])
def test_flush_after_a_raising_item_runs_the_remaining_and_later_work(queue: str) -> None:
    dispatcher = ManualDispatcher()
    scheduler = getattr(dispatcher, queue)
    flush: Callable[[], None] = getattr(dispatcher, f"flush_{queue}")
    ran: list[str] = []

    def boom(_s: object, _st: object) -> None:
        raise RuntimeError("boom")

    scheduler.schedule(boom)
    scheduler.schedule(lambda _s, _st: _append(ran, "a"))
    with pytest.raises(RuntimeError):
        flush()

    scheduler.schedule(lambda _s, _st: _append(ran, "b"))
    flush()

    assert ran == ["a", "b"]


def test_flush_foreground_runs_work_queued_by_flushed_work() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []

    def outer(_s: object, _st: object) -> None:
        ran.append("outer")
        dispatcher.foreground.schedule(lambda _s2, _st2: _append(ran, "inner"))

    dispatcher.foreground.schedule(outer)
    dispatcher.flush_foreground()

    assert ran == ["outer", "inner"]


def test_flush_background_leaves_foreground_work_queued() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []
    dispatcher.foreground.schedule(lambda _s, _st: _append(ran, "fg"))

    dispatcher.flush_background()
    assert ran == []

    dispatcher.flush_foreground()
    assert ran == ["fg"]


def test_delayed_work_runs_on_flush() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []
    dispatcher.foreground.schedule_relative(5.0, lambda _s, _st: _append(ran, "late"))

    assert ran == []
    dispatcher.flush_foreground()
    assert ran == ["late"]


def test_queued_counts_include_delayed_items_and_exclude_cancelled_ones() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []
    assert dispatcher.queued_count == 0

    item = dispatcher.foreground.schedule(lambda _s, _st: _append(ran, "cancelled"))
    assert dispatcher.foreground_queued_count == 1
    dispatcher.foreground.schedule_relative(5.0, lambda _s, _st: _append(ran, "late"))
    assert dispatcher.foreground_queued_count == 2
    item.dispose()
    assert dispatcher.foreground_queued_count == 1

    dispatcher.flush_foreground()
    assert ran == ["late"]
    assert dispatcher.queued_count == 0


def test_queued_count_is_the_sum_of_both_queues_and_zero_after_dispose() -> None:
    dispatcher = ManualDispatcher()
    for scheduler in (dispatcher.foreground, dispatcher.foreground, dispatcher.background):
        scheduler.schedule(lambda _s, _st: None)

    counts = (dispatcher.foreground_queued_count, dispatcher.background_queued_count)
    assert counts == (2, 1)
    assert dispatcher.queued_count == 3

    dispatcher.dispose()
    counts = (dispatcher.foreground_queued_count, dispatcher.background_queued_count)
    assert counts == (0, 0)
    assert dispatcher.queued_count == 0


def test_dispose_stops_queued_work_and_is_idempotent() -> None:
    dispatcher = ManualDispatcher()
    ran: list[str] = []
    dispatcher.foreground.schedule(lambda _s, _st: _append(ran, "a"))

    dispatcher.dispose()
    dispatcher.flush_all()
    dispatcher.dispose()  # second call is a no-op

    assert ran == []


def test_background_construct_marshals_constructed_emission_onto_foreground() -> None:
    hub: MessageHub = MessageHub()
    dispatcher = ManualDispatcher()
    vm: ComponentVMOf[str] = (
        ComponentVMOf[str]
        .builder()
        .name("vm")
        .services(hub, dispatcher)
        .model("m")
        .background(True)
        .build()
    )

    constructed_seen: list[ConstructionStatus] = []
    sub = hub.messages.subscribe(
        lambda m: (
            constructed_seen.append(m.status)
            if isinstance(m, ConstructionStatusChangedMessage)
            and m.sender is vm
            and m.status is ConstructionStatus.CONSTRUCTED
            else None
        )
    )

    vm.construct()
    dispatcher.flush_background()

    assert vm.status is ConstructionStatus.CONSTRUCTING
    assert constructed_seen == []

    dispatcher.flush_foreground()

    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert constructed_seen == [ConstructionStatus.CONSTRUCTED]

    sub.dispose()
    vm.dispose()


def test_create_test_services_pairs_hub_with_immediate_dispatcher() -> None:
    services = create_test_services()

    assert isinstance(services.hub, MessageHub)
    assert isinstance(services.dispatcher.foreground, ImmediateScheduler)
    assert isinstance(services.dispatcher.background, ImmediateScheduler)
    assert TestServices.__test__ is False

    services.dispose()
    services.dispose()  # second call is a no-op


def test_test_services_dispose_disposes_the_hub_once() -> None:
    disposals: list[int] = []

    class _CountingHub(MessageHub[Message]):
        def dispose(self) -> None:
            disposals.append(1)
            super().dispose()

    services = TestServices(_CountingHub(), RxDispatcher.immediate())
    services.dispose()
    services.dispose()

    assert len(disposals) == 1


def test_property_recorder_keeps_only_the_given_sender() -> None:
    hub: MessageHub = MessageHub()
    first, second = object(), object()
    recorder = record_property_changes(hub, sender=first)

    hub.send(PropertyChangedMessage.create(first, "a", "Name"))
    hub.send(PropertyChangedMessage.create(second, "b", "Name"))

    assert [r.sender for r in recorder.records] == [first]
    recorder.dispose()


def test_property_recorder_keeps_only_the_given_name() -> None:
    hub: MessageHub = MessageHub()
    sender = object()
    recorder = record_property_changes(hub, property_name="Name")

    hub.send(PropertyChangedMessage.create(sender, "s", "Name"))
    hub.send(PropertyChangedMessage.create(sender, "s", "Count"))

    assert recorder.property_names == ["Name"]
    recorder.dispose()


def test_collection_recorder_keeps_only_listed_actions() -> None:
    hub: MessageHub = MessageHub()
    sender = object()
    recorder = record_collection_changes(hub, actions=("add", "remove"))

    hub.send(CollectionChangedMessage(sender=sender, action="add", new_items=(1,), index=0))
    hub.send(CollectionChangedMessage(sender=sender, action="reset"))
    hub.send(CollectionChangedMessage(sender=sender, action="remove", old_items=(1,), index=0))

    assert recorder.actions == ["add", "remove"]
    recorder.dispose()


def test_collection_recorder_keeps_only_the_given_sender() -> None:
    hub: MessageHub = MessageHub()
    first, second = object(), object()
    recorder = record_collection_changes(hub, sender=first)

    hub.send(CollectionChangedMessage(sender=first, action="add", new_items=(1,), index=0))
    hub.send(CollectionChangedMessage(sender=second, action="add", new_items=(2,), index=0))

    assert [r.sender for r in recorder.records] == [first]
    recorder.dispose()


def test_collection_recorder_clear_dispose_and_with_block() -> None:
    hub: MessageHub = MessageHub()
    sender = object()

    recorder = record_collection_changes(hub)
    hub.send(CollectionChangedMessage(sender=sender, action="reset"))
    assert len(recorder.records) == 1
    recorder.clear()
    assert recorder.records == []
    recorder.dispose()
    hub.send(CollectionChangedMessage(sender=sender, action="reset"))
    assert recorder.records == []

    with record_collection_changes(hub) as inner:
        hub.send(CollectionChangedMessage(sender=sender, action="reset"))
    hub.send(CollectionChangedMessage(sender=sender, action="reset"))
    assert len(inner.records) == 1


def test_clear_empties_the_recorder() -> None:
    hub: MessageHub = MessageHub()
    recorder = record_property_changes(hub)

    hub.send(PropertyChangedMessage.create(object(), "s", "Name"))
    assert len(recorder.records) == 1

    recorder.clear()
    assert recorder.records == []
    recorder.dispose()


def test_dispose_and_with_block_stop_recording_later_messages() -> None:
    hub: MessageHub = MessageHub()
    sender = object()

    recorder = record_property_changes(hub)
    recorder.dispose()
    hub.send(PropertyChangedMessage.create(sender, "s", "Name"))
    assert recorder.records == []

    with record_property_changes(hub) as inner:
        hub.send(PropertyChangedMessage.create(sender, "s", "Name"))
    hub.send(PropertyChangedMessage.create(sender, "s", "Name"))
    assert len(inner.records) == 1


def test_raising_subscriber_does_not_break_the_recorder() -> None:
    hub: MessageHub = MessageHub()

    def boom(_: object) -> None:
        raise RuntimeError("subscriber failure")

    hub.messages.subscribe(boom)
    recorder = record_property_changes(hub)

    hub.send(PropertyChangedMessage.create(object(), "s", "Name"))

    assert recorder.property_names == ["Name"]
    recorder.dispose()


def test_root_import_does_not_load_vmx_testing() -> None:
    result = subprocess.run(
        [sys.executable, "-c", "import sys, vmx; assert 'vmx.testing' not in sys.modules"],
        check=False,
        capture_output=True,
    )
    assert result.returncode == 0, result.stderr.decode()
