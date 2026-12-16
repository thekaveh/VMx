"""Conformance test: COMP-055 — nested structural calls are refused; a batch Reset waits.

A CompositeVM move holds its membership transaction through its publication
(ADR-0264). A structural call on the same composite, made from a local
CollectionChanged subscriber during that publication, fails with the
"membership transaction in progress" error before it changes anything. The hub
receives the outer change's message only, and the hub order equals the commit
order. A batch whose outermost completion runs while another transaction is open
raises its Reset after that transaction's publication (ADR-0266, spec/06-composite-vm.md
§4.1 and §4.2).
"""

from __future__ import annotations

from typing import Any

import pytest

from vmx.collections import CollectionChangedEvent
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder
from vmx.composites.composite_vm import CompositeVM
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

IN_PROGRESS = "membership transaction is already in progress"
_DISPATCHER = RxDispatcher.immediate()


def _child(hub: MessageHub[Any], name: str, on_construct: Any = None) -> ComponentVM:
    builder = ComponentVMBuilder().name(name).services(hub, _DISPATCHER)
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


def _composite(hub: MessageHub[Any], children: list[ComponentVM]) -> CompositeVM[ComponentVM]:
    composite = (
        CompositeVMBuilder[ComponentVM]()
        .name("p")
        .services(hub, _DISPATCHER)
        .children(lambda: list(children))
        .auto_construct_on_add(True)
        .build()
    )
    composite.construct()
    return composite


def _composite_messages(
    hub: MessageHub[Any], composite: CompositeVM[ComponentVM]
) -> list[CollectionChangedMessage[object]]:
    messages: list[CollectionChangedMessage[object]] = []

    def record(message: object) -> None:
        if isinstance(message, CollectionChangedMessage) and message.sender is composite:
            messages.append(message)

    hub.messages.subscribe(record)
    return messages


def _apply(mirror: list[object], message: CollectionChangedMessage[object]) -> None:
    """Apply one hub message to a mirror of the composite's membership."""
    if message.action == "add":
        mirror.insert(message.new_index, message.new_items[0])
    elif message.action == "remove":
        del mirror[message.old_index]
    elif message.action == "move":
        mirror.insert(message.new_index, mirror.pop(message.old_index))
    elif message.action == "reset":
        mirror.clear()
    else:
        raise AssertionError(f"unexpected action {message.action!r}")


@pytest.mark.conformance("COMP-055")
def test_COMP_055_nested_remove_during_move_publication_is_refused() -> None:
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    composite = _composite(hub, [x, y, w])
    mirror: list[object] = list(composite.snapshot())
    messages = _composite_messages(hub, composite)
    events: list[CollectionChangedEvent] = []
    refusals: list[BaseException] = []

    def on_change(event: CollectionChangedEvent) -> None:
        events.append(event)
        # The first event is the move's own publication.
        if len(events) == 1:
            try:
                composite.remove(w)
            except RuntimeError as error:
                refusals.append(error)

    composite.on_collection_changed.subscribe(on_change)

    composite.move(0, 2)

    assert len(refusals) == 1, "the nested remove fails with the re-entrant error"
    assert IN_PROGRESS in str(refusals[0])
    assert [event.action for event in events] == ["move"], "the refused call publishes nothing"
    assert composite.snapshot() == (y, w, x), "the refused remove leaves W in place"
    assert [message.action for message in messages] == ["move"], "the hub gets the move only"
    for message in messages:
        _apply(mirror, message)
    assert mirror == list(composite.snapshot()), "a mirror of the hub messages ends equal to p"


@pytest.mark.conformance("COMP-055")
def test_COMP_055_batch_reset_is_published_under_the_transaction() -> None:
    # One Move inside the batch is suppressed, so the batch is dirty. Disposing it
    # with no transaction open raises the Reset under a transaction of its own,
    # so the subscriber's nested Remove is refused.
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    composite = _composite(hub, [x, y, w])
    messages = _composite_messages(hub, composite)
    events: list[str] = []
    refusals: list[BaseException] = []

    def on_change(event: CollectionChangedEvent) -> None:
        events.append(event.action)
        if event.action == "reset":
            try:
                composite.remove(w)
            except RuntimeError as error:
                refusals.append(error)

    batch = composite.batch_update()
    composite.move(0, 2)
    composite.on_collection_changed.subscribe(on_change)
    assert events == [], "the open batch suppresses the Move"

    batch.dispose()

    assert events == ["reset"]
    assert [message.action for message in messages] == ["reset"]
    assert len(refusals) == 1, "the nested remove fails with the re-entrant error"
    assert IN_PROGRESS in str(refusals[0])
    assert composite.snapshot() == (y, w, x)


@pytest.mark.conformance("COMP-055")
def test_COMP_055_batch_reset_waits_for_the_add_transaction() -> None:
    # The batch's one Move is suppressed. The added child's construct hook then
    # disposes the batch while the add holds its transaction. The Reset must
    # follow the add's own collection change and hub message.
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    composite = _composite(hub, [x, y, w])
    messages = _composite_messages(hub, composite)
    seen: list[tuple[str, tuple[object, ...]]] = []
    batch = composite.batch_update()
    composite.move(0, 2)
    held = _child(hub, "V", on_construct=batch.dispose)
    composite.on_collection_changed.subscribe(
        lambda event: seen.append((event.action, composite.snapshot()))
    )

    composite.add(held)

    assert [action for action, _ in seen] == ["add", "reset"]
    assert seen[1] == ("reset", (y, w, x, held)), "the Reset sees the final membership"
    assert [message.action for message in messages] == ["add", "reset"]
    assert composite.snapshot() == (y, w, x, held)
