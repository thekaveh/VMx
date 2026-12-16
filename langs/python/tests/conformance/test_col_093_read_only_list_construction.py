"""Conformance tests: COL-093 — a consumer wraps its own list in a read-only facade.

``ReadOnlyObservableList(source)`` is public. A consumer builds one over an
``ObservableList`` it owns, and the facade reads through to that list and
forwards its granular streams. Per spec/21-collections.md §3.7 and ADR-0313 (#1861).
"""

from __future__ import annotations

import pytest

from vmx.collections import ObservableList, ReadOnlyObservableList


@pytest.mark.conformance("COL-093")
def test_COL_093_consumer_wraps_its_own_list() -> None:
    lst: ObservableList[str] = ObservableList()
    lst.append("a")

    view = ReadOnlyObservableList(lst)
    seen: list[tuple[str, int]] = []
    view.on_item_added.subscribe(seen.append)

    lst.append("b")

    assert seen == [("b", 1)]
    assert view.count == 2
    assert list(view) == ["a", "b"]
