"""Unit tests for CompositeVM (non-modeled).

Tests cover:
- collection add/remove/insert/clear with CollectionChangedEvent
- current setter (legal/illegal)
- select_component / deselect_component / can_select_component
- construct/destruct lifecycle orchestration
- dispose cascade
- async_selection dispatch
"""

from __future__ import annotations

from collections.abc import Iterator
from threading import Event, Thread

import pytest
from reactivex.scheduler import ImmediateScheduler, ThreadPoolScheduler

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites import composite_vm as composite_module
from vmx.composites.builders import CompositeVMBuilder
from vmx.composites.composite_vm import CollectionChangedEvent, CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import Dispatcher, RxDispatcher
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _hub() -> MessageHub:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def _build_composite(
    name: str = "comp",
    async_selection: bool = False,
    hub: MessageHub | None = None,
    dispatcher: Dispatcher | None = None,
) -> tuple[CompositeVM[ComponentVM], MessageHub]:
    h = hub if hub is not None else _hub()
    disp = dispatcher if dispatcher is not None else _dispatcher()
    vm: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name(name)
        .services(h, disp)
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


class _ThrowingDisposeChild(ComponentVM):
    def _on_dispose(self) -> None:
        raise RuntimeError("dispose hook failure")


def test_factory_output_after_reentrant_disposal_is_rejected() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    late = _build_child("late", hub, dispatcher)
    composite: CompositeVM[ComponentVM]

    def children() -> tuple[ComponentVM, ...]:
        composite.dispose()
        return (late,)

    composite = (
        CompositeVMBuilder[ComponentVM]()
        .name("root")
        .services(hub, dispatcher)
        .children(children)
        .build()
    )

    with pytest.raises(RuntimeError, match="disposing"):
        composite.construct()
    assert composite.count == 0
    assert late.status is ConstructionStatus.DESTRUCTED


def test_factory_rejects_duplicate_child_identity_without_partial_membership() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    child = _build_child("duplicate", hub, dispatcher)
    composite = (
        CompositeVMBuilder[ComponentVM]()
        .name("root")
        .services(hub, dispatcher)
        .children(lambda: (child, child))
        .build()
    )

    with pytest.raises(ValueError, match="duplicate child identity"):
        composite.construct()

    assert composite.snapshot() == ()
    assert child._parent is None


def test_auto_construct_hook_cannot_reparent_during_membership_transaction() -> None:
    hub = _hub()
    dispatcher = _dispatcher()
    source, _ = _build_composite("source", hub=hub, dispatcher=dispatcher)
    destination, _ = _build_composite("destination", hub=hub, dispatcher=dispatcher)
    source._auto_construct_on_add = True
    source.construct()
    child: ComponentVM
    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .on_construct(lambda: destination.append(child))
        .build()
    )

    with pytest.raises(RuntimeError, match="ownership transaction is in progress"):
        source.append(child)

    assert source.snapshot() == ()
    assert destination.snapshot() == ()
    assert child._parent is None


def test_auto_construct_hook_disposal_aborts_admission() -> None:
    composite, hub = _build_composite()
    composite._auto_construct_on_add = True
    composite.construct()
    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, _dispatcher())
        .on_construct(composite.dispose)
        .build()
    )

    with pytest.raises(RuntimeError, match="disposing"):
        composite.append(child)

    assert composite.snapshot() == ()
    assert child._parent is None


