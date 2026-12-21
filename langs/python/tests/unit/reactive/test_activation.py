"""Activation (R4.1 to R4.6, R3.9, R3.13): the triggers, the cascade, baselines and memoization.

A port of the prototype's ``activation.test.ts`` with the container part of
"(c, d)" (members are #2144), and every container path of trigger (c): the
composite and group adds and populations, the aggregate slots and the
hierarchical attach and materialization.
"""

from __future__ import annotations

import logging
import sys
from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import (
    Node,
    Reader,
    Source,
    hub_names,
    is_activated,
    local_names,
    node_of,
    services,
    status_name,
)
from vmx._reactive.activation import activate
from vmx._reactive.errors import ReactiveWriteError
from vmx._reactive.graph import run_frame
from vmx.aggregates.aggregate_vm import (
    AggregateVM1,
    AggregateVM2,
    AggregateVM3,
    AggregateVM4,
    AggregateVM5,
    AggregateVM6,
)
from vmx.collections import CollectionChangedEvent
from vmx.components.base import ComponentVMBase
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.groups.group_vm import GroupVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.tree_structure_changed import TreeStructureChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.testing import ManualDispatcher

# ── The triggers (R4.2) ──────────────────────────────────────────────────────


@pytest.mark.parametrize("background", [False, True], ids=["inline", "background"])
def test_r4_2_a_construct_activates_after_constructing_and_before_on_construct(
    background: bool,
) -> None:
    """R4.2 (a), R13.1: after Constructing is published and before ``_on_construct``; silent."""
    hub = MessageHub()
    source = Source(hub)
    dispatcher = ManualDispatcher()
    log: list[str] = []

    class StatusReader(Reader):
        @property
        def twice(self) -> int:
            self.log.append(f"status:{status_name(self)}")
            return self.source.n * 2

    reader = StatusReader(hub, source, log=log, dispatcher=dispatcher, background=background)
    names = hub_names(hub)
    local = local_names(reader)
    source.set(n=2)
    assert names == ["source.n"]
    assert log == []
    names.clear()
    reader.construct()
    assert log == ["status:CONSTRUCTING"] + ([] if background else ["on_construct:reader"])
    dispatcher.flush_background()
    dispatcher.flush_foreground()
    assert log == ["status:CONSTRUCTING", "on_construct:reader"]
    assert reader.status is ConstructionStatus.CONSTRUCTED
    assert names == []
    assert local == ["status", "is_constructed", "status", "is_constructed"]
    source.set(n=3)
    assert names == ["source.n", "reader.twice"]


def test_r4_2_b_the_first_subscription_to_property_changed_activates() -> None:
    """R4.2 (b): a ``property_changed`` subscription activates first; activation is silent."""
    hub = MessageHub()
    source = Source(hub)
    reader = Reader(hub, source)
    names = hub_names(hub)
    source.set(n=5)
    assert names == ["source.n"]
    assert reader.log == []
    seen: list[str] = []
    surface = reader.property_changed
    assert not is_activated(reader), "the property itself is no subscription"
    surface.subscribe(seen.append)
    reader.property_changed.subscribe(seen.append)
    assert reader.log == ["eval:reader:5"]
    assert seen == []
    assert names == ["source.n"]
    source.set(n=6)
    assert names == ["source.n", "source.n", "reader.twice"]
    assert seen == ["twice", "twice"]


def test_r4_2_e_activate_is_idempotent_and_a_no_op_once_disposal_started() -> None:
    """R4.2 (e), R4.3: one baseline however often; a disposed VM is never activated."""
    hub = MessageHub()
    source = Source(hub)
    reader = Reader(hub, source)
    names = hub_names(hub)
    local = local_names(reader)
    activate(reader)
    assert is_activated(reader)
    assert reader.log == ["eval:reader:1"]
    assert names == []
    assert local == []
    activate(reader)
    reader.construct()
    reader.property_changed.subscribe(lambda _name: None)
    assert reader.log == ["eval:reader:1", "on_construct:reader"]
    assert names == []
    other = Reader(hub, source, "other")
    other.dispose()
    activate(other)
    assert not is_activated(other)
    names.clear()
    local.clear()
    source.set(n=2)
    assert names == ["source.n", "reader.twice"]
    assert local == ["twice"]
    assert other.log == []


