"""Conformance test: LIFE-025 — member registration refuses a view-model that has an owner.

Registering a view-model that has a composite, group or aggregate parent, or
that another view-model registered, raises ``ValueError`` and registers
nothing. Registering an owner above the registering view-model raises the
self-registration ``RuntimeError``. A repeat by the same view-model keeps one
registration (spec/02 §7.1, ADR-0403).
"""

from __future__ import annotations

from typing import Any

import pytest

from vmx import ComponentVM, CompositeVM, ConstructionStatus, MessageHub, RxDispatcher
from vmx.components.base import _ComponentVMBase


class _Leaf(ComponentVM):
    """A leaf VM whose ``register`` calls the member-disposal helper."""

    def register(self, member: _ComponentVMBase) -> _ComponentVMBase:
        return self._own_member(member)


@pytest.mark.conformance("LIFE-025")
def test_LIFE_025_member_registration_refuses_an_owned_view_model() -> None:
    hub: MessageHub[Any] = MessageHub()
    dispatcher = RxDispatcher.immediate()
    child = _Leaf(name="child", hub=hub, dispatcher=dispatcher)
    container = CompositeVM[ComponentVM](name="container", hub=hub, dispatcher=dispatcher)
    container.append(child)
    container.construct()
    leaf = _Leaf(name="leaf", hub=hub, dispatcher=dispatcher)
    other = _Leaf(name="other", hub=hub, dispatcher=dispatcher)
    shared = _Leaf(name="shared", hub=hub, dispatcher=dispatcher)
    shared.construct()
    assert other.register(shared) is shared
    assert other.register(shared) is shared
    assert child.status is ConstructionStatus.CONSTRUCTED

    with pytest.raises(ValueError):
        leaf.register(child)
    with pytest.raises(ValueError):
        leaf.register(shared)
    with pytest.raises(RuntimeError, match="cycle"):
        child.register(container)
    with pytest.raises(RuntimeError, match="cycle"):
        shared.register(other)

    leaf.dispose()
    assert child.status is ConstructionStatus.CONSTRUCTED
    assert child in container
    assert shared.status is ConstructionStatus.CONSTRUCTED

    child.dispose()
    assert container.status is ConstructionStatus.CONSTRUCTED

    other.dispose()
    assert shared.status is ConstructionStatus.DISPOSED
