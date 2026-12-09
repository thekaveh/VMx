"""DISP-015 — a subscription made after disposal receives completion only (ADR-0310)."""

from __future__ import annotations

from typing import Any

import pytest

from vmx.capabilities.expandable_state import ExpandableState
from vmx.commands import AsyncRelayCommand
from vmx.services import MessageHub


def _late_notifications(stream: Any) -> list[str]:
    seen: list[str] = []
    stream.subscribe(
        on_next=lambda _: seen.append("next"),
        on_error=lambda _: seen.append("error"),
        on_completed=lambda: seen.append("completed"),
    )
    return seen


@pytest.mark.conformance("DISP-015")
def test_disp_015_late_subscription_receives_completion_only() -> None:
    hub: MessageHub[Any] = MessageHub()
    state = ExpandableState()
    command = AsyncRelayCommand.builder().build()
    streams = [hub.messages, state.is_expanded_changed, command.errors]
    for owner in (hub, state, command):
        owner.dispose()

    for stream in streams:
        assert _late_notifications(stream) == ["completed"]
    assert hub._subject.is_disposed and state._changes.is_disposed and command._errors.is_disposed
