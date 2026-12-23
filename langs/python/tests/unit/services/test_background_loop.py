"""The public shared background loop entry point (#574). No conformance ID."""

from __future__ import annotations

import asyncio
import threading
from concurrent.futures import CancelledError, Future

import pytest

import vmx
import vmx._asyncio_runner
import vmx.services
from vmx import submit_background

RUNNER = "vmx-asyncio-runner"
TIMEOUT = 5.0


async def _thread_name() -> str:
    return threading.current_thread().name


def test_submit_background_is_public() -> None:
    assert "submit_background" in vmx.__all__
    assert "submit_background" in vmx.services.__all__
    assert vmx.services.submit_background is submit_background
    assert vmx._asyncio_runner.submit_background is submit_background


def test_without_a_running_loop_runs_on_the_shared_runner_thread() -> None:
    future = submit_background(_thread_name())

    assert isinstance(future, Future)
    assert future.result(timeout=TIMEOUT) == RUNNER


def test_inside_a_running_loop_still_runs_on_the_shared_runner_thread() -> None:
    async def main() -> str:
        return await asyncio.wrap_future(submit_background(_thread_name()))

    assert asyncio.run(main()) == RUNNER


def test_concurrent_callers_share_one_runner_thread() -> None:
    results: list[str] = []
    lock = threading.Lock()

    def call() -> None:
        name = submit_background(_thread_name()).result(timeout=TIMEOUT)
        with lock:
            results.append(name)

    threads = [threading.Thread(target=call) for _ in range(8)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(timeout=TIMEOUT)

    assert results == [RUNNER] * 8
    assert [t.name for t in threading.enumerate()].count(RUNNER) == 1


def test_a_failure_surfaces_on_the_future() -> None:
    async def fail() -> None:
        raise ValueError("boom")

    future = submit_background(fail())

    with pytest.raises(ValueError, match="boom"):
        future.result(timeout=TIMEOUT)


def test_cancelling_the_future_cancels_the_task_on_the_loop() -> None:
    started = threading.Event()
    cancelled = threading.Event()

    async def wait_forever() -> None:
        started.set()
        try:
            await asyncio.Event().wait()
        except asyncio.CancelledError:
            cancelled.set()
            raise

    future = submit_background(wait_forever())
    assert started.wait(TIMEOUT)

    assert future.cancel()
    with pytest.raises(CancelledError):
        future.result(timeout=TIMEOUT)
    assert cancelled.wait(TIMEOUT)


async def _load_series(symbol: str) -> str:
    await asyncio.sleep(0)
    return f"{symbol}: loaded"


def test_recipe_starts_a_load_from_synchronous_code_and_keeps_its_future() -> None:
    # docs-snippet:start submit-background
    from vmx import submit_background

    def start_load(symbol: str) -> Future[str]:
        """Start a load from synchronous code; the caller keeps the Future."""
        return submit_background(_load_series(symbol))

    future = start_load("ACME")
    assert future.result(timeout=5) == "ACME: loaded"
    # docs-snippet:end submit-background
