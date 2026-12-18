"""A post from synchronous code needs no running event loop (ADR-0406, spec/16 §2.1).

Every test here is a plain ``def``, so it runs with no event loop. The
conformance check is NOTIF-027 in tests/conformance/test_notifications.py.
"""

from __future__ import annotations

import asyncio
import threading

from tests.liveness import HANG_GUARD, future_result, join_thread
from vmx.notifications import (
    NULL_NOTIFICATION_HUB,
    Notification,
    NotificationFuture,
    NotificationHub,
    NotificationReaction,
    NotificationType,
)


def _no_running_loop() -> bool:
    try:
        asyncio.get_running_loop()
    except RuntimeError:
        return True
    return False


def test_sync_post_enqueues_and_resolves() -> None:
    assert _no_running_loop()
    hub = NotificationHub()
    snapshots: list[list[Notification]] = []
    hub.pending.subscribe(on_next=snapshots.append)
    n = Notification(NotificationType.NOTIFICATION, "info")

    future = hub.post(n)

    assert isinstance(future, NotificationFuture)
    assert snapshots[-1] == [n]
    assert not future.done()
    hub.resolve(n, NotificationReaction.APPROVE)
    assert future_result(future) is NotificationReaction.APPROVE
    assert snapshots[-1] == []


def test_null_hub_sync_post_is_already_approved() -> None:
    assert _no_running_loop()
    n = Notification(NotificationType.CONFIRMATION, "x")

    future = NULL_NOTIFICATION_HUB.post(n)

    assert isinstance(future, NotificationFuture)
    assert future.done()
    assert future.result() is NotificationReaction.APPROVE


def test_dispose_completes_sync_post_with_pending() -> None:
    assert _no_running_loop()
    hub = NotificationHub()
    future = hub.post(Notification(NotificationType.NOTIFICATION, "info"))

    hub.dispose()

    assert future.done()
    assert future.result() is NotificationReaction.PENDING
    late = hub.post(Notification(NotificationType.NOTIFICATION, "late"))
    assert late.result() is NotificationReaction.PENDING


def test_sync_post_can_be_awaited_later() -> None:
    assert _no_running_loop()
    hub = NotificationHub()
    n = Notification(NotificationType.CONFIRMATION, "ok?")
    future = hub.post(n)

    async def _resolve_on_another_thread_and_await() -> NotificationReaction:
        resolver = threading.Thread(target=hub.resolve, args=(n, NotificationReaction.APPROVE))
        resolver.start()
        try:
            return await asyncio.wait_for(future, HANG_GUARD)
        finally:
            join_thread(resolver)

    assert asyncio.run(_resolve_on_another_thread_and_await()) is NotificationReaction.APPROVE


def test_cancelled_future_ignores_resolve() -> None:
    assert _no_running_loop()
    hub = NotificationHub()
    n = Notification(NotificationType.NOTIFICATION, "info")
    future = hub.post(n)

    assert future.cancel()
    hub.resolve(n, NotificationReaction.APPROVE)

    assert future.cancelled()
