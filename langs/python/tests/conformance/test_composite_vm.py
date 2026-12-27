"""Conformance tests: COMP-001..013 + LIFE-013.

Each test is decorated with ``@pytest.mark.conformance("XXX-NNN")`` so the
coverage checker finds it.

COMP-006 uses TestScheduler (via TestDispatcher) to verify that IsCurrent
changes on the previously-Current child are dispatched on the foreground
scheduler (ObserveOn pattern).
"""

from __future__ import annotations

import subprocess
import sys
import textwrap
import time
from collections.abc import Callable, Iterable
from threading import Barrier, BrokenBarrierError, Event, Thread
from typing import Any

import pytest

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx.collections import CollectionChangedEvent
from vmx.components._ownership import _OWNERSHIP_TRANSACTION_GATE
from vmx.components.builders import ComponentVMBuilder, ComponentVMOfBuilder
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.builders import CompositeVMBuilder, CompositeVMOfBuilder
from vmx.composites.composite_vm import CompositeVM, CompositeVMOf
from vmx.groups.builders import GroupVMBuilder
from vmx.groups.group_vm import GroupVM
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import Dispatcher, RxDispatcher
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Shared helpers
# ---------------------------------------------------------------------------


def _hub() -> MessageHub:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


class _DisposeFailingComponent(ComponentVM):
    def _on_dispose(self) -> None:
        raise RuntimeError("dispose failure")


class _DisposeFailingComposite(CompositeVM[ComponentVM]):
    def _on_dispose(self) -> None:
        super()._on_dispose()
        raise RuntimeError("destination dispose failure")


def _build_composite(
    name: str = "comp",
    async_selection: bool = False,
    hub: MessageHub | None = None,
    dispatcher: Dispatcher | None = None,
) -> tuple[CompositeVM[ComponentVM], MessageHub]:
    h = hub if hub is not None else _hub()
    d = dispatcher if dispatcher is not None else _dispatcher()
    vm: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name(name)
        .services(h, d)
        .async_selection(async_selection)
        .children(lambda: ())
        .build()
    )
    return vm, h


def _build_child(
    name: str = "child",
    hub: MessageHub | None = None,
    dispatcher: Dispatcher | None = None,
) -> ComponentVM:
    h = hub if hub is not None else _hub()
    d = dispatcher if dispatcher is not None else _dispatcher()
    return ComponentVMBuilder().name(name).services(h, d).build()


class _EqualByNameComponent(ComponentVM):
    def __eq__(self, other: object) -> bool:
        return isinstance(other, _EqualByNameComponent) and other.name == self.name

    # Defining __eq__ without __hash__ makes instances unhashable (__hash__ is None).


def _build_equal_child(name: str) -> _EqualByNameComponent:
    return _EqualByNameComponent(
        name=name,
        hint="",
        hub=_hub(),
        dispatcher=_dispatcher(),
    )


def _prop_messages(hub: MessageHub) -> list[PropertyChangedMessage]:
    collected: list[PropertyChangedMessage] = []
    hub.messages.subscribe(
        lambda m: collected.append(m) if isinstance(m, PropertyChangedMessage) else None
    )
    return collected


def test_async_selection_drops_removed_child_before_dispatch() -> None:
    """Regression: with async selection, a child removed between select_component
    and the deferred foreground dispatch must NOT become current (spec/06 §3 — a
    non-null current is always a member of the children collection)."""
    from tests.unit.helpers.test_dispatcher import TestDispatcher

    test_disp = TestDispatcher()
    hub = _hub()
    child = _build_child("a", hub=hub, dispatcher=test_disp)
    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("comp")
        .services(hub, test_disp)
        .async_selection(True)
        .children(lambda: ())
        .build()
    )
    child.construct()
    comp.append(child)

    comp.select_component(child)  # deferred
    comp.remove(child)  # removed before dispatch
    test_disp.foreground_scheduler.advance_by(10)  # deliver

    assert comp.current is None, "a removed child must not become current"
    assert child.is_current is False, "removed child's is_current must not be set"


# ===========================================================================
# COMP-001 — Add emits CollectionChanged(action=Add)
# ===========================================================================


@pytest.mark.conformance("COMP-001")
def test_COMP_001_add_emits_collection_changed_add() -> None:
    """COMP-001: Add emits CollectionChanged(action=Add, newItems=[vm], newIndex=0)."""
    comp, _ = _build_composite()
    comp.construct()

    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    child = _build_child()
    comp.append(child)

    assert len(events) == 1
    assert events[0].action == "add"
    assert child in events[0].new_items
    assert events[0].new_index == 0


# ===========================================================================
# COMP-002 — Remove emits CollectionChanged(action=Remove)
# ===========================================================================


@pytest.mark.conformance("COMP-002")
def test_COMP_002_remove_emits_collection_changed_remove() -> None:
    """COMP-002: composite.Remove(vm) emits CollectionChanged(action=Remove).

    Specifically: oldItems=[vm], oldIndex=0.
    """
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)

    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.remove(child)

    assert len(events) == 1
    assert events[0].action == "remove"
    assert child in events[0].old_items
    assert events[0].old_index == 0


# ===========================================================================
# COMP-003 — select_component sets Current
# ===========================================================================


@pytest.mark.conformance("COMP-003")
def test_COMP_003_select_component_sets_current() -> None:
    """COMP-003: select_component(vm) sets Current==vm, vm.IsCurrent==True,
    emits PropertyChangedMessage('current') and PropertyChangedMessage('is_current')."""
    hub = _hub()
    disp = _dispatcher()
    child = _build_child(hub=hub, dispatcher=disp)
    comp, _ = _build_composite(hub=hub, dispatcher=disp)

    child.construct()
    comp.append(child)

    prop_msgs = _prop_messages(hub)
    comp.select_component(child)

    assert comp.current is child
    assert child.is_current is True

    current_msgs = [m for m in prop_msgs if m.property_name == "current"]
    assert len(current_msgs) >= 1

    is_current_msgs = [
        m for m in prop_msgs if m.property_name == "is_current" and m.sender is child
    ]
    assert len(is_current_msgs) >= 1


# ===========================================================================
# COMP-004 — Construct waits until all children reach Constructed
# ===========================================================================


@pytest.mark.conformance("COMP-004")
def test_COMP_004_construct_waits_for_all_children() -> None:
    """COMP-004: after composite.construct(), every child has Status==Constructed."""
    hub = _hub()
    disp = _dispatcher()
    child_a = _build_child("a", hub=hub, dispatcher=disp)
    child_b = _build_child("b", hub=hub, dispatcher=disp)
    child_c = _build_child("c", hub=hub, dispatcher=disp)

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, disp)
        .children(lambda: [child_a, child_b, child_c])
        .build()
    )

    comp.construct()

    assert comp.status == ConstructionStatus.CONSTRUCTED
    for child in [child_a, child_b, child_c]:
        assert child.status == ConstructionStatus.CONSTRUCTED


# ===========================================================================
# COMP-005 — Destruct waits until all children reach Destructed
# ===========================================================================


@pytest.mark.conformance("COMP-005")
def test_COMP_005_destruct_waits_for_all_children() -> None:
    """COMP-005: after composite.destruct(), Current==None and every child Destructed."""
    hub = _hub()
    disp = _dispatcher()
    child_a = _build_child("a", hub=hub, dispatcher=disp)
    child_b = _build_child("b", hub=hub, dispatcher=disp)

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, disp)
        .children(lambda: [child_a, child_b])
        .build()
    )
    comp.construct()
    comp.current = child_a

    comp.destruct()

    assert comp.current is None
    assert comp.status == ConstructionStatus.DESTRUCTED
    assert child_a.status == ConstructionStatus.DESTRUCTED
    assert child_b.status == ConstructionStatus.DESTRUCTED


# ===========================================================================
# COMP-006 — IsCurrent change on previously-Current child dispatches on foreground
# ===========================================================================


@pytest.mark.conformance("COMP-006")
def test_COMP_006_is_current_change_dispatches_on_foreground() -> None:
    """COMP-006: changing Current (or deselect_component) fires IsCurrent change
    on the foreground scheduler when using ObserveOn(dispatcher.Foreground)."""
    import reactivex.operators as ops

    from tests.unit.helpers.test_dispatcher import TestDispatcher

    test_disp = TestDispatcher()
    hub = _hub()
    child_a = _build_child("a", hub=hub, dispatcher=test_disp)
    child_b = _build_child("b", hub=hub, dispatcher=test_disp)

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder().name("comp").services(hub, test_disp).children(lambda: ()).build()
    )

    child_a.construct()
    child_b.construct()
    comp.append(child_a)
    comp.append(child_b)
    comp.current = child_a

    # Collect IsCurrent messages for vmA observed on the foreground scheduler.
    is_current_msgs_on_fg: list[object] = []
    hub.messages.pipe(
        ops.filter(
            lambda m: (
                isinstance(m, PropertyChangedMessage)
                and m.property_name == "is_current"
                and m.sender is child_a
            )
        ),
        ops.observe_on(test_disp.foreground),
    ).subscribe(is_current_msgs_on_fg.append)

    # Change current to vmB — this should fire IsCurrent(false) for vmA.
    comp.current = child_b

    # Without advancing the scheduler, the handler should NOT have fired yet
    # (the observe_on defers to the foreground scheduler).
    # Advance to deliver scheduled work.
    test_disp.foreground_scheduler.advance_by(10)

    assert len(is_current_msgs_on_fg) >= 1, (
        "Expected at least one IsCurrent message for vmA on foreground scheduler"
    )


# ===========================================================================
# COMP-007 — Modeled composite maps model factory output to children
# ===========================================================================


@pytest.mark.conformance("COMP-007")
def test_COMP_007_modeled_composite_maps_models_to_children() -> None:
    """COMP-007: CompositeVMOf populates children from ChildrenModels() + mapper."""

    class _M:
        def __init__(self, id_: int) -> None:
            self.id = id_

    hub = _hub()
    disp = _dispatcher()
    m1 = _M(1)
    m2 = _M(2)

    def _make_child(m: _M) -> ComponentVMOf[_M]:
        return ComponentVMOfBuilder[_M]().name(f"c{m.id}").model(m).services(hub, disp).build()

    comp: CompositeVMOf[_M, ComponentVMOf[_M]] = (
        CompositeVMOfBuilder[_M, ComponentVMOf[_M]]()
        .name("comp")
        .services(hub, disp)
        .children_models(lambda: [m1, m2])
        .child_model_to_child_view_model(_make_child)
        .build()
    )

    comp.construct()

    assert comp.count == 2
    assert comp[0].model is m1
    assert comp[1].model is m2


