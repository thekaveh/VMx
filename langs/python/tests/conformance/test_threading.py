"""Conformance tests: THR-001..004.

Threading and scheduler dispatch — virtual-time coverage uses TestDispatcher /
TestScheduler, while THR-002 also exercises the real asyncio factory.

See spec/11-threading.md and spec/12-conformance.md §Threading.
"""

from __future__ import annotations

import threading
from typing import cast

import pytest
import reactivex.operators as ops
from reactivex.testing import TestScheduler

from tests.unit.helpers.real_asyncio_dispatcher import RunningAsyncioDispatcher
from tests.unit.helpers.test_dispatcher import TestDispatcher
from vmx.collections import CollectionChangedEvent
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.composite_vm import CompositeVM
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.services.message_hub import MessageHub

# ---------------------------------------------------------------------------
# THR-001 — PropertyChanged reaches an ObserveOn subscriber on the foreground scheduler
# ---------------------------------------------------------------------------


@pytest.mark.conformance("THR-001")
def test_THR_001_property_changed_observed_on_foreground_scheduler() -> None:
    """THR-001: hub.Messages filtered on PropertyChangedMessage with
    ObserveOn(dispatcher.Foreground) must buffer delivery until the foreground
    scheduler is advanced.

    Given  a modeled ComponentVMOf built with a TestDispatcher
    And    a subscriber using ObserveOn(dispatcher.foreground)
    When   vm.model = "b"
    Then   handler is not invoked before advancing the foreground scheduler
    And    handler is invoked after advancing by 1 tick
    """
    hub: MessageHub = MessageHub()
    dispatcher = TestDispatcher()
    vm: ComponentVMOf[str] = (
        ComponentVMOf[str].builder().name("vm1").services(hub, dispatcher).model("initial").build()
    )

    seen: list[PropertyChangedMessage[object]] = []
    sub = hub.messages.pipe(
        ops.filter(lambda m: isinstance(m, PropertyChangedMessage) and m.property_name == "model"),
        ops.observe_on(dispatcher.foreground),
    ).subscribe(lambda m: seen.append(cast(PropertyChangedMessage[object], m)))

    # Act: change the model — message is sent synchronously to the hub,
    # but ObserveOn(foreground) defers delivery to the foreground scheduler.
    vm.model = "new"

    # Before advancing the foreground scheduler, handler must not have fired.
    assert len(seen) == 0, "ObserveOn(foreground) must buffer delivery until the scheduler advances"

    # Advance by 1 tick to flush the queued delivery.
    dispatcher.foreground_scheduler.advance_by(1)

    assert len(seen) == 1
    assert seen[0].property_name == "model"

    sub.dispose()
    vm.dispose()


# ---------------------------------------------------------------------------
# THR-002 — Background construct dispatches on background scheduler
# ---------------------------------------------------------------------------


@pytest.mark.conformance("THR-002")
def test_THR_002_background_construct_dispatches_on_background_scheduler() -> None:
    """THR-002: with Background(True), construct() schedules the OnConstruct
    work on dispatcher.Background and returns immediately in the Constructing
    state. Advancing the background scheduler runs the hook; advancing the
    foreground scheduler then publishes completion.

    Python status: FULLY IMPLEMENTED.  _ComponentVMBase.construct() wires
    Background(True) dispatch: it emits Constructing synchronously, then
    schedules the remaining work on self._dispatcher.background.  The full
    assertion is therefore exercised.
    """
    hub: MessageHub = MessageHub()
    dispatcher = TestDispatcher()
    hook_runs: list[int] = []
    vm: ComponentVMOf[str] = (
        ComponentVMOf[str]
        .builder()
        .name("vm")
        .services(hub, dispatcher)
        .model("initial")
        .background(True)
        .on_construct(lambda: hook_runs.append(1))
        .build()
    )

    vm.construct()

    # construct() returns immediately; the VM is mid-transition (Constructing),
    # NOT yet in the terminal Constructed state, and the hook has not run.
    assert vm.status == ConstructionStatus.CONSTRUCTING, (
        "Background(True) means OnConstruct() and the final Constructed transition "
        "are scheduled on the background scheduler — only Constructing is emitted synchronously"
    )
    assert hook_runs == [], (
        "construct() must not run the construct hook inline on the calling thread"
    )

    # Advance only the foreground scheduler. The hook is scheduled on background,
    # so it must still not have run.
    dispatcher.foreground_scheduler.advance_by(1)

    assert hook_runs == [], "advancing the foreground scheduler must not run the construct hook"
    assert vm.status == ConstructionStatus.CONSTRUCTING, (
        "advancing the foreground scheduler alone must not complete the construction"
    )

    # Advance the background scheduler so _on_construct runs; the terminal
    # Constructed emission is then marshalled onto the foreground scheduler
    # (VMX-025), so the VM is still mid-transition here.
    dispatcher.background_scheduler.advance_by(1)

    assert hook_runs == [1], (
        "advancing the background scheduler must run the construct hook exactly once"
    )
    assert vm.status == ConstructionStatus.CONSTRUCTING, (
        "the terminal Constructed emission is marshalled onto the foreground scheduler (VMX-025)"
    )

    # Advance the foreground scheduler so the marshalled terminal transition runs.
    dispatcher.foreground_scheduler.advance_by(1)

    assert vm.status == ConstructionStatus.CONSTRUCTED, (
        "after both schedulers are advanced the transition must complete"
    )
    assert hook_runs == [1], "the terminal transition must not run the construct hook a second time"

    vm.dispose()


