"""Keyed resources of a view-model (proposal phase 7: R14, ADR-0238).

The bodies of ``_keyed_resource`` and ``_follow_key`` of ``ComponentVMBase`` and
the keyed driver that both install: a constructed-kind reaction that loads,
reloads and cancels an ``AsyncResourceVM`` by the key and the enable that it
evaluates. The resource itself keeps spec/23 (R14.5).

The driver is a reaction, so it is installed only while native tracking is on:
with it off, ``_follow_key`` returns an inert handle and ``_keyed_resource``
builds and registers the resource without a driver.

The start window. An intent of the resource is a coroutine, so a start of the
driver is scheduled (``AsyncResourceVM._start_for_driver``) and the resource
enters Loading only when that coroutine runs. A start that waits counts as a
load in flight: a disable cancels it, a key change schedules no second one, and
when it runs it reads the current key, and does nothing when that key's data is
loaded or loading.
"""

from __future__ import annotations

import asyncio
import operator
from collections.abc import Awaitable, Callable
from concurrent.futures import Future
from typing import TYPE_CHECKING, Any, NamedTuple, TypeVar

from vmx._late_subscription import completes_after_dispose
from vmx._reactive.diagnostics import note_equal_key
from vmx._reactive.graph import (
    Equality,
    _report_stream_fed,
    assert_writable,
    compare_values,
    on_drain,
    run_frame,
    untracked,
)
from vmx._reactive.reactions import Handle, Reaction, register
from vmx.state.async_resource_vm import (
    AsyncResourceRetention,
    AsyncResourceStatus,
    AsyncResourceVM,
)

if TYPE_CHECKING:
    from vmx._reactive.registration import VMState
    from vmx.components.base import ComponentVMBase

K = TypeVar("K")
T = TypeVar("T")

#: No key yet; it differs from every key (R14.3).
_UNSET: Any = object()


class DriverOptions(NamedTuple):
    """What ``_keyed_resource`` and ``_follow_key`` share (R14.3, R14.4, R14.6, §4.4)."""

    key: Callable[[], Any]
    #: ``None`` is always enabled.
    enabled: Callable[[], bool] | None
    #: Rule 1: a resource that never started a load loads at the enable.
    auto_load: bool
    #: Rule 3: a disable cancels a load in flight.
    cancel_when_disabled: bool
    #: R14.6: rule 1 loads again from Error.
    retry_on_enable: bool
    #: R14.6: a first load that rule 3 cancels is marked outdated.
    resume_cancelled_first_load: bool
    equals: Callable[[Any, Any], bool] | None


class _Start:
    """One scheduled start of the driver, until it entered Loading or ended."""

    __slots__ = ("cancelled", "task")

    def __init__(self) -> None:
        self.task: asyncio.Task[None] | Future[None] | None = None
        self.cancelled = False

    def cancel(self) -> None:
        self.cancelled = True
        if self.task is not None:
            self.task.cancel()


