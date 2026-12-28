"""HIER-001..HIER-014 conformance tests — VMx absorption audit Stage 2 (HierarchicalVM).

Per spec/18-hierarchical-vm.md and ADR-0028.
"""

from __future__ import annotations

from typing import Any, cast

import pytest

from vmx.capabilities.expandable_state import ExpandableState
from vmx.capabilities.expansion import IExpandable
from vmx.commands.modeled_crud_commands import ModeledCrudCommands
from vmx.components.protocols import ViewModelType
from vmx.hierarchical import HierarchicalVM
from vmx.messages import TreeStructureChange, TreeStructureChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub
from vmx.tree import walk_expanded

# ---------------------------------------------------------------------------
# Shared test helpers
# ---------------------------------------------------------------------------


def make_hub() -> MessageHub[Any]:
    return MessageHub()


def make_dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


class MyModel:
    def __init__(self, value: str = "m") -> None:
        self.value = value


# Concrete node subclass — proves the recursive constraint compiles.
class MyNode(HierarchicalVM[MyModel, "MyNode"]):
    def __init__(
        self,
        model: MyModel | None = None,
        children_factory: Any = None,
        hub: MessageHub[Any] | None = None,
        dispatcher: RxDispatcher | None = None,
        name: str | None = None,
        eager_children: bool = False,
    ) -> None:
        super().__init__(
            model=model if model is not None else MyModel(),
            children_factory=children_factory if children_factory is not None else (lambda _: []),
            hub=hub if hub is not None else MessageHub(),
            dispatcher=dispatcher if dispatcher is not None else RxDispatcher.immediate(),
            name=name,
            eager_children=eager_children,
        )


def leaf_node(
    hub: MessageHub[Any] | None = None,
    name: str | None = None,
    dispatcher: RxDispatcher | None = None,
) -> MyNode:
    return MyNode(hub=hub, name=name, dispatcher=dispatcher)


def parent_node(
    children: list[MyNode],
    hub: MessageHub[Any] | None = None,
    eager_children: bool = False,
) -> MyNode:
    return MyNode(children_factory=lambda _: children, hub=hub, eager_children=eager_children)


# ---------------------------------------------------------------------------
# HIER-001 — Recursive generic constraint compiles
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-001")
def test_hier_001_recursive_generic_constraint() -> None:
    """HIER-001: A concrete subclass with the recursive generic constraint
    compiles and constructs without type errors.
    """
    node = MyNode()
    assert node is not None
    assert node.is_root is True
    assert node.depth == 0


# ---------------------------------------------------------------------------
# HIER-002 — Parent is null for root, non-null for non-root
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-002")
def test_hier_002_parent_null_for_root_nonnull_for_child() -> None:
    """HIER-002: parent is None for the root and a TVM reference for non-root nodes."""
    child = leaf_node()
    root = parent_node([child])

    # Force materialization.
    _ = root.children

    assert root.parent is None, "root.parent must be None"
    assert child.parent is root, "child.parent must be the root node"


# ---------------------------------------------------------------------------
# HIER-003 — Depth derivation
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-003")
def test_hier_003_depth_derivation() -> None:
    """HIER-003: depth is 0 for root, parent.depth + 1 for each level."""
    grandchild = leaf_node()
    child = parent_node([grandchild])
    root = parent_node([child])

    _ = root.children
    _ = child.children

    assert root.depth == 0
    assert child.depth == 1
    assert grandchild.depth == 2


