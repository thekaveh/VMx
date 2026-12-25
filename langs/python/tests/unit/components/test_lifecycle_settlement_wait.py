"""Lifecycle calls while a transition publishes its settled status (spec/02 §2.4).

A transition keeps its in-flight guard until its settled status is published.
In that window a call on the delivering thread is refused. A call on another
thread waits until the transition ended, and the state it then finds decides
it. The wait records in ``vmx._wait_for_graph.WAITS``, so a wait that would
close a cycle is refused. While the hook or the child walk still runs, every
call is refused at once (LIFE-008).
"""

from __future__ import annotations

import threading
import time
from collections.abc import Callable
from typing import Any

import pytest
from reactivex.scheduler import ImmediateScheduler

from tests.liveness import HANG_GUARD, join_thread, wait_event
from tests.schedulers import QueueScheduler
from tests.wait_graph_seams import wait_until_waiting
from vmx._wait_for_graph import WAITS
from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder
from vmx.lifecycle.exceptions import StatusTransitionError
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub

S = ConstructionStatus
_KINDS = ("inline", "background", "deferred")
_CONSTRUCT = ["CONSTRUCTING", "CONSTRUCTED"]
_DESTRUCT = ["DESTRUCTING", "DESTRUCTED"]


class _ForeignCall:
    """Run *action* on its own thread and keep its failure."""

    def __init__(self, action: Callable[[], object]) -> None:
        self.error: BaseException | None = None

        def run() -> None:
            try:
                action()
            except BaseException as error:
                self.error = error

        self._thread = threading.Thread(target=run, daemon=True)
        self._thread.start()

    @property
    def ident(self) -> int:
        return self._thread.ident or 0

    def waits(self) -> bool:
        """Return True once the call waits in the graph, or False once it returned."""
        deadline = time.monotonic() + HANG_GUARD
        while self._thread.is_alive():
            if WAITS.is_waiting_for_testing(self.ident):
                return True
            assert time.monotonic() < deadline, "the call neither waits nor returns"
            time.sleep(0.001)
        return False

    def join(self) -> None:
        join_thread(self._thread)
        assert not self._thread.is_alive(), "the call hangs"


class _Subject:
    """A VM whose transitions end inline, on the background, or after a child settles."""

    def __init__(self, kind: str, on_construct: Callable[[], None] | None = None) -> None:
        self.hub: MessageHub = MessageHub()
        self.background = QueueScheduler(collect_errors=True)
        self.statuses: list[str] = []
        self._on_status: Callable[[], None] | None = None
        dispatcher = RxDispatcher(ImmediateScheduler(), self.background)
        self.vm: Any
        if kind == "deferred":
            child = self._leaf("child", dispatcher, on_construct, background=True)
            self.vm = (
                CompositeVMBuilder[ComponentVM]()
                .name("vm")
                .services(self.hub, dispatcher)
                .children(lambda: [child])
                .build()
            )
        else:
            self.vm = self._leaf("vm", dispatcher, on_construct, background=kind == "background")
        self.hub.messages.subscribe(self._observe)

    def _leaf(
        self,
        name: str,
        dispatcher: RxDispatcher,
        on_construct: Callable[[], None] | None,
        *,
        background: bool,
    ) -> ComponentVM:
        builder = ComponentVMBuilder().name(name).services(self.hub, dispatcher)
        if on_construct is not None:
            builder = builder.on_construct(on_construct)
        return builder.background(background).build()

    def _observe(self, message: object) -> None:
        if isinstance(message, ConstructionStatusChangedMessage) and message.sender is self.vm:
            self.statuses.append(message.status.name)
            action = self._on_status
            if action is not None and message.status in (S.CONSTRUCTED, S.DESTRUCTED):
                self._on_status = None
                action()

    def settle(self, operation: str, during_delivery: Callable[[], None] | None = None) -> None:
        """Run *operation* to its end, and *during_delivery* while its status is delivered."""
        self._on_status = during_delivery
        getattr(self.vm, operation)()
        self.background.run_all()

    def finish(self, call: _ForeignCall) -> None:
        call.join()
        self.background.run_all()


# ---------------------------------------------------------------------------
# The delivering thread
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("kind", _KINDS)
@pytest.mark.parametrize(
    ("settles_by", "operation"),
    [("construct", "destruct"), ("construct", "reconstruct"), ("destruct", "construct")],
)
def test_a_reentrant_call_during_the_settled_delivery_is_refused(
    kind: str, settles_by: str, operation: str
) -> None:
    subject = _Subject(kind)
    if settles_by == "destruct":
        subject.settle("construct")
    errors: list[BaseException] = []

    def reenter() -> None:
        try:
            getattr(subject.vm, operation)()
        except BaseException as error:
            errors.append(error)

    subject.settle(settles_by, reenter)

    assert [type(error) for error in errors] == [StatusTransitionError]
    expected = _CONSTRUCT if settles_by == "construct" else _CONSTRUCT + _DESTRUCT
    assert subject.statuses == expected
    subject.settle(operation)  # The guard is clear once the call returned.
    assert len(subject.statuses) > len(expected)


