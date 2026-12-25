"""``attach_many`` does not use a subclass override of ``materialized_subtree`` (ADR-0337)."""

from __future__ import annotations

from dataclasses import dataclass

from vmx.hierarchical import (
    BatchAttachRejectionReason,
    BatchAttachResult,
    HierarchicalVM,
    MissingParentPolicy,
)
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


@dataclass(frozen=True)
class Model:
    key: str
    parent_key: str | None


class SelfOnlyNode(HierarchicalVM[Model, "SelfOnlyNode"]):
    """A subclass whose public subtree read leaves out the descendants."""

    def __init__(self, key: str, parent_key: str | None = None) -> None:
        super().__init__(
            model=Model(key, parent_key),
            children_factory=lambda _: [],
            hub=MessageHub(),
            dispatcher=RxDispatcher.immediate(),
            name=key,
        )

    def materialized_subtree(self) -> list[SelfOnlyNode]:
        return [self]


def _attach(root: SelfOnlyNode, item: SelfOnlyNode) -> BatchAttachResult[SelfOnlyNode]:
    return root.attach_many(
        [item],
        key_of=lambda node: node.model.key,
        parent_key_of=lambda node: node.model.parent_key,
        on_missing_parent=MissingParentPolicy.PARK,
    )


def test_attach_many_rejects_a_duplicate_of_a_key_below_the_root() -> None:
    root = SelfOnlyNode("root")
    existing = SelfOnlyNode("A")
    root.add_child(existing)

    result = _attach(root, SelfOnlyNode("A"))

    assert result.added == []
    assert [rejection.reason for rejection in result.rejections] == [
        BatchAttachRejectionReason.DUPLICATE_EXISTING_KEY
    ]
    assert list(root.children) == [existing]


def test_attach_many_rejects_an_item_whose_materialized_child_has_an_existing_key() -> None:
    root = SelfOnlyNode("root")
    existing = SelfOnlyNode("A")
    root.add_child(existing)
    item = SelfOnlyNode("B")
    item.add_child(SelfOnlyNode("A"))

    result = _attach(root, item)

    assert result.added == []
    assert [rejection.reason for rejection in result.rejections] == [
        BatchAttachRejectionReason.DUPLICATE_EXISTING_KEY
    ]
    assert list(root.children) == [existing]
