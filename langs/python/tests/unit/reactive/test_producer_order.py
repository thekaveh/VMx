"""Producer order at the send paths of the view-model classes (R9.8, R15.2), phase 3a.

A view-model's direct send comes after its queued graph announcements. The
tests queue an announcement inside a graph drain (a hub observer of
``trigger.go``), then make the library send. One test per send path: the
helper (the prototype's ``fix-r1`` "R9.8 producer order"), the local-only
raise, the status message (``attack-r1-ordering`` O1 and O1b), the
collection-change sends, each tree send and the resource ``state`` message.
The ordering cases O2 to O4 and OR5 to OR7 follow; O2, OR5 and OR6 use a hub
observer in place of the prototype's effect (#2149 adds effects).
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.native_support import (
    Legacy,
    Trigger,
    describe,
    local,
    messages,
    on_trigger,
    probe,
)
from tests.unit.reactive.vm_support import hub_names, services
from vmx._reactive import graph
from vmx._reactive.activation import activate
from vmx._reactive.graph import QueueEntry
from vmx._reactive.registration import StateWriter
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking")


class Tagged(ComponentVM):
    """State ``tag``: a write of it during a drain queues an announcement of this VM."""

    tag: int

    def __init__(self, hub: MessageHub, name: str) -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(tag=0)


def _during_drain(hub: MessageHub, action: Callable[[], None]) -> list[str]:
    """Run *action* from a hub observer of a trigger write; return every described hub message."""
    trigger = Trigger(hub)
    on_trigger(hub, trigger, action)
    log = messages(hub)
    trigger.set(go=True)
    assert log[0] == "trigger.go"
    return log[1:]


# ── The send paths of step 8 ─────────────────────────────────────────────────


def test_fix_r1_r9_8_a_helper_call_delivers_the_queued_announcements_first() -> None:
    """``fix-r1`` "R9.8 producer order": across producers, in queue order."""
    hub = MessageHub()
    source = Tagged(hub, "source")

    class Mixed(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="mixed", **services(hub))
            self._computed("doubled")

        @property
        def doubled(self) -> int:
            return source.tag * 2

        def ping(self) -> None:
            self._notify_property_changed("ping")

    mixed = Mixed()
    activate(mixed)

    def act() -> None:
        source.set(tag=1)  # settles; the announcements wait in the graph queue
        mixed.ping()  # a direct send of mixed: source.tag and mixed.doubled come first

    assert _during_drain(hub, act) == ["source.tag", "mixed.doubled", "mixed.ping"]


def test_r9_8_a_local_only_raise_delivers_the_queued_announcements_first() -> None:
    hub = MessageHub()
    vm = Tagged(hub, "vm")
    order: list[str] = []
    local(vm, order)

    def act() -> None:
        vm.set(tag=1)
        vm._raise_property_changed("hand")

    _during_drain(hub, act)
    assert order == ["vm:tag", "vm:hand"]


class ReactiveChild(ComponentVM):
    """Writes registered state in ``_on_construct`` (``attack-r1-ordering``)."""

    def __init__(self, hub: MessageHub, name: str = "reactive") -> None:
        super().__init__(name=name, **services(hub))
        self.set: StateWriter = self._observable(ready=False)

    def _on_construct(self) -> None:
        self.set(ready=True)
        super()._on_construct()


class HandChild(ComponentVM):
    """The same view-model, hand-written."""

    def __init__(self, hub: MessageHub, name: str = "hand") -> None:
        super().__init__(name=name, **services(hub))
        self.ready = False

    def _on_construct(self) -> None:
        self.ready = True
        self._notify_property_changed("ready")
        super()._on_construct()


def test_o1_a_status_message_comes_after_the_on_construct_write() -> None:
    """O1, R9.8: the flush before the status assignment and before the status message."""
    hub = MessageHub()
    reactive = ReactiveChild(hub)
    hand = HandChild(hub)

    def act() -> None:
        hand.construct()
        reactive.construct()

    log = _during_drain(hub, act)
    hand_order = [entry for entry in log if entry.startswith("hand")]
    reactive_order = [
        entry.replace("reactive", "hand") for entry in log if entry.startswith("reactive")
    ]
    assert hand_order == ["hand:CONSTRUCTING", "hand.ready", "hand:CONSTRUCTED"]
    assert reactive_order == hand_order


def test_o1b_the_same_construct_at_top_level_keeps_the_order() -> None:
    """O1b, control: the reorder needs an active graph drain."""
    hub = MessageHub()
    reactive = ReactiveChild(hub)
    log = messages(hub, "reactive")
    reactive.construct()
    assert log == ["reactive:CONSTRUCTING", "reactive.ready", "reactive:CONSTRUCTED"]


class TaggedList(CompositeVM[ComponentVM]):
    tag: int

    def __init__(self, hub: MessageHub) -> None:
        super().__init__(name="list", **services(hub))
        self.set: StateWriter = self._observable(tag=0)


def test_r9_8_the_collection_sends_come_after_the_container_announcements() -> None:
    """R9.8: the local event and the hub message of ``deliver_collection_changed``."""
    hub = MessageHub()
    container = TaggedList(hub)
    order: list[str] = []
    local(container, order)
    container.on_collection_changed.subscribe(lambda event: order.append(f"list@{event.action}"))
    rows = probe(hub, lambda: len(container), "rows")
    seen_count: list[int] = []
    # R15.2: the container commits its membership before its flush, so a local observer
    # of the flushed announcement (synchronous, unlike the hub inside a delivery) reads a
    # computed over the membership fresh.
    container._property_changed_subject.subscribe(
        lambda name: seen_count.append(rows.value) if name == "tag" else None
    )

    def act() -> None:
        container.set(tag=1)
        container.add(ComponentVM(name="row", **services(hub)))

    log = _during_drain(hub, act)
    assert [entry for entry in log if entry.startswith("list")] == ["list.tag", "list#add"]
    assert order == ["list:tag", "list@add"]
    assert seen_count == [1]


class Node(HierarchicalVM[str, "Node"]):
    tag: int

    def __init__(self, hub: MessageHub, name: str) -> None:
        super().__init__(name, lambda _node: (), name=name, **services(hub))
        self.set: StateWriter = self._observable(tag=0)


TREE_SENDS: dict[str, tuple[str, Callable[[dict[str, Node]], None], list[str]]] = {
    "add structure": (
        "root",
        lambda t: t["root"].add_child(t["b"]),
        ["root.tag", "root#ADDED", "b.parent"],
    ),
    "add parent": (
        "b",
        lambda t: t["root"].add_child(t["b"]),
        ["root#ADDED", "b.tag", "b.parent"],
    ),
    "remove structure": (
        "root",
        lambda t: t["root"].remove_child(t["a"]),
        ["root.tag", "root#REMOVED", "a.parent"],
    ),
    "remove parent": (
        "a",
        lambda t: t["root"].remove_child(t["a"]),
        ["root#REMOVED", "a.tag", "a.parent"],
    ),
    "invalidate children": (
        "root",
        lambda t: t["root"].invalidate_children(),
        ["root.tag", "root.children"],
    ),
}


@pytest.mark.parametrize("case", TREE_SENDS.values(), ids=TREE_SENDS.keys())
def test_r9_8_each_tree_send_comes_after_the_sender_announcements(
    case: tuple[str, Callable[[dict[str, Node]], None], list[str]],
) -> None:
    hub = MessageHub()
    tree = {name: Node(hub, name) for name in ("root", "a", "b")}
    tree["root"].add_child(tree["a"])
    sender, change, expected = case

    def act() -> None:
        tree[sender].set(tag=1)
        change(tree)

    assert _during_drain(hub, act) == expected


class TaggedResource(AsyncResourceVM[str]):
    tag: int

    def __init__(self, hub: MessageHub) -> None:
        super().__init__(name="res", loader=_load, initial_value="seed", **services(hub))
        self.set: StateWriter = self._observable(tag=0)


async def _load() -> str:
    return "data"


def test_r9_8_the_state_message_comes_after_the_resource_announcements() -> None:
    """R9.8, R15.2: the state commits where it is stored, before the flush of its message."""
    hub = MessageHub()
    resource = TaggedResource(hub)
    resource.construct()
    status = probe(hub, lambda: resource.state.status.name, "status")
    seen: list[str] = []
    resource._property_changed_subject.subscribe(
        lambda name: seen.append(status.value) if name == "tag" else None
    )

    def act() -> None:
        resource.set(tag=1)
        resource.reset()

    log = _during_drain(hub, act)
    assert [entry for entry in log if entry.startswith("res")] == ["res.tag", "res.state"]
    assert seen == ["IDLE"]


def test_r9_8_raise_entries_keep_their_places() -> None:
    """R9.8: a flush delivers announcements only; a raise entry stays for the drain."""
    hub = MessageHub()
    vm = Tagged(hub, "vm")
    legacy = Legacy(hub)
    order: list[str] = []
    hub.messages.subscribe(
        lambda message: order.append(text) if (text := describe(message)) else None
    )
    owner = vm._reactive_state
    assert owner is not None

    def act() -> None:
        graph.enqueue(QueueEntry("raise", owner, "raise", object(), lambda: order.append("raise")))
        vm.set(tag=1)
        legacy.ping()  # not vm: nothing of vm is flushed
        vm._notify_property_changed("ping")

    trigger = Trigger(hub)
    on_trigger(hub, trigger, act)
    trigger.set(go=True)
    assert order == ["trigger.go", "legacy.ping", "vm.tag", "vm.ping", "raise"]


# ── attack-r1-ordering O2 to O4 ──────────────────────────────────────────────


class MixedVM(ComponentVM):
    source: int
    mirror: int
    other: int

    def __init__(self, hub: MessageHub) -> None:
        super().__init__(name="mixed", **services(hub))
        self.set: StateWriter = self._observable(source=0, mirror=0, other=0)
        self.legacy = 0

    def run(self, value: int) -> None:
        """The prototype's effect body: a registered write, then a hand-written send."""
        self.set(mirror=value)
        self.legacy = value
        self._notify_property_changed("legacy")


