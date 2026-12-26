"""AsyncRelayCommand — a cancellable async command.

Spec: spec/04-commands.md §10 (async command cancellation), ADR-0056.

Behavior contract:
- ``task`` is a coroutine function (``() -> Awaitable[None]``). asyncio delivers
  cancellation by raising ``CancelledError`` at the task's next await point — no
  explicit token is threaded through, matching idiomatic asyncio.
- ``can_execute`` returns False while an execution is in flight, so the command
  cannot double-run; it fires ``can_execute_changed`` when the in-flight state
  flips on start and on completion.
- ``cancel()`` cancels the in-flight task. Cancellation is NON-THROWING by default
  (alignment with the dialog cancellation contract, DIA-007 / spec ch.19 §7):
  the awaited ``execute_async`` returns normally on cancel. Opt into the throwing
  mode with ``throw_on_cancel=True``.
- A faulting task (non-cancellation) propagates to the awaiter of
  ``execute_async``; on the fire-and-forget ``execute()`` path — which has no
  caller to propagate to — it is routed to the :attr:`errors` channel instead of
  being swallowed (mirrors ``ConfirmationDecoratorCommand``, ADR-0049).
- Builder is IMMUTABLE (BLD-001): every setter returns a NEW builder instance.
- ``when_idle()`` waits until the run in flight has settled: its body has ended, the
  in-flight state is clear and the completion notification was sent (spec/04 §10.7).
- A reason function that returns non-null makes ``can_execute`` False and blocks admission.
  ``blocked_reason()`` returns None while in flight or disposed (spec/04 §5.1, §10.2).
"""

from __future__ import annotations

import asyncio
import contextlib
import dataclasses
import logging
from collections.abc import Awaitable, Callable
from concurrent.futures import Future
from functools import partial
from threading import RLock
from types import TracebackType
from typing import Literal, TypeVar

import reactivex as rx
from reactivex.subject import Subject

from vmx._asyncio_runner import ScheduledRun, post_to_loop, submit_background
from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import command_tracking as _tracked
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import CommandTracking
from vmx._reactive.graph import ReactiveNode, in_frame, untracked
from vmx._subscriber_failures import FanOutSubject, log_stream_fed_failure
from vmx.commands.relay_command import _log_trigger_failure

TEmission = TypeVar("TEmission")

_logger = logging.getLogger(__name__)

CancellationOrigin = Literal["command", "external"]


async def _wait_for_body(inner: asyncio.Task[None]) -> None:
    """Wait until the body ends; forward each further cancellation to it."""
    while not inner.done():
        try:
            await asyncio.wait((inner,))
        except asyncio.CancelledError:
            inner.cancel()


class _ExecutionWaiter(asyncio.Future[None]):
    """Bridge inner completion while observing caller cancellation synchronously."""

    def __init__(
        self,
        inner: asyncio.Task[None],
        on_external_cancel: Callable[[], None],
    ) -> None:
        super().__init__()
        self._inner = inner
        self._on_external_cancel = on_external_cancel
        inner.add_done_callback(self._complete_from_inner)

    def cancel(self, msg: object | None = None) -> bool:
        self._on_external_cancel()
        self._inner.cancel()
        return super().cancel(msg)

    def _complete_from_inner(self, inner: asyncio.Task[None]) -> None:
        if self.done():
            if not inner.cancelled():
                inner.exception()
            return
        if inner.cancelled():
            self.set_exception(asyncio.CancelledError())
            return
        error = inner.exception()
        if error is not None:
            self.set_exception(error)
        else:
            self.set_result(None)


