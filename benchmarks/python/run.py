"""VMx Python benchmark harness.

Method and report format: docs/content/performance-methodology.md. Run from
the repository root with the Python flavor's environment:

    uv run --project langs/python python benchmarks/python/run.py --out report.json
"""

from __future__ import annotations

import argparse
import gc
import json
import os
import platform
import statistics
import subprocess
import sys
import time
import tracemalloc
from collections.abc import Callable
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from reactivex import operators as ops
from reactivex.subject import BehaviorSubject

import vmx
from vmx import (
    ComponentVMOf,
    CompositeVM,
    HierarchicalVM,
    MessageHub,
    NullDispatcher,
    ObservableList,
    PropertyChangedMessage,
    from_one,
    from_two,
    when_property_changed,
)
from vmx.tree import walk

ROOT = Path(__file__).resolve().parents[2]


@dataclass
class Case:
    id: str
    params: dict[str, Any]
    ops: int
    setup: Callable[[], dict[str, Any]]
    run: Callable[[dict[str, Any]], None]
    teardown: Callable[[dict[str, Any]], None] = lambda state: None
    samples: list[float] = field(default_factory=list)


def parse_slowdown() -> dict[str, int]:
    """VMX_BENCH_SLOWDOWN="case-id=iterations" adds a fixed spin per operation.

    Case ids contain "=" themselves, so the count follows the last one.
    """
    slowdown: dict[str, int] = {}
    for entry in filter(None, os.environ.get("VMX_BENCH_SLOWDOWN", "").split(",")):
        case_id, _, iterations = entry.rpartition("=")
        if not case_id or not iterations.isdigit():
            raise SystemExit(f"VMX_BENCH_SLOWDOWN entry {entry!r} is not case-id=iterations")
        slowdown[case_id] = int(iterations)
    return slowdown


SLOWDOWN = parse_slowdown()


def spinner(case_id: str) -> Callable[[], None]:
    iterations = SLOWDOWN.get(case_id, 0)
    if iterations == 0:
        return lambda: None

    def spin() -> None:
        total = 0
        for index in range(iterations):
            total = (total + index) % 1_000_003

    return spin


def lcg(seed: int) -> Callable[[], int]:
    state = seed & 0xFFFFFFFF

    def next_value() -> int:
        nonlocal state
        state = (state * 1664525 + 1013904223) & 0xFFFFFFFF
        return state

    return next_value


SENDER = object()
MESSAGE = PropertyChangedMessage(SENDER, "bench", "value")


def subscribe(hub: MessageHub[Any], count: int) -> list[Any]:
    return [hub.messages.subscribe(lambda _message: None) for _ in range(count)]


def release(state: dict[str, Any]) -> None:
    for subscription in state.get("subscriptions", []):
        subscription.dispose()
    if "vm" in state:
        state["vm"].dispose()
    state["hub"].dispose()


