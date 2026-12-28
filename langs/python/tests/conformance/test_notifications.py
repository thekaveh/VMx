"""Conformance tests: NOTIF-001..021 — notification sub-package.

Per spec/16-notifications.md, ADR-0013, ADR-0031, ADR-0197, ADR-0257.
"""

from __future__ import annotations

import asyncio
import logging
import time
from datetime import timedelta
from threading import Barrier, Event, Thread, get_ident
from typing import Any

import pytest
from reactivex.testing import TestScheduler

from tests.conformance.test_hub import _make_msg
from tests.liveness import HANG_GUARD, join_thread
from vmx import MessageHub
from vmx._wait_for_graph import WAITS
from vmx.notifications import (
    ConfirmationVM,
    Notification,
    NotificationHub,
    NotificationReaction,
    NotificationType,
    NotificationVM,
    NullNotificationHub,
    make_confirm,
)

# Most tests below are async and await the hub's futures; the two enum-shape
# checks (NOTIF-004, NOTIF-005) and the loop-less post (NOTIF-027) are sync.


# ---------------------------------------------------------------------------
# NOTIF-001 — Post awaitable completes on Resolve
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-001")
async def test_NOTIF_001_post_awaitable_completes_on_resolve() -> None:
    hub = NotificationHub()
    n = Notification(NotificationType.NOTIFICATION, "info")
    task = hub.post(n)
    hub.resolve(n, NotificationReaction.APPROVE)
    assert await task == NotificationReaction.APPROVE


# ---------------------------------------------------------------------------
# NOTIF-002 — Post adds to Pending
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-002")
async def test_NOTIF_002_post_adds_to_pending() -> None:
    hub = NotificationHub()
    last: list[Notification] = []

    def _on_next(snapshot: list[Notification]) -> None:
        last.clear()
        last.extend(snapshot)

    hub.pending.subscribe(on_next=_on_next)
    n = Notification(NotificationType.NOTIFICATION, "info")
    hub.post(n)
    assert n in last


# ---------------------------------------------------------------------------
# NOTIF-003 — Resolve removes from Pending
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-003")
async def test_NOTIF_003_resolve_removes_from_pending() -> None:
    hub = NotificationHub()
    last: list[Notification] = []

    def _on_next(snapshot: list[Notification]) -> None:
        last.clear()
        last.extend(snapshot)

    hub.pending.subscribe(on_next=_on_next)
    n = Notification(NotificationType.NOTIFICATION, "info")
    hub.post(n)
    hub.resolve(n, NotificationReaction.APPROVE)
    assert n not in last


# ---------------------------------------------------------------------------
# NOTIF-004 — NotificationType enum members
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-004")
def test_NOTIF_004_notificationtype_members() -> None:
    assert set(NotificationType) == {
        NotificationType.ERROR,
        NotificationType.NOTIFICATION,
        NotificationType.CONFIRMATION,
    }


# ---------------------------------------------------------------------------
# NOTIF-005 — NotificationReaction enum members
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-005")
def test_NOTIF_005_notificationreaction_members() -> None:
    assert set(NotificationReaction) == {
        NotificationReaction.PENDING,
        NotificationReaction.APPROVE,
        NotificationReaction.REJECT,
    }


# ---------------------------------------------------------------------------
# NOTIF-006 — Resolved task carries the reaction
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-006")
async def test_NOTIF_006_resolved_task_carries_reaction() -> None:
    hub = NotificationHub()
    n = Notification(NotificationType.NOTIFICATION, "info")
    task = hub.post(n)
    hub.resolve(n, NotificationReaction.REJECT)
    assert await task == NotificationReaction.REJECT


# ---------------------------------------------------------------------------
# NOTIF-007 — Confirmation Approve / Reject
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-007")
async def test_NOTIF_007_confirmation_approve_or_reject() -> None:
    hub = NotificationHub()
    n_approve = Notification(NotificationType.CONFIRMATION, "x")
    n_reject = Notification(NotificationType.CONFIRMATION, "y")
    task_approve = hub.post(n_approve)
    task_reject = hub.post(n_reject)
    hub.resolve(n_approve, NotificationReaction.APPROVE)
    hub.resolve(n_reject, NotificationReaction.REJECT)
    assert await task_approve == NotificationReaction.APPROVE
    assert await task_reject == NotificationReaction.REJECT


# ---------------------------------------------------------------------------
# NOTIF-008 — Resolving unknown is no-op
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-008")
async def test_NOTIF_008_resolve_unknown_noop() -> None:
    hub = NotificationHub()
    posted = Notification(NotificationType.CONFIRMATION, "real")
    hub.post(posted)
    snapshots: list[list[Notification]] = []
    hub.pending.subscribe(snapshots.append)

    orphan = Notification(NotificationType.NOTIFICATION, "stray")
    hub.resolve(orphan, NotificationReaction.APPROVE)  # must not raise

    # Catalog And-clause: Pending is unchanged — no new emission beyond the
    # subscription snapshot, which still contains exactly the posted one.
    assert len(snapshots) == 1
    assert snapshots[0] == [posted]