# ---------------------------------------------------------------------------
# HIER-004 — Path materialization and cache identity
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-004")
def test_hier_004_path_materialization_and_cache() -> None:
    """HIER-004: path returns root-first snapshot; same list returned on repeated
    calls (cached); cache is invalidated after parent changes.
    """
    hub = make_hub()
    grandchild = leaf_node(hub=hub)
    child = parent_node([grandchild], hub=hub)
    root = parent_node([child], hub=hub)

    _ = root.children
    _ = child.children

    # 1. Correct path contents.
    path = grandchild.path
    assert path == [root, child, grandchild]

    # 2. Same list returned on second call (cached).
    assert grandchild.path is path

    # 3. After reparent, path is recomputed.
    new_root = leaf_node(hub=hub)
    new_root.add_child(grandchild)
    assert grandchild.path is not path
    assert grandchild.path == [new_root, grandchild]


# ---------------------------------------------------------------------------
# HIER-005 — IsLeaf and IsRoot derivation
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-005")
def test_hier_005_isleaf_and_isroot_derivation() -> None:
    """HIER-005: is_leaf and is_root match parent/children state."""
    leaf = leaf_node()
    root = parent_node([leaf])

    _ = root.children

    assert root.is_root is True
    assert root.is_leaf is False
    assert leaf.is_root is False
    assert leaf.is_leaf is True


# ---------------------------------------------------------------------------
# HIER-006 — IsFirst and IsLast position predicates
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-006")
def test_hier_006_isfirst_and_islast_position_predicates() -> None:
    """HIER-006: is_first and is_last reflect position in parent's children list."""
    c1, c2, c3 = leaf_node(), leaf_node(), leaf_node()
    root = parent_node([c1, c2, c3])

    _ = root.children

    assert c1.is_first is True
    assert c1.is_last is False
    assert c2.is_first is False
    assert c2.is_last is False
    assert c3.is_first is False
    assert c3.is_last is True

    # Root has no parent so both False.
    assert root.is_first is False
    assert root.is_last is False


# ---------------------------------------------------------------------------
# HIER-007 — Default lazy child loading
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-007")
def test_hier_007_default_lazy_child_loading() -> None:
    """HIER-007: children factory is NOT invoked until children is first accessed."""
    factory_invoked = False

    def factory(_: MyNode) -> list[MyNode]:
        nonlocal factory_invoked
        factory_invoked = True
        return [leaf_node()]

    root = MyNode(children_factory=factory)

    assert not factory_invoked, "factory must not be called before .children"

    _ = root.children
    assert factory_invoked, "factory must be called on first .children access"

    factory_invoked = False
    _ = root.children
    assert not factory_invoked, "factory must NOT be called again on subsequent accesses"


# ---------------------------------------------------------------------------
# HIER-008 — Eager child loading via constructor option
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-008")
def test_hier_008_eager_child_loading_via_constructor_option() -> None:
    """HIER-008: a tree whose nodes are built with eager_children=True
    materializes the full (multi-level) subtree at root construct() time,
    invoking the factory for every node without any explicit ``children``
    access. (The option is per-node in every flavor, so each node of the tree
    is constructed with it.)
    """
    invocations: list[str] = []

    # Tree shape: root -> (a -> (aa, ab), b -> (ba)); leaves have no children.
    shape: dict[str, list[str]] = {
        "root": ["a", "b"],
        "a": ["aa", "ab"],
        "b": ["ba"],
        "aa": [],
        "ab": [],
        "ba": [],
    }

    def factory(node: MyNode) -> list[MyNode]:
        invocations.append(node.model.value)
        return [
            MyNode(model=MyModel(name), children_factory=factory, eager_children=True)
            for name in shape[node.model.value]
        ]

    root = MyNode(model=MyModel("root"), children_factory=factory, eager_children=True)

    assert invocations == [], "eager mode: factory not called before construct()"

    root.construct()

    assert sorted(invocations) == sorted(shape), (
        "factory must be invoked exactly once for every node in the tree"
    )
    # Every descendant is materialized and was constructed (no extra factory calls on access).
    before = len(invocations)
    a, b = root.children
    assert [c.model.value for c in a.children] == ["aa", "ab"]
    assert [c.model.value for c in b.children] == ["ba"]
    assert len(invocations) == before, "descendants were already materialized"


