"""Conformance tests: DPROP-001..021 — derived properties.

Per spec/15-derived-properties.md, ADR-0011, ADR-0191 and ADR-0450.
"""

from __future__ import annotations

import logging
import operator
from dataclasses import dataclass
from functools import reduce
from typing import Any

import pytest
import reactivex as rx
from reactivex.subject import BehaviorSubject, Subject

from tests.conformance.fixtures.loader import load
from vmx.properties import (
    DerivedProperty,
    from_five,
    from_four,
    from_many,
    from_one,
    from_sources,
    from_three,
    from_two,
)

TRANSFORMS: dict[str, Any] = {
    "sum": lambda *xs: reduce(operator.add, xs, 0),
    "concat": lambda *xs: "".join(str(x) for x in xs),
}


# ---------------------------------------------------------------------------
# DPROP-001 — Single-source derived value computes on construction
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-001")
def test_DPROP_001_single_source_initial_value() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(10)
    dp = from_sources(s1, transform=lambda x: x * 2)
    assert dp.value == 20
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-002 — Source change triggers recompute
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-002")
def test_DPROP_002_source_change_triggers_recompute() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(10)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x * 2)
    s1.on_next(5)
    assert dp.value == 10
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-003 — Two-source derived value
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-003")
def test_DPROP_003_two_source_derived() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(3)
    s2: BehaviorSubject[int] = BehaviorSubject(4)
    dp: DerivedProperty[int] = from_sources(s1, s2, transform=lambda a, b: a + b)
    assert dp.value == 7
    s2.on_next(6)
    assert dp.value == 9
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-004 — Five-source derived value (spec minimum)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-004")
def test_DPROP_004_five_source_derived() -> None:
    subjects = [BehaviorSubject(i + 1) for i in range(5)]
    dp: DerivedProperty[int] = from_sources(
        *subjects, transform=lambda *xs: reduce(operator.add, xs, 0)
    )
    assert dp.value == 15
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-005 — Mutation of any source recomputes
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-005")
def test_DPROP_005_mutation_of_any_source_recomputes() -> None:
    subjects = [BehaviorSubject(i + 1) for i in range(5)]
    dp: DerivedProperty[int] = from_sources(
        *subjects, transform=lambda *xs: reduce(operator.add, xs, 0)
    )
    subjects[2].on_next(30)
    assert dp.value == 1 + 2 + 30 + 4 + 5
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-006 — Default-built derived property is read-only
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-006")
def test_DPROP_006_default_is_read_only() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x)
    for v in (0, 1, 42, -7):
        assert dp.can_set(v) is False
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-007 — Validator + write-back enables SetValue
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-007")
def test_DPROP_007_validator_plus_write_back() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(0)
    recorder: list[int] = []
    dp: DerivedProperty[int] = from_sources(
        s1,
        transform=lambda x: x,
        can_set=lambda v: v > 0,
        set_action=recorder.append,
    )
    dp.set_value(5)
    assert recorder == [5]
    with pytest.raises(ValueError):
        dp.set_value(-1)
    assert recorder == [5]
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-008 — Write-back action receives the value
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-008")
def test_DPROP_008_write_back_action_receives_value() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(0)
    recorder: list[int] = []
    dp: DerivedProperty[int] = from_sources(
        s1,
        transform=lambda x: x,
        can_set=lambda _v: True,
        set_action=recorder.append,
    )
    dp.set_value(7)
    assert recorder == [7]
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-009 — ValueChanged emits on recompute
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-009")
def test_DPROP_009_value_changed_emits_on_recompute() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x)
    observed: list[int] = []
    dp.value_changed.subscribe(on_next=observed.append)
    s1.on_next(2)
    s1.on_next(3)
    assert observed == [2, 3]
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-014 — Value raises until every source has emitted; the first value is silent
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-014")
def test_DPROP_014_no_value_until_every_source_emits() -> None:
    s1: Subject[int] = Subject()
    s2: Subject[int] = Subject()
    dp: DerivedProperty[int] = from_sources(s1, s2, transform=lambda a, b: a + b)
    observed: list[int] = []
    dp.value_changed.subscribe(on_next=observed.append)
    s1.on_next(1)
    with pytest.raises(RuntimeError):
        _ = dp.value
    s2.on_next(2)
    assert dp.value == 3
    assert observed == []
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-010 — ValueChanged does not emit if transform output unchanged
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-010")
def test_DPROP_010_distinct_until_changed() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(5)
    s2: BehaviorSubject[int] = BehaviorSubject(5)
    dp: DerivedProperty[int] = from_sources(s1, s2, transform=lambda a, b: a + b)
    observed: list[int] = []
    dp.value_changed.subscribe(on_next=observed.append)
    s1.on_next(3)  # 3+5 = 8 (different from 10) → emit
    s2.on_next(7)  # 3+7 = 10 (different from 8) → emit
    assert observed == [8, 10]
    s1.on_next(3)  # 3+7 still = 10 → no emit
    assert observed == [8, 10]
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-011 — Dispose ends subscriptions; ValueChanged completes
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-011")
def test_DPROP_011_dispose_completes_value_changed() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x)
    observed: list[int] = []
    completed = False

    def _on_completed() -> None:
        nonlocal completed
        completed = True

    dp.value_changed.subscribe(on_next=observed.append, on_completed=_on_completed)
    s1.on_next(2)
    assert observed == [2]
    dp.dispose()
    assert completed is True
    s1.on_next(3)
    assert dp.value == 2  # not updated after dispose


