"""Unit tests for AsyncRelayCommand scheduling outside an event loop."""

from __future__ import annotations

import asyncio
import time
from collections.abc import Callable
from threading import Barrier, Event, Lock, Thread

import pytest
from reactivex.subject import Subject

from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx.commands import AsyncRelayCommand


@pytest.mark.asyncio
async def test_predicate_cannot_reentrantly_admit_a_second_execution() -> None:
    calls = 0
    reentered = False
    command: AsyncRelayCommand

    async def task() -> None:
        nonlocal calls
        calls += 1

    def predicate() -> bool:
        nonlocal reentered
        if not reentered:
            reentered = True
            nested = Thread(target=lambda: asyncio.run(command.execute_async()))
            nested.start()
            join_thread(nested)
            assert not nested.is_alive()
        return True

    command = AsyncRelayCommand.builder().task(task).predicate(predicate).build()

    await command.execute_async()

    assert calls == 1


@pytest.mark.asyncio
async def test_start_observer_failure_runs_the_task_and_restores_idle() -> None:
    calls = 0

    async def task() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(task).build()
    command.can_execute_changed.subscribe(
        lambda _: (_ for _ in ()).throw(RuntimeError("start observer"))
    )

    with pytest.raises(RuntimeError, match="start observer"):
        await command.execute_async()

    assert calls == 1
    assert command.is_executing is False
    assert command.can_execute() is True


@pytest.mark.asyncio
async def test_body_failure_precedes_completion_observer_failure() -> None:
    notifications = 0

    async def task() -> None:
        raise ValueError("body failure")

    def observe(_: None) -> None:
        nonlocal notifications
        notifications += 1
        if notifications == 2:
            raise RuntimeError("completion observer")

    command = AsyncRelayCommand.builder().task(task).build()
    command.can_execute_changed.subscribe(observe)

    with pytest.raises(ValueError, match="body failure"):
        await command.execute_async()

    assert command.is_executing is False
    assert command.can_execute() is True


@pytest.mark.asyncio
async def test_fire_and_forget_routes_body_failure_before_completion_observer() -> None:
    notifications = 0
    observed = asyncio.Event()
    errors: list[BaseException] = []

    async def task() -> None:
        raise ValueError("body failure")

    def observe(_: None) -> None:
        nonlocal notifications
        notifications += 1
        if notifications == 2:
            raise RuntimeError("completion observer")

    def on_error(error: BaseException) -> None:
        errors.append(error)
        observed.set()

    command = AsyncRelayCommand.builder().task(task).build()
    command.can_execute_changed.subscribe(observe)
    command.errors.subscribe(on_error)

    command.execute()
    await asyncio.wait_for(observed.wait(), timeout=HANG_GUARD)

    assert len(errors) == 1
    assert isinstance(errors[0], ValueError)
    assert str(errors[0]) == "body failure"


@pytest.mark.asyncio
async def test_external_cancellation_remains_throwing_when_command_cancel_follows() -> None:
    started = asyncio.Event()

    async def task() -> None:
        started.set()
        await asyncio.sleep(3600)

    command = AsyncRelayCommand.builder().task(task).build()
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)

    run.cancel()
    command.cancel()

    with pytest.raises(asyncio.CancelledError):
        await run


@pytest.mark.asyncio
async def test_command_cancellation_remains_nonthrowing_when_external_cancel_follows() -> None:
    started = asyncio.Event()

    async def task() -> None:
        started.set()
        await asyncio.sleep(3600)

    command = AsyncRelayCommand.builder().task(task).build()
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), HANG_GUARD)

    command.cancel()
    run.cancel()

    await run


def test_execute_without_running_loop_returns_before_async_work_finishes() -> None:
    started = Event()
    release = Event()
    finished = Event()
    returned = Event()

    async def task() -> None:
        started.set()
        while not release.is_set():
            await asyncio.sleep(0)
        finished.set()

    command = AsyncRelayCommand.builder().task(task).build()

    def _call() -> None:
        command.execute()
        returned.set()

    caller = Thread(target=_call, daemon=True)
    caller.start()

    try:
        assert wait_event(started), "the async command starts on a background event loop"
        returned_before_release = wait_event(returned)
    finally:
        release.set()
        join_thread(caller)

    assert returned_before_release, "fire-and-forget execute must not run the coroutine inline"
    assert wait_event(finished)
    command.dispose()


