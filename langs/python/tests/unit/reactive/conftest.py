"""Isolation of the reactive graph tests (R9.1, R19.13).

The graph and its development override are process-wide. After each test the
override is reset, and the graph must be idle: no epoch, settle, drain, flush,
frame or scope open, and nothing bound or queued. A test that leaves it busy
fails, and the graph is reset so that no later test depends on it.
"""

from __future__ import annotations

from collections.abc import Iterator

import pytest

from vmx._reactive import graph
from vmx._reactive.development import set_development_diagnostics


def _busy() -> list[str]:
    g = graph._graph
    state = graph._local
    checks = {
        "epoch": g.epoch is not None,
        "settling": g.settling,
        "epoch owner": g.epoch_owner_set,
        "drain owner": g.drain_owner is not None,
        "draining": g.draining,
        "queue": bool(g.queue) or g.head != 0,
        "queued announcements": bool(g.queued_announcements),
        "flush": g.flush_depth != 0,
        "drain counts": g.drain_counts is not None or g.drain_overflow is not None,
        "frame": state.tracker is not None,
        "evaluation": state.evaluation_depth != 0,
        "scope": state.change_depth != 0 or state.scope_task is not None,
    }
    return [name for name, busy in checks.items() if busy]


@pytest.fixture(autouse=True)
def _idle_graph() -> Iterator[None]:
    yield
    set_development_diagnostics(None)
    busy = _busy()
    # Marked nodes may wait for the next settle (a read outside a settle that changes a node
    # marks its dependents); they belong to this test's nodes, so they are dropped here.
    graph._graph.pending_derived.clear()
    if busy:
        graph._graph.__init__()  # type: ignore[misc]
        graph._local.__init__()  # type: ignore[misc]
    assert not busy, f"the reactive graph is left busy: {busy}"