@pytest.mark.parametrize("kind", ["composite", "group"])
def test_r4_2_d_activation_cascades_to_the_container_children(kind: str) -> None:
    """R4.2 (c, d), R4.1 step 2: children of an activated container activate, also added later.

    The prototype's "(c, d)" case without its members (#2144). Activation of the
    container announces nothing and takes one baseline per child.
    """
    hub = MessageHub()
    source = Source(hub)
    container = _container(kind, hub, [])
    early = Reader(hub, source, "early")
    activate(early)
    child = Reader(hub, source, "child")
    container.add(early)
    container.add(child)
    assert not is_activated(child)
    names = hub_names(hub)
    local = local_names(container) + local_names(child)
    activate(container)
    assert is_activated(container) and is_activated(child)
    assert child.status is ConstructionStatus.DESTRUCTED, "the cascade, not a construct"
    container.property_changed.subscribe(lambda _name: None)
    activate(container)
    assert child.log == ["eval:child:1"]
    assert early.log == ["eval:early:1"], "an activated child takes no second baseline"
    assert names == []
    assert [name for name in local if name not in ("status", "is_constructed")] == []
    added = Reader(hub, source, "added")
    container.add(added)
    source.set(n=10)
    assert names == ["source.n", "early.twice", "child.twice", "added.twice"]
    assert added.twice == 20


@pytest.mark.parametrize("trigger", ["construct", "subscribe", "activate"])
def test_r4_1_each_trigger_evaluates_each_computed_once_and_announces_nothing(
    trigger: str,
) -> None:
    """R4.1, R4.3: a second trigger of any kind takes no second baseline; nothing is announced."""
    hub = MessageHub()
    source = Source(hub)
    reader = Reader(hub, source)
    names = hub_names(hub)
    local = local_names(reader)
    triggers: dict[str, Callable[[], object]] = {
        "construct": reader.construct,
        "subscribe": lambda: reader.property_changed.subscribe(lambda _name: None),
        "activate": lambda: activate(reader),
    }
    triggers[trigger]()
    for fire in triggers.values():
        fire()
    assert [entry for entry in reader.log if entry.startswith("eval")] == ["eval:reader:1"]
    assert names == []
    assert [name for name in local if name not in ("status", "is_constructed")] == []


# ── Baselines (R4.1 step 3, R3.9, R16.3) ─────────────────────────────────────


@pytest.mark.parametrize("trigger", ["activate", "construct"])
def test_r4_1_a_throwing_baseline_leaves_an_error_node_with_no_report_or_announcement(
    trigger: str, caplog: pytest.LogCaptureFixture
) -> None:
    """R4.1 step 3, R16.3: an error node, nothing logged or announced; a recovery is announced."""
    hub = MessageHub()
    source = Source(hub, n=-1)

    class Fragile(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="fragile", **services(hub))
            self._computed("value")

        @property
        def value(self) -> int:
            if source.n < 0:
                raise ValueError("negative")
            return source.n

    vm = Fragile()
    names = hub_names(hub)
    with caplog.at_level(logging.DEBUG, logger="vmx"):
        if trigger == "activate":
            activate(vm)
        else:
            vm.construct()
        assert node_of(vm, "value").error is not None
        with pytest.raises(ValueError, match="negative"):
            _ = vm.value
    assert [record for record in caplog.records if record.name.startswith("vmx")] == []
    assert names == []
    source.set(n=4)
    assert names == ["source.n", "fragile.value"]
    assert vm.value == 4


def test_r3_9_a_computed_evaluates_once_for_many_reads_and_again_after_a_change() -> None:
    """R3.9: memoized; an unrelated write evaluates nothing."""
    hub = MessageHub()
    source = Source(hub)
    unrelated = Source(hub, "unrelated")
    reader = Reader(hub, source)
    activate(reader)
    reader.log.clear()
    for _ in range(5):
        assert reader.twice == 2
    assert reader.log == []
    unrelated.set(n=7)
    assert reader.log == []
    source.set(n=3)
    assert reader.log == ["eval:reader:3"]
    assert reader.twice == 6
    assert reader.log == ["eval:reader:3"]
    frame = RecordingFrame()
    run_frame(frame, lambda: reader.twice, evaluation=True)
    assert frame.sources == [node_of(reader, "twice")], "an edge to the computed node (R5.4)"


