"""Conformance tests for the dynamic aggregate change stream (AGCH-001..012)."""

from __future__ import annotations

import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

import pytest
import reactivex as rx
from reactivex import Observable
from reactivex.abc import DisposableBase, ObserverBase, SchedulerBase
from reactivex.disposable import Disposable

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx import (
    AggregateChange,
    AggregateChangeReason,
    AggregateChangeStream,
    ComponentVM,
    ComponentVMBuilder,
    CompositeVMBuilder,
    GroupVMBuilder,
    KeyedServicedObservableCollection,
    MessageHub,
    RxDispatcher,
    ServicedObservableCollection,
)


class BodyError(Exception):
    pass


class DeliveryError(Exception):
    pass


class SelectorError(Exception):
    pass


class SubscriptionError(Exception):
    pass


class _FailingSelectedStream:
    def __init__(self, error: Exception) -> None:
        self._error = error

    def subscribe(self, *args: object, **kwargs: object) -> DisposableBase:
        del args, kwargs
        raise self._error


@dataclass(eq=True)
class Item:
    name: str

    def __post_init__(self) -> None:
        self.changes = CountedChanges()
        self.dispose_count = 0

    def dispose(self) -> None:
        self.dispose_count += 1


class CountedChanges:
    def __init__(self) -> None:
        self.subscribe_count = 0
        self.dispose_count = 0
        self.emit_on_subscribe = False
        self.emit_from_background_on_subscribe = False
        self.before_background_emit: Callable[[], None] | None = None
        self.background_thread: threading.Thread | None = None
        self._observers: list[ObserverBase[object]] = []

    @property
    def observable(self) -> Observable[object]:
        def subscribe(
            observer: ObserverBase[object], scheduler: SchedulerBase | None = None
        ) -> DisposableBase:
            del scheduler
            self.subscribe_count += 1
            self._observers.append(observer)
            if self.emit_on_subscribe:
                observer.on_next(object())
            if self.emit_from_background_on_subscribe:
                if self.before_background_emit is not None:
                    self.before_background_emit()
                started = threading.Event()

                def emit_from_background() -> None:
                    started.set()
                    observer.on_next(object())

                self.background_thread = threading.Thread(target=emit_from_background)
                self.background_thread.start()
                assert wait_event(started)
                # Release the GIL so the callback reaches the aggregate gate
                # while construction/reconciliation still owns it.
                time.sleep(0.01)

            disposed = False

            def dispose() -> None:
                nonlocal disposed
                if disposed:
                    return
                disposed = True
                self.dispose_count += 1

            return Disposable(dispose)

        return rx.create(subscribe)

    def emit(self) -> None:
        for observer in tuple(self._observers):
            observer.on_next(object())

    def complete(self) -> None:
        for observer in tuple(self._observers):
            observer.on_completed()

    def error(self, error: Exception) -> None:
        for observer in tuple(self._observers):
            observer.on_error(error)


class _TestSource:
    def __init__(self, *items: Item | None) -> None:
        self.items = list(items)
        self.handlers: list[Callable[[], None]] = []
        self.snapshot_count = 0
        self.snapshot_override: Callable[[], tuple[Item | None, ...]] | None = None
        self.callback_target: AggregateChangeStream[Item] | None = None
        self.after_subscribe: Callable[[], None] | None = None

    def snapshot(self) -> tuple[Item | None, ...]:
        self.snapshot_count += 1
        if self.snapshot_override is not None:
            return self.snapshot_override()
        return tuple(self.items)

    def subscribe_membership(self, callback: Callable[[], None]) -> DisposableBase:
        self.callback_target = getattr(callback, "__self__", None)
        self.handlers.append(callback)
        subscription = Disposable(
            lambda: self.handlers.remove(callback) if callback in self.handlers else None
        )
        if self.after_subscribe is not None:
            self.after_subscribe()
        return subscription

    def pulse(self) -> None:
        for handler in tuple(self.handlers):
            handler()

    def add(self, item: Item | None) -> None:
        self.items.append(item)
        self.pulse()

    def remove(self, item: Item) -> None:
        for index, current in enumerate(self.items):
            if current is item:
                del self.items[index]
                break
        self.pulse()

    def move(self, old_index: int, new_index: int) -> None:
        self.items.insert(new_index, self.items.pop(old_index))
        self.pulse()


