"""Native nodes of the view-model classes (R15.1, R15.2, R5.6), phase 3a.

One test per row of the R15.1 table, with the internal switch on: a computed
over the native node is re-evaluated and announced after the matching change.
The status row also checks one announcement per status transition (R15.2), and
the last tests port the prototype's ``fix-r1`` membership case and check the
lazy storage of R15.1.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.native_support import Probe, Trigger, messages, on_trigger, probe
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import Source, hub_names, services
from vmx._reactive.activation import activate
from vmx._reactive.graph import run_frame
from vmx._reactive.read import read
from vmx.aggregates.aggregate_vm import (
    AggregateVM1,
    AggregateVM2,
    AggregateVM3,
    AggregateVM4,
    AggregateVM5,
    AggregateVM6,
)
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.keyed_composite_vm import KeyedCompositeVM, KeyedRetention
from vmx.groups.group_vm import GroupVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking")


def leaf(hub: MessageHub, name: str) -> ComponentVM:
    return ComponentVM(name=name, **services(hub))


class Tree(HierarchicalVM[str, "Tree"]):
    """A tree node with no factory children; the tests build the tree with add_child."""

    def __init__(self, hub: MessageHub, name: str) -> None:
        super().__init__(name, lambda _node: (), name=name, **services(hub))


# ── Every VM: status and is_constructed ──────────────────────────────────────


def test_r15_1_status_and_is_constructed_follow_every_transition() -> None:
    """R15.1: a computed over ``status`` and ``is_constructed`` follows each transition."""
    hub = MessageHub()
    vm = leaf(hub, "vm")
    watcher = probe(hub, lambda: (vm.status.name, vm.is_constructed))
    names = hub_names(hub)
    vm.construct()
    assert watcher.value == ("CONSTRUCTED", True)
    vm.destruct()
    assert watcher.value == ("DESTRUCTED", False)
    vm.dispose()
    assert watcher.value == ("DISPOSED", False)
    assert names.count("probe.value") == 5


def test_r15_2_status_a_computed_is_announced_once_after_each_transition_of_a_construct() -> None:
    """R15.2: a lifecycle operation is one write per status transition."""
    hub = MessageHub()
    vm = leaf(hub, "vm")
    watcher = probe(hub, lambda: vm.status.name)
    log = messages(hub, "vm", "probe")
    vm.construct()
    assert log == ["vm:CONSTRUCTING", "probe.value", "vm:CONSTRUCTED", "probe.value"]
    assert watcher.value == "CONSTRUCTED"


def test_r15_2_status_a_container_commit_step_publishes_is_constructed_once() -> None:
    """R15.2: the commit step commits the change, and the publication settles and announces it."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", auto_construct_on_add=True, **services(hub))
    container.add(leaf(hub, "row"))
    watcher = probe(hub, lambda: container.is_constructed)
    log = messages(hub, "list", "probe")
    container.construct()
    assert log == ["list:CONSTRUCTING", "list:CONSTRUCTED", "probe.value"]
    assert watcher.value is True


def test_r15_2_status_a_computed_read_after_the_commit_step_agrees_with_the_getter() -> None:
    """R15.2: in the construct hook after the walk, and in an announcement that is flushed later."""
    hub = MessageHub()
    seen: list[tuple[str, str, bool, bool, str]] = []

    class Tagged(CompositeVM[ComponentVM]):
        def record(self, where: str) -> None:
            state = self.status.name, self.is_constructed
            seen.append((where, *state, constructed.value, status.value))

        def _on_construct(self) -> None:
            super()._on_construct()  # the walk ran and committed Constructed, unpublished
            self.record("hook")
            tag(tag="constructing")

    container = Tagged(name="list", auto_construct_on_add=True, **services(hub))
    tag = container._observable(tag="")
    container.add(leaf(hub, "row"))
    constructed = probe(hub, lambda: container.is_constructed, "constructed")
    status = probe(hub, lambda: container.status.name, "status")
    container.property_changed.subscribe(
        lambda name: container.record("flush") if name == "tag" else None
    )
    trigger = Trigger(hub)
    on_trigger(hub, trigger, container.construct)
    log = messages(hub, "list", "constructed")

    trigger.set(go=True)

    state = ("CONSTRUCTED", True, True, "CONSTRUCTED")
    assert seen == [("hook", *state), ("flush", *state)]
    assert log == ["list:CONSTRUCTING", "list.tag", "list:CONSTRUCTED", "constructed.value"]


