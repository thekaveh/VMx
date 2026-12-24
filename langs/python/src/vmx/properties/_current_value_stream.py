"""The stream behind ``DerivedProperty.values`` (spec/15 §4.3, ADR-0450)."""

from __future__ import annotations

import logging
import threading
from collections import deque
from collections.abc import Callable
from functools import partial
from typing import Generic, TypeVar

import reactivex as rx
from reactivex import Observable, abc
from reactivex.disposable import Disposable

from vmx._first_failure import run_every_step
from vmx._subscriber_failures import isolated, log_stream_fed_failure

T = TypeVar("T")


class _Inbox(Generic[T]):
    """One subscriber, with the values that it has not received yet."""

    __slots__ = ("busy", "completes", "observer", "pending")

    def __init__(self, observer: abc.ObserverBase[T], current: tuple[T, ...]) -> None:
        self.observer = observer
        self.pending: deque[T] = deque(current)
        self.completes = False
        #: True while a call delivers to the observer.
        self.busy = False


class CurrentValueStream(Generic[T]):
    """Replays the current value to each new subscriber, then delivers each later value.

    ``set`` puts a value into every inbox, and ``deliver`` empties the inboxes, so
    the property can deliver ``value_changed`` between them. An inbox is emptied
    by one call at a time, on any thread. A value that a subscriber stores during
    a delivery therefore arrives after the value that it handles, and no
    subscriber receives an older value last. A ``ReplaySubject`` cannot store a
    value without delivering it, so it either replays an old value inside
    ``value_changed`` or delivers a nested change out of order.
    """

    def __init__(self, logger: logging.Logger, channel: str) -> None:
        self._logger = logger
        self._channel = channel
        self._lock = threading.RLock()
        #: The current value; empty before the first value and once complete.
        self._current: tuple[T, ...] = ()
        #: Replaced and never changed in place, so a delivery can loop over it.
        self._inboxes: tuple[_Inbox[T], ...] = ()
        self._completed = False

    def observable(self) -> Observable[T]:
        """The read-only view: a failing subscriber is logged and stays attached."""
        return isolated(rx.create(self._subscribe), self._logger, self._channel)

    def set(self, value: T) -> None:
        """Store the current value and put it into every inbox. Call ``deliver`` after it."""
        with self._lock:
            # Kept until the lock is released: dropping a value can run application code.
            replaced, self._current = self._current, (value,)
            for inbox in self._inboxes:
                inbox.pending.append(value)
        del replaced

    def deliver(self) -> None:
        for inbox in self._inboxes:
            self._empty_logged(inbox)

    def complete(self) -> None:
        """Release the current value, deliver what the inboxes still hold, then complete.

        It re-raises the first failure of a completion after the last subscriber.
        """
        with self._lock:
            inboxes, self._inboxes = self._inboxes, ()
            replaced, self._current = self._current, ()
            self._completed = True
            for inbox in inboxes:
                inbox.completes = True
        del replaced
        run_every_step(*(partial(self._empty, inbox) for inbox in inboxes))

    def _subscribe(
        self, observer: abc.ObserverBase[T], scheduler: abc.SchedulerBase | None = None
    ) -> abc.DisposableBase:
        with self._lock:
            completed = self._completed
            inbox = _Inbox(observer, self._current)
            if not completed:
                self._inboxes = (*self._inboxes, inbox)
        if completed:
            observer.on_completed()
            return Disposable()
        self._empty_logged(inbox)
        return Disposable(partial(self._remove, inbox))

    def _remove(self, inbox: _Inbox[T]) -> None:
        with self._lock:
            self._inboxes = tuple(other for other in self._inboxes if other is not inbox)
            inbox.pending.clear()
            inbox.completes = False

    def _empty(self, inbox: _Inbox[T]) -> None:
        """Deliver what *inbox* holds, in order, unless another call already does."""
        while True:
            deliver: Callable[[], None]
            with self._lock:
                if inbox.busy:
                    return
                if inbox.pending:
                    deliver = partial(inbox.observer.on_next, inbox.pending.popleft())
                elif inbox.completes:
                    inbox.completes = False
                    deliver = inbox.observer.on_completed
                else:
                    return
                inbox.busy = True
            try:
                deliver()
            finally:
                inbox.busy = False

    def _empty_logged(self, inbox: _Inbox[T]) -> None:
        """As ``_empty``. A subscriber that disposed the owner completes here, and a
        failure of that completion must not reach the source (spec/03 §3.6)."""
        try:
            self._empty(inbox)
        except Exception:
            log_stream_fed_failure(
                self._logger,
                self._channel,
                "%s subscriber raised; isolating per ADR-0191",
                self._channel,
            )
