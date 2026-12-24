"""Conformance tests for Commands — CMD-001..007.

Spec: spec/04-commands.md
Fixture: spec/fixtures/command-truthtable.json

CMD-001  Execute invokes the configured task
CMD-002  can_execute returns True when no predicate is set
CMD-003  can_execute returns the predicate result when a predicate is set
CMD-004  Trigger emissions fire can_execute_changed
CMD-005  Parameterized variant passes the parameter through
CMD-006  Null task is a no-op (no exception)
CMD-007  Table-driven configurations from command-truthtable.json
CMD-013  Disposed RelayCommand instances are inert
CMD-014..019  Imperative can-execute re-evaluation notifications
CMD-020  A fire-and-forget fault reaches errors after the completion notification
CMD-021  A failing can_execute_changed handler stops neither other handlers nor a trigger
CMD-022  An externally cancelled async execution stays in flight until its body ends
CMD-023  A failing start observer does not cancel the run
CMD-024  A raising predicate makes can_execute return False
CMD-025  Disposing a live command sends one can_execute_changed after it is inert
CMD-027  A reason function gates CanExecute and reports the reason
CMD-028  Disposed and in-flight commands report no reason
CMD-029  The settlement awaitable completes after the cancelled run has settled
CMD-030  The settlement awaitable completes at once on an idle command
"""

from __future__ import annotations

import asyncio
import logging
import threading
import time
from collections.abc import Awaitable

import pytest
from reactivex import operators as ops
from reactivex.subject import Subject

from tests.conformance.fixtures.loader import load
from tests.coroutines import completes_without_suspending
from tests.liveness import HANG_GUARD, wait_event
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.relay_command import RelayCommand, RelayCommandOf


@pytest.mark.conformance("CMD-001")
def test_CMD_001_execute_invokes_configured_task() -> None:
    called: list[int] = []
    cmd = RelayCommand.builder().task(lambda: called.append(1)).build()
    cmd.execute()
    assert called == [1], "execute() must invoke the configured task"


@pytest.mark.conformance("CMD-002")
def test_CMD_002_can_execute_true_when_no_predicate() -> None:
    cmd = RelayCommand.builder().build()
    assert cmd.can_execute() is True, "can_execute() must return True when no predicate is set"


@pytest.mark.conformance("CMD-003")
def test_CMD_003_can_execute_returns_predicate_result() -> None:
    cmd_true = RelayCommand.builder().predicate(lambda: True).build()
    cmd_false = RelayCommand.builder().predicate(lambda: False).build()
    assert cmd_true.can_execute() is True
    assert cmd_false.can_execute() is False


@pytest.mark.conformance("CMD-024")
def test_CMD_024_raising_predicate_gives_false() -> None:
    def boom() -> bool:
        raise RuntimeError("predicate error")

    cmd = RelayCommand.builder().predicate(boom).build()
    assert cmd.can_execute() is False


@pytest.mark.conformance("CMD-004")
def test_CMD_004_trigger_fires_can_execute_changed() -> None:
    subject: Subject[None] = Subject()
    cmd = RelayCommand.builder().triggers(subject).build()

    fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    subject.on_next(None)
    assert fired == [1], "can_execute_changed must fire on trigger emission"


@pytest.mark.conformance("CMD-005")
def test_CMD_005_parameterized_variant_passes_parameter_through() -> None:
    received: list[str | None] = []
    cmd: RelayCommandOf[str] = (
        RelayCommandOf.builder()
        .predicate(lambda p: True)
        .task(lambda p: received.append(p))
        .build()
    )
    cmd.execute("hello")
    assert received == ["hello"], "parameterized execute() must pass parameter to task"


@pytest.mark.conformance("CMD-006")
def test_CMD_006_null_task_execute_is_noop() -> None:
    """Execute with no task must be a no-op — must not raise."""
    cmd = RelayCommand.builder().build()
    cmd.execute()  # must not raise