# ── Every VM: is_current ─────────────────────────────────────────────────────


@pytest.mark.parametrize("read", ["is_current", "can_deselect"])
def test_r15_1_is_current_follows_the_selection(read: str) -> None:
    """R15.1: ``is_current``; ``can_deselect()`` reads the parent's ``current`` (R5.3)."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    a = leaf(hub, "a")
    b = leaf(hub, "b")
    container.add(a)
    container.add(b)
    container.construct()
    watcher = probe(hub, a.can_deselect if read == "can_deselect" else lambda: a.is_current)
    names = hub_names(hub)
    container.select_component(a)
    assert watcher.value is True
    container.select_component(b)
    assert watcher.value is False
    assert names.count("probe.value") == 2


# ── ComponentVMOf and ReadonlyComponentVMOf: model and modeled_hint ──────────


def test_r15_1_model_and_modeled_hint_follow_an_assignment_and_a_republish() -> None:
    """R15.1: the model assignment and the explicit republish commit both nodes."""
    hub = MessageHub()
    doc = ComponentVMOf[list[str]](
        name="doc", model=["a"], modeled_hinter=lambda m: str(len(m)), **services(hub)
    )
    model_reader = probe(hub, lambda: len(doc.model), "model_reader")
    hint_reader = probe(hub, lambda: doc.modeled_hint, "hint_reader")
    names = hub_names(hub)
    doc.model = ["a", "b"]
    assert (model_reader.value, hint_reader.value) == (2, "2")
    assert names == ["doc.model", "doc.modeled_hint", "model_reader.value", "hint_reader.value"]
    names.clear()
    doc.model.append("c")
    doc.republish_model()
    assert model_reader.value == 3
    assert names == ["doc.model", "model_reader.value"]


def test_r15_1_readonly_model_and_modeled_hint_follow_the_republish() -> None:
    """R15.1: the reference never changes; the republish is the publication point."""
    hub = MessageHub()
    rows = ["a"]
    doc = ReadonlyComponentVMOf[list[str]](
        name="doc", model=rows, modeled_hinter=lambda m: "hint", **services(hub)
    )
    watcher = probe(hub, lambda: (len(doc.model), doc.modeled_hint))
    names = hub_names(hub)
    rows.append("b")
    doc.republish_model()
    assert watcher.value == (2, "hint")
    assert names == ["doc.model", "probe.value"]


@pytest.mark.parametrize("readonly", [False, True], ids=["component", "readonly"])
def test_r15_1_the_republish_commits_modeled_hint_too(readonly: bool) -> None:
    """(7): a getter over model state that reads only the hint follows the republish."""
    hub = MessageHub()
    rows = ["a"]
    doc: Any = (ReadonlyComponentVMOf if readonly else ComponentVMOf)(
        name="doc", model=rows, modeled_hinter=lambda _m: "rows", **services(hub)
    )
    watcher = probe(hub, lambda: f"{doc.modeled_hint}:{len(rows)}")
    rows.append("b")
    doc.republish_model()
    assert watcher.value == "rows:2"


# ── CompositeVM: current ─────────────────────────────────────────────────────


def test_r15_1_current_follows_the_selection() -> None:
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    a = leaf(hub, "a")
    container.add(a)
    container.construct()
    watcher = probe(hub, lambda: None if container.current is None else container.current.name)
    names = hub_names(hub)
    container.current = a
    assert watcher.value == "a"
    container.current = None
    assert watcher.value is None
    assert names.count("probe.value") == 2


# ── CompositeVM and GroupVM: the membership ──────────────────────────────────

MEMBERSHIP_READS: dict[str, Callable[[Any, ComponentVM, ComponentVM], Any]] = {
    "count": lambda c, _a, _b: c.count,
    "len": lambda c, _a, _b: len(c),
    "iteration": lambda c, _a, _b: [child.name for child in c],
    "item": lambda c, _a, _b: c[0].name,
    "in": lambda c, _a, b: b in c,
    "snapshot": lambda c, _a, _b: [child.name for child in c.snapshot()],
    "index": lambda c, a, _b: c.index(a),
    "index_of": lambda c, a, _b: c.index_of(a),
    "copy_to": lambda c, _a, _b: _copied(c),
}


def _copied(container: Any) -> list[str | None]:
    target: list[Any] = [None, None, None]
    container.copy_to(target, 0)
    return [None if child is None else child.name for child in target]


@pytest.mark.parametrize("container_type", [CompositeVM, GroupVM], ids=["composite", "group"])
@pytest.mark.parametrize("read", MEMBERSHIP_READS.values(), ids=MEMBERSHIP_READS.keys())
def test_r15_1_the_membership_reads_share_one_node(
    container_type: type[Any], read: Callable[[Any, ComponentVM, ComponentVM], Any]
) -> None:
    """R15.1: every membership read follows a change of the children list."""
    hub = MessageHub()
    container = container_type(name="list", **services(hub))
    a = leaf(hub, "a")
    b = leaf(hub, "b")
    container.add(a)
    watcher = probe(hub, lambda: read(container, a, b))
    before = watcher.value
    names = hub_names(hub)
    container.insert(0, b)
    assert watcher.value == read(container, a, b) != before
    assert names == ["probe.value"]


def test_r15_1_can_select_component_reads_the_membership() -> None:
    """A query over the membership is transparent (R5.3)."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    container.construct()
    row = leaf(hub, "row")
    row.construct()
    watcher = probe(hub, lambda: container.can_select_component(row))
    container.add(row)
    assert watcher.value is True


