"""Conformance tests: CHOICE-001..CHOICE-005 — ChoiceState, one value among N.

Construction, effective selections, option rows, the select command and
disposal (spec/14 §5, ADR-0449).
"""

from __future__ import annotations

import logging
from collections.abc import Callable

import pytest

from vmx import ChoiceOption, ChoiceState


def _rows_with(choice: ChoiceState[str], flag: str) -> list[str]:
    """The values of the rows for which *flag* is true."""
    return [row.value for row in choice.options if getattr(row, flag)]


# ---------------------------------------------------------------------------
# CHOICE-001 — construction
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CHOICE-001")
def test_CHOICE_001_starts_at_the_first_or_the_initial_value() -> None:
    first = ChoiceState(["a", "b", "c"])
    second = ChoiceState(["a", "b", "c"], initial="b", enabled=lambda value: value != "b")

    assert first.current == "a"
    assert second.current == "b"
    assert first.values == second.values == ("a", "b", "c")


@pytest.mark.conformance("CHOICE-001")
def test_CHOICE_001_keeps_its_values_when_the_caller_changes_the_list() -> None:
    values = ["a", "b", "c"]
    choice = ChoiceState(values)

    values.append("d")
    values[0] = "z"

    assert choice.values == ("a", "b", "c")
    assert choice.current == "a"


@pytest.mark.conformance("CHOICE-001")
@pytest.mark.parametrize(
    "create",
    [
        lambda: ChoiceState[str]([]),
        lambda: ChoiceState(["a", "b", "a"]),
        lambda: ChoiceState(["a", "b", "c"], initial="z"),
        # None is an ordinary value: it is not the same as no initial value.
        lambda: ChoiceState[str | None](["a"], initial=None),
    ],
)
def test_CHOICE_001_invalid_construction_fails(create: Callable[[], object]) -> None:
    with pytest.raises(ValueError):
        create()


# ---------------------------------------------------------------------------
# CHOICE-002 — effective selections
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CHOICE-002")
def test_CHOICE_002_emits_once_per_effective_selection_in_order() -> None:
    choice = ChoiceState(["a", "b", "c", "d"], enabled=lambda value: value != "d")
    first: list[str] = []
    second: list[str] = []
    current_inside: list[str] = []

    def follow(value: str) -> None:
        first.append(value)
        if value == "c":
            choice.select("a")
            # The state changes at once; only the delivery waits.
            current_inside.append(choice.current)

    choice.current_changed.subscribe(follow)
    choice.current_changed.subscribe(second.append)

    assert (first, second) == ([], [])
    assert [choice.can_select(value) for value in "abcdz"] == [True, True, True, False, False]

    for value in "bbzd":
        choice.select(value)
    assert choice.current == "b"
    assert (first, second) == (["b"], ["b"])

    choice.select("c")
    assert (first, second) == (["b", "c", "a"], ["b", "c", "a"])
    assert current_inside == ["a"]
    assert choice.current == "a"


# ---------------------------------------------------------------------------
# CHOICE-003 — option rows
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CHOICE-003")
def test_CHOICE_003_rows_describe_the_values_around_the_current_one() -> None:
    disabled = {"c"}
    choice = ChoiceState(
        ["a", "b", "c"],
        initial="b",
        label=str.upper,
        enabled=lambda value: value not in disabled,
    )

    assert [(row.value, row.label) for row in choice.options] == [
        ("a", "A"),
        ("b", "B"),
        ("c", "C"),
    ]
    assert _rows_with(choice, "is_current") == ["b"]
    assert _rows_with(choice, "is_enabled") == ["a", "b"]
    assert _rows_with(choice, "is_before_current") == ["a"]
    assert _rows_with(choice, "is_after_current") == ["c"]

    choice.select("a")
    assert _rows_with(choice, "is_current") == ["a"]
    assert _rows_with(choice, "is_before_current") == []
    assert _rows_with(choice, "is_after_current") == ["b"]

    disabled.clear()
    choice.select("c")
    assert _rows_with(choice, "is_current") == ["c"]
    assert _rows_with(choice, "is_before_current") == ["b"]
    assert _rows_with(choice, "is_after_current") == []

    disabled.add("c")
    assert choice.current == "c"
    # A row has value equality.
    assert choice.options[2] == ChoiceOption(
        value="c",
        label="C",
        is_current=True,
        is_enabled=False,
        is_before_current=False,
        is_after_current=False,
    )


@pytest.mark.conformance("CHOICE-003")
def test_CHOICE_003_the_default_label_of_a_string_is_that_string() -> None:
    assert [row.label for row in ChoiceState(["a", "b", "c"]).options] == ["a", "b", "c"]


# ---------------------------------------------------------------------------
# CHOICE-004 — the select command
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CHOICE-004")
def test_CHOICE_004_the_select_command_selects_its_parameter(
    caplog: pytest.LogCaptureFixture,
) -> None:
    choice = ChoiceState(["a", "b", "c"], enabled=lambda value: value != "c")

    def fail(_value: str) -> None:
        raise RuntimeError("consumer fails")

    choice.current_changed.subscribe(fail)
    command = choice.select_command
    raised: list[None] = []
    command.can_execute_changed.subscribe(raised.append)

    assert [command.can_execute(value) for value in "abcz"] == [True, True, False, False]
    assert [choice.can_select(value) for value in "abcz"] == [True, True, False, False]

    for value in "cza":
        command.execute(value)
    assert choice.current == "a"
    assert len(raised) == 0

    with caplog.at_level(logging.ERROR, logger="vmx.capabilities.choice_state"):
        command.execute("b")
        assert choice.current == "b"
        assert len(raised) == 1

        choice.select("a")
        assert choice.current == "a"
        assert len(raised) == 2

    failures = [r for r in caplog.records if r.name == "vmx.capabilities.choice_state"]
    assert [getattr(r, "vmx_channel", None) for r in failures] == [
        "ChoiceState.current_changed",
        "ChoiceState.current_changed",
    ]
    assert choice.select_command is command


# ---------------------------------------------------------------------------
# CHOICE-005 — disposal
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CHOICE-005")
def test_CHOICE_005_disposal_completes_the_stream_once_and_makes_the_helper_inert() -> None:
    choice = ChoiceState(["a", "b", "c"], initial="b")
    command = choice.select_command
    log: list[str] = []
    choice.current_changed.subscribe(log.append, on_completed=lambda: log.append("completed"))

    choice.dispose()
    choice.dispose()
    choice.select("c")
    command.execute("c")

    assert log == ["completed"]
    assert choice.current == "b"
    assert choice.values == ("a", "b", "c")
    assert choice.can_select("c") is False
    assert command.can_execute("c") is False
    assert _rows_with(choice, "is_enabled") == []

    late: list[str] = []
    choice.current_changed.subscribe(late.append, on_completed=lambda: late.append("completed"))
    assert late == ["completed"]


@pytest.mark.conformance("CHOICE-005")
def test_CHOICE_005_a_command_first_read_after_disposal_is_inert() -> None:
    choice = ChoiceState(["a", "b", "c"])
    choice.dispose()

    command = choice.select_command
    command.execute("b")

    assert command.can_execute("b") is False
    assert choice.current == "a"
    assert choice.select_command is command