def send_case(subscribers: int, messages: int) -> Case:
    case_id = f"hub.send/subscribers={subscribers}"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        return {"hub": hub, "subscriptions": subscribe(hub, subscribers), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        send, spin = state["hub"].send, state["spin"]
        for _ in range(messages):
            send(MESSAGE)
            spin()

    return Case(
        case_id, {"subscribers": subscribers, "messages": messages}, messages, setup, run, release
    )


def filtered_case(senders: int, messages: int) -> Case:
    """Send to one of *senders* sender-scoped helper subscriptions (spec/03 §7.2)."""
    case_id = f"hub.filtered/senders={senders}"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        owners = [object() for _ in range(senders)]
        subscriptions = [
            when_property_changed(hub, owner, "value").subscribe(lambda _message: None)
            for owner in owners
        ]
        message = PropertyChangedMessage(owners[senders // 2], "bench", "value")
        return {
            "hub": hub,
            "subscriptions": subscriptions,
            "message": message,
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        send, message, spin = state["hub"].send, state["message"], state["spin"]
        for _ in range(messages):
            send(message)
            spin()

    return Case(case_id, {"senders": senders, "messages": messages}, messages, setup, run, release)


def observer_case(mode: str, messages: int) -> Case:
    case_id = f"hub.observer/{mode}"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        subscriptions = []
        if mode == "active":
            seen: list[str] = []

            def observe(message: Any) -> None:
                seen.append(type(message).__name__)
                if len(seen) > 1024:
                    seen.clear()

            subscriptions.append(hub.messages.subscribe(observe))
        return {"hub": hub, "subscriptions": subscriptions, "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        send, spin = state["hub"].send, state["spin"]
        for _ in range(messages):
            send(MESSAGE)
            spin()

    return Case(case_id, {"mode": mode, "messages": messages}, messages, setup, run, release)


def batch_case(batch_size: int, messages: int) -> Case:
    case_id = f"hub.batch/size={batch_size}"
    batches = max(1, round(messages / batch_size))

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        return {"hub": hub, "subscriptions": subscribe(hub, 1), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        hub, spin = state["hub"], state["spin"]
        for _ in range(batches):
            with hub.batch():
                for _ in range(batch_size):
                    hub.send(MESSAGE)
                    spin()

    params = {"batch_size": batch_size, "batches": batches, "subscribers": 1}
    return Case(case_id, params, batches * batch_size, setup, run, release)


def property_case(assignments: int, seed: int, idle_components: int = 0) -> Case:
    """Assign ``assignments`` seeded models to one view-model.

    With ``idle_components``, setup also creates that many view-models on the same
    hub, never constructed, so the case shows what idle view-models cost a send.
    """
    case_id = (
        "property.set"
        if idle_components == 0
        else f"property.set/idle_components={idle_components}"
    )

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        vm = ComponentVMOf.create(name="bench", model=0, hub=hub, dispatcher=NullDispatcher())
        idle = [
            ComponentVMOf.create(name=f"idle{index}", model=0, hub=hub, dispatcher=NullDispatcher())
            for index in range(idle_components)
        ]
        next_value = lcg(seed)
        values = [index * 2 + next_value() % 2 + 1 for index in range(assignments)]
        return {
            "hub": hub,
            "vm": vm,
            "idle": idle,
            "values": values,
            "subscriptions": subscribe(hub, 1),
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        vm, spin = state["vm"], state["spin"]
        for value in state["values"]:
            vm.model = value
            spin()

    def teardown(state: dict[str, Any]) -> None:
        for vm in state["idle"]:
            vm.dispose()
        release(state)

    params: dict[str, Any] = {"assignments": assignments, "subscribers": 1}
    if idle_components:
        params["idle_components"] = idle_components
    return Case(case_id, params, assignments, setup, run, teardown)


def collection_case(operation: str, length: int, total_ops: int) -> Case:
    case_id = f"collection.{operation}/size={length}"
    repetitions = max(1, round(total_ops / length))

    def setup() -> dict[str, Any]:
        return {"spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        spin = state["spin"]
        for _ in range(repetitions):
            items: ObservableList[int] = ObservableList()
            for index in range(length):
                if operation == "push":
                    items.append(index)
                else:
                    items.insert(0, index)
                spin()

    params = {"operation": operation, "size": length, "repetitions": repetitions}
    return Case(case_id, params, repetitions * length, setup, run)


def lifecycle_case(cycles: int) -> Case:
    case_id = "lifecycle.construct_dispose"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        return {"hub": hub, "subscriptions": subscribe(hub, 1), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        hub, spin, dispatcher = state["hub"], state["spin"], NullDispatcher()
        for cycle in range(cycles):
            vm = ComponentVMOf.create(name="cycle", model=cycle, hub=hub, dispatcher=dispatcher)
            vm.construct()
            vm.dispose()
            spin()

    return Case(case_id, {"cycles": cycles}, cycles, setup, run, release)


def tree_walk_chain_case(levels: int) -> Case:
    """One full walk of a materialized chain of `levels` nodes (spec/13 §2).

    The chain is built and walked once, before the first sample, and reused:
    a walk does not change the tree. `ops` is 1, so the median is the time of
    one full walk.
    """
    case_id = f"tree.walk-chain/depth={levels}"
    built: dict[str, Any] = {}

    def chain_node(depth: int, hub: MessageHub[Any], dispatcher: NullDispatcher) -> Any:
        def factory(_: Any) -> list[Any]:
            return [] if depth + 1 == levels else [chain_node(depth + 1, hub, dispatcher)]

        return HierarchicalVM(
            model=depth,
            children_factory=factory,
            hub=hub,
            dispatcher=dispatcher,
            name=f"n{depth}",
        )

    def setup() -> dict[str, Any]:
        if "root" not in built:
            root = chain_node(0, MessageHub(), NullDispatcher())
            if sum(1 for _ in walk(root)) != levels:
                raise RuntimeError(f"the chain does not have {levels} levels")
            built["root"] = root
        return {"root": built["root"]}

    def run(state: dict[str, Any]) -> None:
        for _ in walk(state["root"]):
            pass

    return Case(case_id, {"levels": levels}, 1, setup, run)


def tree_build_walk_chain_case(levels: int) -> Case:
    """Build a chain of `levels` nodes top-down with `add_child`, then one full walk and
    `depth` of the last node (ADR-0247 section 2.7). The build is inside the timed run,
    so the case also measures the attach cycle check (ADR-0248). `ops` is 1.
    """
    case_id = f"tree.build-walk-chain/depth={levels}"

    def run(_: dict[str, Any]) -> None:
        hub: MessageHub[Any] = MessageHub()
        dispatcher = NullDispatcher()
        root: Any = HierarchicalVM(
            model=0, children_factory=lambda _: [], hub=hub, dispatcher=dispatcher, name="n0"
        )
        last: Any = root
        for depth in range(1, levels):
            child: Any = HierarchicalVM(
                model=depth,
                children_factory=lambda _: [],
                hub=hub,
                dispatcher=dispatcher,
                name=f"n{depth}",
            )
            last.add_child(child)
            last = child
        count = sum(1 for _ in walk(root))
        if count != levels or last.depth != levels - 1:
            raise RuntimeError(f"the chain does not have {levels} levels")

    return Case(case_id, {"levels": levels}, 1, lambda: {}, run)


VIEW_MODELS = 1_000


def view_model_batch_case(subscribers: int, batches: int) -> Case:
    """Assign a new model to each of 1,000 view-models in one ``hub.batch``, once per batch.

    Values come from a running counter, so every assignment changes the model.
    Setup builds the view-models outside the timer.
    """
    case_id = f"vm.batch_set/subscribers={subscribers}"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        dispatcher = NullDispatcher()
        vms = [
            ComponentVMOf.create(name=f"vm{index}", model=0, hub=hub, dispatcher=dispatcher)
            for index in range(VIEW_MODELS)
        ]
        return {
            "hub": hub,
            "vms": vms,
            "subscriptions": subscribe(hub, subscribers),
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        hub, vms, spin = state["hub"], state["vms"], state["spin"]
        for batch in range(batches):
            with hub.batch():
                for index, vm in enumerate(vms):
                    vm.model = batch * VIEW_MODELS + index + 1
                    spin()

    def teardown(state: dict[str, Any]) -> None:
        for vm in state["vms"]:
            vm.dispose()
        release(state)

    params = {"view_models": VIEW_MODELS, "batches": batches, "subscribers": subscribers}
    return Case(case_id, params, VIEW_MODELS * batches, setup, run, teardown)


def chain_parent_key(key: int, depth: int) -> int | None:
    """Parent key of node ``key`` in chains of ``depth`` nodes; ``None`` is the root."""
    return None if key % depth == 0 else key - 1


def hierarchical_build_case(nodes: int, chains: int) -> Case:
    """Build ``nodes`` lazy nodes beneath a root with ``add_child``, then construct every
    node in build order and dispose every node in reverse.

    Construct on a lazy node builds no child and dispose does not cascade (spec/18
    section 3). The root is built, constructed and disposed too; ``ops`` counts the
    nodes beneath it.
    """
    depth = nodes // chains
    case_id = f"hierarchical.build/nodes={nodes}"

    def setup() -> dict[str, Any]:
        return {"hub": MessageHub(), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        hub, spin = state["hub"], state["spin"]
        dispatcher = NullDispatcher()

        def make(model: int, name: str) -> Any:
            return HierarchicalVM(
                model=model,
                children_factory=lambda _: [],
                hub=hub,
                dispatcher=dispatcher,
                name=name,
            )

        root = make(-1, "root")
        built = [root]
        for key in range(nodes):
            parent_key = chain_parent_key(key, depth)
            parent = root if parent_key is None else built[parent_key + 1]
            child = make(key, f"n{key}")
            parent.add_child(child)
            built.append(child)
            spin()
        for node in built:
            node.construct()
        for node in reversed(built):
            node.dispose()

    params = {"nodes": nodes, "chains": chains, "depth": depth}
    return Case(case_id, params, nodes, setup, run, release)


def hierarchical_attach_many_case(order: str, nodes: int, chains: int) -> Case:
    """One batch attach of ``nodes`` detached nodes beneath a root (spec/18 section 6).

    ``parents_first`` lists each parent before its children; ``children_first``
    reverses that list. Setup builds the nodes, and the timed run is one ``attach_many``.
    """
    depth = nodes // chains
    case_id = f"hierarchical.attach_many/order={order}"

    def setup() -> dict[str, Any]:
        hub: MessageHub[Any] = MessageHub()
        dispatcher = NullDispatcher()
        root = HierarchicalVM(
            model=-1, children_factory=lambda _: [], hub=hub, dispatcher=dispatcher, name="root"
        )
        detached = [
            HierarchicalVM(
                model=key,
                children_factory=lambda _: [],
                hub=hub,
                dispatcher=dispatcher,
                name=f"n{key}",
            )
            for key in range(nodes)
        ]
        items = detached if order == "parents_first" else detached[::-1]
        return {
            "hub": hub,
            "root": root,
            "detached": detached,
            "items": items,
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        root, items, spin = state["root"], state["items"], state["spin"]
        result = root.attach_many(
            items,
            key_of=lambda node: node.model,
            parent_key_of=lambda node: chain_parent_key(node.model, depth),
        )
        if len(result.added) != nodes or result.rejections:
            raise RuntimeError(f"the batch attach did not attach {nodes} nodes cleanly")
        for _ in range(nodes):
            spin()

    def teardown(state: dict[str, Any]) -> None:
        for node in state["detached"]:
            node.dispose()
        state["root"].dispose()
        release(state)

    params = {"nodes": nodes, "chains": chains, "depth": depth, "order": order}
    return Case(case_id, params, nodes, setup, run, teardown)


def composite_setup(case_id: str, children: int, with_members: bool) -> dict[str, Any]:
    """A constructed composite ``army`` on a hub with one subscriber, and ``children``
    constructed view-models with model ``i``, each on its own hub.
    """
    hub: MessageHub[Any] = MessageHub()
    subscriptions = subscribe(hub, 1)
    army: CompositeVM[Any] = CompositeVM.create(
        name="army", hub=hub, dispatcher=NullDispatcher(), children=lambda: ()
    )
    army.construct()
    hubs: list[MessageHub[Any]] = [MessageHub() for _ in range(children)]
    members = []
    for index, child_hub in enumerate(hubs):
        child = ComponentVMOf.create(
            name=f"child{index}", model=index, hub=child_hub, dispatcher=NullDispatcher()
        )
        child.construct()
        members.append(child)
    if with_members:
        for child in members:
            army.add(child)
    return {
        "hub": hub,
        "subscriptions": subscriptions,
        "army": army,
        "hubs": hubs,
        "members": members,
        "spin": spinner(case_id),
    }


def composite_teardown(state: dict[str, Any]) -> None:
    """Dispose the composite, the children (a second dispose is a no-op), their hubs,
    the subscription and the hub.
    """
    state["army"].dispose()
    for child in state["members"]:
        child.dispose()
    for child_hub in state["hubs"]:
        child_hub.dispose()
    release(state)


def composite_add_case(children: int) -> Case:
    """Add ``children`` constructed view-models to a constructed composite, in order."""
    case_id = f"composite.add/children={children}"

    def run(state: dict[str, Any]) -> None:
        army, spin = state["army"], state["spin"]
        for child in state["members"]:
            army.add(child)
            spin()

    return Case(
        case_id,
        {"children": children, "subscribers": 1},
        children,
        lambda: composite_setup(case_id, children, False),
        run,
        composite_teardown,
    )


def composite_set_current_case(children: int, selections: int, seed: int) -> Case:
    """Make ``selections`` seeded picks current on a composite of ``children`` members."""
    case_id = f"composite.set_current/children={children}"

    def setup() -> dict[str, Any]:
        state = composite_setup(case_id, children, True)
        next_value = lcg(seed)
        members = state["members"]
        state["picks"] = [members[next_value() % children] for _ in range(selections)]
        return state

    def run(state: dict[str, Any]) -> None:
        army, spin = state["army"], state["spin"]
        for pick in state["picks"]:
            army.current = pick
            spin()

    params = {"children": children, "selections": selections, "subscribers": 1}
    return Case(case_id, params, selections, setup, run, composite_teardown)


def diamond(combine: Callable[[int, int], int] = lambda b, c: b + c) -> dict[str, Any]:
    """B and C derive from A, and D from B and C: each write to A reaches D twice."""
    a: BehaviorSubject[int] = BehaviorSubject(0)
    b = from_one(a, lambda x: x * 2)
    c = from_one(a, lambda x: x + 1)
    d = from_two(
        b.value_changed.pipe(ops.start_with(b.value)),
        c.value_changed.pipe(ops.start_with(c.value)),
        combine,
    )
    return {"a": a, "b": b, "c": c, "d": d}


def dispose_diamond(state: dict[str, Any]) -> None:
    state["d"].dispose()
    state["b"].dispose()
    state["c"].dispose()


def derived_diamond_case(updates: int) -> Case:
    """Write ``1 … updates`` to the diamond's source A."""
    case_id = "derived.diamond"

    def setup() -> dict[str, Any]:
        return {**diamond(), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        on_next, spin = state["a"].on_next, state["spin"]
        for value in range(1, updates + 1):
            on_next(value)
            spin()

    return Case(case_id, {"updates": updates}, updates, setup, run, dispose_diamond)


def diamond_evaluations_per_update(updates: int) -> float:
    """How often D is evaluated per write to A: 1 when the diamond is glitch-free."""
    evaluations = 0

    def combine(b: int, c: int) -> int:
        nonlocal evaluations
        evaluations += 1
        return b + c

    graph = diamond(combine)
    evaluations = 0
    for value in range(1, updates + 1):
        graph["a"].on_next(value)
    per_update = evaluations / updates
    dispose_diamond(graph)
    return per_update


# The RTS world. A unit row is (x, y, facing, hp), a structure (x, y, hp, progress),
# the player (credits, power). Rows are tuples, replaced when they change.
RTS_STRUCTURES = 60
RTS_PRODUCING = 10
Row = tuple[int, int, int, int]


class RtsWorld:
    __slots__ = ("player", "structures", "units")

    def __init__(self, units: int) -> None:
        self.units: list[Row] = [
            ((index % 128) * 32, (index // 128) * 32, 0, 500) for index in range(units)
        ]
        self.structures: list[Row] = [(index * 64, 0, 1000, 0) for index in range(RTS_STRUCTURES)]
        self.player: tuple[int, int] = (5000, 100)


class RtsView:
    """The renderer's sprite list: unit rows, structure rows and the credits."""

    __slots__ = ("credits", "structures", "units")

    def __init__(self, world: RtsWorld) -> None:
        self.units = list(world.units)
        self.structures = list(world.structures)
        self.credits = world.player[0]


def rts_step(world: RtsWorld, tick: int) -> None:
    """One simulation tick: every unit moves and turns, one in ten loses a hit point,
    structures 0 to 9 advance, and the player earns 7 credits.
    """
    units = world.units
    for index, (x, y, facing, hp) in enumerate(units):
        delta = 1 if (index + tick) % 2 == 0 else -1
        units[index] = (
            x + delta,
            y - delta,
            (facing + 1) & 31,
            hp - 1 if (index + tick) % 10 == 0 else hp,
        )
    structures = world.structures
    for index in range(RTS_PRODUCING):
        x, y, hp, progress = structures[index]
        structures[index] = (x, y, hp, progress + 1)
    credits, power = world.player
    world.player = (credits + 7, power)


def rts_plain_copy_case(units: int, ticks: int) -> Case:
    """Control without VMx: step, then copy the changed rows into the view buffer."""
    case_id = f"rts.plain_copy/units={units}"

    def setup() -> dict[str, Any]:
        world = RtsWorld(units)
        return {"world": world, "view": RtsView(world), "spin": spinner(case_id)}

    def run(state: dict[str, Any]) -> None:
        world, view, spin = state["world"], state["view"], state["spin"]
        for tick in range(1, ticks + 1):
            rts_step(world, tick)
            view.units[:] = world.units
            view.structures[:RTS_PRODUCING] = world.structures[:RTS_PRODUCING]
            view.credits = world.player[0]
            spin()

    params = {"units": units, "structures": RTS_STRUCTURES, "ticks": ticks}
    return Case(case_id, params, ticks, setup, run)


UNIT, STRUCTURE, PLAYER = 0, 1, 2


def rts_view_model_case(
    family: str, units: int, ticks: int, visible_units: int, visible_structures: int
) -> Case:
    """One ComponentVMOf per visible row on one hub. A hub subscriber copies each changed
    model into the view buffer; equal rows publish nothing. With every row visible this
    is design (a), with the first rows only design (b). The tick steps the whole world.
    """
    case_id = f"rts.{family}/units={units}"
    unit_view_models = min(units, visible_units)

    def setup() -> dict[str, Any]:
        world = RtsWorld(units)
        view = RtsView(world)
        hub: MessageHub[Any] = MessageHub()
        dispatcher = NullDispatcher()

        def make(name: str, model: Any) -> ComponentVMOf[Any]:
            return ComponentVMOf.create(name=name, model=model, hub=hub, dispatcher=dispatcher)

        unit_vms = [make(f"unit{index}", world.units[index]) for index in range(unit_view_models)]
        structure_vms = [
            make(f"structure{index}", world.structures[index])
            for index in range(visible_structures)
        ]
        player_vm = make("player", world.player)
        rows: dict[int, tuple[int, int]] = {}
        for index, vm in enumerate(unit_vms):
            rows[id(vm)] = (UNIT, index)
        for index, vm in enumerate(structure_vms):
            rows[id(vm)] = (STRUCTURE, index)
        rows[id(player_vm)] = (PLAYER, 0)
        vms = [*unit_vms, *structure_vms, player_vm]
        for vm in vms:
            vm.construct()

        def on_message(message: Any) -> None:
            if not isinstance(message, PropertyChangedMessage) or message.property_name != "model":
                return
            row = rows.get(id(message.sender))
            if row is None:
                return
            kind, index = row
            if kind == UNIT:
                view.units[index] = message.sender.model
            elif kind == STRUCTURE:
                view.structures[index] = message.sender.model
            else:
                view.credits = message.sender.model[0]

        return {
            "world": world,
            "view": view,
            "hub": hub,
            "unit_vms": unit_vms,
            "structure_vms": structure_vms,
            "player_vm": player_vm,
            "vms": vms,
            "subscriptions": [hub.messages.subscribe(on_message)],
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        world, spin = state["world"], state["spin"]
        unit_vms, structure_vms, player_vm = (
            state["unit_vms"],
            state["structure_vms"],
            state["player_vm"],
        )
        for tick in range(1, ticks + 1):
            rts_step(world, tick)
            unit_rows = world.units
            for index, vm in enumerate(unit_vms):
                vm.model = unit_rows[index]
            structure_rows = world.structures
            for index, vm in enumerate(structure_vms):
                vm.model = structure_rows[index]
            player_vm.model = world.player
            spin()

    def teardown(state: dict[str, Any]) -> None:
        for subscription in state["subscriptions"]:
            subscription.dispose()
        for vm in state["vms"]:
            vm.dispose()
        state["hub"].dispose()

    params = {
        "units": units,
        "structures": RTS_STRUCTURES,
        "ticks": ticks,
        "view_models": unit_view_models + visible_structures + 1,
    }
    return Case(case_id, params, ticks, setup, run, teardown)


TICK = PropertyChangedMessage(SENDER, "world", "tick")


def rts_store_change_set_case(units: int, ticks: int) -> Case:
    """Design (c): one pass steps the world and records the changed rows in a plain
    change set, one hub message tells the subscriber to apply it, and only the credits
    have a view-model, on its own hub.
    """
    case_id = f"rts.store_change_set/units={units}"

    def setup() -> dict[str, Any]:
        world = RtsWorld(units)
        view = RtsView(world)
        unit_changes: list[tuple[int, Row]] = []
        structure_changes: list[tuple[int, Row]] = []
        hub: MessageHub[Any] = MessageHub()

        def on_message(message: Any) -> None:
            if not isinstance(message, PropertyChangedMessage) or message.property_name != "tick":
                return
            unit_rows, structure_rows = view.units, view.structures
            for index, row in unit_changes:
                unit_rows[index] = row
            for index, row in structure_changes:
                structure_rows[index] = row

        subscription = hub.messages.subscribe(on_message)
        credits_hub: MessageHub[Any] = MessageHub()
        credits = ComponentVMOf.create(
            name="credits", model=world.player, hub=credits_hub, dispatcher=NullDispatcher()
        )
        credits.construct()
        return {
            "world": world,
            "view": view,
            "unit_changes": unit_changes,
            "structure_changes": structure_changes,
            "hub": hub,
            "subscriptions": [subscription],
            "credits_hub": credits_hub,
            "credits": credits,
            "spin": spinner(case_id),
        }

    def run(state: dict[str, Any]) -> None:
        world, hub, credits, spin = state["world"], state["hub"], state["credits"], state["spin"]
        unit_changes, structure_changes = state["unit_changes"], state["structure_changes"]
        unit_rows, structure_rows = world.units, world.structures
        for tick in range(1, ticks + 1):
            unit_changes.clear()
            structure_changes.clear()
            for index, (x, y, facing, hp) in enumerate(unit_rows):
                delta = 1 if (index + tick) % 2 == 0 else -1
                row = (
                    x + delta,
                    y - delta,
                    (facing + 1) & 31,
                    hp - 1 if (index + tick) % 10 == 0 else hp,
                )
                unit_rows[index] = row
                unit_changes.append((index, row))
            for index in range(RTS_PRODUCING):
                x, y, hp, progress = structure_rows[index]
                row = (x, y, hp, progress + 1)
                structure_rows[index] = row
                structure_changes.append((index, row))
            player_credits, power = world.player
            world.player = (player_credits + 7, power)
            hub.send(TICK)
            credits.model = world.player
            spin()

    def teardown(state: dict[str, Any]) -> None:
        for subscription in state["subscriptions"]:
            subscription.dispose()
        state["credits"].dispose()
        state["credits_hub"].dispose()
        state["hub"].dispose()

    params = {"units": units, "structures": RTS_STRUCTURES, "ticks": ticks}
    return Case(case_id, params, ticks, setup, run, teardown)


def measure(case: Case) -> float:
    state = case.setup()
    gc.collect()
    start = time.perf_counter_ns()
    case.run(state)
    elapsed = time.perf_counter_ns() - start
    case.teardown(state)
    return elapsed / case.ops


def summarize(samples: list[float]) -> dict[str, float]:
    median = statistics.median(samples)
    mad = statistics.median(abs(value - median) for value in samples)
    return {
        "median": median,
        "mad": mad,
        "rel_mad": 0.0 if median == 0 else mad / median,
        "min": min(samples),
        "max": max(samples),
    }


def lifecycle_memory_probe(batches: int, cycles_per_batch: int) -> dict[str, Any]:
    """Bounded memory and queue depth over repeated construct/dispose cycles."""
    hub: MessageHub[Any] = MessageHub()
    delivered = 0

    def count(_message: Any) -> None:
        nonlocal delivered
        delivered += 1

    subscription = hub.messages.subscribe(count)
    dispatcher = NullDispatcher()
    tracemalloc.start()
    gc.collect()
    retained = [tracemalloc.get_traced_memory()[0]]
    max_queue_depth = 0
    for _ in range(batches):
        for cycle in range(cycles_per_batch):
            vm = ComponentVMOf.create(name="probe", model=cycle, hub=hub, dispatcher=dispatcher)
            vm.construct()
            vm.dispose()
        before = delivered
        hub.send(MESSAGE)
        max_queue_depth = max(max_queue_depth, 1 - (delivered - before))
        gc.collect()
        retained.append(tracemalloc.get_traced_memory()[0])
    tracemalloc.stop()
    subscription.dispose()
    hub.dispose()
    # The first batch is warm-up (caches and interned objects); growth is
    # measured across the remaining batches, where a per-cycle leak would show.
    growth = retained[-1] - retained[1]
    limit = 2 * 1024 * 1024
    return {
        "cycles": batches * cycles_per_batch,
        "warmup_batches": 1,
        "retained_bytes_samples": retained,
        "retained_growth_bytes": growth,
        "retained_growth_limit_bytes": limit,
        "bounded": growth < limit and max_queue_depth == 0,
        "max_queue_depth": max_queue_depth,
    }


def git(*args: str) -> str | None:
    try:
        return subprocess.run(
            ["git", *args], cwd=ROOT, capture_output=True, text=True, check=True
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None


def cpu_model() -> str:
    try:
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    try:
        brand = subprocess.run(
            ["sysctl", "-n", "machdep.cpu.brand_string"],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        brand = ""
    return brand or platform.processor() or "unknown"


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out")
    parser.add_argument("--rounds", type=int, default=9)
    parser.add_argument("--warmup", type=int, default=2)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--only")
    parser.add_argument("--quick", action="store_true")
    options = parser.parse_args()
    if options.quick:
        options.rounds, options.warmup = 3, 1
    scale = 0.05 if options.quick else 1.0

    def size(count: int) -> int:
        return max(1, round(count * scale))

    cases = [
        send_case(0, size(30_000)),
        send_case(1, size(30_000)),
        send_case(100, size(3_000)),
        filtered_case(1_000, size(3_000)),
        observer_case("plain", size(30_000)),
        observer_case("active", size(30_000)),
        batch_case(100, size(20_000)),
        batch_case(1000, size(20_000)),
        property_case(size(20_000), options.seed),
        property_case(size(20_000), options.seed, 1_000),
        collection_case("push", 1_000, size(100_000)),
        collection_case("push", 10_000, size(100_000)),
        collection_case("push", 100_000, size(100_000)),
        collection_case("insert0", 1_000, size(20_000)),
        collection_case("insert0", 10_000, size(20_000)),
        lifecycle_case(size(5_000)),
        tree_walk_chain_case(5_000),
        tree_walk_chain_case(10_000),
        tree_build_walk_chain_case(5_000),
        tree_build_walk_chain_case(10_000),
        view_model_batch_case(1, size(10)),
        view_model_batch_case(100, size(10)),
        hierarchical_build_case(10_000, 100),
        hierarchical_attach_many_case("parents_first", 10_000, 100),
        hierarchical_attach_many_case("children_first", 10_000, 100),
        composite_add_case(1_000),
        composite_add_case(5_000),
        composite_set_current_case(1_000, size(500), options.seed),
        composite_set_current_case(5_000, size(500), options.seed),
        derived_diamond_case(size(20_000)),
        rts_plain_copy_case(2_000, size(100)),
        rts_plain_copy_case(10_000, size(100)),
        rts_view_model_case("vm_per_entity", 2_000, size(3), 2_000, RTS_STRUCTURES),
        rts_view_model_case("vm_per_entity", 10_000, size(3), 10_000, RTS_STRUCTURES),
        rts_view_model_case("visible_vms", 2_000, size(100), 200, 20),
        rts_view_model_case("visible_vms", 10_000, size(100), 200, 20),
        rts_store_change_set_case(2_000, size(100)),
        rts_store_change_set_case(10_000, size(100)),
    ]
    unknown = sorted(set(SLOWDOWN) - {case.id for case in cases})
    if unknown:
        raise SystemExit(f"VMX_BENCH_SLOWDOWN names unknown cases: {', '.join(unknown)}")
    if options.only:
        cases = [case for case in cases if case.id.startswith(options.only)]

    for round_index in range(options.warmup + options.rounds):
        for offset in range(len(cases)):
            case = cases[(round_index + offset) % len(cases)]
            value = measure(case)
            if round_index >= options.warmup:
                case.samples.append(value)

    probe = (
        lifecycle_memory_probe(6, 500 if options.quick else 5_000)
        if not options.only
        else {"skipped": "--only"}
    )
    package_version = vmx.__version__
    report = {
        "schema": "vmx-bench/1",
        "flavor": "python",
        "timestamp": datetime.now(timezone.utc).isoformat(),
        "commit": git("rev-parse", "HEAD"),
        "dirty": bool(git("status", "--porcelain")),
        "package_version": package_version,
        "runtime": {
            "name": platform.python_implementation().lower(),
            "version": platform.python_version(),
        },
        "hardware": {
            "cpu_model": cpu_model(),
            "logical_cores": os.cpu_count(),
            "arch": platform.machine(),
            "platform": sys.platform,
            "os_release": platform.release(),
        },
        "workload": {
            "seed": options.seed,
            "warmup_rounds": options.warmup,
            "measured_rounds": options.rounds,
            "order": "rotated: round r starts at case r mod n",
            "quick": options.quick,
            "gc_between_cases": True,
            "slowdown": SLOWDOWN,
        },
        "cases": [
            {
                "id": case.id,
                "unit": "ns/op",
                "params": case.params,
                "ops": case.ops,
                **summarize(case.samples),
                "samples": case.samples,
            }
            for case in cases
        ],
        "probes": {"lifecycle.memory": probe},
    }
    text = json.dumps(report, indent=2) + "\n"
    if options.out:
        Path(options.out).write_text(text)
    else:
        sys.stdout.write(text)
    for entry in report["cases"]:
        print(
            f"{entry['id']:<36} {entry['median']:>10.1f} ns/op  ±{entry['rel_mad'] * 100:.1f}%",
            file=sys.stderr,
        )
    if any(case.id == "derived.diamond" for case in cases):
        print(
            f"derived.diamond: {diamond_evaluations_per_update(100):.2f}"
            " evaluations of D per update (glitch-free is 1)",
            file=sys.stderr,
        )
    if probe.get("bounded") is False:
        print("lifecycle.memory probe exceeded its bound", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