def _observe_changes(item: Item) -> Observable[object]:
    return item.changes.observable


def aggregate(
    source: Any, observe_item: Callable[[Item], Observable[object]] = _observe_changes
) -> AggregateChangeStream[Item]:
    return AggregateChangeStream(source, observe_item)


@pytest.mark.conformance("AGCH-001")
def test_AGCH_001_initial_is_atomic_subscriber_local_and_has_no_replay() -> None:
    first = Item("first")
    source = _TestSource(first)
    sut = aggregate(source)
    first.changes.emit()
    plain: list[AggregateChange[Item]] = []
    seeded: list[AggregateChange[Item]] = []
    sut.observe().subscribe(plain.append)

    def receive(change: AggregateChange[Item]) -> None:
        seeded.append(change)
        if change.reason is AggregateChangeReason.INITIAL:
            source.add(Item("racing"))

    sut.observe(emit_initial=True).subscribe(receive)

    assert [change.reason for change in seeded] == [
        AggregateChangeReason.INITIAL,
        AggregateChangeReason.MEMBERSHIP,
    ]
    assert [change.reason for change in plain] == [AggregateChangeReason.MEMBERSHIP]
    assert AggregateChangeReason.ITEM not in [change.reason for change in seeded + plain]
    sut.dispose()


@pytest.mark.conformance("AGCH-002")
def test_AGCH_002_setup_race_reconciles_and_later_staging_follows_membership() -> None:
    first, raced = Item("first"), Item("raced")
    source = _TestSource(first)
    race_once = True

    def snapshot() -> tuple[Item | None, ...]:
        nonlocal race_once
        value = tuple(source.items)
        if race_once:
            race_once = False
            source.items.append(raced)
            source.pulse()
        return value

    source.snapshot_override = snapshot
    sut = aggregate(source)
    assert source.snapshot_count == 2
    assert first.changes.subscribe_count == raced.changes.subscribe_count == 1

    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)
    synchronous = Item("synchronous")
    synchronous.changes.emit_on_subscribe = True
    source.add(synchronous)
    assert [change.reason for change in observed] == [
        AggregateChangeReason.MEMBERSHIP,
        AggregateChangeReason.ITEM,
    ]
    assert observed[1].item is synchronous
    sut.dispose()

    blocked_first, blocked_raced = Item("blocked-first"), Item("blocked-raced")
    blocked_source = _TestSource(blocked_first)
    blocked_observed: list[AggregateChange[Item]] = []
    blocked_subscription: DisposableBase | None = None
    pulse_thread: threading.Thread | None = None
    run_blocked_race = True

    def blocked_snapshot() -> tuple[Item | None, ...]:
        nonlocal blocked_subscription, pulse_thread, run_blocked_race
        value = tuple(blocked_source.items)
        if run_blocked_race:
            run_blocked_race = False
            constructing = blocked_source.callback_target
            assert constructing is not None
            blocked_subscription = constructing.observe().subscribe(blocked_observed.append)
            blocked_source.items.append(blocked_raced)
            pulse_thread = threading.Thread(target=blocked_source.pulse)
            pulse_thread.start()
            deadline = time.monotonic() + HANG_GUARD
            aggregate_target = blocked_source.callback_target
            while (
                getattr(aggregate_target, "_structural_version", 0) == 0
                and time.monotonic() < deadline
            ):
                time.sleep(0.001)
            assert getattr(aggregate_target, "_structural_version", 0) == 1
        return value

    blocked_source.snapshot_override = blocked_snapshot
    blocked_aggregate = aggregate(blocked_source)
    assert pulse_thread is not None
    join_thread(pulse_thread)
    assert blocked_raced.changes.subscribe_count == 1
    assert blocked_observed == []
    assert blocked_subscription is not None
    blocked_subscription.dispose()
    blocked_aggregate.dispose()

    setup_item = Item("setup-item")
    setup_source = _TestSource(setup_item)
    setup_observed: list[AggregateChange[Item]] = []
    setup_subscription: DisposableBase | None = None

    def subscribe_during_setup() -> None:
        nonlocal setup_subscription
        constructing = setup_source.callback_target
        assert constructing is not None
        setup_subscription = constructing.observe().subscribe(setup_observed.append)

    setup_item.changes.before_background_emit = subscribe_during_setup
    setup_item.changes.emit_from_background_on_subscribe = True
    setup_aggregate = aggregate(setup_source)
    setup_thread = setup_item.changes.background_thread
    assert setup_thread is not None
    join_thread(setup_thread)
    assert setup_observed == []
    assert setup_subscription is not None
    setup_subscription.dispose()
    setup_aggregate.dispose()

    post_item = Item("post-item")
    post_item.changes.emit_from_background_on_subscribe = True
    post_observed: list[AggregateChange[Item]] = []
    post_source = _TestSource()
    post_aggregate = aggregate(post_source)
    post_aggregate.observe().subscribe(post_observed.append)
    post_source.add(post_item)
    post_thread = post_item.changes.background_thread
    assert post_thread is not None
    join_thread(post_thread)
    assert [change.reason for change in post_observed] == [
        AggregateChangeReason.MEMBERSHIP,
        AggregateChangeReason.ITEM,
    ]
    post_aggregate.dispose()