# ---------------------------------------------------------------------------
# HIER-009 — Depth-first construction order
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-009")
def test_hier_009_depth_first_construction_order() -> None:
    """HIER-009: in eager mode, deepest node reaches Constructed before root."""
    from vmx.lifecycle.status import ConstructionStatus
    from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage

    hub = make_hub()
    dispatcher = make_dispatcher()
    order: list[str] = []

    def record_constructed(m: object) -> None:
        if (
            isinstance(m, ConstructionStatusChangedMessage)
            and m.status == ConstructionStatus.CONSTRUCTED
        ):
            order.append(m.sender_name)

    hub.messages.subscribe(on_next=record_constructed)

    grandchild = MyNode(hub=hub, dispatcher=dispatcher, name="grandchild", eager_children=True)
    child = MyNode(
        children_factory=lambda _: [grandchild],
        hub=hub,
        dispatcher=dispatcher,
        name="child",
        eager_children=True,
    )
    root = MyNode(
        children_factory=lambda _: [child],
        hub=hub,
        dispatcher=dispatcher,
        name="root",
        eager_children=True,
    )

    root.construct()

    assert order == ["grandchild", "child", "root"]


# ---------------------------------------------------------------------------
# HIER-010 — PropertyChangedMessage on Parent change
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-010")
def test_hier_010_property_changed_message_on_parent_change() -> None:
    """HIER-010: a PropertyChangedMessage for 'parent' is published when parent changes."""
    hub = make_hub()
    dispatcher = make_dispatcher()

    messages: list[PropertyChangedMessage[Any]] = []

    def on_msg(m: object) -> None:
        if isinstance(m, PropertyChangedMessage):
            messages.append(m)

    hub.messages.subscribe(on_next=on_msg)

    child = MyNode(hub=hub, dispatcher=dispatcher)
    parent_vm = MyNode(hub=hub, dispatcher=dispatcher)

    parent_vm.add_child(child)

    prop_msg = next(
        (m for m in messages if m.property_name == "parent" and m.sender is child),
        None,
    )
    assert prop_msg is not None, "add_child must publish PropertyChangedMessage(parent) on child"


# ---------------------------------------------------------------------------
# HIER-011 — TreeStructureChangedMessage on structural mutations
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-011")
def test_hier_011_tree_structure_changed_message() -> None:
    """HIER-011: TreeStructureChangedMessage is published on add, remove, and reparent."""
    hub = make_hub()
    dispatcher = make_dispatcher()

    tree_msgs: list[TreeStructureChangedMessage] = []

    def on_msg(m: object) -> None:
        if isinstance(m, TreeStructureChangedMessage):
            tree_msgs.append(m)

    hub.messages.subscribe(on_next=on_msg)

    parent_vm = MyNode(hub=hub, dispatcher=dispatcher)
    child = MyNode(hub=hub, dispatcher=dispatcher)

    # Add
    parent_vm.add_child(child)
    assert len(tree_msgs) == 1
    add_msg = tree_msgs[0]
    assert add_msg.change == TreeStructureChange.ADDED
    assert add_msg.sender is parent_vm
    assert add_msg.affected is child
    assert add_msg.index == 0

    tree_msgs.clear()

    # Remove
    parent_vm.remove_child(child)
    assert len(tree_msgs) == 1
    rem_msg = tree_msgs[0]
    assert rem_msg.change == TreeStructureChange.REMOVED
    assert rem_msg.index == 0

    # Remove a node that is not a child: no message and no change.
    parent_vm.add_child(child)
    tree_msgs.clear()
    parent_vm.remove_child(MyNode(hub=hub, dispatcher=dispatcher))
    assert tree_msgs == []
    assert list(parent_vm.children) == [child]

    # Reparent
    new_parent = MyNode(hub=hub, dispatcher=dispatcher)
    new_parent.reparent_child(child)
    assert len(tree_msgs) == 1
    rep_msg = tree_msgs[0]
    assert rep_msg.change == TreeStructureChange.REPARENTED
    assert rep_msg.sender is new_parent
    assert rep_msg.affected is child
    assert rep_msg.index == -1


