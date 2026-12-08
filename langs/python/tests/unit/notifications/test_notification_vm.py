"""Unit tests for NotificationVM — edge cases and implementation details.

Conformance-level tests live in tests/conformance/test_notifications.py.
"""

from __future__ import annotations

import asyncio
import sys
import threading
from collections.abc import Callable
from datetime import datetime, timedelta, timezone
from functools import partial
from typing import Any

import pytest
from reactivex.abc import DisposableBase
from reactivex.disposable import Disposable
from reactivex.scheduler import ImmediateScheduler
from reactivex.scheduler.scheduler import Scheduler
from reactivex.testing import TestScheduler

from vmx.notifications import (
    Notification,
    NotificationHub,
    NotificationReaction,
    NotificationType,
    NotificationVM,
    NullNotificationHub,
)

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


async def make_vm(
    lifespan: timedelta = timedelta(seconds=60),
    hub: NotificationHub | None = None,
) -> tuple[NotificationVM, NotificationHub, TestScheduler, Notification]:
    scheduler = TestScheduler()
    if hub is None:
        hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "test")
    hub.post(notification)
    vm = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=lifespan,
    )
    return vm, hub, scheduler, notification


# ---------------------------------------------------------------------------
# Construction
# ---------------------------------------------------------------------------


async def test_initial_opacity_is_one() -> None:
    vm, _, _, _ = await make_vm()
    assert vm.opacity == pytest.approx(1.0)
    vm.dispose()


async def test_initial_remaining_time_equals_lifespan() -> None:
    lifespan = timedelta(seconds=30)
    vm, _, _, _ = await make_vm(lifespan=lifespan)
    assert vm.remaining_time == lifespan
    vm.dispose()


async def test_initial_is_not_resolved() -> None:
    vm, _, _, _ = await make_vm()
    assert not vm.is_resolved
    vm.dispose()


async def test_lifespan_default_is_60s() -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    notif = Notification(NotificationType.NOTIFICATION, "x")
    hub.post(notif)
    vm = NotificationVM(notif, hub, scheduler)
    assert vm.lifespan == timedelta(seconds=60)
    vm.dispose()


# ---------------------------------------------------------------------------
# Opacity decay
# ---------------------------------------------------------------------------


async def test_opacity_zero_at_lifespan() -> None:
    lifespan = timedelta(seconds=10)
    vm, _, scheduler, _ = await make_vm(lifespan=lifespan)
    scheduler.advance_by(10)
    assert vm.opacity == pytest.approx(0.0, abs=0.01)
    vm.dispose()


async def test_opacity_midpoint_at_half_lifespan() -> None:
    lifespan = timedelta(seconds=10)
    vm, _, scheduler, _ = await make_vm(lifespan=lifespan)
    scheduler.advance_by(5)
    assert vm.opacity == pytest.approx(0.5, abs=0.01)
    vm.dispose()


async def test_opacity_does_not_go_negative() -> None:
    lifespan = timedelta(seconds=5)
    vm, _, scheduler, _ = await make_vm(lifespan=lifespan)
    scheduler.advance_by(100)  # way past lifespan
    assert vm.opacity >= 0.0
    vm.dispose()


async def test_zero_lifespan_opacity_is_zero() -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    notif = Notification(NotificationType.NOTIFICATION, "x")
    hub.post(notif)
    vm = NotificationVM(notif, hub, scheduler, lifespan=timedelta(0))
    assert vm.opacity == 0.0
    vm.dispose()


async def test_zero_lifespan_supports_synchronous_scheduler() -> None:
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "immediate")
    completion = hub.post(notification)

    vm = NotificationVM(
        notification,
        hub,
        ImmediateScheduler(),
        lifespan=timedelta(0),
    )
    await asyncio.sleep(0)

    assert vm.is_resolved
    assert completion.done()
    assert completion.result() is NotificationReaction.APPROVE
    vm.dispose()


# ---------------------------------------------------------------------------
# Auto-dismiss
# ---------------------------------------------------------------------------


async def test_auto_dismiss_sets_is_resolved() -> None:
    lifespan = timedelta(seconds=5)
    vm, _, scheduler, _ = await make_vm(lifespan=lifespan)
    scheduler.advance_by(5)
    assert vm.is_resolved
    vm.dispose()


async def test_no_auto_dismiss_before_lifespan() -> None:
    lifespan = timedelta(seconds=10)
    vm, _, scheduler, _ = await make_vm(lifespan=lifespan)
    scheduler.advance_by(9)
    assert not vm.is_resolved
    vm.dispose()


# ---------------------------------------------------------------------------
# DismissCommand
# ---------------------------------------------------------------------------


