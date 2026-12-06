"""NotificationHub — async notification/confirmation hub.

See spec/16-notifications.md and ADR-0013.
"""

from __future__ import annotations

import asyncio
import threading
from collections import deque
from dataclasses import dataclass, field
from typing import Protocol, cast, runtime_checkable

import reactivex as rx
from reactivex import Observable
from reactivex.abc import DisposableBase, ObserverBase, SchedulerBase
from reactivex.disposable import Disposable
from reactivex.internal.exceptions import DisposedException

from vmx._subscriber_failures import FanOutBehaviorSubject
from vmx._wait_for_graph import WAITS
from vmx.notifications.notification import Notification
from vmx.notifications.notification_reaction import NotificationReaction


@dataclass
class _PendingEmission:
    snapshot: list[Notification] | None = None
    complete: bool = False
    completed: threading.Event = field(default_factory=threading.Event)
    error: BaseException | None = None
    waited: bool = False


_delivery_context = threading.local()


def _delivery_depth() -> int:
    return cast(int, getattr(_delivery_context, "depth", 0))


def _complete_waiter(
    future: asyncio.Future[NotificationReaction], reaction: NotificationReaction
) -> None:
    """Complete ``future`` on its owning loop; ``set_result`` is not thread-safe."""
    if future.done():
        return
    try:
        future.get_loop().call_soon_threadsafe(_complete_future_if_pending, future, reaction)
    except RuntimeError:
        # The waiter's loop is already closed (typical shutdown ordering); the
        # C# parity model (TrySetResult) never throws here either.
        pass


def _complete_future_if_pending(
    future: asyncio.Future[NotificationReaction],
    reaction: NotificationReaction,
) -> None:
    """Set ``future.set_result(reaction)`` iff the future is not already done.

    Routed via ``loop.call_soon_threadsafe`` from :meth:`NotificationHub.resolve`
    so the actual ``set_result`` call always runs on the future's owning event
    loop thread (``asyncio.Future`` is not thread-safe).
    """
    if not future.done():
        future.set_result(reaction)


@runtime_checkable
class INotificationHub(Protocol):
    """Public contract for a notification hub."""

    @property
    def pending(self) -> Observable[list[Notification]]: ...

    def post(self, notification: Notification) -> asyncio.Future[NotificationReaction]:
        """Posts a notification; returns a future that completes on resolve."""
        ...

    def resolve(self, notification: Notification, reaction: NotificationReaction) -> None:
        """Resolves a pending notification (no-op if not in pending list)."""
        ...