@pytest.mark.parametrize("kind", _KINDS)
def test_a_reentrant_construct_during_the_constructed_delivery_changes_nothing(kind: str) -> None:
    subject = _Subject(kind)

    subject.settle("construct", subject.vm.construct)

    assert subject.statuses == _CONSTRUCT


# ---------------------------------------------------------------------------
# Another thread
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("kind", _KINDS)
@pytest.mark.parametrize(
    ("settles_by", "operation", "published"),
    [
        ("construct", "construct", []),
        ("construct", "destruct", _DESTRUCT),
        ("construct", "reconstruct", _DESTRUCT + _CONSTRUCT),
        ("destruct", "construct", _CONSTRUCT),
        ("destruct", "destruct", []),
    ],
)
def test_another_threads_call_waits_for_the_end_of_the_transition(
    kind: str, settles_by: str, operation: str, published: list[str]
) -> None:
    subject = _Subject(kind)
    if settles_by == "destruct":
        subject.settle("construct")
    calls: list[_ForeignCall] = []
    seen: list[tuple[bool, ConstructionStatus]] = []

    def call_from_another_thread() -> None:
        calls.append(_ForeignCall(getattr(subject.vm, operation)))
        seen.append((calls[0].waits(), subject.vm.status))

    subject.settle(settles_by, call_from_another_thread)
    subject.finish(calls[0])

    # The call waited, and changed no status before the transition ended.
    assert seen == [(True, S.CONSTRUCTED if settles_by == "construct" else S.DESTRUCTED)]
    assert calls[0].error is None
    before = _CONSTRUCT if settles_by == "construct" else _CONSTRUCT + _DESTRUCT
    assert subject.statuses == before + published


@pytest.mark.parametrize("kind", _KINDS)
def test_the_state_after_the_wait_refuses_an_illegal_call(kind: str) -> None:
    subject = _Subject(kind)
    subject.settle("construct")
    calls: list[_ForeignCall] = []
    waited: list[bool] = []

    def reconstruct_from_another_thread() -> None:
        calls.append(_ForeignCall(subject.vm.reconstruct))
        waited.append(calls[0].waits())

    subject.settle("destruct", reconstruct_from_another_thread)
    subject.finish(calls[0])

    assert waited == [True]
    assert type(calls[0].error) is StatusTransitionError
    assert subject.statuses == _CONSTRUCT + _DESTRUCT


@pytest.mark.parametrize("kind", _KINDS)
def test_another_thread_can_retry_after_a_rollback(kind: str) -> None:
    hook_runs: list[None] = []

    def fail_once() -> None:
        hook_runs.append(None)
        if len(hook_runs) == 1:
            raise ValueError("first construct")

    subject = _Subject(kind, fail_once)
    calls: list[_ForeignCall] = []
    waited: list[bool] = []

    def construct_from_another_thread() -> None:
        calls.append(_ForeignCall(subject.vm.construct))
        waited.append(calls[0].waits())

    if kind == "inline":
        with pytest.raises(ValueError, match="first construct"):
            subject.settle("construct", construct_from_another_thread)
    else:
        subject.settle("construct", construct_from_another_thread)
    subject.finish(calls[0])

    assert waited == [True]
    assert calls[0].error is None
    assert subject.statuses == ["CONSTRUCTING", "DESTRUCTED", *_CONSTRUCT]


def _composite_with_background_child(
    parent_hub: MessageHub | None = None,
) -> tuple[MessageHub, QueueScheduler, ComponentVM, Any]:
    """The child's hub, the background queue, the child and its composite."""
    hub: MessageHub = MessageHub()
    background = QueueScheduler()
    dispatcher = RxDispatcher(ImmediateScheduler(), background)
    child = ComponentVMBuilder().name("child").services(hub, dispatcher).background(True).build()
    parent = (
        CompositeVMBuilder[ComponentVM]()
        .name("parent")
        .services(parent_hub if parent_hub is not None else hub, dispatcher)
        .children(lambda: [child])
        .build()
    )
    return hub, background, child, parent


