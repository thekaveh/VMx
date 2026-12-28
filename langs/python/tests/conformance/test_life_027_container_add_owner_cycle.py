"""Conformance test: LIFE-027 — a container add refuses an owner that sits under its member.

Per spec/02 §7.1 rule 1 and ADR-0510. The owner O registers the container M as a member,
the container K is added to M, and adding O to K would close an owner cycle.
"""

from __future__ import annotations

from typing import Any

import pytest

from vmx import ComponentVM, CompositeVM, MessageHub, RxDispatcher
from vmx.components.base import _ComponentVMBase


class _Leaf(ComponentVM):
    """A leaf VM whose ``register`` calls the member-disposal helper."""

    def register(self, member: _ComponentVMBase) -> _ComponentVMBase:
        return self._own_member(member)


@pytest.mark.conformance("LIFE-027")
def test_LIFE_027_container_add_refuses_an_owner_under_its_member() -> None:
    hub: MessageHub = MessageHub()
    dispatcher = RxDispatcher.immediate()
    owner = _Leaf(name="owner", hub=hub, dispatcher=dispatcher)
    member: CompositeVM[Any] = CompositeVM(name="member", hub=hub, dispatcher=dispatcher)
    assert owner.register(member) is member
    inner = CompositeVM[ComponentVM](name="inner", hub=hub, dispatcher=dispatcher)
    member.append(inner)

    with pytest.raises(ValueError):
        inner.append(owner)

    assert owner not in inner
    assert owner._ownership_parent is None