def test_r15_1_the_keys_of_a_keyed_composite_follow_its_members_and_its_current() -> None:
    """R15.1: ``active_key`` and ``get()`` follow each open, leave and disposal, once per change."""
    hub = MessageHub()
    pages: KeyedCompositeVM[str, ComponentVM] = KeyedCompositeVM(
        "pages", retention=KeyedRetention.RETAIN_ALL, **services(hub)
    )
    pages.construct()
    active = probe(hub, lambda: pages.active_key, "active")
    bridged = probe(hub, lambda: read(pages, "active_key"), "bridged")
    found = probe(hub, lambda: getattr(pages.get("a"), "name", None), "found")
    seen: list[tuple[str, object]] = []

    def record(message: object) -> None:
        for watcher in (active, bridged, found):
            if getattr(message, "sender", None) is watcher:
                seen.append((watcher.name, watcher.value))

    hub.messages.subscribe(record)

    def create(name: str) -> ComponentVM:
        return leaf(hub, name)

    a = pages.open("a", create)
    pages.open("b", create)
    pages.remove(a)
    pages.open("a", create)
    pages.dispose()

    keys = ["a", "b", "a", None]
    assert [value for name, value in seen if name == "active"] == keys
    assert [value for name, value in seen if name == "bridged"] == keys
    assert [value for name, value in seen if name == "found"] == ["a", None, "a", None]


def test_r15_2_a_computed_over_get_is_fresh_after_a_read_before_the_key_changed() -> None:
    """R15.2: the key changes after the children list, and a construct hook reads in between."""
    hub = MessageHub()
    pages: KeyedCompositeVM[str, ComponentVM] = KeyedCompositeVM(
        "pages", retention=KeyedRetention.RETAIN_ALL, **services(hub)
    )
    pages.construct()
    other = CompositeVM[ComponentVM](name="other", auto_construct_on_add=True, **services(hub))
    other.construct()
    found = probe(hub, lambda: "".join(getattr(pages.get(key), "name", "-") for key in "ab"))
    size = probe(hub, lambda: len(pages))
    sizes: list[int] = []
    size.property_changed.subscribe(lambda _: sizes.append(size.value))

    def reading(name: str) -> ComponentVM:
        return ComponentVM(name=name, on_construct=lambda: found.value, **services(hub))

    announced: list[str] = []
    found.property_changed.subscribe(lambda _: announced.append(found.value))
    pages.open("a", reading)
    assert found.value == "a-"
    pages[0] = reading("n")
    assert found.value == "--"
    moved = pages.open("b", reading)
    assert found.value == "-b"
    moved.destruct()
    other.add(moved)  # constructs it again, before the transfer commits
    assert found.value == "--"
    assert announced == ["a-", "--", "-b", "--"]
    assert sizes == [1, 2, 1]  # the commit of the keys announces no count


