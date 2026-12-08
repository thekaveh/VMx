"""Unit tests: PagedComposition re-pages once per source mutation (ADR-0304).

An ObservableList exposes both the any-change stream and the granular streams.
The pager subscribes to the any-change stream only, so one mutation re-clamps
the page once.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from vmx.collections.observable_list import ObservableList
from vmx.collections.paged_composition import PagedComposition


@pytest.mark.parametrize(
    "mutate",
    [
        lambda source: source.append(9),
        lambda source: source.replace(0, 9),
        lambda source: source.clear(),
        lambda source: source.replace_all([9, 8]),
    ],
    ids=["append", "replace", "clear", "replace_all"],
)
def test_one_source_mutation_re_pages_once(
    mutate: Callable[[ObservableList[int]], None],
) -> None:
    source: ObservableList[int] = ObservableList()
    for i in range(3):
        source.append(i)
    sut: PagedComposition[int] = PagedComposition(source, page_size=2)
    item_refreshes: list[str] = []

    def record(name: str) -> None:
        if name == "items":
            item_refreshes.append(name)

    sut.on_property_changed.subscribe(on_next=record)

    mutate(source)

    assert item_refreshes == ["items"]
    sut.dispose()