# ---------------------------------------------------------------------------
# NOTIF-009 — NullNotificationHub.post resolves Approve immediately
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-009")
async def test_NOTIF_009_nullhub_post_immediate_approve() -> None:
    hub = NullNotificationHub()
    n = Notification(NotificationType.CONFIRMATION, "x")
    task = hub.post(n)
    assert task.done() is True
    assert await task == NotificationReaction.APPROVE


# ---------------------------------------------------------------------------
# NOTIF-010 — make_confirm helper
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-010")
async def test_NOTIF_010_make_confirm_helper() -> None:
    hub = NotificationHub()
    confirm = make_confirm(hub, "ok?")

    # Auto-approve any pending notification
    def approve_all(snapshot: list[Notification]) -> None:
        for n in list(snapshot):
            hub.resolve(n, NotificationReaction.APPROVE)

    def reject_all(snapshot: list[Notification]) -> None:
        for n in list(snapshot):
            hub.resolve(n, NotificationReaction.REJECT)

    sub = hub.pending.subscribe(on_next=approve_all)
    assert await confirm() is True
    sub.dispose()

    sub = hub.pending.subscribe(on_next=reject_all)
    assert await confirm() is False
    sub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-011 — NotificationVM opacity decays linearly
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-011")
async def test_NOTIF_011_notification_vm_opacity_decays_linearly() -> None:
    """NotificationVM opacity decays linearly from 1.0 to 0.0 over Lifespan."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "hi")
    hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    assert abs(sut.opacity - 1.0) < 1e-9, "at t=0 opacity is 1.0"

    scheduler.advance_by(5)  # 5 ticks = 5 seconds
    assert abs(sut.opacity - 0.5) < 0.01, f"at t=5s opacity is 0.5, got {sut.opacity}"

    scheduler.advance_by(5)  # total 10 seconds = lifespan
    assert abs(sut.opacity) < 0.01, f"at t=10s opacity is 0.0, got {sut.opacity}"
    sut.dispose()


# ---------------------------------------------------------------------------
# NOTIF-012 — NotificationVM auto-dismisses on expiry
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-012")
async def test_NOTIF_012_notification_vm_auto_dismisses_on_expiry() -> None:
    """NotificationVM auto-dismisses (resolves Approve) at Lifespan expiry."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "auto")
    task = hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    assert not sut.is_resolved, "not resolved at t=0"

    scheduler.advance_by(10)  # advance to lifespan

    assert sut.is_resolved, "auto-dismissed at lifespan expiry"
    assert await task == NotificationReaction.APPROVE, "hub task resolved with Approve"
    sut.dispose()


# ---------------------------------------------------------------------------
# NOTIF-013 — ConfirmationVM approve + reject commands
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-013")
async def test_NOTIF_013_confirmation_vm_approve_and_reject_commands() -> None:
    """ConfirmationVM exposes approve_command + reject_command resolving correctly."""
    scheduler = TestScheduler()

    # ApproveCommand resolves with APPROVE
    hub_a = NotificationHub()
    n_a = Notification(NotificationType.CONFIRMATION, "approve me")
    task_a = hub_a.post(n_a)
    sut_a = ConfirmationVM(notification=n_a, hub=hub_a, scheduler=scheduler)
    sut_a.approve_command.execute()
    assert sut_a.is_resolved
    assert await task_a == NotificationReaction.APPROVE
    sut_a.dispose()

    # RejectCommand resolves with REJECT
    hub_r = NotificationHub()
    n_r = Notification(NotificationType.CONFIRMATION, "reject me")
    task_r = hub_r.post(n_r)
    sut_r = ConfirmationVM(notification=n_r, hub=hub_r, scheduler=scheduler)
    sut_r.reject_command.execute()
    assert sut_r.is_resolved
    assert await task_r == NotificationReaction.REJECT
    sut_r.dispose()


class _CountingNotificationVM(NotificationVM):
    """NotificationVM that counts lifespan-timer expirations, then runs the base hook."""

    def __init__(self, **kwargs: Any) -> None:
        self.expire_calls = 0
        super().__init__(**kwargs)

    def _on_expire(self) -> None:
        self.expire_calls += 1
        super()._on_expire()


# ---------------------------------------------------------------------------
# NOTIF-014 — Manual DismissCommand cancels the timer
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-014")
async def test_NOTIF_014_manual_dismiss_cancels_timer() -> None:
    """Manual dismiss_command cancels the lifespan timer; the expire hook never runs."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "dismiss me")
    hub.post(notification)
    sut = _CountingNotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    # Dismiss manually at t=0
    sut.dismiss_command.execute()
    assert sut.is_resolved, "resolved by manual dismiss"

    # Advance past lifespan — the cancelled timer must not run the expire hook
    scheduler.advance_by(20)  # well past lifespan

    assert sut.expire_calls == 0, "manual dismiss cancels the lifespan timer"
    # Still resolved (idempotent), notification is out of pending
    assert sut.is_resolved
    pending_items: list[Notification] = []
    hub.pending.subscribe(on_next=lambda lst: pending_items.extend(lst))
    assert notification not in pending_items, "notification removed from pending on dismiss"
    sut.dispose()


# ---------------------------------------------------------------------------
# NOTIF-015 — Hub Resolve propagates to VM IsResolved
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-015")
async def test_NOTIF_015_hub_resolve_propagates_to_vm_is_resolved() -> None:
    """Hub-side resolve() propagates to VM is_resolved state."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "hub resolves")
    hub.post(notification)
    sut = _CountingNotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=60),
    )

    assert not sut.is_resolved, "not resolved yet"

    # External resolve via hub
    hub.resolve(notification, NotificationReaction.APPROVE)

    assert sut.is_resolved, "is_resolved propagated from hub resolve"

    # Advance past lifespan — timer must not re-fire
    scheduler.advance_by(60)
    assert sut.expire_calls == 0, "hub resolve cancels the lifespan timer"
    assert sut.is_resolved, "still resolved after timer advance"
    sut.dispose()