def _on(hub: MessageHub, sender: object, name: str, action: Callable[[], None]) -> None:
    def observe(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.sender is sender
            and message.property_name == name
        ):
            action()

    hub.messages.subscribe(observe)


def test_o2_a_registered_write_and_a_hand_written_send_keep_statement_order() -> None:
    """O2, with a hub observer of ``source`` in place of the effect."""
    hub = MessageHub()
    vm = MixedVM(hub)
    names = hub_names(hub)
    vm.run(-1)  # the first run, outside a drain
    first_run = list(names)
    names.clear()
    _on(hub, vm, "source", lambda: vm.run(vm.source))
    vm.set(source=1)
    assert first_run == ["mixed.mirror", "mixed.legacy"]
    assert names == ["mixed.source", "mixed.mirror", "mixed.legacy"]


def test_o3_inside_hub_batch_with_a_re_entrant_local_observer_the_hub_keeps_the_local_order() -> (
    None
):
    """O3 (expected to hold)."""
    hub = MessageHub()

    class Pair(ComponentVM):
        a: int
        b: int

        def __init__(self) -> None:
            super().__init__(name="pair", **services(hub))
            self.set: StateWriter = self._observable(a=0, b=0)
            self._computed("total")

        @property
        def total(self) -> int:
            return self.a + self.b

    vm = Pair()
    order: list[str] = []

    def on_local(name: str) -> None:
        order.append(f"pair.{name}")
        if name == "a" and vm.b == 0:
            vm.set(b=1)

    vm.property_changed.subscribe(on_local)
    names = hub_names(hub)
    with hub.batch():
        vm.set(a=1)
        assert names == [], "the hub waits for the batch"
    assert order == ["pair.a", "pair.total", "pair.b", "pair.total"]
    assert names == order