class _Settlement:
    """The settlement of one admitted run, and its waiters (spec/04 §10.7).

    Each waiter is a future of the loop that awaits it, so a cancelled waiter or
    a loop that takes no more calls leaves the others waiting. *gate* is the gate
    of the command.
    """

    __slots__ = ("_gate", "_waiters")

    def __init__(self, gate: RLock) -> None:
        self._gate = gate
        self._waiters: list[asyncio.Future[None]] | None = []

    def settle(self) -> None:
        """Wake every waiter on its own loop.

        A closed loop is skipped. A loop that refuses the call for another reason
        is logged, so that it stops neither the other waiters nor the run.
        """
        with self._gate:
            waiters, self._waiters = self._waiters, None
        for waiter in waiters or ():
            try:
                post_to_loop(waiter.get_loop(), partial(self._wake, waiter))
            except Exception:
                log_stream_fed_failure(
                    _logger,
                    "AsyncRelayCommand.when_idle",
                    "the event loop of a when_idle() waiter refused the wake-up; "
                    "isolating per ADR-0468",
                )

    @staticmethod
    def _wake(waiter: asyncio.Future[None]) -> None:
        if not waiter.done():
            waiter.set_result(None)

    async def wait(self) -> None:
        """Return once :meth:`settle` was called."""
        waiter: asyncio.Future[None] = asyncio.get_running_loop().create_future()
        with self._gate:
            if self._waiters is None:
                return
            self._waiters.append(waiter)
        try:
            await waiter
        finally:
            with self._gate:
                if self._waiters is not None:
                    self._waiters.remove(waiter)


