"""GroupVM, CompositeVM, CompositeVMOf and ForwardingCompositeVM share one lookup surface."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from vmx.components.builders import ComponentVMOfBuilder
from vmx.components.component_vm import ComponentVM, ComponentVMOf
from vmx.composites.builders import CompositeVMOfBuilder
from vmx.composites.composite_vm import CompositeVM
from vmx.forwarding.composite import ForwardingCompositeVM
from vmx.groups.builders import GroupVMBuilder
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB


def _leaf(name: str) -> ComponentVM:
    return ComponentVM.builder().name(name).with_null_services().build()


def _composite() -> Any:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("c")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    for name in ("a", "b", "c"):
        vm.append(_leaf(name))
    return vm


def _group() -> Any:
    vm: Any = (
        GroupVMBuilder()
        .name("g")
        .services(MessageHub(), RxDispatcher.immediate())
        .children(lambda: ())
        .build()
    )
    for name in ("a", "b", "c"):
        vm.add(_leaf(name))
    return vm


def _modeled() -> Any:
    hub: MessageHub = MessageHub()
    dispatcher = RxDispatcher.immediate()
    vm: Any = (
        CompositeVMOfBuilder[str, ComponentVMOf[str]]()
        .name("m")
        .services(hub, dispatcher)
        .children_models(lambda: ["a", "b", "c"])
        .child_model_to_child_view_model(
            lambda model: (
                ComponentVMOfBuilder[str]()
                .name(model)
                .model(model)
                .services(hub, dispatcher)
                .build()
            )
        )
        .build()
    )
    vm.construct()
    return vm


def _forwarding() -> Any:
    return ForwardingCompositeVM(_composite())


_FACTORIES: list[Callable[[], Any]] = [_composite, _group, _modeled, _forwarding]


@pytest.fixture(params=_FACTORIES, ids=["composite", "group", "modeled", "forwarding"])
def container(request: pytest.FixtureRequest) -> Any:
    factory: Callable[[], Any] = request.param
    return factory()


def test_index_raises_on_a_miss(container: Any) -> None:
    a, b = container[0], container[1]
    assert container.index(a) == 0
    assert container.index(b) == 1
    with pytest.raises(ValueError):
        container.index(_leaf("stranger"))


def test_index_of_returns_minus_one_on_a_miss(container: Any) -> None:
    b = container[1]
    assert container.index_of(b) == 1
    assert container.index_of(_leaf("stranger")) == -1


def test_slice_returns_a_list(container: Any) -> None:
    a, b = container[0], container[1]
    assert container[0:2] == [a, b]


def test_copy_to_writes_after_validation(container: Any) -> None:
    a, b, c = container[0], container[1], container[2]
    target: list[Any] = [None, None, None, None]
    container.copy_to(target, 1)
    assert target == [None, a, b, c]

    small: list[Any] = ["x", "y"]
    with pytest.raises(IndexError):
        container.copy_to(small, 0)
    assert small == ["x", "y"]

    untouched: list[Any] = [None, None, None]
    with pytest.raises(IndexError):
        container.copy_to(untouched, -1)
    assert untouched == [None, None, None]
