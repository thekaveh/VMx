"""Conformance test: AGG-009 — an aggregate refuses a registered member and keeps it.

A factory that returns a view-model that another view-model registered with
``_own_member`` is refused like an owned component, and no failed population
disposes that member (spec/08 §2, ADR-0407).
"""

from __future__ import annotations

from typing import Any

import pytest

from vmx import AggregateVM2Builder, ComponentVM, ConstructionStatus, MessageHub, RxDispatcher

HUB: MessageHub = MessageHub()
DISPATCHER = RxDispatcher.immediate()


class _Leaf(ComponentVM):
    """A leaf VM that exposes the protected registration helper."""

    def register(self, member: Any) -> Any:
        return self._own_member(member)


def _leaf(name: str) -> _Leaf:
    return _Leaf(name=name, hub=HUB, dispatcher=DISPATCHER)


def _fail() -> ComponentVM:
    raise RuntimeError("slot 2 fails")


@pytest.mark.conformance("AGG-009")
def test_AGG_009_aggregate_refuses_a_member_and_no_cleanup_disposes_it() -> None:
    holder = _leaf("holder")
    member = holder.register(_leaf("member"))
    fresh = _leaf("fresh")
    refused = (
        AggregateVM2Builder[ComponentVM, ComponentVM]()
        .name("refused")
        .services(HUB, DISPATCHER)
        .component_1(lambda: member)
        .component_2(lambda: fresh)
        .build()
    )
    with pytest.raises(ValueError):
        refused.construct()
    assert member.status is ConstructionStatus.DESTRUCTED
    assert fresh.status is ConstructionStatus.DISPOSED  # AGG-008 still holds

    failed = (
        AggregateVM2Builder[ComponentVM, ComponentVM]()
        .name("failed")
        .services(HUB, DISPATCHER)
        .component_1(lambda: member)
        .component_2(_fail)
        .build()
    )
    with pytest.raises(RuntimeError):
        failed.construct()
    assert member.status is ConstructionStatus.DESTRUCTED

    holder.dispose()
    assert member.status is ConstructionStatus.DISPOSED
