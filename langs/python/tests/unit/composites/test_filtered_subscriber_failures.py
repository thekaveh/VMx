"""FilteredCompositeVM publication reaches every Reset and Changed subscriber (#2784).

A raising ``Reset`` subscriber does not skip a later ``Reset`` subscriber or
``on_changed``. The first failure still reaches the caller after both steps
(spec/06 §9, spec/03 §3.6).
"""

from __future__ import annotations

import pytest

from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.collections.paged_composition import PagedComposition
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


def _child(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def _source() -> CompositeVM[ComponentVM]:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("source")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    return vm


def _raise_reset(_: CollectionChangedEvent) -> None:
    raise RuntimeError("reset subscriber failed")


def test_refresh_reaches_every_reset_subscriber_and_changed() -> None:
    view: FilteredCompositeVM[ComponentVM] = FilteredCompositeVM(_source())
    resets: list[CollectionChangedEvent] = []
    changes: list[None] = []
    view.on_collection_changed.subscribe(_raise_reset)
    view.on_collection_changed.subscribe(resets.append)
    view.on_changed.subscribe(changes.append)

    with pytest.raises(RuntimeError, match="reset subscriber failed"):
        view.refresh()

    assert len(resets) == 1, "a later Reset subscriber still receives the Reset"
    assert len(changes) == 1, "Changed still fires once"


def test_a_source_add_still_fires_changed() -> None:
    src = _source()
    view: FilteredCompositeVM[ComponentVM] = FilteredCompositeVM(src)
    changes: list[None] = []
    view.on_collection_changed.subscribe(_raise_reset)
    view.on_changed.subscribe(changes.append)

    with pytest.raises(RuntimeError, match="reset subscriber failed"):
        src.add(_child("b"))

    assert len(changes) == 1


def test_a_failing_pager_binding_does_not_skip_the_views_changed() -> None:
    src = _source()
    view: FilteredCompositeVM[ComponentVM] = FilteredCompositeVM(src)
    pager: PagedComposition[ComponentVM] = PagedComposition(view, page_size=2)
    changes: list[None] = []

    def raise_property(_: str) -> None:
        raise RuntimeError("pager binding failed")

    pager.on_property_changed.subscribe(raise_property)
    view.on_changed.subscribe(changes.append)

    with pytest.raises(RuntimeError, match="pager binding failed"):
        src.add(_child("b"))

    assert len(changes) == 1, "the view's Changed still fires once"