class AsyncRelayCommand:
    """Cancellable async command built via an immutable fluent builder.

    Use ``AsyncRelayCommand.builder()`` to start a build.
    """

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        task: Callable[[], Awaitable[None]] | None,
        predicate: Callable[[], bool] | None,
        triggers: list[rx.Observable[object]],
        *,
        throw_on_cancel: bool = False,
        blocked_reason: Callable[[], str | None] | None = None,
    ) -> None:
        self._task = task
        self._predicate = predicate
        self._blocked_reason = blocked_reason
        self._throw_on_cancel = throw_on_cancel
        self._gate = RLock()
        self._can_execute_changed_delivery_gate = RLock()
        self._errors_delivery_gate = RLock()
        self._can_execute_changed_subject: Subject[None] = FanOutSubject()
        self._errors: Subject[BaseException] = Subject()
        self._current_task: asyncio.Task[None] | None = None
        self._current_loop: asyncio.AbstractEventLoop | None = None
        self._cancellation_origin: CancellationOrigin | None = None
        self._admission_epoch = 0
        self._is_executing = False
        # The settlement of the run that was admitted last, if there was one.
        self._settlement: _Settlement | None = None
        self._disposed = False
        self._active_emissions = 0
        self._terminal_pending = False
        self._tracking = CommandTracking("AsyncRelayCommand", self.raise_can_execute_changed)
        self._subscriptions = [t.subscribe(lambda _: self._raise_from_trigger()) for t in triggers]

    # ------------------------------------------------------------------
    # Command protocol implementation
    # ------------------------------------------------------------------

    @property
    def is_executing(self) -> bool:
        """True while an execution is in flight; False when idle."""
        # A native node of registered reactive state (R10.5, R15.1).
        if _native.active:
            _native.track_object(self, "is_executing")
        with self._gate:
            return self._is_executing

    def __publish_is_executing(self, notify: Callable[[], None]) -> None:
        """Send the notification of a change of ``is_executing``, stored just before (R10.5).

        It commits the native node with no lock held and before the listeners run
        (R15.2). The execution reports through its task, so a failure of the
        drain does not fail it. A command that is disposed while it runs keeps
        its node until this call of the completion.
        """
        if not _native.active:
            notify()
            return
        try:
            with _native.publication(self, "is_executing", stream_fed=True):
                notify()
        finally:
            with self._gate:
                ended = self._disposed and not self._is_executing
            if ended:
                _native.release_object(self)

    def can_execute(self, parameter: object = None) -> bool:
        """Return False while in flight; otherwise the predicate result (or True).

        A predicate that raises is treated as False (defensive). The reason function
        runs only once the predicate allows the run. A non-null reason, or a reason
        function that raises, makes the result False (spec/04 §5.1, rules 2 and 4).
        """
        if not _tracked.active:
            return self._check()
        # The in-flight state is no part of the dependency set (R10.2, R10.5).
        with self._gate:
            allowed = not self._disposed and not self._is_executing
        allowed = allowed and self.__evaluate(self._check)
        self._tracking.record()
        return allowed

    def __evaluate(self, check: Callable[[], bool]) -> bool:
        """Run *check*, the predicate and the reason function, in the command's frame (R10.2)."""
        if not _tracked.active or (self._predicate is None and self._blocked_reason is None):
            return check()
        return self._tracking.evaluate(check)

    def _check(self) -> bool:
        allowed = self._can_execute_without_reason()
        if self._blocked_reason is None or not allowed:
            return allowed
        return self._reason_is_clear()

    def _can_execute_without_reason(self) -> bool:
        """Return the in-flight, disposal and predicate gate, without the reason."""
        with self._gate:
            if self._disposed or self._is_executing:
                return False
        if self._predicate is None:
            return True
        try:
            allowed = self._predicate()
        except Exception:
            return False
        with self._gate:
            return allowed and not self._disposed and not self._is_executing

    def _reason_is_clear(self) -> bool:
        """Return True when the reason function reports no reason (spec/04 §5.1).

        A reason function that raises counts as a failing predicate (rule 4). The
        command must still be idle and not disposed when the function returns.
        """
        reason = self._blocked_reason
        if reason is None:
            return True
        try:
            if reason() is not None:
                return False
        except Exception:
            return False
        with self._gate:
            return not self._disposed and not self._is_executing

    def blocked_reason(self, parameter: object = None) -> str | None:
        """Return the reason the command cannot run, or ``None`` (spec/04 §5.1).

        ``None`` while an execution is in flight or the command is disposed (the
        function is not called), when no reason function is set, and when the
        function returns ``None`` or raises. The function is evaluated on each call.
        ``parameter`` is ignored; the reason function takes no argument (spec 04 §10.1).
        """
        with self._gate:
            inactive = self._disposed or self._is_executing
        reason = self._blocked_reason
        text: str | None = None
        if not inactive and reason is not None:
            try:
                text = reason()
            except Exception:
                text = None
        if _tracked.active:
            self._tracking.record()
        return text

    async def execute_async(self, parameter: object = None) -> None:
        """Run the async task once, observing cancellation.

        No-op when ``can_execute()`` is False or no task is configured. By default
        a cancellation requested via :meth:`cancel` is swallowed and this coroutine
        returns normally; with ``throw_on_cancel=True`` the ``CancelledError`` is
        re-raised to the awaiter. ``parameter`` is ignored; the task takes no
        argument (spec 04 §10.1).
        """
        task_factory = self._admit()
        if task_factory is None:
            return
        await self._run_admitted(task_factory)

    def _admit(self) -> Callable[[], Awaitable[None]] | None:
        """Admit one run: evaluate the predicate and reason, then mark the command executing.

        Returns the task factory when admitted, or ``None`` when gated out. Runs
        synchronously, so ``execute()`` admits before it returns (spec/04 §10.2).
        """
        task_factory = self._task
        if task_factory is None:
            return None
        with self._gate:
            if self._disposed or self._is_executing:
                return None
            admission_epoch = self._admission_epoch
        allowed = self.__evaluate(self._admits)
        with self._gate:
            if (
                not allowed
                or self._disposed
                or self._is_executing
                or self._admission_epoch != admission_epoch
            ):
                return None
            self._cancellation_origin = None
            self._is_executing = True
            self._settlement = _Settlement(self._gate)
            self._admission_epoch += 1
        return task_factory

    def _admits(self) -> bool:
        allowed = True
        if self._predicate is not None:
            try:
                allowed = self._predicate()
            except Exception:
                allowed = False
        return allowed and self._reason_is_clear()

    async def _run_admitted(
        self,
        task_factory: Callable[[], Awaitable[None]],
        *,
        start_notified: bool = False,
        scheduled: ScheduledRun | None = None,
    ) -> None:
        """Run a task that :meth:`_admit` accepted.

        ``start_notified`` is True when the caller already raised the
        execution-started ``can_execute_changed``. ``scheduled`` is the start
        claim of a run that ``execute()`` scheduled as a task.
        """
        if scheduled is not None and not scheduled.claim_start():
            return
        first_error: tuple[BaseException, TracebackType | None] | None = None
        try:
            if not start_notified:
                self.__publish_is_executing(self._raise_start_notification)
            inner: asyncio.Task[None] | None = None
            try:
                inner = asyncio.ensure_future(task_factory())
                with self._gate:
                    self._current_task = inner
                    self._current_loop = asyncio.get_running_loop()
                    cancel_immediately = self._cancellation_origin is not None or self._disposed
                if cancel_immediately:
                    inner.cancel()
                await _ExecutionWaiter(inner, self._mark_external_cancellation)
            except asyncio.CancelledError:
                # The body is still running when the awaiter is cancelled from
                # outside. Wait for it to end before the flag clears (ADR-0267).
                if inner is not None:
                    await _wait_for_body(inner)
                # Non-throwing default (DIA-007 alignment): swallow only the
                # cancellation WE requested via cancel(); re-raise an external one so
                # asyncio cancellation semantics are preserved.
                with self._gate:
                    cancellation_origin = self._cancellation_origin
                if self._throw_on_cancel or cancellation_origin != "command":
                    raise
        except BaseException as error:
            first_error = (error, error.__traceback__)
        finally:
            try:
                self._end_run()
            except BaseException as error:
                if first_error is None:
                    first_error = (error, error.__traceback__)
        if first_error is not None:
            primary_exception, traceback = first_error
            raise primary_exception.with_traceback(traceback)

    def execute(self, parameter: object = None) -> None:
        """Fire-and-forget. Admits the run before it returns, then schedules it.

        The run goes to the running event loop, or to the VMx background loop
        when no loop runs. That loop is the daemon thread ``vmx-asyncio-runner``,
        which VMx starts on first use and never closes. A host that forbids
        worker threads awaits :meth:`execute_async` on a loop it owns instead.
        ``execute()`` does not go through :meth:`execute_async`, so an
        override of that method does not run for ``execute()``.

        A faulting task is routed to the :attr:`errors` channel instead of being
        swallowed; a cancellation is already swallowed by the non-throwing default.
        ``parameter`` is ignored; the task takes no argument (spec 04 §10.1).
        """
        # Refused inside an evaluation frame, else untracked (R5.7).
        if _native.active and in_frame():
            _native.call("execute()", partial(AsyncRelayCommand.execute, self, parameter))
            return
        # Admit before returning, so is_executing is already True and a second
        # execute() or a cancel() acts on this run (spec/04 §10.2).
        task_factory = self._admit()
        if task_factory is None:
            return
        # The start notification goes out with the flag flip, before the task
        # is scheduled, so observers see is_executing and the event together.
        try:
            self.__publish_is_executing(self._raise_start_notification)
        except BaseException:
            # No run was scheduled: release the admission so the command is
            # not left executing with nothing to clear it, and tell the
            # observers that saw the start edge (#1328, spec/04 §10.2). The
            # original failure wins over one from the release notification.
            with contextlib.suppress(BaseException):
                self._end_run()
            raise
        scheduled = ScheduledRun()
        run = self._run_admitted(task_factory, start_notified=True, scheduled=scheduled)
        try:
            loop: asyncio.AbstractEventLoop | None = asyncio.get_running_loop()
        except RuntimeError:
            loop = None
        try:
            task: asyncio.Task[None] | Future[None] = (
                loop.create_task(run) if loop is not None else submit_background(run)
            )
        except BaseException:
            # Nothing was scheduled: release the admission instead of wedging.
            # The scheduling error reaches the caller and wins over an observer
            # failure in the completion notification.
            run.close()
            if scheduled.claim_release():
                with contextlib.suppress(BaseException):
                    self._end_run()
            raise
        task.add_done_callback(lambda done: self._on_done(done, scheduled))

    def cancel(self) -> None:
        """Request cancellation of the in-flight task; a no-op when idle."""
        # Refused inside an evaluation frame (R5.7). The teardown cancels a disposed command.
        if _native.active and not self._disposed:
            _native.mutate("cancel()", self.__cancel)
            return
        self.__cancel()

    def __cancel(self) -> None:
        with self._gate:
            if not self._is_executing:
                return
            if self._cancellation_origin is None:
                self._cancellation_origin = "command"
            task = self._current_task
            loop = self._current_loop
        if task is not None and loop is not None:
            # Stopping a loop does not transfer ownership of its tasks. Keep
            # command cancellation deferred even when called on the owner loop.
            def cancel_on_owner() -> None:
                if not task.done():
                    task.cancel()

            post_to_loop(loop, cancel_on_owner)

    async def when_idle(self) -> None:
        """Wait until the run in flight has settled (spec/04 §10.7, ADR-0468).

        A run has settled when its body has ended, :attr:`is_executing` is False
        and the completion ``can_execute_changed`` was sent. The wait covers the
        run that was admitted last before it starts; a run admitted later is not
        waited for, so the command can be executing again when this returns. On an
        idle command it returns at once, also after :meth:`dispose`.

        It cancels nothing and never raises a failure or a cancellation of the
        run. To stop a run and wait for it, call :meth:`cancel` first. It can be
        awaited on any event loop, and a cancelled waiter does not affect the run.
        The body of the run must not await it: the run cannot settle before its
        body ends. A run whose event loop closes before its body has ended never
        settles, and :attr:`is_executing` stays True.
        """
        with self._gate:
            settlement = self._settlement
        if settlement is not None:
            await settlement.wait()

    def _mark_external_cancellation(self) -> None:
        with self._gate:
            if self._cancellation_origin is None:
                self._cancellation_origin = "external"

    @property
    def can_execute_changed(self) -> rx.Observable[None]:
        """Observable that emits ``None`` on each trigger and in-flight state flip.

        The backing Subject is sealed behind ``completes_after_dispose`` so callers can only
        subscribe — never ``on_next``/``dispose`` the internal stream.
        """
        return completes_after_dispose(self._can_execute_changed_subject)

    @property
    def errors(self) -> rx.Observable[BaseException]:
        """Observable surfacing a fault from the fire-and-forget :meth:`execute`.

        ``execute()`` returns immediately, so a throwing task cannot propagate to
        the caller; instead of swallowing it the error is emitted here. Await
        :meth:`execute_async` to observe it inline. Cancellations never reach this
        channel. Completes on :meth:`dispose`.
        """
        return completes_after_dispose(self._errors)

    def _on_done(
        self,
        task: asyncio.Future[None] | Future[None],
        scheduled: ScheduledRun,
    ) -> None:
        if task.cancelled():
            # A task cancelled before its first step never ran the body that
            # clears the admission (spec/04 §10.2): release it here instead.
            if scheduled.claim_release():
                try:
                    self._end_run()
                except BaseException as error:
                    self._emit_error(error)
            return
        exc = task.exception()
        if exc is not None:
            self._emit_error(exc)

    def _end_run(self) -> None:
        """End the admitted run: clear the in-flight state, notify once, then settle.

        It also releases an admission whose run never started. The settlement is
        read with the flag flip: a subscriber of the notification can start the next
        run, which has a settlement of its own (spec/04 §10.7).
        """
        with self._gate:
            self._is_executing = False
            self._current_task = None
            self._current_loop = None
            self._cancellation_origin = None
            settlement = self._settlement
        try:
            self.__publish_is_executing(self.raise_can_execute_changed)
        finally:
            if settlement is not None:
                settlement.settle()

    def _emit_error(self, exc: BaseException) -> None:
        self._emit_subject(self._errors, exc, self._errors_delivery_gate)

    def _emit_subject(
        self,
        subject: Subject[TEmission],
        value: TEmission,
        delivery_gate: RLock,
    ) -> None:
        """Serialize delivery with disposal and defer a reentrant terminal."""
        delivery_error: BaseException | None = None
        tear_down = False
        with self._gate:
            if self._disposed:
                return
            self._active_emissions += 1
        try:
            with delivery_gate:
                subject.on_next(value)
        except BaseException as error:
            delivery_error = error
        finally:
            with self._gate:
                self._active_emissions -= 1
                if self._active_emissions == 0 and self._terminal_pending:
                    self._terminal_pending = False
                    tear_down = True
        if tear_down:
            try:
                self._tear_down()
            except BaseException:
                if delivery_error is None:
                    raise
        if delivery_error is not None:
            raise delivery_error

    def raise_can_execute_changed(self) -> None:
        """Emit one re-evaluation notification without invoking user delegates.

        Valid while idle or in flight; repeated calls are additive. Calls after
        :meth:`dispose` are no-ops.
        """
        if _native.active or _tracked.active:
            # A delivery: it runs untracked and holds the drain (R5.8, R15.2).
            self._tracking.publish(self.__raise)
            return
        self.__raise()

    def __raise(self) -> None:
        self._emit_subject(
            self._can_execute_changed_subject,
            None,
            self._can_execute_changed_delivery_gate,
        )

    def _raise_start_notification(self) -> None:
        """Raise the execution-start ``can_execute_changed`` (stream-fed, ADR-0276).

        A failing observer is logged and the run still starts (spec/03 §3.6).
        """
        try:
            self.raise_can_execute_changed()
        except Exception:
            log_stream_fed_failure(
                _logger,
                "AsyncRelayCommand.execution_start",
                "can_execute_changed handler raised on the execution-start notification; "
                "isolating per ADR-0276",
            )

    def _raise_from_trigger(self) -> None:
        """Raise ``can_execute_changed`` for a trigger emission (stream-fed).

        A handler failure is logged and never reaches the trigger's publisher
        (spec/03 §3.6, ADR-0191).
        """
        try:
            self.raise_can_execute_changed()
        except Exception:
            _log_trigger_failure(_logger, "AsyncRelayCommand.can_execute_changed")

    def dispose(self) -> None:
        """Cancel any in-flight task, release subscriptions, complete the subjects.

        Idempotent: subsequent calls are a no-op. It is not refused inside an
        evaluation frame, and it runs untracked (R5.7).
        """
        untracked(self.__dispose)

    def __dispose(self) -> None:
        with self._gate:
            if self._disposed:
                return
            self._disposed = True
            executing = self._is_executing
            deferred = self._active_emissions > 0
            if deferred:
                self._terminal_pending = True
        # A command disposed while it runs keeps its node: is_executing changes later.
        if _native.active and not executing:
            _native.release_object(self)
        if not deferred:
            self._tear_down()

    def _send_final_can_execute_changed(self) -> None:
        """Send the one disposal notification (spec/04 §10.2, ADR-0311).

        Bypasses :meth:`_emit_subject`, which returns early once ``_disposed`` is
        set. Runs after the command is inert and before the subjects complete.
        """
        self._tracking.release(self.__send_final)

    def __send_final(self) -> None:
        with self._can_execute_changed_delivery_gate:
            self._can_execute_changed_subject.on_next(None)

    def _tear_down(self) -> None:
        """Run every terminal step, preserving the first failure."""
        _run_disposal_steps(
            self.cancel,
            self._send_final_can_execute_changed,
            *(sub.dispose for sub in self._subscriptions),
            self._can_execute_changed_subject.on_completed,
            self._can_execute_changed_subject.dispose,
            self._errors.on_completed,
            self._errors.dispose,
        )

    # ------------------------------------------------------------------
    # Builder entry-point
    # ------------------------------------------------------------------

    @staticmethod
    def builder() -> AsyncRelayCommandBuilder:
        """Return a new immutable builder for ``AsyncRelayCommand``."""
        return AsyncRelayCommandBuilder()


