"""DerivedProperty — value derived from N source observables.

See spec/15-derived-properties.md and ADR-0011.
"""

from __future__ import annotations

import logging
from collections import deque
from collections.abc import Callable
from functools import partial
from threading import RLock
from typing import Generic, TypeVar, cast

import reactivex as rx
from reactivex import Observable, abc
from reactivex.internal.exceptions import DisposedException
from typing_extensions import deprecated

from vmx._disposal import _run_disposal_steps
from vmx._late_subscription import completes_after_dispose
from vmx._reactive import native as _native
from vmx._reactive.graph import ReactiveNode, untracked
from vmx._subscriber_failures import FanOutSubject, isolated, log_stream_fed_failure
from vmx.properties._current_value_stream import CurrentValueStream

_logger = logging.getLogger(__name__)

TValue = TypeVar("TValue")


def _guarded_map(
    project: Callable[..., TValue],
) -> Callable[[Observable[object]], Observable[TValue]]:
    """Map each value, but log a failing transform and drop only that value.

    The source stays subscribed, so the next value recomputes (spec/15 §4.2).
    The failure takes the stream-fed route (spec/03 §3.6 rule 4).
    """

    def operator(source: Observable[object]) -> Observable[TValue]:
        def subscribe(
            observer: abc.ObserverBase[TValue],
            scheduler: abc.SchedulerBase | None = None,
        ) -> abc.DisposableBase:
            def on_next(value: object) -> None:
                try:
                    # R5.8: a frame whose code makes the source emit does not
                    # record what the transform reads.
                    result = (
                        untracked(partial(project, value)) if _native.active else project(value)
                    )
                except Exception:
                    log_stream_fed_failure(
                        _logger,
                        "DerivedProperty.transform",
                        "DerivedProperty transform failed; the last value is kept",
                    )
                    return
                observer.on_next(result)

            return source.subscribe(
                on_next, observer.on_error, observer.on_completed, scheduler=scheduler
            )

        return rx.create(subscribe)

    return operator


def _on_source_error(error: Exception) -> None:
    """A failing source ends that source and keeps the last value (spec/15 §4.2)."""
    _logger.error(
        "DerivedProperty source failed; the last value is kept",
        exc_info=error,
        extra={"vmx_channel": "DerivedProperty.source"},
    )