def test_concurrent_admission_cannot_escape_disposal_snapshot(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    composite, _ = _build_composite()
    late = _build_child("late")
    entered = Event()
    release = Event()
    disposal_done = Event()
    failures: list[BaseException] = []
    original = composite_module._begin_parent_transfer

    def blocked_transfer(child: ComponentVM, parent: object) -> object:
        entered.set()
        assert wait_event(release)
        return original(child, parent)  # type: ignore[arg-type]

    monkeypatch.setattr(composite_module, "_begin_parent_transfer", blocked_transfer)

    def admit() -> None:
        try:
            composite.append(late)
        except BaseException as error:
            failures.append(error)

    def dispose() -> None:
        composite.dispose()
        disposal_done.set()

    worker = Thread(target=admit)
    worker.start()
    assert wait_event(entered)
    disposer = Thread(target=dispose)
    disposer.start()
    assert not disposal_done.wait(timeout=0.05)
    release.set()
    join_thread(worker)
    join_thread(disposer)

    assert not worker.is_alive()
    assert not disposer.is_alive()
    assert failures == []
    assert late in composite
    assert late.status is ConstructionStatus.DISPOSED
    assert composite.status is ConstructionStatus.DISPOSED


# ---------------------------------------------------------------------------
# Collection mutation tests
# ---------------------------------------------------------------------------


def test_add_emits_collection_changed_add() -> None:
    comp, _ = _build_composite()
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    child = _build_child()
    comp.append(child)

    assert len(events) == 1
    assert events[0].action == "add"
    assert child in events[0].new_items
    assert events[0].new_index == 0


def test_concurrent_current_assignments_leave_one_current_flag() -> None:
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
    first_thread = Thread(target=lambda: setattr(composite, "current", second))
    second_thread = Thread(target=lambda: setattr(composite, "current", third))
    first_thread.start()
    assert wait_event(entered)
    second_thread.start()
    join_thread(second_thread)
    assert not second_thread.is_alive()
    release.set()
    join_thread(first_thread)
    subscription.dispose()

    assert composite.current is third
    assert not first.is_current
    assert not second.is_current
    assert third.is_current


def test_remove_emits_collection_changed_remove() -> None:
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


def test_insert_emits_collection_changed_add_at_index() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.insert(0, child_b)

    assert len(events) == 1
    assert events[0].action == "add"
    assert events[0].new_index == 0
    assert child_b in events[0].new_items


def test_insert_negative_index_emits_effective_position() -> None:
    """spec/21 §3.2: new_index carries the actual insertion position —
    stdlib insert(-1) lands before the last child, not at raw -1."""
    comp, _ = _build_composite()
    comp.append(_build_child("a"))
    comp.append(_build_child("b"))
    child_c = _build_child("c")
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.insert(-1, child_c)

    assert events[0].new_index == 1
    assert comp[1] is child_c


def test_clear_emits_collection_changed_reset() -> None:
    comp, _ = _build_composite()
    comp.append(_build_child("a"))
    comp.append(_build_child("b"))
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.clear()

    assert len(events) == 1
    assert events[0].action == "reset"
    assert len(comp) == 0


def test_remove_at_removes_correct_child() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    comp.append(child_b)
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.remove_at(0)

    assert comp[0] is child_b
    assert events[0].action == "remove"
    assert child_a in events[0].old_items


def test_setitem_emits_remove_then_add() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp[0] = child_b

    assert len(events) == 2
    assert events[0].action == "remove"
    assert events[1].action == "add"
    assert comp[0] is child_b


def test_remove_at_negative_index_emits_resolved_index() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    comp.append(child_b)
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.remove_at(-1)  # removes the last child (b)

    assert len(events) == 1
    assert events[0].action == "remove"
    assert child_b in events[0].old_items
    # old_index is the resolved position (1), not the raw -1.
    assert events[0].old_index == 1


def test_setitem_negative_index_emits_resolved_index() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    comp.append(child_b)
    events: list[CollectionChangedEvent] = []
    comp.on_collection_changed.subscribe(events.append)

    comp[-1] = _build_child("c")  # replaces the last child at resolved index 1

    assert [e.action for e in events] == ["remove", "add"]
    assert events[0].old_index == 1
    assert events[1].new_index == 1


# ---------------------------------------------------------------------------
# Current setter tests
# ---------------------------------------------------------------------------


def test_current_default_is_none() -> None:
    comp, _ = _build_composite()
    assert comp.current is None


def test_set_current_to_none_always_legal() -> None:
    comp, _ = _build_composite()
    comp.current = None  # no-op, should not raise


def test_set_current_to_non_child_raises() -> None:
    comp, _ = _build_composite()
    foreign = _build_child("foreign")
    with pytest.raises((ValueError, TypeError)):
        comp.current = foreign


def test_set_current_to_child_works() -> None:
    hub = _hub()
    disp = _dispatcher()
    comp, _ = _build_composite(hub=hub, dispatcher=disp)
    # Child must share the same hub so its is_current messages are visible.
    child = _build_child(hub=hub, dispatcher=disp)
    comp.append(child)
    child.construct()

    prop_msgs: list[PropertyChangedMessage] = []
    hub.messages.subscribe(
        lambda m: prop_msgs.append(m) if isinstance(m, PropertyChangedMessage) else None
    )

    comp.current = child

    assert comp.current is child
    assert child.is_current is True

    current_msgs = [m for m in prop_msgs if m.property_name == "current"]
    assert len(current_msgs) == 1

    is_current_msgs = [
        m for m in prop_msgs if m.property_name == "is_current" and m.sender is child
    ]
    assert len(is_current_msgs) == 1


def test_set_current_updates_previous_child_is_current() -> None:
    comp, _ = _build_composite()
    child_a = _build_child("a")
    child_b = _build_child("b")
    comp.append(child_a)
    comp.append(child_b)
    child_a.construct()
    child_b.construct()

    comp.current = child_a
    assert child_a.is_current is True

    comp.current = child_b
    assert child_a.is_current is False
    assert child_b.is_current is True


def test_set_current_to_none_clears_selection() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()
    comp.current = child
    assert comp.current is child

    comp.current = None
    assert comp.current is None
    assert child.is_current is False


# ---------------------------------------------------------------------------
# select_component / deselect_component / can_select_component
# ---------------------------------------------------------------------------


def test_select_component_sets_current() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()

    comp.select_component(child)
    assert comp.current is child


def test_select_component_raises_if_not_constructed() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    # child is Destructed, not Constructed

    with pytest.raises((ValueError, TypeError)):
        comp.select_component(child)


def test_select_component_raises_for_non_child() -> None:
    comp, _ = _build_composite()
    foreign = _build_child("foreign")
    foreign.construct()
    with pytest.raises((ValueError, TypeError)):
        comp.select_component(foreign)


def test_deselect_component_clears_current() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()
    comp.current = child

    comp.deselect_component(child)
    assert comp.current is None


def test_deselect_component_raises_if_not_current() -> None:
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


def test_can_select_component_returns_false_for_non_child() -> None:
    comp, _ = _build_composite()
    foreign = _build_child("foreign")
    foreign.construct()
    assert comp.can_select_component(foreign) is False


def test_can_select_component_returns_false_when_not_constructed() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    # child is Destructed
    assert comp.can_select_component(child) is False


def test_can_select_component_returns_true_for_constructed_child() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()
    assert comp.can_select_component(child) is True


# ---------------------------------------------------------------------------
# Lifecycle tests
# ---------------------------------------------------------------------------


def test_construct_constructs_all_children() -> None:
    """Composite.construct() calls construct() on each child."""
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

    assert comp.status == ConstructionStatus.CONSTRUCTED
    assert child_a.status == ConstructionStatus.CONSTRUCTED
    assert child_b.status == ConstructionStatus.CONSTRUCTED


def test_construct_remains_in_progress_until_background_child_is_constructed() -> None:
    hub = _hub()
    dispatcher = RxDispatcher(ImmediateScheduler(), ThreadPoolScheduler(max_workers=1))
    started = Event()
    release = Event()
    parent_settled = Event()

    def on_construct() -> None:
        started.set()
        assert wait_event(release)

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .background(True)
        .on_construct(on_construct)
        .build()
    )
    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, dispatcher)
        .children(lambda: [child])
        .build()
    )
    sub = hub.messages.subscribe(
        lambda message: (
            parent_settled.set()
            if isinstance(message, ConstructionStatusChangedMessage)
            and message.sender is comp
            and message.status == ConstructionStatus.CONSTRUCTED
            else None
        )
    )

    comp.construct()
    assert wait_event(started)
    status_while_child_runs = comp.status
    release.set()

    assert wait_event(parent_settled)
    assert status_while_child_runs == ConstructionStatus.CONSTRUCTING
    assert child.status == ConstructionStatus.CONSTRUCTED
    sub.dispose()