class NotificationHub:
    """Default INotificationHub implementation backed by asyncio.Future.

    Thread-safety: :meth:`post` must be called from within a running asyncio
    event loop (the returned future is bound to that loop). :meth:`resolve`
    may be called from any thread; the future's ``set_result`` is scheduled
    on the owning loop via ``call_soon_threadsafe``.
    """

    def __init__(self) -> None:
        self._lock = threading.Condition(threading.RLock())
        self._pending: list[Notification] = []
        self._waiters: dict[Notification, asyncio.Future[NotificationReaction]] = {}
        self._pending_subject: FanOutBehaviorSubject[list[Notification]] = FanOutBehaviorSubject([])
        self._disposed = False
        self._emissions: deque[_PendingEmission] = deque()
        self._emitter_thread: int | None = None

    @property
    def pending(self) -> Observable[list[Notification]]:
        # Sealed behind ``rx.create`` so subscribers can only subscribe —
        # never ``on_next``/``dispose`` the internal BehaviorSubject (VMX-013).
        # Replay of the current pending snapshot is preserved.
        return rx.create(self._subscribe_pending)

    def _subscribe_pending(
        self,
        observer: ObserverBase[list[Notification]],
        scheduler: SchedulerBase | None = None,
    ) -> DisposableBase:
        # A subscription made after dispose receives completion only: no
        # snapshot, no error, no raise (ADR-0197, NOTIF-020). The observer
        # runs outside the hub lock.
        with self._lock:
            disposed = self._disposed
        if not disposed:
            try:
                return self._pending_subject.subscribe(observer, scheduler=scheduler)
            except DisposedException:
                # Only a subject disposed after the check above is absorbed.
                if not self._pending_subject.is_disposed:
                    raise
        observer.on_completed()
        return Disposable()

    def post(self, notification: Notification) -> asyncio.Future[NotificationReaction]:
        """Post a notification and return a future that resolves on Resolve.

        MUST be called from within a running asyncio event loop; raises
        :class:`RuntimeError` otherwise. The returned future is created on
        the running loop and is intended to be awaited from async code.
        """
        loop = asyncio.get_running_loop()
        future: asyncio.Future[NotificationReaction] = loop.create_future()
        with self._lock:
            # Post after dispose resolves PENDING and does not enqueue,
            # matching dispose()'s shutdown semantics (NOTIF-017).
            if self._disposed:
                future.set_result(NotificationReaction.PENDING)
                return future
            # Re-posting the same still-pending notification returns the existing
            # awaitable rather than orphaning the first waiter (spec/16 §
            # double-post SHOULD, ADR-0020 §2.3; mirrors the C# hub).
            existing = self._waiters.get(notification)
            if existing is not None:
                return existing
            self._pending.append(notification)
            self._waiters[notification] = future
            emission, should_emit, should_wait = self._queue_emission_locked(
                _PendingEmission(snapshot=list(self._pending))
            )
        self._publish_emission(emission, should_emit, should_wait)
        return future

    def resolve(self, notification: Notification, reaction: NotificationReaction) -> None:
        with self._lock:
            future = self._waiters.pop(notification, None)
            if future is None:
                return
            self._pending.remove(notification)
            emission, should_emit, should_wait = self._queue_emission_locked(
                _PendingEmission(snapshot=list(self._pending))
            )
        # The waiter completes even when a pending subscriber raises: it has
        # already left _waiters, so nothing else could ever complete it.
        try:
            self._publish_emission(emission, should_emit, should_wait)
        finally:
            _complete_waiter(future, reaction)

    def dispose(self) -> None:
        """Resolve in-flight waiters with ``PENDING`` and complete ``pending``.

        Dispose sends no final snapshot (ADR-0197). Snapshots queued before it
        are still delivered, then one completion.

        Idempotent (NOTIF-017). Mirrors the C# hub's shutdown semantics:
        subsequent :meth:`post` calls resolve immediately with ``PENDING``
        without enqueueing, and subsequent :meth:`resolve` calls are no-ops.
        """
        with self._lock:
            if self._disposed:
                return
            self._disposed = True
            waiters = list(self._waiters.values())
            self._waiters.clear()
            self._pending.clear()
            emission, should_emit, should_wait = self._queue_emission_locked(
                _PendingEmission(complete=True)
            )
        try:
            self._publish_emission(emission, should_emit, should_wait)
        finally:
            for future in waiters:
                _complete_waiter(future, NotificationReaction.PENDING)

    def _queue_emission_locked(
        self, emission: _PendingEmission
    ) -> tuple[_PendingEmission, bool, bool]:
        caller = threading.get_ident()
        self._emissions.append(emission)
        if self._emitter_thread is None:
            self._emitter_thread = caller
            return emission, True, False
        should_wait = self._emitter_thread != caller and _delivery_depth() == 0
        # The wait joins the wait-for graph under the hub lock, before the drainer can
        # read ``waited`` (ADR-0280). A refused call does not wait: the drainer delivers
        # its snapshot in order and raises any failure from its own call.
        if should_wait and not WAITS.try_begin_owner_wait(emission, self._emitter_thread, caller):
            should_wait = False
        emission.waited = should_wait
        return emission, False, should_wait

    def _publish_emission(
        self, emission: _PendingEmission, should_emit: bool, should_wait: bool
    ) -> None:
        if should_emit:
            self._drain_emissions()
        elif should_wait:
            try:
                emission.completed.wait()
            finally:
                WAITS.end_wait(threading.get_ident())
        else:
            # Nested or refused: the drainer delivers this snapshot later, and this
            # call reports no failure from it (ADR-0280).
            return
        if emission.error is not None:
            raise emission.error

    def _drain_emissions(self) -> None:
        drainer_error: BaseException | None = None
        while True:
            with self._lock:
                if not self._emissions:
                    self._emitter_thread = None
                    self._lock.notify_all()
                    break
                emission = self._emissions.popleft()
            depth = _delivery_depth()
            _delivery_context.depth = depth + 1
            try:
                if emission.complete:
                    try:
                        self._pending_subject.on_completed()
                    finally:
                        self._pending_subject.dispose()
                else:
                    assert emission.snapshot is not None
                    self._pending_subject.on_next(emission.snapshot)
            except BaseException as error:
                # The failure belongs to this emission. The queue keeps going, so
                # later snapshots still reach every subscriber (ADR-0274).
                emission.error = error
                if not emission.waited and drainer_error is None:
                    drainer_error = error
            finally:
                _delivery_context.depth = depth
                WAITS.release_waiters(emission, ())
                emission.completed.set()
        if drainer_error is not None:
            raise drainer_error
