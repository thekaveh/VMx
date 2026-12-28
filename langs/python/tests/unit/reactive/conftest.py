"""Isolation of the reactive graph tests (R9.1, R19.13).

The graph and its development override are process-wide. After each test the
override is reset, and the graph must be idle: no epoch, settle, drain, flush,
frame, scope or library operation open, and nothing bound, deferred or queued.
A test that leaves it busy fails, and the graph is reset so that no later test
depends on it. The development diagnostics run their later tasks on a virtual
scheduler of each test. The ``native_tracking`` and ``tracked_predicates`` fixtures turn
the internal switches of phases 3 and 4 on for one test.
"""

from __future__ import annotations

from collections.abc import Iterator

import pytest
from reactivex.testing import TestScheduler

from vmx._reactive import command_tracking, diagnostics, gate, graph, native
from vmx._reactive.activation import activate
from vmx._reactive.development import set_development_diagnostics
from vmx.components.base import ComponentVMBase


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
        "drain counts": g.drain_counts is not None
        or g.drain_overflow is not None
        or g.drain_counts_open,
        "held drain owner": g.drain_owner_held,
        "frame": state.tracker is not None,
        "evaluation": state.evaluation_depth != 0,
        "scope": state.change_depth != 0 or state.scope_task is not None,
        "library operation": state.operation_depth != 0 or state.hold_depth != 0,
        "deferred natives": state.deferred_natives is not None,
        "emission": state.emission is not None,
        "settle": state.in_settle,
        "drain holder": gate.DRAIN.holder is not None,
        "refused drain": state.refused is not None,
    }
    return [name for name, busy in checks.items() if busy]


def _switch(enabled: bool) -> Iterator[None]:
    saved = native.active
    native._set_native_tracking(enabled)
    try:
        yield
    finally:
        native._set_native_tracking(saved)


@pytest.fixture
def native_tracking() -> Iterator[None]:
    """Turn the internal native-tracking switch on for one test, then restore it (#2129)."""
    yield from _switch(True)


@pytest.fixture
def native_tracking_off() -> Iterator[None]:
    """Turn the switch off for one test, also in a run that turns it on for the session."""
    yield from _switch(False)


def _predicate_switch(enabled: bool) -> Iterator[None]:
    saved = command_tracking._tracked_predicates_enabled()
    command_tracking._set_tracked_predicates(enabled)
    try:
        yield
    finally:
        command_tracking._set_tracked_predicates(saved)


@pytest.fixture
def tracked_predicates() -> Iterator[None]:
    """Turn the internal switch of tracked predicates on for one test, then restore it (#2139)."""
    yield from _predicate_switch(True)


@pytest.fixture
def tracked_predicates_off() -> Iterator[None]:
    """Turn it off for one test, also in a run that turns it on for the session."""
    yield from _predicate_switch(False)


class Reports(list[str]):
    """The development reports of one test; :meth:`advance` lets one later task pass (R19.12)."""

    def __init__(self, scheduler: TestScheduler) -> None:
        super().__init__()
        self.scheduler = scheduler
        self._activated: list[ComponentVMBase] = []

    def activate(self, vm: ComponentVMBase) -> None:
        """Activate *vm* and hold it: a waiting check keeps no view-model alive (R17.2)."""
        self._activated.append(vm)
        activate(vm)

    def advance(self) -> None:
        self.scheduler.advance_by(1)


@pytest.fixture(autouse=True)
def _virtual_diagnostics() -> Iterator[TestScheduler]:
    """A scheduler, a sink, a once memory and a waiting list of its own for each test (R19.12)."""
    scheduler = TestScheduler()
    saved, diagnostics._state = diagnostics._state, diagnostics._State()
    diagnostics.set_diagnostics_scheduler(scheduler)
    yield scheduler
    diagnostics._state = saved


@pytest.fixture
def reports(_virtual_diagnostics: TestScheduler) -> Reports:
    """The development diagnostics are on, and their reports reach this list."""
    reports = Reports(_virtual_diagnostics)
    diagnostics.set_report_sink(reports.append)
    set_development_diagnostics(True)
    return reports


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
