"""Conformance tests: COMP-059..060 — comparer ordering of filtered composite views."""

from __future__ import annotations

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


def child(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def source(*names: str) -> CompositeVM[ComponentVM]:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("source")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    for name in names:
        vm.add(child(name))
    return vm


@pytest.mark.conformance("COMP-059")
def test_COMP_059_comparer_orders_visible_with_stable_ties() -> None:
    # Source [b1, a, b2, c]: b1 and b2 compare equal and keep source order.
    src = source("b", "a", "b", "c")
    b1, a, b2, c = src[0], src[1], src[2], src[3]
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True)
    assert list(sut.visible) == [b1, a, b2, c]

    sut.current = a
    changes: list[None] = []
    resets: list[CollectionChangedEvent] = []
    sut.on_changed.subscribe(lambda _: changes.append(None))
    sut.on_collection_changed.subscribe(resets.append)

    sut.set_key(lambda vm: vm.name)
    assert list(sut.visible) == [a, b1, b2, c]
    assert sut.current is a
    assert len(changes) == 1
    assert len(resets) == 1

    sut.set_key(None)
    assert list(sut.visible) == [b1, a, b2, c]
    assert sut.current is a
    assert len(changes) == 2
    assert len(resets) == 2


@pytest.mark.conformance("COMP-059")
def test_COMP_059_reversed_comparer_keeps_source_order_on_ties() -> None:
    src = source("b", "a", "b", "c")
    b1, a, b2, c = src[0], src[1], src[2], src[3]
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True, key=lambda vm: vm.name, reverse=True)
    assert list(sut.visible) == [c, b1, b2, a]


@pytest.mark.conformance("COMP-059")
def test_COMP_059_comparer_set_after_dispose_changes_nothing() -> None:
    src = source("b", "a")
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True)
    changes: list[None] = []
    sut.on_changed.subscribe(lambda _: changes.append(None))
    sut.dispose()

    sut.set_key(lambda vm: vm.name)

    assert changes == []
    assert [vm.name for vm in sut.visible] == ["b", "a"]


@pytest.mark.conformance("COMP-059")
def test_COMP_059_throwing_comparer_leaves_visible_and_current_unchanged() -> None:
    src = source("b", "a", "b", "c")
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True, key=lambda vm: vm.name)
    before = list(sut.visible)
    sut.current = before[1]

    def boom(_vm: ComponentVM) -> str:
        raise RuntimeError("boom")

    with pytest.raises(RuntimeError):
        sut.set_key(boom)

    assert list(sut.visible) == before
    assert sut.current is before[1]
    src.add(child("0"))  # the previous comparer still runs
    assert [vm.name for vm in sut.visible] == ["0", "a", "b", "b", "c"]


@pytest.mark.conformance("COMP-060")
def test_COMP_060_comparer_breaks_score_ties_on_scored_view() -> None:
    # Each child is named after its label; spec maps label to (score, sort name).
    spec = {"p": (1, "d"), "q": (2, "c"), "r": (2, "a"), "s": (1, "b")}
    src = source("p", "q", "r", "s")
    p, q, r, s = src[0], src[1], src[2], src[3]
    sut = ScoredFilteredCompositeVM(src, scorer=lambda vm: spec[vm.name][0])
    assert list(sut.visible) == [q, r, p, s]

    sut.set_key(lambda vm: spec[vm.name][1])
    # Descending score first; the comparer orders items within each score.
    assert list(sut.visible) == [r, q, s, p]

    sut.set_key(None)
    assert list(sut.visible) == [q, r, p, s]
