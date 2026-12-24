"""Conformance tests: UTIL-001..007 (spec v1.1, v3.30 — Tree utilities)."""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator

import pytest

from vmx.aggregates.aggregate_vm import AggregateVM3, AggregateVM6, _AggregateVMBase
from vmx.aggregates.builders import AggregateVM3Builder, AggregateVM6Builder
from vmx.components.base import _ComponentVMBase
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.components.protocols import ComponentVMProto, ViewModelType
from vmx.composites.builders import CompositeVMBuilder
from vmx.composites.composite_vm import CompositeVM
from vmx.groups import GroupVMBuilder
from vmx.hierarchical import HierarchicalVM
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub
from vmx.tree import children_of, find, walk, walk_expanded


def _hub() -> MessageHub:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def _leaf(name: str, hub: MessageHub, disp: RxDispatcher) -> ComponentVM:
    return ComponentVMBuilder().name(name).services(hub, disp).build()


@pytest.mark.conformance("UTIL-001")
def test_UTIL_001_walk_yields_root_then_descendants_in_dfs_pre_order() -> None:
    """UTIL-001: walk yields [root, a, b, b1, b2] for a nested composite tree."""
    h = _hub()
    d = _dispatcher()

    a = _leaf("a", h, d)
    b1 = _leaf("b1", h, d)
    b2 = _leaf("b2", h, d)
    b: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("b")
        .services(h, d)
        .children(lambda: [b1, b2])
        .build()
    )
    root: CompositeVM[_ComponentVMBase] = (
        CompositeVMBuilder[_ComponentVMBase]()
        .name("root")
        .services(h, d)
        .children(lambda: [a, b])
        .build()
    )
    root.construct()

    names = [vm.name for vm in walk(root)]
    assert names == ["root", "a", "b", "b1", "b2"]


@pytest.mark.conformance("UTIL-002")
def test_UTIL_002_walk_skips_empty_aggregate_slots() -> None:
    """UTIL-002: walk yields only the aggregate before construct(), then every slot.

    Slots fill from their factories at construct time (spec/08 §1), so an
    AggregateVM3 built and not yet constructed has three empty slots. The
    walk must skip them, and after construct() it must reach each populated
    slot in declaration order. The test uses only the public builder and
    lifecycle methods.
    """
    h = _hub()
    d = _dispatcher()

    a = _leaf("a", h, d)
    b = _leaf("b", h, d)
    c = _leaf("c", h, d)
    agg: AggregateVM3[ComponentVM, ComponentVM, ComponentVM] = (
        AggregateVM3Builder[ComponentVM, ComponentVM, ComponentVM]()
        .name("agg")
        .services(h, d)
        .component_1(lambda: a)
        .component_2(lambda: b)
        .component_3(lambda: c)
        .build()
    )

    assert [vm.name for vm in walk(agg)] == ["agg"]

    agg.construct()
    assert [vm.name for vm in walk(agg)] == ["agg", "a", "b", "c"]


@pytest.mark.conformance("UTIL-002")
def test_UTIL_002_walk_visits_component_6_on_aggregate_vm6() -> None:
    """UTIL-002: AggregateVM6's sixth slot is reachable by walk()."""
    h = _hub()
    d = _dispatcher()
    leaves = [_leaf(name, h, d) for name in ("a", "b", "c", "d", "e", "f")]
    agg: AggregateVM6[
        ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM
    ] = (
        AggregateVM6Builder[
            ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM, ComponentVM
        ]()
        .name("agg6")
        .services(h, d)
        .component_1(lambda: leaves[0])
        .component_2(lambda: leaves[1])
        .component_3(lambda: leaves[2])
        .component_4(lambda: leaves[3])
        .component_5(lambda: leaves[4])
        .component_6(lambda: leaves[5])
        .build()
    )
    agg.construct()
    assert [vm.name for vm in walk(agg)] == ["agg6", "a", "b", "c", "d", "e", "f"]


