"""Library operations of the view-model classes (R5.7, R5.8, R15.2, R16.7), phase 3a.

With the internal switch on, every lifecycle call and library mutation of the
view-model classes raises ``ReactiveWriteError`` inside a computed getter before
it changes anything, and the computed enters error state. The four resource
intents are coroutine functions: a call inside a getter only makes a coroutine.
A publication inside a frame delivers, commits nothing and is reported (R16.7);
deliveries run untracked (R5.8, the prototype's ``fix-r1`` "R5.7 and R5.8"
cases). Native commits inside an evaluation wait for its end, and a mutation
inside an open batch settles when the batch closes (R15.2). With the switch off,
nothing of this applies.
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Coroutine
from functools import partial
from typing import Any

import pytest

from tests.unit.reactive.native_support import (
    Legacy,
    Probe,
    Trigger,
    describe,
    messages,
    on_trigger,
    probe,
)
from tests.unit.reactive.support import RecordingFrame
from tests.unit.reactive.vm_support import Source, hub_names, node_of, services
from vmx._reactive import native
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
from vmx.collections import reconcile
from vmx.collections.observable_list import ObservableList
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.keyed_composite_vm import KeyedCompositeVM
from vmx.forwarding.component import ForwardingComponentVM
from vmx.forwarding.composite import ForwardingCompositeVM
from vmx.groups.group_vm import GroupVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM


def leaf(hub: MessageHub, name: str) -> ComponentVM:
    return ComponentVM(name=name, **services(hub))


class Tree(HierarchicalVM[str, "Tree"]):
    def __init__(self, hub: MessageHub, name: str) -> None:
        super().__init__(name, lambda _node: (), name=name, **services(hub))


async def _never() -> str:
    raise AssertionError("the loader is never called")


# ── The operations of step 6 (a) and (b) ─────────────────────────────────────
# Each case builds its target and returns the operation and a snapshot of the
# state that the operation would change.

Case = tuple[Callable[[], object], Callable[[], object]]


def _lifecycle(hub: MessageHub, name: str) -> Case:
    vm = leaf(hub, "vm")
    if name != "construct":
        vm.construct()
    return getattr(vm, name), lambda: vm.status


def _decorated(hub: MessageHub, name: str) -> Case:
    doc = ComponentVMOf[int](name="doc", model=1, **services(hub))
    decorator = ForwardingComponentVM[int](doc)
    if name != "construct":
        decorator.construct()
    return getattr(decorator, name), lambda: doc.status


def _container_dispose(container_type: type[Any], hub: MessageHub) -> Case:
    container = container_type(name="list", **services(hub))
    container.add(leaf(hub, "row"))
    container.construct()
    return container.dispose, lambda: (container.status, [row.status for row in container])


def _aggregate_dispose(hub: MessageHub, arity: int) -> Case:
    types = [AggregateVM1, AggregateVM2, AggregateVM3, AggregateVM4, AggregateVM5, AggregateVM6]
    slots = {
        f"component_{slot}": (lambda slot=slot: leaf(hub, f"slot{slot}"))
        for slot in range(1, arity + 1)
    }
    aggregate: Any = types[arity - 1](name="agg", **slots, **services(hub))
    aggregate.construct()
    return aggregate.dispose, lambda: (aggregate.status, aggregate.component_1.status)


def _selection(hub: MessageHub, name: str, decorated: bool = False) -> Case:
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    row = leaf(hub, "row")
    container.add(row)
    container.construct()
    if name == "deselect":
        container.select_component(row)
    target: Any = ForwardingComponentVM[None](row) if decorated else row  # type: ignore[arg-type]
    return getattr(target, name), lambda: container.current


def _composite(hub: MessageHub, operation: str, container_type: type[Any] = CompositeVM) -> Case:
    container = container_type(name="list", **services(hub))
    a = leaf(hub, "a")
    b = leaf(hub, "b")
    extra = leaf(hub, "extra")
    container.add(a)
    container.add(b)
    container.construct()
    calls: dict[str, Callable[[], object]] = {
        "add": lambda: container.add(extra),
        "append": lambda: container.append(extra),
        "insert": lambda: container.insert(0, extra),
        "remove": lambda: container.remove(a),
        "remove_at": lambda: container.remove_at(0),
        "__setitem__": lambda: container.__setitem__(0, extra),
        "__delitem__": lambda: container.__delitem__(0),
        "clear": container.clear,
        "move": lambda: container.move(0, 1),
        "batch_update": container.batch_update,
        "reconcile": lambda: reconcile(
            container,
            [b.name],
            item_key=lambda name: name,
            child_key=lambda row: row.name,
            create=lambda name: leaf(hub, name),
        ),
    }
    if container_type is CompositeVM:
        calls["current setter"] = lambda: setattr(container, "current", a)
        calls["select_component"] = lambda: container.select_component(a)
        calls["deselect_component"] = lambda: container.deselect_component(b)
        container.select_component(b)
    return calls[operation], lambda: (
        container.snapshot(),
        container._batch_depth,
        getattr(container, "_current", None),
    )


def _decorated_composite(hub: MessageHub) -> Case:
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    decorator = ForwardingCompositeVM[ComponentVM](container)
    return lambda: decorator.add(leaf(hub, "row")), container.snapshot


def _keyed_composite(hub: MessageHub, operation: str) -> Case:
    pages = KeyedCompositeVM[str, ComponentVM]("pages", **services(hub))
    pages.construct()
    pages.open("a", lambda name: leaf(hub, name))
    created: list[str] = []

    def create(name: str) -> ComponentVM:
        created.append(name)
        return leaf(hub, name)

    calls: dict[str, Callable[[], object]] = {
        "open": lambda: pages.open("b", create),
        "close": lambda: pages.close("a"),
    }
    return calls[operation], lambda: (pages.snapshot(), pages._current, tuple(created))


def _model(hub: MessageHub, operation: str) -> Case:
    doc = ComponentVMOf[int](name="doc", model=1, **services(hub))
    readonly = ReadonlyComponentVMOf[int](name="ro", model=1, **services(hub))
    decorator = ForwardingComponentVM[int](doc)
    calls: dict[str, Callable[[], object]] = {
        "model setter": lambda: setattr(doc, "model", 2),
        "decorator model setter": lambda: setattr(decorator, "model", 2),
        "republish_model": doc.republish_model,
        "readonly republish_model": readonly.republish_model,
        "decorator republish_model": decorator.republish_model,
    }
    return calls[operation], lambda: doc.model


def _tree(hub: MessageHub, operation: str) -> Case:
    root = Tree(hub, "root")
    a = Tree(hub, "a")
    b = Tree(hub, "b")
    root.add_child(a)
    other = Tree(hub, "other")
    other.add_child(b)
    calls: dict[str, Callable[[], object]] = {
        "add_child": lambda: root.add_child(Tree(hub, "new")),
        "remove_child": lambda: root.remove_child(a),
        "reparent_child": lambda: root.reparent_child(b),
        "attach_many": lambda: root.attach_many(
            [Tree(hub, "x")], key_of=lambda node: node.name, parent_key_of=lambda _node: None
        ),
        "invalidate_children": root.invalidate_children,
        "invalidate_subtree": root.invalidate_subtree,
    }
    return calls[operation], lambda: (
        [node.name for node in root.materialized_subtree()],
        root.is_children_materialized,
    )


def _activation(hub: MessageHub) -> Case:
    fresh = leaf(hub, "fresh")
    return lambda: activate(fresh), lambda: fresh._reactive_activated


def _resource(hub: MessageHub, operation: str) -> Case:
    resource = AsyncResourceVM[str](
        name="res", loader=_never, initial_value="seed", **services(hub)
    )
    resource.construct()
    return getattr(resource, operation), lambda: resource.state


_CONTAINER_OPERATIONS = (
    "add",
    "append",
    "insert",
    "remove",
    "remove_at",
    "__setitem__",
    "__delitem__",
    "clear",
    "move",
    "batch_update",
    "reconcile",
)
_SELECTION_OPERATIONS = ("current setter", "select_component", "deselect_component")
_MODEL_OPERATIONS = (
    "model setter",
    "decorator model setter",
    "republish_model",
    "readonly republish_model",
    "decorator republish_model",
)
_TREE_OPERATIONS = (
    "add_child",
    "remove_child",
    "reparent_child",
    "attach_many",
    "invalidate_children",
    "invalidate_subtree",
)
_LIFECYCLE_CALLS = ("construct", "destruct", "reconstruct", "dispose")

CASES: dict[str, Callable[[MessageHub], Case]] = {}
# (a) lifecycle calls, the decorators' included, and the dispose overrides
for _name in _LIFECYCLE_CALLS:
    CASES[_name] = partial(_lifecycle, name=_name)
    CASES[f"decorator {_name}"] = partial(_decorated, name=_name)
CASES["composite dispose"] = partial(_container_dispose, CompositeVM)
CASES["group dispose"] = partial(_container_dispose, GroupVM)
for _arity in range(1, 7):
    CASES[f"aggregate{_arity} dispose"] = partial(_aggregate_dispose, arity=_arity)
CASES["activate"] = _activation
# (b) library mutations
for _name in ("select", "deselect"):
    CASES[_name] = partial(_selection, name=_name)
    CASES[f"decorator {_name}"] = partial(_selection, name=_name, decorated=True)
for _name in (*_CONTAINER_OPERATIONS, *_SELECTION_OPERATIONS):
    CASES[f"composite {_name}"] = partial(_composite, operation=_name)
CASES["decorator composite add"] = _decorated_composite
for _name in ("open", "close"):
    CASES[f"keyed composite {_name}"] = partial(_keyed_composite, operation=_name)
for _name in _CONTAINER_OPERATIONS:
    CASES[f"group {_name}"] = partial(_composite, operation=_name, container_type=GroupVM)
for _name in _MODEL_OPERATIONS:
    CASES[_name] = partial(_model, operation=_name)
for _name in _TREE_OPERATIONS:
    CASES[f"tree {_name}"] = partial(_tree, operation=_name)
for _name in ("cancel", "reset"):
    CASES[f"resource {_name}"] = partial(_resource, operation=_name)


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("build", CASES.values(), ids=CASES.keys())
def test_r5_7_refuse_a_library_operation_inside_a_computed(
    build: Callable[[MessageHub], Case],
) -> None:
    """R5.7, R16.7: the operation raises before it changes anything; the computed fails."""
    hub = MessageHub()
    operation, snapshot = build(hub)
    before = snapshot()
    sent = messages(hub)
    meddler = probe(hub, operation, "meddler")
    with pytest.raises(ReactiveWriteError):
        _ = meddler.value
    assert isinstance(node_of(meddler, "value").error, ReactiveWriteError)
    assert snapshot() == before
    assert sent == []


def test_fix_r1_r5_7_a_composite_add_inside_a_computed_raises_before_it_changes_anything(
    native_tracking: None,
) -> None:
    """``fix-r1`` "R5.7 and R5.8" first case, with ``CompositeVM.add`` (#2134 owns the rest)."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))

    class Meddler(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="meddler", **services(hub))
            self._computed("meddle")

        @property
        def meddle(self) -> bool:
            container.add(leaf(hub, "row"))
            return True

    meddler = Meddler()
    activate(meddler)
    with pytest.raises(ReactiveWriteError):
        _ = meddler.meddle
    assert len(container) == 0


# ── (c) Coroutine functions ──────────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking")
@pytest.mark.parametrize("intent", ["load", "reload", "refresh", "ensure_loaded"])
def test_coroutine_an_intent_called_inside_a_computed_changes_nothing(intent: str) -> None:
    """(c): the intents stay coroutine functions; a call inside a getter only makes a coroutine."""
    hub = MessageHub()
    resource = AsyncResourceVM[str](name="res", loader=_never, **services(hub))
    resource.construct()
    made: list[Coroutine[Any, Any, None]] = []

    def call() -> str:
        coroutine = getattr(resource, intent)()
        made.append(coroutine)
        return resource.state.status.name

    watcher = probe(hub, call)
    assert watcher.value == "IDLE"
    for coroutine in made:
        coroutine.close()
    assert resource.state.status.name == "IDLE"
    assert resource._operation is None


# ── R16.7: a publication inside an evaluation frame ──────────────────────────


def test_r16_7_a_helper_call_inside_a_frame_delivers_commits_nothing_and_is_reported(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    hub = MessageHub()
    doc = ComponentVMOf[int](name="doc", model=1, **services(hub))
    reader = probe(hub, lambda: doc.model, "reader")
    names = hub_names(hub)

    def republish_inside() -> int:
        doc._notify_property_changed("model")
        return 0

    notifier = Probe(hub, republish_inside, "notifier")
    evaluations = reader.evaluations
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        activate(notifier)
    assert names == ["doc.model"], "the helper delivered"
    assert reader.evaluations == evaluations, "it committed nothing"
    records = [record for record in caplog.records if record.levelno == logging.ERROR]
    assert len(records) == 1
    assert records[0].exc_info is not None and isinstance(
        records[0].exc_info[1], ReactiveWriteError
    )


def test_r16_7_a_graph_announcement_that_a_flush_in_a_frame_delivers_is_not_reported(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """(8): the flush of a helper call in a frame delivers a graph announcement: not reported."""
    hub = MessageHub()
    trigger = Trigger(hub)
    source = Source(hub)
    names = hub_names(hub)

    def ping_in_frame() -> int:
        source._notify_property_changed("ping")
        return 1

    def during_drain() -> None:
        source.set(n=5)  # queued: the drain is active
        frame = RecordingFrame()
        run_frame(frame, ping_in_frame, evaluation=True)

    on_trigger(hub, trigger, during_drain)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        trigger.set(go=True)
    assert names == ["trigger.go", "source.n", "source.ping"]
    errors = [record for record in caplog.records if record.levelno == logging.ERROR]
    assert len(errors) == 1


# ── R5.8: deliveries run untracked ───────────────────────────────────────────


def test_r5_8_an_observer_reads_during_a_helper_delivery_add_nothing_to_the_computed(
    native_tracking: None,
) -> None:
    """``fix-r1`` "R5.7 and R5.8" second case: a computed calls another VM's helper."""
    hub = MessageHub()
    other = Source(hub, "other")
    legacy = Legacy(hub)

    def observe(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.sender is legacy:
            _ = other.n

    hub.messages.subscribe(observe)
    runs: list[int] = []

    def bump() -> int:
        runs.append(1)
        legacy.bump()
        return legacy.count

    host = probe(hub, bump, "host")  # the helper call in the getter is reported (R16.7)
    other.set(n=2)
    assert len(runs) == 1, "the observer's read is not the computed's dependency"
    assert [node.name for node in node_of(host, "value").sources] == ["value:invalidate"]


def test_r5_8_a_direct_hub_send_from_a_frame_delivers_untracked(native_tracking: None) -> None:
    """(5): a direct send of user code inside a frame: the hub delivery runs untracked."""
    hub = MessageHub()
    other = Source(hub, "other")

    def read_other(_message: object) -> None:
        _ = other.n

    hub.messages.subscribe(read_other)
    frame = RecordingFrame()
    run_frame(
        frame,
        lambda: hub.send(
            PropertyChangedMessage.create(sender=other, sender_name="x", property_name="y")
        ),
        evaluation=False,
    )
    assert frame.sources == []


# ── R15.2: deferred commits and batches ──────────────────────────────────────


def test_r15_2_native_commits_inside_an_evaluation_are_committed_when_it_returns(
    native_tracking: None,
) -> None:
    """(1): a lazy factory that a computed calls commits the hydrated children's nodes later."""
    hub = MessageHub()
    child = Tree(hub, "child")

    class Lazy(HierarchicalVM[str, "Lazy"]):
        def __init__(self) -> None:
            super().__init__("lazy", lambda _node: [child], name="lazy", **services(hub))  # type: ignore[list-item]

    lazy = Lazy()
    parent_reader = probe(
        hub, lambda: None if child.parent is None else child.parent.name, "parent_reader"
    )
    assert parent_reader.value is None
    names = hub_names(hub)
    count_reader = probe(hub, lambda: len(lazy.children), "count_reader")
    assert count_reader.value == 1
    assert parent_reader.value == "lazy"
    assert names == ["parent_reader.value"]


def test_r15_2_a_materialization_in_a_settle_commits_its_deferred_nodes_into_that_settle(
    native_tracking: None,
) -> None:
    """(1): a computed that a settle evaluates materializes children; their nodes join it."""
    hub = MessageHub()
    child = Tree(hub, "child")
    gate = Source(hub, "gate", n=0)

    class Lazy(HierarchicalVM[str, "Lazy"]):
        def __init__(self) -> None:
            super().__init__("lazy", lambda _node: [child], name="lazy", **services(hub))  # type: ignore[list-item]

    lazy = Lazy()
    parent_reader = probe(
        hub, lambda: None if child.parent is None else child.parent.name, "parent_reader"
    )

    def count() -> int:
        if not gate.n:
            # An error before the change, so that its new value needs no comparison.
            raise LookupError("closed")
        return len(lazy.children)

    count_reader = probe(hub, count, "count_reader")
    names = hub_names(hub)
    gate.set(n=1)  # the settle evaluates count_reader, which materializes the children
    # One settle, by height then creation order: the deferred commit joined it.
    assert names == ["gate.n", "parent_reader.value", "count_reader.value"]
    assert (count_reader.value, parent_reader.value) == (1, "lazy")


def test_r15_2_a_mutation_inside_an_open_batch_keeps_reads_fresh_and_settles_at_its_end(
    native_tracking: None,
) -> None:
    """(2): the commits of a batched mutation settle when the outermost batch closes."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    watcher = probe(hub, lambda: len(container))
    names = hub_names(hub)
    with container.batch_update():
        with container.batch_update():
            container.add(leaf(hub, "a"))
            container.add(leaf(hub, "b"))
            assert watcher.value == 2, "a read inside the batch is fresh"
        assert names == []
    assert names == ["probe.value"]


def test_r15_2_a_reconcile_settles_once(native_tracking: None) -> None:
    """The changes of the call settle when its batch closes, and its reads are untracked."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    container.add(leaf(hub, "a"))
    watcher = probe(hub, lambda: "".join(row.name for row in container))
    assert watcher.value == "a"
    names = hub_names(hub)

    reconcile(
        container,
        "xyz",
        item_key=lambda name: name,
        child_key=lambda row: row.name,
        create=lambda name: leaf(hub, name),
    )

    assert watcher.value == "xyz"
    assert names == ["probe.value"]


def test_r15_2_a_write_inside_an_open_batch_settles_the_commits_before_it(
    native_tracking: None,
) -> None:
    hub = MessageHub()
    source = Source(hub)
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    watcher = probe(hub, lambda: len(container))
    names = hub_names(hub)
    with container.batch_update():
        container.add(leaf(hub, "a"))
        source.set(n=9)
        assert names == ["source.n", "probe.value"]
    assert watcher.value == 1
    assert names == ["source.n", "probe.value"]


@pytest.mark.parametrize(
    ("hub_batch_outside", "expected"), [(False, "1 rows 2"), (True, "2 rows 2")]
)
def test_r7_2_r9_4_a_view_that_a_hub_batch_reaches_inside_a_list_batch_keeps_what_it_read(
    native_tracking: None, hub_batch_outside: bool, expected: str
) -> None:
    """The view reads the title only when the hub delivers its announcement.

    A value that is back at its settled value when the outermost batch closes is
    not announced again. With the hub batch outside, the view reads after it.
    """
    hub: MessageHub[Any] = MessageHub()
    rows: ObservableList[str] = ObservableList()
    rows.replace_all(["a", "b"])
    gate = Source(hub, "filter")
    title = probe(hub, lambda: f"{len(rows)} rows {gate.n}", "title")
    shown: list[str] = []

    def show(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.sender is title:
            shown.append(title.value)

    hub.messages.subscribe(show)

    def first() -> None:
        gate.set(n=2)
        rows.remove_at(-1)

    if hub_batch_outside:
        with hub.batch(), rows.batch_update():
            first()
            rows.append("c")
    else:
        with rows.batch_update():
            with hub.batch():
                first()
            rows.append("c")
    assert shown[-1] == expected
    assert title.value == "2 rows 2"


def test_r7_2_a_view_that_reads_inside_a_list_batch_must_read_again_when_it_is_undone(
    native_tracking: None,
) -> None:
    hub = MessageHub()
    items: ObservableList[str] = ObservableList()
    contents = probe(hub, lambda: list(items))
    names = hub_names(hub)
    with items.batch_update():
        items.append("a")
        shown = contents.value
        items.clear()
    assert (shown, contents.value) == (["a"], [])
    assert names == []


# ── The switch off ───────────────────────────────────────────────────────────


@pytest.mark.usefixtures("native_tracking_off")
def test_switch_off_no_native_dependency_and_no_refusal() -> None:
    """§7.3: with the switch off, a library property is no node and nothing is refused."""
    assert native.active is False
    hub = MessageHub()
    vm = leaf(hub, "vm")
    container = CompositeVM[ComponentVM](name="list", **services(hub))

    class Reader(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="reader", **services(hub))
            self.evaluations = 0
            self._computed("value")

        @property
        def value(self) -> str:
            self.evaluations += 1
            if not len(container):
                container.add(leaf(hub, "row"))
            return vm.status.name

    reader = Reader()
    activate(reader)
    assert len(container) == 1, "the add inside the computed is not refused"
    assert reader.value == "DESTRUCTED"
    vm.construct()
    assert reader.value == "DESTRUCTED", "no native dependency: the memoized value stays"
    assert reader.evaluations == 1
    assert "_reactive_state" not in vars(vm)
    assert "_reactive_state" not in vars(container)


@pytest.mark.usefixtures("native_tracking_off")
def test_switch_off_a_lifecycle_call_inside_a_computed_runs() -> None:
    hub = MessageHub()
    vm = leaf(hub, "vm")

    def construct() -> str:
        vm.construct()
        return vm.status.name

    watcher = probe(hub, construct)
    assert watcher.value == "CONSTRUCTED"
    assert vm.status is ConstructionStatus.CONSTRUCTED


# ── R16.10: where a failure of the drain of a library operation goes ─────────


def _failing_probe(hub: MessageHub, read: Callable[[], Any]) -> Any:
    """A probe whose local observer of its announcement raises."""
    watcher = probe(hub, read)

    def fail(name: str) -> None:
        if name == "value":
            raise RuntimeError("dependent observer failed")

    watcher._property_changed_subject.subscribe(fail)
    return watcher


def test_r16_10_a_status_transition_sends_its_drain_failure_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """A failing dependent observer neither fails nor rolls back a construct."""
    hub = MessageHub()
    vm = leaf(hub, "vm")
    _failing_probe(hub, lambda: vm.status.name)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED
    failures = [record for record in caplog.records if record.exc_info is not None]
    assert len(failures) == 2  # one per status transition


def test_r16_10_a_resource_reset_sends_its_drain_failure_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    hub = MessageHub()
    resource = AsyncResourceVM[str](
        name="res", loader=_never, initial_value="seed", **services(hub)
    )
    resource.construct()
    _failing_probe(hub, lambda: resource.state.status.name)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        resource.reset()
    assert resource.state.status.name == "IDLE"
    assert [
        record.getMessage()
        for record in caplog.records
        if record.name == "vmx._reactive.graph" and record.exc_info is not None
    ] == ["The drain of a library publication raised"]


def test_r16_10_a_container_mutation_raises_the_failure_of_its_drain(native_tracking: None) -> None:
    """Other library operations raise the first failure of their drain, after the change."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    _failing_probe(hub, lambda: len(container))
    with pytest.raises(RuntimeError, match="dependent observer failed"):
        container.add(leaf(hub, "row"))
    assert len(container) == 1


# ── R15.2: one write per library mutation ────────────────────────────────────


def test_r15_2_a_selection_move_is_announced_after_its_messages_and_callback(
    native_tracking: None,
) -> None:
    """A selection move is one write: its dependents settle after ``on_current_changed``.

    The destruct clear moves the selection with no other library operation around
    the move's own.
    """
    hub = MessageHub()
    order: list[str] = []
    container = CompositeVM[ComponentVM](
        name="list",
        on_current_changed=lambda _value: order.append("callback"),
        **services(hub),
    )
    row = leaf(hub, "row")
    container.add(row)
    container.construct()
    container.select_component(row)
    watcher = probe(hub, lambda: container.current is None)
    log = messages(hub, "list", "row", "probe")

    def record(message: object) -> None:
        text = describe(message)
        if text is not None:
            order.append(text)

    hub.messages.subscribe(record)
    container.destruct()
    assert watcher.value is True
    assert log[:4] == ["list:DESTRUCTING", "row.is_current", "list.current", "probe.value"]
    assert order.index("callback") < order.index("probe.value")


def test_r15_2_a_population_is_one_write(native_tracking: None) -> None:
    """The population of a construct settles once, after its collection messages."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](
        name="list",
        children=lambda: [leaf(hub, "row1"), leaf(hub, "row2")],
        **services(hub),
    )
    watcher = probe(hub, lambda: len(container))
    log = messages(hub, "list", "probe")
    container.construct()
    assert watcher.value == 2
    assert log == ["list:CONSTRUCTING", "list#add", "list#add", "probe.value", "list:CONSTRUCTED"]


def test_r19_11_a_held_drain_keeps_the_bound_owner_of_the_first_write(
    native_tracking: None, monkeypatch: pytest.MonkeyPatch
) -> None:
    """R15.2, R19.11: a second write under a publication hold does not rebind the drain."""
    from tests.unit.reactive.support import GateOwner
    from vmx._reactive import graph
    from vmx._reactive.graph import LibraryOperation, ReactiveNode, write_sources

    monkeypatch.setattr(graph, "DRAIN_LIMIT", 5)
    quiet = GateOwner("Quiet(q)", development_diagnostics=False)
    loud = GateOwner("Loud(l)", development_diagnostics=True)
    first = ReactiveNode("state", quiet, "first", 0)
    looping = ReactiveNode("state", loud, "looping", 0)
    first.publish = lambda: None
    runs: list[int] = []

    def again() -> None:
        # A bounded loop: without the bound of a development owner it ends at 12 runs.
        if len(runs) < 12:
            runs.append(looping.value)
            write_sources([(looping, looping.value + 1)])

    looping.publish = again
    with LibraryOperation(hold=True):
        write_sources([(first, 1)])
        write_sources([(looping, 1)])
    assert len(runs) == 12, "the drain is bound to the first write's owner, whose bound is off"


# ── Coverage of the remaining paths ──────────────────────────────────────────


def test_r9_8_a_send_delivers_the_queued_announcements_of_its_decorators_first(
    native_tracking: None,
) -> None:
    """R9.8, R3.8: a decorator announces through the wrapped VM, so its flush comes too."""
    from vmx.forwarding.component import ForwardingComponentVM

    hub = MessageHub()
    doc = ComponentVMOf[int](name="doc", model=1, **services(hub))

    class Decorated(ForwardingComponentVM[int]):
        def __init__(self) -> None:
            super().__init__(doc)
            self.set: Any = self._observable(note=0)

    decorator = Decorated()

    def act() -> None:
        decorator.set(note=1)  # queued, owned by the decorator's record
        doc._notify_property_changed("ping")

    trigger = Trigger(hub)
    on_trigger(hub, trigger, act)
    names = hub_names(hub)
    trigger.set(go=True)
    assert names == ["trigger.go", "doc.note", "doc.ping"]


def test_r5_7_a_lifecycle_call_inside_a_tracking_frame_runs_untracked(
    native_tracking: None,
) -> None:
    """R5.7: outside an evaluation, a lifecycle call is not refused and records nothing."""
    hub = MessageHub()
    source = Source(hub)

    class Reading(ComponentVM):
        def _on_construct(self) -> None:
            _ = source.n  # a hook's read is no dependency of the caller's frame
            super()._on_construct()

    vm = Reading(name="vm", **services(hub))
    frame = RecordingFrame()
    run_frame(frame, vm.construct, evaluation=False)
    assert vm.status is ConstructionStatus.CONSTRUCTED
    assert frame.sources == []


def test_r7_3_the_error_of_a_library_operation_wins_over_the_failure_of_its_drain(
    native_tracking: None,
) -> None:
    from vmx._reactive.graph import LibraryOperation

    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    watcher = probe(hub, lambda: len(container))

    def fail(name: str) -> None:
        if name == "value":
            raise RuntimeError("drain failure")

    watcher._property_changed_subject.subscribe(fail)
    with pytest.raises(LookupError, match="body"):
        with LibraryOperation():
            container.add(leaf(hub, "row"))
            raise LookupError("body")
    assert len(container) == 1


def test_r15_2_a_failure_in_the_drain_of_deferred_commits_goes_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """The evaluation that deferred the commits has returned: the failure is logged."""
    hub = MessageHub()
    child = Tree(hub, "child")

    class Lazy(HierarchicalVM[str, "Lazy"]):
        def __init__(self) -> None:
            super().__init__("lazy", lambda _node: [child], name="lazy", **services(hub))  # type: ignore[list-item]

    lazy = Lazy()
    parent_reader = probe(hub, lambda: child.parent is None, "parent_reader")

    def fail(name: str) -> None:
        if name == "value":
            raise RuntimeError("dependent observer failed")

    parent_reader._property_changed_subject.subscribe(fail)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        count_reader = probe(hub, lambda: len(lazy.children), "count_reader")
    assert count_reader.value == 1
    assert parent_reader.value is False
    assert any(
        record.exc_info is not None and isinstance(record.exc_info[1], RuntimeError)
        for record in caplog.records
    )


# ── Review regressions (#2129) ───────────────────────────────────────────────


def test_r15_2_a_batch_whose_mutations_emit_nothing_still_settles_at_its_close(
    native_tracking: None,
) -> None:
    """An empty clear, and an add that fails and is undone, leave no open epoch."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", auto_construct_on_add=True, **services(hub))
    container.construct()
    watcher = probe(hub, lambda: len(container))

    class Failing(ComponentVM):
        def _on_construct(self) -> None:
            raise LookupError("construct failed")

    with container.batch_update():
        container.clear()
        with pytest.raises(LookupError):
            container.add(Failing(name="bad", **services(hub)))
    assert watcher.value == 0
    # The autouse fixture then checks that the graph is idle: no open epoch is left.


def _failing_dependent(hub: MessageHub, read: Callable[[], Any]) -> None:
    watcher = probe(hub, read, "dependent")

    def fail(name: str) -> None:
        if name == "value":
            raise RuntimeError("dependent observer failed")

    watcher._property_changed_subject.subscribe(fail)


def test_r16_10_a_population_sends_its_drain_failure_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """A failing observer of a dependent fails no construct of a container."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](
        name="list", children=lambda: [leaf(hub, "row")], **services(hub)
    )
    _failing_dependent(hub, lambda: len(container))
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        container.construct()
    assert container.status is ConstructionStatus.CONSTRUCTED
    assert [row.status for row in container] == [ConstructionStatus.CONSTRUCTED]


def test_r16_10_an_aggregate_slot_replacement_sends_its_drain_failure_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    hub = MessageHub()
    aggregate = AggregateVM1[ComponentVM](
        name="agg", component_1=lambda: leaf(hub, "slot"), **services(hub)
    )
    _failing_dependent(hub, lambda: aggregate.component_1 is None)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        aggregate.construct()
    assert aggregate.status is ConstructionStatus.CONSTRUCTED


def test_r16_10_a_materialization_in_a_plain_getter_sends_its_drain_failure_to_the_stream(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """Getters stay transparent: a plain read of ``children`` raises no drain failure."""
    hub = MessageHub()
    child = Tree(hub, "child")

    class Lazy(HierarchicalVM[str, "Lazy"]):
        def __init__(self) -> None:
            super().__init__("lazy", lambda _node: [child], name="lazy", **services(hub))  # type: ignore[list-item]

    lazy = Lazy()
    _failing_dependent(hub, lambda: child.parent is None)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        assert len(lazy.children) == 1


def test_r16_10_a_selection_move_from_a_hook_sends_its_drain_failure_to_the_stream_fed_route(
    native_tracking: None, caplog: pytest.LogCaptureFixture
) -> None:
    """The destruct clear moves the selection inside the destruct hook."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    row = leaf(hub, "row")
    container.add(row)
    container.construct()
    container.select_component(row)
    _failing_dependent(hub, lambda: container.current is None)
    with caplog.at_level(logging.ERROR, logger="vmx._reactive"):
        container.destruct()
    assert container.status is ConstructionStatus.DESTRUCTED


@pytest.mark.parametrize("on", [False, True], ids=["switch_off", "switch_on"])
def test_r15_2_library_sends_still_call_the_overridable_methods(on: bool) -> None:
    """Overrides of append, remove_at and the helpers run with the switch on as with it off."""
    saved = native.active
    native._set_native_tracking(on)
    try:
        hub = MessageHub()
        calls: list[str] = []

        class MyList(CompositeVM[ComponentVM]):
            def append(self, item: ComponentVM) -> None:
                calls.append("append")
                super().append(item)

        class MyGroup(GroupVM[ComponentVM]):
            def remove_at(self, index: int) -> None:
                calls.append("remove_at")
                super().remove_at(index)

        class Doc(ComponentVMOf[int]):
            def _notify_property_changed(self, property_name: str) -> None:
                calls.append(f"notify {property_name}")
                super()._notify_property_changed(property_name)

            def _raise_property_changed(self, property_name: str) -> None:
                calls.append(f"raise {property_name}")
                super()._raise_property_changed(property_name)

        MyList(name="list", **services(hub)).add(leaf(hub, "row"))
        group = MyGroup(name="group", **services(hub))
        group.add(leaf(hub, "row"))
        del group[0]
        doc = Doc(name="doc", model=1, **services(hub))
        doc.model = 2
        doc.construct()
        assert calls == [
            "append",
            "remove_at",
            "notify model",
            "raise status",
            "raise is_constructed",
            "raise status",
            "raise is_constructed",
        ]
    finally:
        native._set_native_tracking(saved)


def test_r15_2_a_deferred_commit_of_the_changed_set_check_settles_when_the_settle_ends(
    native_tracking: None,
) -> None:
    """A user equality that the changed-set check calls materializes children (contrived)."""
    from vmx._reactive.graph import change

    hub = MessageHub()
    child = Tree(hub, "child")

    class Lazy(HierarchicalVM[str, "Lazy"]):
        def __init__(self) -> None:
            super().__init__("lazy", lambda _node: [child], name="lazy", **services(hub))  # type: ignore[list-item]

    lazy = Lazy()

    calls: list[int] = []

    def materializing_equality(a: Any, b: Any) -> bool:
        calls.append(1)
        if len(calls) == 3:  # the changed-set check, after the two writes' own checks
            _ = lazy.children
        return bool(a == b)

    class Holder(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="holder", **services(hub))
            self.set: Any = self._observable({"s": materializing_equality}, s=0)

    holder = Holder()
    parent_reader = probe(hub, lambda: child.parent is None, "parent_reader")
    names = hub_names(hub)
    with change():
        holder.set(s=1)
        holder.set(s=0)  # back to an equal value: the check compares the snapshot and 0
    assert len(calls) == 3
    assert names == ["parent_reader.value"]
    assert parent_reader.value is False


async def test_r5_7_refuse_cancel_of_a_loading_resource_inside_a_computed(
    native_tracking: None,
) -> None:
    """``cancel()`` from Loading, where it would change the state, is refused."""
    import asyncio

    hub = MessageHub()
    gate: asyncio.Future[str] = asyncio.get_running_loop().create_future()

    async def load() -> str:
        return await gate

    resource = AsyncResourceVM[str](name="res", loader=load, **services(hub))
    resource.construct()
    task = asyncio.ensure_future(resource.load())
    await asyncio.sleep(0)
    assert resource.state.status.name == "LOADING"
    meddler = probe(hub, resource.cancel, "meddler")
    with pytest.raises(ReactiveWriteError):
        _ = meddler.value
    assert resource.state.status.name == "LOADING"
    gate.set_result("data")
    await task
    assert resource.state.status.name == "READY"


def test_r15_2_the_raises_of_a_status_transition_commit_nothing_more(
    native_tracking: None,
) -> None:
    """A hub observer of the status message reads the computed; the raises do not dirty it."""
    hub = MessageHub()
    vm = leaf(hub, "vm")
    watcher = Probe(hub, lambda: vm.status.name)
    activate(watcher)

    def observe(message: object) -> None:
        if getattr(message, "sender", None) is vm:
            _ = watcher.value

    hub.messages.subscribe(observe)
    evaluations = watcher.evaluations
    vm.construct()
    assert watcher.evaluations == evaluations + 2  # one per status transition


def test_r15_2_the_helper_sends_of_a_selection_move_commit_nothing_more(
    native_tracking: None,
) -> None:
    """Observers of each message of the move read the computed; it is evaluated once."""
    hub = MessageHub()
    container = CompositeVM[ComponentVM](name="list", **services(hub))
    a = leaf(hub, "a")
    b = leaf(hub, "b")
    container.add(a)
    container.add(b)
    container.construct()
    container.select_component(a)
    watcher = Probe(hub, lambda: (container.current is b, a.is_current, b.is_current))
    activate(watcher)

    def observe(message: object) -> None:
        if getattr(message, "sender", None) in (container, a, b):
            _ = watcher.value

    hub.messages.subscribe(observe)
    evaluations = watcher.evaluations
    container.select_component(b)
    assert watcher.value == (True, False, True)
    assert watcher.evaluations == evaluations + 1