@pytest.mark.conformance("CMD-007")
@pytest.mark.parametrize(
    "case",
    load("command-truthtable.json")["cases"],
    ids=lambda c: c["id"],
)
def test_CMD_007_truth_table(case: dict) -> None:
    """Table-driven: exercises every canonical configuration in the fixture.

    Columns: predicate, task, trigger_emits, can_execute, execute_invokes_task,
             can_execute_changed_fires
    """
    predicate_value: bool | None = case["predicate"]  # null | true | false
    has_task: bool = case["task"] == "noop"
    trigger_emits: bool = case["trigger_emits"]
    expected_can_execute: bool = case["can_execute"]
    expected_task_invoked: bool = case["execute_invokes_task"]
    expected_changed_fires: bool = case["can_execute_changed_fires"]

    # Build the task
    task_called: list[int] = []
    task_fn = (lambda: task_called.append(1)) if has_task else None

    # Build the predicate
    if predicate_value is None:
        pred_fn = None
    elif predicate_value is True:
        pred_fn = lambda: True  # noqa: E731
    else:
        pred_fn = lambda: False  # noqa: E731

    # Build the trigger
    subject: Subject[None] = Subject()
    builder = RelayCommand.builder()
    if task_fn is not None:
        builder = builder.task(task_fn)
    if pred_fn is not None:
        builder = builder.predicate(pred_fn)
    if trigger_emits:
        builder = builder.triggers(subject)

    cmd = builder.build()

    # Subscribe to can_execute_changed
    changed_fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: changed_fired.append(1))

    # Assert can_execute
    assert cmd.can_execute() is expected_can_execute, (
        f"[{case['id']}] can_execute expected {expected_can_execute}"
    )

    # Fire trigger if the case requires it
    if trigger_emits:
        subject.on_next(None)

    # Assert can_execute_changed
    assert bool(changed_fired) is expected_changed_fires, (
        f"[{case['id']}] can_execute_changed fired={bool(changed_fired)}, "
        f"expected={expected_changed_fires}"
    )

    # Execute and check task invocation
    cmd.execute()
    assert bool(task_called) is expected_task_invoked, (
        f"[{case['id']}] task invoked={bool(task_called)}, expected={expected_task_invoked}"
    )


@pytest.mark.conformance("CMD-014")
def test_CMD_014_imperative_raise_emits_once_without_evaluating_delegates() -> None:
    predicate_calls: list[int] = []
    task_calls: list[int] = []
    fired: list[int] = []

    def predicate() -> bool:
        predicate_calls.append(1)
        return True

    cmd = RelayCommand.builder().predicate(predicate).task(lambda: task_calls.append(1)).build()
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    cmd.raise_can_execute_changed()

    assert fired == [1]
    assert predicate_calls == []
    assert task_calls == []


@pytest.mark.conformance("CMD-015")
def test_CMD_015_repeated_imperative_and_trigger_notifications_are_additive() -> None:
    trigger: Subject[None] = Subject()
    cmd = RelayCommand.builder().triggers(trigger).build()
    fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    cmd.raise_can_execute_changed()
    cmd.raise_can_execute_changed()
    trigger.on_next(None)

    assert fired == [1, 1, 1]


@pytest.mark.conformance("CMD-016")
def test_CMD_016_imperative_raise_after_disposal_is_noop() -> None:
    relay = RelayCommand.builder().build()
    parameterized: RelayCommandOf[int] = RelayCommandOf.builder().build()
    async_command = AsyncRelayCommand.builder().build()
    fired: list[int] = []
    relay.can_execute_changed.subscribe(lambda _: fired.append(1))
    parameterized.can_execute_changed.subscribe(lambda _: fired.append(1))
    async_command.can_execute_changed.subscribe(lambda _: fired.append(1))
    relay.dispose()
    parameterized.dispose()
    async_command.dispose()
    fired.clear()

    relay.raise_can_execute_changed()
    parameterized.raise_can_execute_changed()
    async_command.raise_can_execute_changed()

    assert fired == []


@pytest.mark.conformance("CMD-017")
def test_CMD_017_parameterized_imperative_raise_emits_once() -> None:
    cmd: RelayCommandOf[int] = RelayCommandOf.builder().build()
    fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    cmd.raise_can_execute_changed()

    assert fired == [1]


@pytest.mark.conformance("CMD-018")
async def test_CMD_018_async_raise_while_idle_emits_once_and_starts_nothing() -> None:
    started = asyncio.Event()
    runs: list[int] = []

    async def _task() -> None:
        runs.append(1)
        started.set()

    cmd = AsyncRelayCommand.builder().task(_task).build()
    fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    cmd.raise_can_execute_changed()

    assert fired == [1]
    # Bounded wait: a start that the raise would schedule has time to run.
    with pytest.raises(asyncio.TimeoutError):
        await asyncio.wait_for(started.wait(), 0.2)
    assert runs == []
    cmd.dispose()


