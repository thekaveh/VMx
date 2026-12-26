"""The notifications that a wrapper command adds to its inner change streams.

One notification at disposal: see spec/04-commands.md §8.4. TypeScript
``disposalSignal.ts`` is the counterpart. A ``DecoratorCommand`` also raises for
its own tracked predicate (R10.8).
"""

from __future__ import annotations

import weakref
from collections.abc import Callable
from functools import partial

import reactivex as rx
from reactivex import Observable, abc
from reactivex.disposable import CompositeDisposable

from vmx._disposal import _run_disposal_steps
from vmx._reactive import command_tracking as _tracked
from vmx._reactive.command_tracking import CommandTracking
from vmx._reactive.graph import is_tracking, untracked
from vmx._subscriber_failures import FanOutSubject


class DisposalSignal:
    """The change stream of one wrapper command (spec/04 §8.4; R10.7, R10.8).

    *source* returns the change stream of the inner commands.
    """

    def __init__(self, label: str, source: Callable[[], Observable[None]]) -> None:
        self._source = source
        self._subject: FanOutSubject[None] = FanOutSubject()
        self.tracking = CommandTracking(label, self.raise_)
        self._following: abc.DisposableBase | None = None

    @property
    def changes(self) -> Observable[None]:
        """The inner change stream in full, plus this wrapper's own notifications.

        The inner completion, such as the one a disposed ``AsyncRelayCommand``
        sends, still reaches the subscriber. A plain merge would hide it.
        While tracked predicates are on, each forwarded raise commits the
        wrapper's raise node before the subscriber runs (R15.2).
        """
        source = self._source()
        subject = self._subject
        tracking = self.tracking

        def subscribe(
            observer: abc.ObserverBase[None],
            scheduler: abc.SchedulerBase | None = None,
        ) -> abc.DisposableBase:
            def forward(value: None) -> None:
                if _tracked.active:
                    tracking.publish(partial(observer.on_next, value))
                else:
                    observer.on_next(value)

            inner = source.subscribe(
                forward, observer.on_error, observer.on_completed, scheduler=scheduler
            )
            signal = subject.subscribe(on_next=observer.on_next, scheduler=scheduler)
            return CompositeDisposable(inner, signal)

        return rx.create(subscribe)

    def record(self) -> None:
        """Record the wrapper's raise node in the running frame, if any (R10.7).

        The first record subscribes to :attr:`changes`, so an inner raise commits
        the node also when nothing else subscribes to the wrapper. The
        subscription ends with the wrapper.
        """
        if not is_tracking():
            return
        if self._following is None and not self.tracking.released:
            following = untracked(lambda: self.changes.subscribe(on_error=lambda _error: None))
            self._following = following
            weakref.finalize(self, following.dispose).atexit = False
        self.tracking.record()

    def raise_(self) -> None:
        """Notify every wrapper subscriber once: a decorator's own tracked raise (R10.8)."""
        if not self.tracking.released:
            self.tracking.publish(self._send)

    def _send(self) -> None:
        self._subject.on_next(None)

    def fire(self) -> None:
        """Notify every wrapper subscriber once, then complete the signal.

        Every subscriber runs even when one raises; the first failure is
        re-raised afterwards: command disposal is call-fed (spec/03 §3.6,
        ADR-0278). The subject is completed but not
        disposed, so a later subscription to the wrapper stream still works
        and receives no disposal value.
        """
        steps: list[Callable[[], None]] = [
            partial(self.tracking.release, self._send),
            self._subject.on_completed,
        ]
        if self._following is not None:
            steps.append(self._following.dispose)
        untracked(lambda: _run_disposal_steps(*steps))