def test_o4_one_write_announces_across_view_models_by_height_then_creation_order() -> None:
    """O4 (expected to hold)."""
    hub = MessageHub()
    settings = Tagged(hub, "settings")

    class Item(ComponentVM):
        def __init__(self, name: str) -> None:
            super().__init__(name=name, **services(hub))
            self._computed("label", "badge")

        @property
        def label(self) -> str:
            return f"{self.name}:{settings.tag}"

        @property
        def badge(self) -> str:
            return self.label.upper()

    second = Item("itemB")
    first = Item("itemA")
    activate(first)
    activate(second)
    names = hub_names(hub)
    settings.set(tag=1)
    assert names == ["settings.tag", "itemB.label", "itemA.label", "itemB.badge", "itemA.badge"]


# ── attack-r2-ordering OR5 to OR7 ────────────────────────────────────────────


def test_or5_an_announcement_settled_during_a_flush_still_precedes_the_send_that_caused_it() -> (
    None
):
    """OR5, R9.8: the end of the flush is found again after each delivery.

    A hub observer of ``source`` runs the effect body; a local observer of
    ``mirror``, which the flush delivers synchronously, writes ``other``.
    """
    hub = MessageHub()
    vm = MixedVM(hub)
    _on(hub, vm, "source", lambda: vm.run(vm.source))
    vm._property_changed_subject.subscribe(
        lambda name: vm.set(other=vm.mirror) if name == "mirror" else None
    )
    names = hub_names(hub)
    vm.set(source=1)
    assert names == ["mixed.source", "mixed.mirror", "mixed.other", "mixed.legacy"]


def test_or5c_control_the_same_body_hand_written_gives_mirror_other_legacy() -> None:
    """OR5c, control: hand-written sends only, outside any delivery."""
    hub = MessageHub()

    class Hand(ComponentVM):
        def __init__(self) -> None:
            super().__init__(name="hand", **services(hub))
            self.mirror = 0
            self.other = 0
            self.legacy = 0

        def set_other(self, value: int) -> None:
            self.other = value
            self._notify_property_changed("other")

        def run(self, value: int) -> None:
            self.mirror = value
            self._notify_property_changed("mirror")
            self.legacy = value
            self._notify_property_changed("legacy")

    vm = Hand()
    _on(hub, vm, "mirror", lambda: vm.set_other(vm.mirror))
    names = hub_names(hub)
    vm.run(1)
    assert names == ["hand.mirror", "hand.other", "hand.legacy"]


