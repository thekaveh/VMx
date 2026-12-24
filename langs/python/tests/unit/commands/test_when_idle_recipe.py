"""Executable form of the cancel-and-wait recipe (#1617, ADR-0468).

The block between the docs-snippet markers is shown verbatim, dedented, in
docs/content/primitives/disposal-contract.md; `make docs-check` keeps them equal.
"""

from __future__ import annotations

import asyncio

from vmx import AsyncRelayCommand


async def test_owner_waits_for_a_run_that_it_started_with_execute() -> None:
    finished: list[str] = []
    started = asyncio.Event()

    async def query() -> None:
        started.set()
        try:
            await asyncio.Event().wait()
        finally:
            await asyncio.sleep(0.001)  # cleanup that awaits
            finished.append("query")

    query_command = AsyncRelayCommand.builder().task(query).build()

    query_command.execute()
    await started.wait()

    # docs-snippet:start when-idle
    # execute() started a run of query_command, and it can still be in flight.
    # Shutdown: cancel, wait until the run has settled, then dispose.
    query_command.cancel()
    await query_command.when_idle()
    query_command.dispose()
    # docs-snippet:end when-idle

    assert finished == ["query"]
