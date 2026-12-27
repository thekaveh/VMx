"""RelayCommand and RelayCommandOf — concrete Command Protocol implementations.

Spec: spec/04-commands.md

Naming
------
The parameterised command is ``RelayCommandOf`` (parity with the C#
``RelayCommand<T>`` / TypeScript ``RelayCommandOf`` surface). The legacy v1.0.0
``RelayCommandOfT`` / ``RelayCommandOfTBuilder`` identity aliases were removed in
vmx v3.0.0 (ADR-0052; deferral originally recorded in ADR-0009).

Behavior contract:
- Predicate null → can_execute returns True unconditionally.
- Task null → execute is a no-op (no exception raised).
- Execute is GATED on can_execute: if can_execute() returns False, execute returns
  immediately without invoking the task (matches fixture row "predicate-false").
- Predicate that raises → treated as False (exception does NOT propagate).
- Task that raises → exception propagates to the caller of execute.
- Trigger emissions fire can_execute_changed.
- raise_can_execute_changed emits one imperative re-evaluation notification.
- Disposed commands are inert: can_execute returns False and execute is a no-op.
- Builder is IMMUTABLE (BLD-001): every setter returns a NEW builder instance.
- Triggers are additive: multiple .triggers(obs) calls combine into the trigger set.
- A reason function that returns non-null makes can_execute False. blocked_reason returns
  its text, or None when disposed, when the function returns None, or when it raises
  (spec/04 §5.1, ADR-0330).
"""

from __future__ import annotations

import dataclasses
import logging
from collections.abc import Callable
from functools import partial
from typing import ClassVar, Generic, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import command_tracking as _tracked
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import CommandTracking
from vmx._reactive.graph import in_frame, untracked
from vmx._subscriber_failures import FanOutSubject, log_stream_fed_failure

T = TypeVar("T")

_logger = logging.getLogger(__name__)


def _log_trigger_failure(logger: logging.Logger, channel: str) -> None:
    """Log a handler failure on a trigger emission (ADR-0191).

    The relay commands and ``AsyncRelayCommand`` share this text. Each caller
    passes its own logger and ``vmx_channel``, so the log records do not change.
    """
    log_stream_fed_failure(
        logger,
        channel,
        "can_execute_changed handler raised on a trigger emission; isolating per ADR-0191",
    )


# ---------------------------------------------------------------------------
# Shared body
# ---------------------------------------------------------------------------


