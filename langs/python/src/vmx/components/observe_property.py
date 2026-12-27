"""Typed value stream of one view-model property (spec chapter 05 §2.4, ADR-0335).

``observe_property`` reads the VM-local ``property_changed`` surface (chapter 05
§2.1), not the message hub. Each subscription first emits the property's current
value, then each value that differs from the one before it.
"""

from __future__ import annotations

from collections import deque
from collections.abc import Callable
from functools import partial
from threading import RLock
from typing import TYPE_CHECKING, Any, TypeVar, overload

import reactivex as rx
from reactivex.abc import DisposableBase, ObserverBase, SchedulerBase
from reactivex.disposable import Disposable

from vmx.lifecycle.status import ConstructionStatus

if TYPE_CHECKING:
    from vmx.components.protocols import ComponentVMProto

TSource = TypeVar("TSource", bound="ComponentVMProto")
TValue = TypeVar("TValue")


class _PropertySubscription:
    """One subscription of a typed property stream (spec/05 §2.4 rule 8).

    A read is accepted only if no other read was accepted since it began; else the
    property is read again. Each accepted read therefore began after the one before
    it ended, so the values are queued in the order in which the property had them.
    One thread at a time delivers the queue. ``_lock`` guards the state, and it is
    not held while the getter, the equality or the observer runs.
    """

    def __init__(
        self,
        source: ComponentVMProto,
        property_name: str,
        read: Callable[[Any], Any],
        equal: Callable[[Any, Any], bool],
        observer: ObserverBase[Any],
    ) -> None:
        self._source = source
        self._property_name = property_name
        self._read = read
        self._equal = equal
        self._observer = observer
        self._upstream: DisposableBase | None = None
        self._lock = RLock()
        #: The value of the last accepted read that changed it, once ``_established``.
        self._baseline: Any = None
        self._established = False
        #: Counts the accepted reads.
        self._accepted = 0
        #: Notifications whose read is not finished.
        self._reading = 0
        #: The property was announced before the baseline was read.
        self._announced_early = False
        self._queue: deque[Any] = deque()
        self._delivering = False
        #: The source completed during a read, so the stream completes after its value.
        self._completing = False
        #: The stream takes no more values. ``_terminal`` runs after the queued ones.
        self._ended = False
        self._terminal: Callable[[], None] | None = None

    def start(self) -> None:
        """Attach, then read the property and deliver the baseline."""
        # Attach before the first read, so a change made during it is not lost.
        self._upstream = self._source.property_changed.subscribe(
            on_next=self._on_name, on_error=self._fail, on_completed=self._on_completed
        )
        if self._ended:
            self._upstream.dispose()
            return
        try:
            value = self._read(self._source)
        except Exception as error:
            self._fail(error)
            return
        with self._lock:
            if self._ended:
                return
            self._baseline = value
            self._established = True
            self._queue.append(value)
            self._delivering = True
            if self._announced_early:
                self._reading += 1
        self._deliver()
        if self._announced_early:
            self._read_change()

    def dispose(self) -> None:
        with self._lock:
            self._ended = True
            self._terminal = None
            self._queue.clear()
        self._detach()

    def _on_name(self, name: object) -> None:
        if name != self._property_name:
            return
        with self._lock:
            if not self._established:
                self._announced_early = True
                return
            self._reading += 1
        self._read_change()

    def _on_completed(self) -> None:
        with self._lock:
            if self._reading:
                self._completing = True
                return
        self._end(self._observer.on_completed)

    def _fail(self, error: Exception) -> None:
        self._end(partial(self._observer.on_error, error))

    def _read_change(self) -> None:
        """Read the property for one notification, which ``_reading`` counts already."""
        while True:
            with self._lock:
                if self._ended:
                    return
                accepted, baseline = self._accepted, self._baseline
            try:
                value = self._read(self._source)
                differs = not self._equal(baseline, value)
            except Exception as error:
                self._fail(error)
                return
            with self._lock:
                if self._ended:
                    return
                if accepted != self._accepted:
                    continue
                self._accepted += 1
                if differs:
                    self._baseline = value
                    self._queue.append(value)
                self._reading -= 1
                if self._completing and not self._reading:
                    self._ended = True
                    self._terminal = self._observer.on_completed
                if self._delivering:
                    return
                self._delivering = True
            self._deliver()
            return

    def _end(self, terminal: Callable[[], None]) -> None:
        """Detach, and run *terminal* after the queued values."""
        with self._lock:
            if self._ended:
                return
            self._ended = True
            self._terminal = terminal
            claimed = not self._delivering
            self._delivering = True
        self._detach()
        if claimed:
            self._deliver()

    def _deliver(self) -> None:
        """Deliver the queued values, then the terminal. The caller claimed ``_delivering``."""
        while True:
            deliver: Callable[[], None]
            with self._lock:
                if self._queue:
                    deliver = partial(self._observer.on_next, self._queue.popleft())
                elif self._terminal is not None:
                    deliver, self._terminal = self._terminal, None
                else:
                    self._delivering = False
                    return
            try:
                deliver()
            except BaseException:
                self._delivering = False
                raise

    def _detach(self) -> None:
        if self._upstream is not None:
            self._upstream.dispose()


@overload
def observe_property(
    source: TSource,
    property_name: str,
    getter: Callable[[TSource], TValue],
    *,
    equality: Callable[[TValue, TValue], bool] | None = None,
) -> rx.Observable[TValue]: ...


@overload
def observe_property(
    source: TSource,
    property_name: str,
    getter: None = None,
    *,
    equality: Callable[[Any, Any], bool] | None = None,
) -> rx.Observable[Any]: ...


def observe_property(
    source: TSource,
    property_name: str,
    getter: Callable[[TSource], Any] | None = None,
    *,
    equality: Callable[[Any, Any], bool] | None = None,
) -> rx.Observable[Any]:
    """Return a cold stream of the value of *property_name* on *source*.

    Each subscription attaches to ``source.property_changed`` first, then reads
    the property and emits that value before ``subscribe`` returns. Afterwards
    it reads the property again for each notification named *property_name* and
    emits the value only when ``equality`` (default ``==``) reports a change.

    *getter* reads the value; without it the stream reads ``getattr(source,
    property_name)``. A getter or equality failure ends that subscription with
    an error. The stream completes when the source's disposal completes its
    ``property_changed``, and a subscription made after disposal completes at
    once with no value. Disposing the subscription detaches it; the helper
    registers nothing on the source.

    The property can change on more than one thread. A subscription delivers one
    value at a time and no older value after a newer one, and it can skip a value
    that a newer one replaced (rule 8, ADR-0478).
    """
    read: Callable[[TSource], Any] = (
        getter if getter is not None else (lambda vm: getattr(vm, property_name))
    )
    equal: Callable[[Any, Any], bool] = (lambda a, b: a == b) if equality is None else equality

    def subscribe(
        observer: ObserverBase[Any], scheduler: SchedulerBase | None = None
    ) -> DisposableBase:
        if source.status is ConstructionStatus.DISPOSED:
            observer.on_completed()
            return Disposable()

        subscription = _PropertySubscription(source, property_name, read, equal, observer)
        subscription.start()
        return Disposable(subscription.dispose)

    return rx.create(subscribe)
