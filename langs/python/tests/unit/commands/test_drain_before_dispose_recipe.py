"""Executable form of the drain-before-dispose recipe (#1616, ADR-0419).

The block between the docs-snippet markers is shown verbatim, dedented, in
docs/content/primitives/disposal-contract.md; `make docs-check` keeps them equal.
"""

from __future__ import annotations

import asyncio

from vmx import AsyncRelayCommand


async def test_owner_drains_its_run_before_dispose() -> None:
    finished: list[str] = []
    release = asyncio.Event()

    async def export() -> None:
        try:
            await release.wait()
        finally:
            await asyncio.sleep(0)  # cleanup that awaits
            finished.append("export")

    export_command = AsyncRelayCommand.builder().task(export).build()

    # docs-snippet:start drain-before-dispose
    # The owner keeps each awaitable that it starts.
    run = asyncio.ensure_future(export_command.execute_async())
    await asyncio.sleep(0)

    # Shutdown: cancel, wait for the run to end, then dispose.
    export_command.cancel()
    await asyncio.gather(run, return_exceptions=True)
    export_command.dispose()
    # docs-snippet:end drain-before-dispose

    assert finished == ["export"]