# ---------------------------------------------------------------------------
# HIER-012 — walk_expanded honors ExpandableState lazy boundary
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-012")
def test_hier_012_walk_expanded_honors_expandable_state() -> None:
    """HIER-012: walk_expanded honors the lazy boundary of a three-level
    HierarchicalVM tree whose root composes ExpandableState.

    The node declares IExpandable through ABC virtual registration: a direct
    ``(HierarchicalVM, IExpandable)`` mixin hits a Python 3.10 ABC recursion
    (see EXP-005), and the capability is opt-in either way (ADR-0028 §3.6).
    """
    hub = make_hub()
    dispatcher = make_dispatcher()

    class ExpandableNode(MyNode):
        def __init__(
            self,
            children: list[MyNode],
            name: str,
            collapsed: bool,
        ) -> None:
            super().__init__(
                children_factory=lambda _: children,
                hub=hub,
                dispatcher=dispatcher,
                name=name,
            )
            self._expansion = ExpandableState(initially_expanded=not collapsed)

        @property
        def is_expanded(self) -> bool:
            return self._expansion.is_expanded

        def can_expand(self) -> bool:
            return self._expansion.can_expand()

        def expand(self) -> None:
            self._expansion.expand()

    IExpandable.register(ExpandableNode)

    grandchild = MyNode(hub=hub, dispatcher=dispatcher, name="grandchild")
    child_a = MyNode(
        children_factory=lambda _: [grandchild], hub=hub, dispatcher=dispatcher, name="child-a"
    )
    child_b = MyNode(hub=hub, dispatcher=dispatcher, name="child-b")
    root = ExpandableNode(children=[child_a, child_b], name="root", collapsed=True)
    assert isinstance(root, IExpandable)
    assert root.is_expanded is False

    walked = list(walk_expanded(root))
    # Collapsed root itself is yielded; its children are NOT traversed.
    assert walked == [root]

    root.expand()
    assert root.is_expanded is True
    names = [node.name for node in walk_expanded(root)]
    # Root plus its direct children (and the always-expanded plain subtree).
    assert names[:2] == ["root", "child-a"]
    assert "child-b" in names
    assert set(names) == {"root", "child-a", "grandchild", "child-b"}

    # HierarchicalVM does NOT auto-implement IExpandable (ADR-0028 §3.6).
    assert not issubclass(HierarchicalVM, IExpandable)
    assert not isinstance(child_a, IExpandable)