# ===========================================================================
# COMP-071 — A composite calls its children factory once per committed population
# ===========================================================================


@pytest.mark.conformance("COMP-071")
def test_COMP_071_children_factory_runs_once_per_committed_population() -> None:
    """COMP-071: a composite, modeled or not, populates once and keeps its children."""
    calls: list[str] = []

    def children() -> list[ComponentVM]:
        calls.append("children")
        return [_build_child("a")]

    def children_models() -> list[str]:
        calls.append("children_models")
        return ["a"]

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(_hub(), _dispatcher())
        .children(children)
        .build()
    )
    modeled: CompositeVMOf[str, ComponentVM] = (
        CompositeVMOfBuilder[str, ComponentVM]()
        .name("modeled")
        .services(_hub(), _dispatcher())
        .children_models(children_models)
        .child_model_to_child_view_model(_build_child)
        .build()
    )
    composite.construct()
    modeled.construct()
    first, first_modeled = composite[0], modeled[0]

    composite.destruct()
    composite.construct()
    composite.reconstruct()
    modeled.destruct()
    modeled.construct()
    modeled.reconstruct()

    assert calls == ["children", "children_models"]
    assert composite.count == 1
    assert composite[0] is first
    assert modeled.count == 1
    assert modeled[0] is first_modeled


# ===========================================================================
# COMP-008 — can_select_component returns false for non-children
# ===========================================================================


@pytest.mark.conformance("COMP-008")
def test_COMP_008_can_select_component_false_for_non_children() -> None:
    """COMP-008: can_select_component(vmB) where vmB is not in composite returns False,
    and select_component(vmB) raises."""
    comp, _ = _build_composite()
    child_a = _build_child("a")
    comp.append(child_a)
    child_a.construct()

    foreign = _build_child("foreign")
    foreign.construct()

    assert comp.can_select_component(foreign) is False

    with pytest.raises((ValueError, TypeError)):
        comp.select_component(foreign)


# ===========================================================================
# COMP-009 — Current setter raises when assigned a non-child
# ===========================================================================


@pytest.mark.conformance("COMP-009")
def test_COMP_009_current_setter_raises_on_non_child() -> None:
    """COMP-009: setting current to a VM not in children raises; current stays None."""
    comp, _ = _build_composite()
    child_a = _build_child("a")
    comp.append(child_a)
    child_a.construct()

    foreign = _build_child("foreign")
    foreign.construct()

    with pytest.raises((ValueError, TypeError)):
        comp.current = foreign

    assert comp.current is None


# ===========================================================================
# COMP-010 — AsyncSelection dispatches Current change via foreground scheduler
# ===========================================================================


@pytest.mark.conformance("COMP-010")
def test_COMP_010_async_selection_dispatches_via_foreground() -> None:
    """COMP-010: with AsyncSelection(True), select_component does NOT change Current
    synchronously; advancing the TestScheduler completes the dispatch."""
    from tests.unit.helpers.test_dispatcher import TestDispatcher

    test_disp = TestDispatcher()
    hub = _hub()
    child_a = _build_child("a", hub=hub, dispatcher=test_disp)

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("comp")
        .services(hub, test_disp)
        .async_selection(True)
        .children(lambda: ())
        .build()
    )
    child_a.construct()
    comp.append(child_a)
    current_messages: list[PropertyChangedMessage] = []

    def _collect_current(message: object) -> None:
        if (
            isinstance(message, PropertyChangedMessage)
            and message.property_name == "current"
            and message.sender is comp
        ):
            current_messages.append(message)

    hub.messages.subscribe(_collect_current)

    # Trigger async selection.
    comp.select_component(child_a)

    # Synchronously: current should NOT be set yet (deferred to scheduler).
    assert comp.current is None, "Current should not be set synchronously with AsyncSelection"
    # The hub receives no Current change before the foreground dispatch runs.
    assert current_messages == [], "no PropertyChangedMessage('current') before the dispatch"

    # Advance foreground scheduler.
    test_disp.foreground_scheduler.advance_by(1)

    assert comp.current is child_a, "Current should be set after advancing scheduler"
    assert len(current_messages) == 1, "exactly one Current change is published after the dispatch"


# ===========================================================================
# COMP-011 — deselect_component raises when vm is not Current
# ===========================================================================


@pytest.mark.conformance("COMP-011")
def test_COMP_011_deselect_component_raises_when_not_current() -> None:
    """COMP-011: deselect_component(vmB) when Current==vmA raises; Current stays vmA."""
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    comp.append(child_b)
    child_a.construct()
    child_b.construct()
    comp.current = child_a

    with pytest.raises((ValueError, TypeError)):
        comp.deselect_component(child_b)

    assert comp.current is child_a


# ===========================================================================
# LIFE-013 — dispose on parent disposes every child depth-first
# ===========================================================================


@pytest.mark.conformance("LIFE-013")
def test_LIFE_013_dispose_cascades_depth_first() -> None:
    """LIFE-013: dispose() on root propagates depth-first to all descendants.

    Setup:
      root (CompositeVM)
        ├── child-a (CompositeVM)
        │     ├── gc-a1 (ComponentVM)
        │     └── gc-a2 (ComponentVM)
        └── child-b (CompositeVM)
              ├── gc-b1 (ComponentVM)
              └── gc-b2 (ComponentVM)

    After root.dispose() all nodes must be Disposed.
    The disposal order is depth-first: grandchildren before their parent
    composite, children before root.  We track disposal order via hub
    ConstructionStatusChangedMessage(Disposed) — every node (composites
    included) emits one when it enters Disposed.
    """
    hub = _hub()
    disp = _dispatcher()

    # Track which node names arrive at Disposed, in order.
    disposal_order: list[str] = []
    hub.messages.subscribe(
        lambda m: (
            disposal_order.append(m.sender_name)
            if isinstance(m, ConstructionStatusChangedMessage)
            and m.status == ConstructionStatus.DISPOSED
            else None
        )
    )

    # Create leaf grandchildren.
    gc_a1 = _build_child("gc-a1", hub=hub, dispatcher=disp)
    gc_a2 = _build_child("gc-a2", hub=hub, dispatcher=disp)
    gc_b1 = _build_child("gc-b1", hub=hub, dispatcher=disp)
    gc_b2 = _build_child("gc-b2", hub=hub, dispatcher=disp)

    # Create child composites with pre-populated children.
    child_comp_a: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("child-a")
        .services(hub, disp)
        .children(lambda: [gc_a1, gc_a2])
        .build()
    )
    child_comp_b: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("child-b")
        .services(hub, disp)
        .children(lambda: [gc_b1, gc_b2])
        .build()
    )

    # Create root composite.
    root: CompositeVM[CompositeVM[ComponentVM]] = (
        CompositeVMBuilder[CompositeVM[ComponentVM]]()
        .name("root")
        .services(hub, disp)
        .children(lambda: [child_comp_a, child_comp_b])
        .build()
    )

    root.construct()

    # Act: dispose root.
    root.dispose()

    # Every node must be Disposed.
    assert gc_a1.status == ConstructionStatus.DISPOSED
    assert gc_a2.status == ConstructionStatus.DISPOSED
    assert gc_b1.status == ConstructionStatus.DISPOSED
    assert gc_b2.status == ConstructionStatus.DISPOSED
    assert child_comp_a.status == ConstructionStatus.DISPOSED
    assert child_comp_b.status == ConstructionStatus.DISPOSED
    assert root.status == ConstructionStatus.DISPOSED

    # Depth-first order: grandchildren before their parent composite,
    # children before root.
    assert disposal_order.index("gc-a1") < disposal_order.index("child-a"), (
        "gc-a1 must be disposed before child-a"
    )
    assert disposal_order.index("gc-a2") < disposal_order.index("child-a"), (
        "gc-a2 must be disposed before child-a"
    )
    assert disposal_order.index("gc-b1") < disposal_order.index("child-b"), (
        "gc-b1 must be disposed before child-b"
    )
    assert disposal_order.index("gc-b2") < disposal_order.index("child-b"), (
        "gc-b2 must be disposed before child-b"
    )
    assert disposal_order.index("child-a") < disposal_order.index("root"), (
        "child-a must be disposed before root"
    )
    assert disposal_order.index("child-b") < disposal_order.index("root"), (
        "child-b must be disposed before root"
    )


class _NamedDisposeFailingComponent(ComponentVM):
    def _on_dispose(self) -> None:
        raise RuntimeError(f"dispose failure {self.name}")


@pytest.mark.parametrize("kind", ["composite", "group", "aggregate"])
@pytest.mark.conformance("LIFE-013")
def test_LIFE_013_failing_child_hooks_finish_siblings_and_parent_first(kind: str) -> None:
    """LIFE-013: when child disposal hooks throw, every later sibling and the
    parent's mandatory teardown still complete before the FIRST failure is
    propagated."""
    from vmx.aggregates.builders import AggregateVM2Builder

    hub = _hub()
    disp = _dispatcher()
    first = _NamedDisposeFailingComponent(name="first", hint="", hub=hub, dispatcher=disp)
    second = _NamedDisposeFailingComponent(name="second", hint="", hub=hub, dispatcher=disp)
    parent: object
    if kind == "composite":
        parent = (
            CompositeVMBuilder[ComponentVM]()
            .name("parent")
            .services(hub, disp)
            .children(lambda: [first, second])
            .build()
        )
    elif kind == "group":
        parent = (
            GroupVMBuilder[ComponentVM]()
            .name("parent")
            .services(hub, disp)
            .children(lambda: [first, second])
            .build()
        )
    else:
        parent = (
            AggregateVM2Builder[ComponentVM, ComponentVM]()
            .name("parent")
            .services(hub, disp)
            .component_1(lambda: first)
            .component_2(lambda: second)
            .build()
        )
    parent.construct()

    with pytest.raises(RuntimeError) as excinfo:
        parent.dispose()

    assert str(excinfo.value) == "dispose failure first"
    assert first.status is ConstructionStatus.DISPOSED
    assert second.status is ConstructionStatus.DISPOSED
    assert parent.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("LIFE-013")
