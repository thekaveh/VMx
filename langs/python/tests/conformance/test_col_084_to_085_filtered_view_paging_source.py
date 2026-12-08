"""Conformance tests: COL-084..COL-085 — a filtered view as an observed paging source.

``FilteredCompositeVM`` enumerates as its ``Visible`` sequence and publishes one
collection ``reset`` on ``on_collection_changed`` after each projection recompute
(spec/06 §9, spec/21 §5.5, ADR-0305). ``PagedComposition`` pages that sequence
through the same observed-source path it uses for an ``ObservableList``.
"""

from __future__ import annotations

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.collections.paged_composition import PagedComposition
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


def _child(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def _source(*names: str) -> CompositeVM[ComponentVM]:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("source")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    for name in names:
        vm.add(_child(name))
    return vm


def _record(view: FilteredCompositeVM[ComponentVM]) -> list[str]:
    """Record each notification of *view* in delivery order.

    ``reset`` is the collection-changed stream, ``changed`` is ``on_changed``, and
    the ``*-completed`` labels mark each stream's completion.
    """
    order: list[str] = []
    view.on_collection_changed.subscribe(
        on_next=lambda event: order.append(f"reset:{event.action}"),
        on_completed=lambda: order.append("reset-completed"),
    )
    view.on_changed.subscribe(
        on_next=lambda _: order.append("changed"),
        on_completed=lambda: order.append("changed-completed"),
    )
    return order


# ---------------------------------------------------------------------------
# COL-085 — a pager over a filtered view follows Visible
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-085")
def test_COL_085_pager_over_filtered_view_pages_visible_and_outlives_dispose() -> None:
    """COL-085: the pager pages the view's Visible in view order.

    Given 10 source items, page_size 3 and page index 3, a predicate that leaves 4
    items gives page_count 2, current_page_index 1 and items equal to the last
    visible item. The pager never reads or changes Current: the source composite's
    Current, set before the change, and the view's Current are untouched by paging.
    After the view is disposed, a source add leaves items unchanged.
    """
    src = _source(*(f"n{i}" for i in range(10)))
    view: FilteredCompositeVM[ComponentVM] = FilteredCompositeVM(src, predicate=lambda _: True)
    pager: PagedComposition[ComponentVM] = PagedComposition(view, page_size=3)

    pager.current_page_index = 3
    assert pager.page_count == 4
    assert pager.current_page_index == 3

    src.current = src[0]
    keep = {"n1", "n4", "n6", "n9"}
    view.set_predicate(lambda vm: vm.name in keep)

    assert view.visible_count == 4
    assert pager.page_count == 2
    assert pager.current_page_index == 1
    assert pager.items == [view.visible[-1]]
    assert pager.items[0].name == "n9"
    assert src.current is src[0]

    view_current = view.current
    pager.move_to_previous_page()
    pager.move_to_first_page()
    assert pager.items == list(view.visible[0:3])
    assert src.current is src[0]
    assert view.current is view_current

    pager.move_to_last_page()
    assert pager.items == [view.visible[-1]]
    view.dispose()
    src.add(_child("late"))
    assert pager.page_count == 2
    assert pager.items == [view.visible[-1]]
    assert pager.items[0].name == "n9"

    pager.dispose()


# ---------------------------------------------------------------------------
# COL-084 — a filtered view publishes one Reset after each recompute
# ---------------------------------------------------------------------------


@pytest.mark.conformance("COL-084")
def test_COL_084_view_publishes_one_reset_per_recompute_before_changed() -> None:
    """COL-084: a view publishes one ``reset`` after each recompute, before ``Changed``.

    A predicate change, a source add and a scored ``refresh_scores`` each give
    exactly one ``reset`` before ``changed``. A ``set_current`` to another visible
    item gives no ``reset``. After ``dispose``, ``set_predicate`` publishes nothing
    and both streams have completed.
    """
    scores: dict[str, int | None] = {"alpha": 1, "bee": 2, "ax": 3, "cee": 4}
    src = _source("alpha", "bee", "ax")

    view: FilteredCompositeVM[ComponentVM] = FilteredCompositeVM(
        src, predicate=lambda vm: "a" in vm.name
    )
    order = _record(view)
    received: list[CollectionChangedEvent] = []
    view.on_collection_changed.subscribe(received.append)

    view.set_predicate(lambda _: True)
    assert order == ["reset:reset", "changed"]
    assert received == [CollectionChangedEvent(action="reset")]

    order.clear()
    src.add(_child("cee"))
    assert order == ["reset:reset", "changed"]

    order.clear()
    view.set_current(view.visible[1])
    assert order == ["changed"]

    scored: ScoredFilteredCompositeVM[ComponentVM] = ScoredFilteredCompositeVM(
        src, scorer=lambda vm: scores[vm.name]
    )
    scored_order = _record(scored)
    scores["alpha"] = 9
    scored.refresh_scores()
    assert scored_order == ["reset:reset", "changed"]

    order.clear()
    view.dispose()
    assert sorted(order) == ["changed-completed", "reset-completed"]

    order.clear()
    view.set_predicate(lambda _: False)
    assert order == []
    assert view.visible_count == 4

    scored.dispose()