class KeyedDriver(Reaction):
    """The keyed driver of one resource (R14.3, R14.4)."""

    def __init__(
        self, owner: VMState, resource: AsyncResourceVM[Any], options: DriverOptions
    ) -> None:
        super().__init__(owner, "keyedDriver")
        self._resource = resource
        self._auto_load = options.auto_load
        self._cancel_when_disabled = options.cancel_when_disabled
        self._retry_on_enable = options.retry_on_enable
        self._resume_cancelled_first_load = options.resume_cancelled_first_load
        self._key: Callable[[], Any] | None = options.key
        self._enabled = options.enabled
        self._equals: Equality = options.equals or operator.eq
        #: The key of the last load that entered Loading, whoever started it.
        self._started_key: Any = _UNSET
        #: The key of the last evaluation whose ``key()`` returned (rule 6).
        self._last_key: Any = _UNSET
        #: The resource entered Loading once, or was not Idle at the installation.
        self._started_before = self._status() is not AsyncResourceStatus.IDLE
        #: A disable cancelled a load in flight; the next Loading entry clears it.
        self._outdated = False
        #: The load in flight entered Loading while the resource had not started before (R14.6).
        self._first_load = False
        #: The effective enable E.
        self._effective = False
        self._key_failed = False
        self._enabled_failed = False
        #: The start that is scheduled and did not run yet.
        self._pending: _Start | None = None
        #: The start whose intent runs, until the resource enters Loading for it.
        self._running: _Start | None = None
        #: The operation whose key the loader reported.
        self._noted_operation: int | None = None
        # The local surface itself: property_changed would activate the resource (R4.2 b).
        surface = completes_after_dispose(resource._property_changed_subject)
        self._observation = surface.subscribe(self._changed)

    def _status(self) -> AsyncResourceStatus:
        # No frame records here: the rules, the deliveries and the scheduled start run untracked.
        return self._resource.state.status

    # ── The Loading entries (R14.3) ──────────────────────────────────────────

    def _changed(self, name: str) -> None:
        if name == "state" and self._status() is AsyncResourceStatus.LOADING:
            self._loading_entered()

    def _loading_entered(self) -> None:
        running, self._running = self._running, None
        if running is not None and running.cancelled:
            # A disable came after the intent began, so its marks stay.
            self._resource.cancel()
            return
        # This load has the current key, so a start that waits has nothing left to do.
        self._pending = None
        self._first_load = not self._started_before
        self._started_before = True
        self._outdated = False
        if self._noted_operation == self._resource._operation_identity:
            return  # An eager loader ran before this entry and reported its key.
        key = self._read_key()
        if key is not _UNSET:
            self._started_key = key

    def _read_key(self) -> Any:
        """``key()``; ``_UNSET`` when it raises or the driver was removed (rule 6)."""
        key = self._key
        if key is None:
            return _UNSET
        try:
            return key()
        except Exception:
            return _UNSET

    def note_load_key(self, key: Any) -> None:
        """The loader of a keyed resource reports the exact key of its load (R14.1, R14.3)."""
        self._started_key = key
        self._noted_operation = self._resource._operation_identity

    # ── The reaction (R12.1, R14.4) ──────────────────────────────────────────

    def first_run(self) -> None:
        self.body()

    def body(self) -> None:
        """Rule 1 when E turns true, rule 2 while it stays true, rule 3 when it turns false.

        A key change while E is false is not remembered (rule 4).
        """
        enabled, key = self._select()
        was, self._effective = self._effective, enabled
        if enabled and not was:
            self._enable(key)
        elif enabled:
            # The latest start wins (spec/23 §6).
            if self._started_before and self._differs(key):
                self._start_load(key)
        elif was:
            self._disable()

    def tear_down(self) -> None:
        """Rule 3 at the driver's stop (R13.2 step 3, R13.3 step 2, R12.10)."""
        if self._effective:
            self._effective = False
            on_drain(self._disable)

    def drop_functions(self) -> None:
        self._key = self._enabled = None
        self._equals = operator.eq
        self._started_key = self._last_key = _UNSET
        self._observation.dispose()

    def _select(self) -> tuple[bool, Any]:
        """E and the key, evaluated in the driver's frame (R14.3).

        A raising ``enabled()`` reads as false, and a raising ``key()`` keeps
        the last key; each is reported once until it returns again (rule 6).
        Without any key yet, E is false.
        """
        enabled, key = self._enabled, self._key
        assert key is not None
        read_key = key
        enabled_error: Exception | None = None
        key_error: Exception | None = None
        on = True

        def evaluate() -> None:
            nonlocal enabled_error, key_error, on
            if enabled is not None:
                try:
                    on = bool(enabled())
                except Exception as error:
                    on, enabled_error = False, error
            try:
                self._last_key = read_key()
            except Exception as error:
                key_error = error

        run_frame(self, evaluate, evaluation=True)
        if enabled_error is not None and not self._enabled_failed:
            _report_stream_fed(enabled_error, "enabled() of %s raised", self.key)
        if key_error is not None and not self._key_failed:
            _report_stream_fed(key_error, "key() of %s raised", self.key)
        self._enabled_failed = enabled_error is not None
        self._key_failed = key_error is not None
        return on and self._last_key is not _UNSET, self._last_key

    def _differs(self, key: Any) -> bool:
        if self._started_key is _UNSET:
            return True
        try:
            return not compare_values(self._equals, self._started_key, key)
        except Exception as error:
            # The default equality raised; that counts as "not equal" (R16.11).
            _report_stream_fed(error, "the key equality of %s raised", self.key)
            return True

    def _enable(self, key: Any) -> None:
        """Rule 1, with ``retry_on_enable`` (R14.6)."""
        if not self._started_before:
            if self._auto_load:
                self._start_load()
            return
        retry = self._retry_on_enable and self._status() is AsyncResourceStatus.ERROR
        if self._outdated or retry:
            self._start_load()
        elif self._differs(key):
            self._start_load(key)

    def _disable(self) -> None:
        """Rule 3, with ``resume_cancelled_first_load`` (R14.6).

        The marks are set before the cancel, so a load that enters Loading while
        the cancel publishes clears them.
        """
        if not self._cancel_when_disabled:
            return
        starts = [start for start in (self._pending, self._running) if start is not None]
        self._pending = None
        if not starts and self._status() is not AsyncResourceStatus.LOADING:
            return
        first = not self._started_before if starts else self._first_load
        if first and not self._resume_cancelled_first_load:
            self._started_before = False
        else:
            self._outdated = True
        for start in starts:
            start.cancel()
        self._resource.cancel()

    # ── The start (R14.4 rule 5) ─────────────────────────────────────────────

    def _start_load(self, key: Any = _UNSET) -> None:
        """Schedule a load, unless one waits already: that one reads the key when it runs.

        *key* is given when only its difference from the started key starts the
        load. Development reports two keys with the same structure (R19.8).
        """
        if key is not _UNSET and self._started_key is not _UNSET:
            note_equal_key(self.state, self._started_key, key, self._equals is operator.eq)
        if self._pending is not None:
            return
        start = self._pending = _Start()
        start.task = self._resource._start_for_driver(
            lambda: self._begin(start), lambda: self._end(start)
        )

    def _begin(self, start: _Start) -> bool:
        """The scheduled start runs now; False when it has nothing to load.

        It runs on the event loop, so it takes the drain, where the rules run (R18.1).
        """
        return on_drain(lambda: self._take_start(start))

    def _take_start(self, start: _Start) -> bool:
        if self._pending is not start:
            return False
        self._pending = None
        if not self._outdated and self._status() in _CURRENT:
            key = self._read_key()
            if key is not _UNSET and not self._differs(key):
                return False
        self._running = start
        return True

    def _end(self, start: _Start) -> None:
        """The start ended, or was cancelled before it ran; it leaves nothing behind."""
        if self._pending is start:
            self._pending = None
        if self._running is start:
            self._running = None


