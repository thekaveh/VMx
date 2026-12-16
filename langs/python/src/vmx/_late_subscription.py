"""Late subscriptions to a disposed subject complete (spec/01 §4, ADR-0310).

A VMx-owned stream is a sealed view of a subject that its owner completes and
disposes at teardown. A subscription made after that disposal receives
completion only: no value, no error, and no raise at the subscribe call. The
subject stays released.
"""

from __future__ import annotations

from typing import TypeVar

import reactivex as rx
from reactivex import abc
from reactivex.disposable import Disposable
from reactivex.internal.exceptions import DisposedException
from reactivex.subject import Subject

T = TypeVar("T")


def completes_after_dispose(subject: Subject[T]) -> rx.Observable[T]:
    """Return *subject* sealed: a subscription made after its disposal only completes."""

    def subscribe(
        observer: abc.ObserverBase[T], scheduler: abc.SchedulerBase | None = None
    ) -> abc.DisposableBase:
        if subject.is_disposed:
            observer.on_completed()
            return Disposable()

        def on_error(error: Exception) -> None:
            # reactivex turns a subscribe that finds the subject disposed (a dispose
            # on another thread after the check above) into an error notification,
            # not a raise. That case is completion too.
            if subject.is_disposed and isinstance(error, DisposedException):
                observer.on_completed()
            else:
                observer.on_error(error)

        return subject.subscribe(
            observer.on_next, on_error, observer.on_completed, scheduler=scheduler
        )

    return rx.create(subscribe)
