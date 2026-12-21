"""messages_of — typed observable of one message class on a hub.

Convenience helper over the message hub (spec/03-messages.md §7.5). Replaces the
``isinstance`` test that a subscriber to one application message type otherwise
writes in every handler. reactivex has no ``of_type`` operator, and its
``filter`` keeps the source element type, so a filtered hub stream stays
``Observable[Message]``; this helper returns ``Observable[TMsg]``.

This helper is informative-only (ADR-0032); the underlying ``messages`` stream on
the hub is the conformance-tested contract.
"""

from __future__ import annotations

from typing import TYPE_CHECKING, Any, TypeVar, cast

from reactivex import Observable
from reactivex import operators as ops

from vmx.messages.protocols import Message

if TYPE_CHECKING:
    from vmx.services.message_hub import MessageHubProto

TMsg = TypeVar("TMsg", bound=Message)


def messages_of(hub: MessageHubProto[Any], message_type: type[TMsg]) -> Observable[TMsg]:
    """Return the hub messages that are instances of *message_type*, typed as that class.

    The stream emits each matching message once, in hub order, including
    instances of subclasses of *message_type*. It is hot, as ``hub.messages``
    is: a subscriber sees only messages sent after it subscribes. Dispose the
    subscription to stop receiving; a view-model can pass it to ``self._own``.
    A non-class argument, such as a subscripted generic, raises ``TypeError`` at the call.

    Example::

        # on_navigate(request: NavigateRequest) is type-checked without a cast.
        messages_of(hub, NavigateRequest).subscribe(on_navigate)
    """
    try:
        isinstance(None, message_type)
    except TypeError as error:
        raise TypeError(
            f"messages_of needs a class to test with isinstance, got {message_type!r}"
        ) from error
    # ops.filter keeps the source element type, so the cast is required.
    return cast(
        "Observable[TMsg]",
        hub.messages.pipe(ops.filter(lambda message: isinstance(message, message_type))),
    )