def test_r4_1_activation_evaluates_each_computed_once_when_an_earlier_baseline_pulled_it() -> None:
    """R4.1 step 3, R3.9: ``top`` pulls ``low``; ``low`` is not evaluated again."""
    calls: list[str] = []

    class Chain(ComponentVM):
        n: int

        def __init__(self) -> None:
            super().__init__(name="chain", **services())
            self._observable(n=1)
            self._computed("top", "low")

        @property
        def top(self) -> int:
            calls.append("top")
            return self.low + 1

        @property
        def low(self) -> int:
            calls.append("low")
            return self.n

    activate(Chain())
    assert calls == ["top", "low"]


def test_r4_3_a_computed_registered_on_an_activated_vm_takes_its_baseline_at_once() -> None:
    """R4.3: a late ``_computed`` baselines silently, then announces its changes."""
    hub = MessageHub()
    source = Source(hub)

    class Late(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="late", **services(hub))
            self.calls = 0

        @property
        def value(self) -> int:
            self.calls += 1
            return source.n

    vm = Late()
    activate(vm)
    names = hub_names(hub)
    vm._computed("value")
    assert vm.calls == 1
    assert vm.value == 1
    assert vm.calls == 1
    assert names == []
    source.set(n=2)
    assert names == ["source.n", "late.value"]


def test_r3_13_state_registered_on_an_activated_vm_reevaluates_its_computeds() -> None:
    """R3.13: one write: every registered computed evaluates again; changed ones are announced."""
    hub = MessageHub()

    class Grows(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="grows", **services(hub))
            self.calls = 0
            self._computed("described", "constant")

        @property
        def described(self) -> str:
            return f"extra={getattr(self, 'extra', None)}"

        @property
        def constant(self) -> int:
            self.calls += 1
            return 1

        def _on_construct(self) -> None:
            self.set_extra = self._observable(extra=5)

    vm = Grows()
    names = hub_names(hub)
    local = local_names(vm)
    vm.construct()
    assert vm.described == "extra=5"
    assert vm.calls == 2, "the late state re-evaluated both computeds"
    assert names == ["grows.described"]
    assert "described" in local and "constant" not in local
    vm.set_extra(extra=6)
    assert names == ["grows.described", "grows.extra", "grows.described"]


def test_r4_4_a_write_inside_a_baseline_raises_and_leaves_an_error_node() -> None:
    """R4.4, R16.7: a write in a getter raises ``ReactiveWriteError``; the state keeps its value."""

    class Bad(ComponentVM):
        n: int

        def __init__(self) -> None:
            super().__init__(name="bad", **services())
            self.write = self._observable(n=0)
            self._computed("sneaky")

        @property
        def sneaky(self) -> int:
            self.write(n=1)
            return self.n

    vm = Bad()
    activate(vm)
    assert vm.n == 0
    with pytest.raises(ReactiveWriteError):
        _ = vm.sneaky


def test_r4_5_no_baseline_runs_in_a_constructor() -> None:
    """R4.5: a subclass override that reads a subclass field is safe; it runs at construct."""

    class Route(ComponentVM):
        path: str

        def __init__(self, name: str) -> None:
            super().__init__(name=name, **services())
            self._observable(path="/docs")
            self._computed("href")

        @property
        def href(self) -> str:
            return f"?path={self.path}"

    class SearchRoute(Route):
        def __init__(self) -> None:
            super().__init__("search")
            self._filter = {"term": "open"}

        @property
        def href(self) -> str:
            return f"{super().href}&q={self._filter['term']}"

    vm = SearchRoute()
    vm.property_changed  # noqa: B018  # the property alone activates nothing
    assert not is_activated(vm)
    vm.construct()
    assert node_of(vm, "href").error is None
    assert vm.href == "?path=/docs&q=open"