class DerivedProperty(Generic[TValue]):
    """A read-only-or-read-write value computed from source observables."""

    # The native nodes that frames read, made on demand (vmx._reactive.native).
    _native_nodes: dict[str, ReactiveNode] | None = None

    def __init__(
        self,
        derived_stream: Observable[TValue],
        can_set: Callable[[TValue], bool] | None = None,
        set_action: Callable[[TValue], None] | None = None,
    ) -> None:
        self._value: TValue
        self._has_value = False
        self._changes: FanOutSubject[TValue] = FanOutSubject()
        self._values: CurrentValueStream[TValue] = CurrentValueStream(
            _logger, "DerivedProperty.values"
        )
        self._can_set = can_set
        self._set_action = set_action
        self._disposed = False
        # The changes that wait for delivery, in order. A change that a subscriber
        # causes while it receives a value waits here, so every subscriber receives
        # the values in order (ADR-0474, spec/15 §4.3). The lock orders a change from
        # another thread; it is never held while a value is delivered.
        self._lock = RLock()
        self._pending: deque[TValue] = deque()
        self._delivering = False

        def _store(v: TValue) -> None:
            first = not self._has_value
            if not first and v == self._value:
                return
            self._value = v
            self._has_value = True
            self._values.set(v)
            if _native.active:
                # The first value too: a reader of ``value`` that failed recovers.
                with _native.publication(self, "value"):
                    _publish(v, first)
                return
            _publish(v, first)

        def _publish(v: TValue, first: bool) -> None:
            try:
                # The first value is not a value_changed emission (DPROP-009).
                if not first:
                    self._send_change(v)
            finally:
                self._values.deliver()

        def _on_next(v: TValue) -> None:
            # value is a native node of registered reactive state (R15.1). The
            # source causes a new value, so a failure of the drain that follows
            # it does not reach that source.
            if _native.active:
                _native.mutate(None, partial(_store, v), stream_fed=True)
                return
            _store(v)

        self._subscription = derived_stream.subscribe(on_next=_on_next, on_error=_on_source_error)

    @property
    def value(self) -> TValue:
        # Also while there is no value: the first one then evaluates the reader again.
        if _native.active:
            _native.track_object(self, "value")
        if not self._has_value:
            raise RuntimeError("Derived property has no value yet — no source has emitted.")
        return self._value

    @property
    def value_changed(self) -> Observable[TValue]:
        # A failing subscriber is logged and stays attached; the failure never
        # reaches the source publisher (spec/03 §3.6, ADR-0191).
        return isolated(
            completes_after_dispose(self._changes), _logger, "DerivedProperty.value_changed"
        )

    @property
    def values(self) -> Observable[TValue]:
        """Replay the current value to each new subscriber, then deliver each later value.

        The first value is included, and each value arrives after its
        ``value_changed`` emission. The stream completes on ``dispose()``, and a
        later subscriber receives completion only (spec/15 §4.3, ADR-0450).
        """
        return self._values.observable()

    def can_set(self, value: TValue) -> bool:
        # A disposed property rejects writes (spec/15 §4).
        if self._disposed:
            return False
        return self._can_set(value) if self._can_set is not None else False

    def set_value(self, value: TValue) -> None:
        if _native.active:
            # The set action is user code, so its writes are announced as they happen.
            _native.run("set_value()", partial(self.__set_value, value))
            return
        self.__set_value(value)

    def __set_value(self, value: TValue) -> None:
        if not self.can_set(value):
            raise ValueError("can_set returned False for the given value")
        if self._set_action is not None:
            self._set_action(value)

    def dispose(self) -> None:
        if _native.active:
            _native.mutate("dispose()", self.__dispose)
            return
        self.__dispose()

    def _send_change(self, v: TValue) -> None:
        with self._lock:
            self._pending.append(v)
        self._deliver_pending()

    def _deliver_pending(self) -> None:
        """Deliver the waiting changes in order, unless another call already does."""
        while True:
            with self._lock:
                if self._delivering or not self._pending:
                    return
                self._delivering = True
                v = self._pending.popleft()
            try:
                self._changes.on_next(v)
            except DisposedException:
                # dispose() on another thread can dispose the subject while a value
                # is on its way here. The value is dropped, so the error does not
                # reach the source. The subscribers are isolated, so only the
                # subject raises here.
                pass
            finally:
                with self._lock:
                    self._delivering = False

    def __dispose(self) -> None:
        if self._disposed:
            return
        self._disposed = True
        # The changes that wait are dropped, so the stream completes once and no value
        # reaches a subscriber after disposal (ADR-0474 §2).
        with self._lock:
            self._pending.clear()
        if _native.active:
            _native.release_object(self)
        _run_disposal_steps(
            self._subscription.dispose,
            self._changes.on_completed,
            self._values.complete,
            self._changes.dispose,
        )


