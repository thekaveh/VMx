"""Unit tests: ExpandableState dispose-path and delivery-order regression guards.

These tests verify idempotence and observable-completion behavior on dispose, and
the delivery order when a disposal or another thread meets a delivery.
They are not normative conformance IDs — EXP-005 and the main expansion tests
cover the happy-paths; these add regression coverage for the internals.
"""

from __future__ import annotations

from threading import Event, Thread

from tests.liveness import join_thread, wait_event
from vmx.capabilities import ExpandableState


def test_expandable_state_dispose_is_idempotent() -> None:
    state = ExpandableState(initially_expanded=True)
    state.dispose()
    state.dispose()  # second call must not raise


def test_expandable_state_dispose_completes_change_observable() -> None:
    state = ExpandableState(initially_expanded=False)
    completed = False

    def on_completed() -> None:
        nonlocal completed
        completed = True

    state.is_expanded_changed.subscribe(on_completed=on_completed)
    state.dispose()
    assert completed is True


def test_expandable_state_dispose_makes_later_mutations_inert() -> None:
    state = ExpandableState(initially_expanded=False)
    state.dispose()

    state.expand()
    state.collapse()
    state.toggle_expansion()

    assert state.is_expanded is False


def test_a_disposal_during_a_delivery_drops_the_waiting_change_and_completes_once() -> None:
    state = ExpandableState()
    first: list[bool] = []
    second: list[bool] = []
    completions: list[str] = []

    def dispose_inside(expanded: bool) -> None:
        first.append(expanded)
        state.collapse()
        state.dispose()

    state.is_expanded_changed.subscribe(
        dispose_inside, on_completed=lambda: completions.append("first")
    )
    state.is_expanded_changed.subscribe(
        second.append, on_completed=lambda: completions.append("second")
    )

    state.expand()
    state.dispose()

    assert first == [True]
    assert False not in second
    assert completions == ["first", "second"]
    assert state.is_expanded is False


def test_a_change_on_another_thread_during_a_delivery_waits_and_is_not_lost() -> None:
    state = ExpandableState()
    delivering = Event()
    release = Event()

    def hold(expanded: bool) -> None:
        if expanded:
            delivering.set()
            assert wait_event(release)

    seen: list[bool] = []
    state.is_expanded_changed.subscribe(hold)
    state.is_expanded_changed.subscribe(seen.append)

    expander = Thread(target=state.expand, daemon=True)
    expander.start()
    try:
        assert wait_event(delivering)
        state.collapse()
        assert state.is_expanded is False
    finally:
        release.set()
    join_thread(expander)

    assert not expander.is_alive()
    assert seen == [True, False]