@pytest.mark.conformance("CMD-019")
async def test_CMD_019_async_imperative_raise_while_inflight_is_additive() -> None:
    started = asyncio.Event()
    release = asyncio.Event()

    async def _task() -> None:
        started.set()
        await release.wait()

    cmd = AsyncRelayCommand.builder().task(_task).build()
    fired: list[int] = []
    cmd.can_execute_changed.subscribe(lambda _: fired.append(1))

    run = asyncio.create_task(cmd.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)
    assert fired == [1]
    cmd.raise_can_execute_changed()
    assert fired == [1, 1]
    release.set()
    await run

    assert fired == [1, 1, 1]
    cmd.dispose()


# ---------------------------------------------------------------------------
# CMD-013 — disposed relay commands are inert
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-013")
def test_CMD_013_disposed_relay_command_is_inert() -> None:
    called: list[int] = []
    cmd = RelayCommand.builder().task(lambda: called.append(1)).build()

    cmd.dispose()
    cmd.execute()

    assert cmd.can_execute() is False
    assert called == []


@pytest.mark.conformance("CMD-013")
def test_CMD_013_disposed_parameterized_relay_command_is_inert() -> None:
    called: list[int] = []
    cmd: RelayCommandOf[int] = RelayCommandOf.builder().task(lambda p: called.append(p)).build()

    cmd.dispose()
    cmd.execute(42)

    assert cmd.can_execute(42) is False
    assert called == []


@pytest.mark.conformance("CMD-013")
async def test_CMD_013_disposed_async_relay_command_is_inert() -> None:
    called: list[int] = []

    async def _task() -> None:
        called.append(1)

    cmd = AsyncRelayCommand.builder().task(_task).build()

    cmd.dispose()
    cmd.execute()
    await cmd.execute_async()

    assert cmd.can_execute() is False
    assert called == []


# ---------------------------------------------------------------------------
# CMD-012 — async command cancellation (spec/04-commands.md §10, ADR-0056)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-012")
async def test_CMD_012_cancel_cancels_inflight_async_task_nonthrowing() -> None:
    """cancel() cancels an in-flight async task; the command returns to a
    non-executing state and no exception surfaces by default (DIA-007 alignment).
    """
    started = asyncio.Event()
    observed_cancel = False

    async def _task() -> None:
        nonlocal observed_cancel
        started.set()
        try:
            await asyncio.sleep(3600)
        except asyncio.CancelledError:
            observed_cancel = True
            raise

    cmd = AsyncRelayCommand.builder().task(_task).build()
    assert cmd.can_execute() is True, "executable before it starts"

    run = asyncio.ensure_future(cmd.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)  # the task is now in flight

    assert cmd.is_executing is True, "executing while the task runs"
    assert cmd.can_execute() is False, "an in-flight async command must not be re-executable"

    cmd.cancel()
    await run  # MUST complete without raising (non-throwing default)

    assert observed_cancel is True, "the task observed cancellation"
    assert cmd.is_executing is False, "returns to a non-executing state after cancel"
    assert cmd.can_execute() is True, "can_execute reflects the cleared in-flight state"
    cmd.dispose()


@pytest.mark.conformance("CMD-012")
async def test_CMD_012_throw_on_cancel_reraises() -> None:
    """The opt-in throwing mode re-raises CancelledError to the awaiter while still
    returning the command to a non-executing state (spec §10 opt-in clause).
    """
    started = asyncio.Event()

    async def _task() -> None:
        started.set()
        await asyncio.sleep(3600)

    cmd = AsyncRelayCommand.builder().throw_on_cancel().task(_task).build()
    run = asyncio.ensure_future(cmd.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)
    cmd.cancel()

    with pytest.raises(asyncio.CancelledError):
        await run
    assert cmd.is_executing is False, "still returns to a non-executing state when throwing"
    cmd.dispose()


async def test_async_relay_command_restores_state_when_task_factory_raises() -> None:
    def fail_before_returning_awaitable() -> Awaitable[None]:
        raise RuntimeError("factory boom")

    cmd = AsyncRelayCommand.builder().task(fail_before_returning_awaitable).build()

    with pytest.raises(RuntimeError, match="factory boom"):
        await cmd.execute_async()

    assert cmd.is_executing is False
    assert cmd.can_execute() is True


async def test_async_relay_command_reports_factory_error_and_restores_state() -> None:
    def fail_before_returning_awaitable() -> Awaitable[None]:
        raise RuntimeError("factory boom")

    cmd = AsyncRelayCommand.builder().task(fail_before_returning_awaitable).build()
    errors: list[BaseException] = []
    cmd.errors.subscribe(errors.append)

    cmd.execute()
    await asyncio.sleep(0)
    await asyncio.sleep(0)

    assert [str(error) for error in errors] == ["factory boom"]
    assert cmd.is_executing is False
    assert cmd.can_execute() is True


