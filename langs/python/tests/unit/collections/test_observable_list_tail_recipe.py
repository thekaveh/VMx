"""Executable form of the ObservableList chunk and bounded-tail recipes (#1633).

The blocks between the docs-snippet markers are shown verbatim, dedented, in
docs/content/primitives/builders-collections-tree-utilities.md; `make docs-check`
keeps them equal. No conformance ID: these are recipes over ObservableList,
not a primitive. ADR-0421 records why VMx adds no range append or capacity bound.
"""

from __future__ import annotations

from vmx import ObservableList


# docs-snippet:start observable-list-chunk
def append_chunk(lines: ObservableList[str], chunk: list[str]) -> None:
    with lines.batch_update():  # one Reset, then Count if the length changed
        for line in chunk:
            lines.append(line)


# docs-snippet:end observable-list-chunk


# docs-snippet:start observable-list-tail
def append_tail(lines: ObservableList[str], chunk: list[str], cap: int) -> None:
    if not chunk:
        return  # an empty chunk publishes nothing
    items = [*lines, *chunk]
    lines.replace_all(items[max(len(items) - cap, 0) :])


# docs-snippet:end observable-list-tail


def _record(lines: ObservableList[str]) -> list[str]:
    """Record each item, reset and property notification of the list, in order."""
    events: list[str] = []
    lines.on_item_added.subscribe(lambda _: events.append("added"))
    lines.on_item_removed.subscribe(lambda _: events.append("removed"))
    lines.on_reset.subscribe(lambda _: events.append("reset"))
    lines.on_property_changed.subscribe(events.append)
    return events


def test_append_chunk_publishes_one_reset_and_one_count() -> None:
    lines: ObservableList[str] = ObservableList()
    events = _record(lines)

    append_chunk(lines, ["line 0", "line 1", "line 2"])

    assert list(lines) == ["line 0", "line 1", "line 2"]
    assert events == ["reset", "Count"]


def test_append_tail_keeps_the_last_lines_with_one_reset_per_chunk() -> None:
    lines: ObservableList[str] = ObservableList()
    events = _record(lines)

    for index in range(7):
        events.clear()
        append_tail(lines, [f"line {index}"], cap=5)
        # Count follows the reset only while the length grows to the cap.
        assert events == (["reset", "Count"] if index < 5 else ["reset"])

    assert list(lines) == ["line 2", "line 3", "line 4", "line 5", "line 6"]


def test_append_tail_with_an_empty_chunk_publishes_nothing() -> None:
    lines: ObservableList[str] = ObservableList()
    append_tail(lines, ["line 0", "line 1"], cap=5)
    events = _record(lines)

    append_tail(lines, [], cap=5)

    assert list(lines) == ["line 0", "line 1"]
    assert events == []