@pytest.mark.conformance("AGCH-003")
def test_AGCH_003_selected_change_carries_identical_current_member() -> None:
    item = Item("nested")
    sut = aggregate(_TestSource(item))
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)
    item.changes.emit()
    assert len(observed) == 1
    assert observed[0].reason is AggregateChangeReason.ITEM
    assert observed[0].item is item
    sut.dispose()


@pytest.mark.conformance("AGCH-004")
def test_AGCH_004_terminal_epoch_stays_silent_until_final_remove_and_readd() -> None:
    first, second = Item("first"), Item("second")
    source = ServicedObservableCollection[Item]()
    source.extend((first, second))
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)

    first.changes.complete()
    second.changes.error(RuntimeError("selected"))
    first.changes.emit()
    second.changes.emit()
    assert observed == []
    source.move(0, 1)
    source.replace_all((second, first))
    source.append(first)
    assert first.changes.subscribe_count == second.changes.subscribe_count == 1
    source.remove(first)
    source.remove(first)
    source.append(first)
    assert first.changes.subscribe_count == 2
    first.changes.emit()
    assert observed[-1].item is first
    sut.dispose()


@pytest.mark.conformance("AGCH-004")
def test_AGCH_004_zero_refcount_detaches_before_membership_and_replace_retains_epoch() -> None:
    first, second, third = Item("first"), Item("second"), Item("third")
    source = ServicedObservableCollection[Item]()
    source.extend((first, second))
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []
    detached_at_membership: list[int] = []

    def record(change: AggregateChange[Item]) -> None:
        observed.append(change)
        if change.reason is AggregateChangeReason.MEMBERSHIP:
            detached_at_membership.append(first.changes.dispose_count)

    sut.observe().subscribe(record)
    assert first.changes.dispose_count == 0

    # Zero refcount: the subscription is detached BEFORE Membership is delivered.
    source.remove(first)
    assert [change.reason for change in observed] == [AggregateChangeReason.MEMBERSHIP]
    assert detached_at_membership == [1], "detach must precede the Membership event"
    # Later callbacks from the detached epoch produce no Item.
    first.changes.emit()
    assert [change.reason for change in observed] == [AggregateChangeReason.MEMBERSHIP]

    # Replace retaining `second` at positive refcount keeps its epoch active.
    source.replace_all((second, third))
    assert second.changes.subscribe_count == 1
    assert second.changes.dispose_count == 0
    observed.clear()
    second.changes.emit()
    assert [(change.reason, change.item) for change in observed] == [
        (AggregateChangeReason.ITEM, second)
    ]
    sut.dispose()