# ---------------------------------------------------------------------------
# DPROP-012 — Fixture-driven scenarios
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-012")
def test_DPROP_012_fixture_scenarios() -> None:
    fixture = load("derived-properties.json")
    assert fixture["scenarios"], "the fixture must contain at least one scenario"
    for scenario in fixture["scenarios"]:
        transform = TRANSFORMS[scenario["transform"]]
        initial = scenario["sources_initial"]
        subjects = [BehaviorSubject(v) for v in initial]
        dp: DerivedProperty[Any] = from_sources(*subjects, transform=transform)
        emissions: list[Any] = []
        dp.value_changed.subscribe(on_next=emissions.append)
        actuals: list[Any] = [dp.value]
        for src_idx, new_val in scenario["mutations"]:
            subjects[src_idx].on_next(new_val)
            actuals.append(dp.value)
        assert actuals == scenario["expected_values"], (
            f"scenario {scenario['name']!r}: got {actuals}, expected {scenario['expected_values']}"
        )
        assert emissions == scenario["expected_emissions"], (
            f"scenario {scenario['name']!r}: emitted {emissions}, "
            f"expected {scenario['expected_emissions']}"
        )
        dp.dispose()


# ---------------------------------------------------------------------------
# Typed-arity factories (parity with C# / TS) — ADR-0035 §2 DP2
# ---------------------------------------------------------------------------


def test_from_one_typed_arity() -> None:
    """``from_one`` accepts a single ``Observable[T1]`` and a ``(T1) -> TValue``
    transform. Type checker can verify the transform argument is exactly ``T1``.
    """
    s1: BehaviorSubject[int] = BehaviorSubject(3)
    dp: DerivedProperty[int] = from_one(s1, lambda x: x * 10)
    assert dp.value == 30
    s1.on_next(4)
    assert dp.value == 40
    dp.dispose()


def test_from_two_typed_arity() -> None:
    """``from_two`` types the transform as ``(T1, T2) -> TValue``."""
    s1: BehaviorSubject[int] = BehaviorSubject(2)
    s2: BehaviorSubject[str] = BehaviorSubject("x")
    dp: DerivedProperty[str] = from_two(s1, s2, lambda i, s: s * i)
    assert dp.value == "xx"
    s1.on_next(3)
    assert dp.value == "xxx"
    s2.on_next("y")
    assert dp.value == "yyy"
    dp.dispose()


def test_from_three_typed_arity() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    s2: BehaviorSubject[int] = BehaviorSubject(2)
    s3: BehaviorSubject[int] = BehaviorSubject(3)
    dp: DerivedProperty[int] = from_three(s1, s2, s3, lambda a, b, c: a + b + c)
    assert dp.value == 6
    s2.on_next(20)
    assert dp.value == 24
    dp.dispose()


def test_from_four_typed_arity() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    s2: BehaviorSubject[int] = BehaviorSubject(2)
    s3: BehaviorSubject[int] = BehaviorSubject(3)
    s4: BehaviorSubject[int] = BehaviorSubject(4)
    dp: DerivedProperty[int] = from_four(s1, s2, s3, s4, lambda a, b, c, d: a + b + c + d)
    assert dp.value == 10
    s4.on_next(40)
    assert dp.value == 46
    dp.dispose()


