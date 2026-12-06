"""HIER-047 and HIER-048 — parked-item ownership and the report of a resent instance (ADR-0281)."""

from __future__ import annotations

from dataclasses import dataclass

import pytest

from vmx.hierarchical import (
    BatchAttachRejectionReason,
    HierarchicalVM,
    MissingParentPolicy,
)
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


@dataclass(frozen=True)
class Model:
    key: str
    parent_key: str | None


class Node(HierarchicalVM[Model, "Node"]):
    def __init__(self, key: str, parent_key: str | None = None) -> None:
        super().__init__(
            model=Model(key, parent_key),
            children_factory=lambda _: [],
            hub=MessageHub(),
            dispatcher=RxDispatcher.immediate(),
            name=key,
        )


def attach(root: Node, items: list[Node]):
    return root.attach_many(
        items,
        key_of=lambda node: node.model.key,
        parent_key_of=lambda node: node.model.parent_key,
        on_missing_parent=MissingParentPolicy.PARK,
    )


@pytest.mark.conformance("HIER-047")
def test_HIER_047_root_that_gains_a_parent_hands_its_parked_items_to_the_new_root() -> None:
    root = Node("R")
    detached = Node("A")
    orphan = Node("X", "P")
    attach(detached, [orphan])
    assert detached.parked_attach_count == 1

    root.add_child(detached)

    # A now shares R's structural root, so both counts read the one parked list.
    assert root.parked_attach_count == 1
    assert detached.parked_attach_count == 1
    parent = Node("P")
    attach(root, [parent])
    assert orphan.parent is parent
    assert root.parked_attach_count == 0


@pytest.mark.conformance("HIER-047")
def test_HIER_047_reparent_child_hands_its_parked_items_to_the_new_root() -> None:
    root = Node("R")
    detached = Node("A")
    attach(detached, [Node("X", "P")])

    root.reparent_child(detached)

    assert root.parked_attach_count == 1
    assert detached.parked_attach_count == 1


@pytest.mark.conformance("HIER-047")
def test_HIER_047_cycle_refused_link_leaves_both_parked_counts_unchanged() -> None:
    a = Node("A")
    r = Node("R")
    attach(a, [Node("X", "P")])
    a.add_child(r)
    assert a.parked_attach_count == 1
    assert r.parked_attach_count == 1

    with pytest.raises(ValueError, match="HIER-018"):  # the cycle refusal
        r.add_child(a)

    assert a.parked_attach_count == 1
    assert r.parked_attach_count == 1


@pytest.mark.conformance("HIER-048")
def test_HIER_048_resent_parked_instance_is_reported_once() -> None:
    root = Node("root")
    orphan = Node("X", "P")
    attach(root, [orphan])
    parent = Node("P")

    result = attach(root, [parent, orphan])

    assert result.added == [parent, orphan]
    assert result.duplicates == []
    assert result.rejections == []


@pytest.mark.conformance("HIER-048")
def test_HIER_048_different_instance_with_the_parked_key_is_a_duplicate_batch_key() -> None:
    root = Node("root")
    orphan = Node("X", "P")
    attach(root, [orphan])
    other = Node("X", "P")
    parent = Node("P")

    result = attach(root, [parent, other])

    assert orphan in result.added
    assert result.duplicates == [other]
    [rejection] = [r for r in result.rejections if r.item is other]
    assert rejection.reason is BatchAttachRejectionReason.DUPLICATE_BATCH_KEY


@pytest.mark.conformance("HIER-048")
def test_HIER_048_parked_item_moved_and_attached_by_the_same_batch_leaves_no_stale_entry() -> None:
    root = Node("R")
    detached = Node("A")
    orphan = Node("X", "P")
    attach(detached, [orphan])
    parent = Node("P")

    result = attach(root, [detached, parent, orphan])

    assert orphan in result.added
    assert root.parked_attach_count == 0
    next_result = attach(root, [])
    assert next_result.duplicates == []
    assert next_result.rejections == []