# ---------------------------------------------------------------------------
# HIER-013 — Composition with SearchableState filters materialized portion
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-013")
def test_hier_013_searchable_state_composition() -> None:
    """HIER-013: SearchableState composition filters the materialized portion;
    lazy (un-accessed) children are not included in results.
    """
    from vmx.capabilities.searchable_state import SearchableState
    from vmx.tree import walk

    hub = make_hub()
    dispatcher = make_dispatcher()

    lazy_factory_calls = 0
    # A lazy grandchild that WOULD match the term if it were materialized.
    lazy_match = MyNode(model=MyModel("bandana"), hub=hub, dispatcher=dispatcher)

    def lazy_factory(_: MyNode) -> list[MyNode]:
        nonlocal lazy_factory_calls
        lazy_factory_calls += 1
        return [lazy_match]

    class CollapsedNode(MyNode):
        """A HierarchicalVM node whose expansion boundary is not yet crossed."""

        def __init__(self, **kwargs: Any) -> None:
            super().__init__(**kwargs)
            self._expansion = ExpandableState(initially_expanded=False)

        @property
        def is_expanded(self) -> bool:
            return self._expansion.is_expanded

        def can_expand(self) -> bool:
            return self._expansion.can_expand()

        def expand(self) -> None:
            self._expansion.expand()

    IExpandable.register(CollapsedNode)

    # A grandchild that matches below an expanded node, so the search must
    # cover deeper materialized nodes, not only the root's children (#1399).
    pecan = MyNode(model=MyModel("pecan"), hub=hub, dispatcher=dispatcher)
    apple = CollapsedNode(
        model=MyModel("apple"), children_factory=lambda _: [pecan], hub=hub, dispatcher=dispatcher
    )
    apple.expand()
    banana = MyNode(model=MyModel("banana"), hub=hub, dispatcher=dispatcher)
    mango = MyNode(model=MyModel("mango"), hub=hub, dispatcher=dispatcher)
    # cherry has a lazy child behind a collapsed boundary that is never crossed.
    cherry = CollapsedNode(
        model=MyModel("cherry"), children_factory=lazy_factory, hub=hub, dispatcher=dispatcher
    )
    root = MyNode(
        model=MyModel("root"),
        children_factory=lambda _: [apple, banana, mango, cherry],
        hub=hub,
        dispatcher=dispatcher,
    )

    def materialized() -> list[MyNode]:
        # The materialized portion, produced by the LIBRARY's expand-aware walk:
        # walk_expanded descends through root (not IExpandable → expanded) and
        # the expanded apple, and stops at the collapsed cherry without
        # touching its lazy children.
        return [cast("MyNode", node) for node in walk_expanded(root) if node is not root]

    search: SearchableState[MyNode] = SearchableState(
        items=materialized,
        predicate=lambda node, term: term.lower() in node.model.value.lower(),
        debounce_seconds=0,
    )

    result: list[MyNode] = []
    emissions = 0

    def on_filtered(items: list[MyNode]) -> None:
        nonlocal emissions
        emissions += 1
        result.clear()
        result.extend(items)

    search.filtered.subscribe(on_next=on_filtered)

    search.search_term = "an"
    search.search()

    assert emissions >= 1
    assert [n.model.value for n in result] == ["pecan", "banana", "mango"], (
        "exactly the matching materialized nodes, in walk order"
    )
    assert lazy_match not in result, "un-materialized lazy child must not appear"
    assert lazy_factory_calls == 0, "searching must not materialize lazy children"
    # Non-vacuity: the library walk DID traverse the tree (materialized root's
    # children) and the lazy child WOULD match once its node is materialized.
    assert cherry in materialized()
    assert lazy_factory_calls == 0
    assert lazy_match in list(walk(root))
    assert lazy_factory_calls == 1
    search.search()
    assert lazy_match not in result, "a collapsed boundary still hides the lazy child"


# ---------------------------------------------------------------------------
# HIER-014 — Composition with ModeledCrudCommands mutates the tree
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-014")
def test_hier_014_modeled_crud_commands_composition() -> None:
    """HIER-014: ModeledCrudCommands composition mutates the tree via add/remove_child."""
    hub = make_hub()
    dispatcher = make_dispatcher()

    root = MyNode(hub=hub, dispatcher=dispatcher)
    current: list[MyNode] = []  # mutable container
    tree_msgs: list[TreeStructureChangedMessage] = []
    hub.messages.subscribe(
        lambda m: tree_msgs.append(m) if isinstance(m, TreeStructureChangedMessage) else None
    )

    def create_new() -> None:
        child = MyNode(model=MyModel("created"), hub=hub, dispatcher=dispatcher)
        root.add_child(child)
        current.clear()
        current.append(child)

    def update_current(node: MyNode) -> None:
        pass  # no-op for this test

    def delete_current(node: MyNode) -> None:
        root.remove_child(node)
        current.clear()

    crud: ModeledCrudCommands[MyModel, MyNode] = ModeledCrudCommands(
        current=lambda: current[0] if current else None,
        create_new=create_new,
        update_current=update_current,
        delete_current=delete_current,
    )

    # Create
    crud.create_new_command.execute(None)
    assert len(root.children) == 1, "create_new_command adds one child"
    assert len(current) == 1
    created = current[0]
    assert root.children[0] is created
    assert [(m.change, m.affected) for m in tree_msgs] == [(TreeStructureChange.ADDED, created)], (
        "an Added TreeStructureChangedMessage is published"
    )
    assert tree_msgs[0].sender is root
    tree_msgs.clear()

    # Delete
    crud.delete_current_command.execute(None)
    assert len(root.children) == 0, "delete_current_command removes the child"
    assert len(current) == 0
    assert [(m.change, m.affected) for m in tree_msgs] == [
        (TreeStructureChange.REMOVED, created)
    ], "a Removed TreeStructureChangedMessage is published"
    assert tree_msgs[0].sender is root


