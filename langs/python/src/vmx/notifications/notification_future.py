"""The awaitable result of NotificationHub.post (spec/16 §2.1, ADR-0406)."""

from __future__ import annotations

import asyncio
from collections.abc import Generator
from concurrent.futures import Future
from typing import Any

from vmx.notifications.notification_reaction import NotificationReaction


class NotificationFuture(Future[NotificationReaction]):
    """The reaction to one post.

    A thread-safe ``concurrent.futures.Future``: ``result(timeout)`` blocks until
    the notification is resolved or the hub is disposed. It is also awaitable on
    any running event loop.
    """

    def __await__(self) -> Generator[Any, None, NotificationReaction]:
        return asyncio.wrap_future(self).__await__()