class _RelayCore(Generic[T]):
    """The body that :class:`RelayCommand` and :class:`RelayCommandOf` share.

    Holds the task, the predicate, the ``can_execute_changed`` subject, the
    trigger subscriptions and the disposed flag. Spec: spec/04 §4.3 and §5.
    ADR-0068: a disposed command is inert. ADR-0191: a trigger-fed raise logs
    a handler failure, and an imperative raise re-raises it.

    While tracked predicates are on, the predicate and the reason function run
    in the command's frame, and a raise is a library publication
    (vmx._reactive.command_tracking).
    """

    _label: ClassVar[str] = "RelayCommand"
    #: True for a parameterized command, whose dependency set is a union (R10.2).
    _parameterized: ClassVar[bool] = False

    def __init__(
        self,
        task: Callable[[T], None] | None,
        predicate: Callable[[T], bool] | None,
        triggers: list[rx.Observable[object]],
        blocked_reason: Callable[[T], str | None] | None = None,
    ) -> None:
        self._task = task
        self._predicate = predicate
        self._blocked_reason = blocked_reason
        self._can_execute_changed_subject: Subject[None] = FanOutSubject()
        self._disposed = False
        self.tracking = CommandTracking(self._label, self.raise_, parameterized=self._parameterized)
        self._subscriptions = [t.subscribe(lambda _: self.raise_from_trigger()) for t in triggers]

    @property
    def disposed(self) -> bool:
        return self._disposed

    @property
    def can_execute_changed_subject(self) -> Subject[None]:
        return self._can_execute_changed_subject

    def can_execute(self, parameter: T) -> bool:
        """Return True if the predicate is absent or returns True for *parameter*.

        If the predicate raises, returns False (defensive — exception does not
        propagate). The reason function runs only once the predicate allows the run
        (spec/04 §5.1 rule 2). A non-null reason, or a reason function that raises,
        returns False (rule 4).
        """
        if not _tracked.active:
            return self._check(parameter)
        allowed = not self._disposed
        if allowed and (self._predicate is not None or self._blocked_reason is not None):
            allowed = self.tracking.evaluate(partial(self._check, parameter))
        self.tracking.record()
        return allowed

    def _check(self, parameter: T) -> bool:
        if self._disposed:
            return False
        allowed = True
        if self._predicate is not None:
            try:
                allowed = self._predicate(parameter) and not self._disposed
            except Exception:
                return False
        reason = self._blocked_reason
        if reason is None or not allowed:
            return allowed
        try:
            return reason(parameter) is None and not self._disposed
        except Exception:
            return False

    def blocked_reason(self, parameter: T) -> str | None:
        """Return the reason function's text, or None (spec/04 §5.1 rules 3 and 4).

        None when the command is disposed (the function is not called), when no
        reason function is set, and when the function raises. The function is
        evaluated on each call (rule 5).
        """
        reason = self._blocked_reason
        text: str | None = None
        if not self._disposed and reason is not None:
            try:
                text = reason(parameter)
            except Exception:
                text = None
        if _tracked.active:
            self.tracking.record()
        return text

    def execute(self, parameter: T) -> None:
        """Invoke the task with *parameter* if and only if ``can_execute()`` is True.

        While native tracking of registered reactive state is on, an execution
        is refused inside an evaluation frame and runs untracked in any other
        frame (R5.7). The task's writes settle as they happen (R15.2).
        """
        if _native.active and in_frame():
            _native.call("execute()", partial(self.execute, parameter))
            return
        if not self.can_execute(parameter):
            return
        if self._task is not None:
            self._task(parameter)

    def raise_(self) -> None:
        """Emit one re-evaluation notification. A no-op after :meth:`dispose`."""
        if self._disposed:
            return
        if _tracked.active:
            self.tracking.publish(self._send)
        else:
            self._send()

    def _send(self) -> None:
        self._can_execute_changed_subject.on_next(None)

    def raise_from_trigger(self) -> None:
        """Raise ``can_execute_changed`` for a trigger emission (stream-fed).

        A handler failure is logged and never reaches the trigger's publisher
        (spec/03 §3.6, ADR-0191).
        """
        try:
            self.raise_()
        except Exception:
            _log_trigger_failure(_logger, "RelayCommand.can_execute_changed")

    def dispose(self) -> None:
        """Dispose all trigger subscriptions and complete the subject. Idempotent.

        It is not refused inside an evaluation frame, and it runs untracked (R5.7).
        """
        if self._disposed:
            return
        self._disposed = True
        steps = (
            lambda: self.tracking.release(self._send),
            *(sub.dispose for sub in self._subscriptions),
            self._can_execute_changed_subject.on_completed,
            self._can_execute_changed_subject.dispose,
        )
        untracked(lambda: _run_disposal_steps(*steps))


class _ParameterizedCore(_RelayCore[T]):
    _label: ClassVar[str] = "RelayCommandOf"
    _parameterized: ClassVar[bool] = True


# ---------------------------------------------------------------------------
# RelayCommand (non-parameterized)
# ---------------------------------------------------------------------------