def test_r4_6_a_destructed_vm_keeps_announcing_until_disposed() -> None:
    """R4.6, R5.6: computing continues after destruct; after Disposed, nothing is announced."""
    hub = MessageHub()
    source = Source(hub)
    reader = Reader(hub, source)
    reader.construct()
    reader.destruct()
    assert reader.status is ConstructionStatus.DESTRUCTED
    names = hub_names(hub)
    source.set(n=2)
    assert names == ["source.n", "reader.twice"]
    reader.dispose()
    source.set(n=3)
    assert names == ["source.n", "reader.twice", "source.n"]
    frame = RecordingFrame()
    assert run_frame(frame, lambda: reader.twice, evaluation=True) == 4
    assert frame.sources == []


# ── Trigger (c): containers ──────────────────────────────────────────────────


def _container(kind: str, hub: MessageHub, factory: list[ComponentVMBase]) -> Any:
    children = lambda: list(factory)  # noqa: E731
    if kind == "composite":
        return CompositeVM(name="container", children=children, **services(hub))
    return GroupVM(name="container", children=children, **services(hub))


def _populate(container: Any) -> None:
    """The population path, without the container's construct (R4.2 c, not trigger a)."""
    if isinstance(container, CompositeVM):
        factory = container._children_factory
        assert factory is not None
        container._attach_population(factory())
    else:
        container._populate_children()


_PATHS = ["append", "insert", "setitem", "population", "transfer"]


@pytest.mark.parametrize("kind", ["composite", "group"])
@pytest.mark.parametrize("path", _PATHS)
def test_r4_2_c_a_child_attached_to_an_activated_container_is_activated(
    kind: str, path: str
) -> None:
    """R4.2 (c): append, insert, ``__setitem__``, population and transfer; no construct runs."""
    hub = MessageHub()
    source = Source(hub)
    child = Reader(hub, source, "child")
    factory: list[ComponentVMBase] = [child] if path == "population" else []
    container = _container(kind, hub, factory)
    if path == "setitem":
        container.append(ComponentVM(name="anchor", **services(hub)))
    previous = _container(kind, hub, [])
    if path == "transfer":
        previous.append(child)
    activate(container)
    assert not is_activated(child)
    local = local_names(child)
    if path == "append":
        container.append(child)
    elif path == "transfer":
        container.add(child)
    elif path == "insert":
        container.insert(0, child)
    elif path == "setitem":
        container[0] = child
    else:
        _populate(container)
    assert child in container
    assert child.status is ConstructionStatus.DESTRUCTED, "no construct trigger activated it"
    assert is_activated(child)
    assert child.log == ["eval:child:1"]
    assert local == []
    names = hub_names(hub)
    source.set(n=2)
    assert names == ["source.n", "child.twice"]


@pytest.mark.parametrize("kind", ["composite", "group"])
@pytest.mark.parametrize("path", ["append", "population"])
def test_r4_2_c_a_child_committed_by_an_attach_whose_publication_raises_is_activated(
    kind: str, path: str
) -> None:
    """R4.2 (c): the attach committed, so its child is activated though a publication raised."""
    hub = MessageHub()
    child = Reader(hub, Source(hub), "child")
    container = _container(kind, hub, [child] if path == "population" else [])
    activate(container)

    def fail(_event: CollectionChangedEvent) -> None:
        raise RuntimeError("observer")

    container.on_collection_changed.subscribe(fail)
    with pytest.raises(RuntimeError, match="observer"):
        if path == "append":
            container.add(child)
        else:
            _populate(container)
    assert child in container
    assert is_activated(child)
    assert child.log == ["eval:child:1"]


@pytest.mark.parametrize("kind", ["composite", "group"])
def test_r4_2_c_a_child_attached_to_a_container_that_is_not_activated_stays_unactivated(
    kind: str,
) -> None:
    """R4.2 (c) applies to an activated container only."""
    hub = MessageHub()
    source = Source(hub)
    populated = Reader(hub, source, "populated")
    container = _container(kind, hub, [populated])
    child = Reader(hub, source, "child")
    container.add(child)
    _populate(container)
    assert not is_activated(child)
    assert not is_activated(populated)
    assert child.log == populated.log == []