# ---------------------------------------------------------------------------
# NOTIF-016 — Deterministic behavior under TestScheduler / fake clock
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-016")
async def test_NOTIF_016_deterministic_under_test_scheduler() -> None:
    """Deterministic behavior under injected TestScheduler / fake clock."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "tick")
    hub.post(notification)
    sut = _CountingNotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    # t=0: opacity 1.0, not resolved
    assert abs(sut.opacity - 1.0) < 1e-9
    assert not sut.is_resolved

    # t=5s: opacity 0.5
    scheduler.advance_by(5)
    assert abs(sut.opacity - 0.5) < 0.01
    assert not sut.is_resolved

    # t=10s: auto-dismissed exactly at lifespan
    scheduler.advance_by(5)
    assert sut.is_resolved, "auto-dismissed exactly at lifespan"
    assert abs(sut.opacity) < 0.01
    assert sut.remaining_time == timedelta(0), "remaining time is zero at the lifespan"
    assert sut.expire_calls == 1, "the lifespan timer runs the expire hook exactly once"

    # No double-resolve: advancing further does nothing and fires no second expiry
    scheduler.advance_by(100)
    assert sut.is_resolved
    assert sut.expire_calls == 1
    sut.dispose()


# ---------------------------------------------------------------------------
# resolve() thread-safety (unit; not a conformance ID)
# ---------------------------------------------------------------------------


async def test_resolve_is_thread_safe() -> None:
    """resolve() may be called from a thread other than the event loop's.

    Regression test: previously resolve() called asyncio.Future.set_result
    directly, which is not thread-safe. The fix routes the call through
    loop.call_soon_threadsafe; this test exercises the cross-thread path.
    """
    import threading

    hub = NotificationHub()
    n = Notification(NotificationType.NOTIFICATION, "info")
    future = hub.post(n)

    def worker() -> None:
        hub.resolve(n, NotificationReaction.APPROVE)

    t = threading.Thread(target=worker, daemon=True)
    t.start()

    result = await asyncio.wait_for(future, HANG_GUARD)
    join_thread(t)
    assert result == NotificationReaction.APPROVE


# ---------------------------------------------------------------------------
# Concurrent hub delivery
# ---------------------------------------------------------------------------


def test_opposing_notification_hub_callbacks_do_not_deadlock() -> None:
    first = NotificationHub()
    second = NotificationHub()
    first_notification = Notification(NotificationType.NOTIFICATION, "first")
    second_notification = Notification(NotificationType.NOTIFICATION, "second")
    callbacks_ready = Barrier(2)

    def on_first(snapshot: list[Notification]) -> None:
        if first_notification in snapshot:
            callbacks_ready.wait(timeout=HANG_GUARD)
            second.resolve(second_notification, NotificationReaction.APPROVE)

    def on_second(snapshot: list[Notification]) -> None:
        if second_notification in snapshot:
            callbacks_ready.wait(timeout=HANG_GUARD)
            first.resolve(first_notification, NotificationReaction.APPROVE)

    first.pending.subscribe(on_first)
    second.pending.subscribe(on_second)
    senders = [
        Thread(target=lambda: asyncio.run(_post_once(first, first_notification)), daemon=True),
        Thread(target=lambda: asyncio.run(_post_once(second, second_notification)), daemon=True),
    ]
    for sender in senders:
        sender.start()
    for sender in senders:
        join_thread(sender, 2 * HANG_GUARD)

    assert all(not sender.is_alive() for sender in senders)


async def _post_once(hub: NotificationHub, notification: Notification) -> None:
    hub.post(notification)


# NOTIF-017 — Hub dispose resolves in-flight waiters with Pending
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-017")
async def test_NOTIF_017_dispose_resolves_inflight_waiters_with_pending() -> None:
    hub = NotificationHub()
    completed: list[bool] = []
    values: list[list[Notification]] = []
    hub.pending.subscribe(on_next=values.append, on_completed=lambda: completed.append(True))
    task = hub.post(Notification(NotificationType.CONFIRMATION, "in-flight"))
    before_dispose = len(values)

    hub.dispose()

    assert await task == NotificationReaction.PENDING
    assert completed == [True], "pending observable completes on dispose"
    assert len(values) == before_dispose, "dispose sends no final snapshot (ADR-0197)"

    # Subsequent post resolves immediately with PENDING and does not enqueue.
    late = hub.post(Notification(NotificationType.NOTIFICATION, "late"))
    assert late.done()
    assert late.result() == NotificationReaction.PENDING

    # Subsequent resolve is a no-op; second dispose is a no-op.
    hub.resolve(Notification(NotificationType.NOTIFICATION, "ghost"), NotificationReaction.APPROVE)
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-018 — commands report can_execute False during VM disposal
# ---------------------------------------------------------------------------


def _pending(hub: NotificationHub) -> list[Notification]:
    snapshot: list[list[Notification]] = []
    hub.pending.subscribe(snapshot.append).dispose()
    return snapshot[-1]


@pytest.mark.conformance("NOTIF-018")
async def test_NOTIF_018_confirmation_commands_are_disabled_during_dispose() -> None:
    hub = NotificationHub()
    notification = Notification(NotificationType.CONFIRMATION, "dispose me")
    posted = hub.post(notification)
    sut = ConfirmationVM(notification=notification, hub=hub, scheduler=TestScheduler())
    commands = (sut.dismiss_command, sut.approve_command, sut.reject_command)
    calls: list[int] = []
    reads: list[bool] = []

    def _on_change(_: object) -> None:
        calls.append(1)
        reads.extend(command.can_execute() for command in commands)
        sut.reject_command.execute()

    for command in commands:
        command.can_execute_changed.subscribe(_on_change)

    sut.dispose()

    assert calls, "a disposal CanExecuteChanged handler ran"
    assert reads and not any(reads), "every read during dispose() returns False"
    assert not sut.is_resolved
    assert _pending(hub) == [notification], "the notification is still pending"
    assert not posted.done(), "the posted awaitable has not resolved"

    calls.clear()
    sut.dispose()

    assert calls == [], "a second dispose() raises no CanExecuteChanged"
    assert _pending(hub) == [notification]
    hub.dispose()


@pytest.mark.conformance("NOTIF-018")
async def test_NOTIF_018_dismiss_command_is_disabled_during_dispose() -> None:
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "dispose me")
    hub.post(notification)
    sut = NotificationVM(notification=notification, hub=hub, scheduler=TestScheduler())
    reads: list[bool] = []
    sut.dismiss_command.can_execute_changed.subscribe(
        lambda _: reads.append(sut.dismiss_command.can_execute())
    )

    sut.dispose()

    assert reads and not any(reads), "every read during dispose() returns False"
    assert not sut.is_resolved
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-019 — Remaining time and opacity stop at resolution or disposal
# ---------------------------------------------------------------------------


def _vm_with_ten_second_lifespan(
    hub: NotificationHub, scheduler: TestScheduler, text: str
) -> NotificationVM:
    notification = Notification(NotificationType.NOTIFICATION, text)
    hub.post(notification)
    return NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )


@pytest.mark.conformance("NOTIF-019")
async def test_NOTIF_019_render_state_stops_at_resolution_or_disposal() -> None:
    """remaining_time and opacity keep their values from resolution or disposal."""
    hub = NotificationHub()

    scheduler = TestScheduler()
    dismissed = _vm_with_ten_second_lifespan(hub, scheduler, "dismissed")
    dismissed.dismiss_command.execute()
    scheduler.advance_by(10)
    assert dismissed.remaining_time == timedelta(seconds=10)
    assert dismissed.opacity == pytest.approx(1.0)
    dismissed.dispose()

    scheduler = TestScheduler()
    disposed = _vm_with_ten_second_lifespan(hub, scheduler, "disposed")
    disposed.dispose()
    scheduler.advance_by(10)
    assert disposed.remaining_time == timedelta(seconds=10)
    assert disposed.opacity == pytest.approx(1.0)

    scheduler = TestScheduler()
    late = _vm_with_ten_second_lifespan(hub, scheduler, "late")
    scheduler.advance_by(4)
    late.dismiss_command.execute()
    scheduler.advance_by(6)
    assert late.remaining_time == timedelta(seconds=6)
    assert abs(late.opacity - 0.6) < 0.01
    late.dispose()
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-020 — A pending subscription after hub dispose receives completion only
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-020")
async def test_NOTIF_020_late_pending_subscription_receives_completion_only() -> None:
    hub = NotificationHub()
    hub.post(Notification(NotificationType.NOTIFICATION, "posted"))
    hub.dispose()

    values: list[list[Notification]] = []
    errors: list[Exception] = []
    completed: list[bool] = []
    hub.pending.subscribe(
        on_next=values.append,
        on_error=errors.append,
        on_completed=lambda: completed.append(True),
    )

    assert values == [], "no snapshot: neither the posted notification nor []"
    assert errors == []
    assert completed == [True]

    # A subscriber with no error handler does not raise either.
    hub.pending.subscribe(on_next=values.append)
    assert values == []


# ---------------------------------------------------------------------------
# NOTIF-021 — A timer or decay-tick failure is contained, and the decay keeps running
# ---------------------------------------------------------------------------


class _ResolveFailingHub(NotificationHub):
    """A hub whose resolve raises, as a failing Pending subscriber makes it raise."""

    def resolve(self, notification: Notification, reaction: NotificationReaction) -> None:
        raise RuntimeError("hub resolve fails")


@pytest.mark.conformance("NOTIF-021")
async def test_NOTIF_021_expiry_with_failing_pending_subscriber_is_contained() -> None:
    """A Pending subscriber that fails on the empty list does not stop auto-dismiss."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "expiring")
    task = hub.post(notification)

    def fail_when_empty(snapshot: list[Notification]) -> None:
        if not snapshot:
            raise RuntimeError("pending subscriber fails when the list is empty")

    hub.pending.subscribe(on_next=fail_when_empty)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )
    changed: list[str] = []
    sut.property_changed.subscribe(on_next=changed.append)

    scheduler.advance_by(10)  # must not raise into the caller

    assert sut.is_resolved, "auto-dismissed at expiry"
    assert "is_resolved" in changed, "the IsResolved change is raised"
    assert await task == NotificationReaction.APPROVE, "the Post awaitable completed"
    sut.dispose()
    hub.dispose()