def test_a_parent_that_joined_the_transition_continues_before_the_waiting_call() -> None:
    hub, background, child, parent = _composite_with_background_child()
    calls: list[_ForeignCall] = []
    statuses: list[str] = []

    def observe(message: object) -> None:
        if not isinstance(message, ConstructionStatusChangedMessage):
            return
        statuses.append(f"{message.sender_name}:{message.status.name}")
        if statuses[-1] == "child:CONSTRUCTED":
            calls.append(_ForeignCall(child.destruct))
            calls[0].waits()

    hub.messages.subscribe(observe)
    parent.construct()
    background.run_all()
    calls[0].join()
    background.run_all()

    assert calls[0].error is None
    assert statuses.index("parent:CONSTRUCTED") < statuses.index("child:DESTRUCTING")
    assert parent.status is S.CONSTRUCTED
    assert child.status is S.DESTRUCTED


def test_another_threads_walk_waits_for_a_child_that_publishes_its_settled_status() -> None:
    # On its own hub, the parent publishes while the child's hub delivers.
    hub, background, child, parent = _composite_with_background_child(MessageHub())
    parent.construct()
    background.run_all()
    child.destruct()
    background.run_all()
    calls: list[_ForeignCall] = []
    waited: list[bool] = []

    def observe(message: object) -> None:
        if (
            isinstance(message, ConstructionStatusChangedMessage)
            and message.sender is child
            and message.status is S.CONSTRUCTED
        ):
            calls.append(_ForeignCall(parent.destruct))
            waited.append(calls[0].waits())

    hub.messages.subscribe(observe)
    child.construct()
    background.run_all()
    calls[0].join()
    background.run_all()

    assert waited == [True]
    assert calls[0].error is None
    assert child.status is S.DESTRUCTED
    assert parent.status is S.DESTRUCTED


# ---------------------------------------------------------------------------
# A transition that still runs
# ---------------------------------------------------------------------------


@pytest.mark.parametrize("operation", ["construct", "destruct", "reconstruct"])
@pytest.mark.parametrize("kind", _KINDS)
def test_another_threads_call_is_refused_at_once_while_the_transition_runs(
    kind: str, operation: str
) -> None:
    results: list[tuple[bool, type[object]]] = []

    def call_from_another_thread() -> None:
        call = _ForeignCall(getattr(subject.vm, operation))
        waited = call.waits()
        call.join()
        results.append((waited, type(call.error)))

    # The hook of the VM, or for "deferred" the hook of the child it waits for.
    subject = _Subject(kind, call_from_another_thread)
    subject.settle("construct")

    assert results == [(False, StatusTransitionError)]
    assert subject.statuses == _CONSTRUCT


@pytest.mark.parametrize("kind", _KINDS)
def test_another_threads_construct_is_refused_at_once_between_the_reconstruct_phases(
    kind: str,
) -> None:
    subject = _Subject(kind)
    subject.settle("construct")
    results: list[tuple[bool, type[object]]] = []

    def construct_from_another_thread() -> None:
        call = _ForeignCall(subject.vm.construct)
        waited = call.waits()
        call.join()
        results.append((waited, type(call.error)))

    subject.settle("reconstruct", construct_from_another_thread)

    assert results == [(False, StatusTransitionError)]
    assert subject.statuses == _CONSTRUCT + _DESTRUCT + _CONSTRUCT


# ---------------------------------------------------------------------------
# Wait-for cycles
# ---------------------------------------------------------------------------


def _probe(name: str) -> PropertyChangedMessage[None]:
    return PropertyChangedMessage.create(sender=None, sender_name="Probe", property_name=name)


@pytest.mark.parametrize("kind", _KINDS)
@pytest.mark.parametrize("call_waits_first", [False, True])
def test_a_wait_that_closes_a_cycle_is_refused(kind: str, call_waits_first: bool) -> None:
    """The delivering thread sends on a hub that the calling thread drains.

    When the send waits first, the call is refused. When the call waits first,
    the send is refused and queues its message for the calling thread's drain.
    """
    subject = _Subject(kind)
    other_hub: MessageHub = MessageHub()
    delivering = threading.get_ident()
    draining = threading.Event()
    pings: list[None] = []
    call_errors: list[BaseException] = []
    calls: list[_ForeignCall] = []

    def on_other_hub(message: object) -> None:
        assert isinstance(message, PropertyChangedMessage)
        if message.property_name == "ping":
            pings.append(None)
            return
        draining.set()
        if not call_waits_first:
            wait_until_waiting(delivering)
        try:
            subject.vm.destruct()
        except BaseException as error:
            call_errors.append(error)

    other_hub.messages.subscribe(on_other_hub)

    def deliver() -> None:
        calls.append(_ForeignCall(lambda: other_hub.send(_probe("call"))))
        assert wait_event(draining)
        if call_waits_first:
            assert calls[0].waits()
        other_hub.send(_probe("ping"))

    subject.settle("construct", deliver)
    subject.finish(calls[0])

    assert calls[0].error is None
    assert len(pings) == 1
    if call_waits_first:
        assert call_errors == []
        assert subject.statuses == _CONSTRUCT + _DESTRUCT
    else:
        assert [type(error) for error in call_errors] == [StatusTransitionError]
        assert subject.statuses == _CONSTRUCT