@pytest.mark.conformance("THR-002")
def test_THR_002_real_asyncio_factory_runs_hook_off_loop_and_completion_on_loop() -> None:
    """The default asyncio factory admits pool-to-loop lifecycle completion."""
    with RunningAsyncioDispatcher() as harness:
        hub: MessageHub = MessageHub()
        hook_threads: list[int] = []
        terminal_threads: list[int] = []
        terminal = threading.Event()

        def on_construct() -> None:
            harness.record_worker()
            hook_threads.append(threading.get_ident())

        vm: ComponentVMOf[str] = (
            ComponentVMOf[str]
            .builder()
            .name("real-thr-002")
            .services(hub, harness.dispatcher)
            .model("initial")
            .background(True)
            .on_construct(on_construct)
            .build()
        )

        def on_terminal(message: object) -> None:
            if (
                isinstance(message, ConstructionStatusChangedMessage)
                and message.sender is vm
                and message.status is ConstructionStatus.CONSTRUCTED
            ):
                terminal_threads.append(threading.get_ident())
                terminal.set()

        subscription = hub.messages.subscribe(on_terminal)
        try:
            vm.construct()
            harness.assert_event(terminal, "THR-002 completion")
            assert hook_threads and hook_threads[0] != harness.thread.ident
            assert terminal_threads == [harness.thread.ident]
        finally:
            subscription.dispose()
            vm.dispose()


# ---------------------------------------------------------------------------
# THR-003 — CollectionChanged reaches an ObserveOn subscriber on the foreground scheduler
# ---------------------------------------------------------------------------


@pytest.mark.conformance("THR-003")
def test_THR_003_collection_changed_observed_on_foreground_scheduler() -> None:
    """THR-003: on_collection_changed with ObserveOn(dispatcher.foreground)
    must buffer delivery until the foreground scheduler is advanced.

    Given  a CompositeVM built with a TestDispatcher
    And    a subscriber to on_collection_changed using ObserveOn(dispatcher.foreground)
    When   composite.append(child) is called
    Then   handler is not invoked before advancing the foreground scheduler
    And    handler is invoked after advancing by 1 tick, with action == "add"
    """
    from vmx.composites.builders import CompositeVMBuilder

    hub: MessageHub = MessageHub()
    dispatcher = TestDispatcher()

    composite: CompositeVM[ComponentVM] = (
        CompositeVMBuilder().name("root").services(hub, dispatcher).children(lambda: ()).build()
    )
    composite.construct()

    child: ComponentVM = ComponentVM.builder().name("child").services(hub, dispatcher).build()

    observed: list[CollectionChangedEvent] = []
    sub = composite.on_collection_changed.pipe(
        ops.observe_on(dispatcher.foreground),
    ).subscribe(observed.append)

    # Act: add a child — on_collection_changed fires synchronously on the
    # subject, but ObserveOn(foreground) defers delivery.
    composite.append(child)

    # Before advancing the foreground scheduler, no notification delivered.
    assert len(observed) == 0, (
        "ObserveOn(foreground) must buffer delivery until the scheduler advances"
    )

    # Advance foreground by 1 tick to deliver the queued notification.
    dispatcher.foreground_scheduler.advance_by(1)

    assert len(observed) == 1
    assert observed[0].action == "add"
    assert child in observed[0].new_items

    sub.dispose()
    composite.dispose()


# ---------------------------------------------------------------------------
# THR-004 — Subscriber observes on chosen scheduler via ObserveOn
# ---------------------------------------------------------------------------


@pytest.mark.conformance("THR-004")
def test_THR_004_subscriber_observes_on_chosen_scheduler_via_observe_on() -> None:
    """THR-004: hub.Messages.ObserveOn(scheduler) must not invoke the handler
    until the scheduler is advanced, then delivers exactly one message.

    Given  a subscriber to hub.messages using ObserveOn(sched) for any scheduler
    When   hub.send(message) is called
    Then   handler is not invoked before advancing the scheduler
    And    handler is invoked after advancing by 1 tick with the same message
    """
    from vmx.messages.construction_status_changed import ConstructionStatusChangedMessage

    hub: MessageHub = MessageHub()
    sched: TestScheduler = TestScheduler()

    seen: list[object] = []
    sub = hub.messages.pipe(ops.observe_on(sched)).subscribe(seen.append)

    # Send a concrete message (ConstructionStatusChangedMessage is a real IMessage).
    msg = ConstructionStatusChangedMessage.create(
        object(), "thr-004", ConstructionStatus.CONSTRUCTED
    )
    hub.send(msg)

    # Before advancing the scheduler, handler must not yet be invoked.
    assert len(seen) == 0, "ObserveOn(scheduler) must buffer delivery until the scheduler advances"

    # Advance the scheduler by 1 tick to flush.
    sched.advance_by(1)

    assert len(seen) == 1
    assert seen[0] is msg

    sub.dispose()