def test_execute_async_admission_is_atomic_across_threads() -> None:
    predicate_barrier = Barrier(2)
    release = Event()
    invocation_lock = Lock()
    invocations = 0

    def predicate() -> bool:
        predicate_barrier.wait(timeout=HANG_GUARD)
        return True

    async def task() -> None:
        nonlocal invocations
        with invocation_lock:
            invocations += 1
        while not release.is_set():
            await asyncio.sleep(0)

    command = AsyncRelayCommand.builder().predicate(predicate).task(task).build()
    callers = [Thread(target=lambda: asyncio.run(command.execute_async())) for _ in range(2)]
    for caller in callers:
        caller.start()
    try:
        # The barrier guarantees both callers raced admission together; exactly
        # one must be rejected and return promptly while the winner holds the
        # in-flight flag (its task spins until release). Observe that rejection
        # BEFORE releasing: releasing first lets the winner finish, after which
        # a descheduled straggler is legally re-admitted as a sequential second
        # execution (re-executable command), which is not an atomicity failure.
        deadline = time.monotonic() + HANG_GUARD
        while all(caller.is_alive() for caller in callers) and time.monotonic() < deadline:
            time.sleep(0.01)
        rejected = sum(1 for caller in callers if not caller.is_alive())
        assert rejected == 1, "exactly one concurrent caller must be rejected mid-flight"
    finally:
        release.set()
        for caller in callers:
            join_thread(caller)

    assert invocations == 1
    assert all(not caller.is_alive() for caller in callers)
    command.dispose()


def test_dispose_attempts_all_terminal_steps_and_preserves_first_failure() -> None:
    trigger: Subject[None] = Subject()
    command = AsyncRelayCommand.builder().triggers(trigger).build()

    def fail_first() -> None:
        raise RuntimeError("first terminal failure")

    def fail_later() -> None:
        raise ValueError("later terminal failure")

    command.can_execute_changed.subscribe(on_completed=fail_first)
    command.errors.subscribe(on_completed=fail_later)

    with pytest.raises(RuntimeError, match="first terminal failure"):
        command.dispose()

    assert trigger.observers == []
    assert command._can_execute_changed_subject.is_disposed is True
    assert command._errors.is_disposed is True
    command.dispose()


@pytest.mark.parametrize(
    ("subject_name", "emit", "value", "disposal_next"),
    [
        (
            "_can_execute_changed_subject",
            lambda command, _: command.raise_can_execute_changed(),
            None,
            [None],
        ),
        (
            "_errors",
            lambda command, error: command._emit_error(error),
            RuntimeError("boom"),
            [],
        ),
    ],
)
def test_concurrent_dispose_returns_but_defers_terminal_for_active_subject_emission(
    subject_name: str,
    emit: Callable[[AsyncRelayCommand, object], None],
    value: object,
    disposal_next: list[object],
) -> None:
    emission_started = Event()
    release_emission = Event()
    dispose_started = Event()
    dispose_finished = Event()

    class BlockingSubject(Subject[object]):
        def on_next(self, item: object) -> None:
            emission_started.set()
            assert wait_event(release_emission)
            super().on_next(item)

    command = AsyncRelayCommand.builder().build()
    subject = BlockingSubject()
    observed: list[object] = []
    completions: list[None] = []
    subject.subscribe(observed.append, on_completed=lambda: completions.append(None))
    setattr(command, subject_name, subject)
    emission_failures: list[BaseException] = []

    def publish() -> None:
        try:
            emit(command, value)
        except BaseException as error:
            emission_failures.append(error)

    emitter = Thread(target=publish, daemon=True)
    emitter.start()
    assert wait_event(emission_started)

    def dispose() -> None:
        dispose_started.set()
        command.dispose()
        dispose_finished.set()

    disposer = Thread(target=dispose, daemon=True)
    disposer.start()
    assert wait_event(dispose_started)
    disposed_during_emission = wait_event(dispose_finished)
    assert completions == []
    release_emission.set()

    join_thread(emitter)
    join_thread(disposer)

    assert not emitter.is_alive()
    assert not disposer.is_alive()
    assert disposed_during_emission
    assert emission_failures == []
    # The deferred disposal notification (CMD-025) follows the active emission.
    assert observed == [value, *disposal_next]
    assert completions == [None]