def test_LIFE_013_failing_parent_hook_still_disposes_children() -> None:
    """LIFE-013: a failing parent disposal hook still lets every child finish
    and the parent reach Disposed before the failure propagates."""
    hub = _hub()
    disp = _dispatcher()
    a = _build_child("a", hub=hub, dispatcher=disp)
    b = _build_child("b", hub=hub, dispatcher=disp)
    parent = _DisposeFailingComposite(name="parent", hint="", hub=hub, dispatcher=disp)
    parent.add(a)
    parent.add(b)
    parent.construct()

    with pytest.raises(RuntimeError, match="destination dispose failure"):
        parent.dispose()

    assert a.status is ConstructionStatus.DISPOSED
    assert b.status is ConstructionStatus.DISPOSED
    assert parent.status is ConstructionStatus.DISPOSED


# ===========================================================================
# COMP-012 — AutoConstructOnAdd(true) auto-constructs late children (spec v1.1)
# ===========================================================================


@pytest.mark.conformance("COMP-012")
def test_COMP_012_auto_construct_on_add() -> None:
    """COMP-012: child added after Constructed reaches Constructed before the event fires."""
    hub = _hub()
    disp = _dispatcher()

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("comp")
        .services(hub, disp)
        .auto_construct_on_add(True)
        .children(lambda: ())
        .build()
    )
    composite.construct()

    child = _build_child("late", hub=hub, dispatcher=disp)
    assert child.status == ConstructionStatus.DESTRUCTED

    seen: list[tuple[CollectionChangedEvent, ConstructionStatus]] = []
    composite.on_collection_changed.subscribe(lambda e: seen.append((e, child.status)))

    composite.append(child)

    assert child.status == ConstructionStatus.CONSTRUCTED
    assert len(seen) == 1
    evt, status_at_event = seen[0]
    assert evt.action == "add"
    assert status_at_event == ConstructionStatus.CONSTRUCTED


# ===========================================================================
# COMP-013 — BatchUpdate suppresses per-mutation events and emits one Reset
# ===========================================================================


@pytest.mark.conformance("COMP-013")
def test_COMP_013_batch_update_emits_one_reset() -> None:
    """COMP-013: mutations inside a batch produce exactly one Reset at exit."""
    hub = _hub()
    disp = _dispatcher()

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder().name("comp").services(hub, disp).children(lambda: ()).build()
    )
    composite.construct()

    events: list[CollectionChangedEvent] = []
    composite.on_collection_changed.subscribe(events.append)

    with composite.batch_update():
        composite.append(_build_child("a", hub=hub, dispatcher=disp))
        composite.append(_build_child("b", hub=hub, dispatcher=disp))
        composite.append(_build_child("c", hub=hub, dispatcher=disp))

    assert len(events) == 1, f"Expected one Reset event, got {[e.action for e in events]}"
    assert events[0].action == "reset"
    assert len(composite) == 3


# ===========================================================================
# COMP-025 — current(selector) drives initial-current during construct
# ===========================================================================


@pytest.mark.conformance("COMP-025")
def test_COMP_025_current_selector_drives_initial_selection() -> None:
    """COMP-025: current(selector) runs once during each construct, after all
    children reach Constructed and before the composite reaches Constructed.
    The selector's return value becomes current. A later construct and the
    construct phase of a reconstruct run the selector again. See spec/06 §3.2
    and ADR-0042.
    """
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child(name, hub=hub, dispatcher=disp) for name in ("a", "b", "c")]

    selector_calls = 0
    seen_child_statuses: list[list[ConstructionStatus]] = []
    seen_composite_status: list[ConstructionStatus] = []

    def selector(xs: Iterable[ComponentVM]) -> ComponentVM:
        nonlocal selector_calls
        selector_calls += 1
        seen_child_statuses.append([child.status for child in children])
        seen_composite_status.append(composite.status)
        return list(xs)[1]

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .current(selector)
        .build()
    )

    composite.construct()

    assert composite.current is children[1]
    assert selector_calls == 1, "the selector must run exactly once during construct"
    assert seen_child_statuses == [[ConstructionStatus.CONSTRUCTED] * 3], (
        "the selector must run after every child reached Constructed"
    )
    assert seen_composite_status == [ConstructionStatus.CONSTRUCTING], (
        "the selector must run before the composite reached Constructed"
    )

    # The selector runs on every construct: destruct clears current
    # (COMP-005), and the next construct runs the selector again.
    composite.select_component(children[2])
    assert composite.current is children[2]
    composite.destruct()
    assert composite.current is None, "destruct must clear current (COMP-005)"
    composite.construct()
    assert selector_calls == 2, "the selector must run again on a later construct"
    assert composite.current is children[1]

    # Reconstruct runs a construct phase, so the selector runs again.
    composite.reconstruct()
    assert selector_calls == 3, "the selector must run during the construct phase of a reconstruct"
    assert composite.current is children[1]
    assert composite.status == ConstructionStatus.CONSTRUCTED

    # A null-returning selector leaves current None and publishes no
    # PropertyChangedMessage('current').
    hub2 = _hub()
    children2 = [_build_child(name, hub=hub2, dispatcher=disp) for name in ("a", "b", "c")]
    prop_msgs = _prop_messages(hub2)
    composite2: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("composite2")
        .services(hub2, disp)
        .children(lambda: children2)
        .current(lambda xs: None)
        .build()
    )
    composite2.construct()

    assert composite2.current is None
    assert [m for m in prop_msgs if m.property_name == "current"] == [], (
        "a null-returning current selector must publish no PropertyChangedMessage('current')"
    )


# ===========================================================================
# COMP-026 — on_current_changed fires after each current transition
# ===========================================================================


@pytest.mark.conformance("COMP-026")
def test_COMP_026_on_current_changed_fires_after_each_change() -> None:
    """COMP-026: on_current_changed(callback) is invoked synchronously after every
    current transition. Receives the new current value (may be None). See
    spec/06 §3.2 and ADR-0042.
    """
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child(name, hub=hub, dispatcher=disp) for name in ("a", "b", "c")]
    observed: list[ComponentVM | None] = []
    order: list[str] = []
    composite_ref: list[CompositeVM[ComponentVM]] = []

    def on_current(vm: ComponentVM | None) -> None:
        observed.append(vm)
        order.append(f"callback:{vm.name if vm is not None else None}")

    def on_hub(m: object) -> None:
        if (
            isinstance(m, PropertyChangedMessage)
            and m.property_name == "current"
            and composite_ref
            and m.sender_object is composite_ref[0]
        ):
            cur = composite_ref[0].current
            order.append(f"message:{cur.name if cur is not None else None}")

    hub.messages.subscribe(on_hub)

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .on_current_changed(on_current)
        .build()
    )
    composite_ref.append(composite)

    composite.construct()
    assert composite.current is None
    composite.select_component(children[1])
    composite.deselect_component(children[1])

    assert observed == [children[1], None]
    # Each callback runs after its PropertyChangedMessage("current").
    assert order == ["message:b", "callback:b", "message:None", "callback:None"]

    # Combined current(first) + on_current_changed: the initial-selector
    # assignment fires the hook exactly once with the first child.
    hub2 = _hub()
    children2 = [_build_child(name, hub=hub2, dispatcher=disp) for name in ("a", "b")]
    observed2: list[ComponentVM | None] = []
    composite2: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite2")
        .services(hub2, disp)
        .children(lambda: children2)
        .current(lambda xs: next(iter(xs)))
        .on_current_changed(observed2.append)
        .build()
    )
    composite2.construct()

    assert observed2 == [children2[0]]

    reentrant: CompositeVM[ComponentVM] | None = None
    reentrant_hub = _hub()
    reentrant_child = _build_child("reentrant", hub=reentrant_hub, dispatcher=disp)

    callback_statuses: list[ConstructionStatus] = []

    def dispose_reentrant(selected: ComponentVM | None) -> None:
        assert reentrant is not None
        assert selected is reentrant_child
        callback_statuses.append(selected.status)
        reentrant.dispose()

    reentrant = (
        CompositeVMBuilder[ComponentVM]()
        .name("reentrant-composite")
        .services(reentrant_hub, disp)
        .children(lambda: [reentrant_child])
        .on_current_changed(dispose_reentrant)
        .build()
    )
    reentrant.construct()

    reentrant.select_component(reentrant_child)

    assert callback_statuses == [ConstructionStatus.CONSTRUCTED]
    assert reentrant.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("COMP-026")
def test_COMP_026_blocked_current_flag_notification_leaves_final_current_flag() -> None:
    """COMP-026: while one child's current-flag notification is blocked, another
    thread selecting a different child completes, and exactly the final current
    child has its current flag set."""
    composite, _ = _build_composite()
    first = _build_child("first")
    second = _build_child("second")
    third = _build_child("third")
    composite.append(first)
    composite.append(second)
    composite.append(third)
    composite.current = first
    entered = Event()
    release = Event()

    def block_first_publication(property_name: str) -> None:
        if property_name == "is_current" and not first.is_current:
            entered.set()
            assert wait_event(release, 2 * HANG_GUARD)

    subscription = first.property_changed.subscribe(block_first_publication)
    first_thread = Thread(target=lambda: setattr(composite, "current", second), daemon=True)
    second_thread = Thread(target=lambda: setattr(composite, "current", third), daemon=True)
    first_thread.start()
    assert wait_event(entered)
    second_thread.start()
    join_thread(second_thread)
    later_completed_while_blocked = not second_thread.is_alive()
    release.set()
    join_thread(first_thread)
    subscription.dispose()

    assert later_completed_while_blocked, "the later assignment must not wait on the blocked one"
    assert not first_thread.is_alive()
    assert composite.current is third
    assert [c.is_current for c in (first, second, third)] == [False, False, True]


