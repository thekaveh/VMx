"""Conformance tests: COL-094 — a failed token-page fetch fails through the
command that triggered it, changes no state, and publishes nothing
(spec 21 §6.2)."""

from __future__ import annotations

import pytest

from vmx.collections.token_paged_composition import TokenPagedComposition

Page = tuple[list[int], str | None]


class Backend:
    """The first page loads once; the next fetch fails while ``error`` is set."""

    def __init__(self) -> None:
        self.error: Exception | None = None

    async def fetch(self, token: str | None) -> Page:
        if self.error is not None:
            raise self.error
        return ([1, 2], "t2") if token is None else ([3, 4], "t3")


def _trace(sut: TokenPagedComposition[int, str]) -> list[str]:
    """Records what the pager publishes. A command's own in-flight
    ``can_execute_changed`` flips belong to the command (chapter 04), so each
    test records the other command's signal, which only a commit re-sends."""
    trace: list[str] = []
    sut.on_collection_changed.subscribe(lambda event: trace.append(f"collection:{event.action}"))
    sut.on_property_changed.subscribe(lambda name: trace.append(f"property:{name}"))
    return trace


@pytest.mark.conformance("COL-094")
async def test_COL_094_failed_load_fails_through_the_command_and_changes_nothing() -> None:
    api = Backend()
    sut = TokenPagedComposition(fetch_next=api.fetch)
    await sut.load_more_command.execute_async()
    api.error = RuntimeError("offline")
    trace = _trace(sut)
    sut.refresh_command.can_execute_changed.subscribe(
        lambda _: trace.append("refresh:can_execute_changed")
    )

    with pytest.raises(RuntimeError, match="offline"):
        await sut.load_more_command.execute_async()

    assert sut.items == [1, 2]
    assert sut.current_token == "t2"
    assert sut.has_more is True
    assert trace == []
    assert sut.load_more_command.is_executing is False


@pytest.mark.conformance("COL-094")
async def test_COL_094_failed_refresh_fails_through_the_command_and_changes_nothing() -> None:
    api = Backend()
    sut = TokenPagedComposition(fetch_next=api.fetch)
    await sut.load_more_command.execute_async()
    api.error = RuntimeError("offline")
    trace = _trace(sut)
    sut.load_more_command.can_execute_changed.subscribe(
        lambda _: trace.append("load_more:can_execute_changed")
    )

    with pytest.raises(RuntimeError, match="offline"):
        await sut.refresh_command.execute_async()

    assert sut.items == [1, 2]
    assert sut.current_token == "t2"
    assert sut.has_more is True
    assert trace == []
    assert sut.refresh_command.is_executing is False


@pytest.mark.conformance("COL-094")
async def test_COL_094_load_after_a_failed_fetch_commits_normally() -> None:
    api = Backend()
    sut = TokenPagedComposition(fetch_next=api.fetch)
    await sut.load_more_command.execute_async()
    api.error = RuntimeError("offline")
    with pytest.raises(RuntimeError, match="offline"):
        await sut.load_more_command.execute_async()
    api.error = None

    await sut.load_more_command.execute_async()

    assert sut.items == [1, 2, 3, 4]
    assert sut.current_token == "t3"