class RelayCommand:
    """Non-parameterized command built via an immutable fluent builder.

    Use ``RelayCommand.builder()`` to start a build.
    """

    def __init__(
        self,
        task: Callable[[], None] | None,
        predicate: Callable[[], bool] | None,
        triggers: list[rx.Observable[object]],
        blocked_reason: Callable[[], str | None] | None = None,
    ) -> None:
        self._core: _RelayCore[object] = _RelayCore(
            None if task is None else (lambda _: task()),
            None if predicate is None else (lambda _: predicate()),
            triggers,
            None if blocked_reason is None else (lambda _: blocked_reason()),
        )
        self._tracking = self._core.tracking

    # ------------------------------------------------------------------
    # Command protocol implementation
    # ------------------------------------------------------------------

    def can_execute(self, parameter: object = None) -> bool:
        """Return True if the predicate is absent or returns True.

        If the predicate raises, returns False (defensive — exception does not
        propagate).
        """
        return self._core.can_execute(parameter)

    def execute(self, parameter: object = None) -> None:
        """Invoke the task if and only if ``can_execute()`` is True.

        If no task was configured, this is a no-op.
        If the task raises, the exception propagates to the caller.
        """
        self._core.execute(parameter)

    def blocked_reason(self, parameter: object = None) -> str | None:
        """Return the reason the command cannot run, or ``None`` (spec/04 §5.1).

        The reason function is evaluated on each call. ``None`` when no reason
        function is set, when it returns ``None`` or raises, and after :meth:`dispose`.
        """
        return self._core.blocked_reason(parameter)

    @property
    def can_execute_changed(self) -> rx.Observable[None]:
        """Observable that emits ``None`` on each trigger emission.

        The backing Subject is sealed behind ``completes_after_dispose`` so callers can
        only subscribe — never ``on_next``/``dispose`` the internal stream.
        """
        return completes_after_dispose(self._core.can_execute_changed_subject)

    def raise_can_execute_changed(self) -> None:
        """Emit one re-evaluation notification without invoking user delegates.

        Repeated calls are additive. Calls after :meth:`dispose` are no-ops.
        """
        self._core.raise_()

    def dispose(self) -> None:
        """Dispose all trigger subscriptions and complete the subject.

        Idempotent: subsequent calls are a no-op rather than raising
        :class:`reactivex.internal.exceptions.DisposedException`.
        """
        self._core.dispose()

    @property
    def _disposed(self) -> bool:
        return self._core.disposed

    @property
    def _can_execute_changed_subject(self) -> Subject[None]:
        return self._core.can_execute_changed_subject

    # ------------------------------------------------------------------
    # Builder entry-point
    # ------------------------------------------------------------------

    @staticmethod
    def builder() -> RelayCommandBuilder:
        """Return a new immutable builder for ``RelayCommand``."""
        return RelayCommandBuilder()


@dataclasses.dataclass(frozen=True)
class RelayCommandBuilder:
    """Immutable fluent builder for :class:`RelayCommand`.

    Each setter returns a NEW builder instance via ``dataclasses.replace``
    (satisfies BLD-001).
    """

    _task: Callable[[], None] | None = dataclasses.field(default=None)
    _predicate: Callable[[], bool] | None = dataclasses.field(default=None)
    _triggers: tuple[rx.Observable[object], ...] = dataclasses.field(default_factory=tuple)
    _blocked_reason: Callable[[], str | None] | None = dataclasses.field(default=None)

    def task(self, callable_: Callable[[], None]) -> RelayCommandBuilder:
        """Set the task to invoke on execute. Returns a new builder."""
        return dataclasses.replace(self, _task=callable_)

    def predicate(self, callable_: Callable[[], bool]) -> RelayCommandBuilder:
        """Set the predicate that gates can_execute. Returns a new builder."""
        return dataclasses.replace(self, _predicate=callable_)

    def blocked_reason(self, callable_: Callable[[], str | None]) -> RelayCommandBuilder:
        """Set the reason function that gates can_execute. Returns a new builder."""
        return dataclasses.replace(self, _blocked_reason=callable_)

    def triggers(self, observable: rx.Observable[object]) -> RelayCommandBuilder:
        """Add a trigger observable (additive). Returns a new builder."""
        return dataclasses.replace(self, _triggers=(*self._triggers, observable))

    def build(self) -> RelayCommand:
        """Build and return the :class:`RelayCommand`.

        Succeeds even with no task, predicate, or triggers.
        """
        return RelayCommand(
            self._task,
            self._predicate,
            list(self._triggers),
            blocked_reason=self._blocked_reason,
        )


# ---------------------------------------------------------------------------
# RelayCommandOf (parameterized)
# ---------------------------------------------------------------------------