def test_or6_producer_order_holds_for_the_user_code_of_a_model_assignment() -> None:
    """OR6, with a hub observer in place of the effect that assigns the model."""
    hub = MessageHub()

    class DocVM(ComponentVMOf[str]):
        title: str

        def __init__(self) -> None:
            super().__init__(
                name="doc", model="a", on_model_changed=self._on_model, **services(hub)
            )
            self.set: StateWriter = self._observable(title="a")
            self.shout = ""

        def _on_model(self, model: str) -> None:
            self.set(title=model)  # registered (migrated)
            self.shout = model.upper()  # hand-written (not migrated yet)
            self._notify_property_changed("shout")

    doc = DocVM()
    names = messages(hub, "doc")

    def assign() -> None:
        doc.model = "b"

    _during_drain(hub, assign)
    assert names == ["doc.model", "doc.title", "doc.shout"]


def test_or7_inside_hub_batch_a_view_model_keeps_statement_order() -> None:
    """OR7 (expected to hold)."""
    hub = MessageHub()
    vm = MixedVM(hub)
    names = hub_names(hub)
    with hub.batch():
        vm.set(source=1)
        vm._notify_property_changed("ping")
        vm.set(other=2)
        assert names == [], "the hub waits for the batch"
    assert names == ["mixed.source", "mixed.ping", "mixed.other"]


def test_r9_6_flush_deliveries_under_a_publication_hold_count_toward_the_drain_bound(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """(12), #3022: a flush under a hold counts for the drain it defers, so a loop stops."""
    from vmx._reactive.development import set_development_diagnostics
    from vmx._reactive.errors import ReactiveOverflowError

    monkeypatch.setattr(graph, "DRAIN_LIMIT", 20)
    set_development_diagnostics(True)
    hub = MessageHub()
    vm = Tagged(hub, "vm")
    writes: list[int] = []

    def keep_writing(name: str) -> None:
        # Bounded, so that the loop ends even without the R9.6 bound.
        if name == "tag" and len(writes) < 60:
            writes.append(vm.tag)
            vm.set(tag=vm.tag + 1)

    vm._property_changed_subject.subscribe(keep_writing)
    with pytest.raises(ReactiveOverflowError):
        with graph.LibraryOperation(hold=True):
            vm.set(tag=1)
            vm._notify_property_changed("ping")
    assert len(writes) == 20


def test_r9_8_the_flush_of_a_status_transition_runs_before_the_status_is_assigned() -> None:
    """(4): the announcements queued before a transition are delivered in its old status."""
    hub = MessageHub()
    vm = Tagged(hub, "vm")
    seen: list[Any] = []
    vm._property_changed_subject.subscribe(
        lambda name: seen.append(vm.status.name) if name == "tag" else None
    )

    def act() -> None:
        vm.set(tag=1)
        vm.construct()

    _during_drain(hub, act)
    assert seen == ["DESTRUCTED"]


def test_r9_8_a_tree_node_sends_nothing_after_its_own_disposed() -> None:
    """(9): the flush before a tree send can dispose the node, which then sends nothing more."""
    hub = MessageHub()
    root = Node(hub, "root")
    child = Node(hub, "a")
    root.add_child(child)
    child._property_changed_subject.subscribe(
        lambda name: child.dispose() if name == "tag" else None
    )

    def act() -> None:
        child.set(tag=1)
        root.remove_child(child)

    log = _during_drain(hub, act)
    assert log == ["root#REMOVED", "a.tag", "a:DISPOSED"]


def test_r9_8_a_tree_node_disposed_before_the_call_still_sends_as_with_the_switch_off() -> None:
    """Only a disposal that the flush causes stops a tree send (#2129 review)."""
    hub = MessageHub()
    root = Node(hub, "root")
    child = Node(hub, "a")
    root.add_child(child)
    child.dispose()
    log = messages(hub, "root", "a")
    root.remove_child(child)
    assert log == ["root#REMOVED", "a.parent"]


def test_r8_3_the_graph_announcement_is_taken_by_the_helper_of_its_own_view_model() -> None:
    """A helper override that first notifies another VM with the same name: that is a send."""
    hub = MessageHub()
    other = Tagged(hub, "other")

    class Echo(ComponentVM):
        n: int

        def __init__(self) -> None:
            super().__init__(name="echo", **services(hub))
            self.set: StateWriter = self._observable(n=0)

        def _notify_property_changed(self, property_name: str) -> None:
            other._notify_property_changed(property_name)  # a direct send of other
            super()._notify_property_changed(property_name)

    echo = Echo()

    def act() -> None:
        echo.set(n=1)  # queued first
        other.set(tag=1)  # queued behind it; other's send of n flushes it

    log = _during_drain(hub, act)
    assert log == ["other.tag", "other.n", "echo.n"]