# ---------------------------------------------------------------------------
# HIER-049 — Structure messages follow the order of the tree changes
# ---------------------------------------------------------------------------


def _record_structure_and_parent(
    hub: MessageHub[Any],
    receiver: MyNode,
    child: MyNode,
    child_hub: MessageHub[Any] | None = None,
) -> tuple[list[TreeStructureChangedMessage], list[PropertyChangedMessage[Any]]]:
    structure: list[TreeStructureChangedMessage] = []
    parents: list[PropertyChangedMessage[Any]] = []

    def on_structure(m: object) -> None:
        if isinstance(m, TreeStructureChangedMessage) and m.sender is receiver:
            structure.append(m)

    def on_parent(m: object) -> None:
        if (
            isinstance(m, PropertyChangedMessage)
            and m.property_name == "parent"
            and m.sender is child
        ):
            parents.append(m)

    hub.messages.subscribe(on_next=on_structure)
    (child_hub or hub).messages.subscribe(on_next=on_parent)
    return structure, parents


def _apply_structure(mirror: list[str], structure: list[TreeStructureChangedMessage]) -> None:
    for m in structure:
        if m.change is TreeStructureChange.ADDED:
            mirror.insert(m.index, m.affected.name)
        elif m.change is TreeStructureChange.REMOVED:
            del mirror[m.index]
        else:
            mirror.append(m.affected.name)


def _describe(structure: list[TreeStructureChangedMessage]) -> str:
    return str([(m.change.name, m.affected.name, m.index) for m in structure])


@pytest.mark.conformance("HIER-049")
def test_hier_049_add_case_parent_subscriber_removes_the_child() -> None:
    """HIER-049: a Parent subscriber that removes the child during AddChild leaves the
    structure messages in commit order, the mirror equals Children, and each call sent
    one structure message and one Parent message."""
    hub = make_hub()
    root = MyNode(hub=hub, name="root")
    kid = MyNode(hub=hub, name="kid")
    structure, parents = _record_structure_and_parent(hub, root, kid)
    hub.messages.subscribe(
        on_next=lambda m: (
            root.remove_child(kid)
            if isinstance(m, PropertyChangedMessage)
            and m.property_name == "parent"
            and m.sender is kid
            and kid.parent is root
            else None
        )
    )
    mirror = [c.name for c in root.children]

    root.add_child(kid)

    assert [(m.change, m.affected.name, m.index) for m in structure] == [
        (TreeStructureChange.ADDED, "kid", 0),
        (TreeStructureChange.REMOVED, "kid", 0),
    ], _describe(structure)
    _apply_structure(mirror, structure)
    assert mirror == [c.name for c in root.children]
    assert len(parents) == 2, "two structural calls, each with one Parent message"