def test_factory_children_emit_collection_changed_events() -> None:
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
    events: list[object] = []
    comp.on_collection_changed.subscribe(events.append)

    comp.construct()

    assert [e.action for e in events] == ["add", "add"]  # type: ignore[attr-defined]
    assert events[0].new_items == (child_a,)  # type: ignore[attr-defined]
    assert events[1].new_items == (child_b,)  # type: ignore[attr-defined]


def test_failed_factory_population_rolls_back_and_retries() -> None:
    hub = _hub()
    disp = _dispatcher()
    child_a = _build_child("a", hub=hub, dispatcher=disp)
    child_b = _build_child("b", hub=hub, dispatcher=disp)
    calls = 0

    def children() -> Iterator[ComponentVM]:
        nonlocal calls
        calls += 1
        yield child_a
        if calls == 1:
            raise RuntimeError("transient factory failure")
        yield child_b

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, disp)
        .children(children)
        .build()
    )

    with pytest.raises(RuntimeError, match="transient factory failure"):
        comp.construct()

    assert comp.status == ConstructionStatus.DESTRUCTED
    assert comp.count == 0

    comp.construct()

    assert calls == 2
    assert list(comp) == [child_a, child_b]
    assert comp.status == ConstructionStatus.CONSTRUCTED


def test_factory_population_surfaces_lifecycle_compensation_failure() -> None:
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


