"""Process-wide event-loop runner for synchronous fire-and-forget entry points."""

from __future__ import annotations

import asyncio
from collections.abc import Callable, Coroutine
from concurrent.futures import Future
from threading import Event, Lock, Thread
from typing import Any, TypeVar

T = TypeVar("T")


class _BackgroundEventLoop:
    def __init__(self) -> None:
        self._start_lock = Lock()
        self._ready = Event()
        self._loop: asyncio.AbstractEventLoop | None = None
        self._thread: Thread | None = None

    def submit(self, coroutine: Coroutine[Any, Any, T]) -> Future[T]:
        loop = self._ensure_started()
        return asyncio.run_coroutine_threadsafe(coroutine, loop)

    def _ensure_started(self) -> asyncio.AbstractEventLoop:
        with self._start_lock:
            if self._thread is None:
                self._thread = Thread(
                    target=self._run,
                    name="vmx-asyncio-runner",
                    daemon=True,
                )
                self._thread.start()

        self._ready.wait()
        loop = self._loop
        if loop is None:  # pragma: no cover - ready is set after assignment
            raise RuntimeError("VMx background event loop failed to start")
        return loop

    def _run(self) -> None:
        loop = asyncio.new_event_loop()
        asyncio.set_event_loop(loop)
        self._loop = loop
        self._ready.set()
        loop.run_forever()


_BACKGROUND_EVENT_LOOP = _BackgroundEventLoop()


def submit_background(coroutine: Coroutine[Any, Any, T]) -> Future[T]:
    """Schedule *coroutine* on the VMx shared background loop and return its Future.

    Public as ``vmx.submit_background`` and ``vmx.services.submit_background``.
    The loop runs on the daemon thread ``vmx-asyncio-runner``. VMx starts it on
    first use and shares it with the no-loop fallbacks of
    ``AsyncRelayCommand.execute()``, ``ConfirmationDecoratorCommand.execute()``
    and ``FormVM.approve_command``. It lives for the rest of the process:
    neither VMx nor the application stops or closes it, and work still pending
    on it when the interpreter exits is dropped (ADR-0385).

    The coroutine always runs on that loop, also when the calling thread runs
    an event loop, and the call returns at once. The returned
    :class:`concurrent.futures.Future` carries the result, the exception or the
    cancellation, and ``Future.cancel()`` cancels the task on the loop. VMx does
    not deliver the result to a UI thread.

    Never call ``Future.result()`` on the ``vmx-asyncio-runner`` thread, for
    example inside a coroutine that runs on the shared loop: the loop would wait
    for itself. Await ``asyncio.wrap_future(future)`` there instead.
    """
    return _BACKGROUND_EVENT_LOOP.submit(coroutine)


class ScheduledRun:
    """Decide once whether an admitted, scheduled run starts or is released.

    A task cancelled before its first step never runs its body, so the body
    cannot clear the admission it inherited. The body calls :meth:`claim_start`
    first; the done callback or a failed schedule calls :meth:`claim_release`.
    Exactly one of the two claims succeeds, so the admission is released once.
    """

    __slots__ = ("_claimed", "_lock")

    def __init__(self) -> None:
        self._lock = Lock()
        self._claimed: str | None = None

    def claim_start(self) -> bool:
        """Return True when the run may start; False when it was released."""
        return self._claim("start")

    def claim_release(self) -> bool:
        """Return True when the caller must release an admission never started."""
        return self._claim("release")

    def _claim(self, claim: str) -> bool:
        with self._lock:
            if self._claimed is None:
                self._claimed = claim
            return self._claimed == claim


def post_to_loop(loop: asyncio.AbstractEventLoop, callback: Callable[[], None]) -> bool:
    """Enqueue even on a stopped owner; only confirmed closure rejects delivery."""
    try:
        loop.call_soon_threadsafe(callback)
    except RuntimeError:
        if not loop.is_closed():
            raise
        return False
    return True
