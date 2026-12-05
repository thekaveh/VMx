"""Conformance test: GRP-018 — nested structural calls are refused; a batch Reset waits.

A structural mutator of a GroupVM holds its membership transaction through its
publication (ADR-0264). A structural call on the same group, made from a local
CollectionChanged subscriber during that publication, fails with the "membership
transaction in progress" error before it changes anything. The hub receives the
outer change's message only, and the hub order equals the commit order. A batch
whose outermost completion runs while another transaction is open raises its
Reset after that transaction's publication, not before (ADR-0266, spec/07-group-vm.md
§1.1 and §5, spec/06-composite-vm.md §4.1 and §4.2).
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from vmx.collections import CollectionChangedEvent
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.groups.builders import GroupVMBuilder
from vmx.groups.group_vm import GroupVM
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

IN_PROGRESS = "membership transaction is already in progress"
_DISPATCHER = RxDispatcher.immediate()

Mutate = Callable[[GroupVM[ComponentVM], ComponentVM, ComponentVM, ComponentVM], object]


def _child(
    hub: MessageHub[Any], name: str, on_construct: Callable[[], None] | None = None
) -> ComponentVM:
    builder = ComponentVMBuilder().name(name).services(hub, _DISPATCHER)
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


def _group(hub: MessageHub[Any], children: list[ComponentVM]) -> GroupVM[ComponentVM]:
    group = (
        GroupVMBuilder[ComponentVM]()
        .name("g")
        .services(hub, _DISPATCHER)
        .children(lambda: list(children))
        .auto_construct_on_add(True)
        .build()
    )
    group.construct()
    return group


def _group_messages(
    hub: MessageHub[Any], group: GroupVM[ComponentVM]
) -> list[CollectionChangedMessage[object]]:
    messages: list[CollectionChangedMessage[object]] = []

    def record(message: object) -> None:
        if isinstance(message, CollectionChangedMessage) and message.sender is group:
            messages.append(message)

    hub.messages.subscribe(record)
    return messages


def _apply(mirror: list[object], message: CollectionChangedMessage[object]) -> None:
    """Apply one hub message to a mirror of the group's membership."""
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


MUTATORS = [
    pytest.param(lambda g, x, _y, _w: g.remove(x), "remove", ("Y", "W"), id="remove"),
    pytest.param(lambda g, _x, _y, _w: g.remove_at(0), "remove", ("Y", "W"), id="remove_at"),
    pytest.param(lambda g, _x, _y, _w: g.clear(), "reset", (), id="clear"),
    pytest.param(lambda g, _x, _y, _w: g.move(0, 2), "move", ("Y", "W", "X"), id="move"),
]


@pytest.mark.conformance("GRP-018")
@pytest.mark.parametrize(("outer", "action", "expected_names"), MUTATORS)
def test_GRP_018_nested_remove_during_publication_is_refused(
    outer: Mutate, action: str, expected_names: tuple[str, ...]
) -> None:
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    group = _group(hub, [x, y, w])
    by_name = {"X": x, "Y": y, "W": w}
    mirror: list[object] = list(group.snapshot())
    messages = _group_messages(hub, group)
    events: list[CollectionChangedEvent] = []
    refusals: list[BaseException] = []

    def on_change(event: CollectionChangedEvent) -> None:
        events.append(event)
        # The first event is the outer change's own publication.
        if len(events) == 1:
            try:
                group.remove(w)
            except RuntimeError as error:
                refusals.append(error)

    group.on_collection_changed.subscribe(on_change)

    outer(group, x, y, w)

    assert len(refusals) == 1, "the nested remove fails with the re-entrant error"
    assert IN_PROGRESS in str(refusals[0])
    assert [event.action for event in events] == [action], "the refused call publishes nothing"
    assert group.snapshot() == tuple(by_name[name] for name in expected_names)
    assert [message.action for message in messages] == [action], (
        "the hub gets the outer message only"
    )
    for message in messages:
        _apply(mirror, message)
    assert mirror == list(group.snapshot()), "a mirror of the hub messages ends equal to the group"


@pytest.mark.conformance("GRP-018")
def test_GRP_018_batch_reset_is_published_under_the_transaction() -> None:
    # One Move inside the batch is suppressed, so the batch is dirty. Disposing it
    # with no transaction open raises the Reset under a transaction of its own,
    # so the subscriber's nested Remove is refused.
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    group = _group(hub, [x, y, w])
    messages = _group_messages(hub, group)
    events: list[str] = []
    refusals: list[BaseException] = []

    def on_change(event: CollectionChangedEvent) -> None:
        events.append(event.action)
        if event.action == "reset":
            try:
                group.remove(w)
            except RuntimeError as error:
                refusals.append(error)

    batch = group.batch_update()
    group.move(0, 2)
    group.on_collection_changed.subscribe(on_change)
    assert events == [], "the open batch suppresses the Move"

    batch.dispose()

    assert events == ["reset"]
    assert [message.action for message in messages] == ["reset"]
    assert len(refusals) == 1, "the nested remove fails with the re-entrant error"
    assert IN_PROGRESS in str(refusals[0])
    assert group.snapshot() == (y, w, x)


@pytest.mark.conformance("GRP-018")
def test_GRP_018_batch_reset_waits_for_the_add_transaction() -> None:
    # The batch's one Move is suppressed. The added child's construct hook then
    # disposes the batch while the add holds its transaction. The Reset must
    # follow the add's own collection change and hub message.
    hub: MessageHub[Any] = MessageHub()
    x, y, w = (_child(hub, name) for name in ("X", "Y", "W"))
    group = _group(hub, [x, y, w])
    messages = _group_messages(hub, group)
    seen: list[tuple[str, tuple[object, ...]]] = []
    batch = group.batch_update()
    group.move(0, 2)
    held = _child(hub, "V", on_construct=batch.dispose)
    group.on_collection_changed.subscribe(
        lambda event: seen.append((event.action, group.snapshot()))
    )

    group.add(held)

    assert [action for action, _ in seen] == ["add", "reset"]
    assert seen[1] == ("reset", (y, w, x, held)), "the Reset sees the final membership"
    assert [message.action for message in messages] == ["add", "reset"]
    assert group.snapshot() == (y, w, x, held)
