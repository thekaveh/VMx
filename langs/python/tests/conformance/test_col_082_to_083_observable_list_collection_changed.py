"""Conformance tests: COL-082..COL-083 — ObservableList any-change stream.

``on_collection_changed`` is the any-change stream under the name of the
sibling container types (spec/21-collections.md §3, ADR-0304). It emits one
``CollectionChangedEvent("reset")`` for each effective change, after the granular
event and before ``Count``. Inside a batch it is suppressed, and the outermost
batch exit that mutated the list emits it once.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList

Operation = Callable[[ObservableList[int]], object]


class SubscriberError(Exception):
    """Raised by the failing subscriber."""


def _raise(_: object) -> None:
    raise SubscriberError


def _empty(lst: ObservableList[int]) -> None:
    return None


def _one(lst: ObservableList[int]) -> None:
    lst.append(1)


def _append_two(lst: ObservableList[int]) -> None:
    lst.append(2)


def _append_then_remove(lst: ObservableList[int]) -> None:
    lst.append(2)
    lst.remove(2)


def _record(
    source: ObservableList[int] | ReadOnlyObservableList[int],
    order: list[str],
) -> None:
    """Record every notification of *source* in delivery order.

    The labels are the granular event name, ``changed`` for the any-change
    stream, and the property name for each ``PropertyChanged``.
    """
    source.on_item_added.subscribe(lambda _: order.append("item_added"))
    source.on_item_removed.subscribe(lambda _: order.append("item_removed"))
    source.on_item_replaced.subscribe(lambda _: order.append("item_replaced"))
    source.on_reset.subscribe(lambda _: order.append("reset"))
    source.on_collection_changed.subscribe(lambda _: order.append("changed"))
    source.on_property_changed.subscribe(order.append)


# ---------------------------------------------------------------------------
# COL-082 — one any-change emission per effective change
# ---------------------------------------------------------------------------

_EFFECTIVE_CASES: list[tuple[str, Operation, Operation, list[str]]] = [
    ("append", _empty, lambda lst: lst.append(1), ["item_added", "changed", "Count"]),
    ("insert", _empty, lambda lst: lst.insert(0, 1), ["item_added", "changed", "Count"]),
    ("remove", _one, lambda lst: lst.remove(1), ["item_removed", "changed", "Count"]),
    ("remove_at", _one, lambda lst: lst.remove_at(0), ["item_removed", "changed", "Count"]),
    ("replace", _one, lambda lst: lst.replace(0, 2), ["item_replaced", "changed"]),
    ("clear", _one, lambda lst: lst.clear(), ["reset", "changed", "Count"]),
    (
        "replace_all_new_count",
        _one,
        lambda lst: lst.replace_all([1, 2]),
        ["reset", "changed", "Count"],
    ),
    ("replace_all_same_count", _one, lambda lst: lst.replace_all([2]), ["reset", "changed"]),
]


@pytest.mark.conformance("COL-082")
@pytest.mark.parametrize("view", ["list", "read_only"])
@pytest.mark.parametrize(
    ("setup", "operation", "expected"),
    [case[1:] for case in _EFFECTIVE_CASES],
    ids=[case[0] for case in _EFFECTIVE_CASES],
)
def test_COL_082_one_emission_after_the_granular_event_and_before_count(
    view: str,
    setup: Operation,
    operation: Operation,
    expected: list[str],
) -> None:
    lst: ObservableList[int] = ObservableList()
    setup(lst)
    order: list[str] = []
    _record(lst if view == "list" else ReadOnlyObservableList(lst), order)

    operation(lst)

    assert order == expected


@pytest.mark.conformance("COL-082")
@pytest.mark.parametrize("view", ["list", "read_only"])
@pytest.mark.parametrize(
    "operation",
    [lambda lst: lst.clear(), lambda lst: lst.replace_all([])],
    ids=["clear_empty", "replace_all_empty"],
)
def test_COL_082_no_op_emits_nothing(view: str, operation: Operation) -> None:
    lst: ObservableList[int] = ObservableList()
    order: list[str] = []
    _record(lst if view == "list" else ReadOnlyObservableList(lst), order)

    operation(lst)

    assert order == []


@pytest.mark.conformance("COL-082")
def test_COL_082_payload_is_a_reset_signal_with_no_items_and_no_indexes() -> None:
    lst: ObservableList[int] = ObservableList()
    lst.append(1)
    received: list[CollectionChangedEvent] = []
    lst.on_collection_changed.subscribe(received.append)

    lst.replace(0, 2)

    assert received == [CollectionChangedEvent("reset")]
    event = received[0]
    assert event.action == "reset"
    assert (event.new_items, event.old_items, event.new_index, event.old_index) == ((), (), -1, -1)


# ---------------------------------------------------------------------------
# COL-083 — batch suppression and failing-subscriber delivery
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-083")
def test_COL_083_batch_of_three_mutations_emits_once_at_the_outermost_exit() -> None:
    lst: ObservableList[int] = ObservableList()
    order: list[str] = []
    _record(lst, order)

    with lst.batch_update():
        lst.append(1)
        lst.append(2)
        lst.remove(1)
        assert order == []

    assert order == ["reset", "changed", "Count"]


@pytest.mark.conformance("COL-083")
def test_COL_083_nested_batch_emits_once_at_the_outermost_exit() -> None:
    lst: ObservableList[int] = ObservableList()
    order: list[str] = []
    _record(lst, order)

    with lst.batch_update():
        with lst.batch_update():
            lst.append(1)
        assert order == []

    assert order == ["reset", "changed", "Count"]


@pytest.mark.conformance("COL-083")
@pytest.mark.parametrize(
    ("setup", "batch", "expected"),
    [
        (_one, lambda lst: lst.replace(0, 2), ["reset", "changed"]),
        (_empty, _append_then_remove, ["reset", "changed"]),
        (_empty, lambda lst: None, []),
    ],
    ids=["same_count_mutation", "net_zero_mutation", "batch_without_mutation"],
)
def test_COL_083_batch_exit_emits_only_when_the_batch_mutated(
    setup: Operation,
    batch: Operation,
    expected: list[str],
) -> None:
    lst: ObservableList[int] = ObservableList()
    setup(lst)
    order: list[str] = []
    _record(lst, order)

    with lst.batch_update():
        batch(lst)

    assert order == expected


@pytest.mark.conformance("COL-083")
@pytest.mark.parametrize("raising", ["granular", "any_change"])
@pytest.mark.parametrize(
    ("setup", "operation", "expected"),
    [case[1:] for case in _EFFECTIVE_CASES],
    ids=[case[0] for case in _EFFECTIVE_CASES],
)
def test_COL_083_failing_subscriber_skips_no_later_step(
    raising: str,
    setup: Operation,
    operation: Operation,
    expected: list[str],
) -> None:
    lst: ObservableList[int] = ObservableList()
    setup(lst)
    granular_streams = {
        "item_added": lst.on_item_added,
        "item_removed": lst.on_item_removed,
        "item_replaced": lst.on_item_replaced,
        "reset": lst.on_reset,
    }
    # The first subscriber of the chosen stream raises. The recorder subscribes
    # later to every step, so it must still see the whole sequence.
    raising_stream = (
        granular_streams[expected[0]] if raising == "granular" else lst.on_collection_changed
    )
    raising_stream.subscribe(_raise)
    order: list[str] = []
    _record(lst, order)

    with pytest.raises(SubscriberError):
        operation(lst)

    assert order == expected


@pytest.mark.conformance("COL-083")
@pytest.mark.parametrize(
    ("setup", "operation", "expected"),
    [case[1:] for case in _EFFECTIVE_CASES if "Count" in case[3]],
    ids=[case[0] for case in _EFFECTIVE_CASES if "Count" in case[3]],
)
def test_COL_083_failing_count_subscriber_skips_no_later_step(
    setup: Operation,
    operation: Operation,
    expected: list[str],
) -> None:
    lst: ObservableList[int] = ObservableList()
    setup(lst)
    lst.on_property_changed.subscribe(_raise)
    order: list[str] = []
    _record(lst, order)

    with pytest.raises(SubscriberError):
        operation(lst)

    assert order == expected


@pytest.mark.conformance("COL-083")
@pytest.mark.parametrize("stream_name", ["on_reset", "on_collection_changed"])
def test_COL_083_failing_subscriber_at_batch_exit_skips_no_later_step(stream_name: str) -> None:
    lst: ObservableList[int] = ObservableList()
    getattr(lst, stream_name).subscribe(_raise)
    order: list[str] = []
    _record(lst, order)

    with pytest.raises(SubscriberError):
        with lst.batch_update():
            _append_two(lst)

    assert order == ["reset", "changed", "Count"]
