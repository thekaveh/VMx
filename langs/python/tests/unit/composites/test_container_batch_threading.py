"""Batch depth stays exact when batches open and close on several threads (#2289).

spec/06-composite-vm.md §4.1: the batch level and the dirty flag are shared by
every thread that opens or closes a batch, so each read-modify-write of them
must be one step.
"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.groups.builders import GroupVMBuilder
from vmx.groups.group_vm import GroupVM
from vmx.services.message_hub import MessageHub
from vmx.services.null_dispatcher import NULL_DISPATCHER


def _composite() -> CompositeVM[ComponentVM]:
    container: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("composite")
        .services(MessageHub(), NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    container.construct()
    return container


def _group() -> GroupVM[ComponentVM]:
    container: GroupVM[ComponentVM] = (
        GroupVMBuilder()
        .name("group")
        .services(MessageHub(), NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    container.construct()
    return container


def _gate_depth_reads_at(
    container: CompositeVM[ComponentVM] | GroupVM[ComponentVM],
    gate: threading.Barrier,
    *,
    at: int,
) -> None:
    """Make each read of depth *at* wait for the other thread to read it too.

    Without one lock over the read and the write, both threads read *at* and
    both write a new depth. The wait is bounded, so a thread that a lock holds
    back is released after the timeout and the test stays finite.
    """

    def _get(self: Any) -> int:
        value: int = self.__dict__["_gated_depth"]
        if value == at:
            try:
                gate.wait(timeout=0.5)
            except threading.BrokenBarrierError:
                pass
        return value

    def _set(self: Any, value: int) -> None:
        self.__dict__["_gated_depth"] = value

    gated_class = type(
        "Gated" + type(container).__name__,
        (type(container),),
        {"_batch_depth": property(_get, _set)},
    )
    container.__dict__["_gated_depth"] = container.__dict__["_batch_depth"]
    container.__class__ = gated_class


def test_two_closes_that_read_the_same_depth_both_apply() -> None:
    container = _composite()
    first = container.batch_update()
    second = container.batch_update()
    _gate_depth_reads_at(container, threading.Barrier(2), at=2)

    closers = [threading.Thread(target=first.dispose), threading.Thread(target=second.dispose)]
    for closer in closers:
        closer.start()
    for closer in closers:
        closer.join(timeout=5)

    assert not any(closer.is_alive() for closer in closers)
    assert container._batch_depth == 0


def test_concurrent_open_and_close_keep_depth_exact() -> None:
    container = _composite()
    threads = 8
    iterations = 2_000

    def _cycle() -> None:
        for _ in range(iterations):
            container.batch_update().dispose()

    workers = [threading.Thread(target=_cycle) for _ in range(threads)]
    for worker in workers:
        worker.start()
    for worker in workers:
        worker.join(timeout=60)

    assert container._batch_depth == 0
    assert container._batch_dirty is False


@pytest.mark.parametrize("make", [_composite, _group], ids=["CompositeVM", "GroupVM"])
def test_a_change_that_races_the_outermost_close_is_not_lost(
    make: Callable[[], CompositeVM[ComponentVM] | GroupVM[ComponentVM]],
) -> None:
    container = make()
    events: list[str] = []
    container.on_collection_changed.subscribe(lambda event: events.append(event.action))
    handle = container.batch_update()
    _gate_depth_reads_at(container, threading.Barrier(2), at=1)

    change = threading.Thread(
        target=lambda: container._emit_collection_changed(CollectionChangedEvent(action="add"))
    )
    close = threading.Thread(target=handle.dispose)
    change.start()
    close.start()
    change.join(timeout=5)
    close.join(timeout=5)

    assert container._batch_depth == 0
    assert container._batch_dirty is False
    assert events in (["reset"], ["add"])
