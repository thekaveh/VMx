"""Unit tests for ServicedObservableCollection.

Conformance-level tests live in tests/conformance/test_col_001_to_004_serviced.py.
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, MutableSequence
from typing import Any, cast

import pytest

from vmx.collections.keyed_serviced_observable_collection import KeyedServicedObservableCollection
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.messages.collection_changed import CollectionChangedMessage
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _hub() -> MessageHub[CollectionChangedMessage[int]]:
    return MessageHub()


# ---------------------------------------------------------------------------
# Null-hub fallback
# ---------------------------------------------------------------------------


def test_no_hub_append_raises_local_event() -> None:
    sut: ServicedObservableCollection[str] = ServicedObservableCollection()
    events: list[CollectionChangedMessage[str]] = []
    sut.on_collection_changed.subscribe(events.append)

    sut.append("hello")

    assert len(events) == 1
    assert events[0].action == "add"
    assert events[0].new_items == ("hello",)


def test_no_hub_clear_raises_reset_event() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(1)
    sut.append(2)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    sut.clear()

    assert len(events) == 1
    assert events[0].action == "reset"


def test_no_hub_all_mutations_do_not_raise() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub=None)
    sut.append(1)
    sut.append(2)
    sut.remove(1)
    sut[0] = 99
    sut.clear()
    # No exception raised — pass


def test_no_hub_insert_emits_add() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(10)
    sut.append(30)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    sut.insert(1, 20)

    assert len(sut) == 3
    assert sut[1] == 20
    assert len(events) == 1
    assert events[0].action == "add"
    assert events[0].new_items == (20,)
    assert events[0].index == 1


def test_insert_negative_index_emits_effective_position() -> None:
    """spec/21 §3.2: the Add payload carries the actual insertion index."""
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(10)
    sut.append(30)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    sut.insert(-1, 20)

    assert sut[1] == 20
    assert events[-1].index == 1
    assert len(events) == 1
    assert events[0].action == "add"
    assert events[0].new_items == (20,)
    assert events[0].index == 1


def test_setitem_negative_index_emits_effective_position() -> None:
    """spec/21 §3.2: a replace via a negative index reports the resolved position."""
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(10)
    sut.append(30)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    sut[-1] = 99  # replaces index 1, not -1

    assert sut[1] == 99
    assert len(events) == 1
    assert events[0].action == "replace"
    assert events[0].index == 1


def test_delitem_negative_index_emits_effective_position() -> None:
    """spec/21 §3.2: a delete via a negative index reports the resolved position."""
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(10)
    sut.append(30)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    del sut[-1]  # removes index 1, not -1

    assert list(sut) == [10]
    assert len(events) == 1
    assert events[0].action == "remove"
    assert events[0].index == 1


# ---------------------------------------------------------------------------
# Hub wiring
# ---------------------------------------------------------------------------


def test_hub_append_publishes_add_message() -> None:
    hub: MessageHub[CollectionChangedMessage[str]] = MessageHub()
    sut: ServicedObservableCollection[str] = ServicedObservableCollection(hub)
    msgs: list[CollectionChangedMessage[str]] = []
    hub.messages.subscribe(msgs.append)  # type: ignore[arg-type]

    sut.append("x")

    assert len(msgs) == 1
    assert msgs[0].action == "add"
    assert msgs[0].new_items == ("x",)
    assert msgs[0].index == 0


def test_hub_remove_publishes_remove_message() -> None:
    hub: MessageHub[CollectionChangedMessage[str]] = MessageHub()
    sut: ServicedObservableCollection[str] = ServicedObservableCollection(hub)
    sut.append("y")

    msgs: list[CollectionChangedMessage[str]] = []
    hub.messages.subscribe(msgs.append)  # type: ignore[arg-type]
    sut.remove("y")

    assert len(msgs) == 1
    assert msgs[0].action == "remove"
    assert msgs[0].old_items == ("y",)


def test_hub_setitem_publishes_replace_message() -> None:
    hub: MessageHub[CollectionChangedMessage[str]] = MessageHub()
    sut: ServicedObservableCollection[str] = ServicedObservableCollection(hub)
    sut.append("old")

    msgs: list[CollectionChangedMessage[str]] = []
    hub.messages.subscribe(msgs.append)  # type: ignore[arg-type]
    sut[0] = "new"

    assert len(msgs) == 1
    assert msgs[0].action == "replace"
    assert msgs[0].new_items == ("new",)
    assert msgs[0].old_items == ("old",)


def test_hub_clear_publishes_reset_message() -> None:
    hub: MessageHub[CollectionChangedMessage[str]] = MessageHub()
    sut: ServicedObservableCollection[str] = ServicedObservableCollection(hub)
    sut.append("a")

    msgs: list[CollectionChangedMessage[str]] = []
    hub.messages.subscribe(msgs.append)  # type: ignore[arg-type]
    sut.clear()

    assert len(msgs) == 1
    assert msgs[0].action == "reset"
    assert msgs[0].new_items == ()
    assert msgs[0].old_items == ()
    assert msgs[0].index == -1


def test_both_local_and_hub_observe_change() -> None:
    hub: MessageHub[CollectionChangedMessage[int]] = _hub()
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub)

    local_saw: list[bool] = []
    hub_saw: list[bool] = []
    sut.on_collection_changed.subscribe(lambda _: local_saw.append(True))
    hub.messages.subscribe(lambda _: hub_saw.append(True))

    sut.append(42)

    assert local_saw == [True]
    assert hub_saw == [True]


# ---------------------------------------------------------------------------
# Large-N stress
# ---------------------------------------------------------------------------


def test_stress_10k_appends_and_clear() -> None:
    hub: MessageHub[CollectionChangedMessage[int]] = _hub()
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub)
    hub_count: list[int] = [0]
    hub.messages.subscribe(lambda _: hub_count.__setitem__(0, hub_count[0] + 1))

    n = 10_000
    for i in range(n):
        sut.append(i)
    sut.clear()

    assert len(sut) == 0
    assert hub_count[0] == n + 1  # n adds + 1 reset


# ---------------------------------------------------------------------------
# del / __delitem__
# ---------------------------------------------------------------------------


def test_delitem_emits_remove_event() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.append(10)
    sut.append(20)
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    del sut[0]

    assert len(events) == 1
    assert events[0].action == "remove"
    assert events[0].old_items == (10,)
    assert events[0].index == 0
    assert list(sut) == [20]


def test_remove_nonexistent_raises_value_error() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    with pytest.raises(ValueError):
        sut.remove(999)


def test_collection_changed_message_direct_construction_keeps_old_defaults() -> None:
    sender = object()

    message: CollectionChangedMessage[int] = CollectionChangedMessage(sender, "add", (42,), (), 3)

    assert message.sender is sender
    assert message.action == "add"
    assert message.new_items == (42,)
    assert message.old_items == ()
    assert message.index == 3
    assert message.old_index == -1
    assert message.new_index == -1


def test_empty_slice_delete_and_assign_emit_nothing() -> None:
    sut: ServicedObservableCollection[int] = ServicedObservableCollection()
    sut.extend([1, 2, 3])
    events: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(events.append)

    del sut[1:1]
    sut[1:1] = []

    assert events == []
    assert list(sut) == [1, 2, 3]


# ---------------------------------------------------------------------------
# reverse() — one Reset, no interim order (spec/21 §2.3.6, ADR-0193, #1316)
# ---------------------------------------------------------------------------


def test_reverse_sends_one_reset_and_observers_see_only_the_final_order() -> None:
    hub = _hub()
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub)
    sut.extend([1, 2, 3, 4])
    local: list[tuple[str, int, list[int]]] = []
    published: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(lambda m: local.append((m.action, m.index, list(sut))))
    hub.messages.subscribe(published.append)  # type: ignore[arg-type]

    sut.reverse()

    assert local == [("reset", -1, [4, 3, 2, 1])]
    assert [(m.action, m.index) for m in published] == [("reset", -1)]
    assert list(sut) == [4, 3, 2, 1]


@pytest.mark.parametrize("items", [[], [1]])
def test_reverse_of_zero_or_one_item_sends_nothing(items: list[int]) -> None:
    hub = _hub()
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub)
    sut.extend(items)
    local: list[CollectionChangedMessage[int]] = []
    published: list[CollectionChangedMessage[int]] = []
    sut.on_collection_changed.subscribe(local.append)
    hub.messages.subscribe(published.append)  # type: ignore[arg-type]

    sut.reverse()

    assert local == []
    assert published == []
    assert list(sut) == items


# ---------------------------------------------------------------------------
# pop() and extend() behave as the MutableSequence mixins (#3101)
# ---------------------------------------------------------------------------

Mutation = Callable[[MutableSequence[int]], object]


def _observed(collection: MutableSequence[int], mutate: Mutation) -> tuple[Any, ...]:
    """The result or error of *mutate*, the local and hub messages, and the items after it."""
    local: list[CollectionChangedMessage[int]] = []
    published: list[CollectionChangedMessage[int]] = []
    sut = cast(ServicedObservableCollection[int], collection)
    sut.on_collection_changed.subscribe(local.append)
    assert sut._hub is not None
    sut._hub.messages.subscribe(published.append)  # type: ignore[arg-type]
    result: object
    try:
        result = mutate(collection)
    except Exception as error:
        result = (type(error), str(error))
    assert published == local
    messages = [(m.action, m.new_items, m.old_items, m.index) for m in local]
    return result, messages, list(collection)


def _filled(keyed: bool, items: Iterable[int]) -> MutableSequence[int]:
    collection: MutableSequence[int]
    if keyed:
        collection = KeyedServicedObservableCollection(lambda item: item, _hub())
    else:
        collection = ServicedObservableCollection(_hub())
    collection.extend(items)
    return collection


@pytest.mark.parametrize("keyed", [False, True])
@pytest.mark.parametrize(
    ("items", "args"),
    [([1, 2, 3], ()), ([1, 2, 3], (0,)), ([1, 2, 3], (-2,)), ([1, 2, 3], (3,)), ([], ())],
)
def test_pop_equals_the_inherited_pop(keyed: bool, items: list[int], args: tuple[int, ...]) -> None:
    expected = _observed(_filled(keyed, items), lambda c: MutableSequence.pop(c, *args))

    assert _observed(_filled(keyed, items), lambda c: c.pop(*args)) == expected


def _failing() -> Iterator[int]:
    yield 7
    raise ValueError("the input failed")


@pytest.mark.parametrize(
    "values_for", [lambda c: c, lambda _c: [7, 8], lambda _c: (), lambda _c: _failing()]
)
def test_extend_equals_the_inherited_extend(values_for: Callable[[Any], Iterable[int]]) -> None:
    """Also of itself, and of an input that fails after its first item."""
    expected = _observed(_filled(False, [1, 2]), lambda c: MutableSequence.extend(c, values_for(c)))

    assert _observed(_filled(False, [1, 2]), lambda c: c.extend(values_for(c))) == expected


def test_in_place_addition_extends_and_keeps_the_collection() -> None:
    sut = _filled(False, [1])
    same = sut
    same += [2, 3]
    assert same is sut
    assert list(sut) == [1, 2, 3]


# ---------------------------------------------------------------------------
# Sender name (ADR-0194, #1309)
# ---------------------------------------------------------------------------


def test_plain_collection_message_keeps_its_type_name() -> None:
    hub = _hub()
    sut: ServicedObservableCollection[int] = ServicedObservableCollection(hub)
    published: list[CollectionChangedMessage[int]] = []
    hub.messages.subscribe(published.append)  # type: ignore[arg-type]

    sut.append(1)

    assert [m.sender_name for m in published] == ["ServicedObservableCollection"]


def test_direct_message_derives_the_sender_type_name_unless_given() -> None:
    sender = ServicedObservableCollection[int]()

    derived: CollectionChangedMessage[int] = CollectionChangedMessage(sender=sender, action="reset")
    named: CollectionChangedMessage[int] = CollectionChangedMessage(
        sender=sender, action="reset", sender_name="people"
    )

    assert derived.sender_name == "ServicedObservableCollection"
    assert named.sender_name == "people"
    assert named.sender_object is sender


def test_direct_message_keeps_an_explicit_empty_sender_name() -> None:
    # An empty container name stays empty, as in the other flavors (ADR-0194).
    sender = ServicedObservableCollection[int]()

    message: CollectionChangedMessage[int] = CollectionChangedMessage(
        sender=sender, action="reset", sender_name=""
    )

    assert message.sender_name == ""