@pytest.mark.conformance("COMP-026")
def test_COMP_026_opposing_current_callbacks_do_not_deadlock() -> None:
    """Current callbacks on two composites cannot retain opposing membership gates."""
    dispatcher = _dispatcher()
    barrier = Barrier(2)
    broken: list[BrokenBarrierError] = []
    refs: dict[str, CompositeVM[ComponentVM]] = {}
    first = {"a": True, "b": True}

    hub_a, hub_b = _hub(), _hub()
    child_a = _build_child("a", hub=hub_a, dispatcher=dispatcher)
    child_b = _build_child("b", hub=hub_b, dispatcher=dispatcher)

    def cross(key: str, target: str, child: ComponentVM) -> Callable[[ComponentVM | None], None]:
        def callback(_: ComponentVM | None) -> None:
            if not first[key]:
                return
            first[key] = False
            # Each callback waits for the other, so the cross-selections overlap.
            try:
                barrier.wait(HANG_GUARD)
            except BrokenBarrierError as error:
                broken.append(error)
                return
            target_vm = refs[target]
            if target_vm.current is not child:
                target_vm.select_component(child)

        return callback

    composite_a = (
        CompositeVMBuilder[ComponentVM]()
        .name("a")
        .services(hub_a, dispatcher)
        .children(lambda: [child_a])
        .on_current_changed(cross("a", "b", child_b))
        .build()
    )
    composite_b = (
        CompositeVMBuilder[ComponentVM]()
        .name("b")
        .services(hub_b, dispatcher)
        .children(lambda: [child_b])
        .on_current_changed(cross("b", "a", child_a))
        .build()
    )
    refs.update(a=composite_a, b=composite_b)
    composite_a.construct()
    composite_b.construct()

    thread_a = Thread(target=lambda: composite_a.select_component(child_a), daemon=True)
    thread_b = Thread(target=lambda: composite_b.select_component(child_b), daemon=True)
    thread_a.start()
    thread_b.start()
    join_thread(thread_a, 2 * HANG_GUARD)
    join_thread(thread_b, 2 * HANG_GUARD)

    assert not thread_a.is_alive()
    assert not thread_b.is_alive()
    assert broken == []
    assert composite_a.current is child_a
    assert composite_b.current is child_b


@pytest.mark.conformance("COMP-026")
def test_COMP_026_collection_and_current_callbacks_do_not_deadlock() -> None:
    """A collection callback cannot wait on a coordinator held by a disposer."""
    script = textwrap.dedent(
        """
        import time
        from threading import Event, Thread

        from vmx.components.builders import ComponentVMBuilder
        from vmx.composites.builders import CompositeVMBuilder
        from vmx.services.dispatcher import RxDispatcher
        from vmx.services.message_hub import MessageHub

        dispatcher = RxDispatcher.immediate()

        def wait_event(event, bound=HANG_GUARD):
            # tests.liveness.wait_event: wait again until a monotonic deadline passes.
            deadline = time.monotonic() + bound
            while not event.wait(max(0.0, deadline - time.monotonic())):
                if time.monotonic() >= deadline:
                    return event.is_set()
            return True

        def child(name):
            return ComponentVMBuilder().name(name).services(MessageHub(), dispatcher).build()

        def composite(name, callback=None):
            builder = CompositeVMBuilder().name(name).services(
                MessageHub(), dispatcher
            ).children(lambda: ())
            if callback is not None:
                builder = builder.on_current_changed(callback)
            return builder.build()

        b_transaction_entered = Event()
        a_callback_entered = Event()
        b = composite("b")

        def on_a_current(_):
            a_callback_entered.set()
            assert wait_event(b_transaction_entered)
            b.dispose()

        a_item = child("a-item")
        a_item.construct()
        a = composite("a", on_a_current)
        a.add(a_item)
        a.construct()
        b.construct()
        b_item = child("b-item")
        b_item.construct()

        def on_b_collection(_):
            b_transaction_entered.set()
            b.select_component(b_item)

        subscription = b.on_collection_changed.subscribe(on_b_collection)
        errors = []

        def run(action):
            try:
                action()
            except BaseException as error:
                errors.append(error)

        thread_a = Thread(target=lambda: run(lambda: a.select_component(a_item)))
        thread_a.start()
        assert wait_event(a_callback_entered)
        thread_b = Thread(target=lambda: run(lambda: b.add(b_item)))
        thread_b.start()
        thread_a.join()
        thread_b.join()
        subscription.dispose()
        assert errors == []
        assert b.status.name == "DISPOSED"
        assert b_item.status.name == "DISPOSED"
        """
    ).replace("HANG_GUARD", repr(HANG_GUARD))

    try:
        subprocess.run([sys.executable, "-c", script], check=True, timeout=2 * HANG_GUARD)
    except subprocess.TimeoutExpired:
        pytest.fail("current and collection callbacks deadlocked across composites")


def test_current_callback_disposal_preserves_remove_and_reset_events() -> None:
    """Deferred disposal completes only after the structural event is published."""
    dispatcher = _dispatcher()

    def exercise(*, clear: bool) -> list[str]:
        child = _build_child("child", dispatcher=dispatcher)
        holder: list[CompositeVM[ComponentVM]] = []

        def dispose_when_cleared(selected: ComponentVM | None) -> None:
            if selected is None:
                holder[0].dispose()

        composite = (
            CompositeVMBuilder[ComponentVM]()
            .name("composite")
            .services(_hub(), dispatcher)
            .children(lambda: [child])
            .on_current_changed(dispose_when_cleared)
            .build()
        )
        holder.append(composite)
        composite.construct()
        composite.select_component(child)
        events: list[str] = []
        composite.on_collection_changed.subscribe(lambda event: events.append(event.action))

        if clear:
            composite.clear()
        else:
            assert composite.remove(child)

        assert composite.status is ConstructionStatus.DISPOSED
        return events

    assert exercise(clear=False) == ["remove"]
    assert exercise(clear=True) == ["reset"]


@pytest.mark.conformance("COMP-040")
def test_auto_construct_rollback_destructs_child_after_destination_disposal() -> None:
    destination_ref: list[CompositeVM[ComponentVM]] = []
    hub, dispatcher = _hub(), _dispatcher()
    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(lambda: destination_ref[0].dispose())
        .build()
    )
    destination = (
        CompositeVMBuilder[ComponentVM]()
        .name("destination")
        .services(hub, dispatcher)
        .auto_construct_on_add(True)
        .children(lambda: ())
        .build()
    )
    destination_ref.append(destination)
    destination.construct()

    with pytest.raises(RuntimeError, match="disposing"):
        destination.append(child)

    assert destination.snapshot() == ()
    assert child.status is ConstructionStatus.DESTRUCTED
    assert destination.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("COMP-040")
def test_COMP_040_population_disposal_rolls_back_constructed_child() -> None:
    destination_ref: list[CompositeVM[ComponentVM]] = []
    hub, dispatcher = _hub(), _dispatcher()
    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(lambda: destination_ref[0].dispose())
        .build()
    )
    destination = (
        CompositeVMBuilder[ComponentVM]()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: (child,))
        .build()
    )
    destination_ref.append(destination)

    with pytest.raises((RuntimeError, StatusTransitionError)):
        destination.construct()

    assert destination.snapshot() == ()
    assert child.status is ConstructionStatus.DESTRUCTED
    assert destination.status is ConstructionStatus.DISPOSED


def test_attachment_error_precedes_deferred_destination_disposal_error() -> None:
    hub, dispatcher = _hub(), _dispatcher()
    destination = _DisposeFailingComposite(
        name="destination",
        hint="",
        hub=hub,
        dispatcher=dispatcher,
        auto_construct_on_add=True,
    )

    def fail_attachment() -> None:
        destination.dispose()
        raise RuntimeError("attachment failure")

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(fail_attachment)
        .build()
    )
    destination.construct()

    with pytest.raises(RuntimeError, match="attachment failure"):
        destination.append(child)


# ===========================================================================
# COMP-027 — add sets a child's parent; remove clears it
# ===========================================================================


@pytest.mark.conformance("COMP-027")
def test_COMP_027_add_sets_parent_remove_clears_it() -> None:
    """COMP-027: adding a child to a Constructed composite sets the child's internal
    parent back-reference (the child becomes selectable and select() delegates
    through it); removing the child clears it (no longer selectable, select() is a
    no-op). parent is not observable, so the wiring is asserted through the public
    selection surface. See spec/05 §6.1, spec/01 §1.3, and ADR-0050.
    """
    hub = _hub()
    disp = _dispatcher()
    composite, _ = _build_composite(hub=hub, dispatcher=disp)
    composite.construct()

    child = _build_child("c", hub=hub, dispatcher=disp)
    child.construct()

    # No parent yet → not selectable.
    assert not child.can_select()

    # add wires parent → selectable, and select() delegates through it.
    composite.add(child)
    assert child.can_select()
    child.select()
    assert composite.current is child
    assert child.is_current

    # deselect, then remove: remove clears parent → not selectable, select() no-op.
    child.deselect()
    assert composite.current is None
    assert composite.remove(child)
    assert not child.can_select()
    child.select()  # no-op: parent is None
    assert composite.current is None


@pytest.mark.conformance("COMP-038")
def test_COMP_038_add_transfers_child_from_previous_parent() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    child = _build_child("c", hub=hub, dispatcher=dispatcher)
    old_parent.add(child)
    old_parent.construct()
    group: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("group").services(hub, dispatcher).children(lambda: ()).build()
    )

    group.add(child)

    assert list(old_parent) == []
    assert list(group) == [child]
    assert child.status is ConstructionStatus.CONSTRUCTED
    assert not old_parent.remove(child)

    next_parent, _ = _build_composite("next", hub=hub, dispatcher=dispatcher)
    next_parent.construct()
    next_parent.add(child)
    assert list(group) == []
    assert child.can_select()
    child.select()
    assert next_parent.current is child


