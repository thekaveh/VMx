"""RelayCommand.can_execute_changed is a sealed Observable, not the raw subject."""

from __future__ import annotations

from typing import Any

from reactivex.subject import Subject

from vmx.commands.relay_command import RelayCommand


def _assert_sealed(observable: object) -> None:
    """A sealed observable exposes neither ``on_next`` nor ``dispose``."""
    assert not isinstance(observable, Subject)
    assert not hasattr(observable, "on_next")
    assert not hasattr(observable, "on_completed")
    assert not hasattr(observable, "dispose")


def test_vmx_013_relay_command_can_execute_changed_is_sealed() -> None:
    trigger: Subject[object] = Subject()
    cmd = RelayCommand.builder().task(lambda: None).triggers(trigger).build()

    observable = cmd.can_execute_changed
    _assert_sealed(observable)
    assert observable is not cmd._can_execute_changed_subject

    received: list[Any] = []
    observable.subscribe(on_next=received.append)
    trigger.on_next(None)
    assert len(received) == 1
