"""Unit tests for ``AsyncRelayCommand.when_idle`` (spec/04 §10.7, ADR-0468)."""

from __future__ import annotations

import asyncio
import contextlib
import gc
import threading
import time
from collections.abc import Awaitable, Callable

import pytest

from tests.coroutines import completes_without_suspending
from tests.liveness import HANG_GUARD, join_thread, wait_event
from vmx import AsyncRelayCommand


async def _turns(count: int = 10) -> None:
    for _ in range(count):
        await asyncio.sleep(0)


async def _settle(command: AsyncRelayCommand) -> None:
    await asyncio.wait_for(command.when_idle(), HANG_GUARD)


def _gated() -> tuple[AsyncRelayCommand, asyncio.Event]:
    """A command whose body ignores cancellation until the event is set.

    The body has a deadline, so a failed test cannot hold its event loop open.
    """
    release = asyncio.Event()

    async def body() -> None:
        deadline = time.monotonic() + HANG_GUARD
        while not release.is_set() and time.monotonic() < deadline:
            with contextlib.suppress(asyncio.CancelledError):
                await asyncio.sleep(0.001)

    return AsyncRelayCommand.builder().task(body).build(), release


@pytest.mark.parametrize("fire_and_forget", [True, False])
async def test_a_faulting_run_settles_without_raising(fire_and_forget: bool) -> None:
    async def body() -> None:
        await asyncio.sleep(0)
        raise ValueError("boom")

    command = AsyncRelayCommand.builder().task(body).throw_on_cancel().build()
    errors: list[BaseException] = []
    command.errors.subscribe(errors.append)
    run: asyncio.Task[None] | None = None
    if fire_and_forget:
        command.execute()
    else:
        run = asyncio.create_task(command.execute_async())
        await asyncio.sleep(0)

    await _settle(command)

    assert command.is_executing is False
    if run is not None:
        with pytest.raises(ValueError, match="boom"):
            await run
        assert errors == []
    else:
        await _turns()
        assert [str(error) for error in errors] == ["boom"]


async def test_a_run_started_by_the_completion_notification_is_not_waited_for() -> None:
    releases = [asyncio.Event(), asyncio.Event()]
    runs = 0

    async def body() -> None:
        nonlocal runs
        runs += 1
        await releases[runs - 1].wait()

    command = AsyncRelayCommand.builder().task(body).build()

    def restart(_: None) -> None:
        if not command.is_executing and runs == 1:
            command.execute()

    command.can_execute_changed.subscribe(restart)
    command.execute()
    first = asyncio.create_task(command.when_idle())
    await _turns()

    releases[0].set()
    await asyncio.wait_for(first, HANG_GUARD)
    assert command.is_executing is True, "the second run is still in flight"

    second = asyncio.create_task(command.when_idle())
    await _turns()
    assert runs == 2
    assert not second.done(), "a wait that starts now covers the second run"
    releases[1].set()
    await asyncio.wait_for(second, HANG_GUARD)
    assert command.is_executing is False


async def test_a_wait_after_dispose_covers_the_run_that_still_runs() -> None:
    command, release = _gated()
    notifications: list[bool] = []
    command.can_execute_changed.subscribe(lambda _: notifications.append(command.is_executing))
    command.execute()
    await _turns()

    before = asyncio.create_task(command.when_idle())
    command.dispose()
    after = asyncio.create_task(command.when_idle())
    await _turns()
    assert not before.done()
    assert not after.done()
    assert command.is_executing is True

    release.set()
    await asyncio.wait_for(asyncio.gather(before, after), HANG_GUARD)
    assert command.is_executing is False
    assert notifications == [True, True], "the start and the one disposal notification"


async def test_a_cancelled_waiter_leaves_the_run_and_the_other_waiters_alone() -> None:
    command, release = _gated()
    command.execute()
    await _turns()
    cancelled = asyncio.create_task(command.when_idle())
    other = asyncio.create_task(command.when_idle())
    await _turns()

    cancelled.cancel()
    with pytest.raises(asyncio.CancelledError):
        await cancelled
    with pytest.raises(asyncio.TimeoutError):
        await asyncio.wait_for(command.when_idle(), 0.001)
    await _turns()
    assert command.is_executing is True
    assert not other.done()
    settlement = command._settlement
    assert settlement is not None
    assert settlement._waiters is not None
    assert len(settlement._waiters) == 1, "a waiter that gave up is forgotten at once"

    release.set()
    await asyncio.wait_for(other, HANG_GUARD)
    command.dispose()


async def test_a_waiter_that_is_cancelled_while_the_run_settles_is_left_alone() -> None:
    command, release = _gated()
    loop_failures: list[dict[str, object]] = []
    asyncio.get_running_loop().set_exception_handler(
        lambda _, context: loop_failures.append(context)
    )
    command.execute()
    cancelled = asyncio.create_task(command.when_idle())
    other = asyncio.create_task(command.when_idle())
    await _turns()

    # In the completion notification both waiters are still registered. The
    # settlement then wakes them in the same turn in which one is cancelled.
    def cancel_one(_: None) -> None:
        if not command.is_executing:
            cancelled.cancel()

    command.can_execute_changed.subscribe(cancel_one)
    release.set()
    await asyncio.wait_for(other, HANG_GUARD)
    with pytest.raises(asyncio.CancelledError):
        await cancelled
    await _turns()
    assert loop_failures == []