@pytest.mark.conformance("AGCH-005")
def test_AGCH_005_keyed_reset_rebuilds_transactionally_and_retains_identity() -> None:
    first, retained, added = Item("first"), Item("retained"), Item("added")
    source = KeyedServicedObservableCollection[str, Item](lambda item: item.name)
    source.extend((first, retained))
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)
    source.replace_all((retained, added))
    assert [change.reason for change in observed] == [AggregateChangeReason.MEMBERSHIP]
    assert first.changes.dispose_count == 1
    assert retained.changes.subscribe_count == added.changes.subscribe_count == 1
    added.changes.emit()
    assert observed[-1].item is added
    sut.dispose()


@pytest.mark.conformance("AGCH-006")
def test_AGCH_006_equal_distinct_items_and_duplicate_identity_use_reference_rules() -> None:
    duplicate = Item("same")
    equal_but_distinct = Item("same")
    source = _TestSource(duplicate, duplicate, equal_but_distinct)
    sut = aggregate(source)
    assert duplicate.changes.subscribe_count == equal_but_distinct.changes.subscribe_count == 1
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)
    duplicate.changes.emit()
    assert sum(change.reason is AggregateChangeReason.ITEM for change in observed) == 1
    detached_at_membership: list[int] = []
    sut.observe().subscribe(
        lambda change: (
            detached_at_membership.append(duplicate.changes.dispose_count)
            if change.reason is AggregateChangeReason.MEMBERSHIP
            else None
        )
    )
    source.remove(duplicate)
    assert duplicate.changes.dispose_count == 0
    assert detached_at_membership == [0], "one occurrence removed: subscription stays active"
    source.remove(duplicate)
    assert duplicate.changes.dispose_count == 1
    assert detached_at_membership == [0, 1], "final removal detaches before Membership"
    assert duplicate.changes.subscribe_count == 1
    sut.dispose()


@pytest.mark.conformance("AGCH-007")
def test_AGCH_007_nested_exceptional_batch_emits_once_and_preserves_body_error() -> None:
    item = Item("item")
    source = _TestSource(item)
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)

    def fail_on_batch(change: AggregateChange[Item]) -> None:
        if change.reason is AggregateChangeReason.BATCH:
            raise DeliveryError

    sut.observe().subscribe(fail_on_batch)
    with pytest.raises(BodyError):
        with sut.batch():
            with sut.batch():
                source.add(Item("added"))
                item.changes.emit()
                raise BodyError

    assert [change.reason for change in observed] == [AggregateChangeReason.BATCH]
    source.remove(item)
    assert observed[-1].reason is AggregateChangeReason.MEMBERSHIP
    with pytest.raises(DeliveryError):
        with sut.batch():
            first_item = source.items[0]
            assert first_item is not None
            first_item.changes.emit()
    sut.dispose()