@pytest.mark.parametrize(
    ("channel", "emit", "value", "disposal_next"),
    [
        (
            "can_execute_changed",
            lambda command, _: command.raise_can_execute_changed(),
            None,
            [None],
        ),
        (
            "errors",
            lambda command, error: command._emit_error(error),
            RuntimeError("boom"),
            [],
        ),
    ],
)
def test_observer_can_wait_for_foreign_disposer_without_deadlock(
    channel: str,
    emit: Callable[[AsyncRelayCommand, object], None],
    value: object,
    disposal_next: list[object],
) -> None:
    command = AsyncRelayCommand.builder().build()
    observable = getattr(command, channel)
    dispose_finished = Event()
    disposer_threads: list[Thread] = []
    events: list[tuple[str, object]] = []

    def observe(item: object) -> None:
        events.append(("next", item))

        def _dispose() -> None:
            command.dispose()
            dispose_finished.set()

        disposer = Thread(
            target=_dispose,
            daemon=True,
        )
        disposer_threads.append(disposer)
        disposer.start()
        assert wait_event(dispose_finished), "dispose must not wait on observer-held progress"

    observable.subscribe(
        observe,
        on_completed=lambda: events.append(("complete", None)),
    )

    emit(command, value)
    for disposer in disposer_threads:
        join_thread(disposer)

    assert all(not disposer.is_alive() for disposer in disposer_threads)
    assert events == [
        ("next", value),
        *(("next", item) for item in disposal_next),
        ("complete", None),
    ]


@pytest.mark.parametrize(
    ("source_channel", "source_emit", "source_value", "target_emit", "target_value"),
    [
        (
            "can_execute_changed",
            lambda command, _: command.raise_can_execute_changed(),
            None,
            lambda command, error: command._emit_error(error),
            RuntimeError("boom"),
        ),
        (
            "errors",
            lambda command, error: command._emit_error(error),
            RuntimeError("boom"),
            lambda command, _: command.raise_can_execute_changed(),
            None,
        ),
    ],
)
def test_observer_can_wait_for_other_channel_emission_without_deadlock(
    source_channel: str,
    source_emit: Callable[[AsyncRelayCommand, object], None],
    source_value: object,
    target_emit: Callable[[AsyncRelayCommand, object], None],
    target_value: object,
) -> None:
    command = AsyncRelayCommand.builder().build()
    target_finished = Event()
    target_threads: list[Thread] = []

    def observe(_: object) -> None:
        def _emit() -> None:
            target_emit(command, target_value)
            target_finished.set()

        target = Thread(
            target=_emit,
            daemon=True,
        )
        target_threads.append(target)
        target.start()
        assert wait_event(target_finished), "independent channels must not share delivery progress"

    getattr(command, source_channel).subscribe(observe)

    source_emit(command, source_value)
    for target in target_threads:
        join_thread(target)

    assert all(not target.is_alive() for target in target_threads)


@pytest.mark.parametrize(
    ("channel", "emit", "value", "disposal_next"),
    [
        (
            "can_execute_changed",
            lambda command, _: command.raise_can_execute_changed(),
            None,
            [None],
        ),
        (
            "errors",
            lambda command, error: command._emit_error(error),
            RuntimeError("boom"),
            [],
        ),
    ],
)
def test_reentrant_dispose_defers_terminal_until_active_delivery_finishes(
    channel: str,
    emit: Callable[[AsyncRelayCommand, object], None],
    value: object,
    disposal_next: list[object],
) -> None:
    command = AsyncRelayCommand.builder().build()
    observable = getattr(command, channel)
    events: list[tuple[str, object]] = []

    def first(item: object) -> None:
        events.append(("first-next", item))
        command.dispose()

    observable.subscribe(first, on_completed=lambda: events.append(("first-complete", None)))
    observable.subscribe(
        lambda item: events.append(("second-next", item)),
        on_completed=lambda: events.append(("second-complete", None)),
    )

    emit(command, value)

    disposal = [(name, item) for item in disposal_next for name in ("first-next", "second-next")]
    assert events == [
        ("first-next", value),
        ("second-next", value),
        *disposal,
        ("first-complete", None),
        ("second-complete", None),
    ]
    assert command._can_execute_changed_subject.is_disposed is True
    assert command._errors.is_disposed is True
    command.dispose()


