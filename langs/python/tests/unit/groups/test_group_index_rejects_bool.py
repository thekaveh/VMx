"""GroupVM move and remove_at reject a bool index."""

from __future__ import annotations

import pytest

from vmx import ComponentVM, GroupVM, MessageHub, RxDispatcher


def _leaf(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def test_group_move_and_remove_at_reject_bool() -> None:
    a, b = _leaf("a"), _leaf("b")
    group: GroupVM[ComponentVM] = GroupVM.create(
        name="grp",
        children=lambda: [a, b],
        hub=MessageHub(),
        dispatcher=RxDispatcher.immediate(),
    )
    group.construct()
    events: list[object] = []
    group.on_collection_changed.subscribe(events.append)
    with pytest.raises(TypeError):
        group.move(True, 0)
    with pytest.raises(TypeError):
        group.move(0, True)
    with pytest.raises(TypeError):
        group.remove_at(True)
    assert group.snapshot() == (a, b)
    assert events == []