@pytest.mark.conformance("AGCH-008")
def test_AGCH_008_empty_batch_and_move_are_stable_and_all_sources_adapt() -> None:
    first, second = Item("first"), Item("second")
    source = _TestSource(first, second)
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []
    sut.observe().subscribe(observed.append)
    with sut.batch():
        pass
    assert observed == []
    source.move(0, 1)
    assert [change.reason for change in observed] == [AggregateChangeReason.MEMBERSHIP]
    assert first.changes.subscribe_count == 1
    assert first.changes.dispose_count == 0

    hub: MessageHub = MessageHub()
    dispatcher = RxDispatcher.immediate()
    child = ComponentVMBuilder().name("child").services(hub, dispatcher).build()
    composite = (
        CompositeVMBuilder[ComponentVM]()
        .name("composite")
        .services(hub, dispatcher)
        .children(lambda: ())
        .build()
    )
    group = (
        GroupVMBuilder[ComponentVM]()
        .name("group")
        .services(hub, dispatcher)
        .children(lambda: ())
        .build()
    )
    for container in (composite, group):
        pulses = 0

        def count_pulse() -> None:
            nonlocal pulses
            pulses += 1

        subscription = container.subscribe_membership(count_pulse)
        container.append(child)
        assert container.snapshot() == (child,)
        container.remove(child)
        assert pulses == 2
        subscription.dispose()
    sut.dispose()

    pending_item = Item("pending-item")
    pending_source = _TestSource(pending_item)
    pending = aggregate(pending_source)
    pending_observed: list[AggregateChange[Item]] = []
    run_reentrant_batch = True

    def receive_pending(change: AggregateChange[Item]) -> None:
        nonlocal run_reentrant_batch
        pending_observed.append(change)
        if run_reentrant_batch and change.reason is AggregateChangeReason.ITEM:
            run_reentrant_batch = False
            with pending.batch():
                pending_source.add(Item("pending-added"))

    pending.observe().subscribe(receive_pending)
    pending_item.changes.emit()
    assert [change.reason for change in pending_observed] == [
        AggregateChangeReason.ITEM,
        AggregateChangeReason.BATCH,
    ]
    pending_observed.clear()
    with pending.batch():
        pass
    assert pending_observed == []
    pending.dispose()

    recipient_item = Item("recipient-item")
    recipient_source = _TestSource(recipient_item)
    recipient_aggregate = aggregate(recipient_source)
    early_changes: list[AggregateChange[Item]] = []
    late_changes: list[AggregateChange[Item]] = []
    recipient_aggregate.observe().subscribe(early_changes.append)
    with recipient_aggregate.batch():
        recipient_item.changes.emit()
        recipient_aggregate.observe().subscribe(late_changes.append)
    assert [change.reason for change in early_changes] == [AggregateChangeReason.BATCH]
    assert late_changes == []
    recipient_aggregate.dispose()

    union_item = Item("union-item")
    union_source = _TestSource(union_item)
    union_aggregate = aggregate(union_source)
    union_early: list[AggregateChange[Item]] = []
    union_late: list[AggregateChange[Item]] = []
    union_aggregate.observe().subscribe(union_early.append)
    with union_aggregate.batch():
        union_item.changes.emit()
        union_aggregate.observe().subscribe(union_late.append)
        union_item.changes.emit()
    assert [change.reason for change in union_early] == [AggregateChangeReason.BATCH]
    assert [change.reason for change in union_late] == [AggregateChangeReason.BATCH]
    union_aggregate.dispose()

    inactive_item = Item("inactive-item")
    inactive_aggregate = aggregate(_TestSource(inactive_item))
    inactive_changes: list[AggregateChange[Item]] = []
    inactive_subscription = inactive_aggregate.observe().subscribe(inactive_changes.append)
    with inactive_aggregate.batch():
        inactive_item.changes.emit()
        inactive_subscription.dispose()
    assert inactive_changes == []
    inactive_aggregate.dispose()


@pytest.mark.conformance("AGCH-009")
def test_AGCH_009_reentrant_work_is_fifo_and_readd_gets_a_fresh_epoch() -> None:
    item = Item("item")
    source = _TestSource(item)
    sut = aggregate(source)
    observed: list[AggregateChange[Item]] = []

    def receive(change: AggregateChange[Item]) -> None:
        observed.append(change)
        if change.reason is AggregateChangeReason.ITEM and source.items:
            source.remove(item)
            item.changes.emit()

    sut.observe().subscribe(receive)
    item.changes.emit()
    assert [change.reason for change in observed] == [
        AggregateChangeReason.ITEM,
        AggregateChangeReason.MEMBERSHIP,
    ]
    source.add(item)
    assert item.changes.subscribe_count == 2
    item.changes.emit()
    assert sum(change.reason is AggregateChangeReason.ITEM for change in observed) == 2
    sut.dispose()