@pytest.mark.conformance("HIER-049")
def test_hier_049_remove_case_parent_subscriber_adds_a_node() -> None:
    """HIER-049: a Parent subscriber that adds a node during RemoveChild leaves the
    mirror equal to Children, with the removal published before the addition."""
    hub = make_hub()
    root = MyNode(hub=hub, name="root")
    a, b, c, d = (MyNode(hub=hub, name=n) for n in "abcd")
    for node in (a, b, c):
        root.add_child(node)
    structure, parents = _record_structure_and_parent(hub, root, a)
    hub.messages.subscribe(
        on_next=lambda m: (
            root.add_child(d)
            if isinstance(m, PropertyChangedMessage)
            and m.property_name == "parent"
            and m.sender is a
            and a.parent is None
            else None
        )
    )
    mirror = [n.name for n in root.children]

    root.remove_child(a)

    assert [(m.change, m.affected.name, m.index) for m in structure] == [
        (TreeStructureChange.REMOVED, "a", 0),
        (TreeStructureChange.ADDED, "d", 2),
    ], _describe(structure)
    _apply_structure(mirror, structure)
    assert mirror == [n.name for n in root.children]
    assert len(parents) == 1, "one structural call moved the child out"


@pytest.mark.conformance("HIER-049")
def test_hier_049_reparent_case_parent_subscriber_adds_to_the_receiver() -> None:
    """HIER-049: a Parent subscriber that adds a node to the receiver during
    ReparentChild leaves the mirror equal to Children, with the reparent published first."""
    hub = make_hub()
    old = MyNode(hub=hub, name="old")
    new = MyNode(hub=hub, name="new")
    x = MyNode(hub=hub, name="x")
    e = MyNode(hub=hub, name="e")
    old.add_child(x)
    structure, parents = _record_structure_and_parent(hub, new, x)
    hub.messages.subscribe(
        on_next=lambda m: (
            new.add_child(e)
            if isinstance(m, PropertyChangedMessage)
            and m.property_name == "parent"
            and m.sender is x
            and x.parent is new
            and e.parent is None
            else None
        )
    )
    mirror = [n.name for n in new.children]

    new.reparent_child(x)

    assert [(m.change, m.affected.name, m.index) for m in structure] == [
        (TreeStructureChange.REPARENTED, "x", -1),
        (TreeStructureChange.ADDED, "e", 1),
    ], _describe(structure)
    _apply_structure(mirror, structure)
    assert mirror == [n.name for n in new.children]
    assert len(parents) == 1, "one structural call moved the child in"


@pytest.mark.conformance("HIER-049")
def test_hier_049_add_case_with_the_child_on_a_second_hub() -> None:
    """HIER-049: the add case holds when the child publishes on its own hub, because
    the receiver's structure message is delivered before the child's hub sees anything."""
    parent_hub = make_hub()
    child_hub = make_hub()
    root = MyNode(hub=parent_hub, name="root")
    kid = MyNode(hub=child_hub, name="kid")
    structure, parents = _record_structure_and_parent(parent_hub, root, kid, child_hub)
    child_hub.messages.subscribe(
        on_next=lambda m: (
            root.remove_child(kid)
            if isinstance(m, PropertyChangedMessage)
            and m.property_name == "parent"
            and m.sender is kid
            and kid.parent is root
            else None
        )
    )
    mirror = [n.name for n in root.children]

    root.add_child(kid)

    assert [(m.change, m.affected.name, m.index) for m in structure] == [
        (TreeStructureChange.ADDED, "kid", 0),
        (TreeStructureChange.REMOVED, "kid", 0),
    ], _describe(structure)
    _apply_structure(mirror, structure)
    assert mirror == [n.name for n in root.children]
    assert len(parents) == 2, "two structural calls, each with one Parent message"


# ---------------------------------------------------------------------------
# HIER-053 — A node reports the Component view-model type
# ---------------------------------------------------------------------------


@pytest.mark.conformance("HIER-053")
def test_hier_053_a_node_class_without_a_type_reports_component() -> None:
    """HIER-053: a node whose class declares no type reports COMPONENT."""
    assert "type" not in vars(MyNode)
    assert leaf_node().type is ViewModelType.COMPONENT