def test_from_five_typed_arity() -> None:
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    s2: BehaviorSubject[int] = BehaviorSubject(2)
    s3: BehaviorSubject[int] = BehaviorSubject(3)
    s4: BehaviorSubject[int] = BehaviorSubject(4)
    s5: BehaviorSubject[int] = BehaviorSubject(5)
    dp: DerivedProperty[int] = from_five(
        s1, s2, s3, s4, s5, lambda a, b, c, d, e: a * b * c * d * e
    )
    assert dp.value == 120  # 1*2*3*4*5
    s1.on_next(2)
    assert dp.value == 240
    dp.dispose()


def test_from_many_is_a_deprecated_alias_of_from_sources() -> None:
    """``from_many`` warns with ``DeprecationWarning`` and returns a ``from_sources`` result."""
    s1: BehaviorSubject[int] = BehaviorSubject(1)
    s2: BehaviorSubject[int] = BehaviorSubject(2)
    with pytest.warns(DeprecationWarning, match="use from_sources"):
        dp: DerivedProperty[int] = from_many(s1, s2, transform=lambda a, b: a + b)
    assert dp.value == 3
    dp.dispose()


def test_typed_arity_factories_support_can_set_and_set_action() -> None:
    """Typed-arity factories accept the same ``can_set`` / ``set_action`` kwargs
    as ``from_sources``."""
    s1: BehaviorSubject[int] = BehaviorSubject(5)
    written: list[int] = []
    dp: DerivedProperty[int] = from_one(
        s1,
        lambda x: x * 2,
        can_set=lambda v: v > 0,
        set_action=written.append,
    )
    assert dp.value == 10
    assert dp.can_set(42) is True
    dp.set_value(42)
    assert written == [42]
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-013 — A failing ValueChanged subscriber stops neither the property nor
# the other subscribers (spec/15 §4.1, spec/03 §3.6, ADR-0191)
# ---------------------------------------------------------------------------


class ValueChangedSubscriberError(Exception):
    """Raised by the failing ``value_changed`` subscriber."""


@pytest.mark.conformance("DPROP-013")
@pytest.mark.parametrize("arity", ["one", "two"])
def test_DPROP_013_failing_value_changed_subscriber_is_isolated(
    arity: str, caplog: pytest.LogCaptureFixture
) -> None:
    source: BehaviorSubject[int] = BehaviorSubject(0)
    dp: DerivedProperty[int]
    if arity == "one":
        dp = from_one(source, lambda x: x * 10)
    else:
        other: BehaviorSubject[int] = BehaviorSubject(0)
        dp = from_two(source, other, lambda x, y: x * 10 + y)
    a_seen: list[int] = []
    b_seen: list[int] = []

    def failing(value: int) -> None:
        a_seen.append(value)
        raise ValueChangedSubscriberError

    dp.value_changed.subscribe(failing)
    dp.value_changed.subscribe(b_seen.append)

    with caplog.at_level(logging.ERROR):
        source.on_next(1)
        source.on_next(2)

    assert dp.value == 20
    assert a_seen == [10, 20]
    assert b_seen == [10, 20]
    logged = [r for r in caplog.records if r.exc_info is not None]
    assert len(logged) == 2
    assert all(
        r.exc_info is not None and isinstance(r.exc_info[1], ValueChangedSubscriberError)
        for r in logged
    )
    dp.dispose()


# ---------------------------------------------------------------------------
# DPROP-015 — A failing transform stops one recompute, and the property recovers
# (spec/15 §4.2, spec/03 §3.6 rule 4, ADR-0358)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-015")
def test_DPROP_015_failing_transform_stops_one_recompute_and_recovers(
    caplog: pytest.LogCaptureFixture,
) -> None:
    source: Subject[int] = Subject()

    def transform(value: int) -> int:
        if value == 2:
            raise ValueError("bad input")
        return value * 10

    dp = from_one(source, transform)
    changes: list[int] = []
    dp.value_changed.subscribe(changes.append)

    with caplog.at_level(logging.ERROR):
        source.on_next(1)
        source.on_next(2)
    assert dp.value == 10
    assert changes == []
    assert any(r.exc_info is not None for r in caplog.records)

    source.on_next(3)
    assert dp.value == 30
    assert changes == [30]