def test_fix_r1_r15_1_container_count_follows_collection_changes() -> None:
    """``fix-r1`` "R15.1 container membership": ``count`` read directly, without read()."""
    hub = MessageHub()
    rows = CompositeVM[ComponentVM](name="list", **services(hub))

    class Summary(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="summary", **services(hub))
            self._computed("rows")

        @property
        def rows(self) -> str:
            return f"{rows.count} rows"

    summary = Summary()
    activate(summary)
    senders = messages(hub, "summary")
    rows.add(leaf(hub, "row"))
    assert senders == ["summary.rows"]
    assert summary.rows == "1 rows"


# ── AggregateVM1 to AggregateVM6: the slots ──────────────────────────────────

AGGREGATES: list[type[Any]] = [
    AggregateVM1,
    AggregateVM2,
    AggregateVM3,
    AggregateVM4,
    AggregateVM5,
    AggregateVM6,
]


@pytest.mark.parametrize("arity", range(1, 7))
def test_r15_1_aggregate_slots_follow_construct_and_reconstruct(arity: int) -> None:
    """R15.1: ``component_1`` to ``component_6``; the replacement is one write (R15.2)."""
    hub = MessageHub()
    made: list[str] = []

    def factory(slot: int) -> Callable[[], ComponentVM]:
        def make() -> ComponentVM:
            made.append(f"slot{slot}")
            return leaf(hub, f"slot{slot}-{len(made)}")

        return make

    slots = {f"component_{slot}": factory(slot) for slot in range(1, arity + 1)}
    aggregate = AGGREGATES[arity - 1](name="agg", **slots, **services(hub))
    watcher = probe(
        hub,
        lambda: tuple(
            None if slot is None else slot.name
            for slot in (getattr(aggregate, f"component_{index}") for index in range(1, arity + 1))
        ),
    )
    names = hub_names(hub)
    aggregate.construct()
    first = watcher.value
    assert None not in first
    aggregate.reconstruct()
    assert watcher.value != first
    assert names.count("probe.value") == 2
    expected = [f"agg.component_{index}" for index in range(1, arity + 1)]
    assert [name for name in names if name.startswith("agg.")] == expected * 2
    # One write: the computed is announced after the last slot notification.
    assert names.index("probe.value") > names.index(expected[-1])


# ── HierarchicalVM: the tree getters ─────────────────────────────────────────


def _tree(hub: MessageHub) -> dict[str, Tree]:
    """root -> a; b -> c (b is a separate root)."""
    nodes = {name: Tree(hub, name) for name in ("root", "a", "b", "c")}
    nodes["root"].add_child(nodes["a"])
    nodes["b"].add_child(nodes["c"])
    return nodes


def _names(sequence: Any) -> list[str]:
    return [node.name for node in sequence]


TREE_CASES: dict[
    str, tuple[Callable[[dict[str, Tree]], Any], Callable[[dict[str, Tree]], None]]
] = {
    "children": (lambda t: _names(t["root"].children), lambda t: t["root"].add_child(t["b"])),
    "iteration": (lambda t: _names(t["root"]), lambda t: t["root"].add_child(t["b"])),
    "parent": (
        lambda t: None if t["b"].parent is None else t["b"].parent.name,
        lambda t: t["root"].add_child(t["b"]),
    ),
    "depth": (lambda t: t["c"].depth, lambda t: t["root"].add_child(t["b"])),
    "is_root": (lambda t: t["b"].is_root, lambda t: t["root"].add_child(t["b"])),
    "is_leaf": (lambda t: t["a"].is_leaf, lambda t: t["a"].add_child(t["b"])),
    "is_first": (lambda t: t["b"].is_first, lambda t: t["root"].remove_child(t["a"])),
    "is_last": (lambda t: t["a"].is_last, lambda t: t["root"].add_child(t["b"])),
    "path": (lambda t: _names(t["c"].path), lambda t: t["root"].add_child(t["b"])),
    "invalidate": (lambda t: _names(t["root"].children), lambda t: t["root"].invalidate_children()),
}


@pytest.mark.parametrize("case", TREE_CASES.values(), ids=TREE_CASES.keys())
def test_r15_1_hierarchical_getters_follow_structural_changes(
    case: tuple[Callable[[dict[str, Tree]], Any], Callable[[dict[str, Tree]], None]],
) -> None:
    """R15.1: each tree getter is a native node; a structural change commits every changed one."""
    hub = MessageHub()
    tree = _tree(hub)
    if case is TREE_CASES["is_first"]:
        tree["root"].add_child(tree["b"])
    read, change = case
    watcher = probe(hub, lambda: read(tree))
    before = watcher.value
    names = hub_names(hub)
    change(tree)
    assert watcher.value == read(tree) != before
    assert names.count("probe.value") == 1