@pytest.mark.parametrize("kind", ["composite", "group"])
def test_r4_2_c_the_construct_population_activates_before_the_children_construct(
    kind: str,
) -> None:
    """R4.2 (a, c, d): a container's construct activates it, then its population and children."""
    hub = MessageHub()
    source = Source(hub)
    log: list[str] = []
    first = Reader(hub, source, "first", log=log)
    second = Reader(hub, source, "second", log=log)
    container = _container(kind, hub, [first, second])
    container.construct()
    assert container.status is ConstructionStatus.CONSTRUCTED
    assert log == [
        "eval:first:1",
        "on_construct:first",
        "eval:second:1",
        "on_construct:second",
    ]
    names = hub_names(hub)
    source.set(n=2)
    assert names == ["source.n", "first.twice", "second.twice"]


_AGGREGATES: dict[int, Any] = {
    1: AggregateVM1,
    2: AggregateVM2,
    3: AggregateVM3,
    4: AggregateVM4,
    5: AggregateVM5,
    6: AggregateVM6,
}


@pytest.mark.parametrize("arity", sorted(_AGGREGATES))
def test_r4_2_c_the_populated_slots_of_an_aggregate_activate_before_their_construct(
    arity: int,
) -> None:
    """R4.2 (c): each slot replacement counts as an addition; every arity."""
    hub = MessageHub()
    source = Source(hub)
    log: list[str] = []

    def on_message(message: object) -> None:
        if (
            isinstance(message, ConstructionStatusChangedMessage)
            and message.status is ConstructionStatus.CONSTRUCTING
        ):
            log.append(f"constructing:{message.sender_name}")

    hub.messages.subscribe(on_message)

    def slot(index: int) -> Callable[[], Reader]:
        return lambda: Reader(hub, source, f"s{index}", log=log)

    slots = {f"component_{index}": slot(index) for index in range(1, arity + 1)}
    aggregate = _AGGREGATES[arity](name="agg", **slots, **services(hub))
    aggregate.construct()
    assert aggregate.status is ConstructionStatus.CONSTRUCTED
    for index in range(1, arity + 1):
        assert log.index(f"eval:s{index}:1") < log.index(f"constructing:s{index}"), index
    assert [entry for entry in log if entry.startswith("eval")] == [
        f"eval:s{index}:1" for index in range(1, arity + 1)
    ]
    names = hub_names(hub)
    source.set(n=2)
    assert names == ["source.n"] + [f"s{index}.twice" for index in range(1, arity + 1)]


def test_r4_2_c_a_reconstruct_activates_the_new_slots_also_when_an_old_slot_fails_to_dispose() -> (
    None
):
    """R4.2 (c): the slots committed before the old slot's disposal error are activated."""
    hub = MessageHub()
    source = Source(hub)
    built: list[Reader] = []

    class Failing(Reader):
        def _on_dispose(self) -> None:
            raise RuntimeError("old slot")

    def build() -> Reader:
        reader = Failing(hub, source, f"s{len(built)}")
        built.append(reader)
        return reader

    aggregate: AggregateVM1[Reader] = AggregateVM1(name="agg", component_1=build, **services(hub))
    aggregate.construct()
    with pytest.raises(RuntimeError, match="old slot"):
        aggregate.reconstruct()
    assert aggregate.component_1 is built[1]
    assert is_activated(built[1])
    assert built[1].log == ["eval:s1:1"]


def test_r4_1_the_cascade_order_of_an_aggregate_is_its_components() -> None:
    """R4.1 step 2: an aggregate's cascade visits ``components()`` in slot order."""
    hub = MessageHub()
    source = Source(hub)
    aggregate: AggregateVM2[Reader, Reader] = AggregateVM2(
        name="agg",
        component_1=lambda: Reader(hub, source, "a"),
        component_2=lambda: Reader(hub, source, "b"),
        **services(hub),
    )
    assert list(aggregate._reactive_children()) == []
    aggregate.construct()
    assert list(aggregate._reactive_children()) == aggregate.components()


