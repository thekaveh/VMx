"""Helpers that drive a coroutine without an event loop."""

from __future__ import annotations

from collections.abc import Coroutine
from typing import Any


def completes_without_suspending(coroutine: Coroutine[Any, Any, None]) -> bool:
    """Return whether *coroutine* returns at its first step, and close it otherwise."""
    try:
        coroutine.send(None)
    except StopIteration:
        return True
    coroutine.close()
    return False