@pytest.mark.conformance("COMP-039")
def test_COMP_039_duplicate_and_cycle_rejection_is_mutation_free() -> None:
    parent, hub = _build_composite()
    child = _build_child(hub=hub)
    parent.add(child)
    events: list[CollectionChangedEvent] = []
    parent.on_collection_changed.subscribe(events.append)

    parent.construct()
    parent.current = child
    parent_link = child._parent

    with pytest.raises(ValueError):
        parent.add(child)

    assert list(parent) == [child]
    assert events == []
    assert child._parent is parent_link
    assert parent.current is child
    assert child.is_current is True
    assert child.status is ConstructionStatus.CONSTRUCTED

    outer, _ = _build_composite("outer", hub=hub)
    inner, _ = _build_composite("inner", hub=hub)
    outer.add(inner)  # type: ignore[arg-type]
    outer_events: list[CollectionChangedEvent] = []
    inner_events: list[CollectionChangedEvent] = []
    outer.on_collection_changed.subscribe(outer_events.append)
    inner.on_collection_changed.subscribe(inner_events.append)
    with pytest.raises(ValueError):
        inner.add(outer)  # type: ignore[arg-type]
    assert list(outer) == [inner]
    assert list(inner) == []
    assert outer._parent is None

    # Self-attach is rejected with the same mutation-free guarantee.
    with pytest.raises(ValueError):
        outer.add(outer)  # type: ignore[arg-type]
    assert list(outer) == [inner]
    assert outer._parent is None
    assert outer.status is ConstructionStatus.DESTRUCTED
    assert outer_events == []
    assert inner_events == []

    group: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("group").services(hub, _dispatcher()).children(lambda: ()).build()
    )
    with pytest.raises(ValueError):
        group.add(group)  # type: ignore[arg-type]
    assert list(group) == []
    assert group._parent is None

    # A group refuses a duplicate add with the same mutation-free guarantee.
    group_child = _build_child("grouped", hub=hub)
    group.add(group_child)
    group_parent_link = group_child._parent
    group_status = group_child.status
    group_events: list[CollectionChangedEvent] = []
    group.on_collection_changed.subscribe(group_events.append)
    with pytest.raises(ValueError):
        group.add(group_child)
    assert list(group) == [group_child]
    assert group_child._parent is group_parent_link
    assert group_child.status is group_status
    assert group_events == []


@pytest.mark.conformance("COMP-039")
def test_COMP_039_membership_uses_identity_when_children_override_equality() -> None:
    child = _build_equal_child("same")
    foreign = _build_equal_child("same")
    comp: CompositeVM[_EqualByNameComponent] = (
        CompositeVMBuilder()
        .name("comp")
        .services(_hub(), _dispatcher())
        .children(lambda: ())
        .build()
    )
    comp.add(child)
    child.construct()

    assert foreign not in comp
    with pytest.raises(ValueError):
        comp.index(foreign)
    assert comp.can_select_component(foreign) is False
    with pytest.raises(ValueError):
        comp.current = foreign
    assert comp.remove(foreign) is False
    assert list(comp) == [child]

    group_child = _build_equal_child("group-same")
    group_foreign = _build_equal_child("group-same")
    group: GroupVM[_EqualByNameComponent] = (
        GroupVMBuilder().name("group").services(_hub(), _dispatcher()).children(lambda: ()).build()
    )
    group.add(group_child)

    assert group_foreign not in group
    assert group.index_of(group_foreign) == -1
    assert group.remove(group_foreign) is False
    assert list(group) == [group_child]


@pytest.mark.conformance("COMP-040")
def test_COMP_040_failed_transfer_restores_parent_index_and_current() -> None:
    hub = _hub()
    dispatcher = _dispatcher()

    def fail_construct() -> None:
        raise RuntimeError("boom")

    child = (
        ComponentVMBuilder()
        .name("failing")
        .services(hub, dispatcher)
        .on_construct(fail_construct)
        .build()
    )
    sibling = _build_child("sibling", hub=hub, dispatcher=dispatcher)
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    old_parent.add(sibling)
    old_parent.add(child)
    old_parent.current = child
    destination: GroupVM[ComponentVM] = (
        GroupVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    destination.construct()
    events: list[str] = []
    old_parent.on_collection_changed.subscribe(lambda _event: events.append("old"))
    destination.on_collection_changed.subscribe(lambda _event: events.append("new"))

    with pytest.raises(RuntimeError, match="boom"):
        destination.add(child)

    assert list(old_parent) == [sibling, child]
    assert old_parent.current is child
    assert child.is_current
    assert child.status is ConstructionStatus.DESTRUCTED
    assert list(destination) == []
    assert events == []

    # A later failure in lazy population rolls back every earlier transfer and
    # leaves the population attempt retryable.
    bulk_destination: GroupVM[ComponentVM]

    def assert_complete_population() -> None:
        assert len(bulk_destination) == 2

    first = (
        ComponentVMBuilder()
        .name("first")
        .services(hub, dispatcher)
        .on_construct(assert_complete_population)
        .build()
    )
    blocker = (
        ComponentVMBuilder()
        .name("bulk-failing")
        .services(hub, dispatcher)
        .on_construct(fail_construct)
        .build()
    )
    bulk_old, _ = _build_composite("bulk-old", hub=hub, dispatcher=dispatcher)
    bulk_old.add(first)
    batch = [first, blocker]
    bulk_destination = (
        GroupVMBuilder[ComponentVM]()
        .name("bulk-destination")
        .services(hub, dispatcher)
        .children(lambda: tuple(batch))
        .build()
    )
    bulk_events: list[str] = []
    bulk_old.on_collection_changed.subscribe(lambda _event: bulk_events.append("old"))
    bulk_destination.on_collection_changed.subscribe(lambda _event: bulk_events.append("new"))

    with pytest.raises(RuntimeError, match="boom"):
        bulk_destination.construct()

    assert list(bulk_old) == [first]
    assert first.status is ConstructionStatus.DESTRUCTED
    assert list(bulk_destination) == []
    assert bulk_events == []
    batch.clear()
    bulk_destination.construct()
    assert list(bulk_destination) == []


@pytest.mark.conformance("COMP-040")
def test_COMP_040_defers_old_composite_disposal_until_transfer_commits() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    destination: GroupVM[ComponentVM] = (
        GroupVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(old_parent.dispose)
        .build()
    )
    old_parent.add(child)
    destination.construct()

    destination.add(child)

    assert old_parent.status is ConstructionStatus.DISPOSED
    assert list(old_parent) == []
    assert list(destination) == [child]
    assert child.status is ConstructionStatus.CONSTRUCTED
    assert child._parent is not None
    assert child._parent.owner is destination


@pytest.mark.conformance("COMP-040")
def test_COMP_040_rolls_back_before_deferred_old_group_disposal() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )

    def dispose_then_fail() -> None:
        old_parent.dispose()
        raise RuntimeError("boom")

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(dispose_then_fail)
        .build()
    )
    old_parent.add(child)
    destination.construct()

    with pytest.raises(RuntimeError, match="boom"):
        destination.add(child)

    assert old_parent.status is ConstructionStatus.DISPOSED
    assert list(old_parent) == [child]
    assert list(destination) == []
    assert child.status is ConstructionStatus.DISPOSED
    assert child._parent is not None
    assert child._parent.owner is old_parent


@pytest.mark.conformance("COMP-040")
def test_COMP_040_reentrant_structural_mutation_is_rejected_before_mutation() -> None:
    """COMP-040: re-entrant structural mutation of either protected container
    from the transfer hook is rejected before any mutation."""
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    sibling = _build_child("sibling", hub=hub, dispatcher=dispatcher)
    intruder_old = _build_child("intruder-old", hub=hub, dispatcher=dispatcher)
    intruder_new = _build_child("intruder-new", hub=hub, dispatcher=dispatcher)
    rejections: list[BaseException] = []
    observed: list[tuple[list[str], list[str]]] = []

    def reenter() -> None:
        for container, intruder in ((old_parent, intruder_old), (destination, intruder_new)):
            try:
                container.add(intruder)
            except Exception as error:
                rejections.append(error)
        observed.append(([c.name for c in old_parent], [c.name for c in destination]))

    child = (
        ComponentVMBuilder().name("child").services(hub, dispatcher).on_construct(reenter).build()
    )
    old_parent.add(sibling)
    old_parent.add(child)
    destination.construct()
    events: list[str] = []
    old_parent.on_collection_changed.subscribe(lambda e: events.append(f"old:{e.action}"))
    destination.on_collection_changed.subscribe(lambda e: events.append(f"new:{e.action}"))

    destination.add(child)

    assert len(rejections) == 2
    assert all(isinstance(error, RuntimeError) for error in rejections)
    # Neither intruder was attached; no partial mutation leaked from the hook.
    assert intruder_old._parent is None
    assert intruder_new._parent is None
    assert all("intruder-old" not in old and "intruder-new" not in new for old, new in observed)
    assert list(old_parent) == [sibling]
    assert list(destination) == [child]
    assert events == ["old:remove", "new:add"]


@pytest.mark.conformance("COMP-040")
def test_COMP_040_replacement_rollback_precedes_deferred_destination_disposal() -> None:
    """COMP-040: replacement rollback restores the displaced member before a
    deferred destination disposal takes its terminal membership snapshot."""
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    displaced = _build_child("displaced", hub=hub, dispatcher=dispatcher)
    destination.add(displaced)
    destination.construct()

    def dispose_destination_then_fail() -> None:
        destination.dispose()
        raise RuntimeError("boom")

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(dispose_destination_then_fail)
        .build()
    )
    old_parent.add(child)

    with pytest.raises(RuntimeError, match="boom"):
        destination[0] = child

    # The displaced member was restored before the terminal snapshot, so the
    # deferred disposal cascaded into it; the transferred child went home.
    assert destination.status is ConstructionStatus.DISPOSED
    assert list(destination) == [displaced]
    assert displaced.status is ConstructionStatus.DISPOSED
    assert displaced._parent is not None and displaced._parent.owner is destination
    assert list(old_parent) == [child]
    assert child._parent is not None and child._parent.owner is old_parent
    assert child.status is ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("COMP-040")
def test_COMP_040_lifecycle_compensation_failure_is_surfaced() -> None:
    """COMP-040: when required lifecycle compensation itself raises, the
    rollback failure is surfaced rather than swallowed."""
    hub = _hub()
    dispatcher = _dispatcher()

    def fail_compensation() -> None:
        raise RuntimeError("compensation failed")

    def fail_population() -> None:
        raise RuntimeError("population failed")

    compensated = (
        ComponentVMBuilder()
        .name("compensated")
        .services(hub, dispatcher)
        .on_destruct(fail_compensation)
        .build()
    )
    blocker = (
        ComponentVMBuilder()
        .name("blocker")
        .services(hub, dispatcher)
        .on_construct(fail_population)
        .build()
    )
    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, dispatcher)
        .children(lambda: [compensated, blocker])
        .build()
    )

    with pytest.raises(RuntimeError, match="compensation failed") as failure:
        composite.construct()

    assert isinstance(failure.value.__cause__, RuntimeError)
    assert str(failure.value.__cause__) == "population failed"
    assert composite.snapshot() == ()