@pytest.mark.conformance("DPROP-015")
def test_DPROP_015_failing_first_computation_leaves_no_value_until_a_later_one_succeeds(
    caplog: pytest.LogCaptureFixture,
) -> None:
    first: BehaviorSubject[int] = BehaviorSubject(2)
    second: BehaviorSubject[int] = BehaviorSubject(0)

    def transform(head: int, tail: int) -> int:
        if head == 2:
            raise ValueError("bad input")
        return head * 10 + tail

    with caplog.at_level(logging.ERROR):
        dp = from_two(first, second, transform)
    with pytest.raises(RuntimeError):
        _ = dp.value

    changes: list[int] = []
    dp.value_changed.subscribe(changes.append)
    first.on_next(1)
    assert dp.value == 10
    assert changes == []


# ---------------------------------------------------------------------------
# DPROP-016 — A failing or completing source keeps the last value
# (spec/15 §4.2, spec/03 §3.6 rule 4, ADR-0358)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-016")
def test_DPROP_016_failing_source_keeps_the_last_value_and_stays_reported(
    caplog: pytest.LogCaptureFixture,
) -> None:
    source: Subject[int] = Subject()
    dp = from_one(source, lambda v: v * 10)
    completed: list[bool] = []
    dp.value_changed.subscribe(on_completed=lambda: completed.append(True))
    source.on_next(1)

    with caplog.at_level(logging.ERROR):
        source.on_error(RuntimeError("source failed"))
    assert dp.value == 10
    assert completed == []
    assert any(r.exc_info is not None for r in caplog.records)

    dp.dispose()
    assert completed == [True]


@pytest.mark.conformance("DPROP-016")
def test_DPROP_016_completing_source_keeps_the_last_value_until_dispose() -> None:
    source: Subject[int] = Subject()
    dp = from_one(source, lambda v: v * 10)
    completed: list[bool] = []
    dp.value_changed.subscribe(on_completed=lambda: completed.append(True))
    source.on_next(1)

    source.on_completed()
    assert dp.value == 10
    assert completed == []

    dp.dispose()
    assert completed == [True]


# ---------------------------------------------------------------------------
# DPROP-017 — Equality follows the flavor's comparison (spec/15 §6, ADR-0358)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("DPROP-017")
def test_DPROP_017_nan_republishes_and_negative_zero_equals_zero() -> None:
    source: Subject[float] = Subject()
    dp = from_one(source, lambda v: v)
    changes: list[float] = []
    dp.value_changed.subscribe(changes.append)

    for value in (1.0, float("nan"), float("nan"), 0.0, -0.0):
        source.on_next(value)

    assert [repr(v) for v in changes] == ["nan", "nan", "0.0"]


@pytest.mark.conformance("DPROP-017")
def test_DPROP_017_value_equal_new_instance_is_not_republished() -> None:
    @dataclass(frozen=True)
    class Point:
        x: int

    source: Subject[Point] = Subject()
    dp = from_one(source, lambda v: v)
    changes: list[Point] = []
    dp.value_changed.subscribe(changes.append)

    source.on_next(Point(1))
    source.on_next(Point(1))

    assert changes == []


# ---------------------------------------------------------------------------
# DPROP-018..020 — The values stream (spec/15 §4.3, ADR-0450)
# ---------------------------------------------------------------------------


def _record(stream: rx.Observable[int]) -> list[int | str]:
    """Record each value and the completion that *stream* delivers, in order."""
    seen: list[int | str] = []
    stream.subscribe(on_next=seen.append, on_completed=lambda: seen.append("done"))
    return seen


@pytest.mark.conformance("DPROP-018")
def test_DPROP_018_values_replays_the_current_value_then_delivers_each_later_value(
    caplog: pytest.LogCaptureFixture,
) -> None:
    source: Subject[int] = Subject()
    dp = from_one(source, lambda v: v)
    a: list[int] = []
    log: list[tuple[str, int, int]] = []

    def failing(value: int) -> None:
        a.append(value)
        log.append(("A", value, dp.value))
        raise RuntimeError("subscriber A failed")

    dp.values.subscribe(failing)
    dp.value_changed.subscribe(lambda v: log.append(("C", v, dp.value)))

    with caplog.at_level(logging.ERROR):
        source.on_next(1)
        source.on_next(1)
        b = _record(dp.values)
        assert b == [1]
        dp.values.subscribe(lambda v: log.append(("B", v, dp.value)))
        source.on_next(2)

    assert a == [1, 2]
    assert b == [1, 2]
    assert log == [("A", 1, 1), ("B", 1, 1), ("C", 2, 2), ("A", 2, 2), ("B", 2, 2)]
    assert [getattr(r, "vmx_channel", None) for r in caplog.records] == [
        "DerivedProperty.values",
        "DerivedProperty.values",
    ]


