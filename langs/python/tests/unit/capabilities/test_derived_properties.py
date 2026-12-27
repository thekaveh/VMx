"""Unit tests: DerivedProperty dispose-path regression guards.

These tests verify idempotence and post-dispose source-mutation safety.
They are not normative conformance IDs — DPROP-011 covers the happy-path
dispose; these add edge-case regression coverage.
"""

from __future__ import annotations

from threading import Event, Thread

from reactivex.subject import BehaviorSubject

from tests.liveness import join_thread, wait_event
from vmx.properties import DerivedProperty, from_one, from_sources


def test_derived_property_dispose_is_idempotent() -> None:
    s1 = BehaviorSubject(1)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x * 2)
    dp.dispose()
    dp.dispose()  # second call must not raise


def test_derived_property_post_dispose_source_mutation_no_emit() -> None:
    s1 = BehaviorSubject(1)
    dp: DerivedProperty[int] = from_sources(s1, transform=lambda x: x * 2)
    emissions: list[int] = []
    dp.value_changed.subscribe(emissions.append)
    s1.on_next(2)
    assert emissions == [4]
    dp.dispose()
    s1.on_next(3)  # post-dispose: subscription torn down, no emit
    assert emissions == [4]


class _HeldValue:
    """A value whose comparison with the current value waits for ``release``."""

    def __init__(self) -> None:
        self.comparing = Event()
        self.release = Event()

    def __eq__(self, other: object) -> bool:
        self.comparing.set()
        assert wait_event(self.release)
        return self is other

    __hash__ = object.__hash__


def test_a_value_that_meets_a_disposal_on_another_thread_is_dropped() -> None:
    source: BehaviorSubject[object] = BehaviorSubject("first")
    prop = from_one(source, lambda value: value)
    changes: list[object] = []
    prop.value_changed.subscribe(changes.append, on_completed=lambda: changes.append("done"))
    later: list[object] = []
    source.subscribe(later.append)
    held = _HeldValue()
    raised: list[Exception] = []

    def emit() -> None:
        try:
            source.on_next(held)
        except Exception as error:
            raised.append(error)

    emitter = Thread(target=emit, daemon=True)
    emitter.start()
    try:
        assert wait_event(held.comparing)
        prop.dispose()
    finally:
        held.release.set()
    join_thread(emitter)

    assert not emitter.is_alive()
    assert raised == []
    assert changes == ["done"]
    assert [value is held for value in later] == [False, True]