def test_destruct_destructs_children_and_clears_current() -> None:
    hub = _hub()
    disp = _dispatcher()
    child = _build_child("a", hub=hub, dispatcher=disp)

    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, disp)
        .children(lambda: [child])
        .build()
    )
    comp.construct()
    comp.current = child

    comp.destruct()

    assert comp.status == ConstructionStatus.DESTRUCTED
    assert comp.current is None
    assert child.status == ConstructionStatus.DESTRUCTED


def test_destruct_remains_in_progress_until_background_child_is_destructed() -> None:
    hub = _hub()
    dispatcher = RxDispatcher(ImmediateScheduler(), ThreadPoolScheduler(max_workers=1))
    started = Event()
    release = Event()
    parent_constructed = Event()
    child_constructed = Event()
    parent_destructed = Event()

    def on_destruct() -> None:
        started.set()
        assert wait_event(release)

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .background(True)
        .on_destruct(on_destruct)
        .build()
    )
    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, dispatcher)
        .children(lambda: [child])
        .build()
    )

    def observe_parent(message: object) -> None:
        if not isinstance(message, ConstructionStatusChangedMessage):
            return
        if message.sender is child and message.status == ConstructionStatus.CONSTRUCTED:
            child_constructed.set()
            return
        if message.sender is not comp:
            return
        if message.status == ConstructionStatus.CONSTRUCTED:
            parent_constructed.set()
        elif message.status == ConstructionStatus.DESTRUCTED:
            parent_destructed.set()

    sub = hub.messages.subscribe(observe_parent)
    comp.construct()
    assert wait_event(parent_constructed)
    assert wait_event(child_constructed)

    comp.destruct()
    assert wait_event(started)
    status_while_child_runs = comp.status
    release.set()

    assert wait_event(parent_destructed)
    assert status_while_child_runs == ConstructionStatus.DESTRUCTING
    assert child.status == ConstructionStatus.DESTRUCTED
    sub.dispose()


def test_reconstruct_waits_for_background_child_destruct_then_construct() -> None:
    hub = _hub()
    dispatcher = RxDispatcher(ImmediateScheduler(), ThreadPoolScheduler(max_workers=1))
    destruct_started = Event()
    destruct_release = Event()
    reconstruct_started = Event()
    reconstruct_release = Event()
    initial_constructed = Event()
    parent_reconstructed = Event()
    construct_calls = 0

    def on_construct() -> None:
        nonlocal construct_calls
        construct_calls += 1
        if construct_calls == 2:
            reconstruct_started.set()
            assert wait_event(reconstruct_release)

    def on_destruct() -> None:
        destruct_started.set()
        assert wait_event(destruct_release)

    child = (
        ComponentVMBuilder()
        .name("child")
        .services(hub, dispatcher)
        .background(True)
        .on_construct(on_construct)
        .on_destruct(on_destruct)
        .build()
    )
    comp: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("comp")
        .services(hub, dispatcher)
        .children(lambda: [child])
        .build()
    )

    def observe_parent(message: object) -> None:
        if not isinstance(message, ConstructionStatusChangedMessage) or message.sender is not comp:
            return
        if message.status == ConstructionStatus.CONSTRUCTED:
            if initial_constructed.is_set():
                parent_reconstructed.set()
            else:
                initial_constructed.set()

    sub = hub.messages.subscribe(observe_parent)
    comp.construct()
    assert wait_event(initial_constructed)

    try:
        comp.reconstruct()
        assert wait_event(destruct_started)
        assert comp.status == ConstructionStatus.DESTRUCTING
        destruct_release.set()
        assert wait_event(reconstruct_started)
        assert comp.status == ConstructionStatus.CONSTRUCTING
        reconstruct_release.set()
        assert wait_event(parent_reconstructed)
    finally:
        destruct_release.set()
        reconstruct_release.set()

    assert child.status == ConstructionStatus.CONSTRUCTED
    assert comp.status == ConstructionStatus.CONSTRUCTED
    sub.dispose()


