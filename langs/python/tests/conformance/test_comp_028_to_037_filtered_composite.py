"""Conformance tests: COMP-028..037 — filtered and scored composite views."""

from __future__ import annotations

import pytest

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


@pytest.mark.conformance("COMP-028")
def test_COMP_028_filtered_visible_projection() -> None:
    src = source("alpha", "bee", "beta", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    # "bee" is excluded; source order of the accepted children is preserved.
    assert [vm.name for vm in sut.visible] == ["alpha", "beta", "gamma"]
    assert [id(vm) for vm in sut.visible] == [id(src[0]), id(src[2]), id(src[3])]


@pytest.mark.conformance("COMP-029")
def test_COMP_029_visible_count() -> None:
    sut = FilteredCompositeVM(source("alpha", "bee"), predicate=lambda vm: "a" in vm.name)
    assert sut.visible_count == 1


@pytest.mark.conformance("COMP-030")
def test_COMP_030_current_maps_to_visible_domain() -> None:
    src = source("bee", "alpha", "cee", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    # Non-first visible item whose visible index (1) differs from its source index (3).
    sut.current = sut.visible[1]
    assert sut.current is src[3]
    sut.current = sut.visible[0]
    assert sut.current is src[1]


@pytest.mark.conformance("COMP-031")
def test_COMP_031_predicate_change_recomputes_projection() -> None:
    sut = FilteredCompositeVM(source("alpha", "bee"), predicate=lambda vm: "a" in vm.name)
    sut.set_predicate(lambda vm: "e" in vm.name)
    assert [vm.name for vm in sut.visible] == ["bee"]


@pytest.mark.conformance("COMP-032")
def test_COMP_032_source_mutation_reconciles_projection() -> None:
    src = source("alpha")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "z" in vm.name)
    src.add(child("zulu"))
    assert [vm.name for vm in sut.visible] == ["zulu"]


@pytest.mark.conformance("COMP-033")
def test_COMP_033_cursor_policies() -> None:
    src = source("alpha", "bee")
    snap = FilteredCompositeVM(src, predicate=lambda vm: True)
    snap.current = src[1]
    snap.set_predicate(lambda vm: True)
    assert snap.current is src[1]
    snap.set_predicate(lambda vm: vm.name == "alpha")
    assert snap.current is src[0]

    clear = FilteredCompositeVM(
        src,
        predicate=lambda vm: True,
        cursor_policy=FilteredCursorPolicy.CLEAR,
    )
    clear.current = src[1]
    clear.set_predicate(lambda vm: True)
    assert clear.current is src[1]
    clear.set_predicate(lambda vm: vm.name == "alpha")
    assert clear.current is None

    with pytest.warns(DeprecationWarning, match="use FilteredCursorPolicy.CLEAR"):
        preserve = FilteredCompositeVM(
            src,
            predicate=lambda vm: True,
            cursor_policy=FilteredCursorPolicy.PRESERVE_IF_VISIBLE,
        )
    preserve.current = src[1]
    preserve.set_predicate(lambda vm: True)
    assert preserve.current is src[1]
    preserve.set_predicate(lambda vm: vm.name == "alpha")
    assert preserve.current is None

    snap.set_predicate(lambda vm: True)
    snap.current = None
    snap.set_predicate(lambda vm: True)
    assert snap.current is src[0]


@pytest.mark.conformance("COMP-034")
def test_COMP_034_visible_navigation_clamps() -> None:
    src = source("alpha", "bee", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    sut.current = sut.visible[0]
    sut.move_to_next_visible()
    assert sut.current is sut.visible[1]
    # Clamps at the upper bound.
    sut.move_to_next_visible()
    assert sut.current is sut.visible[1]
    sut.move_to_previous_visible()
    assert sut.current is sut.visible[0]
    # Clamps at the lower bound.
    sut.move_to_previous_visible()
    assert sut.current is sut.visible[0]


@pytest.mark.conformance("COMP-035")
def test_COMP_035_dispose_stops_source_subscription() -> None:
    src = source("alpha")
    sut = FilteredCompositeVM(src, predicate=lambda vm: True)
    sut.dispose()
    src.add(child("bee"))
    assert [vm.name for vm in sut.visible] == ["alpha"]


@pytest.mark.conformance("COMP-036")
def test_COMP_036_scored_filter_sorts_by_score_with_stable_ties() -> None:
    # Distinct scores exercise descending order; "alpha"/"ab" tie (source order
    # kept); "bee" scores None and is excluded.
    scores: dict[str, int | None] = {"alpha": 1, "bee": None, "ax": 3, "ab": 1, "az": 2}
    src = source("alpha", "bee", "ax", "ab", "az")
    sut = ScoredFilteredCompositeVM(src, scorer=lambda vm: scores[vm.name])
    assert [vm.name for vm in sut.visible] == ["ax", "az", "alpha", "ab"]


@pytest.mark.conformance("COMP-037")
def test_COMP_037_scored_filter_recomputes_order_when_scores_change() -> None:
    weights = {"alpha": 1, "bee": 2}
    src = source("alpha", "bee")
    sut = ScoredFilteredCompositeVM(src, scorer=lambda vm: weights[vm.name])
    assert [vm.name for vm in sut.visible] == ["bee", "alpha"]
    weights["alpha"] = 3
    sut.refresh_scores()
    assert [vm.name for vm in sut.visible] == ["alpha", "bee"]


@pytest.mark.conformance("COMP-062")
def test_COMP_062_visible_move_without_current_starts_at_first() -> None:
    src = source("alpha", "bee", "gamma")
    clear = FilteredCompositeVM(
        src,
        predicate=lambda vm: True,
        cursor_policy=FilteredCursorPolicy.CLEAR,
    )
    assert clear.current is None
    clear.move_to_next_visible()
    assert clear.current is src[0]

    fresh = FilteredCompositeVM(src, predicate=lambda vm: True)
    fresh.move_to_previous_visible()
    assert fresh.current is src[0]

    # On an empty projection every move leaves Current null.
    empty = FilteredCompositeVM(source("alpha"), predicate=lambda _vm: False)
    empty.move_to_next_visible()
    assert empty.current is None
    empty.move_to_previous_visible()
    assert empty.current is None
    empty.move_to_first_visible()
    assert empty.current is None
    empty.move_to_last_visible()
    assert empty.current is None


@pytest.mark.conformance("COMP-063")
def test_COMP_063_first_and_last_visible_moves() -> None:
    src = source("alpha", "bee", "amy", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    # Visible order: alpha, amy, gamma.
    sut.current = sut.visible[1]
    sut.move_to_last_visible()
    assert sut.current is src[3]
    sut.move_to_first_visible()
    assert sut.current is src[0]
    sut.move_to_first_visible()
    assert sut.current is src[0]

    # First and last follow the comparer order of Visible.
    ordered = FilteredCompositeVM(
        src,
        predicate=lambda vm: "a" in vm.name,
        key=lambda vm: vm.name,
        reverse=True,
    )
    ordered.move_to_first_visible()
    assert ordered.current is src[3]
    ordered.move_to_last_visible()
    assert ordered.current is src[0]


@pytest.mark.conformance("COMP-064")
def test_COMP_064_wrap_at_the_ends() -> None:
    src = source("alpha", "bee", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    assert sut.wrap is False

    # Without Wrap, both ends clamp.
    sut.move_to_last_visible()
    sut.move_to_next_visible()
    assert sut.current is sut.visible[1]
    sut.move_to_first_visible()
    sut.move_to_previous_visible()
    assert sut.current is sut.visible[0]

    # With Wrap, next on the last selects the first and previous on the first selects the last.
    sut.wrap = True
    sut.move_to_last_visible()
    sut.move_to_next_visible()
    assert sut.current is sut.visible[0]
    sut.move_to_previous_visible()
    assert sut.current is sut.visible[-1]

    # With one visible item that is current, Wrap changes nothing.
    single = FilteredCompositeVM(source("alpha", "bee"), predicate=lambda vm: "a" in vm.name)
    single.wrap = True
    single.move_to_first_visible()
    single.move_to_next_visible()
    assert single.current is single.visible[0]
    single.move_to_previous_visible()
    assert single.current is single.visible[0]


@pytest.mark.conformance("COMP-065")
def test_COMP_065_move_fires_changed_once_per_effective_change() -> None:
    src = source("alpha", "bee", "gamma")
    sut = FilteredCompositeVM(src, predicate=lambda vm: "a" in vm.name)
    sut.move_to_first_visible()
    fired: list[None] = []
    sut.on_changed.subscribe(lambda _: fired.append(None))

    sut.move_to_next_visible()  # alpha -> gamma
    assert len(fired) == 1
    sut.move_to_next_visible()  # last item, no Wrap: no change
    assert len(fired) == 1
    sut.move_to_first_visible()  # gamma -> alpha
    assert len(fired) == 2
    sut.move_to_first_visible()  # already first: no change
    assert len(fired) == 2
    sut.wrap = True  # setting Wrap never fires Changed
    assert len(fired) == 2


def test_throwing_predicate_leaves_the_previous_projection_in_place() -> None:
    src = source("alpha", "beta")
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True)
    beta = sut.visible[1]
    sut.set_current(beta)

    def boom(_vm: ComponentVM) -> bool:
        raise RuntimeError("boom")

    with pytest.raises(RuntimeError):
        sut.set_predicate(boom)

    assert [vm.name for vm in sut.visible] == ["alpha", "beta"]
    assert sut.current is beta
    src.add(child("gamma"))  # the previous predicate still runs
    assert [vm.name for vm in sut.visible] == ["alpha", "beta", "gamma"]


def test_raising_observer_keeps_the_new_predicate() -> None:
    src = source("alpha", "beta")
    sut = FilteredCompositeVM(src, predicate=lambda _vm: True)

    raised: list[bool] = []

    def boom_once(_: None) -> None:
        if not raised:
            raised.append(True)
            raise RuntimeError("observer")

    sut.on_changed.subscribe(boom_once)
    with pytest.raises(RuntimeError):
        sut.set_predicate(lambda vm: vm.name == "alpha")

    assert [vm.name for vm in sut.visible] == ["alpha"]
    src.add(child("gamma"))  # the new predicate runs, not the previous one
    assert [vm.name for vm in sut.visible] == ["alpha"]
