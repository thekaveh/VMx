"""Conformance tests: COL-095..COL-097 — SelectionSet keyed multi-selection.

Selection order, one emission per effective operation, delivery of a change
made during delivery, and disposal (spec/21 §11, ADR-0324).
"""

from __future__ import annotations

import pytest

from vmx.collections.selection_set import SelectionSet

# ---------------------------------------------------------------------------
# COL-095 — each effective operation emits once, and nothing when unchanged
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-095")
def test_COL_095_each_effective_operation_emits_once() -> None:
    """COL-095: the subscriber receives the seven effective changes, in order.

    Given an empty SelectionSet with a Changed subscriber, when these run in
    order: add a, add a, toggle b, toggle a, add range [c, b, d], add range
    [c], replace [d, c, d], replace [d, c], retain keys other than c, retain
    all keys, clear, clear, then the subscriber received exactly [a], [a, b],
    [b], [b, c, d], [d, c], [d] and [], the two adds returned true and false,
    the toggles true and false, and Items, Count and Contains show an empty set
    at the end.
    """
    sut: SelectionSet[str] = SelectionSet()
    received: list[tuple[str, ...]] = []
    sut.changed.subscribe(on_next=received.append)

    first_add = sut.add("a")
    second_add = sut.add("a")
    first_toggle = sut.toggle("b")
    second_toggle = sut.toggle("a")
    sut.add_range(["c", "b", "d"])
    sut.add_range(["c"])
    sut.replace(["d", "c", "d"])
    sut.replace(["d", "c"])
    sut.retain(lambda key: key != "c")
    sut.retain(lambda _key: True)
    sut.clear()
    sut.clear()

    assert received == [("a",), ("a", "b"), ("b",), ("b", "c", "d"), ("d", "c"), ("d",), ()]
    assert [first_add, second_add] == [True, False]
    assert [first_toggle, second_toggle] == [True, False]
    assert sut.items == ()
    assert sut.count == 0
    assert not any(sut.contains(key) for key in "abcd")


# ---------------------------------------------------------------------------
# COL-096 — a change made during delivery reaches every subscriber in order
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-096")
def test_COL_096_change_made_during_delivery_reaches_every_subscriber_in_order() -> None:
    """COL-096: the change queued during delivery follows the value being delivered.

    Given two Changed subscribers, the first of which adds key 2 when it
    receives [1], when key 1 is added, then each subscriber received [1] and
    then [1, 2].
    """
    sut: SelectionSet[int] = SelectionSet()
    first_seen: list[tuple[int, ...]] = []
    second_seen: list[tuple[int, ...]] = []

    def first_subscriber(items: tuple[int, ...]) -> None:
        first_seen.append(items)
        if items == (1,):
            sut.add(2)

    sut.changed.subscribe(on_next=first_subscriber)
    sut.changed.subscribe(on_next=second_seen.append)

    sut.add(1)

    assert first_seen == [(1,), (1, 2)]
    assert second_seen == [(1,), (1, 2)]


# ---------------------------------------------------------------------------
# COL-097 — disposal empties the set and completes Changed
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-097")
def test_COL_097_dispose_empties_the_set_and_completes_changed() -> None:
    """COL-097: disposal emits nothing, completes Changed once, and a later add fails.

    Given a SelectionSet holding key 1 with a Changed subscriber, when Dispose()
    runs twice and key 2 is then added, then Changed completed once and emitted
    nothing after [1], Add returned false, and Items is empty and Count is 0.
    """
    sut: SelectionSet[int] = SelectionSet()
    seen: list[tuple[int, ...]] = []
    completions: list[bool] = []
    sut.changed.subscribe(
        on_next=seen.append,
        on_completed=lambda: completions.append(True),
    )
    sut.add(1)

    sut.dispose()
    sut.dispose()
    added_after_dispose = sut.add(2)

    assert seen == [(1,)]
    assert completions == [True]
    assert added_after_dispose is False
    assert sut.items == ()
    assert sut.count == 0


@pytest.mark.conformance("COL-097")
def test_COL_097_operations_after_dispose_change_nothing() -> None:
    """COL-097: after Dispose, Remove and Toggle return false and nothing changes.

    AddRange, Replace, Retain and Clear do nothing and emit nothing. A Changed
    subscriber made after disposal receives completion only (spec/21 §11).
    """
    sut: SelectionSet[int] = SelectionSet()
    seen: list[tuple[int, ...]] = []
    sut.changed.subscribe(on_next=seen.append)
    sut.add(1)
    sut.dispose()

    late_seen: list[tuple[int, ...]] = []
    late_completions: list[bool] = []
    sut.changed.subscribe(
        on_next=late_seen.append,
        on_completed=lambda: late_completions.append(True),
    )

    removed = sut.remove(1)
    toggled = sut.toggle(3)
    sut.add_range([4, 5])
    sut.replace([6])
    sut.retain(lambda _key: True)
    sut.clear()
    sut.dispose()

    assert [removed, toggled] == [False, False]
    assert seen == [(1,)]
    assert late_seen == []
    assert late_completions == [True]
    assert sut.items == ()
    assert sut.count == 0
