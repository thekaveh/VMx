"""Conformance tests: COMP-067..COMP-069 — the keyed reconcile of a composite.

Adds, in-place updates, moves and removals with one Reset; ``current`` and the
removed children; duplicate keys, failures and refused calls (spec/06 §4.5,
ADR-0451).
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from vmx import (
    ComponentVM,
    CompositeVM,
    ConstructionStatus,
    MessageHub,
    RxDispatcher,
    reconcile,
)

Item = tuple[str, int]


class _Row(ComponentVM):
    """A child with a key and a value, which records the end of its life."""

    def __init__(self, item: Item, scene: _Scene) -> None:
        super().__init__(name=item[0], hint="", hub=scene.hub, dispatcher=scene.dispatcher)
        self.key: str = item[0]
        self.value: int = item[1]
        self.fails_construct = False
        self.fails_destruct = False
        self._scene = scene

    def _on_construct(self) -> None:
        super()._on_construct()
        if self.fails_construct:
            raise RuntimeError(f"construct {self.key} failed")

    def _on_destruct(self) -> None:
        super()._on_destruct()
        self._scene.log.append(f"destruct {self.key}")
        if self.fails_destruct:
            raise RuntimeError(f"destruct {self.key} failed")

    def _on_dispose(self) -> None:
        super()._on_dispose()
        self._scene.log.append(f"dispose {self.key}")


class _Scene:
    """A Constructed composite with the children a, b and c, and a log of what happens."""

    def __init__(self) -> None:
        self.hub: MessageHub[Any] = MessageHub()
        self.dispatcher = RxDispatcher.immediate()
        self.log: list[str] = []
        self.a, self.b, self.c = (_Row((key, 0), self) for key in "abc")
        self.composite: CompositeVM[_Row] = (
            CompositeVM[_Row]
            .builder()
            .name("palette")
            .services(self.hub, self.dispatcher)
            .children(lambda: [self.a, self.b, self.c])
            .auto_construct_on_add(True)
            .build()
        )
        self.composite.construct()
        self.composite.on_collection_changed.subscribe(
            lambda event: self.log.append(f"local {event.action}")
        )
        self.hub.messages.subscribe(self._on_message)

    def _on_message(self, message: Any) -> None:
        if message.sender_object is not self.composite:
            return
        name = getattr(message, "action", None) or getattr(message, "property_name", None)
        self.log.append(f"hub {name}")

    def create(self, item: Item) -> _Row:
        self.log.append(f"create {item[0]}")
        return _Row(item, self)

    def update(self, row: _Row, item: Item) -> None:
        self.log.append(f"update {row.key}")
        row.value = item[1]

    def reconcile(
        self,
        items: list[Item],
        *,
        child_key: Callable[[_Row], str] = lambda row: row.key,
        create: Callable[[Item], _Row] | None = None,
        update: Callable[[_Row, Item], None] | None = None,
    ) -> list[str]:
        """Reconcile, and return what the call logged, also when it raises."""
        self.log.clear()
        reconcile(
            self.composite,
            items,
            item_key=lambda item: item[0],
            child_key=child_key,
            create=create or self.create,
            update=update or self.update,
        )
        return list(self.log)

    @property
    def keys(self) -> list[str]:
        return [row.key for row in self.composite]


_RESET = ["local reset", "hub reset"]


def _items(keys: str, value: int = 1) -> list[Item]:
    return [(key, value) for key in keys]


@pytest.mark.conformance("COMP-067")
def test_COMP_067_adds_updates_moves_and_removes_with_one_reset() -> None:
    scene = _Scene()

    log = scene.reconcile(_items("cbd"))

    assert log == [
        *("update c", "update b", "create d"),
        *_RESET,
        *("destruct a", "dispose a"),
    ]
    c, b, d = scene.composite
    assert c is scene.c
    assert b is scene.b
    assert (c.value, b.value, d.key) == (1, 1, "d")
    assert all(row.status is ConstructionStatus.CONSTRUCTED for row in (c, b, d))
    assert scene.a.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("COMP-067")
def test_COMP_067_publishes_nothing_when_members_and_order_stay() -> None:
    scene = _Scene()

    assert scene.reconcile(_items("abc", 2)) == ["update a", "update b", "update c"]

    assert [row.value for row in scene.composite] == [2, 2, 2]
    assert list(scene.composite) == [scene.a, scene.b, scene.c]


@pytest.mark.conformance("COMP-067")
def test_COMP_067_a_new_order_keeps_every_child() -> None:
    scene = _Scene()

    log = scene.reconcile(_items("acb"))

    assert log == ["update a", "update c", "update b", *_RESET]
    assert list(scene.composite) == [scene.a, scene.c, scene.b]


@pytest.mark.conformance("COMP-067")
def test_COMP_067_an_empty_snapshot_removes_every_child_once() -> None:
    scene = _Scene()

    log = scene.reconcile([])

    ended = [f"{step} {key}" for key in "abc" for step in ("destruct", "dispose")]
    assert log == [*_RESET, *ended]
    assert scene.reconcile([]) == []


@pytest.mark.conformance("COMP-068")
def test_COMP_068_current_survives_a_move_and_clears_with_its_child() -> None:
    scene = _Scene()
    scene.composite.current = scene.b

    assert scene.reconcile(_items("cba")) == ["update c", "update b", "update a", *_RESET]
    assert scene.composite.current is scene.b
    assert scene.b.is_current

    assert scene.reconcile(_items("ca")) == [
        *("hub current", "update c", "update a"),
        *_RESET,
        *("destruct b", "dispose b"),
    ]
    assert scene.composite.current is None


@pytest.mark.conformance("COMP-068")
def test_COMP_068_every_removed_child_is_disposed_and_the_first_failure_raises() -> None:
    scene = _Scene()
    scene.a.destruct()
    scene.b.fails_destruct = True

    with pytest.raises(RuntimeError, match="destruct b failed"):
        scene.reconcile([])

    assert scene.log == [*_RESET, "dispose a", "destruct b", "dispose b", "destruct c", "dispose c"]
    assert scene.keys == []


@pytest.mark.conformance("COMP-068")
def test_COMP_068_a_removed_child_with_an_owner_again_is_not_disposed() -> None:
    scene = _Scene()

    log = scene.reconcile(_items("bz"), create=lambda _item: scene.a)

    assert log == ["update b", *_RESET, "destruct c", "dispose c"]
    assert list(scene.composite) == [scene.b, scene.a]
    assert scene.a.status is ConstructionStatus.CONSTRUCTED


@pytest.mark.conformance("COMP-069")
def test_COMP_069_duplicate_keys_change_nothing() -> None:
    scene = _Scene()

    with pytest.raises(ValueError):
        scene.reconcile(_items("xx"))
    assert scene.log == []
    with pytest.raises(ValueError):
        scene.reconcile(_items("x"), child_key=lambda _row: "same")

    assert scene.log == []
    assert scene.keys == ["a", "b", "c"]


@pytest.mark.conformance("COMP-069")
def test_COMP_069_a_failing_create_keeps_the_changes_so_far() -> None:
    scene = _Scene()

    def create(item: Item) -> _Row:
        if item[0] == "y":
            raise RuntimeError("create y failed")
        return scene.create(item)

    with pytest.raises(RuntimeError, match="create y failed"):
        scene.reconcile(_items("bxyc"), create=create)

    assert scene.log == ["update b", "create x", *_RESET, "destruct a", "dispose a"]
    assert scene.keys == ["b", "x", "c"]


@pytest.mark.conformance("COMP-069")
def test_COMP_069_a_refused_child_stays_with_the_caller() -> None:
    scene = _Scene()
    broken = _Row(("x", 1), scene)
    broken.fails_construct = True

    with pytest.raises(RuntimeError, match="construct x failed"):
        scene.reconcile(_items("abx"), create=lambda _item: broken)

    assert scene.log == ["update a", "update b", *_RESET, "destruct c", "dispose c"]
    assert scene.keys == ["a", "b"]
    assert broken.status is ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("COMP-069")
def test_COMP_069_a_nested_reconcile_is_refused_before_any_change() -> None:
    scene = _Scene()
    nested: list[str] = []

    def nested_key(row: _Row) -> str:
        nested.append(row.key)
        return row.key

    def update(_row: _Row, _item: Item) -> None:
        with pytest.raises(RuntimeError):
            reconcile(
                scene.composite,
                _items("z"),
                item_key=lambda item: item[0],
                child_key=nested_key,
                create=scene.create,
            )

    assert scene.reconcile(_items("abc"), update=update) == []
    assert nested == []
    assert scene.keys == ["a", "b", "c"]


@pytest.mark.conformance("COMP-069")
def test_COMP_069_a_change_from_a_callback_stops_the_call() -> None:
    scene = _Scene()

    with pytest.raises(RuntimeError):
        scene.reconcile(
            _items("abc"), update=lambda _row, _item: scene.composite.add(scene.create(("z", 0)))
        )

    assert scene.log == ["create z", *_RESET]
    assert scene.keys == ["a", "b", "c", "z"]


@pytest.mark.conformance("COMP-069")
def test_COMP_069_a_disposed_composite_is_refused_and_runs_no_callback() -> None:
    scene = _Scene()
    scene.composite.dispose()

    def child_key(row: _Row) -> str:
        scene.log.append(f"key {row.key}")
        return row.key

    with pytest.raises(RuntimeError):
        scene.reconcile(_items("abc"), child_key=child_key)

    assert scene.log == []
