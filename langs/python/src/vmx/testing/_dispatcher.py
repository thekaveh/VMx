"""Manual dispatcher: queued work runs only when a test flushes it."""

from __future__ import annotations

from reactivex.abc import SchedulerBase
from reactivex.scheduler import HistoricalScheduler


def _flush(scheduler: HistoricalScheduler) -> None:
    try:
        scheduler.start()
    except BaseException:
        # start() leaves the scheduler enabled when an item raises; reset it
        # so the next flush runs the items that are still queued.
        scheduler.stop()
        raise


class ManualDispatcher:
    """Dispatcher whose foreground and background queues run only on demand.

    Satisfies the ``Dispatcher`` protocol structurally.
    """

    def __init__(self) -> None:
        self._foreground: HistoricalScheduler = HistoricalScheduler()
        self._background: HistoricalScheduler = HistoricalScheduler()
        self._disposed = False

    @property
    def foreground(self) -> SchedulerBase:
        return self._foreground

    @property
    def background(self) -> SchedulerBase:
        return self._background

    def flush_foreground(self) -> None:
        """Run every queued foreground item, including delayed ones.

        If a queued item raises, the flush stops and re-raises; items still
        queued run on the next flush.
        """
        if not self._disposed:
            _flush(self._foreground)

    def flush_background(self) -> None:
        """Run every queued background item, including delayed ones.

        If a queued item raises, the flush stops and re-raises; items still
        queued run on the next flush.
        """
        if not self._disposed:
            _flush(self._background)

    def flush_all(self) -> None:
        """Run the foreground queue, then the background queue."""
        self.flush_foreground()
        self.flush_background()

    def dispose(self) -> None:
        """Stop running queued work. Calling it again does nothing."""
        self._disposed = True