@pytest.mark.conformance("UTIL-002")
def test_UTIL_002_walk_descends_via_typed_components_accessor_beyond_arity_6() -> None:
    """VMX-137: walk descends into aggregate slots via the typed ``components()``
    accessor, not a ``range(1, 7)`` ``component_{i}`` probe — so an aggregate
    with MORE than six slots (a future AggregateVM7+) is traversed in full. The
    old probe would have silently dropped slot 7 and beyond with no test
    failure. The walks read ``components()`` only from VMx aggregates
    (ADR-0402), so the fixture subclasses the shared aggregate base."""
    h = _hub()
    d = _dispatcher()
    children = [_leaf(f"c{i}", h, d) for i in range(1, 8)]  # seven slots

    class _Arity7Aggregate(_AggregateVMBase):
        @property
        def type(self) -> ViewModelType:
            return ViewModelType.AGGREGATE

        def components(self) -> list[ComponentVMProto]:
            return list(children)

    agg = _Arity7Aggregate(name="agg7", hint="", hub=h, dispatcher=d)
    assert [vm.name for vm in walk(agg)] == [
        "agg7",
        "c1",
        "c2",
        "c3",
        "c4",
        "c5",
        "c6",
        "c7",
    ]


@pytest.mark.conformance("UTIL-003")
def test_UTIL_003_find_returns_first_match_and_short_circuits() -> None:
    """UTIL-003: find returns the first matching node; predicate is not invoked after the match."""
    h = _hub()
    d = _dispatcher()

    a = _leaf("a", h, d)
    b1 = _leaf("b1", h, d)
    b2 = _leaf("b2", h, d)
    b: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("b")
        .services(h, d)
        .children(lambda: [b1, b2])
        .build()
    )
    root: CompositeVM[_ComponentVMBase] = (
        CompositeVMBuilder[_ComponentVMBase]()
        .name("root")
        .services(h, d)
        .children(lambda: [a, b])
        .build()
    )
    root.construct()

    visited: list[str] = []

    def predicate(vm: object) -> bool:
        visited.append(vm.name)  # type: ignore[attr-defined]
        return vm.name == "b1"  # type: ignore[attr-defined]

    result = find(root, predicate)
    assert result is b1
    assert visited == ["root", "a", "b", "b1"]


def test_walk_propagates_type_error_raised_while_advancing_iterator() -> None:
    h = _hub()
    d = _dispatcher()
    child = _leaf("child", h, d)

    class _FailingIterable(_ComponentVMBase):
        @property
        def type(self) -> ViewModelType:
            return ViewModelType.COMPOSITE

        def __iter__(self):
            yield child
            raise TypeError("iterator body failed")

    root = _FailingIterable(name="root", hint="", hub=h, dispatcher=d)

    with pytest.raises(TypeError, match="iterator body failed"):
        list(walk(root))


class _WalkNode(HierarchicalVM[str, "_WalkNode"]):
    def __init__(self, name: str, factory: Callable[[_WalkNode], Iterable[_WalkNode]]) -> None:
        super().__init__(
            model=name,
            children_factory=factory,
            hub=_hub(),
            dispatcher=_dispatcher(),
            name=name,
        )


def _leaf_node(name: str) -> _WalkNode:
    return _WalkNode(name, lambda _: [])


@pytest.mark.conformance("UTIL-004")
def test_UTIL_004_walks_report_invalid_factory_output_and_stay_retryable() -> None:
    """UTIL-004: walk, walk_expanded and find raise the hydration error, assign
    no parent, retry the factory, and find returns a match before the failing
    node (spec/13 §6.1, ADR-0170)."""
    a = _leaf_node("a")
    c = _leaf_node("c")
    d = _leaf_node("d")
    snapshot: list[_WalkNode] = [c, c]
    calls = 0

    def b_factory(_: _WalkNode) -> list[_WalkNode]:
        nonlocal calls
        calls += 1
        return list(snapshot)

    b = _WalkNode("b", b_factory)
    root = _WalkNode("root", lambda _: [a, b])
    assert list(root.children) == [a, b]

    with pytest.raises(ValueError):
        list(walk(root))
    with pytest.raises(ValueError):
        list(walk_expanded(root))
    with pytest.raises(ValueError):
        find(root, lambda _: False)
    assert calls == 3, "each walk retries the factory"
    assert c.parent is None, "a rejected snapshot assigns no parent"
    assert b._children_list is None, "the failing node keeps no children cache"

    assert find(root, lambda node: node is a) is a
    assert calls == 3, "find returns a match before the failing node"

    snapshot[:] = [c, d]
    assert [node.name for node in walk(root)] == ["root", "a", "b", "c", "d"]


