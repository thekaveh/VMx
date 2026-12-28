"""One cancellable asynchronously acquired presentation value.

Spec: spec/23-async-resource-vm.md; ADR-0100.
"""

from __future__ import annotations

import asyncio
import dataclasses
import logging
from collections.abc import Awaitable, Callable
from concurrent.futures import Future
from enum import Enum
from functools import partial
from threading import RLock
from typing import Final, Generic, Literal, TypeAlias, TypeVar

from vmx._asyncio_runner import post_to_loop, submit_background
from vmx._disposal import _run_disposal_steps
from vmx._reactive import native as _native
from vmx._reactive.command_tracking import mark_library_command
from vmx._subscriber_failures import log_stream_fed_failure
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.relay_command import RelayCommand
from vmx.components.base import _ComponentVMBase, _notify_committed
from vmx.components.protocols import ViewModelType
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

_logger = logging.getLogger(__name__)


T = TypeVar("T")
D = TypeVar("D")


class AsyncResourceStatus(str, Enum):
    IDLE = "Idle"
    LOADING = "Loading"
    READY = "Ready"
    ERROR = "Error"


class AsyncResourceRetention(str, Enum):
    DISCARD_PREVIOUS = "DiscardPrevious"
    RETAIN_PREVIOUS = "RetainPrevious"


