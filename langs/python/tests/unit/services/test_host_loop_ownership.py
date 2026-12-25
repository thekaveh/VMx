"""Python host-loop ownership (#402). No conformance ID.

The host-stepped-loop region is shown in services-messages-dispatching.md
section 6.6.9.2; `make docs-check` keeps the two equal.
"""

from __future__ import annotations

import asyncio
import threading

import pytest

from vmx import AsyncRelayCommand


def _recording_command(ran_on: list[str], done: threading.Event) -> AsyncRelayCommand:
    async def task() -> None:
        ran_on.append(threading.current_thread().name)
        done.set()

    return AsyncRelayCommand.builder().task(task).build()


def test_execute_without_a_running_loop_runs_on_the_shared_runner_thread() -> None:
    ran_on: list[str] = []
    done = threading.Event()
    command = _recording_command(ran_on, done)

    command.execute()

    assert done.wait(3)
    assert ran_on == ["vmx-asyncio-runner"]


def test_execute_inside_a_running_loop_runs_on_that_loop() -> None:
    ran_on: list[str] = []
    done = threading.Event()
    command = _recording_command(ran_on, done)

    async def host() -> None:
        command.execute()
        while not done.is_set():
            await asyncio.sleep(0)

    asyncio.run(host())
    assert ran_on == [threading.current_thread().name]


def test_host_stepped_loop_runs_awaited_work_on_the_host_thread(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    ran_on: list[str] = []
    done = threading.Event()
    save_command = _recording_command(ran_on, done)
    started: list[str] = []
    original_start = threading.Thread.start

    def recording_start(self: threading.Thread) -> None:
        started.append(self.name)
        original_start(self)

    monkeypatch.setattr(threading.Thread, "start", recording_start)

    # docs-snippet:start host-stepped-loop
    loop = asyncio.new_event_loop()  # created, stepped and closed by the host

    def step_vmx_loop() -> None:
        """Run the callbacks that are ready, then return to the host."""
        loop.call_soon(loop.stop)
        loop.run_forever()

    task = loop.create_task(save_command.execute_async())
    # The host calls step_vmx_loop() from its own timer, on its own thread.
    # docs-snippet:end host-stepped-loop
    try:
        for _ in range(100):
            if task.done():
                break
            step_vmx_loop()
        assert task.done()
        assert task.exception() is None
        assert ran_on == [threading.current_thread().name]
        assert started == []
    finally:
        loop.close()


def test_host_stepped_loop_surfaces_a_failure_on_the_awaited_task() -> None:
    async def failing() -> None:
        raise ValueError("save failed")

    command = AsyncRelayCommand.builder().task(failing).build()
    loop = asyncio.new_event_loop()
    try:
        task = loop.create_task(command.execute_async())
        for _ in range(100):
            if task.done():
                break
            loop.call_soon(loop.stop)
            loop.run_forever()
        assert isinstance(task.exception(), ValueError)
    finally:
        loop.close()


def test_host_cancels_and_drains_before_closing_its_loop() -> None:
    started = threading.Event()

    async def never_finishes() -> None:
        started.set()
        await asyncio.Event().wait()

    command = AsyncRelayCommand.builder().task(never_finishes).build()
    loop = asyncio.new_event_loop()
    try:
        task = loop.create_task(command.execute_async())
        for _ in range(100):
            if started.is_set():
                break
            loop.call_soon(loop.stop)
            loop.run_forever()
        task.cancel()
        for _ in range(100):
            if not asyncio.all_tasks(loop):
                break
            loop.call_soon(loop.stop)
            loop.run_forever()
        assert not asyncio.all_tasks(loop)
        assert task.done()
        assert not command.is_executing
    finally:
        loop.close()
