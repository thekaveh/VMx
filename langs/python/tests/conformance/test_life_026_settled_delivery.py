"""Conformance test: LIFE-026 — a lifecycle call while a settled status is delivered.

An observer cannot start the next transition from inside the delivery, and a
repeat of the operation is a no-op. A call from another thread waits until the
transition has ended (spec/02 §2.4). ``test_lifecycle_settlement_wait`` covers
background and container transitions, rollbacks and wait-for cycles.
"""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

import pytest

from tests.liveness import join_thread
from tests.wait_graph_seams import wait_until_waiting
from vmx import (
    ComponentVM,
    ConstructionStatus,
    ConstructionStatusChangedMessage,
    MessageHub,
    RxDispatcher,
    StatusTransitionError,
)

S = ConstructionStatus


def _construct_with(
    during: Callable[[ComponentVM], None],
) -> tuple[ComponentVM, list[ConstructionStatus], list[BaseException]]:
    """Construct a VM and run *during* while its Constructed is delivered."""
    hub: MessageHub[Any] = MessageHub()
    vm = ComponentVM(name="vm", hub=hub, dispatcher=RxDispatcher.immediate())
    statuses: list[ConstructionStatus] = []
    caught: list[BaseException] = []

    def observe(message: object) -> None:
        if not isinstance(message, ConstructionStatusChangedMessage):
            return
        statuses.append(message.status)
        if statuses == [S.CONSTRUCTING, S.CONSTRUCTED]:
            try:
                during(vm)
            except StatusTransitionError as error:
                caught.append(error)

    hub.messages.subscribe(observe)
    vm.construct()
    return vm, statuses, caught


@pytest.mark.conformance("LIFE-026")
@pytest.mark.parametrize("operation", ["destruct", "reconstruct"])
def test_LIFE_026_an_observer_cannot_start_the_next_transition(operation: str) -> None:
    vm, statuses, caught = _construct_with(lambda vm: getattr(vm, operation)())

    assert [type(error) for error in caught] == [StatusTransitionError]
    assert statuses == [S.CONSTRUCTING, S.CONSTRUCTED]

    vm.destruct()
    assert statuses == [S.CONSTRUCTING, S.CONSTRUCTED, S.DESTRUCTING, S.DESTRUCTED]


@pytest.mark.conformance("LIFE-026")
def test_LIFE_026_a_repeated_construct_is_a_no_op() -> None:
    vm, statuses, caught = _construct_with(ComponentVM.construct)

    assert caught == []
    assert statuses == [S.CONSTRUCTING, S.CONSTRUCTED]
    assert vm.status is S.CONSTRUCTED


@pytest.mark.conformance("LIFE-026")
def test_LIFE_026_another_threads_call_waits_for_the_end_of_the_transition() -> None:
    errors: list[BaseException] = []
    threads: list[threading.Thread] = []
    status_while_waiting: list[ConstructionStatus] = []

    def destruct(vm: ComponentVM) -> None:
        try:
            vm.destruct()
        except BaseException as error:
            errors.append(error)

    def call_from_another_thread(vm: ComponentVM) -> None:
        thread = threading.Thread(target=destruct, args=(vm,), daemon=True)
        threads.append(thread)
        thread.start()
        assert thread.ident is not None
        wait_until_waiting(thread.ident)
        status_while_waiting.append(vm.status)

    vm, statuses, caught = _construct_with(call_from_another_thread)
    join_thread(threads[0])

    assert not threads[0].is_alive()
    assert caught == []
    assert errors == []
    assert status_while_waiting == [S.CONSTRUCTED]
    assert statuses == [S.CONSTRUCTING, S.CONSTRUCTED, S.DESTRUCTING, S.DESTRUCTED]
    assert vm.status is S.DESTRUCTED