@pytest.mark.conformance("NOTIF-021")
async def test_NOTIF_021_decay_tick_with_failing_handler_keeps_decaying() -> None:
    """A PropertyChanged handler that fails once does not stop the decay tick."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "fading")
    hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
        tick_interval=timedelta(seconds=1),
    )
    raised: list[str] = []
    failed = False

    def fail_once_on_remaining_time(name: str) -> None:
        nonlocal failed
        if name == "remaining_time" and not failed:
            failed = True
            raise RuntimeError("handler fails on the first RemainingTime change")

    # The recording subscriber comes first, so it sees every change of each tick.
    sut.property_changed.subscribe(on_next=raised.append)
    sut.property_changed.subscribe(on_next=fail_once_on_remaining_time)

    scheduler.advance_by(1)  # first tick: the handler fails; must not raise
    raised.clear()
    scheduler.advance_by(1)  # second tick: must still run

    assert "remaining_time" in raised, "the second tick raises RemainingTime"
    assert not sut.is_resolved, "the decay does not resolve the notification"
    sut.dispose()
    hub.dispose()


@pytest.mark.conformance("NOTIF-021")
async def test_NOTIF_021_auto_dismiss_raises_is_resolved_when_hub_resolve_fails(
    caplog: pytest.LogCaptureFixture,
) -> None:
    """A hub resolve that fails at auto-dismiss still raises IsResolved, and is logged."""
    scheduler = TestScheduler()
    hub = _ResolveFailingHub()
    notification = Notification(NotificationType.NOTIFICATION, "hub fails")
    hub.post(notification)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )
    changed: list[str] = []
    sut.property_changed.subscribe(on_next=changed.append)

    with caplog.at_level(logging.ERROR):
        scheduler.advance_by(10)  # the hub failure does not reach the scheduler

    assert sut.is_resolved, "auto-dismissed at expiry"
    assert changed == ["is_resolved", "remaining_time", "opacity"], "the timeline is raised"
    assert any(record.exc_info is not None for record in caplog.records), "failure is logged"
    sut.dispose()
    hub.dispose()


@pytest.mark.conformance("NOTIF-021")
async def test_notif021_is_resolved_handler_failure_at_auto_dismiss_is_contained() -> None:
    """A PropertyChanged handler that fails on IsResolved does not reach the scheduler."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "handler fails")
    task = hub.post(notification)
    lifespan = timedelta(seconds=10)
    sut = NotificationVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=lifespan,
    )
    recorded: list[str] = []

    def record_and_fail_on_is_resolved(name: str) -> None:
        recorded.append(name)
        if name == "is_resolved":
            raise RuntimeError("is_resolved handler failure")

    sut.property_changed.subscribe(on_next=record_and_fail_on_is_resolved)

    scheduler.advance_by(lifespan)  # must not raise into the caller

    assert sut.is_resolved, "auto-dismissed at expiry"
    assert "is_resolved" in recorded, "the handler ran on the IsResolved change"
    assert await task == NotificationReaction.APPROVE, "the Post awaitable completed"
    sut.dispose()
    hub.dispose()