async def test_dismiss_command_resolves_with_approve() -> None:
    hub = NotificationHub()
    scheduler = TestScheduler()
    notif = Notification(NotificationType.NOTIFICATION, "dismiss")
    task = hub.post(notif)
    vm = NotificationVM(notif, hub, scheduler, lifespan=timedelta(seconds=10))

    vm.dismiss_command.execute()

    assert vm.is_resolved
    assert await task == NotificationReaction.APPROVE
    vm.dispose()


async def test_dismiss_command_cancels_timer() -> None:
    """After manual dismiss, advancing the scheduler does not double-resolve."""
    hub = NotificationHub()
    scheduler = TestScheduler()
    notif = Notification(NotificationType.NOTIFICATION, "dismiss")
    hub.post(notif)
    vm = NotificationVM(notif, hub, scheduler, lifespan=timedelta(seconds=10))

    vm.dismiss_command.execute()
    assert vm.is_resolved

    # Advance well past lifespan — must not error or double-resolve
    scheduler.advance_by(100)
    assert vm.is_resolved
    vm.dispose()


async def test_dismiss_is_idempotent() -> None:
    hub = NotificationHub()
    scheduler = TestScheduler()
    notif = Notification(NotificationType.NOTIFICATION, "x")
    hub.post(notif)
    vm = NotificationVM(notif, hub, scheduler, lifespan=timedelta(seconds=10))

    vm.dismiss_command.execute()
    vm.dismiss_command.execute()  # must not raise
    assert vm.is_resolved
    vm.dispose()


# ---------------------------------------------------------------------------
# NullNotificationHub (no hub message flow)
# ---------------------------------------------------------------------------


def test_with_null_hub_does_not_auto_resolve_from_pending() -> None:
    """NullNotificationHub emits empty Pending; VM must not spuriously resolve.

    This test is sync because NullNotificationHub does not use asyncio.
    """
    scheduler = TestScheduler()
    hub = NullNotificationHub()
    notif = Notification(NotificationType.NOTIFICATION, "x")
    # NullNotificationHub.post requires an event loop; we skip posting here
    # to test only the pending-subscription guard does not spuriously fire.
    vm = NotificationVM(notif, hub, scheduler, lifespan=timedelta(seconds=10))
    # At t=0 must not be resolved
    assert not vm.is_resolved
    vm.dispose()


# ---------------------------------------------------------------------------
# Kept render state (ADR-0197, NOTIF-019) and a disposed hub (NOTIF-020)
# ---------------------------------------------------------------------------


async def test_external_resolve_keeps_remaining_time() -> None:
    vm, hub, scheduler, notification = await make_vm(lifespan=timedelta(seconds=10))
    scheduler.advance_by(3)
    hub.resolve(notification, NotificationReaction.APPROVE)
    scheduler.advance_by(5)
    assert vm.is_resolved
    assert vm.remaining_time == timedelta(seconds=7)
    assert vm.opacity == pytest.approx(0.7)
    vm.dispose()
    scheduler.advance_by(2)
    assert vm.remaining_time == timedelta(seconds=7), "dispose keeps the first kept value"


async def test_auto_dismiss_keeps_zero_remaining_time() -> None:
    vm, _, scheduler, _ = await make_vm(lifespan=timedelta(seconds=10))
    scheduler.advance_by(10)
    assert vm.is_resolved
    scheduler.advance_by(10)
    assert vm.remaining_time == timedelta(0)
    assert vm.opacity == pytest.approx(0.0)
    vm.dispose()


class _EarlyTimerScheduler(Scheduler):
    """Fires a timer on request while the clock is still before its due time.

    A real timer can fire slightly early (ADR-0197).
    """

    def __init__(self) -> None:
        super().__init__()
        self._now = datetime(2026, 1, 1, tzinfo=timezone.utc)
        self._timers: list[tuple[datetime, Any, Any]] = []

    @property
    def now(self) -> datetime:
        return self._now

    def schedule(self, action: Any, state: Any = None) -> DisposableBase:
        return self.schedule_absolute(self._now, action, state)

    def schedule_relative(self, duetime: Any, action: Any, state: Any = None) -> DisposableBase:
        return self.schedule_absolute(self._now + self.to_timedelta(duetime), action, state)

    def schedule_absolute(self, duetime: Any, action: Any, state: Any = None) -> DisposableBase:
        self._timers.append((self.to_datetime(duetime), action, state))
        return Disposable()

    def fire_next_early(self, early: timedelta) -> None:
        due, action, state = self._timers.pop(0)
        self._now = due - early
        action(self, state)