@dataclasses.dataclass(frozen=True)
class AsyncResourceIdle(Generic[T]):
    status: Literal[AsyncResourceStatus.IDLE] = dataclasses.field(
        default=AsyncResourceStatus.IDLE, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return ``fallback``: this state carries no value."""
        return fallback


@dataclasses.dataclass(frozen=True)
class AsyncResourceLoading(Generic[T]):
    status: Literal[AsyncResourceStatus.LOADING] = dataclasses.field(
        default=AsyncResourceStatus.LOADING, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return ``fallback``: this state carries no value."""
        return fallback


@dataclasses.dataclass(frozen=True)
class AsyncResourceLoadingWithValue(Generic[T]):
    value: T
    status: Literal[AsyncResourceStatus.LOADING] = dataclasses.field(
        default=AsyncResourceStatus.LOADING, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return the carried value, even when it is ``None``."""
        return self.value


@dataclasses.dataclass(frozen=True)
class AsyncResourceReady(Generic[T]):
    value: T
    status: Literal[AsyncResourceStatus.READY] = dataclasses.field(
        default=AsyncResourceStatus.READY, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return the carried value, even when it is ``None``."""
        return self.value


@dataclasses.dataclass(frozen=True)
class AsyncResourceError(Generic[T]):
    error: BaseException
    status: Literal[AsyncResourceStatus.ERROR] = dataclasses.field(
        default=AsyncResourceStatus.ERROR, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return ``fallback``: this state carries no value."""
        return fallback


@dataclasses.dataclass(frozen=True)
class AsyncResourceErrorWithValue(Generic[T]):
    value: T
    error: BaseException
    status: Literal[AsyncResourceStatus.ERROR] = dataclasses.field(
        default=AsyncResourceStatus.ERROR, init=False
    )

    def value_or(self, fallback: D) -> T | D:
        """Return the carried value, even when it is ``None``."""
        return self.value


AsyncResourceState: TypeAlias = (
    AsyncResourceIdle[T]
    | AsyncResourceLoading[T]
    | AsyncResourceLoadingWithValue[T]
    | AsyncResourceReady[T]
    | AsyncResourceError[T]
    | AsyncResourceErrorWithValue[T]
)
StableAsyncResourceState: TypeAlias = (
    AsyncResourceIdle[T]
    | AsyncResourceReady[T]
    | AsyncResourceError[T]
    | AsyncResourceErrorWithValue[T]
)


@dataclasses.dataclass(frozen=True)
class _PresentValue(Generic[T]):
    value: T


@dataclasses.dataclass(frozen=True)
class _AbsentValue:
    pass


_ABSENT_VALUE = _AbsentValue()


@dataclasses.dataclass
class _Operation(Generic[T]):
    identity: int
    task: asyncio.Task[T]
    cancelled: asyncio.Future[None]
    baseline: StableAsyncResourceState[T]
    loop: asyncio.AbstractEventLoop
    late_cleanup_registered: bool = False
    cancellation_signalled: bool = False
    result_claimed: bool = False


def _value_of(state: StableAsyncResourceState[T]) -> _PresentValue[T] | _AbsentValue:
    if isinstance(state, AsyncResourceReady | AsyncResourceErrorWithValue):
        return _PresentValue(state.value)
    return _ABSENT_VALUE


class _Unset(Enum):
    """Marks an omitted optional argument, so that None stays a legal seed."""

    UNSET = "unset"


_UNSET: Final = _Unset.UNSET


class _StartIntent(Enum):
    LOAD = "load"
    RELOAD = "reload"
    REFRESH = "refresh"
    ENSURE_LOADED = "ensure_loaded"


class AsyncResourceVM(Generic[T], _ComponentVMBase):
    """Component viewmodel for one cancellable asynchronously acquired value."""

    def __init__(
        self,
        *,
        name: str,
        loader: Callable[[], Awaitable[T]],
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        hint: str = "",
        retention: AsyncResourceRetention = AsyncResourceRetention.DISCARD_PREVIOUS,
        cleanup_value: Callable[[T], None] | None = None,
        initial_value: T | _Unset = _UNSET,
    ) -> None:
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._loader = loader
        self._retention = retention
        self._cleanup_value = cleanup_value
        self._state: AsyncResourceState[T] = AsyncResourceIdle()
        self._stable_state: StableAsyncResourceState[T] = AsyncResourceIdle()
        self._operation_identity = 0
        self._operation: _Operation[T] | None = None
        self._resource_disposed = False
        self._resource_gate = RLock()

        self._load_command = mark_library_command(
            AsyncRelayCommand.builder().task(self.load).predicate(self._can_load).build()
        )
        self._reload_command = mark_library_command(
            AsyncRelayCommand.builder().task(self.reload).predicate(self._can_reload).build()
        )
        self._cancel_command = mark_library_command(
            RelayCommand.builder().task(self.cancel).predicate(self._can_cancel).build()
        )
        # A seed is the accepted value of a VM that was never loaded (ARES-018, ARES-019).
        # It is set last, so a construction that raises earlier never reaches it, and no
        # notification is published. Presence decides seeding, not the value.
        if initial_value is not _UNSET:
            seeded: AsyncResourceReady[T] = AsyncResourceReady(initial_value)
            self._state = seeded
            self._stable_state = seeded

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.COMPONENT

    # state is a native node of registered reactive state (R15.1). It commits
    # where it is stored, before any user callback runs (R15.2). The intents are
    # coroutine functions: a call inside a frame only makes a coroutine, which
    # changes nothing until it is awaited, so they get no refusal. Each state
    # publication is its own library mutation, as cancel() and reset() are; its
    # drain failure goes to the stream-fed route, as the intents' publications do.

    @property
    def state(self) -> AsyncResourceState[T]:
        if _native.active:
            _native.track(self, "state")
        return self._state

    @property
    def load_command(self) -> AsyncRelayCommand:
        return self._load_command

    @property
    def reload_command(self) -> AsyncRelayCommand:
        return self._reload_command

    @property
    def cancel_command(self) -> RelayCommand:
        return self._cancel_command

    async def load(self) -> None:
        await self._start(_StartIntent.LOAD)

    async def reload(self) -> None:
        await self._start(_StartIntent.RELOAD)

    async def refresh(self) -> None:
        """Load from Idle; reload from Loading, Ready or Error. Silent no-op when disposed."""
        await self._start(_StartIntent.REFRESH)

    async def ensure_loaded(self) -> None:
        """Load from Idle; retry from Error; start nothing in Loading or Ready.

        Never waits for the current operation. Silent no-op when disposed.
        """
        await self._start(_StartIntent.ENSURE_LOADED)

    def _start_for_driver(
        self, begin: Callable[[], bool] = lambda: True, end: Callable[[], None] = lambda: None
    ) -> asyncio.Task[None] | Future[None] | None:
        """Schedule the load of a keyed driver and return its task (R14.4 rule 5, R14.7).

        It is scheduled as ``AsyncRelayCommand.execute()`` schedules a run. When
        it runs, it does nothing if *begin* returns False; otherwise it awaits
        :meth:`load` from Idle and :meth:`reload` from any other state. *end* is
        called when it ended, also when it was cancelled before it ran; it can
        be called twice. A failure of the intent, or of the scheduling, goes to
        the ``errors`` of the intent's command, which drops it once this VM is
        disposed. A disposed VM schedules nothing and calls neither.
        """
        if self._is_inert():
            return None

        def is_idle() -> bool:
            return self._state.status is AsyncResourceStatus.IDLE

        async def run() -> None:
            command = self._load_command
            try:
                if not begin():
                    return
                if is_idle():
                    await self.load()
                else:
                    command = self._reload_command
                    await self.reload()
            except Exception as error:
                command._emit_error(error)
            finally:
                end()

        coroutine = run()
        try:
            loop: asyncio.AbstractEventLoop | None = asyncio.get_running_loop()
        except RuntimeError:
            loop = None
        task: asyncio.Task[None] | Future[None]
        try:
            task = loop.create_task(coroutine) if loop else submit_background(coroutine)
        except Exception as error:
            coroutine.close()
            end()
            (self._load_command if is_idle() else self._reload_command)._emit_error(error)
            return None
        # A task that is cancelled before its first step never runs its body.
        task.add_done_callback(lambda _task: end())
        return task

    def cancel(self) -> None:
        if _native.active:
            _native.run("cancel()", self._cancel, stream_fed=True)
            return
        self._cancel()

    def _cancel(self) -> None:
        with self._resource_gate:
            operation = self._operation
            if not self._can_cancel() or operation is None:
                return
            self._operation_identity += 1
            identity = self._operation_identity
            self._operation = None
            self._state = operation.baseline
            if _native.active:
                _native.commit(self, "state")
        self._cancel_operation(operation)
        # Cancel the old wrappers before rollback observers can admit new work.
        for command in (self._load_command, self._reload_command):
            try:
                command.cancel()
            except BaseException:
                pass
        try:
            self._publish_state(identity, operation.baseline)
        except BaseException:
            # Cancellation is nonthrowing; state rollback remains authoritative.
            pass

    def reset(self) -> None:
        """Return to Idle from Loading, Ready or Error and release the held value.

        Silent no-op from Idle and after dispose. Never calls the loader.
        """
        if _native.active:
            _native.run("reset()", self._reset, stream_fed=True)
            return
        self._reset()

    def _reset(self) -> None:
        with self._resource_gate:
            if self._is_inert() or self._state.status is AsyncResourceStatus.IDLE:
                return
            self._operation_identity += 1
            identity = self._operation_identity
            operation = self._operation
            self._operation = None
            accepted = _value_of(self._stable_state)
            idle: AsyncResourceIdle[T] = AsyncResourceIdle()
            self._stable_state = idle
            self._state = idle
            if _native.active:
                _native.commit(self, "state")
        if operation is not None:
            self._cancel_operation(operation)
        # Cancel the old wrappers before the Idle publication can admit new work.
        for command in (self._load_command, self._reload_command):
            try:
                command.cancel()
            except BaseException:
                pass
        if isinstance(accepted, _PresentValue):
            self._cleanup(accepted.value)
        try:
            self._publish_state(identity, idle)
        except BaseException:
            # Reset is nonthrowing; the Idle state is authoritative.
            pass

    def _is_inert(self) -> bool:
        # The base publishes DISPOSED before _on_dispose() sets _resource_disposed,
        # so an observer of that publication sees only the status (ADR-0244).
        return self._resource_disposed or self.status is ConstructionStatus.DISPOSED

    def _can_load(self) -> bool:
        with self._resource_gate:
            return not self._is_inert() and self._state.status is AsyncResourceStatus.IDLE

    def _can_reload(self) -> bool:
        with self._resource_gate:
            return not self._is_inert() and self._state.status is not AsyncResourceStatus.IDLE

    def _can_cancel(self) -> bool:
        with self._resource_gate:
            return not self._resource_disposed and self._state.status is AsyncResourceStatus.LOADING

    def _admits(self, intent: _StartIntent) -> bool:
        # Call only while holding _resource_gate.
        if self._is_inert():
            return False
        status = self._state.status
        if intent is _StartIntent.LOAD:
            return status is AsyncResourceStatus.IDLE
        if intent is _StartIntent.RELOAD:
            return status is not AsyncResourceStatus.IDLE
        if intent is _StartIntent.ENSURE_LOADED:
            return status is AsyncResourceStatus.IDLE or status is AsyncResourceStatus.ERROR
        # REFRESH: Idle loads and every other live state reloads.
        return True

    async def _start(self, intent: _StartIntent) -> None:
        with self._resource_gate:
            if not self._admits(intent):
                return
            previous_operation = self._operation
            self._operation = None
            self._operation_identity += 1
            identity = self._operation_identity
            previous: _PresentValue[T] | _AbsentValue = _ABSENT_VALUE
            if self._retention is AsyncResourceRetention.DISCARD_PREVIOUS:
                previous = _value_of(self._stable_state)
                if isinstance(previous, _PresentValue):
                    self._stable_state = AsyncResourceIdle()
        if previous_operation is not None:
            self._cancel_operation(previous_operation)
        if isinstance(previous, _PresentValue):
            self._cleanup(previous.value)

        with self._resource_gate:
            if self._is_inert() or self._operation_identity != identity:
                return
            baseline = self._stable_state
            retained = (
                _value_of(baseline)
                if self._retention is AsyncResourceRetention.RETAIN_PREVIOUS
                else _ABSENT_VALUE
            )
            loading: AsyncResourceState[T]
            if isinstance(retained, _PresentValue):
                loading = AsyncResourceLoadingWithValue(retained.value)
            else:
                loading = AsyncResourceLoading()

        async def invoke_loader() -> T:
            return await self._loader()

        # Task factories are executable user hooks: creation must be outside the
        # metadata gate, followed by another admission check.
        loop = asyncio.get_running_loop()
        task = loop.create_task(invoke_loader())
        cancelled: asyncio.Future[None] = loop.create_future()
        operation = _Operation(identity, task, cancelled, baseline, loop)
        with self._resource_gate:
            admitted = not self._is_inert() and self._operation_identity == identity
            if admitted:
                self._operation = operation
                self._state = loading
                if _native.active:
                    _native.commit(self, "state")
        if not admitted:
            self._cancel_operation(operation)
            return
        try:
            self._publish_state(identity, loading)
        except Exception:
            # The Loading publication is stream-fed (spec/03 §3.6): an observer
            # failure is logged, and the load continues (ADR-0276).
            log_stream_fed_failure(
                _logger,
                "AsyncResourceVM.loading",
                "observer raised on the Loading publication; isolating per ADR-0276",
            )
        except BaseException:
            self._rollback(operation)
            self._cancel_operation(operation)
            raise

        try:
            done, _pending = await asyncio.wait(
                (task, cancelled), return_when=asyncio.FIRST_COMPLETED
            )
        except asyncio.CancelledError:
            self._rollback(operation)
            self._cancel_operation(operation)
            raise

        if cancelled in done:
            self._register_late_cleanup(operation)
            return
        self._consume_result(operation, accept=True)

    def _rollback(self, operation: _Operation[T]) -> None:
        with self._resource_gate:
            if not self._is_operation_current(operation):
                return
            self._operation_identity += 1
            identity = self._operation_identity
            self._operation = None
            self._state = operation.baseline
            if _native.active:
                _native.commit(self, "state")
        try:
            self._publish_state(identity, operation.baseline)
        except BaseException:
            # Preserve the primary exception/cancellation after authoritative rollback.
            pass

    def _is_operation_current(self, operation: _Operation[T]) -> bool:
        # Call only while holding _resource_gate.
        return (
            not self._resource_disposed
            and self._operation_identity == operation.identity
            and self._operation is operation
        )

    def _consume_result(self, operation: _Operation[T], *, accept: bool = False) -> None:
        try:
            value = operation.task.result()
        except asyncio.CancelledError:
            self._rollback(operation)
            return
        except BaseException as error:
            with self._resource_gate:
                if operation.result_claimed:
                    return
                operation.result_claimed = True
                if not accept or not self._is_operation_current(operation):
                    return
                self._operation = None
                previous = (
                    _value_of(self._stable_state)
                    if self._retention is AsyncResourceRetention.RETAIN_PREVIOUS
                    else _ABSENT_VALUE
                )
                failed: StableAsyncResourceState[T]
                if isinstance(previous, _PresentValue):
                    failed = AsyncResourceErrorWithValue(previous.value, error)
                else:
                    failed = AsyncResourceError(error)
                self._stable_state = failed
                self._state = failed
                if _native.active:
                    _native.commit(self, "state")
            self._publish_state(operation.identity, failed)
            return

        with self._resource_gate:
            if operation.result_claimed:
                return
            operation.result_claimed = True
            admitted = accept and self._is_operation_current(operation)
            previous = _ABSENT_VALUE
            ready: StableAsyncResourceState[T] = AsyncResourceReady(value)
            if admitted:
                self._operation = None
                previous = _value_of(self._stable_state)
                self._stable_state = ready
                self._state = ready
                # R15.2: committed where it is stored, before the cleanup runs.
                if _native.active:
                    _native.commit(self, "state")
        if not admitted:
            self._cleanup(value)
            return
        if isinstance(previous, _PresentValue):
            self._cleanup(previous.value)
        self._publish_state(operation.identity, ready)

    def _on_operation_loop(self, operation: _Operation[T], action: Callable[[], None]) -> None:
        try:
            running = asyncio.get_running_loop()
        except RuntimeError:
            running = None
        if running is operation.loop:
            action()
        elif not post_to_loop(operation.loop, action) and operation.task.done():
            # Closed terminal tasks can be inspected, but never mutated or
            # registered with a dead loop. Pending work cannot be drained here.
            self._consume_result(operation)

    def _cancel_operation(self, operation: _Operation[T]) -> None:
        def cancel_on_owner() -> None:
            self._register_on_owner(operation)
            if operation.cancellation_signalled:
                return
            operation.cancellation_signalled = True
            if not operation.cancelled.done():
                operation.cancelled.set_result(None)
            if not operation.task.done():
                operation.task.cancel()

        self._on_operation_loop(operation, cancel_on_owner)

    def _register_on_owner(self, operation: _Operation[T]) -> None:
        if operation.late_cleanup_registered:
            return
        operation.task.add_done_callback(lambda _task: self._consume_result(operation))
        operation.late_cleanup_registered = True

    def _register_late_cleanup(self, operation: _Operation[T]) -> None:
        self._on_operation_loop(operation, lambda: self._register_on_owner(operation))

    def _publish_state(self, identity: int, state: AsyncResourceState[T]) -> None:
        if _native.active:
            _native.run(None, partial(self._publish_state_now, identity, state), stream_fed=True)
            return
        self._publish_state_now(identity, state)

    def _publish_state_now(self, identity: int, state: AsyncResourceState[T]) -> None:
        def publish(action: Callable[[], None]) -> None:
            with self._resource_gate:
                if (
                    self._resource_disposed
                    or self._operation_identity != identity
                    or self._state is not state
                ):
                    return
                # This individual publication is admitted here. Ordinary base
                # notification delivery may finish after concurrent invalidation.
            action()

        _run_disposal_steps(
            # The state committed where it was stored (R15.2).
            lambda: publish(lambda: _notify_committed(self, "state")),
            lambda: publish(self._load_command.raise_can_execute_changed),
            lambda: publish(self._reload_command.raise_can_execute_changed),
            lambda: publish(self._cancel_command.raise_can_execute_changed),
        )

    def _cleanup(self, value: T) -> None:
        if self._cleanup_value is None:
            return
        try:
            self._cleanup_value(value)
        except BaseException:
            pass

    def _on_dispose(self) -> None:
        with self._resource_gate:
            if self._resource_disposed:
                return
            self._resource_disposed = True
            self._operation_identity += 1
            operation = self._operation
            self._operation = None
            accepted = _value_of(self._stable_state)
            self._stable_state = AsyncResourceIdle()
        steps: list[Callable[[], None]] = []
        if operation is not None:
            steps.append(lambda: self._cancel_operation(operation))
        steps.extend(
            (
                self._load_command.cancel,
                self._reload_command.cancel,
                self._load_command.dispose,
                self._reload_command.dispose,
                self._cancel_command.dispose,
            )
        )
        if isinstance(accepted, _PresentValue):
            steps.append(lambda: self._cleanup(accepted.value))
        _run_disposal_steps(*steps)
