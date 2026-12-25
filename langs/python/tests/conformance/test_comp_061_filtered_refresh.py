"""Conformance tests: COMP-061 — public refresh of filtered composite views."""

from __future__ import annotations

import contextlib

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM, FilteredCursorPolicy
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


@pytest.mark.conformance("COMP-061")
def test_COMP_061_refresh_reruns_predicate_over_external_state() -> None:
    # The predicate reads a term outside the source, so no source mutation occurs.
    term = {"value": "a"}
    src = source("alpha", "beta")
    alpha, beta = src[0], src[1]
    sut = FilteredCompositeVM(src, predicate=lambda vm: term["value"] in vm.name)
    assert list(sut.visible) == [alpha, beta]
    sut.current = alpha

    changes: list[None] = []
    resets: list[CollectionChangedEvent] = []
    sut.on_changed.subscribe(lambda _: changes.append(None))
    sut.on_collection_changed.subscribe(resets.append)

    term["value"] = "be"
    assert list(sut.visible) == [alpha, beta]  # stale until refresh
    assert changes == []

    sut.refresh()
    assert list(sut.visible) == [beta]
    assert sut.current is beta  # the default snap policy moves Current to the first visible
    assert len(changes) == 1
    assert len(resets) == 1


@pytest.mark.conformance("COMP-061")
@pytest.mark.parametrize(
    ("policy", "selected", "expected"),
    [
        (FilteredCursorPolicy.SNAP_TO_FIRST, "alpha", "beta"),
        (FilteredCursorPolicy.CLEAR, "alpha", None),
        (FilteredCursorPolicy.CLEAR, "beta", "beta"),
        (FilteredCursorPolicy.PRESERVE_IF_VISIBLE, "alpha", None),
        (FilteredCursorPolicy.PRESERVE_IF_VISIBLE, "beta", "beta"),
    ],
)
def test_COMP_061_refresh_reconciles_current_by_cursor_policy(
    policy: FilteredCursorPolicy, selected: str, expected: str | None
) -> None:
    term = {"value": "a"}
    src = source("alpha", "beta")
    with (
        pytest.warns(DeprecationWarning)
        if policy is FilteredCursorPolicy.PRESERVE_IF_VISIBLE
        else contextlib.nullcontext()
    ):
        sut = FilteredCompositeVM(
            src,
            predicate=lambda vm: term["value"] in vm.name,
            cursor_policy=policy,
        )
    sut.current = next(vm for vm in src if vm.name == selected)

    term["value"] = "be"
    sut.refresh()

    assert [vm.name for vm in sut.visible] == ["beta"]
    current = sut.current
    assert (current.name if current is not None else None) == expected


@pytest.mark.conformance("COMP-061")
def test_COMP_061_refresh_after_dispose_changes_nothing() -> None:
    term = {"value": "a"}
    src = source("alpha", "beta")
    sut = FilteredCompositeVM(src, predicate=lambda vm: term["value"] in vm.name)
    changes: list[None] = []
    resets: list[CollectionChangedEvent] = []
    sut.on_changed.subscribe(lambda _: changes.append(None))
    sut.on_collection_changed.subscribe(resets.append)
    sut.dispose()

    term["value"] = "be"
    sut.refresh()

    assert [vm.name for vm in sut.visible] == ["alpha", "beta"]
    assert changes == []
    assert resets == []


@pytest.mark.conformance("COMP-061")
def test_COMP_061_throwing_predicate_on_refresh_leaves_visible_and_current_unchanged() -> None:
    fail = {"value": False}

    def predicate(_vm: ComponentVM) -> bool:
        if fail["value"]:
            raise RuntimeError("boom")
        return True

    src = source("alpha", "beta")
    beta = src[1]
    sut = FilteredCompositeVM(src, predicate=predicate)
    sut.current = beta
    before = list(sut.visible)
    changes: list[None] = []
    sut.on_changed.subscribe(lambda _: changes.append(None))

    fail["value"] = True
    with pytest.raises(RuntimeError, match="boom"):
        sut.refresh()

    assert list(sut.visible) == before
    assert sut.current is beta
    assert changes == []

    fail["value"] = False
    sut.refresh()  # the same predicate runs again once it stops failing
    assert list(sut.visible) == before


@pytest.mark.conformance("COMP-061")
def test_COMP_061_refresh_on_scored_view_reruns_the_scorer() -> None:
    weights = {"alpha": 1, "bee": 2}
    src = source("alpha", "bee")
    sut = ScoredFilteredCompositeVM(src, scorer=lambda vm: weights[vm.name])
    assert [vm.name for vm in sut.visible] == ["bee", "alpha"]

    weights["alpha"] = 3
    sut.refresh()

    assert [vm.name for vm in sut.visible] == ["alpha", "bee"]
