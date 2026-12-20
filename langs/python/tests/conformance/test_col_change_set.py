"""Conformance tests: COL-088..COL-092 — ChangeSet keyed change marks.

Marks of one key coalesce by the table in spec/21 §10.1. ``take()`` returns the
pending changes in the set's order and empties the set (§10.2). ``pending``
emits once per empty-to-non-empty mark (§10.3). A mark made during a flush
belongs to the next take, and disposal clears the set and completes
``pending`` (§10.4). See ADR-0309.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from vmx.collections.change_set import ChangeSet
from vmx.collections.selection_set import SelectionSet

_KINDS = ("added", "changed", "removed")


def _apply(sut: ChangeSet[str], kind: str, key: str) -> None:
    marks: dict[str, Callable[[str], None]] = {
        "added": sut.mark_added,
        "changed": sut.mark_changed,
        "removed": sut.mark_removed,
    }
    marks[kind](key)


# ---------------------------------------------------------------------------
# COL-088 — marks of one key coalesce per key
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-088")
def test_COL_088_marks_coalesce_per_key() -> None:
    """COL-088: the coalescing sequence leaves 6 keys, taken into three lists.

    Given an empty ChangeSet, when keys get a (added, changed), b (added,
    removed), c (removed, added), d (changed, removed), e (removed, changed),
    f (changed, added), then b (added), then Count is 6 and Take() returns
    Added [a, b], Changed [c, f] and Removed [d, e].
    """
    sut: ChangeSet[str] = ChangeSet()
    sut.mark_added("a")
    sut.mark_changed("a")
    sut.mark_added("b")
    sut.mark_removed("b")
    sut.mark_removed("c")
    sut.mark_added("c")
    sut.mark_changed("d")
    sut.mark_removed("d")
    sut.mark_removed("e")
    sut.mark_changed("e")
    sut.mark_changed("f")
    sut.mark_added("f")
    sut.mark_added("b")

    assert sut.count == 6
    diff = sut.take()
    assert diff.added == ("a", "b")
    assert diff.changed == ("c", "f")
    assert diff.removed == ("d", "e")


@pytest.mark.conformance("COL-088")
@pytest.mark.parametrize(
    ("previous", "mark", "landed"),
    [
        # none: each mark becomes its own kind
        (None, "added", "added"),
        (None, "changed", "changed"),
        (None, "removed", "removed"),
        # added: changed stays added, removed leaves the set
        ("added", "added", "added"),
        ("added", "changed", "added"),
        ("added", "removed", None),
        # changed: added stays changed, removed becomes removed
        ("changed", "added", "changed"),
        ("changed", "changed", "changed"),
        ("changed", "removed", "removed"),
        # removed: added becomes changed, changed stays removed
        ("removed", "added", "changed"),
        ("removed", "changed", "removed"),
        ("removed", "removed", "removed"),
    ],
)
def test_COL_088_coalescing_table_matches_spec_21_10_1(
    previous: str | None, mark: str, landed: str | None
) -> None:
    """COL-088: every cell of the spec 21 §10.1 table, one key at a time.

    Given a key with the pending kind ``previous`` (or none), when it gets
    ``mark``, then take() returns it under ``landed``, or nowhere when the
    key leaves the set.
    """
    sut: ChangeSet[str] = ChangeSet()
    if previous is not None:
        _apply(sut, previous, "k")

    _apply(sut, mark, "k")

    diff = sut.take()
    found = [name for name in _KINDS if "k" in getattr(diff, name)]
    assert found == ([landed] if landed is not None else [])


# ---------------------------------------------------------------------------
# COL-089 — take returns the set's order and empties the set
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-089")
def test_COL_089_take_returns_set_order_and_empties_the_set() -> None:
    """COL-089: a key that changes kind keeps its position, and take empties the set.

    Given keys marked changed in the order x, y, z, then x marked removed,
    when take() runs twice, then the first take returns Changed [y, z] and
    Removed [x], IsEmpty is then true, and the second take returns three
    empty lists.
    """
    sut: ChangeSet[str] = ChangeSet()
    sut.mark_changed("x")
    sut.mark_changed("y")
    sut.mark_changed("z")
    sut.mark_removed("x")

    first = sut.take()
    assert first.added == ()
    assert first.changed == ("y", "z")
    assert first.removed == ("x",)
    assert sut.is_empty

    second = sut.take()
    assert (second.added, second.changed, second.removed) == ((), (), ())


# ---------------------------------------------------------------------------
# COL-090 — pending emits once per empty-to-non-empty mark
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-090")
def test_COL_090_pending_emits_once_per_empty_to_non_empty_mark() -> None:
    """COL-090: two emissions across a take, and a late subscriber gets no replay.

    Given a subscriber to pending, when keys 1, 2 and 1 are marked changed,
    then one emission has been seen. A subscriber added after that emission
    receives nothing. Then take() runs and key 3 is marked changed, so the
    first subscriber saw two emissions and the late one saw one.
    """
    sut: ChangeSet[int] = ChangeSet()
    first_seen: list[None] = []
    late_seen: list[None] = []
    sut.pending.subscribe(lambda _: first_seen.append(None))

    sut.mark_changed(1)
    sut.mark_changed(2)
    sut.mark_changed(1)
    assert len(first_seen) == 1

    sut.pending.subscribe(lambda _: late_seen.append(None))
    assert late_seen == []

    sut.take()
    sut.mark_changed(3)
    assert len(first_seen) == 2
    assert len(late_seen) == 1


# ---------------------------------------------------------------------------
# COL-091 — a mark made during a flush belongs to the next take
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-091")
def test_COL_091_mark_during_flush_belongs_to_the_next_take() -> None:
    """COL-091: a mark made by a pending subscriber during its take is not lost.

    Given a pending subscriber that takes and records the result, and on its
    first call marks key b changed, when key a is marked changed, then the
    recorded takes are Changed [a], then Changed [b].
    """
    sut: ChangeSet[str] = ChangeSet()
    takes: list[tuple[str, ...]] = []
    marked_during_flush = False

    def flush(_: None) -> None:
        nonlocal marked_during_flush
        diff = sut.take()
        takes.append(diff.changed)
        if not marked_during_flush:
            marked_during_flush = True
            sut.mark_changed("b")

    sut.pending.subscribe(flush)
    sut.mark_changed("a")

    assert takes == [("a",), ("b",)]
    assert sut.is_empty


# ---------------------------------------------------------------------------
# COL-092 — disposal clears the set and completes pending
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-092")
def test_COL_092_disposal_clears_the_set_and_completes_pending() -> None:
    """COL-092: dispose completes pending once; later marks emit nothing.

    Given a ChangeSet with one pending key and a pending subscriber, when
    dispose() runs twice and a key is then marked, then pending completed
    once and emitted nothing more, Count is 0, and take() returns three empty
    lists.
    """
    sut: ChangeSet[str] = ChangeSet()
    emitted: list[None] = []
    completed: list[bool] = []
    sut.pending.subscribe(
        on_next=lambda _: emitted.append(None),
        on_completed=lambda: completed.append(True),
    )
    sut.mark_changed("a")
    assert len(emitted) == 1

    sut.dispose()
    sut.dispose()
    sut.mark_changed("b")

    assert completed == [True]
    assert len(emitted) == 1
    assert sut.count == 0
    diff = sut.take()
    assert (diff.added, diff.changed, diff.removed) == ((), (), ())


@pytest.mark.conformance("COL-098")
def test_col_098_a_failing_subscriber_does_not_stop_the_others() -> None:
    changes: ChangeSet[int] = ChangeSet()
    a: list[None] = []
    b: list[None] = []

    def fail_first_a(_: None) -> None:
        a.append(None)
        if len(a) == 1:
            raise RuntimeError("A")

    changes.pending.subscribe(fail_first_a)
    changes.pending.subscribe(lambda _: b.append(None))

    with pytest.raises(RuntimeError, match="A"):
        changes.mark_added(1)
    changes.take()
    changes.mark_added(2)

    assert (len(a), len(b)) == (2, 2)

    selection: SelectionSet[int] = SelectionSet()
    c: list[tuple[int, ...]] = []
    d: list[tuple[int, ...]] = []

    def fail_first_c(items: tuple[int, ...]) -> None:
        c.append(items)
        if len(c) == 1:
            raise RuntimeError("C")

    selection.changed.subscribe(fail_first_c)
    selection.changed.subscribe(d.append)

    with pytest.raises(RuntimeError, match="C"):
        selection.add(1)
    selection.add(2)

    assert (len(c), len(d)) == (2, 2)
    changes.dispose()
    selection.dispose()