@pytest.mark.conformance("AGCH-010")
def test_AGCH_010_failures_disposal_ownership_and_observer_recovery_are_bounded() -> None:
    null_source = _TestSource(None)
    with pytest.raises(ValueError):
        aggregate(null_source)
    assert null_source.handlers == []

    valid, bad = Item("valid"), Item("bad")
    construction_source = _TestSource(valid, bad)
    with pytest.raises(SelectorError):
        aggregate(
            construction_source,
            lambda item: (
                (_ for _ in ()).throw(SelectorError()) if item is bad else item.changes.observable
            ),
        )
    assert construction_source.handlers == []
    assert valid.changes.dispose_count == 1

    staged, subscription_bad = Item("staged"), Item("subscription-bad")
    subscription_source = _TestSource(staged, subscription_bad)
    subscription_error = SubscriptionError()
    with pytest.raises(SubscriptionError) as raised_subscription_error:
        aggregate(
            subscription_source,
            lambda item: (  # type: ignore[arg-type]
                _FailingSelectedStream(  # type: ignore[return-value]
                    subscription_error
                )
                if item is subscription_bad
                else item.changes.observable
            ),
        )
    assert raised_subscription_error.value is subscription_error
    assert subscription_source.handlers == []
    assert staged.changes.dispose_count == 1

    later_valid, later_bad = Item("later-valid"), Item("later-bad")
    later_source = _TestSource(later_valid)
    later = aggregate(
        later_source,
        lambda item: (
            (_ for _ in ()).throw(SelectorError()) if item is later_bad else item.changes.observable
        ),
    )
    errors: list[Exception] = []
    later.observe().subscribe(on_next=lambda _: None, on_error=errors.append)
    later_source.add(later_bad)
    assert len(errors) == 1 and isinstance(errors[0], SelectorError)
    assert later_source.handlers == []
    assert later_valid.changes.dispose_count == 1
    later.dispose()

    component_hub: MessageHub = MessageHub()
    component = (
        ComponentVMBuilder()
        .name("component")
        .services(component_hub, RxDispatcher.immediate())
        .build()
    )
    components = ServicedObservableCollection[Any]()
    components.append(component)
    component_aggregate = AggregateChangeStream.for_components(components)
    component_changes: list[AggregateChange[Any]] = []
    completions = 0

    def complete() -> None:
        nonlocal completions
        completions += 1

    component_aggregate.observe().subscribe(component_changes.append, on_completed=complete)
    component.construct()
    assert any(change.item is component for change in component_changes)
    component_aggregate.dispose()
    component_aggregate.dispose()
    assert completions == 1
    assert component.status.value != "Disposed"

    recovery_item = Item("recovery")
    recovery_source = _TestSource(recovery_item)
    recovery = aggregate(recovery_source)
    safe: list[AggregateChange[Item]] = []
    throw_once = True

    def failing(change: AggregateChange[Item]) -> None:
        nonlocal throw_once
        if throw_once and change.reason is AggregateChangeReason.ITEM:
            throw_once = False
            recovery_source.add(Item("reentrant"))
            raise DeliveryError

    recovery.observe().subscribe(failing)
    recovery.observe().subscribe(safe.append)
    with pytest.raises(DeliveryError):
        recovery_item.changes.emit()
    latest_item = recovery_source.items[-1]
    assert latest_item is not None
    latest_item.changes.emit()
    assert any(change.reason is AggregateChangeReason.ITEM for change in safe)
    recovery.dispose()

    silent_item = Item("silent")
    silent_source = _TestSource(silent_item)
    silent = aggregate(silent_source)
    silent_changes: list[AggregateChange[Item]] = []
    silent.observe().subscribe(silent_changes.append)
    silent.dispose()
    silent.dispose()
    silent_changes.clear()
    silent_item.changes.emit()
    silent_source.add(Item("after-dispose"))
    assert silent_changes == [], "disposed source activity must reach no output subscriber"


