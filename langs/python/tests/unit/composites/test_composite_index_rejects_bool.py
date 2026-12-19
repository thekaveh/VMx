"""CompositeVM move and remove_at reject a bool index."""

from __future__ import annotations

import pytest

from vmx import ComponentVM, CompositeVM, MessageHub, RxDispatcher


def _leaf(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def _composite(*children: ComponentVM) -> CompositeVM[ComponentVM]:
    composite: CompositeVM[ComponentVM] = (
        CompositeVM[ComponentVM]
        .builder()
        .name("parent")
        .children(lambda: list(children))
        .services(MessageHub(), RxDispatcher.immediate())
        .build()
    )
    composite.construct()
    return composite


def test_composite_move_and_remove_at_reject_bool() -> None:
    a, b = _leaf("a"), _leaf("b")
    inner = _composite(a, b)
    events: list[object] = []
    inner.on_collection_changed.subscribe(events.append)
    with pytest.raises(TypeError):
        inner.move(True, 0)
    with pytest.raises(TypeError):
        inner.move(0, True)
    with pytest.raises(TypeError):
        inner.remove_at(True)
    with pytest.raises(TypeError):
        del inner[False]
    assert inner.snapshot() == (a, b)
    assert events == []
