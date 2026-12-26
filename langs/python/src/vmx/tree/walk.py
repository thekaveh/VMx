"""Depth-first walk / find over a VMx hierarchy, and the child rule they share.

See spec/13-tree-utilities.md (UTIL-001..007).
The walks visit the registered members of a view-model too (ADR-0236 §2.4).
"""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator
from typing import cast

from vmx.aggregates.aggregate_vm import _AggregateVMBase
from vmx.capabilities.expansion import IExpandable
from vmx.components.base import _ComponentVMBase
from vmx.components.protocols import ComponentVMProto


def walk(root: ComponentVMProto) -> Iterator[ComponentVMProto]:
    """Yield ``root`` then every descendant in depth-first pre-order.

    A descendant of a ``CompositeVM``, ``GroupVM`` or ``HierarchicalVM`` is
    each item in its ``__iter__``. A descendant of an ``AggregateVMN`` is each
    non-``None`` ``Component<i>`` slot, in slot index order. Any other
    view-model lists its children through ``__iter__``, its tree-children
    hook; without one it is a leaf. ``components()`` is read only from VMx
    aggregates (spec/13 §2, ADR-0402).
    """
    return _pre_order(root, lambda _node: True)


def find(
    root: ComponentVMProto,
    predicate: Callable[[ComponentVMProto], bool],
) -> ComponentVMProto | None:
    """Return the first node in ``walk(root)`` for which ``predicate`` is truthy."""
    for node in walk(root):
        if predicate(node):
            return node
    return None


def walk_expanded(root: ComponentVMProto) -> Iterator[ComponentVMProto]:
    """Yield ``root`` then descend only into children whose parent reports as
    expanded. A node that does NOT implement IExpandable is treated as
    always-expanded. See spec/13-tree-utilities.md §Expand-aware traversal.
    """
    return _pre_order(root, _is_expanded_or_not_expandable)


def _is_expanded_or_not_expandable(node: ComponentVMProto) -> bool:
    return not (isinstance(node, IExpandable) and not node.is_expanded)


def _pre_order(
    root: ComponentVMProto,
    should_descend: Callable[[ComponentVMProto], bool],
) -> Iterator[ComponentVMProto]:
    """Pre-order walk with an explicit stack of child iterators.

    Each node is yielded before its children are read, and a node's children
    are read only when the walk descends into it, so the factory and error
    timing matches a recursive walk (spec/13 §6.1, ADR-0170). The stack keeps
    the walk iterative, so tree depth is not limited by the recursion limit.
    """
    yield root
    if not should_descend(root):
        return
    stack: list[Iterator[ComponentVMProto]] = [children_of(root)]
    while stack:
        child = next(stack[-1], None)
        if child is None:
            stack.pop()
            continue
        yield child
        if should_descend(child):
            stack.append(children_of(child))


def children_of(node: ComponentVMProto) -> Iterator[ComponentVMProto]:
    """Yield the children that the walks visit below ``node``, in walk order.

    They are the children of a ``CompositeVM``, ``GroupVM`` or
    ``HierarchicalVM``, the non-``None`` slots of an ``AggregateVMN`` in slot
    order, or the view-models that another node's ``__iter__``, its
    tree-children hook, yields. The registered members of ``node`` follow, in
    registration order; one that the children yielded already is skipped. A
    leaf without members yields nothing. ``walk``, ``walk_expanded`` and
    ``find`` read children only through this function (spec/13 §2.1).

    The generator covers one level and reads ``node`` when it is first
    advanced. An error from that read propagates (spec/13 §6.1). Copy the
    result before a change to the children of ``node``.
    """
    yielded: list[_ComponentVMBase] = []
    for child in _tree_children(node):
        yielded.append(child)
        yield child
    if isinstance(node, _ComponentVMBase) and (members := node._registered_members()):
        seen = {id(child._ownership_identity) for child in yielded}
        for member in members:
            if id(member._ownership_identity) not in seen:
                yield member


def _tree_children(node: ComponentVMProto) -> Iterator[_ComponentVMBase]:
    if hasattr(node, "__iter__"):
        # Any error from iter(node), including a TypeError, propagates. For a
        # HierarchicalVM, iter() reads ``children`` and runs the factory, so a
        # caught error would turn invalid factory output into a leaf
        # (spec/13 §6.1, ADR-0170, ADR-0212).
        for child in cast(Iterable[object], node):
            if isinstance(child, _ComponentVMBase):
                yield child
        return

    # Aggregates expose a typed ``components()`` accessor (VMX-137) — no
    # per-arity ``component_{i}`` slot-name reflection, so AggregateVM7+ would be
    # traversed automatically. It is read only from VMx aggregates: on another
    # class ``components()`` is not a tree-children hook (spec/13 §2, ADR-0402).
    if isinstance(node, _AggregateVMBase):
        for slot in node.components():
            if isinstance(slot, _ComponentVMBase):
                yield slot
