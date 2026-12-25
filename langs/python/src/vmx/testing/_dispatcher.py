"""Manual dispatcher: queued work runs only when a test flushes it."""

from __future__ import annotations

from reactivex.abc import SchedulerBase
from reactivex.scheduler import HistoricalScheduler


class _CountingScheduler(HistoricalScheduler):
    """A ``HistoricalScheduler`` that reports how many live items wait in its queue."""

    @property
    def queued(self) -> int:
        # The scheduler has no public length, and a cancelled item stays in the
        # queue until a flush reaches it.
        with self._lock:
            return sum(1 for item, _ in self._queue.items if not item.is_cancelled())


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
        self._foreground = _CountingScheduler()
        self._background = _CountingScheduler()
        self._disposed = False

    @property
    def foreground(self) -> SchedulerBase:
        return self._foreground

    @property
    def background(self) -> SchedulerBase:
        return self._background

    @property
    def queued_count(self) -> int:
        """Items that wait in both queues.

        A delayed item counts, and a cancelled item does not. The count is 0
        after :meth:`dispose`.
        """
        return self.foreground_queued_count + self.background_queued_count

    @property
    def foreground_queued_count(self) -> int:
        """Items that wait in the foreground queue, counted as in :attr:`queued_count`."""
        return 0 if self._disposed else self._foreground.queued

    @property
    def background_queued_count(self) -> int:
        """Items that wait in the background queue, counted as in :attr:`queued_count`."""
        return 0 if self._disposed else self._background.queued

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