class _OnExpireFailingVM(NotificationVM):
    """A subclass whose _on_expire override fails; only the default auto-dismiss is contained."""

    def _on_expire(self) -> None:
        raise RuntimeError("override failure")


@pytest.mark.conformance("NOTIF-021")
async def test_notif021_on_expire_override_failure_reaches_the_scheduler() -> None:
    """A failing _on_expire override is not contained, so its failure reaches the scheduler."""
    scheduler = TestScheduler()
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "override fails")
    hub.post(notification)
    sut = _OnExpireFailingVM(
        notification=notification,
        hub=hub,
        scheduler=scheduler,
        lifespan=timedelta(seconds=10),
    )

    with pytest.raises(RuntimeError, match="override failure"):
        scheduler.advance_by(10)  # the override's failure is not contained (ADR-0257)
    sut.dispose()
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-022 — A failing Pending subscriber drops no snapshot
# ---------------------------------------------------------------------------


def _waits_in_graph(idents: list[int]) -> bool:
    """Poll until the thread whose ident ``idents`` holds records a wait-for-graph wait.

    The thread may record its ident after the poll starts, so each pass reads
    ``idents`` again. Returns whether the wait was recorded before ``HANG_GUARD``
    expired (#2749).
    """
    deadline = time.monotonic() + HANG_GUARD
    while not (idents and WAITS.is_waiting_for_testing(idents[0])):
        if time.monotonic() >= deadline:
            return False
        time.sleep(0.001)
    return True


