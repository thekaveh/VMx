"""Conformance tests: COMP-058.

Spec: spec/06-composite-vm.md §6, ADR-0224, ADR-0286.

COMP-058 — A refused CompositeVMOf projection disposes its unowned candidates
"""

from __future__ import annotations

import pytest

from vmx.components.base import ComponentVMBase
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder, CompositeVMOfBuilder
from vmx.composites.composite_vm import CompositeVM, CompositeVMOf
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

HUB: MessageHub = MessageHub()
DISPATCHER = RxDispatcher.immediate()


def _leaf(name: str) -> ComponentVM:
    return ComponentVMBuilder().name(name).services(HUB, DISPATCHER).build()


@pytest.mark.conformance("COMP-058")
def test_COMP_058_refused_projection_disposes_the_unowned_candidates() -> None:
    fresh = _leaf("fresh")
    borrowed = _leaf("borrowed")
    owner: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("owner")
        .services(HUB, DISPATCHER)
        .children(lambda: [borrowed])
        .build()
    )
    owner.construct()
    children = {"fresh": fresh, "borrowed": borrowed}
    projection: CompositeVMOf[str, ComponentVM] = (
        CompositeVMOfBuilder[str, ComponentVM]()
        .name("projection")
        .services(HUB, DISPATCHER)
        .children_models(lambda: ["fresh", "borrowed", "fresh"])
        .child_model_to_child_view_model(lambda model: children[model])
        .build()
    )

    with pytest.raises(ValueError, match="duplicate child identity"):
        projection.construct()

    assert fresh.status is ConstructionStatus.DISPOSED
    assert borrowed.status is ConstructionStatus.CONSTRUCTED
    assert borrowed._parent is not None
    assert borrowed._parent.owner is owner
    assert owner.snapshot() == (borrowed,)
    assert len(projection) == 0


@pytest.mark.conformance("COMP-058")
def test_COMP_058_parent_cycle_refusal_disposes_the_fresh_candidate() -> None:
    # The cycle is found inside the membership transaction, before any child hook.
    fresh = _leaf("fresh")
    children: dict[str, ComponentVMBase] = {"fresh": fresh}
    projection: CompositeVMOf[str, ComponentVMBase] = (
        CompositeVMOfBuilder[str, ComponentVMBase]()
        .name("projection")
        .services(HUB, DISPATCHER)
        .children_models(lambda: ["fresh", "self"])
        .child_model_to_child_view_model(lambda model: children[model])
        .build()
    )
    children["self"] = projection

    with pytest.raises(ValueError, match="parent cycle"):
        projection.construct()

    assert fresh.status is ConstructionStatus.DISPOSED
    assert len(projection) == 0


@pytest.mark.conformance("COMP-058")
def test_COMP_058_failed_projected_child_construct_disposes_nothing_and_stays_retryable() -> None:
    fail = {"on": True}

    def boom() -> None:
        if fail["on"]:
            raise RuntimeError("boom")

    first = _leaf("first")
    second = (
        ComponentVMBuilder().name("second").services(HUB, DISPATCHER).on_construct(boom).build()
    )
    children = {"first": first, "second": second}
    projection: CompositeVMOf[str, ComponentVM] = (
        CompositeVMOfBuilder[str, ComponentVM]()
        .name("projection")
        .services(HUB, DISPATCHER)
        .children_models(lambda: ["first", "second"])
        .child_model_to_child_view_model(lambda model: children[model])
        .build()
    )

    with pytest.raises(RuntimeError, match="boom"):
        projection.construct()

    assert first.status is ConstructionStatus.DESTRUCTED
    assert second.status is ConstructionStatus.DESTRUCTED
    assert len(projection) == 0

    fail["on"] = False
    projection.construct()

    assert first.status is ConstructionStatus.CONSTRUCTED
    assert second.status is ConstructionStatus.CONSTRUCTED
    assert len(projection) == 2