@pytest.mark.conformance("AGCH-011")
def test_AGCH_011_subscribers_receive_each_envelope_in_subscription_order() -> None:
    source = _TestSource(Item("first"))
    sut = aggregate(source)
    order: list[tuple[str, int]] = []

    def subscribe(label: int) -> DisposableBase:
        return sut.observe().subscribe(
            on_next=lambda change: order.append((change.reason.value, label)),
            on_completed=lambda: order.append(("completed", label)),
        )

    for label in range(5):
        subscribe(label)

    source.add(Item("plain"))
    assert order == [("membership", label) for label in range(5)]

    order.clear()
    with sut.batch():
        source.add(Item("batched"))
    assert order == [("batch", label) for label in range(5)]

    order.clear()
    sut.dispose()
    assert order == [("completed", label) for label in range(5)]


@pytest.mark.conformance("AGCH-011")
def test_AGCH_011_resubscription_receives_last() -> None:
    source = _TestSource(Item("first"))
    sut = aggregate(source)
    order: list[int] = []
    completions: list[int] = []

    def subscribe_labelled(label: int) -> DisposableBase:
        return sut.observe().subscribe(
            on_next=lambda _: order.append(label),
            on_completed=lambda: completions.append(label),
        )

    subscriptions = [subscribe_labelled(label) for label in range(5)]

    subscriptions[1].dispose()
    subscribe_labelled(1)

    source.add(Item("plain"))
    assert order == [0, 2, 3, 4, 1]

    order.clear()
    with sut.batch():
        source.add(Item("batched"))
    assert order == [0, 2, 3, 4, 1]
    sut.dispose()
    assert completions == [0, 2, 3, 4, 1]


# AGCH-012 (ADR-0214, #1325): the aggregate holds no gate while it calls the
# source, the selector, a selected stream's subscribe or a subscription's
# disposal. A source that raises its structural callback under its own lock
# therefore cannot deadlock with the aggregate.

_JOIN_BOUND = 5.0


class _LockedItem:
    def __init__(self, name: str) -> None:
        from reactivex.subject import Subject

        self.name = name
        self.changes: Subject[object] = Subject()


class _LockingSource:
    """Adds an item and raises its callback while it holds its own lock.

    Its snapshot and unsubscribe take that lock too.
    """

    def __init__(self) -> None:
        self._lock = threading.RLock()
        self._items: list[_LockedItem] = []
        self._handlers: list[Callable[[], None]] = []
        self.holding = threading.Event()
        self.while_holding_lock: Callable[[], None] | None = None

    @property
    def handler_count(self) -> int:
        with self._lock:
            return len(self._handlers)

    def snapshot(self) -> tuple[_LockedItem, ...]:
        with self._lock:
            return tuple(self._items)

    def subscribe_membership(self, callback: Callable[[], None]) -> DisposableBase:
        with self._lock:
            self._handlers.append(callback)

        def detach() -> None:
            with self._lock:
                if callback in self._handlers:
                    self._handlers.remove(callback)

        return Disposable(detach)

    def add_under_lock(self, item: _LockedItem) -> None:
        with self._lock:
            self._items.append(item)
            self.holding.set()
            if self.while_holding_lock is not None:
                self.while_holding_lock()
            for handler in tuple(self._handlers):
                handler()

    def add_then_notify(self, item: _LockedItem) -> None:
        with self._lock:
            self._items.append(item)
            handlers = tuple(self._handlers)
        for handler in handlers:
            handler()


def _background(action: Callable[[], object]) -> threading.Thread:
    thread = threading.Thread(target=action, daemon=True)
    thread.start()
    return thread


def _joined(thread: threading.Thread | None) -> bool:
    assert thread is not None
    join_thread(thread, _JOIN_BOUND)
    return not thread.is_alive()


def _waiting_selector(
    source: _LockingSource,
    trigger: _LockedItem,
    second: _LockedItem,
    adders: list[threading.Thread],
) -> Callable[[_LockedItem], Observable[object]]:
    def select(item: _LockedItem) -> Observable[object]:
        if item is trigger and not adders:
            adders.append(_background(lambda: source.add_under_lock(second)))
            assert wait_event(source.holding, _JOIN_BOUND)
            time.sleep(0.2)
        return item.changes

    return select