async def test_auto_dismiss_keeps_zero_when_the_timer_fires_early() -> None:
    scheduler = _EarlyTimerScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "early")
    hub.post(notification)
    vm = NotificationVM(notification, hub, scheduler, lifespan=timedelta(seconds=10))

    scheduler.fire_next_early(timedelta(milliseconds=1))

    assert vm.is_resolved
    assert vm.remaining_time == timedelta(0)
    assert vm.opacity == 0.0
    vm.dispose()


async def test_vm_over_disposed_hub_constructs_and_dismisses() -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    hub.dispose()
    notification = Notification(NotificationType.NOTIFICATION, "late")

    vm = NotificationVM(notification, hub, scheduler, lifespan=timedelta(seconds=10))

    assert not vm.is_resolved
    vm.dismiss_command.execute()
    assert vm.is_resolved
    snapshots: list[list[Notification]] = []
    hub.pending.subscribe(on_next=snapshots.append)
    assert snapshots == [], "the disposed hub stays empty"
    vm.dispose()


class _BackClock(TestScheduler):
    """A TestScheduler whose clock can read before its start instant."""

    offset = timedelta(0)

    @property
    def now(self) -> datetime:
        return super().now + self.offset


async def test_clock_before_start_keeps_opacity_at_one_and_remaining_at_lifespan() -> None:
    lifespan = timedelta(seconds=10)
    scheduler = _BackClock()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "early")
    hub.post(notification)
    vm = NotificationVM(notification, hub, scheduler, lifespan=lifespan)

    scheduler.offset = timedelta(seconds=-5)

    assert vm.opacity == pytest.approx(1.0)
    assert vm.remaining_time == lifespan
    vm.dispose()


def _race(first: Callable[[], None], second: Callable[[], None]) -> list[Exception]:
    """Run two steps on two threads that start together; return the errors they raised."""
    barrier = threading.Barrier(2)
    errors: list[Exception] = []

    def worker(step: Callable[[], None]) -> None:
        try:
            barrier.wait()
            step()
        except Exception as error:
            errors.append(error)

    threads = [threading.Thread(target=worker, args=(step,)) for step in (first, second)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    return errors


class _WindowVM(NotificationVM):
    """Pauses the first write of ``_is_resolved`` true, between the check and the write.

    The pause lasts until the other thread has finished, or one second passes. An
    unlocked check-then-write lets both threads pass the check, so both resolve.
    """

    def __init__(self, *args: Any, **kwargs: Any) -> None:
        self._other_finished = threading.Event()
        self._pause_taken = threading.Lock()
        super().__init__(*args, **kwargs)

    def __setattr__(self, name: str, value: Any) -> None:
        # Only the first thread to reach the write takes the pause (non-blocking acquire).
        if name == "_is_resolved" and value and self._pause_taken.acquire(blocking=False):
            self._other_finished.wait(timeout=1.0)
        super().__setattr__(name, value)


async def test_paused_claim_on_two_threads_still_resolves_once() -> None:
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "window")
    hub.post(notification)
    vm = _WindowVM(notification, hub, scheduler, lifespan=timedelta(seconds=10))
    names: list[str] = []
    vm.property_changed.subscribe(on_next=names.append)

    def expire_and_signal() -> None:
        try:
            scheduler.advance_by(10)
        finally:
            vm._other_finished.set()

    def dismiss_and_signal() -> None:
        try:
            vm.dismiss_command.execute()
        finally:
            vm._other_finished.set()

    errors = _race(expire_and_signal, dismiss_and_signal)

    assert errors == []
    assert names.count("is_resolved") == 1
    vm.dispose()


async def test_expiry_and_dismiss_on_two_threads_resolve_once() -> None:
    previous_interval = sys.getswitchinterval()
    sys.setswitchinterval(1e-6)
    try:
        for _ in range(1000):
            vm, _, scheduler, _ = await make_vm(lifespan=timedelta(seconds=10))
            names: list[str] = []
            vm.property_changed.subscribe(on_next=names.append)

            errors = _race(partial(scheduler.advance_by, 10), vm.dismiss_command.execute)

            assert errors == []
            assert names.count("is_resolved") == 1
            vm.dispose()
    finally:
        sys.setswitchinterval(previous_interval)


async def test_dispose_between_the_check_and_the_change_does_not_raise(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """A dispose on another thread can dispose the change subject after the disposed check."""
    vm, _, _, _ = await make_vm()
    subject = vm._property_changed_subject
    emit = subject.on_next

    def dispose_then_emit(value: str) -> None:
        vm.dispose()
        emit(value)

    monkeypatch.setattr(subject, "on_next", dispose_then_emit)

    vm.dismiss_command.execute()

    assert vm.is_resolved
