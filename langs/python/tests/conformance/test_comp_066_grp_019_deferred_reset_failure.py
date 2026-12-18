"""Conformance tests: COMP-066 and GRP-019 — a deferred Reset failure after a failed add.

A batch whose outermost completion runs inside an add's membership transaction
defers its Reset until that transaction ends (ADR-0266). When the add fails, the
add's own error is raised, and a failure of the deferred Reset goes to the
stream-fed route: it is logged at level ERROR with the container's
``vmx_channel`` (spec/06-composite-vm.md §4.1, spec/07-group-vm.md §5,
spec/03-messages.md §3.6 rule 4, ADR-0408).
"""

from __future__ import annotations

import logging
from collections.abc import Callable
from typing import Any

import pytest

from vmx.collections import CollectionChangedEvent
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder
from vmx.groups.builders import GroupVMBuilder
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

_DISPATCHER = RxDispatcher.immediate()


class _ConstructError(RuntimeError):
    pass


class _ResetSubscriberError(RuntimeError):
    pass


def _child(
    hub: MessageHub[Any], name: str, on_construct: Callable[[], None] | None = None
) -> ComponentVM:
    builder = ComponentVMBuilder().name(name).services(hub, _DISPATCHER)
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


def _composite(hub: MessageHub[Any], children: list[ComponentVM]) -> Any:
    return (
        CompositeVMBuilder[ComponentVM]()
        .name("p")
        .services(hub, _DISPATCHER)
        .children(lambda: list(children))
        .auto_construct_on_add(True)
        .build()
    )


def _group(hub: MessageHub[Any], children: list[ComponentVM]) -> Any:
    return (
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .services(hub, _DISPATCHER)
        .children(lambda: list(children))
        .auto_construct_on_add(True)
        .build()
    )


def _assert_reset_failure_is_logged(
    build: Callable[[MessageHub[Any], list[ComponentVM]], Any],
    channel: str,
    caplog: pytest.LogCaptureFixture,
) -> None:
    hub: MessageHub[Any] = MessageHub()
    x, y = _child(hub, "X"), _child(hub, "Y")
    container = build(hub, [x, y])
    container.construct()
    batch = container.batch_update()
    container.move(0, 1)  # suppressed, so the batch is dirty
    resets: list[CollectionChangedEvent] = []

    def on_change(event: CollectionChangedEvent) -> None:
        if event.action == "reset":
            resets.append(event)
            raise _ResetSubscriberError("reset subscriber failed")

    container.on_collection_changed.subscribe(on_change)

    def failing_construct() -> None:
        batch.dispose()  # completes inside the add's transaction: the Reset waits
        raise _ConstructError("construct failed")

    v = _child(hub, "V", failing_construct)
    caplog.clear()
    with caplog.at_level(logging.ERROR, logger="vmx"), pytest.raises(_ConstructError):
        container.add(v)

    assert len(resets) == 1, "the deferred Reset is delivered once"
    assert v not in container.snapshot(), "the failed add leaves V out"
    records = [record for record in caplog.records if hasattr(record, "vmx_channel")]
    assert len(records) == 1, "the Reset failure is logged once"
    record = records[0]
    assert record.levelno == logging.ERROR
    assert getattr(record, "vmx_channel", None) == channel
    assert record.name.startswith("vmx")
    assert record.exc_info is not None
    assert isinstance(record.exc_info[1], _ResetSubscriberError)


@pytest.mark.conformance("COMP-066")
def test_COMP_066_deferred_reset_failure_after_a_failed_add_is_logged(
    caplog: pytest.LogCaptureFixture,
) -> None:
    _assert_reset_failure_is_logged(_composite, "CompositeVM.collection_changed", caplog)


@pytest.mark.conformance("GRP-019")
def test_GRP_019_deferred_reset_failure_after_a_failed_add_is_logged(
    caplog: pytest.LogCaptureFixture,
) -> None:
    _assert_reset_failure_is_logged(_group, "GroupVM.collection_changed", caplog)