@pytest.mark.conformance("COMP-040")
@pytest.mark.parametrize("kind", ["composite", "group"])
@pytest.mark.parametrize("operation", ["add", "insert", "replace"])
def test_COMP_040_rollback_error_carries_original_and_compensation_failure(
    kind: str, operation: str
) -> None:
    """COMP-040: a failed add, insert or replacement whose compensation also
    fails raises the first compensation failure from the original failure, so
    ``__cause__`` is the original failure (ADR-0218)."""
    hub = _hub()
    dispatcher = _dispatcher()
    builder: Any = CompositeVMBuilder() if kind == "composite" else GroupVMBuilder()
    container: Any = (
        builder.name("container")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    member = _build_child("member", hub=hub, dispatcher=dispatcher)
    container.add(member)
    container.construct()

    def fail_compensation() -> None:
        raise RuntimeError("compensation failed")

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_destruct(fail_compensation)
        .build()
    )
    hub.messages.subscribe(
        lambda m: (
            container.dispose()
            if isinstance(m, ConstructionStatusChangedMessage)
            and m.sender is child
            and m.status is ConstructionStatus.CONSTRUCTED
            else None
        )
    )

    with pytest.raises(RuntimeError, match="compensation failed") as failure:
        if operation == "add":
            container.add(child)
        elif operation == "insert":
            container.insert(0, child)
        else:
            container[0] = child

    assert isinstance(failure.value.__cause__, RuntimeError)
    assert "disposing" in str(failure.value.__cause__)
    assert child._parent is None


@pytest.mark.conformance("COMP-040")
def test_COMP_040_deferred_disposal_failure_follows_committed_transfer_events() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )
    moving = _DisposeFailingComponent(
        name="moving",
        hint="",
        hub=hub,
        dispatcher=dispatcher,
        on_construct=old_parent.dispose,
    )
    failing_sibling = _DisposeFailingComponent(
        name="failing-sibling", hint="", hub=hub, dispatcher=dispatcher
    )
    old_parent.add(moving)
    old_parent.add(failing_sibling)
    destination.construct()
    events: list[str] = []
    old_parent.on_collection_changed.subscribe(lambda _event: events.append("old:remove"))
    destination.on_collection_changed.subscribe(lambda _event: events.append("new:add"))

    with pytest.raises(RuntimeError, match="dispose failure"):
        destination.add(moving)

    assert events == ["old:remove", "new:add"]
    assert old_parent.status is ConstructionStatus.DISPOSED
    assert failing_sibling.status is ConstructionStatus.DISPOSED
    assert list(destination) == [moving]
    assert moving._parent is not None and moving._parent.owner is destination


@pytest.mark.conformance("COMP-040")
def test_COMP_040_attachment_failure_precedes_deferred_disposal_failure() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )

    def dispose_then_fail() -> None:
        old_parent.dispose()
        raise RuntimeError("attachment failure")

    moving = _DisposeFailingComponent(
        name="moving",
        hint="",
        hub=hub,
        dispatcher=dispatcher,
        on_construct=dispose_then_fail,
    )
    old_parent.add(moving)
    destination.construct()

    with pytest.raises(RuntimeError, match="attachment failure"):
        destination.add(moving)

    assert old_parent.status is ConstructionStatus.DISPOSED
    assert moving.status is ConstructionStatus.DISPOSED
    assert list(old_parent) == [moving]
    assert list(destination) == []


@pytest.mark.conformance("COMP-040")
def test_COMP_040_late_disposal_failure_does_not_retry_committed_population() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    moving = _DisposeFailingComponent(
        name="moving",
        hint="",
        hub=hub,
        dispatcher=dispatcher,
        on_construct=old_parent.dispose,
    )
    failing_sibling = _DisposeFailingComponent(
        name="failing-sibling", hint="", hub=hub, dispatcher=dispatcher
    )
    old_parent.add(moving)
    old_parent.add(failing_sibling)
    factory_calls = 0

    def children() -> tuple[ComponentVM, ...]:
        nonlocal factory_calls
        factory_calls += 1
        return (moving,)

    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("destination")
        .services(hub, dispatcher)
        .children(children)
        .build()
    )
    events: list[str] = []
    old_parent.on_collection_changed.subscribe(lambda _event: events.append("old:remove"))
    destination.on_collection_changed.subscribe(lambda _event: events.append("new:add"))

    with pytest.raises(RuntimeError, match="dispose failure"):
        destination.construct()

    assert events == ["old:remove", "new:add"]
    assert factory_calls == 1
    assert list(destination) == [moving]

    destination.construct()

    assert factory_calls == 1
    assert destination.status is ConstructionStatus.CONSTRUCTED


@pytest.mark.conformance("COMP-040")
@pytest.mark.conformance("LIFE-015")
def test_COMP_040_concurrent_old_parent_disposal_waits_for_transfer_commit() -> None:
    hook_entered = Event()
    release_hook = Event()
    disposal_started = Event()
    disposal_done = Event()
    errors: list[BaseException] = []
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("old").services(hub, dispatcher).children(lambda: ()).build()
    )
    destination: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .auto_construct_on_add(True)
        .build()
    )

    def block_construct() -> None:
        hook_entered.set()
        assert wait_event(release_hook)

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(block_construct)
        .build()
    )
    old_parent.add(child)
    destination.construct()

    def transfer() -> None:
        try:
            destination.add(child)
        except BaseException as error:
            errors.append(error)

    def dispose() -> None:
        disposal_started.set()
        old_parent.dispose()
        disposal_done.set()

    transfer_thread = Thread(target=transfer, daemon=True)
    transfer_thread.start()
    assert wait_event(hook_entered)
    disposal_thread = Thread(target=dispose, daemon=True)
    disposal_thread.start()
    assert wait_event(disposal_started)
    assert not disposal_done.wait(0.05)

    release_hook.set()
    join_thread(transfer_thread)
    join_thread(disposal_thread)
    assert not transfer_thread.is_alive()
    assert not disposal_thread.is_alive()
    assert errors == []
    assert old_parent.status is ConstructionStatus.DISPOSED
    assert list(old_parent) == []
    assert list(destination) == [child]
    assert child.status is ConstructionStatus.CONSTRUCTED


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_dispose_during_admitted_hook_defers_cleanup_once() -> None:
    """LIFE-015: dispose requested while an admitted construct hook runs does
    not overlap the hook, cleans up exactly once after the hook releases, and
    terminal supersession skips the post-hook child population/construction."""
    hook_entered = Event()
    release_hook = Event()
    hook_active = Event()
    overlaps: list[str] = []
    cleanups: list[str] = []
    factory_calls = 0
    hub = _hub()
    dispatcher = _dispatcher()
    child = _build_child("child", hub=hub, dispatcher=dispatcher)

    def block_construct() -> None:
        hook_active.set()
        hook_entered.set()
        assert wait_event(release_hook)
        hook_active.clear()

    def children() -> list[ComponentVM]:
        nonlocal factory_calls
        factory_calls += 1
        return [child]

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, dispatcher)
        .on_construct(block_construct)
        .children(children)
        .build()
    )
    original_on_dispose = composite._on_dispose

    def counting_on_dispose() -> None:
        if hook_active.is_set():
            overlaps.append("cleanup overlapped admitted hook")
        cleanups.append("comp")
        original_on_dispose()

    composite._on_dispose = counting_on_dispose  # type: ignore[method-assign]
    statuses: list[ConstructionStatus] = []
    hub.messages.subscribe(
        lambda m: (
            statuses.append(m.status)
            if isinstance(m, ConstructionStatusChangedMessage) and m.sender is composite
            else None
        )
    )
    construct_errors: list[BaseException] = []

    def construct() -> None:
        try:
            composite.construct()
        except BaseException as error:
            construct_errors.append(error)

    constructor = Thread(target=construct, daemon=True)
    constructor.start()
    assert wait_event(hook_entered)
    disposer = Thread(target=composite.dispose, daemon=True)
    disposer.start()
    disposer.join(0.05)
    assert cleanups == [], "terminal cleanup must not run while the hook holds its lease"

    release_hook.set()
    join_thread(constructor)
    join_thread(disposer)
    assert not constructor.is_alive()
    assert not disposer.is_alive()
    composite.dispose()

    assert overlaps == []
    assert cleanups == ["comp"]
    assert composite.status is ConstructionStatus.DISPOSED
    assert ConstructionStatus.CONSTRUCTED not in statuses
    assert statuses.count(ConstructionStatus.DISPOSED) == 1
    # Terminal supersession: the superseded construct calls no factory and
    # attaches nothing, and construct() returns without an error (ADR-0218).
    assert list(composite) == []
    assert child._parent is None
    assert child.status is ConstructionStatus.DESTRUCTED
    assert construct_errors == []
    assert factory_calls == 0


def _superseded_container(
    kind: str,
    hub: MessageHub,
    factory: Callable[[], list[Any]],
    on_construct: Callable[[], None],
) -> object:
    """A container of *kind* with children factory *factory* and hook *on_construct*."""
    dispatcher = _dispatcher()
    if kind == "composite":
        return (
            CompositeVMBuilder()
            .name("comp")
            .services(hub, dispatcher)
            .on_construct(on_construct)
            .children(factory)
            .build()
        )
    if kind == "composite-of":
        return (
            CompositeVMOfBuilder[object, ComponentVMOf[object]]()
            .name("comp")
            .services(hub, dispatcher)
            .on_construct(on_construct)
            .children_models(factory)
            .child_model_to_child_view_model(
                lambda model: (
                    ComponentVMOfBuilder[object]()
                    .name("child")
                    .services(hub, dispatcher)
                    .model(model)
                    .build()
                )
            )
            .build()
        )
    return (
        GroupVMBuilder()
        .name("group")
        .services(hub, dispatcher)
        .on_construct(on_construct)
        .children(factory)
        .build()
    )