@pytest.mark.conformance("DPROP-019")
def test_DPROP_019_values_completes_at_disposal_and_adds_no_source_subscription() -> None:
    source: BehaviorSubject[int] = BehaviorSubject(7)
    subscriptions: list[bool] = []

    def counted(_scheduler: object) -> rx.Observable[int]:
        subscriptions.append(True)
        return source

    dp = from_one(rx.defer(counted), lambda v: v)
    a = _record(dp.values)
    b = _record(dp.values)

    source.on_completed()
    assert a == [7]
    assert b == [7]
    assert _record(dp.values) == [7]

    dp.dispose()
    dp.dispose()
    assert a == [7, "done"]
    assert b == [7, "done"]
    assert _record(dp.values) == ["done"]
    assert len(subscriptions) == 1


@pytest.mark.conformance("DPROP-019")
def test_DPROP_019_a_subscriber_that_disposes_ends_every_subscriber_after_the_same_value() -> None:
    source: BehaviorSubject[int] = BehaviorSubject(1)
    dp = from_one(source, lambda v: v)
    a: list[int | str] = []

    def dispose_at_two(value: int) -> None:
        a.append(value)
        if value == 2:
            dp.dispose()

    dp.values.subscribe(dispose_at_two, on_completed=lambda: a.append("done"))
    b = _record(dp.values)

    source.on_next(2)
    assert a == [1, 2, "done"]
    assert b == [1, 2, "done"]


@pytest.mark.conformance("DPROP-020")
def test_DPROP_020_values_keeps_the_stored_order_when_a_subscriber_changes_a_source() -> None:
    source: BehaviorSubject[int] = BehaviorSubject(1)
    dp = from_one(source, lambda v: v)
    a: list[int] = []
    c: list[int] = []
    added: dict[str, list[int | str]] = {}

    def on_a(value: int) -> None:
        # A records a value at the end of its callback, so a nested delivery would come first.
        if value == 2:
            source.on_next(3)
        if value == 6:
            added["A"] = _record(dp.values)
        a.append(value)

    def on_c(value: int) -> None:
        c.append(value)
        if value == 4:
            source.on_next(5)
        if value == 6:
            added["C"] = _record(dp.values)

    dp.values.subscribe(on_a)
    b = _record(dp.values)
    dp.value_changed.subscribe(on_c)

    source.on_next(2)
    assert a == [1, 2, 3]
    assert b == [1, 2, 3]
    assert c == [2, 3]

    source.on_next(4)
    assert a[3:] == [4, 5]
    assert b[3:] == [4, 5]

    source.on_next(6)
    assert added == {"A": [6], "C": [6]}

    late: list[int] = []

    def on_late(value: int) -> None:
        late.append(value)
        if value == 6:
            source.on_next(7)

    dp.values.subscribe(on_late)
    assert late == [6, 7]
    assert a[5:] == [6, 7]
    assert b[5:] == [6, 7]


@pytest.mark.conformance("DPROP-021")
def test_DPROP_021_value_changed_delivers_the_values_in_order_to_every_subscriber() -> None:
    source: BehaviorSubject[int] = BehaviorSubject(1)
    dp = from_one(source, lambda v: v)
    first: list[int] = []
    second: list[int] = []

    def on_first(value: int) -> None:
        first.append(value)
        if value == 2:
            source.on_next(3)

    dp.value_changed.subscribe(on_first)
    dp.value_changed.subscribe(second.append)

    source.on_next(2)

    assert first == [2, 3]
    assert second == [2, 3]
    assert dp.value == 3


@pytest.mark.conformance("DPROP-021")
def test_DPROP_021_disposal_inside_a_delivery_drops_the_waiting_change() -> None:
    source: BehaviorSubject[int] = BehaviorSubject(1)
    dp = from_one(source, lambda v: v)
    second: list[int] = []
    completions: list[bool] = []

    def on_first(value: int) -> None:
        if value == 2:
            source.on_next(3)
            dp.dispose()

    dp.value_changed.subscribe(on_first)
    dp.value_changed.subscribe(second.append, on_completed=lambda: completions.append(True))

    source.on_next(2)

    # Disposal completes the stream at once, so the current value does not reach the
    # later subscriber, and the waiting change 3 is dropped (ADR-0474 §2).
    assert 3 not in second
    assert completions == [True]