@dataclasses.dataclass(frozen=True)
class AsyncRelayCommandBuilder:
    """Immutable fluent builder for :class:`AsyncRelayCommand`.

    Each setter returns a NEW builder instance via ``dataclasses.replace``
    (satisfies BLD-001).
    """

    _task: Callable[[], Awaitable[None]] | None = dataclasses.field(default=None)
    _predicate: Callable[[], bool] | None = dataclasses.field(default=None)
    _triggers: tuple[rx.Observable[object], ...] = dataclasses.field(default_factory=tuple)
    _throw_on_cancel: bool = dataclasses.field(default=False)
    _blocked_reason: Callable[[], str | None] | None = dataclasses.field(default=None)

    def task(self, callable_: Callable[[], Awaitable[None]]) -> AsyncRelayCommandBuilder:
        """Set the cancellable async task. Returns a new builder."""
        return dataclasses.replace(self, _task=callable_)

    def predicate(self, callable_: Callable[[], bool]) -> AsyncRelayCommandBuilder:
        """Set the predicate that gates can_execute. Returns a new builder."""
        return dataclasses.replace(self, _predicate=callable_)

    def blocked_reason(self, callable_: Callable[[], str | None]) -> AsyncRelayCommandBuilder:
        """Set the reason function that gates can_execute. Returns a new builder."""
        return dataclasses.replace(self, _blocked_reason=callable_)

    def triggers(self, observable: rx.Observable[object]) -> AsyncRelayCommandBuilder:
        """Add a trigger observable (additive). Returns a new builder."""
        return dataclasses.replace(self, _triggers=(*self._triggers, observable))

    def throw_on_cancel(self, value: bool = True) -> AsyncRelayCommandBuilder:
        """Opt into re-raising the cancellation to the awaiter. Returns a new builder."""
        return dataclasses.replace(self, _throw_on_cancel=value)

    def build(self) -> AsyncRelayCommand:
        """Build and return the :class:`AsyncRelayCommand` (succeeds even with no task)."""
        return AsyncRelayCommand(
            self._task,
            self._predicate,
            list(self._triggers),
            throw_on_cancel=self._throw_on_cancel,
            blocked_reason=self._blocked_reason,
        )