#: The states whose key is the started key: its data is loaded or loading.
_CURRENT = (AsyncResourceStatus.LOADING, AsyncResourceStatus.READY)


# ── The helpers (R14.1, R14.2, §4.4) ─────────────────────────────────────────


def keyed_resource(
    vm: ComponentVMBase,
    load: Callable[[K], Awaitable[T]],
    options: DriverOptions,
    name: str | None,
    retention: AsyncResourceRetention | None,
    cleanup_value: Callable[[T], None] | None,
) -> AsyncResourceVM[T]:
    assert_writable("_keyed_resource()")
    driver: KeyedDriver | None = None

    def loader() -> Awaitable[T]:
        start_key: K = untracked(options.key)
        if driver is not None:
            driver.note_load_key(start_key)
        return load(start_key)

    def build() -> AsyncResourceVM[T]:
        resource: AsyncResourceVM[T] = vm._member(
            AsyncResourceVM,
            name=f"{vm.name}:resource" if name is None else name,
            loader=loader,
            retention=retention or AsyncResourceRetention.DISCARD_PREVIOUS,
            cleanup_value=cleanup_value,
        )

        def make(state: VMState) -> KeyedDriver:
            nonlocal driver
            driver = KeyedDriver(state, resource, options)
            return driver

        register(vm, "_keyed_resource()", make)
        return resource

    return untracked(build)


def follow_key(
    vm: ComponentVMBase, resource: AsyncResourceVM[Any], options: DriverOptions
) -> Handle:
    if not isinstance(resource, AsyncResourceVM):
        raise TypeError(f"_follow_key() needs an AsyncResourceVM, not {type(resource).__name__}")
    return register(vm, "_follow_key()", lambda state: KeyedDriver(state, resource, options))