# ---------------------------------------------------------------------------
# CMD-020 — a fire-and-forget fault reaches errors after the completion
# notification (spec/04 §10.2/§10.4, ADR-0195)
# ---------------------------------------------------------------------------


def _fault_order_command() -> tuple[AsyncRelayCommand, list[object], threading.Event, Exception]:
    boom = RuntimeError("task boom")

    async def _task() -> None:
        await asyncio.sleep(0)
        raise boom

    cmd = AsyncRelayCommand.builder().task(_task).build()
    lock = threading.Lock()
    log: list[object] = []
    failed = threading.Event()

    def _on_change(_: object) -> None:
        with lock:
            log.append("change")

    def _on_error(error: BaseException) -> None:
        with lock:
            log.append(("error", error, cmd.is_executing))
        failed.set()

    cmd.can_execute_changed.subscribe(_on_change)
    cmd.errors.subscribe(_on_error)
    return cmd, log, failed, boom


@pytest.mark.conformance("CMD-020")
async def test_CMD_020_fault_reaches_errors_after_completion_on_a_loop() -> None:
    cmd, log, failed, boom = _fault_order_command()

    cmd.execute()

    deadline = time.monotonic() + HANG_GUARD
    while not failed.is_set() and time.monotonic() < deadline:
        await asyncio.sleep(0)
    assert log == ["change", "change", ("error", boom, False)]
    cmd.dispose()


@pytest.mark.conformance("CMD-020")
def test_CMD_020_fault_reaches_errors_after_completion_off_a_loop() -> None:
    cmd, log, failed, boom = _fault_order_command()

    cmd.execute()

    assert wait_event(failed, HANG_GUARD)
    assert log == ["change", "change", ("error", boom, False)]
    cmd.dispose()


# ---------------------------------------------------------------------------
# CMD-021 — a failing can_execute_changed handler stops neither other handlers
# nor a trigger (spec/04 §4, spec/03 §3.6, ADR-0191)
# ---------------------------------------------------------------------------


class CanExecuteHandlerError(Exception):
    """Raised by the failing ``can_execute_changed`` handler."""


@pytest.mark.conformance("CMD-021")
@pytest.mark.parametrize("kind", ["relay", "relay_of", "async_relay"])
def test_CMD_021_failing_can_execute_changed_handler_is_isolated(
    kind: str, caplog: pytest.LogCaptureFixture
) -> None:
    subject: Subject[int] = Subject()
    trigger = subject.pipe(ops.map(lambda _: None))
    cmd: RelayCommand | RelayCommandOf[int] | AsyncRelayCommand
    if kind == "relay":
        cmd = RelayCommand.builder().triggers(trigger).build()
    elif kind == "relay_of":
        cmd = RelayCommandOf[int].builder().triggers(trigger).build()
    else:
        cmd = AsyncRelayCommand.builder().triggers(trigger).build()
    a_count = 0
    b_count = 0

    def failing(_: None) -> None:
        nonlocal a_count
        a_count += 1
        raise CanExecuteHandlerError

    def counting(_: None) -> None:
        nonlocal b_count
        b_count += 1

    cmd.can_execute_changed.subscribe(failing)
    cmd.can_execute_changed.subscribe(counting)

    with caplog.at_level(logging.ERROR):
        subject.on_next(1)
        subject.on_next(2)

    assert (a_count, b_count) == (2, 2)
    logged = [r.exc_info[1] for r in caplog.records if r.exc_info is not None]
    assert len(logged) == 2
    assert all(isinstance(error, CanExecuteHandlerError) for error in logged)

    with pytest.raises(CanExecuteHandlerError):
        cmd.raise_can_execute_changed()
    assert (a_count, b_count) == (3, 3)

    # Command disposal is call-fed (spec/03 §3.6, ADR-0278). The async kind sends no
    # final notification until #1849 lands, so it is not checked here yet.
    if kind != "async_relay":
        with pytest.raises(CanExecuteHandlerError):
            cmd.dispose()
        assert (a_count, b_count) == (4, 4)
        subject.on_next(3)
        assert (a_count, b_count) == (4, 4)