@pytest.mark.asyncio
async def test_same_loop_cancel_remains_deferred_until_next_loop_turn(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    started = asyncio.Event()

    async def task() -> None:
        started.set()
        await asyncio.Future()

    command = AsyncRelayCommand.builder().task(task).build()
    waiter = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(started.wait(), timeout=HANG_GUARD)
    inner = command._current_task
    assert inner is not None
    owner = asyncio.get_running_loop()
    cancellation_loops: list[asyncio.AbstractEventLoop] = []
    native_cancel = inner.cancel

    def record_cancel(msg: object | None = None) -> bool:
        cancellation_loops.append(asyncio.get_running_loop())
        return native_cancel(msg)

    monkeypatch.setattr(inner, "cancel", record_cancel)
    command.cancel()
    assert cancellation_loops == []
    await asyncio.wait_for(waiter, timeout=HANG_GUARD)
    assert cancellation_loops == [owner]
    assert inner.cancelled()
    command.dispose()


@pytest.mark.asyncio
async def test_execute_admits_before_returning_so_cancel_applies() -> None:
    import asyncio

    from vmx.commands.async_relay_command import AsyncRelayCommand

    log: list[str] = []

    async def task() -> None:
        log.append("start")
        await asyncio.sleep(0.05)
        log.append("end")

    command = AsyncRelayCommand.builder().task(task).build()
    command.execute()

    assert command.is_executing
    assert not command.can_execute()
    command.cancel()
    await asyncio.sleep(0.1)

    assert "end" not in log
    assert not command.is_executing
    command.dispose()


@pytest.mark.asyncio
async def test_execute_raises_the_start_notification_before_returning() -> None:
    import asyncio

    from vmx.commands.async_relay_command import AsyncRelayCommand

    async def task() -> None:
        await asyncio.sleep(0)

    command = AsyncRelayCommand.builder().task(task).build()
    events: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: events.append(command.is_executing))

    command.execute()

    assert events == [True]
    deadline = time.monotonic() + HANG_GUARD
    while len(events) < 2 and time.monotonic() < deadline:
        await asyncio.sleep(0.01)
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_throwing_start_observer_does_not_cancel_the_run() -> None:
    import asyncio

    from vmx.commands.async_relay_command import AsyncRelayCommand

    calls = 0

    async def task() -> None:
        nonlocal calls
        calls += 1
        await asyncio.sleep(0)

    command = AsyncRelayCommand.builder().task(task).build()
    failing = [True]

    def observer(_: object) -> None:
        if failing[0]:
            failing[0] = False
            raise RuntimeError("observer failed")

    command.can_execute_changed.subscribe(observer)

    command.execute()
    for _ in range(10):
        await asyncio.sleep(0)

    assert calls == 1
    assert not command.is_executing
    assert command.can_execute()
    command.dispose()


@pytest.mark.asyncio
async def test_throwing_start_observer_still_runs_the_body_and_notifies_the_release() -> None:
    """Issue #1328: observers that saw the start edge also see the release."""
    calls = 0

    async def task() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(task).build()
    seen: list[tuple[bool, bool]] = []
    failing = [True]

    def recorder(_: object) -> None:
        seen.append((command.is_executing, command.can_execute()))

    def thrower(_: object) -> None:
        if failing[0]:
            failing[0] = False
            raise RuntimeError("start observer failed")

    command.can_execute_changed.subscribe(recorder)
    command.can_execute_changed.subscribe(thrower)

    command.execute()

    for _ in range(10):
        await asyncio.sleep(0)
    assert calls == 1, "the task body runs once"
    assert seen == [(True, False), (False, True)]
    assert not command.is_executing
    assert command.can_execute()

    command.execute()
    deadline = time.monotonic() + HANG_GUARD
    while command.is_executing and time.monotonic() < deadline:
        await asyncio.sleep(0.01)
    assert calls == 2, "a later execute() runs the task body once more"
    command.dispose()


