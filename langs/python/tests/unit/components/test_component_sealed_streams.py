"""ComponentVM.property_changed is a sealed Observable, not the raw subject."""

from __future__ import annotations

from typing import Any

from reactivex.subject import Subject

from vmx.components.builders import ComponentVMBuilder
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


def _hub() -> MessageHub[Any]:
    return MessageHub()


def _dispatcher() -> RxDispatcher:
    return RxDispatcher.immediate()


def _assert_sealed(observable: object) -> None:
    """A sealed observable exposes neither ``on_next`` nor ``dispose``."""
    assert not isinstance(observable, Subject)
    assert not hasattr(observable, "on_next")
    assert not hasattr(observable, "on_completed")
    assert not hasattr(observable, "dispose")


def test_vmx_013_component_property_changed_is_sealed() -> None:
    vm = ComponentVMBuilder().name("c").services(_hub(), _dispatcher()).build()

    observable = vm.property_changed
    _assert_sealed(observable)
    # Not the raw internal subject — so external code cannot inject/tear it down.
    assert observable is not vm._property_changed_subject

    # Subscription behaviour preserved.
    received: list[str] = []
    observable.subscribe(on_next=received.append)
    vm.construct()
    assert "status" in received