class RelayCommandOf(Generic[T]):
    """Parameterized command built via an immutable fluent builder.

    Use ``RelayCommandOf.builder()`` to start a build.
    """

    def __init__(
        self,
        task: Callable[[T], None] | None,
        predicate: Callable[[T], bool] | None,
        triggers: list[rx.Observable[object]],
        blocked_reason: Callable[[T], str | None] | None = None,
    ) -> None:
        self._core: _RelayCore[T] = _ParameterizedCore(task, predicate, triggers, blocked_reason)
        self._tracking = self._core.tracking

    # ------------------------------------------------------------------
    # Command protocol implementation
    # ------------------------------------------------------------------

    def can_execute(self, parameter: T) -> bool:
        """Return True if the predicate is absent or returns True for *parameter*.

        If the predicate raises, returns False (defensive).
        """
        return self._core.can_execute(parameter)

    def execute(self, parameter: T) -> None:
        """Invoke the task with *parameter* if and only if ``can_execute()`` is True.

        If no task was configured, this is a no-op.
        If the task raises, the exception propagates to the caller.
        """
        self._core.execute(parameter)

    def blocked_reason(self, parameter: T) -> str | None:
        """Return the reason the command cannot run for *parameter*, or ``None``.

        The same *parameter* reaches the reason function as reaches the predicate
        (spec/04 §5.1 rule 7). ``None`` when no reason function is set, when it
        returns ``None`` or raises, and after :meth:`dispose`.
        """
        return self._core.blocked_reason(parameter)

    @property
    def can_execute_changed(self) -> rx.Observable[None]:
        """Observable that emits ``None`` on each trigger emission.

        The backing Subject is sealed behind ``completes_after_dispose`` so callers can
        only subscribe — never ``on_next``/``dispose`` the internal stream.
        """
        return completes_after_dispose(self._core.can_execute_changed_subject)

    def raise_can_execute_changed(self) -> None:
        """Emit one re-evaluation notification without invoking user delegates.

        Repeated calls are additive. Calls after :meth:`dispose` are no-ops.
        """
        self._core.raise_()

    def dispose(self) -> None:
        """Dispose all trigger subscriptions and complete the subject.

        Idempotent: subsequent calls are a no-op rather than raising
        :class:`reactivex.internal.exceptions.DisposedException`.
        """
        self._core.dispose()

    @property
    def _disposed(self) -> bool:
        return self._core.disposed

    @property
    def _can_execute_changed_subject(self) -> Subject[None]:
        return self._core.can_execute_changed_subject

    # ------------------------------------------------------------------
    # Builder entry-point
    # ------------------------------------------------------------------

    @staticmethod
    def builder() -> RelayCommandOfBuilder[T]:
        """Return a new immutable builder for ``RelayCommandOf``."""
        return RelayCommandOfBuilder()


@dataclasses.dataclass(frozen=True)
class RelayCommandOfBuilder(Generic[T]):
    """Immutable fluent builder for :class:`RelayCommandOf`.

    Each setter returns a NEW builder instance via ``dataclasses.replace``
    (satisfies BLD-001).
    """

    _task: Callable[[T], None] | None = dataclasses.field(default=None)
    _predicate: Callable[[T], bool] | None = dataclasses.field(default=None)
    _triggers: tuple[rx.Observable[object], ...] = dataclasses.field(default_factory=tuple)
    _blocked_reason: Callable[[T], str | None] | None = dataclasses.field(default=None)

    def task(self, callable_: Callable[[T], None]) -> RelayCommandOfBuilder[T]:
        """Set the parameterized task. Returns a new builder."""
        return dataclasses.replace(self, _task=callable_)

    def predicate(self, callable_: Callable[[T], bool]) -> RelayCommandOfBuilder[T]:
        """Set the parameterized predicate. Returns a new builder."""
        return dataclasses.replace(self, _predicate=callable_)

    def blocked_reason(self, callable_: Callable[[T], str | None]) -> RelayCommandOfBuilder[T]:
        """Set the parameterized reason function that gates can_execute. Returns a new builder."""
        return dataclasses.replace(self, _blocked_reason=callable_)

    def triggers(self, observable: rx.Observable[object]) -> RelayCommandOfBuilder[T]:
        """Add a trigger observable (additive). Returns a new builder."""
        return dataclasses.replace(self, _triggers=(*self._triggers, observable))

    def build(self) -> RelayCommandOf[T]:
        """Build and return the :class:`RelayCommandOf`.

        Succeeds even with no task, predicate, or triggers.
        """
        return RelayCommandOf(
            self._task,
            self._predicate,
            list(self._triggers),
            self._blocked_reason,
        )
