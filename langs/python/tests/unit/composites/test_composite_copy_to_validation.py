"""CompositeVM.copy_to validates before it writes."""

from __future__ import annotations

from typing import Any

import pytest

from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


def _composite(*names: str) -> CompositeVM[ComponentVM]:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("c")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    for name in names:
        vm.append(ComponentVM.builder().name(name).with_null_services().build())
    return vm


def test_copy_to_validates_before_writing() -> None:
    sut = _composite("a", "b", "c")
    small: list[Any] = ["x", "y"]
    with pytest.raises(IndexError):
        sut.copy_to(small, 0)
    assert small == ["x", "y"]

    target: list[Any] = [None, None, None]
    with pytest.raises(IndexError):
        sut.copy_to(target, -1)
    assert target == [None, None, None]
