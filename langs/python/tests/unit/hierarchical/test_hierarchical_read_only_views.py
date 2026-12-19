"""HierarchicalVM children and path are read-only and identity-stable."""

from __future__ import annotations

from typing import Any

import pytest

from vmx.hierarchical import HierarchicalVM
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


def _hub() -> MessageHub[Any]:
    return MessageHub()


class _Node(HierarchicalVM[int, "_Node"]):
    def __init__(self, children: list[_Node] | None = None, hub: MessageHub[Any] | None = None):
        super().__init__(
            model=0,
            children_factory=lambda _: children or [],
            hub=hub if hub is not None else MessageHub(),
            dispatcher=RxDispatcher.immediate(),
        )


def test_vmx_078_children_are_read_only_and_stable() -> None:
    hub = _hub()
    leaf = _Node(hub=hub)
    root = _Node(children=[leaf], hub=hub)

    children = root.children
    assert root.children is children  # identity-stable (HIER-004)
    with pytest.raises((AttributeError, TypeError)):
        children.append(leaf)  # type: ignore[attr-defined]
    with pytest.raises(TypeError):
        children[0] = leaf  # type: ignore[index]

    # Still reflects live structural changes through the read-only view.
    extra = _Node(hub=hub)
    root.add_child(extra)
    assert len(root.children) == 2


def test_vmx_078_path_is_read_only_and_list_comparable() -> None:
    hub = _hub()
    grandchild = _Node(hub=hub)
    child = _Node(children=[grandchild], hub=hub)
    root = _Node(children=[child], hub=hub)
    _ = root.children
    _ = child.children

    path = grandchild.path
    assert path == [root, child, grandchild]  # list-comparable
    assert grandchild.path is path  # cached identity
    with pytest.raises((AttributeError, TypeError)):
        path.append(root)