# ── Trigger (c): hierarchical nodes ──────────────────────────────────────────


@pytest.mark.parametrize("path", ["add_child", "reparent_child", "attach_many"])
def test_r4_2_c_a_child_added_or_reparented_under_an_activated_node_is_activated(
    path: str,
) -> None:
    """R4.2 (c): ``add_child``, ``reparent_child`` (a transfer) and ``attach_many``."""
    hub = MessageHub()
    source = Source(hub)
    root = Node(hub, source, "root")
    other = Node(hub, source, "other")
    child = Node(hub, source, "child")
    if path == "reparent_child":
        other.add_child(child)
    activate(root)
    assert not is_activated(child)
    if path == "attach_many":
        root.attach_many([child], key_of=lambda node: node.name, parent_key_of=lambda _node: None)
    else:
        getattr(root, path)(child)
    assert child.parent is root
    assert is_activated(child)
    assert child.log == ["eval:child"]
    assert not is_activated(other)


def test_r4_2_c_a_child_that_materializes_under_an_activated_node_is_activated_at_once() -> None:
    """R4.2 (c), R4.1 step 2: the cascade visits only materialized children; materialization
    activates them."""
    hub = MessageHub()
    source = Source(hub)
    leaves: list[Node] = []

    def kids(node: Node) -> list[Node]:
        leaf = Node(hub, source, f"{node.name}.leaf")
        leaves.append(leaf)
        return [leaf]

    root = Node(hub, source, "root", kids)
    activate(root)
    assert leaves == [], "the cascade materializes nothing"
    assert not root.is_children_materialized
    (leaf,) = root.children
    assert is_activated(leaf)
    assert leaf.log == ["eval:root.leaf"]
    assert not leaf.is_children_materialized
    names = hub_names(hub)
    source.set(n=2)
    assert names == ["source.n", "root.twice", "root.leaf.twice"]


def test_r4_2_c_a_getter_that_reads_prebuilt_children_activates_them_in_its_baseline() -> None:
    """R4.2 (c), R5.7: a computed reads ``children`` first, in its baseline; nothing raises.

    The children are made outside the frame: a factory that makes view-models
    that register would register inside the frame, which raises (R3.3, R16.7).
    """
    hub = MessageHub()
    source = Source(hub)
    factory_calls: list[str] = []
    made: dict[str, list[Node]] = {}

    class Counting(Node):
        def __init__(self, name: str) -> None:
            super().__init__(hub, source, name, self._kids)
            self._computed("summary")

        def _kids(self, node: Node) -> list[Node]:
            factory_calls.append(node.name)
            return made.get(node.name, [])

        @property
        def summary(self) -> str:
            return f"{len(self.children)} children, {self.twice}"

    made["root"] = [Counting("a"), Counting("b")]
    root = Counting("root")
    root.construct()
    assert node_of(root, "summary").error is None
    assert root.summary == "2 children, 2"
    assert factory_calls == ["root", "a", "b"]
    children: list[Any] = list(root.children)
    for child in children:
        assert is_activated(child)
        assert node_of(child, "summary").error is None
        assert child.summary == "0 children, 2"


def test_r4_2_c_a_baseline_that_reads_the_parents_children_does_not_materialize_again() -> None:
    """R4.2 (c): a child's baseline reads its parent's ``children`` during materialization."""
    hub = MessageHub()
    source = Source(hub)
    calls: list[str] = []

    class Sibling(Node):
        def __init__(self, name: str) -> None:
            super().__init__(hub, source, name)
            self._computed("siblings")

        @property
        def siblings(self) -> int:
            parent = self.parent
            return 0 if parent is None else len(parent.children)

    def kids(node: Node) -> list[Node]:
        calls.append(node.name)
        return [Sibling("a"), Sibling("b")]

    root = Node(hub, source, "root", kids)
    activate(root)
    children = root.children
    assert calls == ["root"]
    assert [child.siblings for child in children] == [2, 2]  # type: ignore[attr-defined]
    assert all(node_of(child, "siblings").error is None for child in children)