@pytest.mark.conformance("NOTIF-022")
async def test_NOTIF_022_failing_pending_subscriber_drops_no_snapshot() -> None:
    hub = NotificationHub()
    n1 = Notification(NotificationType.NOTIFICATION, "n1")
    n2 = Notification(NotificationType.NOTIFICATION, "n2")
    first = hub.post(n1)
    s0: list[list[Notification]] = []
    s3: list[list[Notification]] = []
    armed = [True]

    def resolve_on_pair(snapshot: list[Notification]) -> None:
        if n2 in snapshot:
            hub.resolve(n1, NotificationReaction.APPROVE)

    def fail_once(snapshot: list[Notification]) -> None:
        if armed[0] and n2 in snapshot:
            armed[0] = False
            raise RuntimeError("subscriber fails")

    hub.pending.subscribe(on_next=lambda snapshot: s0.append(list(snapshot)))
    hub.pending.subscribe(on_next=resolve_on_pair)
    hub.pending.subscribe(on_next=fail_once)
    hub.pending.subscribe(on_next=lambda snapshot: s3.append(list(snapshot)))

    with pytest.raises(RuntimeError, match="subscriber fails"):
        hub.post(n2)

    assert await first == NotificationReaction.APPROVE, "n1 completed"
    assert s0 == [[n1], [n1, n2], [n2]]
    assert s3 == [[n1], [n1, n2], [n2]]
    assert _pending(hub) == [n2], "a later subscriber receives the current snapshot"
    hub.dispose()


@pytest.mark.conformance("NOTIF-022")
async def test_NOTIF_022_queued_post_does_not_raise_an_earlier_delivery_failure() -> None:
    hub = NotificationHub()
    n1 = Notification(NotificationType.NOTIFICATION, "n1")
    n2 = Notification(NotificationType.NOTIFICATION, "n2")
    entered = Event()
    release = Event()

    def fail_on_first(snapshot: list[Notification]) -> None:
        if snapshot == [n1] and not entered.is_set():
            entered.set()
            release.wait(HANG_GUARD)
            raise RuntimeError("delivery failed")

    hub.pending.subscribe(on_next=fail_on_first)
    errors: dict[str, BaseException] = {}

    def post_from_thread(name: str, notification: Notification) -> None:
        async def run() -> None:
            hub.post(notification)

        try:
            asyncio.run(run())
        except BaseException as error:
            errors[name] = error

    thread_a = Thread(target=post_from_thread, args=("a", n1), daemon=True)
    thread_a.start()
    assert entered.wait(HANG_GUARD), "thread A entered its delivery"
    thread_b = Thread(target=post_from_thread, args=("b", n2), daemon=True)
    thread_b.start()
    b_queued = _waits_in_graph([thread_b.ident or 0])
    release.set()
    join_thread(thread_a, HANG_GUARD)
    join_thread(thread_b, HANG_GUARD)
    assert b_queued, "thread B queues behind thread A's delivery"
    assert isinstance(errors.get("a"), RuntimeError), "thread A raises its own failure"
    assert "b" not in errors, "thread B does not raise thread A's failure"
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-023 — A failing Pending subscriber takes the call-fed route of Post, Resolve and Dispose
# ---------------------------------------------------------------------------


class _PendingSubscriberError(Exception):
    """A Pending subscriber's failure in the NOTIF-023 tests."""


@pytest.mark.conformance("NOTIF-023")
async def test_NOTIF_023_failing_pending_subscriber_takes_the_call_fed_route_of_resolve() -> None:
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "saved")
    post = hub.post(notification)
    armed = [False]

    def fail_when_armed(_: list[Notification]) -> None:
        if armed[0]:
            raise _PendingSubscriberError

    hub.pending.subscribe(on_next=fail_when_armed)
    snapshots: list[list[Notification]] = []
    hub.pending.subscribe(on_next=snapshots.append)
    armed[0] = True

    with pytest.raises(_PendingSubscriberError):
        hub.resolve(notification, NotificationReaction.APPROVE)

    assert snapshots[-1] == [], "the later subscriber receives the empty list"
    assert await asyncio.wait_for(post, timeout=HANG_GUARD) is NotificationReaction.APPROVE
    hub.dispose()


@pytest.mark.conformance("NOTIF-023")
async def test_NOTIF_023_confirmation_raises_is_resolved_when_resolve_throws() -> None:
    hub = NotificationHub()
    notification = Notification(NotificationType.CONFIRMATION, "confirm?")
    hub.post(notification)
    armed = [False]

    def fail_when_armed(_: list[Notification]) -> None:
        if armed[0]:
            raise _PendingSubscriberError

    hub.pending.subscribe(on_next=fail_when_armed)
    vm = ConfirmationVM(notification=notification, hub=hub, scheduler=TestScheduler())
    changed: list[str] = []
    vm.property_changed.subscribe(on_next=changed.append)
    armed[0] = True

    with pytest.raises(_PendingSubscriberError):
        vm.approve_command.execute()

    assert "is_resolved" in changed, "the IsResolved change is raised whether or not resolve raises"
    vm.dispose()
    hub.dispose()


