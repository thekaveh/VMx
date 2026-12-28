"""Conformance tests: DISC-011 — active_changed delivers nested key changes in order.

Per spec/22 (DiscriminatorVM) and ADR-0474 §2.
"""

from __future__ import annotations

import pytest

from vmx.state import DiscriminatorVM


@pytest.mark.conformance("DISC-011")
def test_DISC_011_active_changed_delivers_the_keys_in_order_to_every_subscriber() -> None:
    vm: DiscriminatorVM[str] = DiscriminatorVM("a")
    first: list[str] = []
    second: list[str] = []

    def on_first(key: str) -> None:
        first.append(key)
        if key == "b":
            vm.set_active_key("c")

    vm.active_changed.subscribe(on_first)
    vm.active_changed.subscribe(second.append)

    vm.set_active_key("b")

    assert first == ["b", "c"]
    assert second == ["b", "c"]
    assert vm.active_key == "c"


@pytest.mark.conformance("DISC-011")
def test_DISC_011_disposal_inside_a_delivery_drops_the_waiting_key() -> None:
    vm: DiscriminatorVM[str] = DiscriminatorVM("a")
    second: list[str] = []
    completions: list[bool] = []

    def on_first(key: str) -> None:
        if key == "b":
            vm.set_active_key("c")
            vm.dispose()

    vm.active_changed.subscribe(on_first)
    vm.active_changed.subscribe(second.append, on_completed=lambda: completions.append(True))

    vm.set_active_key("b")

    # Disposal completes the stream at once, so the current key does not reach the
    # later subscriber, and the waiting key "c" is dropped (ADR-0474 §2).
    assert "c" not in second
    assert completions == [True]
