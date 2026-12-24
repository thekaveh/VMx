"""Edge cases of ChoiceState that no conformance ID covers (spec/14 §5, ADR-0449)."""

from __future__ import annotations

import math
from collections.abc import Callable

import pytest

from vmx import ChoiceState


def test_a_failure_of_enabled_reaches_the_caller_and_changes_nothing() -> None:
    def fail(_value: str) -> bool:
        raise RuntimeError("enabled")

    choice = ChoiceState("ab", enabled=fail)
    seen: list[str] = []
    choice.current_changed.subscribe(seen.append)

    with pytest.raises(RuntimeError, match="enabled"):
        choice.select("b")
    assert choice.select_command.can_execute("b") is False
    assert choice.current == "a"
    assert seen == []


def test_enabled_can_select_or_dispose() -> None:
    reactions: list[Callable[[], None]] = []

    def enabled(_value: str) -> bool:
        if reactions:
            reactions.pop()()
        return True

    choice = ChoiceState("abc", enabled=enabled)
    seen: list[str] = []
    choice.current_changed.subscribe(seen.append)

    reactions.append(lambda: choice.select("b"))
    choice.select("b")
    assert seen == ["b"]

    reactions.append(choice.dispose)
    choice.select("c")
    assert choice.current == "b"


def test_a_subscriber_can_dispose_the_helper_during_a_delivery() -> None:
    choice = ChoiceState("abc")
    log: list[str] = []

    def follow(value: str) -> None:
        log.append(value)
        choice.select("c")
        choice.dispose()

    choice.current_changed.subscribe(follow, on_completed=lambda: log.append("completed"))
    choice.select("b")
    assert log == ["b", "completed"]
    assert choice.current == "c"


def test_disposal_runs_every_step_and_raises_the_first_failure() -> None:
    choice = ChoiceState("ab")

    def fail(message: str) -> None:
        raise RuntimeError(message)

    choice.select_command.can_execute_changed.subscribe(lambda _value: fail("command"))
    completed: list[bool] = []
    choice.current_changed.subscribe(on_completed=lambda: fail("stream"))
    choice.current_changed.subscribe(on_completed=lambda: completed.append(True))

    with pytest.raises(RuntimeError, match="command"):
        choice.dispose()
    assert completed == [True]


def test_values_compare_as_in_compares_them() -> None:
    choice = ChoiceState([1.0, math.nan, 2.0])
    assert choice.can_select(math.nan) is True
    assert choice.can_select(float("nan")) is False
    # Current is the value of the list, not the equal value that the caller passed.
    choice.select(2)
    assert repr(choice.current) == "2.0"
