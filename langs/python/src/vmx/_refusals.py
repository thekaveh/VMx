"""Refusal exceptions that the containers raise, one factory per text.

Each factory returns the exception and the caller raises it, so a text is
written once and each call site keeps its own ``raise``. The texts are matched
by tests, so they must not change.
"""

from __future__ import annotations


def transaction_in_progress() -> RuntimeError:
    """A membership change is refused while another transaction is open."""
    return RuntimeError("container membership transaction is already in progress")


def container_disposing() -> RuntimeError:
    """A child is refused while the container is disposing."""
    return RuntimeError("cannot attach a child while the container is disposing")


def child_is_none() -> ValueError:
    """A ``None`` child is refused."""
    return ValueError("child must not be None")
