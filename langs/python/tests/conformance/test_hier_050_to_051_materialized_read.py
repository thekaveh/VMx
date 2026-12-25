"""HIER-050 and HIER-051 — the materialized check and the materialized-subtree read
(spec/18 §4.1, ADR-0337)."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from vmx.hierarchical import HierarchicalVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


class _Node(HierarchicalVM[str, "_Node"]):
    def __init__(
        self,
        name: str,
        hub: MessageHub[Any],
        factory: Callable[[_Node], list[_Node]] | None = None,
        eager: bool = False,
    ) -> None:
        super().__init__(
            model=name,
            children_factory=factory or (lambda _: []),
            hub=hub,
            dispatcher=RxDispatcher.immediate(),
            name=name,
            eager_children=eager,
        )


def _names(nodes: list[_Node]) -> list[str]:
    return [node.name for node in nodes]


@pytest.mark.conformance("HIER-050")
def test_hier_050_lazy_node_reports_false_until_its_child_cache_is_set() -> None:
    hub: MessageHub[Any] = MessageHub()
    first = _Node("first", hub)
    second = _Node("second", hub)
    count = 0

    def factory(_: _Node) -> list[_Node]:
        nonlocal count
        count += 1
        return [first, second]

    root = _Node("root", hub, factory)

    assert root.is_children_materialized is False
    assert count == 0

    _ = root.children

    assert root.is_children_materialized is True
    assert count == 1

    root.invalidate_children()

    assert root.is_children_materialized is False
    assert count == 1


@pytest.mark.conformance("HIER-050")
def test_hier_050_eager_node_reports_true_after_construct() -> None:
    hub: MessageHub[Any] = MessageHub()
    count = 0

    def factory(_: _Node) -> list[_Node]:
        nonlocal count
        count += 1
        return [_Node("child", hub)]

    root = _Node("root", hub, factory, eager=True)

    assert root.is_children_materialized is False

    root.construct()

    assert root.is_children_materialized is True
    assert count == 1


@pytest.mark.conformance("HIER-050")
def test_hier_050_rejected_hydration_leaves_the_check_false() -> None:
    hub: MessageHub[Any] = MessageHub()
    shared = _Node("shared", hub)
    count = 0

    def factory(_: _Node) -> list[_Node]:
        nonlocal count
        count += 1
        return [shared, shared] if count == 1 else [shared]

    root = _Node("root", hub, factory)

    with pytest.raises(ValueError, match="duplicate"):
        _ = root.children

    assert root.is_children_materialized is False
    assert shared.parent is None
    assert count == 1
    assert list(root.children) == [shared]
    assert count == 2
    assert root.is_children_materialized is True


@pytest.mark.conformance("HIER-051")
def test_hier_051_subtree_read_is_pre_ordered_and_loads_nothing() -> None:
    hub: MessageHub[Any] = MessageHub()
    messages: list[object] = []
    hub.messages.subscribe(messages.append)
    aa = _Node("AA", hub)
    ab = _Node("AB", hub)
    a = _Node("A", hub, lambda _: [aa, ab])
    b_count = 0

    def b_factory(_: _Node) -> list[_Node]:
        nonlocal b_count
        b_count += 1
        return []

    b = _Node("B", hub, b_factory)
    root = _Node("R", hub, lambda _: [a, b])
    _ = root.children
    _ = a.children
    nodes = [root, a, aa, ab, b]
    statuses = [node.status for node in nodes]
    messages.clear()

    subtree = root.materialized_subtree()

    assert _names(subtree) == ["R", "A", "AA", "AB", "B"]
    assert subtree[0] is root
    assert subtree[1] is a
    assert b_count == 0
    assert b.is_children_materialized is False
    assert [node.status for node in nodes] == statuses
    assert messages == []


@pytest.mark.conformance("HIER-051")
def test_hier_051_subtree_drops_invalidated_branch_and_keeps_earlier_snapshots() -> None:
    hub: MessageHub[Any] = MessageHub()
    aa = _Node("AA", hub)
    a = _Node("A", hub, lambda _: [aa])
    b = _Node("B", hub)
    root = _Node("R", hub, lambda _: [a, b])
    _ = root.children
    _ = a.children

    before = root.materialized_subtree()
    assert _names(before) == ["R", "A", "AA", "B"]

    a.invalidate_children()
    assert _names(root.materialized_subtree()) == ["R", "A", "B"]

    root.remove_child(b)
    assert _names(before) == ["R", "A", "AA", "B"]
    assert _names(root.materialized_subtree()) == ["R", "A"]


@pytest.mark.conformance("HIER-051")
def test_hier_051_disposed_nodes_answer_the_subtree_read() -> None:
    hub: MessageHub[Any] = MessageHub()
    aa = _Node("AA", hub)
    a = _Node("A", hub, lambda _: [aa])
    root = _Node("R", hub, lambda _: [a])
    _ = root.children
    _ = a.children

    a.dispose()

    assert a.is_children_materialized is True
    assert _names(root.materialized_subtree()) == ["R", "A", "AA"]

    root.dispose()

    assert root.is_children_materialized is True
    assert _names(root.materialized_subtree()) == ["R", "A", "AA"]
    assert root.status == ConstructionStatus.DISPOSED
