"""NotificationVM — render-side ViewModel for a Notification.

See spec/16-notifications.md §NotificationVM and ADR-0031.
"""

from __future__ import annotations

import logging
import threading
from collections.abc import Callable
from datetime import timedelta
from functools import partial
from typing import ClassVar

import reactivex as rx
from reactivex import operators as ops
from reactivex.abc import DisposableBase, SchedulerBase
from reactivex.internal.exceptions import DisposedException
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._disposal_scope import _DisposalScope
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import mark_library_command
from vmx._reactive.graph import ReactiveNode
from vmx._subscriber_failures import log_stream_fed_failure
from vmx.commands.relay_command import RelayCommand
from vmx.notifications.notification import Notification
from vmx.notifications.notification_hub import INotificationHub
from vmx.notifications.notification_reaction import NotificationReaction

_logger = logging.getLogger(__name__)

_DEFAULT_LIFESPAN = timedelta(seconds=60)


class NotificationVM(_DisposalScope):
    """Render-side ViewModel for a :class:`Notification`.

    Exposes UI-bindable state:

    - :attr:`notification` — the consumed datum
    - :attr:`lifespan` — configured lifespan (default 60 s)
    - :attr:`remaining_time` — decays toward ``timedelta(0)`` via *scheduler*
      and keeps its value from the first resolution or disposal (ADR-0197)
    - :attr:`opacity` — derived ``remaining_time / lifespan`` in range [0.0, 1.0]
    - :attr:`is_resolved` — ``True`` once resolved
    - :attr:`dismiss_command` — resolves with Approve and cancels the timer;
      reports ``can_execute() == False`` from the start of :meth:`dispose`
    - :attr:`property_changed` — INPC-style change-notification stream (spec/16-notifications.md §6)

    Auto-dismiss: when ``remaining_time`` reaches zero the VM resolves the
    notification with :attr:`NotificationReaction.APPROVE`.  Use
    :class:`ConfirmationVM` if you want explicit user action instead, or
    :meth:`without_expiry` for a notification that stays until it is resolved.

    Change-notification (spec/16-notifications.md §6): :attr:`property_changed` emits property
    names so a binding view can repaint.  ``is_resolved`` always emits on
    resolution; when *tick_interval* is supplied, ``remaining_time``/``opacity``
    emit periodically while the notification fades.  Without a tick interval the
    two time-varying properties stay poll-only (no recurring scheduler work),
    preserving the prior behaviour.

    Thread safety: the resolution is claimed once under a lock, so the lifespan
    timer and a dismiss on another thread resolve the notification once (ADR-0262).

    Parameters
    ----------
    notification:
        The notification to render.
    hub:
        Hub used to resolve the notification.
    scheduler:
        Scheduler for time advancement.  Pass a :class:`~reactivex.testing.TestScheduler`
        in tests for deterministic virtual-time control.
    lifespan:
        Optional override for the default 60-second lifespan.
    tick_interval:
        Optional cadence at which ``remaining_time``/``opacity`` raise
        :attr:`property_changed` while the notification fades (spec/16-notifications.md §6).  When
        ``None`` (default) the two properties are poll-only.
    """

    # remaining_time and is_resolved are native nodes of registered reactive
    # state, and opacity reads the first (R15.1). Each announced change commits
    # them with ``_lock`` released and before the hub or a subscriber runs
    # (R15.2); the clock alone commits nothing.

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    # False only for the VM that :meth:`without_expiry` builds: it arms no lifespan timer.
    _expires: ClassVar[bool] = True

    def __init__(
        self,
        notification: Notification,
        hub: INotificationHub,
        scheduler: SchedulerBase,
        lifespan: timedelta | None = None,
        tick_interval: timedelta | None = None,
    ) -> None:
        self._notification = notification
        self._hub = hub
        self._scheduler = scheduler
        self._lifespan: timedelta = lifespan if lifespan is not None else _DEFAULT_LIFESPAN
        self._tick_interval: timedelta = (
            tick_interval if tick_interval is not None else timedelta(0)
        )
        self._emits_decay_ticks: bool = (
            self._expires and self._tick_interval > timedelta(0) and self._lifespan > timedelta(0)
        )
        self._start = scheduler.now
        # Guards the resolution claim, the expiry flag and disposal. The lock is never
        # held while the hub or a subscriber runs (ADR-0262).
        self._lock = threading.Lock()
        self._is_resolved = False
        # Render state kept from the first resolution or disposal (ADR-0197).
        self._kept_remaining: timedelta | None = None
        # Set when the lifespan timer fires; the remaining time is then zero.
        self._expired = False

        # INPC-style change-notification stream (VMX-079/135).
        self._property_changed_subject: Subject[str] = Subject()
        self._tick_sub: DisposableBase | None = None
        self._timer_sub: DisposableBase | None = None
        # From the start of dispose(), every owned command reports False
        # (spec/16 §6.2, ADR-0196). The predicate reads _disposed lazily.
        self._dismiss_command = mark_library_command(
            RelayCommand.builder().task(self._dismiss).predicate(self._is_live).build()
        )
        self._pending_sub: DisposableBase | None = None
        self._disposed = False

        # Subscribe to hub Pending: detect external resolution.
        # SkipWhile: skip while the notification is NOT yet seen in the list.
        #   (With BehaviorSubject this is a no-op when notification was already posted.)
        # Skip(1): drop the first emission where notification IS present.
        # Filter/Take(1): fire once on the first emission where it has disappeared.
        _notif = notification  # capture for lambda closures

        def _is_not_present(lst: object) -> bool:
            return _notif not in lst  # type: ignore[operator]

        def _is_not_yet_present(lst: object) -> bool:
            return _notif not in lst  # type: ignore[operator]

        self._pending_sub = hub.pending.pipe(
            ops.skip_while(_is_not_yet_present),
            ops.skip(1),
            ops.filter(_is_not_present),
            ops.take(1),
        ).subscribe(on_next=lambda _: self.__resolved_by_hub())

        if self._expires:
            timer = scheduler.schedule_relative(
                self._lifespan, lambda sched, _state: self._expire()
            )
            self._hold_timer(timer)

        # VMX-135: when a tick cadence is requested, periodically raise
        # property_changed for the decaying state so a bound view repaints the
        # fade. The recurring action self-terminates once the notification
        # resolves, is disposed, or the decay completes (remaining_time hits 0).
        if self._emits_decay_ticks:
            self._schedule_decay_tick()

    @staticmethod
    def without_expiry(
        notification: Notification,
        hub: INotificationHub,
        scheduler: SchedulerBase,
    ) -> NotificationVM:
        """Build a VM that never auto-dismisses and keeps full opacity (NOTIF-026).

        The VM arms no lifespan timer and no decay tick. Its :attr:`lifespan` is the
        60 s default, :attr:`remaining_time` equals it and :attr:`opacity` is 1.0 at
        every read, also after resolution or disposal. The notification stays pending
        until :attr:`dismiss_command` or the hub resolves it.

        Parameters
        ----------
        notification:
            The notification to render.
        hub:
            Hub used to resolve the notification.
        scheduler:
            Scheduler for time advancement; a :class:`~reactivex.testing.TestScheduler`
            lets a test advance the clock past the default lifespan.
        """
        return _NoExpiryNotificationVM(notification, hub, scheduler)

    # ── Public properties ─────────────────────────────────────────────────────

    @property
    def property_changed(self) -> rx.Observable[str]:
        """INPC-style change-notification stream (spec/16-notifications.md §6).

        Emits the name of each property whose value changed (``is_resolved``,
        and — when a tick interval is configured — ``remaining_time``/``opacity``
        as the notification fades).
        """
        return completes_after_dispose(self._property_changed_subject)

    @property
    def notification(self) -> Notification:
        """The notification datum consumed by this VM."""
        return self._notification

    @property
    def lifespan(self) -> timedelta:
        """Configured lifespan (default 60 s)."""
        return self._lifespan

    @property
    def remaining_time(self) -> timedelta:
        """Time remaining until auto-dismiss. Decays to ``timedelta(0)``.

        Keeps its value from the first resolution or disposal (ADR-0197,
        NOTIF-019), so a bound view and a poll read the same value.
        """
        if _native.active:
            _native.track_object(self, "remaining_time")
        with self._lock:
            if self._kept_remaining is not None:
                return self._kept_remaining
            return self._compute_remaining()

    @property
    def opacity(self) -> float:
        """Linear decay from 1.0 to 0.0 over ``lifespan``.

        Derived as ``remaining_time / lifespan``. Range [0.0, 1.0].
        """
        lifespan_s = self._lifespan.total_seconds()
        if lifespan_s <= 0.0:
            return 0.0
        ratio = self.remaining_time.total_seconds() / lifespan_s
        return min(1.0, max(0.0, ratio))

    @property
    def is_resolved(self) -> bool:
        """True once the notification has been resolved (manually or by timer)."""
        if _native.active:
            _native.track_object(self, "is_resolved")
        return self._is_resolved

    @property
    def dismiss_command(self) -> RelayCommand:
        """Command that resolves with Approve and cancels the lifespan timer."""
        return self._dismiss_command

    # ── Public methods ────────────────────────────────────────────────────────

    def notify_external_resolve(self) -> None:
        """Notify the VM that the hub has resolved the notification externally.

        Sets :attr:`is_resolved` and cancels the timer.
        """
        if _native.active:
            _native.mutate("notify_external_resolve()", self._notify_external_resolve)
            return
        self._notify_external_resolve()

    def __resolved_by_hub(self) -> None:
        # The hub causes this, so a failure of the drain does not reach it.
        if _native.active:
            _native.mutate(None, self._notify_external_resolve, stream_fed=True)
            return
        self._notify_external_resolve()

    def dispose(self) -> None:
        """Cancel the timer, pending subscription, and command (idempotent).

        Every teardown step runs even when one raises; the first failure is
        re-raised afterwards (the shared ``_run_disposal_steps`` convention).
        """
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def __dispose(self) -> None:
        with self._lock:
            if self._disposed:
                return
            self._disposed = True
            self._keep_render_state()
            steps = self._teardown_steps()
        if _native.active:
            _native.release_object(self)
        _run_disposal_steps(*steps)

    def _teardown_steps(self) -> list[Callable[[], None]]:
        """Detach the owned subscriptions and list every teardown step in order.

        Call with ``_lock`` held; the caller runs the returned steps after releasing it.
        """
        detached = (self._timer_sub, self._tick_sub, self._pending_sub)
        self._timer_sub = self._tick_sub = self._pending_sub = None
        return [
            *(subscription.dispose for subscription in detached if subscription is not None),
            self._dismiss_command.dispose,
            self._property_changed_subject.on_completed,
            self._property_changed_subject.dispose,
        ]

    # ── Internal ──────────────────────────────────────────────────────────────

    def _compute_remaining(self) -> timedelta:
        """Remaining lifespan by the scheduler clock, within [0, lifespan].

        Returns zero once the timer has fired, because a real timer can fire
        before the clock reaches expiry (ADR-0197). A clock that reads before the
        start instant counts as the start instant, so the result never exceeds the
        lifespan (ADR-0262). A VM that does not expire keeps the whole lifespan
        (NOTIF-026). Call with ``_lock`` held.
        """
        if not self._expires:
            return self._lifespan
        if self._expired:
            return timedelta(0)
        elapsed = max(self._scheduler.now - self._start, timedelta(0))
        remaining = self._lifespan - elapsed
        return remaining if remaining > timedelta(0) else timedelta(0)

    def _keep_render_state(self) -> None:
        """Keep ``remaining_time`` from the first resolution or disposal (ADR-0197).

        Call with ``_lock`` held.
        """
        if self._kept_remaining is None:
            self._kept_remaining = self._compute_remaining()

    def _is_live(self) -> bool:
        """Owned-command predicate: False from the start of :meth:`dispose`."""
        return not self._disposed

    def _is_terminal(self) -> bool:
        """True once the VM is resolved or disposed. Call with ``_lock`` held."""
        return self._disposed or self._is_resolved

    def _try_claim_resolution(self) -> bool:
        """Claim the unresolved, undisposed terminal state, once (ADR-0262).

        Returns False when the VM is already resolved or disposed. The lock covers
        only the claim: the lifespan timer and the decay tick are disposed after it
        is released, and the hub and the change subscribers run outside it.
        """
        with self._lock:
            if self._is_terminal():
                return False
            self._is_resolved = True
            self._keep_render_state()
            detached = [sub for sub in (self._timer_sub, self._tick_sub) if sub is not None]
            self._timer_sub = None
            self._tick_sub = None
        if _native.active:
            _native.commit_object(self, "is_resolved", "remaining_time")
        for sub in detached:
            sub.dispose()
        return True

    def _hold_timer(self, timer: DisposableBase) -> None:
        """Keep the lifespan timer unless the VM is already terminal (ADR-0197)."""
        with self._lock:
            if not self._is_terminal():
                self._timer_sub = timer
                return
        timer.dispose()

    def _hold_tick(self, tick: DisposableBase) -> None:
        """Keep the decay tick unless the VM is already terminal."""
        with self._lock:
            if not self._is_terminal():
                self._tick_sub = tick
                return
        tick.dispose()

    def _schedule_decay_tick(self) -> None:
        """Schedule the next periodic decay tick (spec/16-notifications.md §6)."""
        tick = self._scheduler.schedule_relative(
            self._tick_interval, lambda sched, _state: self.__decay()
        )
        self._hold_tick(tick)

    def __decay(self) -> None:
        # The timer causes this, so a failure of the drain does not reach it.
        if _native.active:
            _native.mutate(None, self._decay_tick, stream_fed=True)
            return
        self._decay_tick()

    def _decay_tick(self) -> None:
        """Raise property_changed for the decaying state and reschedule.

        Self-terminates once the notification resolves, is disposed, or the
        decay completes (``remaining_time`` hits zero). Each change has its own
        boundary, so a failing handler does not stop the reschedule (ADR-0257).
        """
        if self._disposed or self._is_resolved:
            return
        if _native.active:
            _native.commit_object(self, "remaining_time")
        self._raise_contained("remaining_time")
        self._raise_contained("opacity")
        if self.remaining_time > timedelta(0):
            self._schedule_decay_tick()

    def _raise_contained(self, property_name: str) -> None:
        """Raise one decay change; a handler failure is logged, never raised (ADR-0257)."""
        try:
            self._raise_property_changed(property_name)
        except Exception:
            log_stream_fed_failure(
                _logger,
                "NotificationVM.decay_tick",
                "NotificationVM decay tick raised for %s; the failure is logged per spec/16 §6",
                property_name,
            )

    def _raise_property_changed(self, property_name: str) -> None:
        """Emit *property_name* on the change-notification stream (spec/16-notifications.md §6).

        A dispose on another thread can dispose the subject after the check below;
        the change is then dropped, not raised (ADR-0262).
        """
        if self._disposed:
            return
        try:
            self._property_changed_subject.on_next(property_name)
        except DisposedException:
            if not self._disposed:
                raise

    def _raise_resolved_changes(self) -> None:
        """Raise property_changed for the resolved + decay state (spec/16-notifications.md §6)."""
        self._raise_property_changed("is_resolved")
        self._raise_property_changed("remaining_time")
        self._raise_property_changed("opacity")

    def _expire(self) -> None:
        """Mark the lifespan as spent, then run the :meth:`_on_expire` hook.

        The containment of ADR-0257 covers the default auto-dismiss only. A
        failure raised by an override of :meth:`_on_expire` is not contained and
        reaches the scheduler.
        """
        with self._lock:
            self._expired = True
        self._on_expire()

    def _on_expire(self) -> None:
        """Called when the lifespan timer fires.

        Default: auto-dismiss with Approve. The default auto-dismiss is contained
        (ADR-0257): a failure is logged, never raised into the scheduler.
        ``ConfirmationVM`` overrides to suppress auto-dismiss. An override is not
        contained: a failure it raises reaches the scheduler.
        """
        try:
            self._dismiss()
        except Exception:
            log_stream_fed_failure(
                _logger,
                "NotificationVM.auto_dismiss",
                "NotificationVM auto-dismiss raised; the failure is logged per spec/16 §6",
            )

    def _dismiss(self) -> None:
        """Resolve with Approve and cancel the timer. Idempotent; inert once disposed."""
        if _native.active:
            _native.mutate(None, partial(self.__resolve, NotificationReaction.APPROVE))
            return
        self.__resolve(NotificationReaction.APPROVE)

    def __resolve(self, reaction: NotificationReaction) -> None:
        if not self._try_claim_resolution():
            return
        # The changes are raised even when the hub resolve raises (ADR-0257). A
        # DismissCommand caller still gets that failure; the timer path logs it.
        try:
            self._hub.resolve(self._notification, reaction)
        finally:
            self._raise_resolved_changes()

    def _resolve_with(self, reaction: NotificationReaction) -> None:
        """Resolve with the given reaction and cancel the timer.

        Idempotent; inert once disposed (DISP-004), like the C# and TypeScript
        resolution paths (#730).
        """
        if _native.active:
            _native.mutate(None, partial(self.__resolve, reaction))
            return
        self.__resolve(reaction)

    def _notify_external_resolve(self) -> None:
        """Handle external hub resolution: set is_resolved + cancel timer."""
        if not self._try_claim_resolution():
            return
        self._raise_resolved_changes()


class _NoExpiryNotificationVM(NotificationVM):
    """The VM built by :meth:`NotificationVM.without_expiry`; not part of the public API."""

    _expires: ClassVar[bool] = False