class _DeliveredElsewhere:
    """Thread D delivers the Constructed that thread T commits.

    D drains the VM's publications before T starts. T commits Constructed and
    is held before it waits for D. *deliver* then runs on D inside the delivery
    of Constructed. T goes on once ``release_t`` is set.
    """

    def __init__(self, monkeypatch: pytest.MonkeyPatch, deliver: Callable[[], None]) -> None:
        self.hub: MessageHub = MessageHub()
        self.vm = (
            ComponentVMBuilder().name("vm").services(self.hub, RxDispatcher.immediate()).build()
        )
        self.release_t = threading.Event()
        self._committed = threading.Event()
        self._constructor_known = threading.Event()
        self._constructor: _ForeignCall | None = None
        begin_wait = WAITS.try_begin_wait

        def holding_begin_wait(resource: object, caller: int) -> bool:
            if (
                self._constructor is not None
                and caller == self._constructor.ident
                and self.vm.status is S.CONSTRUCTED
                and not self._committed.is_set()
            ):
                self._committed.set()
                assert wait_event(self.release_t)
            return begin_wait(resource, caller=caller)

        monkeypatch.setattr(WAITS, "try_begin_wait", holding_begin_wait)

        def until_t_committed() -> None:
            assert wait_event(self._committed)

        def observe(message: object) -> None:
            assert isinstance(message, ConstructionStatusChangedMessage)
            if message.status is S.CONSTRUCTING:
                # Keeps D the drainer until T committed Constructed.
                self._drain(until_t_committed)
            elif message.status is S.CONSTRUCTED:
                deliver()

        self.hub.messages.subscribe(observe)

    def _drain(self, action: Callable[[], None]) -> None:
        with self.vm._lifecycle_lock:
            publication, should_drain = self.vm._enqueue_lifecycle_action_locked(action)
        self.vm._await_lifecycle_publication(publication, should_drain)

    def run(self) -> tuple[_ForeignCall, _ForeignCall]:
        """Start D and T; return their calls, D first."""

        def until_t_waits() -> None:
            assert wait_event(self._constructor_known)
            assert self._constructor is not None
            wait_until_waiting(self._constructor.ident)

        drainer = _ForeignCall(lambda: self._drain(until_t_waits))
        # T must find D as the drainer.
        deadline = time.monotonic() + HANG_GUARD
        while self.vm._lifecycle_drainer_thread != drainer.ident:
            assert time.monotonic() < deadline
            time.sleep(0.001)
        self._constructor = _ForeignCall(self.vm.construct)
        self._constructor_known.set()
        return drainer, self._constructor


def test_the_delivering_thread_is_refused_before_the_committing_thread_waits(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    errors: list[BaseException] = []

    def reenter() -> None:
        try:
            scenario.vm.destruct()
        except BaseException as error:
            errors.append(error)
        finally:
            scenario.release_t.set()

    scenario = _DeliveredElsewhere(monkeypatch, reenter)
    for call in scenario.run():
        call.join()
        assert call.error is None

    assert [type(error) for error in errors] == [StatusTransitionError]
    assert scenario.vm.status is S.CONSTRUCTED


def test_a_waiting_call_wakes_while_the_delivering_thread_waits_for_its_thread(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    """D waits for W's hub drain, W waits for T, and T's wait for D is refused.

    T then ends the transition and wakes W itself. A wake that T queued for D
    would never run.
    """
    other_hub: MessageHub = MessageHub()
    calls: list[_ForeignCall] = []
    call_waits = threading.Event()

    def on_other_hub(message: object) -> None:
        if isinstance(message, PropertyChangedMessage) and message.property_name == "call":
            scenario.vm.destruct()

    other_hub.messages.subscribe(on_other_hub)

    def send_to_the_waiting_thread() -> None:
        calls.append(_ForeignCall(lambda: other_hub.send(_probe("call"))))
        assert calls[0].waits()
        call_waits.set()
        other_hub.send(_probe("ping"))

    scenario = _DeliveredElsewhere(monkeypatch, send_to_the_waiting_thread)
    drainer, constructor = scenario.run()
    assert wait_event(call_waits)
    wait_until_waiting(drainer.ident)
    scenario.release_t.set()
    for call in (constructor, calls[0], drainer):
        call.join()
        assert call.error is None

    assert scenario.vm.status is S.DESTRUCTED
