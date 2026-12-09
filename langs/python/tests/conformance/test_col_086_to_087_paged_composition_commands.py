"""Conformance tests: COL-086..COL-087 — PagedComposition page commands and refresh.

The four page commands are helper-owned RelayCommands whose predicates follow
the page bounds and whose trigger is the pager's own ``current_page_index`` and
``page_count`` notifications (ADR-0308). ``refresh()`` runs the observed-source
handler for a source the pager cannot observe (spec/21 §5.2, ADR-0308).
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from vmx.collections.observable_list import ObservableList
from vmx.collections.paged_composition import PagedComposition

_COMMAND_NAMES = (
    "move_to_first_page_command",
    "move_to_previous_page_command",
    "move_to_next_page_command",
    "move_to_last_page_command",
)


def _ten_items() -> ObservableList[int]:
    source: ObservableList[int] = ObservableList()
    for i in range(10):
        source.append(i)
    return source


# ---------------------------------------------------------------------------
# COL-086 — page commands: predicates, moves, triggers and disposal
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-086")
@pytest.mark.parametrize(
    ("command_name", "index", "expected"),
    [
        ("move_to_first_page_command", 0, False),
        ("move_to_first_page_command", 2, True),
        ("move_to_previous_page_command", 0, False),
        ("move_to_previous_page_command", 2, True),
        ("move_to_next_page_command", 0, True),
        ("move_to_next_page_command", 3, False),
        ("move_to_last_page_command", 0, True),
        ("move_to_last_page_command", 3, False),
    ],
)
def test_COL_086_command_predicate_follows_the_page_bounds(
    command_name: str, index: int, expected: bool
) -> None:
    """COL-086: first and previous need CurrentPageIndex > 0; next and last need it < PageCount - 1.

    Given 10 items at page_size=3 (4 pages), when the index is 0, 2 or 3, then
    each command's can_execute matches its predicate.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    for _ in range(index):
        sut.move_to_next_page()
    assert sut.current_page_index == index

    command = getattr(sut, command_name)
    assert command.can_execute() is expected

    sut.dispose()


