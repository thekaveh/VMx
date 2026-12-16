"""Unit tests for the adapter's hub accessor (``views/adapter/_hub_accessor.py``, #1669).

ADR-0090 made ``hub`` a public read-only member of every VM, so the adapter reads only
that property and never the private ``_hub`` attribute.
"""

from __future__ import annotations

import pytest
from vmx import MessageHub

from notes_showcase.views.adapter._hub_accessor import resolve_hub


class _PublicHubVM:
    def __init__(self) -> None:
        self.hub: MessageHub[object] = MessageHub()


class _PrivateHubVM:
    """Holds its hub on the private attribute only. The adapter must not read it."""

    def __init__(self) -> None:
        self._hub: MessageHub[object] = MessageHub()


def test_resolve_hub_returns_the_public_hub() -> None:
    vm = _PublicHubVM()

    assert resolve_hub(vm) is vm.hub


def test_resolve_hub_does_not_fall_back_to_the_private_hub() -> None:
    with pytest.raises(AttributeError, match="no public 'hub'"):
        resolve_hub(_PrivateHubVM())