@pytest.mark.asyncio
async def test_start_observer_failure_does_not_cancel_the_run() -> None:
    """Issue #1909: a failing start observer is isolated; the run still starts."""

    async def task() -> None:
        await asyncio.sleep(0)

    class StartObserverError(Exception):
        pass

    class ReleaseObserverError(Exception):
        pass

    command = AsyncRelayCommand.builder().task(task).build()
    raised: list[type[Exception]] = [StartObserverError, ReleaseObserverError]

    def thrower(_: object) -> None:
        if raised:
            raise raised.pop(0)("observer failed")

    command.can_execute_changed.subscribe(thrower)

    command.execute()
    for _ in range(10):
        await asyncio.sleep(0)

    assert raised == [], "the start and release notifications both ran"
    assert not command.is_executing
    assert command.can_execute()
    command.dispose()


# ---------------------------------------------------------------------------
# A run that never starts releases its admission (issue #731, spec/04 §10.2)
# ---------------------------------------------------------------------------


@pytest.mark.asyncio
async def test_execute_task_cancelled_before_its_first_step_releases_the_admission() -> None:
    calls = 0

    async def task() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(task).build()
    events: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: events.append(command.is_executing))
    current = asyncio.current_task()
    before = asyncio.all_tasks()

    command.execute()

    (scheduled,) = asyncio.all_tasks() - before
    assert scheduled is not current
    scheduled.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert scheduled.cancelled()
    assert calls == 0
    assert command.is_executing is False
    assert command.can_execute() is True
    assert events == [True, False], "start and exactly one completion notification"

    await command.execute_async()
    assert calls == 1
    command.dispose()


@pytest.mark.asyncio
async def test_execute_task_cancelled_after_it_started_notifies_completion_once() -> None:
    started = asyncio.Event()

    async def task() -> None:
        started.set()
        await asyncio.Event().wait()

    command = AsyncRelayCommand.builder().task(task).build()
    events: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: events.append(command.is_executing))
    before = asyncio.all_tasks()

    command.execute()
    (scheduled,) = asyncio.all_tasks() - before
    await asyncio.wait_for(started.wait(), HANG_GUARD)
    scheduled.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert scheduled.done()
    assert command.is_executing is False
    assert command.can_execute() is True
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_execute_with_raising_task_factory_raises_and_releases_the_admission() -> None:
    calls = 0

    async def task() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(task).build()
    events: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: events.append(command.is_executing))
    loop = asyncio.get_running_loop()
    original = loop.get_task_factory()

    def factory(*_args: object, **_kwargs: object) -> asyncio.Task[None]:
        raise RuntimeError("task factory failed")

    loop.set_task_factory(factory)  # type: ignore[arg-type]
    try:
        with pytest.raises(RuntimeError, match="task factory failed"):
            command.execute()
    finally:
        loop.set_task_factory(original)

    assert calls == 0
    assert command.is_executing is False
    assert command.can_execute() is True
    assert events == [True, False], "start and exactly one completion notification"

    await command.execute_async()
    assert calls == 1
    command.dispose()


@pytest.mark.asyncio
async def test_raising_task_factory_error_wins_over_a_raising_completion_observer() -> None:
    async def task() -> None:
        pass

    command = AsyncRelayCommand.builder().task(task).build()
    notifications = 0

    def observer(_: object) -> None:
        nonlocal notifications
        notifications += 1
        if notifications == 2:
            raise ValueError("completion observer failed")

    command.can_execute_changed.subscribe(observer)
    loop = asyncio.get_running_loop()
    original = loop.get_task_factory()

    def factory(*_args: object, **_kwargs: object) -> asyncio.Task[None]:
        raise RuntimeError("task factory failed")

    loop.set_task_factory(factory)  # type: ignore[arg-type]
    try:
        with pytest.raises(RuntimeError, match="task factory failed"):
            command.execute()
    finally:
        loop.set_task_factory(original)

    assert notifications == 2
    assert command.is_executing is False
    assert command.can_execute() is True
    command.dispose()


