"""Queue schedulers that hold scheduled work until a test runs it."""

from __future__ import annotations

import threading
from typing import Any, TypeVar

from reactivex import abc, typing
from reactivex.disposable import Disposable
from reactivex.scheduler.scheduler import Scheduler

_TState = TypeVar("_TState")


class QueueScheduler(Scheduler):
    """Queues each scheduled action until the test runs it.

    ``actions`` holds the queued callables in schedule order, so a test may
    also inspect or reorder it. A due time is ignored: the test decides when
    each action runs.
    """

    def __init__(self, *, lifo: bool = False, collect_errors: bool = False) -> None:
        self.actions: list[Any] = []
        self.errors: list[BaseException] = []
        self._lifo = lifo
        self._collect_errors = collect_errors
        self._lock = threading.Lock()

    def schedule(
        self, action: abc.ScheduledAction[_TState], state: _TState | None = None
    ) -> abc.DisposableBase:
        with self._lock:
            self.actions.append(action)
        return Disposable()

    def schedule_relative(
        self,
        duetime: typing.RelativeTime,
        action: abc.ScheduledAction[_TState],
        state: _TState | None = None,
    ) -> abc.DisposableBase:
        return self.schedule(action, state)

    def schedule_absolute(
        self,
        duetime: typing.AbsoluteTime,
        action: abc.ScheduledAction[_TState],
        state: _TState | None = None,
    ) -> abc.DisposableBase:
        return self.schedule(action, state)

    def run(self, index: int) -> None:
        """Runs the queued action at ``index``."""
        with self._lock:
            action = self.actions.pop(index)
        self._invoke(action)

    def run_first(self) -> None:
        self.run(0)

    def run_last(self) -> None:
        self.run(-1)

    def run_one(self) -> bool:
        """Runs the next action (the newest with ``lifo``); False when none is queued."""
        with self._lock:
            if not self.actions:
                return False
            action = self.actions.pop(-1 if self._lifo else 0)
        self._invoke(action)
        return True

    def run_all(self) -> None:
        """Runs actions until the queue is empty, including actions they schedule."""
        while self.run_one():
            pass

    def _invoke(self, action: Any) -> None:
        if not self._collect_errors:
            action(self, None)
            return
        try:
            action(self, None)
        except Exception as error:
            self.errors.append(error)
