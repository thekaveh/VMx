"""CMD-026 — with_parameter (spec/04-commands.md §9.5, ADR-0329)."""

from __future__ import annotations

import asyncio

import pytest

from vmx.commands import RelayCommandOf, confirm, with_parameter


@pytest.mark.conformance("CMD-026")
def test_cmd_026_with_parameter_reads_the_source_at_call_time() -> None:
    selected = ["locked"]
    received: list[str | None] = []
    remove = (
        RelayCommandOf[str]
        .builder()
        .predicate(lambda tag: tag != "locked")
        .task(received.append)
        .build()
    )
    bound = with_parameter(remove, lambda: selected[0])
    notes: list[None] = []
    bound.can_execute_changed.subscribe(notes.append)

    assert not bound.can_execute()
    selected[0] = "beta"
    bound.execute()

    async def yes() -> bool:
        return True

    selected[0] = "gamma"
    asyncio.run(confirm(bound, yes).execute_async())
    assert received == ["beta", "gamma"]

    remove.raise_can_execute_changed()
    assert len(notes) == 1
    bound.dispose()
    assert not bound.can_execute()
    remove.execute("delta")
    assert received == ["beta", "gamma", "delta"]