@pytest.mark.conformance("CMD-022")
@pytest.mark.asyncio
async def test_CMD_022_external_cancellation_holds_in_flight_until_body_ends() -> None:
    """CMD-022: an externally cancelled run stays in flight until its body ends (ADR-0267)."""
    started = asyncio.Event()
    release = asyncio.Event()
    runs = 0

    async def body() -> None:
        nonlocal runs
        runs += 1
        started.set()
        try:
            await asyncio.Event().wait()
        except asyncio.CancelledError:
            await release.wait()
            raise

    command = AsyncRelayCommand.builder().task(body).build()
    flags: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: flags.append(command.is_executing))
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), 5)

    run.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert not run.done()
    assert command.is_executing is True
    assert command.can_execute() is False
    await command.execute_async()
    assert runs == 1

    release.set()
    with pytest.raises(asyncio.CancelledError):
        await run
    assert command.is_executing is False
    assert command.can_execute() is True
    assert flags == [True, False]
    command.dispose()


@pytest.mark.asyncio
@pytest.mark.conformance("CMD-023")
async def test_CMD_023_failing_start_observer_does_not_cancel_the_run() -> None:
    """CMD-023: a failing start observer does not cancel the run (ADR-0276)."""
    calls = 0
    notifications: list[bool] = []

    async def task() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(task).build()
    failing = [True]

    def failing_observer(_: object) -> None:
        if failing[0]:
            failing[0] = False
            raise RuntimeError("start observer failed")

    command.can_execute_changed.subscribe(failing_observer)
    command.can_execute_changed.subscribe(lambda _: notifications.append(command.is_executing))

    await command.execute_async()

    assert calls == 1
    assert command.is_executing is False
    assert notifications == [True, False]


# ---------------------------------------------------------------------------
# CMD-025 — disposing a live concrete command notifies once (ADR-0311)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-025")
@pytest.mark.parametrize("kind", ["relay", "relay_of", "async"])
def test_CMD_025_disposing_an_idle_command_notifies_once_while_inert(kind: str) -> None:
    command: RelayCommand | RelayCommandOf[int] | AsyncRelayCommand
    if kind == "relay":
        command = RelayCommand.builder().build()
    elif kind == "relay_of":
        command = RelayCommandOf[int].builder().build()
    else:
        command = AsyncRelayCommand.builder().build()
    seen: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: seen.append(command.can_execute(0)))

    command.dispose()
    command.dispose()

    assert seen == [False]


@pytest.mark.conformance("CMD-025")
async def test_CMD_025_disposing_an_in_flight_async_command_drops_the_completion() -> None:
    started = asyncio.Event()

    async def _task() -> None:
        started.set()
        await asyncio.sleep(HANG_GUARD)

    command = AsyncRelayCommand.builder().task(_task).build()
    seen: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: seen.append(command.can_execute()))

    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)
    command.dispose()
    command.dispose()
    await run

    # The execution-start notification, then one disposal notification. The
    # cancelled run's completion is not sent.
    assert seen == [False, False]
    assert command.is_executing is False


# ---------------------------------------------------------------------------
# CMD-027 — a reason function gates CanExecute and reports the reason
# (spec/04-commands.md §5.1, ADR-0330)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-027")
def test_CMD_027_reason_function_gates_can_execute_and_reports_the_reason() -> None:
    reason: str | None = "busy"
    task_runs: list[int] = []
    notifications: list[None] = []
    cmd = (
        RelayCommand.builder()
        .task(lambda: task_runs.append(1))
        .blocked_reason(lambda: reason)
        .build()
    )
    cmd.can_execute_changed.subscribe(notifications.append)

    assert cmd.can_execute() is False
    assert cmd.blocked_reason() == "busy"
    cmd.execute()
    assert task_runs == [], "a non-null reason must stop execute() before the task runs"

    reason = None
    cmd.raise_can_execute_changed()
    assert len(notifications) == 1
    assert cmd.can_execute() is True
    assert cmd.blocked_reason() is None
    cmd.execute()
    assert task_runs == [1]


@pytest.mark.conformance("CMD-027")
def test_CMD_027_false_predicate_with_null_reason_reports_no_reason() -> None:
    cmd = RelayCommand.builder().predicate(lambda: False).blocked_reason(lambda: None).build()
    assert cmd.can_execute() is False
    assert cmd.blocked_reason() is None