def test_walks_propagate_type_error_from_a_factory_that_returns_none() -> None:
    """#1434: a non-iterable factory result raises the TypeError that a direct
    ``children`` read raises; the walks do not turn the node into a leaf."""
    node = _WalkNode("root", lambda _: None)  # type: ignore[arg-type,return-value]

    with pytest.raises(TypeError) as direct:
        _ = node.children
    for run in (
        lambda: list(walk(node)),
        lambda: list(walk_expanded(node)),
        lambda: find(node, lambda _: False),
    ):
        with pytest.raises(type(direct.value)):
            run()


def test_walks_propagate_type_error_raised_by_a_factory_and_retry() -> None:
    """#1434: a TypeError raised by the factory propagates from each walk, and
    a later walk of the same node calls the factory again."""
    calls = 0

    def failing(_: _WalkNode) -> list[_WalkNode]:
        nonlocal calls
        calls += 1
        raise TypeError("factory bug")

    node = _WalkNode("root", failing)

    with pytest.raises(TypeError, match="factory bug"):
        list(walk(node))
    with pytest.raises(TypeError, match="factory bug"):
        list(walk_expanded(node))
    with pytest.raises(TypeError, match="factory bug"):
        find(node, lambda _: False)
    assert calls == 3


def test_walk_propagates_type_error_from_iter_instead_of_reading_components() -> None:
    """#1434, ADR-0212: a node whose ``iter()`` raises TypeError is not walked
    through its ``components()`` slots; the error propagates."""
    h = _hub()
    d = _dispatcher()
    slot = _leaf("slot", h, d)

    class _IterRejecting(_ComponentVMBase):
        @property
        def type(self) -> ViewModelType:
            return ViewModelType.AGGREGATE

        def __iter__(self):
            raise TypeError("iter rejected")

        def components(self) -> list[ComponentVMProto]:
            return [slot]

    node = _IterRejecting(name="node", hint="", hub=h, dispatcher=d)

    with pytest.raises(TypeError, match="iter rejected"):
        list(walk(node))
    with pytest.raises(TypeError, match="iter rejected"):
        list(walk_expanded(node))
    with pytest.raises(TypeError, match="iter rejected"):
        find(node, lambda _: False)


@pytest.mark.conformance("UTIL-005")
def test_UTIL_005_walk_yields_a_node_once_per_path_that_reaches_it() -> None:
    """UTIL-005: a tree node that a composite also holds is yielded once per
    path, in pre-order, and find returns the first match (spec/13 §2, ADR-0401)."""
    h = _hub()
    d = _dispatcher()
    n = _leaf_node("n")
    root = _WalkNode("root", lambda _: [n])
    _ = root.children
    _ = n.children
    favorites: CompositeVM[_WalkNode] = CompositeVM(name="favorites", hub=h, dispatcher=d)
    favorites.add(n)
    app: CompositeVM[_ComponentVMBase] = CompositeVM(name="app", hub=h, dispatcher=d)
    app.add(root)
    app.add(favorites)

    assert [vm.name for vm in walk(app)] == ["app", "root", "n", "favorites", "n"]
    assert find(app, lambda vm: vm is n) is n


class _Panel(ComponentVM):
    """A view-model that is not a container and lists its children through
    ``__iter__``, its tree-children hook (spec/13 §2, ADR-0402)."""

    def __init__(
        self, name: str, kids: list[ComponentVMProto], hub: MessageHub, disp: RxDispatcher
    ) -> None:
        super().__init__(name=name, hub=hub, dispatcher=disp)
        self._kids = kids

    def __iter__(self) -> Iterator[ComponentVMProto]:
        return iter(self._kids)


