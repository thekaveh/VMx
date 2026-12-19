"""ForwardingCompositeVM is an aggregate change-stream source and delegates its surface."""

from __future__ import annotations

from typing import Any

import pytest
import reactivex as rx

from vmx import (
    AggregateChangeStream,
    ComponentVM,
    CompositeVM,
    ForwardingCompositeVM,
    MessageHub,
    RxDispatcher,
)


def _leaf(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def _composite(*children: ComponentVM) -> CompositeVM[ComponentVM]:
    composite: CompositeVM[ComponentVM] = (
        CompositeVM[ComponentVM]
        .builder()
        .name("parent")
        .children(lambda: list(children))
        .services(MessageHub(), RxDispatcher.immediate())
        .build()
    )
    composite.construct()
    return composite


def test_forwarding_composite_is_an_aggregate_change_stream_source() -> None:
    a, b = _leaf("a"), _leaf("b")
    inner = _composite(a, b)
    fwd = ForwardingCompositeVM(inner)

    assert fwd.snapshot() == (a, b)
    pulses: list[int] = []
    subscription = fwd.subscribe_membership(lambda: pulses.append(1))
    c = _leaf("c")
    fwd.append(c)
    assert pulses == [1]
    subscription.dispose()

    stream: AggregateChangeStream[ComponentVM] = AggregateChangeStream(
        fwd, lambda _item: rx.never()
    )
    reasons: list[Any] = []
    stream.observe().subscribe(lambda change: reasons.append(change.reason))
    del fwd[0]
    assert inner.snapshot() == (b, c)
    assert reasons  # the membership change reached the stream through the wrapper


def test_forwarding_composite_delegates_sequence_and_child_selection_surface() -> None:
    a, b = _leaf("a"), _leaf("b")
    inner = _composite(a, b)
    fwd = ForwardingCompositeVM(inner)

    assert fwd.index(b) == 1
    with pytest.raises(ValueError):
        fwd.index(_leaf("absent"))
    target: list[ComponentVM | None] = [None, None, None]
    fwd.copy_to(target, 1)  # type: ignore[arg-type]
    assert target == [None, a, b]

    assert fwd.supports_child_selection is inner.supports_child_selection is True
    fwd.select_child(b)
    assert inner.current is b
    assert fwd.current_child is b
    fwd.deselect_child(b)
    assert inner.current is None
    assert fwd.current_child is None
