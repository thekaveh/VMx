"""A hub and an immediate dispatcher, paired for tests."""

from __future__ import annotations

from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher, RxDispatcher
from vmx.services.message_hub import MessageHub


class TestServices:
    """A message hub and a dispatcher that a test owns and disposes."""

    __test__ = False  # tell pytest this is not a test class

    def __init__(self, hub: MessageHub[Message], dispatcher: Dispatcher) -> None:
        self._hub = hub
        self._dispatcher = dispatcher
        self._disposed = False

    @property
    def hub(self) -> MessageHub[Message]:
        return self._hub

    @property
    def dispatcher(self) -> Dispatcher:
        return self._dispatcher

    def dispose(self) -> None:
        """Dispose the hub once. Calling it again does nothing."""
        if not self._disposed:
            self._disposed = True
            self._hub.dispose()


def create_test_services() -> TestServices:
    """Return a new hub with an immediate dispatcher."""
    return TestServices(MessageHub[Message](), RxDispatcher.immediate())