def test_dispose_cascade() -> None:
    """dispose() on parent disposes all children depth-first."""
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
    comp.dispose()

    assert comp.status == ConstructionStatus.DISPOSED
    assert child_a.status == ConstructionStatus.DISPOSED
    assert child_b.status == ConstructionStatus.DISPOSED


def test_dispose_closes_child_admission_before_snapshot() -> None:
    comp, hub = _build_composite()
    child = _build_child("child", hub=hub)
    late = _build_child("late", hub=hub)
    errors: list[BaseException] = []

    def on_message(message: object) -> None:
        if (
            isinstance(message, ConstructionStatusChangedMessage)
            and message.sender_name == "child"
            and message.status is ConstructionStatus.DISPOSED
        ):
            try:
                comp.append(late)
            except BaseException as error:
                errors.append(error)

    subscription = hub.messages.subscribe(on_message)
    comp.append(child)

    comp.dispose()

    assert len(comp) == 1
    assert late.status is ConstructionStatus.DESTRUCTED
    assert len(errors) == 1
    assert "disposing" in str(errors[0])
    subscription.dispose()


def test_dispose_continues_after_child_failure_and_reraises_first_error() -> None:
    comp, hub = _build_composite()
    dispatcher = _dispatcher()
    throwing = _ThrowingDisposeChild(name="throwing", hint="", hub=hub, dispatcher=dispatcher)
    sibling = _build_child("sibling", hub, dispatcher)
    comp.append(throwing)
    comp.append(sibling)

    with pytest.raises(RuntimeError, match="dispose hook failure"):
        comp.dispose()

    assert throwing.status == ConstructionStatus.DISPOSED
    assert sibling.status == ConstructionStatus.DISPOSED
    assert comp.status == ConstructionStatus.DISPOSED


def test_remove_current_child_clears_current() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()
    comp.current = child

    comp.remove(child)
    assert comp.current is None


def test_setitem_replacing_current_clears_current() -> None:
    comp, _ = _build_composite()
    old_child = _build_child(name="old")
    new_child = _build_child(name="new")
    comp.append(old_child)
    old_child.construct()
    comp.current = old_child

    comp[0] = new_child

    assert comp.current is None, "current must be cleared when the slot holding it is replaced"
    assert comp[0] is new_child
    assert old_child._parent is None
    assert new_child._parent is comp


def test_setitem_replacing_non_current_leaves_current_intact() -> None:
    comp, _ = _build_composite()
    other = _build_child(name="other")
    sticky = _build_child(name="sticky")
    replacement = _build_child(name="replacement")
    comp.append(other)
    comp.append(sticky)
    sticky.construct()
    comp.current = sticky

    comp[0] = replacement  # replace `other`, not `sticky`

    assert comp.current is sticky, "current must survive when a different slot is replaced"


# ---------------------------------------------------------------------------
# Parent reference
# ---------------------------------------------------------------------------


def test_add_sets_child_parent() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    assert child._parent is comp


def test_remove_clears_child_parent() -> None:
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    comp.remove(child)
    assert child._parent is None


# ---------------------------------------------------------------------------
# Builder tests
# ---------------------------------------------------------------------------


def test_builder_name_returns_new_instance() -> None:
    b1 = CompositeVMBuilder[ComponentVM]()
    b2 = b1.name("x")
    assert b1 is not b2
    assert b1._name is None
    assert b2._name == "x"


def test_builder_missing_name_raises() -> None:
    from vmx.builders.exceptions import BuilderValidationError

    hub = _hub()
    disp = _dispatcher()
    with pytest.raises(BuilderValidationError):
        CompositeVMBuilder[ComponentVM]().services(hub, disp).build()


def test_builder_missing_hub_raises() -> None:
    from vmx.builders.exceptions import BuilderValidationError

    with pytest.raises(BuilderValidationError):
        CompositeVMBuilder[ComponentVM]().name("x").build()


def test_builder_missing_children_raises() -> None:
    """Per spec/10-builders.md §3 + ADR-0035: non-modeled CompositeVM<VM>
    requires a ``children(lambda: ...)`` factory. For an empty composite,
    pass ``children(lambda: ())`` explicitly.
    """
    from vmx.builders.exceptions import BuilderValidationError

    hub = _hub()
    disp = _dispatcher()
    with pytest.raises(BuilderValidationError) as exc_info:
        CompositeVMBuilder[ComponentVM]().name("x").services(hub, disp).build()
    assert exc_info.value.missing_field == "children"