class _HoldingBody:
    """A body that, once cancelled, ends only after ``release`` is set (#1618)."""

    def __init__(self) -> None:
        self.started = asyncio.Event()
        self.release = asyncio.Event()
        self.runs = 0

    async def __call__(self) -> None:
        self.runs += 1
        self.started.set()
        try:
            await asyncio.Event().wait()
        except asyncio.CancelledError:
            await self.release.wait()
            raise


def _record_is_executing(command: AsyncRelayCommand) -> list[bool]:
    events: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: events.append(command.is_executing))
    return events


@pytest.mark.asyncio
async def test_awaiter_cancel_keeps_the_run_in_flight_until_the_body_ends() -> None:
    body = _HoldingBody()
    command = AsyncRelayCommand.builder().task(body).build()
    events = _record_is_executing(command)
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(body.started.wait(), HANG_GUARD)

    run.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert not run.done()
    assert command.is_executing is True
    assert command.can_execute() is False
    await command.execute_async()
    assert body.runs == 1
    body.release.set()
    with pytest.raises(asyncio.CancelledError):
        await run
    assert command.is_executing is False
    assert command.can_execute() is True
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_wait_for_timeout_keeps_the_run_in_flight_until_the_body_ends() -> None:
    body = _HoldingBody()
    command = AsyncRelayCommand.builder().task(body).build()
    events = _record_is_executing(command)
    waiter = asyncio.create_task(asyncio.wait_for(command.execute_async(), 0.01))
    await asyncio.wait_for(body.started.wait(), HANG_GUARD)

    await asyncio.sleep(0.05)

    assert not waiter.done()
    assert command.is_executing is True
    assert command.can_execute() is False
    body.release.set()
    with pytest.raises(asyncio.TimeoutError):
        await waiter
    assert command.is_executing is False
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_cancelled_scheduled_execution_keeps_the_run_in_flight_until_the_body_ends() -> None:
    body = _HoldingBody()
    command = AsyncRelayCommand.builder().task(body).build()
    events = _record_is_executing(command)
    before = asyncio.all_tasks()
    command.execute()
    (scheduled,) = asyncio.all_tasks() - before
    await asyncio.wait_for(body.started.wait(), HANG_GUARD)

    scheduled.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert not scheduled.done()
    assert command.is_executing is True
    assert command.can_execute() is False
    body.release.set()
    with pytest.raises(asyncio.CancelledError):
        await scheduled
    assert command.is_executing is False
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_command_cancel_then_awaiter_cancel_keeps_the_run_in_flight() -> None:
    body = _HoldingBody()
    command = AsyncRelayCommand.builder().task(body).build()
    events = _record_is_executing(command)
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(body.started.wait(), HANG_GUARD)

    command.cancel()
    run.cancel()
    for _ in range(10):
        await asyncio.sleep(0)

    assert not run.done()
    assert command.is_executing is True
    assert command.can_execute() is False
    body.release.set()
    await run
    assert command.is_executing is False
    assert events == [True, False]
    command.dispose()


@pytest.mark.asyncio
async def test_second_awaiter_cancel_is_forwarded_to_the_body() -> None:
    body = _HoldingBody()
    command = AsyncRelayCommand.builder().task(body).build()
    run = asyncio.create_task(command.execute_async())
    await asyncio.wait_for(body.started.wait(), HANG_GUARD)

    run.cancel()
    for _ in range(10):
        await asyncio.sleep(0)
    assert command.is_executing is True

    run.cancel()
    await asyncio.wait((run,), timeout=HANG_GUARD)

    assert run.cancelled()
    assert command.is_executing is False
    command.dispose()


@pytest.mark.asyncio
async def test_execute_async_ignores_a_passed_parameter() -> None:
    """The task takes no argument, so a passed parameter never reaches it (spec 04 §10.1)."""
    calls = 0

    async def save() -> None:
        nonlocal calls
        calls += 1

    command = AsyncRelayCommand.builder().task(save).build()

    await command.execute_async("note-42")

    assert calls == 1
    assert command.is_executing is False
    command.dispose()
