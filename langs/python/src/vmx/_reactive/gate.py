"""The drain of the process and the leaf lock of the graph (proposal phase 9: R18.1 to R18.3).

One thread at a time holds the drain. The holder commits writes, settles, delivers
the queue and stores what it evaluates; it can take the drain again. Another
thread waits for it, and records that wait in the wait-for graph (spec/03 §4.1).
A wait that would close a cycle is refused, and the caller goes on without the
drain (``graph.enter_drain``).

The drain is no lock around consumer code: its waits are recorded, so user code
that runs on the holder can wait for another thread. ``lock`` is the leaf lock of
the nodes, the edges and the queue. No user code and no other VMx lock is taken
under it, except the lock of the wait-for graph. It is re-entrant, because a
garbage collection inside it can run a finalizer that reads a node.
"""

from __future__ import annotations

import threading
from collections.abc import Callable

from vmx._wait_for_graph import WAITS


class _Drain:
    """The resource that the wait-for graph names, and its holder."""

    __slots__ = ("depth", "holder")

    def __init__(self) -> None:
        self.holder: int | None = None
        self.depth = 0


DRAIN = _Drain()
lock = threading.RLock()
_released = threading.Condition(lock)


def holds() -> bool:
    """True when this thread holds the drain."""
    return DRAIN.holder == threading.get_ident()


def try_acquire() -> bool:
    """Take the drain, or take it again, without a wait. False when another thread holds it."""
    caller = threading.get_ident()
    with lock:
        if DRAIN.holder is None:
            DRAIN.holder = caller
            WAITS.acquire(DRAIN, caller)
        elif DRAIN.holder != caller:
            return False
        DRAIN.depth += 1
        return True


def acquire() -> bool:
    """Take the drain, waiting for its holder. False when that wait would close a cycle."""
    caller = threading.get_ident()
    with lock:
        while not try_acquire():
            if not WAITS.try_begin_wait(DRAIN, caller):
                return False
            try:
                _released.wait()
            finally:
                WAITS.end_wait(caller)
        return True


def release(has_work: Callable[[], bool]) -> bool:
    """Give back one :func:`acquire`.

    False, with nothing given back, when it is the last one and *has_work*: the
    check and the release are one step, so no request of another thread is left.
    """
    with lock:
        if DRAIN.depth == 1 and has_work():
            return False
        DRAIN.depth -= 1
        if DRAIN.depth == 0:
            DRAIN.holder = None
            # Release before wake (spec/03 §4.1 rule 4).
            WAITS.release(DRAIN)
            _released.notify_all()
        return True