# ---------------------------------------------------------------------------
# Builder declarative hook — current(selector)
# spec/06 §3.2, ADR-0042 (COMP-025)
# ---------------------------------------------------------------------------


def test_current_selector_drives_initial_selection_after_construct() -> None:
    """current(selector) picks the initial Current after children Constructed."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child(name, hub=hub, dispatcher=disp) for name in ("a", "b", "c")]

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .current(lambda xs: list(xs)[1])
        .build()
    )
    composite.construct()

    assert composite.current is children[1]


def test_current_selector_returning_none_leaves_current_none() -> None:
    """current(selector) returning None leaves Current at its prior value (None)."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child("a", hub=hub, dispatcher=disp)]

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .current(lambda _: None)
        .build()
    )
    composite.construct()

    assert composite.current is None


# ---------------------------------------------------------------------------
# Builder declarative hook — on_current_changed(callback)
# spec/06 §3.2, ADR-0042 (COMP-026)
# ---------------------------------------------------------------------------


def test_on_current_changed_fires_after_each_change() -> None:
    """on_current_changed(callback) fires after every Current transition."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child(name, hub=hub, dispatcher=disp) for name in ("a", "b")]
    observed: list[ComponentVM | None] = []

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .on_current_changed(observed.append)
        .build()
    )
    composite.construct()
    composite.select_component(children[1])
    composite.deselect_component(children[1])

    assert observed == [children[1], None]


def test_on_current_changed_fires_once_for_initial_selector() -> None:
    """on_current_changed fires once when the initial-current selector picks a value."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child("a", hub=hub, dispatcher=disp)]
    observed: list[ComponentVM | None] = []

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .current(lambda xs: next(iter(xs)))
        .on_current_changed(observed.append)
        .build()
    )
    composite.construct()

    assert observed == [children[0]]


def test_on_current_changed_does_not_fire_when_selector_returns_none_or_out_of_set() -> None:
    """ADR-0042 §5.4: when current(selector) returns None or out-of-set, callback must NOT fire."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child("a", hub=hub, dispatcher=disp)]
    observed: list[ComponentVM | None] = []

    # Case 1: selector returns None.
    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite-null")
        .services(hub, disp)
        .children(lambda: children)
        .current(lambda _: None)
        .on_current_changed(observed.append)
        .build()
    )
    composite.construct()
    assert observed == []

    # Case 2: selector returns an out-of-set VM.
    foreign = _build_child("foreign", hub=hub, dispatcher=disp)
    composite2: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite-foreign")
        .services(hub, disp)
        .children(lambda: children)
        .current(lambda _: foreign)
        .on_current_changed(observed.append)
        .build()
    )
    composite2.construct()
    assert observed == []


def test_clear_resets_current_child_state() -> None:
    """clear() must route through _set_current so the old current child's
    is_current flag is dropped (parity with C# Clear / _remove_at)."""
    comp, _ = _build_composite()
    child = _build_child()
    comp.append(child)
    child.construct()
    comp.current = child
    assert child.is_current is True

    comp.clear()

    assert comp.current is None
    assert child.is_current is False


def test_failed_destruct_hook_keeps_the_destruct_clear() -> None:
    """A failed destruct rolls back Status only; Current stays null (spec/06 §5, #2340)."""
    hub = _hub()
    disp = _dispatcher()
    children = [_build_child(name, hub=hub, dispatcher=disp) for name in ("a", "b")]
    observed: list[ComponentVM | None] = []
    fail = [True]

    def on_destruct() -> None:
        if fail[0]:
            raise RuntimeError("destruct hook failed")

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, disp)
        .children(lambda: children)
        .on_destruct(on_destruct)
        .on_current_changed(observed.append)
        .build()
    )
    composite.construct()
    composite.current = children[0]

    with pytest.raises(RuntimeError, match="destruct hook failed"):
        composite.destruct()

    assert composite.status is ConstructionStatus.CONSTRUCTED
    assert composite.current is None
    assert not children[0].is_current
    assert observed == [children[0], None]

    fail[0] = False
    composite.destruct()
    assert composite.status is ConstructionStatus.DESTRUCTED
    assert composite.current is None
