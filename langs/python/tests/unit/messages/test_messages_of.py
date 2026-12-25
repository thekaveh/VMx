"""Unit tests and docs recipe for ``messages_of`` (spec/03 §7.5, informative).

The helper has no conformance ID (ADR-0032). The ``docs-snippet`` regions below
are checked into the Python getting-started guide and the messages services page.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

import pytest

from vmx import (
    NULL_DISPATCHER,
    ComponentVM,
    Message,
    MessageHub,
    PropertyChangedMessage,
    messages_of,
)


# docs-snippet:start request-message
@dataclass(frozen=True)
class NavigateRequest:
    """An application message: the hub carries any Message."""

    sender_object: object
    sender_name: str
    route: str


# docs-snippet:end request-message


def test_emits_only_instances_of_the_class_in_hub_order() -> None:
    hub: MessageHub[Message] = MessageHub()
    received: list[NavigateRequest] = []
    subscription = messages_of(hub, NavigateRequest).subscribe(received.append)
    first = NavigateRequest(None, "toolbar", "/a")
    other = PropertyChangedMessage.create(sender=object(), sender_name="x", property_name="p")
    second = NavigateRequest(None, "toolbar", "/b")

    hub.send(first)
    hub.send(other)
    hub.send(second)

    assert received == [first, second]
    subscription.dispose()


def test_disposed_subscription_receives_nothing() -> None:
    hub: MessageHub[Message] = MessageHub()
    received: list[NavigateRequest] = []
    subscription = messages_of(hub, NavigateRequest).subscribe(received.append)

    subscription.dispose()
    hub.send(NavigateRequest(None, "toolbar", "/a"))

    assert received == []


def test_rejects_a_subscripted_generic_at_the_call() -> None:
    hub: MessageHub[Message] = MessageHub()
    bad: Any = PropertyChangedMessage[Any]

    with pytest.raises(TypeError, match="needs a class"):
        messages_of(hub, bad)


def test_host_handler_is_typed_with_the_message_class() -> None:
    hub: MessageHub[Message] = MessageHub()
    toolbar = ComponentVM.builder().name("toolbar").services(hub, NULL_DISPATCHER).build()
    routes: list[str] = []

    # docs-snippet:start request-host
    # Subscribe the host before any view-model can send a request.
    def on_navigate(request: NavigateRequest) -> None:
        routes.append(request.route)  # typed: no isinstance test, no cast

    host = messages_of(hub, NavigateRequest).subscribe(on_navigate)

    hub.send(NavigateRequest(toolbar, toolbar.name, "/settings"))
    # docs-snippet:end request-host

    assert routes == ["/settings"]
    host.dispose()