@pytest.mark.conformance("COL-086")
@pytest.mark.parametrize(
    ("command_name", "expected_index"),
    [
        ("move_to_first_page_command", 0),
        ("move_to_previous_page_command", 0),
        ("move_to_next_page_command", 2),
        ("move_to_last_page_command", 3),
    ],
)
def test_COL_086_command_runs_its_move_and_raises_can_execute_changed(
    command_name: str, expected_index: int
) -> None:
    """COL-086: each command runs the matching move and raises CanExecuteChanged.

    Given page 1 of 4, when the command executes, then the pager reaches the
    matching page, shows its items and the command raises CanExecuteChanged.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    sut.move_to_next_page()
    command = getattr(sut, command_name)
    fired: list[bool] = []
    subscription = command.can_execute_changed.subscribe(lambda _: fired.append(True))

    command.execute()

    assert sut.current_page_index == expected_index
    assert sut.items == list(range(expected_index * 3, min(expected_index * 3 + 3, 10)))
    assert fired

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_disabled_command_does_not_run_its_move() -> None:
    """COL-086: execute is gated on can_execute, so a disabled command moves nothing.

    Given the first page, when move_to_previous_page_command executes, then the
    index stays 0 and no property change is published.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    notified: list[str] = []
    subscription = sut.on_property_changed.subscribe(notified.append)

    sut.move_to_previous_page_command.execute()

    assert sut.current_page_index == 0
    assert notified == []

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_commands_follow_a_move_and_a_page_size_change() -> None:
    """COL-086: the predicates and CanExecuteChanged follow a move and a PageSize change.

    Given page 1 of 4, when the pager moves to the last page, then next and last
    disable and CanExecuteChanged fires. When PageSize becomes 5 (2 pages), then
    the index stays 1, next and last stay disabled and CanExecuteChanged fires.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    sut.move_to_next_page()
    next_command = sut.move_to_next_page_command
    last_command = sut.move_to_last_page_command
    fired: list[bool] = []
    subscriptions = [
        next_command.can_execute_changed.subscribe(lambda _: fired.append(True)),
        last_command.can_execute_changed.subscribe(lambda _: fired.append(True)),
    ]
    assert next_command.can_execute() is True

    sut.move_to_last_page()
    assert next_command.can_execute() is False
    assert last_command.can_execute() is False
    assert fired

    fired.clear()
    sut.move_to_previous_page()
    assert next_command.can_execute() is True
    assert fired

    fired.clear()
    sut.page_size = 5
    assert sut.current_page_index == 1
    assert next_command.can_execute() is False
    assert fired

    for subscription in subscriptions:
        subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_commands_follow_an_observed_source_change() -> None:
    """COL-086: an observed source shrink re-evaluates the commands.

    Given page 2 of 4 over an ObservableList, when the list shrinks to 6 items
    (2 pages), then the index stays 1, next and last disable, and
    CanExecuteChanged fires.
    """
    source = _ten_items()
    sut: PagedComposition[int] = PagedComposition(source, page_size=3)
    sut.move_to_next_page()
    next_command = sut.move_to_next_page_command
    assert next_command.can_execute() is True
    fired: list[bool] = []
    subscription = next_command.can_execute_changed.subscribe(lambda _: fired.append(True))

    while source.count > 6:
        source.remove_at(source.count - 1)

    assert sut.page_count == 2
    assert sut.current_page_index == 1
    assert next_command.can_execute() is False
    assert fired

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_commands_follow_a_refresh_of_an_unobserved_source() -> None:
    """COL-086: a refresh that clamps the index re-evaluates the commands.

    Given a plain list at page 3 of 4, when the list shrinks to 4 items and the
    pager refreshes, then the index clamps to 1, the previous command enables,
    the next command disables, and CanExecuteChanged fires.
    """
    items: list[int] = list(range(10))
    sut: PagedComposition[int] = PagedComposition(items, page_size=3)
    sut.move_to_last_page()
    previous_command = sut.move_to_previous_page_command
    next_command = sut.move_to_next_page_command
    assert previous_command.can_execute() is True
    assert next_command.can_execute() is False
    fired: list[bool] = []
    subscription = previous_command.can_execute_changed.subscribe(lambda _: fired.append(True))

    del items[4:]
    sut.refresh()

    assert sut.current_page_index == 1
    assert previous_command.can_execute() is True
    assert next_command.can_execute() is False
    assert fired

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_command_is_built_once_and_cached() -> None:
    """COL-086: a command is built on first read and the same instance is returned after.

    Given a pager, when each command is read twice, then both reads return the
    same RelayCommand.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)

    for name in _COMMAND_NAMES:
        first: Any = getattr(sut, name)
        assert getattr(sut, name) is first

    sut.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_dispose_makes_every_built_command_inert() -> None:
    """COL-086: after pager disposal every command is inert and completes its stream.

    Given a pager with all four commands read, when the pager is disposed, then
    each command's can_execute is False, its can_execute_changed completes, and
    executing the next command moves nothing.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    sut.move_to_next_page()
    commands = [getattr(sut, name) for name in _COMMAND_NAMES]
    completed: list[bool] = []
    subscriptions = [
        command.can_execute_changed.subscribe(on_completed=lambda: completed.append(True))
        for command in commands
    ]

    sut.dispose()

    assert [command.can_execute() for command in commands] == [False, False, False, False]
    assert len(completed) == len(commands)
    sut.move_to_next_page_command.execute()
    assert sut.current_page_index == 1

    for subscription in subscriptions:
        subscription.dispose()


@pytest.mark.conformance("COL-086")
def test_COL_086_command_read_after_dispose_is_inert() -> None:
    """COL-086: a command first read after disposal is disposed at once.

    Given a disposed pager, when a command is read and executed, then it is inert
    and changes nothing.
    """
    sut: PagedComposition[int] = PagedComposition(_ten_items(), page_size=3)
    sut.dispose()

    command = sut.move_to_last_page_command

    assert command.can_execute() is False
    command.execute()
    assert sut.current_page_index == 0


# ---------------------------------------------------------------------------
# COL-087 — refresh() re-reads an unobserved source
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-087")
@pytest.mark.parametrize(
    "as_source",
    [
        pytest.param(lambda items: lambda: items, id="factory"),
        pytest.param(lambda items: items, id="plain-list"),
    ],
)
def test_COL_087_refresh_clamps_the_index_and_publishes_after_a_shrink(
    as_source: Callable[[list[int]], Any],
) -> None:
    """COL-087: refresh clamps the index and publishes page_count, current_page_index and items.

    Given an unobserved source (a factory or a plain list) at page 3 of 4, when
    the source shrinks to 4 items and refresh runs, then page_count is 2, the
    index clamps to 1, items is the second page, and the publishes are, in order,
    page_count, current_page_index and items.
    """
    items: list[int] = list(range(10))
    sut: PagedComposition[int] = PagedComposition(as_source(items), page_size=3)
    sut.move_to_last_page()
    notified: list[str] = []
    subscription = sut.on_property_changed.subscribe(notified.append)

    del items[4:]
    sut.refresh()

    assert sut.page_count == 2
    assert sut.current_page_index == 1
    assert sut.items == [3]
    assert notified == ["page_count", "current_page_index", "items"]

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-087")
def test_COL_087_refresh_publishes_page_count_and_items_without_a_clamp() -> None:
    """COL-087: a refresh that does not move the index publishes no current_page_index.

    Given an unobserved source at page 1, when the source grows by one item and
    refresh runs, then page_count and items are published and current_page_index
    is not.
    """
    items: list[int] = list(range(10))
    sut: PagedComposition[int] = PagedComposition(lambda: items, page_size=3)
    notified: list[str] = []
    subscription = sut.on_property_changed.subscribe(notified.append)

    items.append(10)
    sut.refresh()

    assert sut.page_count == 4
    assert sut.current_page_index == 0
    assert notified == ["page_count", "items"]

    subscription.dispose()
    sut.dispose()


@pytest.mark.conformance("COL-087")
def test_COL_087_refresh_of_an_emptied_source_clamps_to_zero() -> None:
    """COL-087: an emptied source sets page_count to 0 and the index to 0.

    Given an unobserved source at page 3 of 3, when the source is emptied and
    refresh runs, then page_count is 0, the index is 0 and items is empty.
    """
    items: list[int] = list(range(7))
    sut: PagedComposition[int] = PagedComposition(lambda: items, page_size=3)
    sut.move_to_last_page()
    assert sut.current_page_index == 2

    items.clear()
    sut.refresh()

    assert sut.page_count == 0
    assert sut.current_page_index == 0
    assert sut.items == []

    sut.dispose()


@pytest.mark.conformance("COL-087")
def test_COL_087_refresh_after_dispose_changes_and_publishes_nothing() -> None:
    """COL-087: after disposal a refresh changes nothing and publishes nothing.

    Given a disposed pager at page 3 of 4, when the source shrinks and refresh
    runs, then the stored index stays 3 and no property change is published.
    """
    items: list[int] = list(range(10))
    sut: PagedComposition[int] = PagedComposition(lambda: items, page_size=3)
    sut.move_to_last_page()
    notified: list[str] = []
    subscription = sut.on_property_changed.subscribe(notified.append)
    sut.dispose()

    del items[4:]
    sut.refresh()

    assert sut.current_page_index == 3
    assert notified == []

    subscription.dispose()