def from_sources(
    *sources: Observable[object],
    transform: Callable[..., TValue],
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Build a DerivedProperty from any number of source observables.

    The transform receives source values positionally, in source order.

    For 1-5 sources, prefer the typed-arity factories below (``from_one``,
    ``from_two``, ..., ``from_five``) which give mypy / IDEs precise per-source
    types for the transform's parameters. Use ``from_sources`` when the
    source count is dynamic or above 5.
    """
    if not sources:
        raise ValueError("At least one source is required")

    if len(sources) == 1:
        stream = sources[0].pipe(_guarded_map(transform))
    else:

        def _apply(values: object) -> TValue:
            # combine_latest emits a tuple of source values; cast keeps mypy
            # happy without an `assert isinstance` that would be stripped by
            # `python -O`.
            return transform(*cast(tuple[object, ...], values))

        stream = rx.combine_latest(*sources).pipe(_guarded_map(_apply))

    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


# ---------------------------------------------------------------------------
# Typed-arity factories (1..5) — parity with C# DerivedProperty.From<T1..Tn>
# and TS fromOne/fromTwo/.../fromFive (per ADR-0035 §2 DP2).
# ---------------------------------------------------------------------------

T1 = TypeVar("T1")
T2 = TypeVar("T2")
T3 = TypeVar("T3")
T4 = TypeVar("T4")
T5 = TypeVar("T5")


def from_one(
    source: Observable[T1],
    transform: Callable[[T1], TValue],
    *,
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Single-source typed factory. ``transform`` receives one ``T1`` value."""
    stream = source.pipe(_guarded_map(transform))
    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


def from_two(
    source1: Observable[T1],
    source2: Observable[T2],
    transform: Callable[[T1, T2], TValue],
    *,
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Two-source typed factory. ``transform`` receives ``(T1, T2)``."""

    def _apply(values: object) -> TValue:
        v1, v2 = cast(tuple[T1, T2], values)
        return transform(v1, v2)

    stream = rx.combine_latest(source1, source2).pipe(_guarded_map(_apply))
    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


def from_three(
    source1: Observable[T1],
    source2: Observable[T2],
    source3: Observable[T3],
    transform: Callable[[T1, T2, T3], TValue],
    *,
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Three-source typed factory. ``transform`` receives ``(T1, T2, T3)``."""

    def _apply(values: object) -> TValue:
        v1, v2, v3 = cast(tuple[T1, T2, T3], values)
        return transform(v1, v2, v3)

    stream = rx.combine_latest(source1, source2, source3).pipe(_guarded_map(_apply))
    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


def from_four(
    source1: Observable[T1],
    source2: Observable[T2],
    source3: Observable[T3],
    source4: Observable[T4],
    transform: Callable[[T1, T2, T3, T4], TValue],
    *,
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Four-source typed factory. ``transform`` receives ``(T1, T2, T3, T4)``."""

    def _apply(values: object) -> TValue:
        v1, v2, v3, v4 = cast(tuple[T1, T2, T3, T4], values)
        return transform(v1, v2, v3, v4)

    stream = rx.combine_latest(source1, source2, source3, source4).pipe(_guarded_map(_apply))
    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


def from_five(
    source1: Observable[T1],
    source2: Observable[T2],
    source3: Observable[T3],
    source4: Observable[T4],
    source5: Observable[T5],
    transform: Callable[[T1, T2, T3, T4, T5], TValue],
    *,
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Five-source typed factory. ``transform`` receives ``(T1, T2, T3, T4, T5)``."""

    def _apply(values: object) -> TValue:
        v1, v2, v3, v4, v5 = cast(tuple[T1, T2, T3, T4, T5], values)
        return transform(v1, v2, v3, v4, v5)

    # ``rx.combine_latest`` has typed overloads only for 2-4 sources;
    # 5+ sources fall through to a generic variadic at runtime. Cast the
    # input list to ``Observable[object]`` so mypy uses the variadic
    # signature; the type-safety guarantee is preserved by the typed
    # signature of ``from_five`` and the ``cast`` inside ``_apply``.
    sources_typed: list[Observable[object]] = [
        cast(Observable[object], source1),
        cast(Observable[object], source2),
        cast(Observable[object], source3),
        cast(Observable[object], source4),
        cast(Observable[object], source5),
    ]
    stream = rx.combine_latest(*sources_typed).pipe(_guarded_map(_apply))
    return DerivedProperty(stream, can_set=can_set, set_action=set_action)


@deprecated("from_many is deprecated; use from_sources (#1586).")
def from_many(
    *sources: Observable[object],
    transform: Callable[..., TValue],
    can_set: Callable[[TValue], bool] | None = None,
    set_action: Callable[[TValue], None] | None = None,
) -> DerivedProperty[TValue]:
    """Deprecated alias of :func:`from_sources`."""
    return from_sources(*sources, transform=transform, can_set=can_set, set_action=set_action)
