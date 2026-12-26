"""The tree walks visit registered members (phase 5, R11.6; ADR-0236 §2.4).

``walk``, ``walk_expanded`` and ``find`` visit the members of each node after
its children or its aggregate slots, in registration order and depth-first, and
skip a member that the children yielded already. Ports the walk cases of
``members.test.ts``.
"""

from __future__ import annotations

import itertools
from collections.abc import Iterator

from tests.unit.reactive.member_support import names
from tests.unit.reactive.vm_support import services
from vmx._reactive.activation import activate
from vmx.aggregates.aggregate_vm import AggregateVM1
from vmx.capabilities.expansion import IExpandable
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.tree.walk import children_of, find, walk, walk_expanded


def leaf(name: str) -> ComponentVM:
    return ComponentVM(name=name, **services())


def composite(name: str) -> CompositeVM[ComponentVMBase]:
    return CompositeVM(name=name, **services())


def test_walk_visits_the_children_then_the_members_depth_first() -> None:
    """R11.6."""
    root = composite("C")
    root.add(leaf("X"))
    root._member(leaf("M1"))._member(leaf("M2"))
    root._member(leaf("M3"))
    assert names(walk(root)) == ["C", "X", "M1", "M2", "M3"]
    assert names(walk_expanded(root)) == ["C", "X", "M1", "M2", "M3"]


def test_an_aggregates_slot_comes_before_its_members() -> None:
    """R11.6."""
    aggregate = AggregateVM1(name="A", component_1=lambda: leaf("S"), **services())
    aggregate.construct()
    aggregate._member(leaf("N"))
    assert names(walk(aggregate)) == ["A", "S", "N"]


class Panel(ComponentVM):
    """Lists some of its members through ``__iter__``, its tree-children hook (spec/13 §2)."""

    def __init__(self) -> None:
        super().__init__(name="P", **services())
        self.listed: list[ComponentVMBase] = []

    def __iter__(self) -> Iterator[ComponentVMBase]:
        return iter(self.listed)


def test_a_member_that_the_children_yielded_is_visited_once() -> None:
    """R11.6; ``children_of`` gives the rule of the walks (spec/13 §2.1)."""
    panel = Panel()
    left = panel._member(leaf("left"))
    panel._member(leaf("right"))._member(leaf("nested"))
    panel.listed = [leaf("X"), left]
    assert names(children_of(panel)) == ["X", "left", "right"]
    assert names(walk(panel)) == ["P", "X", "left", "right", "nested"]


class Folder(CompositeVM[ComponentVMBase], IExpandable):
    def __init__(self) -> None:
        super().__init__(name="F", **services())
        self._expanded = False

    @property
    def is_expanded(self) -> bool:
        return self._expanded

    def expand(self) -> None:
        self._expanded = True

    def can_expand(self) -> bool:
        return not self._expanded


def test_walk_expanded_yields_a_collapsed_node_alone() -> None:
    """R11.6, spec/13 §5."""
    folder = Folder()
    folder.add(leaf("child"))
    folder._member(leaf("member"))
    assert names(walk_expanded(folder)) == ["F"]
    assert names(walk(folder)) == ["F", "child", "member"]
    folder.expand()
    assert names(walk_expanded(folder)) == ["F", "child", "member"]


def test_find_returns_a_member_and_does_not_visit_its_members() -> None:
    """R11.6, spec/13 §3."""
    root = composite("C")
    root.add(leaf("X"))
    first = root._member(leaf("M1"))
    first._member(leaf("M2"))
    visited: list[str] = []

    def is_first(node: object) -> bool:
        visited.append(getattr(node, "name", ""))
        return node is first

    assert find(root, is_first) is first
    assert visited == ["C", "X", "M1"]


def test_only_a_live_member_is_visited() -> None:
    """R11.5, R11.6: not an ``_own_member`` registration, and not a disposed member."""
    owner = leaf("L")
    held = owner._own_member(leaf("held"))
    assert names(walk(owner)) == ["L"]
    owner._member(held)
    assert names(walk(owner)) == ["L", "held"]
    held.dispose()
    assert names(walk(owner)) == ["L"]


def test_a_decorator_is_walked_with_the_members_of_its_identity() -> None:
    """R3.8, R11.6."""
    inner = ComponentVMOf(name="I", model=0, **services())
    face = ForwardingComponentVM(inner)
    face._member(leaf("M"))
    root = composite("C")
    root.add(face)
    assert names(walk(root)) == ["C", "I", "M"]
    assert list(walk(root))[1] is face
    assert names(walk(inner)) == ["I", "M"]


def test_a_deep_member_chain_is_walked_and_activated_without_recursion() -> None:
    """R4.1 step 2, R11.6, ADR-0247 D3."""
    chain = [leaf(f"n{index}") for index in range(3_000)]
    for owner, member in reversed(list(itertools.pairwise(chain))):
        owner._member(member)
    assert list(walk(chain[0])) == chain
    activate(chain[0])
    assert all(vm._reactive_activated for vm in chain)