async def test_a_wait_from_a_subscriber_covers_the_rest_of_the_notification() -> None:
    command, release = _gated()
    order: list[str] = []
    settled_too_early: list[bool] = []
    waiters: list[asyncio.Task[None]] = []

    async def wait(label: str) -> None:
        await command.when_idle()
        order.append(f"{label} idle")

    def on_changed(_: None) -> None:
        label = "start" if command.is_executing else "completion"
        settled_too_early.append(completes_without_suspending(command.when_idle()))
        waiters.append(asyncio.create_task(wait(label)))

    command.can_execute_changed.subscribe(on_changed)
    command.can_execute_changed.subscribe(
        lambda _: order.append("started" if command.is_executing else "completed")
    )
    command.execute()
    await _turns()
    release.set()
    await _settle(command)
    await asyncio.wait_for(asyncio.gather(*waiters), HANG_GUARD)

    assert settled_too_early == [False, False]
    assert order[:2] == ["started", "completed"]
    assert sorted(order[2:]) == ["completion idle", "start idle"]


async def test_a_failing_subscriber_does_not_stop_the_settlement() -> None:
    command, release = _gated()
    calls = 0

    def fail(_: None) -> None:
        nonlocal calls
        calls += 1
        raise RuntimeError("observer failed")

    command.can_execute_changed.subscribe(fail)
    command.execute()
    release.set()
    await _settle(command)
    assert calls == 2


async def test_a_run_that_never_starts_settles(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    command, _ = _gated()
    loop = asyncio.get_running_loop()
    create_task = loop.create_task
    tasks: list[asyncio.Task[None]] = []

    def recording(coroutine: Awaitable[None], **options: object) -> asyncio.Task[None]:
        task: asyncio.Task[None] = create_task(coroutine, **options)  # type: ignore[arg-type]
        tasks.append(task)
        return task

    with monkeypatch.context() as patch:
        patch.setattr(loop, "create_task", recording)
        command.execute()
    tasks[0].cancel()
    await _settle(command)
    assert command.is_executing is False


async def test_a_start_that_is_interrupted_settles() -> None:
    command, _ = _gated()

    def interrupt(_: None) -> None:
        if command.is_executing:
            raise KeyboardInterrupt

    command.can_execute_changed.subscribe(interrupt)
    with pytest.raises(KeyboardInterrupt):
        command.execute()
    await _settle(command)


async def test_cancel_ends_a_body_that_waits_for_its_own_run() -> None:
    commands: list[AsyncRelayCommand] = []

    async def body() -> None:
        await commands[0].when_idle()

    command = AsyncRelayCommand.builder().task(body).build()
    commands.append(command)
    run = asyncio.create_task(command.execute_async())
    await _turns()
    assert not run.done(), "a run cannot settle before its body ends"

    command.cancel()
    await asyncio.wait_for(run, HANG_GUARD)
    assert command.is_executing is False


def _background_command() -> tuple[AsyncRelayCommand, Callable[[], None]]:
    """A command that runs on the VMx background loop until the returned function is called."""
    started = threading.Event()
    release = threading.Event()

    async def body() -> None:
        started.set()
        while not release.is_set():
            await asyncio.sleep(0.001)

    command = AsyncRelayCommand.builder().task(body).build()
    command.execute()
    assert wait_event(started)
    return command, release.set


def test_waiters_on_other_event_loops_are_woken() -> None:
    command, release = _background_command()
    waiting = threading.Barrier(5)
    states: list[bool] = []

    async def wait() -> None:
        task = asyncio.create_task(command.when_idle())
        await _turns(2)
        waiting.wait(HANG_GUARD)
        await asyncio.wait_for(task, HANG_GUARD)
        states.append(command.is_executing)

    threads = [threading.Thread(target=lambda: asyncio.run(wait()), daemon=True) for _ in range(4)]
    for thread in threads:
        thread.start()
    waiting.wait(HANG_GUARD)
    assert states == []
    release()
    for thread in threads:
        join_thread(thread, HANG_GUARD)
    assert states == [False] * 4


def test_a_waiter_whose_loop_is_closed_does_not_stop_the_others(
    caplog: pytest.LogCaptureFixture,
) -> None:
    command, release = _background_command()
    closed = asyncio.new_event_loop()
    abandoned = closed.create_task(command.when_idle())
    closed.run_until_complete(asyncio.sleep(0))
    closed.close()

    async def wait() -> None:
        task = asyncio.create_task(command.when_idle())
        await asyncio.sleep(0)
        release()
        await asyncio.wait_for(task, HANG_GUARD)

    asyncio.run(wait())
    assert command.is_executing is False
    assert not abandoned.done()
    assert caplog.records == []
    abandoned.get_coro().close()
    del abandoned
    gc.collect()


def test_a_loop_that_refuses_the_wake_up_does_not_stop_the_others(
    caplog: pytest.LogCaptureFixture, monkeypatch: pytest.MonkeyPatch
) -> None:
    command, release = _background_command()
    errors: list[BaseException] = []
    command.errors.subscribe(errors.append)
    refusing = asyncio.new_event_loop()
    abandoned = refusing.create_task(command.when_idle())
    refusing.run_until_complete(asyncio.sleep(0))

    def refuse(*_: object, **__: object) -> None:
        raise RuntimeError("the host of the loop was deleted")  # and the loop is not closed

    async def wait() -> None:
        task = asyncio.create_task(command.when_idle())
        await asyncio.sleep(0)
        release()
        await asyncio.wait_for(task, HANG_GUARD)

    with monkeypatch.context() as patch:
        patch.setattr(refusing, "call_soon_threadsafe", refuse)
        asyncio.run(wait())
    assert command.is_executing is False
    assert errors == []
    assert [getattr(record, "vmx_channel", None) for record in caplog.records] == [
        "AsyncRelayCommand.when_idle"
    ]

    abandoned.cancel()
    refusing.run_until_complete(asyncio.gather(abandoned, return_exceptions=True))
    refusing.close()