@pytest.mark.conformance("LIFE-015")
@pytest.mark.parametrize("kind", ["composite", "composite-of", "group"])
@pytest.mark.parametrize("returns_child", [False, True], ids=["empty", "one-child"])
def test_LIFE_015_superseded_construct_calls_no_factory(kind: str, returns_child: bool) -> None:
    """LIFE-015: a foreign dispose() that supersedes a container's construct
    hook stops the factory population. The factory is not called, nothing is
    attached, and construct() returns without an error (ADR-0218)."""
    hook_entered = Event()
    release_hook = Event()
    factory_calls = 0

    def factory() -> list[Any]:
        nonlocal factory_calls
        factory_calls += 1
        if not returns_child:
            return []
        if kind == "composite-of":
            return [object()]
        return [_build_child("child")]

    def block_construct() -> None:
        hook_entered.set()
        assert wait_event(release_hook)

    hub = _hub()
    container: Any = _superseded_container(kind, hub, factory, block_construct)
    statuses: list[ConstructionStatus] = []
    hub.messages.subscribe(
        lambda m: (
            statuses.append(m.status)
            if isinstance(m, ConstructionStatusChangedMessage) and m.sender is container
            else None
        )
    )
    construct_errors: list[BaseException] = []

    def construct() -> None:
        try:
            container.construct()
        except BaseException as error:
            construct_errors.append(error)

    constructor = Thread(target=construct, daemon=True)
    constructor.start()
    assert wait_event(hook_entered)
    disposer = Thread(target=container.dispose, daemon=True)
    disposer.start()
    disposer.join(0.1)
    release_hook.set()
    join_thread(constructor)
    join_thread(disposer)
    assert not constructor.is_alive()
    assert not disposer.is_alive()

    assert construct_errors == []
    assert factory_calls == 0
    assert statuses == [ConstructionStatus.CONSTRUCTING, ConstructionStatus.DISPOSED]
    assert list(container) == []
    assert container.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_opposing_hook_disposals_do_not_deadlock() -> None:
    """LIFE-015: two admitted hooks that each dispose the other's container
    complete without deadlock and both containers reach Disposed once."""
    barrier = Barrier(2)
    composites: list[CompositeVM[ComponentVM]] = []
    disposed_counts = [0, 0]

    def hook(index: int) -> None:
        barrier.wait(timeout=HANG_GUARD)
        composites[1 - index].dispose()

    for index in range(2):
        hub = _hub()

        def run_hook(index: int = index) -> None:
            hook(index)

        def count_disposed(m: object, index: int = index) -> None:
            if (
                isinstance(m, ConstructionStatusChangedMessage)
                and m.status is ConstructionStatus.DISPOSED
            ):
                disposed_counts[index] += 1

        composite: CompositeVM[ComponentVM] = (
            CompositeVMBuilder()
            .name(f"comp-{index}")
            .services(hub, _dispatcher())
            .on_construct(run_hook)
            .children(lambda: ())
            .build()
        )
        hub.messages.subscribe(count_disposed)
        composites.append(composite)

    construct_errors: list[BaseException] = []

    def construct(vm: CompositeVM[ComponentVM]) -> None:
        try:
            vm.construct()
        except BaseException as error:
            construct_errors.append(error)

    threads = [Thread(target=construct, args=(vm,), daemon=True) for vm in composites]
    for thread in threads:
        thread.start()
    for thread in threads:
        join_thread(thread, 2 * HANG_GUARD)

    assert all(not thread.is_alive() for thread in threads)
    assert construct_errors == [], "each superseded construct() returns without an error"
    assert all(vm.status is ConstructionStatus.DISPOSED for vm in composites)
    assert disposed_counts == [1, 1]


class _CleanupProbe(ComponentVM):
    """Records each terminal cleanup in a shared log."""

    def __init__(self, name: str, hub: MessageHub, log: list[str]) -> None:
        super().__init__(name=name, hint="", hub=hub, dispatcher=_dispatcher())
        self._log = log
        self.cleanups = 0

    def _on_dispose(self) -> None:
        self.cleanups += 1
        self._log.append(f"cleanup:{self.name}")


def _record_constructed(hub: MessageHub, names: list[str]) -> None:
    hub.messages.subscribe(
        lambda m: (
            names.append(m.sender_name)
            if isinstance(m, ConstructionStatusChangedMessage)
            and m.status is ConstructionStatus.CONSTRUCTED
            else None
        )
    )


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_child_cascade_waits_for_admitted_composite_hook() -> None:
    """LIFE-015: a foreign dispose of a composite whose construct hook is
    admitted and blocked cleans no child until the hook releases its lease;
    each child is then cleaned once, and nothing publishes Constructed."""
    hook_entered = Event()
    release_hook = Event()
    log: list[str] = []
    hub = _hub()
    first = _CleanupProbe("first", hub, log)
    second = _CleanupProbe("second", hub, log)

    def block_construct() -> None:
        log.append("hook-enter")
        hook_entered.set()
        assert wait_event(release_hook)
        log.append("hook-exit")

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("comp")
        .services(hub, _dispatcher())
        .on_construct(block_construct)
        .children(lambda: ())
        .build()
    )
    composite.add(first)
    composite.add(second)
    constructed: list[str] = []
    _record_constructed(hub, constructed)
    dispose_errors: list[BaseException] = []
    construct_errors: list[BaseException] = []

    def construct() -> None:
        try:
            composite.construct()
        except BaseException as error:
            construct_errors.append(error)

    def dispose() -> None:
        try:
            composite.dispose()
        except BaseException as error:
            dispose_errors.append(error)

    constructor = Thread(target=construct, daemon=True)
    constructor.start()
    assert wait_event(hook_entered)
    disposer = Thread(target=dispose, daemon=True)
    disposer.start()
    disposer.join(0.1)
    assert not any(entry.startswith("cleanup:") for entry in log), (
        "terminal cleanup must not overlap the admitted hook"
    )

    release_hook.set()
    join_thread(constructor)
    join_thread(disposer)
    assert not constructor.is_alive()
    assert not disposer.is_alive()
    composite.dispose()

    assert construct_errors == [], "a superseded construct() returns without an error"
    assert dispose_errors == []
    hook_exit = log.index("hook-exit")
    assert log.index("cleanup:first") > hook_exit
    assert log.index("cleanup:second") > hook_exit
    assert first.cleanups == 1
    assert second.cleanups == 1
    assert composite.status is ConstructionStatus.DISPOSED
    assert first.status is ConstructionStatus.DISPOSED
    assert second.status is ConstructionStatus.DISPOSED
    assert constructed == []


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_opposing_composite_disposal_defers_child_cascade() -> None:
    """LIFE-015: two composites whose admitted hooks dispose each other. The
    wait graph defers one disposal, child cascade included, to its hook's
    lease release. Every child is cleaned once, only after its own
    container's hook exits, and nothing publishes Constructed."""
    barrier = Barrier(2)
    log: list[str] = []
    composites: list[CompositeVM[ComponentVM]] = []
    children: list[list[_CleanupProbe]] = []
    constructed: list[str] = []

    def hook(index: int) -> None:
        log.append(f"hook-enter:{index}")
        barrier.wait(timeout=HANG_GUARD)
        composites[1 - index].dispose()
        log.append(f"hook-exit:{index}")

    for index in range(2):
        hub = _hub()

        def run_hook(index: int = index) -> None:
            hook(index)

        composite: CompositeVM[ComponentVM] = (
            CompositeVMBuilder()
            .name(f"comp-{index}")
            .services(hub, _dispatcher())
            .on_construct(run_hook)
            .children(lambda: ())
            .build()
        )
        pair = [_CleanupProbe(f"{index}a", hub, log), _CleanupProbe(f"{index}b", hub, log)]
        for child in pair:
            composite.add(child)
        _record_constructed(hub, constructed)
        composites.append(composite)
        children.append(pair)

    construct_errors: list[BaseException] = []

    def construct(vm: CompositeVM[ComponentVM]) -> None:
        try:
            vm.construct()
        except BaseException as error:
            construct_errors.append(error)

    threads = [Thread(target=construct, args=(vm,), daemon=True) for vm in composites]
    for thread in threads:
        thread.start()
    for thread in threads:
        join_thread(thread, 2 * HANG_GUARD)

    assert all(not thread.is_alive() for thread in threads), "disposals must not deadlock"
    assert construct_errors == [], "each superseded construct() returns without an error"
    for index in range(2):
        hook_exit = log.index(f"hook-exit:{index}")
        for child in children[index]:
            assert log.index(f"cleanup:{child.name}") > hook_exit
            assert child.cleanups == 1
            assert child.status is ConstructionStatus.DISPOSED
        assert composites[index].status is ConstructionStatus.DISPOSED
    assert constructed == []


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_same_thread_composite_disposal_inside_hook_cascades_immediately() -> None:
    """LIFE-015: a composite disposed inside its own admitted hook, on the
    hook's thread, cascades immediately, as the base disposes immediately on
    the owner thread. The superseded construct publishes no Constructed."""
    log: list[str] = []
    hub = _hub()
    first = _CleanupProbe("first", hub, log)
    second = _CleanupProbe("second", hub, log)
    holder: list[CompositeVM[ComponentVM]] = []
    factory_calls: list[str] = []

    def hook() -> None:
        log.append("hook-enter")
        holder[0].dispose()
        log.append("dispose-returned")
        log.append("hook-exit")

    def children() -> tuple[ComponentVM, ...]:
        factory_calls.append("factory")
        return ()

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, _dispatcher())
        .on_construct(hook)
        .children(children)
        .build()
    )
    holder.append(composite)
    composite.add(first)
    composite.add(second)
    constructed: list[str] = []
    _record_constructed(hub, constructed)

    # A same-thread dispose supersedes the hook, so construct() returns without an error.
    composite.construct()
    composite.dispose()

    assert log == ["hook-enter", "cleanup:first", "cleanup:second", "dispose-returned", "hook-exit"]
    assert factory_calls == [], "a superseded hook skips the children factory"
    assert first.cleanups == 1
    assert second.cleanups == 1
    assert composite.status is ConstructionStatus.DISPOSED
    assert constructed == []


