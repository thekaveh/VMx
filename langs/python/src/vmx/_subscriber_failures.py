"""Shared subscriber-failure delivery for the library channels.

A failing subscriber does not stop the delivery to the other subscribers and
does not detach a subscription. A call-fed delivery re-raises the first
failure after every subscriber has run; a stream-fed delivery logs it. See
spec/03-messages.md §3.6 and ADR-0191.
"""

from __future__ import annotations

import logging
from collections.abc import Callable, Sequence
from functools import partial
from typing import TypeVar

import reactivex as rx
from reactivex import Observable, abc
from reactivex.subject import BehaviorSubject, Subject

from vmx._first_failure import run_every_step

T = TypeVar("T")


def _deliver_each(
    observers: Sequence[abc.ObserverBase[T]],
    deliver: Callable[[abc.ObserverBase[T]], None],
) -> None:
    """Deliver to each observer in turn, then re-raise the first failure.

    This is the call-fed route (spec/03 §3.6 rule 5). It catches
    ``BaseException``, as ADR-0171 and ``run_every_step`` do, because it
    re-raises the failure: a ``KeyboardInterrupt`` still reaches the caller,
    after the later observers have run. ``isolated()`` catches only
    ``Exception``, because it logs and drops the failure, and it must not drop
    a control-flow exception.
    """
    run_every_step(*(partial(deliver, observer) for observer in observers))


class FanOutSubject(Subject[T]):
    """A ``Subject`` that reaches every observer even when one of them raises.

    reactivex's ``Subject`` stops at the first raising observer. This subject
    delivers each value, and the completion, to every observer of a snapshot,
    then re-raises the first failure. No observer is detached.
    """

    def _on_next_core(self, value: T) -> None:
        with self.lock:
            observers = self.observers.copy()
        _deliver_each(observers, lambda observer: observer.on_next(value))

    def _on_completed_core(self) -> None:
        with self.lock:
            observers = self.observers.copy()
            self.observers.clear()
        _deliver_each(observers, lambda observer: observer.on_completed())


class FanOutBehaviorSubject(BehaviorSubject[T]):
    """A ``BehaviorSubject`` with the delivery rules of :class:`FanOutSubject`."""

    def _on_next_core(self, value: T) -> None:
        with self.lock:
            observers = self.observers.copy()
            self.value = value
        _deliver_each(observers, lambda observer: observer.on_next(value))

    def _on_completed_core(self) -> None:
        with self.lock:
            observers = self.observers.copy()
            self.observers.clear()
        _deliver_each(observers, lambda observer: observer.on_completed())


def log_stream_fed_failure(logger: logging.Logger, channel: str, msg: str, *args: object) -> None:
    """Log a stream-fed subscriber failure with a stable ``vmx_channel`` (ADR-0279).

    Call it only inside an ``except Exception`` block, so ``exc_info`` is the
    failure (spec/03 §3.6 rule 4).
    """
    logger.exception(msg, *args, extra={"vmx_channel": channel})


def isolated(
    source: Observable[T],
    logger: logging.Logger,
    channel: str,
    *,
    isolate_completion: bool = False,
) -> Observable[T]:
    """Wrap each subscriber of *source* so that its failure is logged, not raised.

    This is the stream-fed route (spec/03 §3.6 rule 4), as in
    ``MessageHub.messages`` (``HUB-007``). The failure never reaches the
    upstream publisher, and the subscriber stays attached. The returned
    observable also hides the identity of *source*.

    ``on_next`` failures are always isolated. ``on_completed`` failures are
    isolated only when *isolate_completion* is true: spec/03 §3.6 rule 1 says
    completion follows the same rule, and a channel that must reach every
    subscriber on completion (``ModalVM.dismissed``, DIA-015) passes it.
    """

    def subscribe(
        observer: abc.ObserverBase[T],
        scheduler: abc.SchedulerBase | None = None,
    ) -> abc.DisposableBase:
        def on_next(value: T) -> None:
            try:
                observer.on_next(value)
            except Exception:
                log_stream_fed_failure(
                    logger, channel, "%s subscriber raised; isolating per ADR-0191", channel
                )

        def on_completed() -> None:
            if not isolate_completion:
                observer.on_completed()
                return
            try:
                observer.on_completed()
            except Exception:
                log_stream_fed_failure(
                    logger, channel, "%s subscriber raised; isolating per ADR-0191", channel
                )

        return source.subscribe(
            on_next=on_next,
            on_error=observer.on_error,
            on_completed=on_completed,
            scheduler=scheduler,
        )

    return rx.create(subscribe)