@pytest.mark.conformance("NOTIF-023")
async def test_NOTIF_023_failing_pending_completion_is_raised_from_dispose() -> None:
    hub = NotificationHub()
    post = hub.post(Notification(NotificationType.NOTIFICATION, "saved"))

    def fail_on_completion() -> None:
        raise _PendingSubscriberError

    hub.pending.subscribe(on_completed=fail_on_completion)

    with pytest.raises(_PendingSubscriberError):
        hub.dispose()

    assert await asyncio.wait_for(post, timeout=HANG_GUARD) is NotificationReaction.PENDING


# ---------------------------------------------------------------------------
# NOTIF-024 — A cross-thread notification-hub wait joins the wait-for graph
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-024")
async def test_NOTIF_024_cross_thread_cycle_finishes_and_snapshots_stay_in_order() -> None:
    """A drainer that sends on a message hub, while another thread holds its batch
    and resolves a notification, is a refused cycle: both threads finish (ADR-0280)."""
    hub = NotificationHub()
    messages = MessageHub()
    n1 = Notification(NotificationType.NOTIFICATION, "n1")
    n2 = Notification(NotificationType.NOTIFICATION, "n2")
    hub.post(n1)
    hub.post(n2)
    snapshots: list[list[Notification]] = []

    def observe(snapshot: list[Notification]) -> None:
        snapshots.append(list(snapshot))
        if snapshot == [n2]:
            messages.send(_make_msg("delivery"))

    subscription = hub.pending.subscribe(on_next=observe)
    batch_open = Event()
    drainer_ident: list[int] = []
    drainer_waited: list[bool] = []

    def owner() -> None:
        with messages.batch():
            batch_open.set()
            # The drainer's send waits on this batch before this resolve (#2749).
            drainer_waited.append(_waits_in_graph(drainer_ident))
            hub.resolve(n2, NotificationReaction.APPROVE)

    def drainer() -> None:
        drainer_ident.append(get_ident())
        batch_open.wait(HANG_GUARD)
        hub.resolve(n1, NotificationReaction.APPROVE)

    threads = [Thread(target=owner, daemon=True), Thread(target=drainer, daemon=True)]
    for thread in threads:
        thread.start()
    for thread in threads:
        await asyncio.to_thread(join_thread, thread, 3)

    assert not any(thread.is_alive() for thread in threads), "both threads finish within the bound"
    assert drainer_waited == [True], "the drainer waits on the batch"
    assert snapshots == [[n1, n2], [n2], []], "the snapshots arrive in order"
    subscription.dispose()


@pytest.mark.conformance("NOTIF-024")
async def test_NOTIF_024_non_cyclic_cross_thread_wait_returns_after_its_snapshot() -> None:
    """A wait that closes no cycle returns only after its own snapshot is delivered."""
    hub = NotificationHub()
    n1 = Notification(NotificationType.NOTIFICATION, "n1")
    n2 = Notification(NotificationType.NOTIFICATION, "n2")
    hub.post(n1)
    hub.post(n2)
    first_delivering = Event()
    delivered: list[list[Notification]] = []
    waiter_ident: list[int] = []
    waiter_waited: list[bool] = []

    def observe(snapshot: list[Notification]) -> None:
        delivered.append(list(snapshot))
        if snapshot == [n2]:
            first_delivering.set()
            # The waiter's resolve queues behind this delivery (#2749).
            waiter_waited.append(_waits_in_graph(waiter_ident))

    subscription = hub.pending.subscribe(on_next=observe)
    results: list[bool] = []

    def drainer() -> None:
        hub.resolve(n1, NotificationReaction.APPROVE)

    def waiter() -> None:
        waiter_ident.append(get_ident())
        first_delivering.wait(HANG_GUARD)
        hub.resolve(n2, NotificationReaction.APPROVE)
        results.append(bool(delivered) and delivered[-1] == [])

    threads = [Thread(target=drainer, daemon=True), Thread(target=waiter, daemon=True)]
    for thread in threads:
        thread.start()
    for thread in threads:
        await asyncio.to_thread(join_thread, thread, 3)

    assert not any(thread.is_alive() for thread in threads), "both threads finish within the bound"
    assert waiter_waited == [True], "the waiter waits for the drainer"
    assert results == [True], "the wait returned only after its snapshot was delivered"
    subscription.dispose()