def test_r4_1_the_cascade_over_a_deep_hierarchy_does_not_recurse_per_level() -> None:
    """R4.1 step 2, ADR-0247 D3: an explicit stack; a chain deeper than the recursion limit."""
    hub = MessageHub()
    source = Source(hub)
    depth = sys.getrecursionlimit() + 200
    root = Node(hub, source, "root")
    node = root
    chain = [root]
    for index in range(depth):
        child = Node(hub, source, f"n{index}")
        node.add_child(child)
        chain.append(child)
        node = child
    assert not any(is_activated(link) for link in chain)
    activate(root)
    assert all(is_activated(link) for link in chain)
    assert chain[-1].log == [f"eval:n{depth - 1}"]


def test_r4_1_baselines_run_children_then_decorators_then_the_container() -> None:
    """R4.1 steps 2 and 3, R3.8: the cascade order, then the container's own baselines."""
    from vmx.forwarding.composite import ForwardingCompositeVM

    hub = MessageHub()
    source = Source(hub)
    log: list[str] = []

    class Container(CompositeVM[Reader]):
        def __init__(self) -> None:
            super().__init__(name="container", **services(hub))
            self._computed("total")

        @property
        def total(self) -> int:
            log.append("eval:container")
            return source.n

    class Decorated(ForwardingCompositeVM[Reader]):
        def __init__(self, wrapped: Container) -> None:
            super().__init__(wrapped)
            self._computed("shown")

        @property
        def shown(self) -> int:
            log.append("eval:decorator")
            return source.n

    container = Container()
    container.add(Reader(hub, source, "first", log=log))
    container.add(Reader(hub, source, "second", log=log))
    decorator = Decorated(container)
    activate(container)
    assert log == ["eval:first:1", "eval:second:1", "eval:decorator", "eval:container"]
    assert is_activated(decorator)


# ── R3.4, R4.3: deferred container disposal ──────────────────────────────────


@pytest.mark.parametrize("kind", ["composite", "group"])
def test_r3_4_a_dispose_deferred_by_a_transaction_releases_registrations_at_once(
    kind: str,
) -> None:
    """R3.4, R4.3, R13.3 step 1: disposal starts at the call, though the transaction defers it."""
    hub = MessageHub()
    source = Source(hub)
    container = _container(kind, hub, [])

    class Probe(ComponentVM):
        @property
        def value(self) -> int:
            return source.n

    seen: dict[str, Any] = {}

    def during(event: CollectionChangedEvent) -> None:
        if event.action != "add" or seen:
            return
        container.dispose()
        seen["status"] = container.status
        seen["writer"] = container._observable(late=1)
        seen["signal"] = container._signal(1)
        activate(container)
        seen["activated"] = is_activated(container)

    container.on_collection_changed.subscribe(during)
    child = Probe(name="child", **services(hub))
    container.add(child)
    assert seen["status"] is not ConstructionStatus.DISPOSED, "the dispose was deferred"
    assert seen["activated"] is False
    seen["writer"](late=2)
    signal = seen["signal"]
    signal.value = 5
    assert signal.value == 1
    assert "late" not in vars(type(container))
    assert container._reactive_state is None
    assert container.status is ConstructionStatus.DISPOSED


@pytest.mark.parametrize("base", [CompositeVM, GroupVM], ids=["composite", "group"])
def test_r4_6_an_activated_container_keeps_announcing_until_it_publishes_disposed(
    base: Any,
) -> None:
    """R4.6, R6.2: writes are accepted and announced until Disposed, also while disposal runs."""
    hub = MessageHub()

    class Counted(base):
        tally: int

        def __init__(self) -> None:
            super().__init__(name="container", **services(hub))
            self.write = self._observable(tally=0)
            self._computed("doubled")

        @property
        def doubled(self) -> int:
            return self.tally * 2

    container = Counted()
    activate(container)
    names = hub_names(hub)

    class Child(ComponentVM):
        def _on_dispose(self) -> None:
            container.write(tally=1)

    container.add(Child(name="child", **services(hub)))
    container.dispose()
    assert names == ["container.tally", "container.doubled"]
    container.write(tally=2)
    assert names == ["container.tally", "container.doubled"]