@pytest.mark.conformance("AGCH-012")
def test_AGCH_012_setup_does_not_deadlock_with_a_source_that_notifies_under_its_lock() -> None:
    source = _LockingSource()
    first, second = _LockedItem("first"), _LockedItem("second")
    source.add_then_notify(first)
    adders: list[threading.Thread] = []
    built: list[AggregateChangeStream[_LockedItem]] = []
    select = _waiting_selector(source, first, second, adders)

    constructor = _background(lambda: built.append(AggregateChangeStream(source, select)))

    assert _joined(constructor)
    assert _joined(adders[0])
    aggregate = built[0]
    changes: list[AggregateChange[_LockedItem]] = []
    aggregate.observe().subscribe(changes.append)
    second.changes.on_next(object())
    assert [(change.reason, change.item) for change in changes] == [
        (AggregateChangeReason.ITEM, second)
    ]
    aggregate.dispose()


@pytest.mark.conformance("AGCH-012")
def test_AGCH_012_drain_does_not_deadlock_with_a_source_that_notifies_under_its_lock() -> None:
    source = _LockingSource()
    trigger, second = _LockedItem("trigger"), _LockedItem("second")
    adders: list[threading.Thread] = []
    aggregate = AggregateChangeStream(source, _waiting_selector(source, trigger, second, adders))
    changes: list[AggregateChange[_LockedItem]] = []
    aggregate.observe().subscribe(changes.append)

    drainer = _background(lambda: source.add_then_notify(trigger))

    assert _joined(drainer)
    assert _joined(adders[0])
    changes.clear()
    second.changes.on_next(object())
    assert [(change.reason, change.item) for change in changes] == [
        (AggregateChangeReason.ITEM, second)
    ]
    aggregate.dispose()


@pytest.mark.conformance("AGCH-012")
def test_AGCH_012_dispose_does_not_deadlock_with_a_source_that_notifies_under_its_lock() -> None:
    source = _LockingSource()
    source.add_then_notify(_LockedItem("first"))
    aggregate = AggregateChangeStream(source, lambda item: item.changes)
    # The adder holds the source lock and waits, so that dispose reaches the
    # unsubscribe (which takes the same lock). Then it raises the callback.
    source.while_holding_lock = lambda: time.sleep(0.2)

    adder = _background(lambda: source.add_under_lock(_LockedItem("second")))
    assert wait_event(source.holding, _JOIN_BOUND)
    disposer = _background(aggregate.dispose)

    assert _joined(disposer)
    assert _joined(adder)
    assert source.handler_count == 0


def test_dispose_during_setup_releases_the_staged_and_structural_subscriptions() -> None:
    # ADR-0214, #1325: setup holds no gate, so a dispose() can run before setup
    # commits. Setup then releases what it subscribed instead of keeping it.
    staged = Item("staged")
    staged_source = _TestSource(staged)

    def dispose_then_select(item: Item) -> Observable[object]:
        target = staged_source.callback_target
        assert isinstance(target, AggregateChangeStream)
        target.dispose()
        return item.changes.observable

    staged_aggregate = aggregate(staged_source, dispose_then_select)
    assert staged.changes.subscribe_count == 1
    assert staged.changes.dispose_count == 1
    assert staged_source.handlers == []
    staged_aggregate.dispose()

    structural = Item("structural")
    structural_source = _TestSource(structural)

    def dispose_after_subscribe() -> None:
        target = structural_source.callback_target
        assert isinstance(target, AggregateChangeStream)
        target.dispose()

    structural_source.after_subscribe = dispose_after_subscribe
    structural_aggregate = aggregate(structural_source)
    assert structural_source.handlers == []
    assert structural_source.snapshot_count == 0
    assert structural.changes.subscribe_count == 0
    structural_aggregate.dispose()
