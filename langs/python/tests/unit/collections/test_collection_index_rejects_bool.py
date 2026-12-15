"""Collections reject a bool index in move, remove, replace, insert and setitem."""

from __future__ import annotations

import pytest

from vmx import (
    ComponentVM,
    CompositeVM,
    GroupVM,
    KeyedServicedObservableCollection,
    MessageHub,
    RxDispatcher,
    ServicedObservableCollection,
)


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


def test_serviced_collection_move_remove_replace_reject_bool() -> None:
    sut: ServicedObservableCollection[str] = ServicedObservableCollection()
    sut.extend(["x", "y"])
    events: list[object] = []
    sut.on_collection_changed.subscribe(events.append)
    with pytest.raises(TypeError):
        sut.move(True, 0)
    with pytest.raises(TypeError):
        sut.move(0, True)
    with pytest.raises(TypeError):
        sut.remove_at(True)
    with pytest.raises(TypeError):
        sut.replace(True, "z")
    assert list(sut) == ["x", "y"]
    assert events == []


def test_keyed_collection_move_remove_replace_reject_bool() -> None:
    sut: KeyedServicedObservableCollection[str, str] = KeyedServicedObservableCollection(
        lambda item: item
    )
    sut.extend(["x", "y"])
    events: list[object] = []
    sut.on_collection_changed.subscribe(events.append)
    with pytest.raises(TypeError):
        sut.move(True, 0)
    with pytest.raises(TypeError):
        sut.move(0, True)
    with pytest.raises(TypeError):
        sut.remove_at(True)
    with pytest.raises(TypeError):
        sut.replace(False, "z")
    assert list(sut) == ["x", "y"]
    assert events == []


def test_insert_and_setitem_reject_bool_everywhere() -> None:
    from vmx.collections.observable_list import ObservableList

    composite = _composite(_leaf("a"))
    with pytest.raises(TypeError):
        composite.insert(True, _leaf("x"))
    with pytest.raises(TypeError):
        composite[True] = _leaf("y")
    assert len(composite) == 1

    group: GroupVM[ComponentVM] = GroupVM.create(
        name="grp",
        children=lambda: [_leaf("a")],
        hub=MessageHub(),
        dispatcher=RxDispatcher.immediate(),
    )
    with pytest.raises(TypeError):
        group.insert(True, _leaf("x"))
    with pytest.raises(TypeError):
        group[False] = _leaf("y")

    serviced: ServicedObservableCollection[str] = ServicedObservableCollection()
    serviced.append("a")
    keyed: KeyedServicedObservableCollection[str, str] = KeyedServicedObservableCollection(
        lambda item: item
    )
    keyed.append("a")
    for collection in (serviced, keyed):
        with pytest.raises(TypeError):
            collection.insert(True, "z")
        with pytest.raises(TypeError):
            collection[True] = "z"
        assert list(collection) == ["a"]

    items: ObservableList[int] = ObservableList()
    items.append(1)
    with pytest.raises(TypeError):
        items.insert(True, 2)
    with pytest.raises(TypeError):
        items.remove_at(True)
    with pytest.raises(TypeError):
        items.replace(True, 3)
    assert list(items) == [1]