# ---------------------------------------------------------------------------
# NOTIF-025 — The change stream orders resolution and decay ticks; a zero tick interval is silent
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-025")
async def test_NOTIF_025_change_stream_orders_resolution_and_decay_ticks() -> None:
    """Resolution raises is_resolved, remaining_time, then opacity; each tick raises the last two.

    A zero tick interval (the default) raises no tick change, and a VM built after its
    notification was resolved reports is_resolved False until it expires.
    """
    tick_hub = NotificationHub()
    tick_scheduler = TestScheduler()
    ticked = Notification(NotificationType.NOTIFICATION, "tick")
    tick_hub.post(ticked)
    ticking = NotificationVM(
        notification=ticked,
        hub=tick_hub,
        scheduler=tick_scheduler,
        lifespan=timedelta(seconds=10),
        tick_interval=timedelta(seconds=1),
    )
    tick_changes: list[str] = []
    ticking.property_changed.subscribe(on_next=tick_changes.append)

    tick_scheduler.advance_by(1)
    assert tick_changes == ["remaining_time", "opacity"], (
        "the first tick raises remaining_time, then opacity"
    )
    tick_changes.clear()
    tick_scheduler.advance_by(1)
    assert tick_changes == ["remaining_time", "opacity"], "the second tick raises the same pair"
    tick_changes.clear()

    tick_hub.resolve(ticked, NotificationReaction.APPROVE)
    assert tick_changes == ["is_resolved", "remaining_time", "opacity"], (
        "resolution raises the three names in order"
    )
    tick_changes.clear()
    tick_scheduler.advance_by(1)
    assert tick_changes == [], "a resolved VM raises no tick change"
    ticking.dispose()
    tick_hub.dispose()

    plain_hub = NotificationHub()
    plain_scheduler = TestScheduler()
    plain = Notification(NotificationType.NOTIFICATION, "no tick")
    plain_hub.post(plain)
    unticked = NotificationVM(
        notification=plain,
        hub=plain_hub,
        scheduler=plain_scheduler,
        lifespan=timedelta(seconds=10),
    )
    plain_changes: list[str] = []
    unticked.property_changed.subscribe(on_next=plain_changes.append)

    plain_scheduler.advance_by(3)
    assert plain_changes == [], "the default zero tick interval raises no tick change"
    unticked.dismiss_command.execute()
    assert plain_changes == ["is_resolved", "remaining_time", "opacity"], (
        "the first resolution raises the same three"
    )
    unticked.dispose()
    plain_hub.dispose()

    late_hub = NotificationHub()
    late_scheduler = TestScheduler()
    early = Notification(NotificationType.NOTIFICATION, "late")
    late_hub.post(early)
    late_hub.resolve(early, NotificationReaction.APPROVE)
    late = NotificationVM(
        notification=early,
        hub=late_hub,
        scheduler=late_scheduler,
        lifespan=timedelta(seconds=10),
    )
    assert late.is_resolved is False, (
        "a VM built after the hub resolved the notification reports is_resolved False"
    )
    late_scheduler.advance_by(10)
    assert late.is_resolved is True, "the VM resolves at lifespan expiry"
    late.dispose()
    late_hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-026 — A no-expiry NotificationVM never auto-dismisses and keeps full opacity
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-026")
async def test_NOTIF_026_no_expiry_vm_stays_pending_at_full_opacity() -> None:
    """A without_expiry VM outlives its lifespan and reads Lifespan and 1.0 until resolved."""
    hub = NotificationHub()
    scheduler = TestScheduler()
    notification = Notification(NotificationType.NOTIFICATION, "sticky")
    posted = hub.post(notification)
    sticky = NotificationVM.without_expiry(notification, hub, scheduler)

    scheduler.advance_by(120)
    snapshots: list[list[Notification]] = []
    subscription = hub.pending.subscribe(snapshots.append)
    assert snapshots[-1] == [notification], "the notification is still pending after 120 s"
    subscription.dispose()
    assert not sticky.is_resolved
    assert sticky.remaining_time == timedelta(seconds=60)
    assert sticky.opacity == pytest.approx(1.0)

    sticky.dismiss_command.execute()
    assert await posted == NotificationReaction.APPROVE
    assert sticky.is_resolved
    assert sticky.remaining_time == timedelta(seconds=60)
    assert sticky.opacity == pytest.approx(1.0)
    sticky.dispose()

    disposed_scheduler = TestScheduler()
    disposed = NotificationVM.without_expiry(
        Notification(NotificationType.NOTIFICATION, "disposed"), hub, disposed_scheduler
    )
    disposed.dispose()
    disposed_scheduler.advance_by(120)
    assert disposed.remaining_time == timedelta(seconds=60)
    assert disposed.opacity == pytest.approx(1.0)
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-027 — A post from synchronous code needs no event loop or async runtime
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-027")
def test_NOTIF_027_post_from_synchronous_code_needs_no_event_loop() -> None:
    """A plain ``def`` test runs with no event loop; both hubs post without raising."""
    with pytest.raises(RuntimeError):
        asyncio.get_running_loop()
    hub = NotificationHub()
    last: list[Notification] = []

    def _on_next(snapshot: list[Notification]) -> None:
        last.clear()
        last.extend(snapshot)

    hub.pending.subscribe(on_next=_on_next)
    n = Notification(NotificationType.NOTIFICATION, "info")

    hub.post(n)

    assert n in last, "the notification is pending when post returns"
    null_result = NullNotificationHub().post(n)
    assert null_result.done()
    assert null_result.result() is NotificationReaction.APPROVE
    hub.dispose()


# ---------------------------------------------------------------------------
# NOTIF-028 — A duplicate Post of a pending notification joins the first waiter
# ---------------------------------------------------------------------------


@pytest.mark.conformance("NOTIF-028")
async def test_NOTIF_028_duplicate_post_joins_the_first_waiter() -> None:
    hub = NotificationHub()
    snapshots: list[list[Notification]] = []
    hub.pending.subscribe(on_next=lambda snapshot: snapshots.append(list(snapshot)))
    n = Notification(NotificationType.CONFIRMATION, "same")

    first = hub.post(n)
    second = hub.post(n)

    assert snapshots == [[], [n]], "the second post adds no entry and emits no value"

    hub.resolve(n, NotificationReaction.REJECT)

    assert await first == NotificationReaction.REJECT
    assert await second == NotificationReaction.REJECT
    assert snapshots == [[], [n], []]