@pytest.mark.conformance("LIFE-015")
def test_LIFE_015_deferred_dispose_in_hook_refuses_population_attach() -> None:
    """LIFE-015 (ADR-0252 §2.4): a dispose that a current publication defers
    during the construct hook is not an admitted supersession. Population
    still runs: the factory is called once, its attach is refused with the
    disposing error, and construct() raises that error. Nothing attaches, and
    the deferred dispose completes when the publication ends."""
    factory_calls: list[str] = []
    publications: list[ComponentVM | None] = []
    construct_errors: list[BaseException] = []
    holder: list[CompositeVM[ComponentVM]] = []

    def hook() -> None:
        holder[0].dispose()

    def children() -> tuple[ComponentVM, ...]:
        factory_calls.append("factory")
        return (_build_child("late"),)

    def on_current(vm: ComponentVM | None) -> None:
        publications.append(vm)
        if vm is None or len(publications) > 1:
            return
        try:
            holder[0].construct()
        except BaseException as error:
            construct_errors.append(error)

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(_hub(), _dispatcher())
        .on_construct(hook)
        .children(children)
        .on_current_changed(on_current)
        .build()
    )
    holder.append(composite)
    kept = _build_child("kept")
    composite.add(kept)

    composite.current = kept

    assert len(construct_errors) == 1
    assert isinstance(construct_errors[0], RuntimeError)
    assert "cannot attach a child while the container is disposing" in str(construct_errors[0])
    assert factory_calls == ["factory"], "the deferred dispose does not skip population"
    assert list(composite) == [kept]
    assert composite.status is ConstructionStatus.DISPOSED


@pytest.mark.conformance("COMP-041")
def test_COMP_041_transfer_publishes_old_remove_before_new_add() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    child = _build_child(hub=hub, dispatcher=dispatcher)
    old_parent.add(child)
    destination: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("destination").services(hub, dispatcher).children(lambda: ()).build()
    )
    observed: list[str] = []

    def record_old(event: CollectionChangedEvent) -> None:
        assert event.action == "remove"
        assert child not in old_parent
        assert child in destination
        observed.append("old:remove")

    def record_new(event: CollectionChangedEvent) -> None:
        assert event.action == "add"
        assert child not in old_parent
        assert child in destination
        observed.append("new:add")

    old_parent.on_collection_changed.subscribe(record_old)
    destination.on_collection_changed.subscribe(record_new)

    destination.add(child)

    assert observed == ["old:remove", "new:add"]


@pytest.mark.conformance("COMP-041")
def test_COMP_041_throwing_current_callback_does_not_suppress_transfer_events() -> None:
    hub = _hub()
    dispatcher = _dispatcher()

    def fail_when_cleared(current: ComponentVM | None) -> None:
        if current is None:
            raise RuntimeError("callback boom")

    old_parent: CompositeVM[ComponentVM] = (
        CompositeVMBuilder()
        .name("old")
        .services(hub, dispatcher)
        .children(lambda: ())
        .on_current_changed(fail_when_cleared)
        .build()
    )
    child = _build_child(hub=hub, dispatcher=dispatcher)
    old_parent.add(child)
    old_parent.current = child
    destination: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("destination").services(hub, dispatcher).children(lambda: ()).build()
    )
    observed: list[str] = []
    old_parent.on_collection_changed.subscribe(lambda _event: observed.append("old:remove"))
    destination.on_collection_changed.subscribe(lambda _event: observed.append("new:add"))

    with pytest.raises(RuntimeError, match="callback boom"):
        destination.add(child)

    assert observed == ["old:remove", "new:add"]
    assert list(old_parent) == []
    assert list(destination) == [child]
    assert child._parent is not None and child._parent.owner is destination


def test_bulk_transfer_remove_callback_does_not_retain_ownership_coordinator() -> None:
    """An old-parent callback may wait for an unrelated transfer to finish."""
    hub = _hub()
    dispatcher = _dispatcher()
    first = _build_child("first", hub=hub, dispatcher=dispatcher)
    second = _build_child("second", hub=hub, dispatcher=dispatcher)
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    second_old_parent, _ = _build_composite("second-old", hub=hub, dispatcher=dispatcher)
    old_parent.add(first)
    second_old_parent.add(second)
    destination = (
        GroupVMBuilder[ComponentVM]()
        .name("destination")
        .services(hub, dispatcher)
        .children(lambda: (first, second))
        .build()
    )

    unrelated = _build_child("unrelated", hub=hub, dispatcher=dispatcher)
    unrelated_old, _ = _build_composite("unrelated-old", hub=hub, dispatcher=dispatcher)
    unrelated_old.add(unrelated)
    unrelated_destination = (
        GroupVMBuilder[ComponentVM]()
        .name("unrelated-destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .build()
    )
    worker_done = Event()
    workers: list[Thread] = []
    callback_observed_progress: list[bool] = []

    def on_old_collection(event: CollectionChangedEvent) -> None:
        if event.action != "remove" or workers:
            return

        def run_worker() -> None:
            unrelated_destination.add(unrelated)
            worker_done.set()

        worker = Thread(target=run_worker, daemon=True)
        workers.append(worker)
        worker.start()
        callback_observed_progress.append(wait_event(worker_done))

    old_parent.on_collection_changed.subscribe(on_old_collection)

    destination.construct()

    join_thread(workers[0])
    assert not workers[0].is_alive()
    assert callback_observed_progress == [True]
    assert list(unrelated_old) == []
    assert list(unrelated_destination) == [unrelated]


def test_colliding_bulk_wait_does_not_block_unrelated_callback_transfer() -> None:
    """A bulk waiter must not hold the coordinator needed by an active transfer callback."""
    hub = _hub()
    dispatcher = _dispatcher()
    child = _build_child("child", hub=hub, dispatcher=dispatcher)
    old_parent, _ = _build_composite("old", hub=hub, dispatcher=dispatcher)
    old_parent.add(child)
    first_destination = (
        GroupVMBuilder[ComponentVM]()
        .name("first-destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .build()
    )
    bulk_destination = (
        GroupVMBuilder[ComponentVM]()
        .name("bulk-destination")
        .services(hub, dispatcher)
        .children(lambda: (child,))
        .build()
    )

    unrelated = _build_child("unrelated", hub=hub, dispatcher=dispatcher)
    unrelated_old, _ = _build_composite("unrelated-old", hub=hub, dispatcher=dispatcher)
    unrelated_old.add(unrelated)
    unrelated_destination = (
        GroupVMBuilder[ComponentVM]()
        .name("unrelated-destination")
        .services(hub, dispatcher)
        .children(lambda: ())
        .build()
    )

    bulk_started = Event()
    unrelated_done = Event()
    callback_progress: list[bool] = []
    bulk_errors: list[BaseException] = []
    bulk_threads: list[Thread] = []

    def run_bulk() -> None:
        bulk_started.set()
        # The first transfer releases the child's ownership when it commits,
        # before first_destination's membership transaction ends. A population
        # that meets that open transaction fails at once and rolls back
        # (ADR-0187), so the worker retries until the transaction has ended.
        deadline = time.monotonic() + HANG_GUARD
        while True:
            try:
                bulk_destination.construct()
                return
            except RuntimeError as error:
                if (
                    "membership transaction is already in progress" not in str(error)
                    or time.monotonic() >= deadline
                ):
                    bulk_errors.append(error)
                    return
                Event().wait(0.001)
            except BaseException as error:
                bulk_errors.append(error)
                return

    def on_old_collection(event: CollectionChangedEvent) -> None:
        if event.action != "remove" or bulk_threads:
            return
        bulk_thread = Thread(target=run_bulk, daemon=True)
        bulk_threads.append(bulk_thread)
        bulk_thread.start()
        assert wait_event(bulk_started)

        # Under the former implementation the colliding bulk worker retained
        # this gate while waiting for ``child``. Detect that deterministic
        # state when present; the corrected implementation never waits under it.
        for _ in range(100):
            acquired = _OWNERSHIP_TRANSACTION_GATE.acquire(blocking=False)
            if acquired:
                _OWNERSHIP_TRANSACTION_GATE.release()
                if not bulk_thread.is_alive():
                    break
                Event().wait(0.001)
                continue
            break

        def run_worker() -> None:
            unrelated_destination.add(unrelated)
            unrelated_done.set()

        worker = Thread(target=run_worker, daemon=True)
        worker.start()
        callback_progress.append(wait_event(unrelated_done))
        join_thread(worker)

    old_parent.on_collection_changed.subscribe(on_old_collection)

    first_destination.add(child)

    join_thread(bulk_threads[0])
    assert not bulk_threads[0].is_alive()
    assert callback_progress == [True]
    assert bulk_errors == []
    assert list(bulk_destination) == [child]
    assert list(unrelated_old) == []
    assert list(unrelated_destination) == [unrelated]


@pytest.mark.conformance("COMP-057")
def test_COMP_057_disposed_composite_and_group_refuse_membership_changes() -> None:
    hub = _hub()
    composite, _ = _build_composite(hub=hub)
    composite.construct()
    a = _build_child("a", hub)
    b = _build_child("b", hub)
    composite.add(a)
    composite.add(b)
    composite.current = a

    group: GroupVM[ComponentVM] = (
        GroupVMBuilder().name("group").services(hub, _dispatcher()).children(lambda: ()).build()
    )
    group.construct()
    x = _build_child("x", hub)
    y = _build_child("y", hub)
    group.add(x)
    group.add(y)

    composite.dispose()
    group.dispose()

    messages: list[object] = []
    hub.messages.subscribe(on_next=messages.append)
    c = _build_child("c", hub)

    with pytest.raises(RuntimeError):
        composite.add(c)
    with pytest.raises(RuntimeError):
        composite.remove(a)
    with pytest.raises(RuntimeError):
        composite.clear()
    with pytest.raises(RuntimeError):
        composite.move(0, 1)

    with pytest.raises(RuntimeError):
        group.add(c)
    with pytest.raises(RuntimeError):
        group.remove(x)
    with pytest.raises(RuntimeError):
        group.clear()
    with pytest.raises(RuntimeError):
        group.move(0, 1)

    assert list(composite) == [a, b]
    assert list(group) == [x, y]
    assert c._parent is None
    assert messages == []
