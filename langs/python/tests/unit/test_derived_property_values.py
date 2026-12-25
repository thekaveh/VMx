"""The edges of ``DerivedProperty.values`` beside DPROP-018..020 (spec/15 §4.3, ADR-0450)."""

from __future__ import annotations

import gc
import logging
import sys
import threading
import weakref

import pytest
from reactivex import Observable
from reactivex import operators as ops
from reactivex.subject import Subject

from tests.liveness import HANG_GUARD
from vmx.properties import DerivedProperty, from_one


def _property() -> tuple[Subject[int], DerivedProperty[int]]:
    source: Subject[int] = Subject()
    return source, from_one(source, lambda value: value)


def _record(stream: Observable[int]) -> list[int | str]:
    seen: list[int | str] = []
    stream.subscribe(on_next=seen.append, on_completed=lambda: seen.append("done"))
    return seen


def test_every_value_that_a_subscriber_stores_during_its_replay_arrives() -> None:
    source, dp = _property()
    source.on_next(1)
    seen: list[int] = []

    def on_next(value: int) -> None:
        if value == 1:
            for later in (2, 3, 4):
                source.on_next(later)
        seen.append(value)

    dp.values.subscribe(on_next)
    assert seen == [1, 2, 3, 4]


def test_a_failing_subscriber_receives_the_values_that_it_stores() -> None:
    source, dp = _property()
    source.on_next(1)
    seen: list[int] = []

    def on_next(value: int) -> None:
        seen.append(value)
        if value == 1:
            source.on_next(2)
        raise ValueError("subscriber failed")

    dp.values.subscribe(on_next)
    assert seen == [1, 2]


def test_values_seeds_a_derived_property_over_another_one() -> None:
    source, first = _property()
    early = from_one(first.values, lambda value: value + 10)
    source.on_next(1)
    late = from_one(first.values, lambda value: value + 20)

    assert (early.value, late.value) == (11, 21)
    source.on_next(2)
    assert (early.value, late.value) == (12, 22)


def test_a_subscriber_that_left_receives_nothing_more() -> None:
    source, dp = _property()
    source.on_next(1)
    once: list[int] = []
    dp.values.pipe(ops.take(1)).subscribe(once.append)
    seen: list[int] = []
    dp.values.subscribe(lambda value: later.dispose() if value == 2 else None)
    later = dp.values.subscribe(seen.append)

    source.on_next(2)
    source.on_next(3)
    assert once == [1]
    assert seen == [1]


def test_a_subscriber_that_disposes_the_property_during_its_replay_completes() -> None:
    source, dp = _property()
    source.on_next(1)
    seen: list[int | str] = []

    def on_next(value: int) -> None:
        dp.dispose()
        seen.append(value)

    dp.values.subscribe(on_next, on_completed=lambda: seen.append("done"))
    assert seen == [1, "done"]


def test_a_value_changed_subscriber_that_disposes_leaves_the_stored_value_to_values() -> None:
    source, dp = _property()
    source.on_next(1)
    dp.value_changed.subscribe(lambda _: dp.dispose())
    seen = _record(dp.values)

    source.on_next(2)
    assert seen == [1, 2, "done"]


def test_disposal_before_the_first_value_completes_and_value_raises() -> None:
    _, dp = _property()
    seen = _record(dp.values)

    dp.dispose()
    assert seen == ["done"]
    with pytest.raises(RuntimeError, match="no value yet"):
        _ = dp.value


def test_a_failing_source_leaves_values_open(caplog: pytest.LogCaptureFixture) -> None:
    source, dp = _property()
    source.on_next(1)
    seen = _record(dp.values)

    with caplog.at_level(logging.ERROR):
        source.on_error(ValueError("source failed"))
    assert seen == [1]
    assert _record(dp.values) == [1]


def _raise_completion() -> None:
    raise ValueError("completion failed")


def test_dispose_raises_the_first_completion_failure_after_every_subscriber() -> None:
    source, dp = _property()
    source.on_next(1)
    dp.values.subscribe(on_completed=_raise_completion)
    seen = _record(dp.values)

    with pytest.raises(ValueError, match="completion failed"):
        dp.dispose()
    assert seen == [1, "done"]


def test_a_completion_failure_after_a_disposal_in_a_callback_does_not_reach_the_source(
    caplog: pytest.LogCaptureFixture,
) -> None:
    source, dp = _property()
    source.on_next(1)

    def on_next(value: int) -> None:
        if value == 2:
            dp.dispose()

    dp.values.subscribe(on_next, on_completed=_raise_completion)
    seen = _record(dp.values)

    with caplog.at_level(logging.ERROR):
        source.on_next(2)
    assert seen == [1, 2, "done"]
    assert [getattr(r, "vmx_channel", None) for r in caplog.records] == ["DerivedProperty.values"]


def test_a_kept_stream_holds_no_value_of_a_disposed_property() -> None:
    class Payload:
        pass

    def make(dispose: bool) -> tuple[Observable[Payload], weakref.ref[Payload]]:
        source: Subject[Payload] = Subject()
        dp = from_one(source, lambda value: value)
        payload = Payload()
        source.on_next(payload)
        if dispose:
            dp.dispose()
        return dp.values, weakref.ref(payload)

    kept, live = make(dispose=False)
    released, gone = make(dispose=True)
    gc.collect()
    assert live() is not None
    assert gone() is None
    assert kept is not released


def test_a_subscriber_that_left_is_not_kept() -> None:
    _, dp = _property()

    class Sink:
        def on_next(self, value: int) -> None:
            raise NotImplementedError

    def subscribe_and_leave() -> weakref.ref[Sink]:
        sink = Sink()
        dp.values.subscribe(sink.on_next).dispose()
        return weakref.ref(sink)

    left = subscribe_and_leave()
    gc.collect()
    assert left() is None


def test_a_subscription_that_races_a_source_on_another_thread_misses_nothing() -> None:
    source, dp = _property()
    source.on_next(0)
    records: list[list[int | str]] = []
    subscribed = threading.Event()
    last = 0

    def emit() -> None:
        nonlocal last
        while not subscribed.is_set():
            last += 1
            source.on_next(last)

    interval = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    thread = threading.Thread(target=emit)
    try:
        thread.start()
        for _ in range(100):
            records.append(_record(dp.values))
    finally:
        subscribed.set()
        sys.setswitchinterval(interval)
    thread.join(HANG_GUARD)

    assert not thread.is_alive()
    for seen in records:
        first = seen[0]
        assert isinstance(first, int)
        assert seen == list(range(first, last + 1))