@pytest.mark.parametrize("kind", ["composite", "group"])
def test_r4_3_the_cascade_skips_a_child_whose_disposal_started(kind: str) -> None:
    """R4.3: a disposed child stays a member, and the container's cascade does not activate it."""
    hub = MessageHub()
    source = Source(hub)
    container = _container(kind, hub, [])
    gone = Reader(hub, source, "gone")
    kept = Reader(hub, source, "kept")
    container.add(gone)
    container.add(kept)
    gone.dispose()
    activate(container)
    assert gone in container.snapshot()
    assert not is_activated(gone)
    assert gone.log == []
    assert kept.log == ["eval:kept:1"]


def test_r5_7_the_children_factory_runs_untracked() -> None:
    """R5.7: what the factory reads is no dependency of the computed that reads ``children``."""
    hub = MessageHub()
    source = Source(hub)
    factory_input = Source(hub, "factory_input")
    made = [Node(hub, source, "a")]

    class Counting(Node):
        def __init__(self) -> None:
            super().__init__(hub, source, "root", self._kids)
            self.counts = 0
            self._computed("count")

        def _kids(self, _node: Node) -> list[Node]:
            return made[: factory_input.n]

        @property
        def count(self) -> int:
            self.counts += 1
            return len(self.children)

    root = Counting()
    activate(root)
    assert root.count == 1
    assert root.counts == 1
    factory_input.set(n=0)
    assert root.counts == 1, "the factory's read was not recorded"
    assert [node.name for node in node_of(root, "count").sources] == ["count:invalidate"]


class _Interrupt(BaseException):
    """Not an ``Exception``: a baseline does not catch it (R16.1)."""


def test_r4_2_a_an_interrupted_activation_rolls_the_construct_back() -> None:
    """R4.2 (a): an interrupt in a baseline leaves no VM stuck in Constructing."""
    armed = [True]

    class Fragile(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="fragile", **services())
            self._computed("value")

        @property
        def value(self) -> int:
            if armed[0]:
                raise _Interrupt
            return 1

    vm = Fragile()
    with pytest.raises(_Interrupt):
        vm.construct()
    assert vm.status is ConstructionStatus.DESTRUCTED
    armed[0] = False
    vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert vm.value == 1


def test_r4_2_a_an_interrupted_activation_rolls_the_reconstruct_back() -> None:
    """R4.2 (a), R3.8: an interrupt in a late decorator's baseline at reconstruct rolls back."""
    from vmx.components.component_vm import ComponentVMOf
    from vmx.forwarding.component import ForwardingComponentVM

    hub = MessageHub()
    wrapped: ComponentVMOf[int] = ComponentVMOf(name="wrapped", model=1, **services(hub))
    wrapped.construct()
    armed = [True]

    class Interrupting(ForwardingComponentVM[int]):
        def __init__(self) -> None:
            super().__init__(wrapped)
            self._computed("value")

        @property
        def value(self) -> int:
            if armed[0]:
                raise _Interrupt
            return 1

    Interrupting()
    with pytest.raises(_Interrupt):
        wrapped.reconstruct()
    assert wrapped.status is ConstructionStatus.DESTRUCTED
    armed[0] = False
    wrapped.construct()
    assert wrapped.status is ConstructionStatus.CONSTRUCTED


def test_r4_2_c_a_hierarchical_child_whose_attach_publication_raises_is_activated() -> None:
    """R4.2 (c): ``add_child`` committed the child, so it is activated though its send raised."""

    class RaisingHub(MessageHub):
        def send(self, message: Any) -> None:
            super().send(message)
            if isinstance(message, TreeStructureChangedMessage):
                raise RuntimeError("tree send")

    hub = RaisingHub()
    source = Source(hub)
    root = Node(hub, source, "root")
    child = Node(hub, source, "child")
    activate(root)
    with pytest.raises(RuntimeError, match="tree send"):
        root.add_child(child)
    assert child.parent is root
    assert is_activated(child)
    assert child.log == ["eval:child"]