# ── AsyncResourceVM: state ───────────────────────────────────────────────────


async def test_r15_1_resource_state_follows_each_publication() -> None:
    """R15.1: ``state`` follows Loading, Ready and a reset; each change is announced."""
    hub = MessageHub()
    resource = AsyncResourceVM[str](name="query", loader=_load_ok, **services(hub))
    watcher = probe(hub, lambda: resource.state.status.name)
    names = hub_names(hub)
    seen: list[str] = []
    resource._property_changed_subject.subscribe(
        lambda name: seen.append(watcher.value) if name == "state" else None
    )
    resource.construct()
    await resource.load()
    assert seen == ["LOADING", "READY"]
    resource.reset()
    assert watcher.value == "IDLE"
    assert names.count("probe.value") == 3


async def _load_ok() -> str:
    return "data"


# ── Storage (R15.1) and disposal (R5.6) ──────────────────────────────────────


def test_r15_1_a_property_that_no_frame_read_has_no_node() -> None:
    """R15.1: the table is made at the first read inside a frame; a commit costs one lookup."""
    hub = MessageHub()
    vm = leaf(hub, "vm")
    vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert vm._reactive_state is None
    frame = RecordingFrame()
    run_frame(frame, lambda: vm.status, evaluation=False)
    state = vm._reactive_state
    assert state is not None and state.natives is not None
    assert [node.name for node in frame.sources] == ["status"]
    assert list(state.natives) == ["status"]


def test_r5_6_after_disposed_the_table_is_dropped_and_reads_record_nothing() -> None:
    hub = MessageHub()
    vm = leaf(hub, "vm")
    watcher: Probe = probe(hub, lambda: vm.status.name)
    vm.dispose()
    assert watcher.value == "DISPOSED"
    state = vm._reactive_state
    assert state is not None and state.natives is None
    frame = RecordingFrame()
    run_frame(frame, lambda: vm.status, evaluation=False)
    assert frame.sources == []
    assert state.natives is None


def test_r15_1_a_decorator_reads_the_node_of_its_identity() -> None:
    """Decorators forward every member, so a read reaches the wrapped VM's node."""
    from vmx.forwarding.component import ForwardingComponentVM

    hub = MessageHub()
    doc = ComponentVMOf[int](name="doc", model=1, **services(hub))
    decorator = ForwardingComponentVM[int](doc)
    watcher = probe(hub, lambda: (decorator.model, decorator.status.name))
    decorator.model = 2
    decorator.construct()
    assert watcher.value == (2, "CONSTRUCTED")
    assert doc._reactive_state is not None and decorator._reactive_state is None


def test_r15_1_a_source_read_alongside_a_native_node() -> None:
    """A computed over registered state and a native node follows both."""
    hub = MessageHub()
    source = Source(hub)
    vm = leaf(hub, "vm")
    watcher = probe(hub, lambda: (source.n, vm.is_constructed))
    source.set(n=2)
    vm.construct()
    assert watcher.value == (2, True)


@pytest.mark.parametrize("ending", ["rollback", "dispose"])
def test_r15_2_status_after_the_commit_step_a_rollback_or_a_dispose_commits_is_constructed(
    ending: str,
) -> None:
    """The commit step stores Constructed before it is published; a computed may read it."""
    hub = MessageHub()
    seen: list[bool] = []
    holder: dict[str, Any] = {}

    class Ending(CompositeVM[ComponentVM]):
        def _on_construct(self) -> None:
            super()._on_construct()  # the walk ran and committed Constructed, unpublished
            holder["probe"] = probe(hub, lambda: self.is_constructed)
            seen.append(holder["probe"].value)
            if ending == "rollback":
                raise LookupError("hook failed after the commit step")
            self.dispose()

    container = Ending(name="list", auto_construct_on_add=True, **services(hub))
    container.add(leaf(hub, "row"))
    if ending == "rollback":
        with pytest.raises(LookupError):
            container.construct()
    else:
        container.construct()
    assert seen == [True]
    assert container.is_constructed is False
    assert holder["probe"].value is False