@pytest.mark.conformance("UTIL-006")
def test_UTIL_006_a_view_model_contributes_children_through_its_tree_children_hook() -> None:
    """UTIL-006: walk, find and walk_expanded read a non-container view-model's
    children from ``__iter__``, and a view-model without one is a leaf
    (spec/13 §2, ADR-0402)."""
    h = _hub()
    d = _dispatcher()
    b = _leaf("B", h, d)
    c = _leaf("C", h, d)
    a = _Panel("A", [c], h, d)
    panel = _Panel("Panel", [a, b], h, d)
    plain = _leaf("D", h, d)

    assert [vm.name for vm in walk(panel)] == ["Panel", "A", "C", "B"]
    assert find(panel, lambda vm: vm.name == "C") is c
    assert [vm.name for vm in walk_expanded(panel)] == ["Panel", "A", "C", "B"]
    assert [vm.name for vm in walk(plain)] == ["D"]


def test_walks_read_components_only_from_aggregates() -> None:
    """ADR-0402: ``components()`` on a view-model that is not a VMx aggregate is
    not a tree-children hook, so the view-model is a leaf for each walk."""
    h = _hub()
    d = _dispatcher()
    slot = _leaf("slot", h, d)

    class _ComponentsOnly(_ComponentVMBase):
        @property
        def type(self) -> ViewModelType:
            return ViewModelType.COMPONENT

        def components(self) -> list[ComponentVMProto]:
            return [slot]

    node = _ComponentsOnly(name="node", hint="", hub=h, dispatcher=d)

    assert [vm.name for vm in walk(node)] == ["node"]
    assert [vm.name for vm in walk_expanded(node)] == ["node"]
    assert find(node, lambda vm: vm is slot) is None


@pytest.mark.conformance("UTIL-007")
def test_UTIL_007_children_of_lists_the_children_that_walk_visits() -> None:
    """UTIL-007: children_of lists one level of what walk visits, for each kind
    of node, and walk is its pre-order closure (spec/13 §2.1, ADR-0464)."""
    h = _hub()
    d = _dispatcher()
    a = _leaf("a", h, d)
    g1 = _leaf("g1", h, d)
    g2 = _leaf("g2", h, d)
    s1 = _leaf("s1", h, d)
    s2 = _leaf("s2", h, d)
    s3 = _leaf("s3", h, d)
    group = (
        GroupVMBuilder[ComponentVM]()
        .name("group")
        .services(h, d)
        .children(lambda: [g1, g2])
        .build()
    )
    agg: AggregateVM3[ComponentVM, ComponentVM, ComponentVM] = (
        AggregateVM3Builder[ComponentVM, ComponentVM, ComponentVM]()
        .name("agg")
        .services(h, d)
        .component_1(lambda: s1)
        .component_2(lambda: s2)
        .component_3(lambda: s3)
        .build()
    )
    c = _leaf_node("c")
    t = _WalkNode("t", lambda _: [c])
    panel = _Panel("panel", [_leaf("p", h, d)], h, d)
    root: CompositeVM[_ComponentVMBase] = (
        CompositeVMBuilder[_ComponentVMBase]()
        .name("root")
        .services(h, d)
        .children(lambda: [a, group, agg, t, panel])
        .build()
    )

    def names(nodes: Iterable[ComponentVMProto]) -> list[str]:
        return [vm.name for vm in nodes]

    assert names(children_of(agg)) == []  # not constructed: every slot is empty
    root.construct()

    assert names(children_of(root)) == ["a", "group", "agg", "t", "panel"]
    assert names(children_of(group)) == ["g1", "g2"]
    assert names(children_of(agg)) == ["s1", "s2", "s3"]
    assert names(children_of(t)) == ["c"]
    assert names(children_of(panel)) == ["p"]
    assert names(children_of(a)) == []

    def closure(node: ComponentVMProto) -> list[ComponentVMProto]:
        out = [node]
        for child in children_of(node):
            out.extend(closure(child))
        return out

    assert [id(vm) for vm in closure(root)] == [id(vm) for vm in walk(root)]

    c2 = _leaf_node("c2")
    invalid = _WalkNode("invalid", lambda _: [c2, c2])
    with pytest.raises(ValueError):
        list(children_of(invalid))