@pytest.mark.conformance("CMD-027")
def test_CMD_027_parameterized_reason_function_receives_the_parameter() -> None:
    seen: list[str | None] = []

    def reason(parameter: str | None) -> str | None:
        seen.append(parameter)
        return "locked" if parameter == "x" else None

    cmd = RelayCommandOf[str].builder().blocked_reason(reason).build()
    assert cmd.can_execute("x") is False
    assert cmd.blocked_reason("x") == "locked"
    assert cmd.can_execute("y") is True
    assert seen == ["x", "x", "y"]


# ---------------------------------------------------------------------------
# CMD-028 — disposed and in-flight commands report no reason
# (spec/04-commands.md §5.1, §10.2, ADR-0330)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-028")
@pytest.mark.parametrize("kind", ["relay", "relay_of", "async_relay"])
def test_CMD_028_disposed_command_reports_no_reason_and_skips_the_function(kind: str) -> None:
    calls: list[int] = []

    def reason(_: object = None) -> str | None:
        calls.append(1)
        return "busy"

    cmd: RelayCommand | RelayCommandOf[int] | AsyncRelayCommand
    if kind == "relay":
        cmd = RelayCommand.builder().blocked_reason(reason).build()
    elif kind == "relay_of":
        cmd = RelayCommandOf[int].builder().blocked_reason(reason).build()
    else:
        cmd = AsyncRelayCommand.builder().blocked_reason(reason).build()
    assert cmd.blocked_reason(0) == "busy"
    assert calls == [1]

    cmd.dispose()
    assert cmd.blocked_reason(0) is None
    assert calls == [1], "a disposed command must not call the reason function"


@pytest.mark.conformance("CMD-028")
@pytest.mark.asyncio
async def test_CMD_028_in_flight_async_command_hides_a_reason_until_the_run_ends() -> None:
    started = asyncio.Event()
    release = asyncio.Event()
    reason: str | None = None

    def report() -> str | None:
        return reason

    async def _task() -> None:
        started.set()
        await release.wait()

    # The reason is null at admission, so the run starts. A non-null reason at
    # admission would refuse the run, so the reason becomes "busy" once it is running.
    command = AsyncRelayCommand.builder().task(_task).blocked_reason(report).build()
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)
    reason = "busy"
    assert report() == "busy", "the reason function itself reports text"
    assert command.blocked_reason() is None, "an in-flight command reports no reason"
    release.set()
    await asyncio.wait_for(run, HANG_GUARD)
    assert command.blocked_reason() == "busy"


# ---------------------------------------------------------------------------
# CMD-029, CMD-030 — the settlement awaitable (spec/04-commands.md §10.7, ADR-0468)
# ---------------------------------------------------------------------------


@pytest.mark.conformance("CMD-029")
async def test_CMD_029_wait_completes_after_the_cancelled_run_has_settled() -> None:
    started = asyncio.Event()
    in_handler = asyncio.Event()
    release = asyncio.Event()
    log: list[str] = []

    async def body() -> None:
        started.set()
        try:
            await asyncio.Event().wait()
        except asyncio.CancelledError:
            in_handler.set()
            await release.wait()
            log.append("handler finished")
            raise

    command = AsyncRelayCommand.builder().task(body).build()
    command.can_execute_changed.subscribe(
        lambda _: log.append("started" if command.is_executing else "completed")
    )
    command.execute()
    await asyncio.wait_for(started.wait(), HANG_GUARD)

    async def wait_until_idle() -> None:
        await command.when_idle()
        log.append(f"idle, executing={command.is_executing}")

    command.cancel()
    waiter = asyncio.create_task(wait_until_idle())
    await asyncio.wait_for(in_handler.wait(), HANG_GUARD)
    for _ in range(10):
        await asyncio.sleep(0)
    assert command.is_executing is True
    assert log == ["started"], "the wait must not complete while the handler runs"

    release.set()
    await asyncio.wait_for(waiter, HANG_GUARD)
    assert log == ["started", "handler finished", "completed", "idle, executing=False"]
    command.dispose()


@pytest.mark.conformance("CMD-030")
async def test_CMD_030_wait_completes_at_once_on_an_idle_command() -> None:
    async def body() -> None:
        return

    fresh = AsyncRelayCommand.builder().task(body).build()
    used = AsyncRelayCommand.builder().task(body).build()
    await used.execute_async()
    for command in (fresh, used):
        notifications: list[None] = []
        command.can_execute_changed.subscribe(notifications.append)

        assert completes_without_suspending(command.when_idle())
        assert notifications == []

        command.dispose()
        assert notifications == [None], "the one disposal notification"
        assert completes_without_suspending(command.when_idle())
        assert notifications == [None]
