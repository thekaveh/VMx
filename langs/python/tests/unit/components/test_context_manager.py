"""Context-manager protocol of the Python view-models (ADR-0346, ADR-0471).

Leaving a ``with`` block disposes the view-model on every exit path, and the
block never constructs it. The snippet between the docs-snippet markers is shown
verbatim, dedented, in docs/content/getting-started/python.md; ``make docs-check``
keeps them equal.
"""

from __future__ import annotations

import asyncio
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from typing import Any

import pytest
from reactivex.testing import TestScheduler

from vmx import (
    NULL_DISPATCHER,
    ComponentVM,
    CompositeVM,
    DiscriminatorVM,
    FilteredCompositeVM,
    FormVM,
    Message,
    MessageHub,
    ModalVM,
)
from vmx.composites.builders import CompositeVMBuilder
from vmx.lifecycle.status import ConstructionStatus
from vmx.notifications import ConfirmationVM, Notification, NotificationHub, NotificationType

Case = tuple[Any, Callable[[], bool]]
CaseFactory = Callable[[], Awaitable[Case]]


@dataclass(frozen=True)
class _Model:
    value: str


async def _persist(_: _Model) -> None:
    return None


def _boom() -> None:
    raise RuntimeError("construct failed")


def _component(on_construct: Callable[[], None] | None = None) -> ComponentVM:
    builder = ComponentVM.builder().name("user").services(MessageHub(), NULL_DISPATCHER)
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


def _composite(on_construct: Callable[[], None] | None = None) -> CompositeVM[ComponentVM]:
    builder: CompositeVMBuilder[ComponentVM] = (
        CompositeVM.builder()
        .name("tabs")
        .services(MessageHub(), NULL_DISPATCHER)
        .children(lambda: [])
    )
    if on_construct is not None:
        builder = builder.on_construct(on_construct)
    return builder.build()


async def _component_case() -> Case:
    vm = _component()
    return vm, lambda: vm.status is ConstructionStatus.DISPOSED


async def _composite_case() -> Case:
    vm = _composite()
    return vm, lambda: vm.status is ConstructionStatus.DISPOSED


async def _confirmation_case() -> Case:
    hub = NotificationHub()
    notification = Notification(NotificationType.CONFIRMATION, "confirm?")
    hub.post(notification)
    vm = ConfirmationVM(notification, hub, TestScheduler())
    return vm, lambda: not vm.approve_command.can_execute()


async def _form_case() -> Case:
    vm: FormVM[_Model] = FormVM(_Model("A"), _persist)
    completed: list[bool] = []
    vm.on_approved.subscribe(on_completed=lambda: completed.append(True))
    return vm, lambda: bool(completed)


async def _modal_case() -> Case:
    vm = ModalVM(False)
    return vm, lambda: vm.is_dismissed and vm.result is False


async def _filtered_case() -> Case:
    vm = FilteredCompositeVM(_composite())
    completed: list[bool] = []
    vm.on_changed.subscribe(on_completed=lambda: completed.append(True))
    return vm, lambda: bool(completed)


async def _discriminator_case() -> Case:
    vm = DiscriminatorVM("a")
    completed: list[bool] = []
    vm.active_changed.subscribe(on_completed=lambda: completed.append(True))
    return vm, lambda: bool(completed)


def _start(vm: object) -> None:
    """Construct a lifecycle VM; the other view-models have no construct step."""
    if isinstance(vm, (ComponentVM, CompositeVM)):
        vm.construct()


CASES = [
    pytest.param(_component_case, id="ComponentVM"),
    pytest.param(_composite_case, id="CompositeVM"),
    pytest.param(_confirmation_case, id="ConfirmationVM"),
    pytest.param(_form_case, id="FormVM"),
    pytest.param(_modal_case, id="ModalVM"),
    pytest.param(_filtered_case, id="FilteredCompositeVM"),
    pytest.param(_discriminator_case, id="DiscriminatorVM"),
]


@pytest.mark.parametrize("make", CASES)
async def test_enter_returns_the_same_object_and_leaves_it_undisposed(
    make: CaseFactory,
) -> None:
    vm, disposed = await make()
    with vm as entered:
        assert entered is vm
        assert not disposed()
    assert disposed()


def test_enter_does_not_construct_the_view_model() -> None:
    vm = _component()
    with vm as entered:
        assert entered is vm
        assert vm.status is ConstructionStatus.DESTRUCTED


@pytest.mark.parametrize("make", CASES)
async def test_normal_exit_disposes(make: CaseFactory) -> None:
    vm, disposed = await make()
    with vm:
        _start(vm)
        assert not disposed()
    assert disposed()


@pytest.mark.parametrize("make", CASES)
async def test_exception_disposes_and_propagates_unchanged(make: CaseFactory) -> None:
    vm, disposed = await make()
    error = ValueError("inside the block")
    with pytest.raises(ValueError) as raised:
        with vm:
            _start(vm)
            raise error
    assert raised.value is error
    assert disposed()


@pytest.mark.parametrize("make", CASES)
async def test_asyncio_cancellation_disposes_and_propagates(make: CaseFactory) -> None:
    vm, disposed = await make()
    entered = asyncio.Event()
    never = asyncio.Event()

    async def scope() -> None:
        with vm:
            _start(vm)
            entered.set()
            await never.wait()

    task = asyncio.ensure_future(scope())
    await entered.wait()
    task.cancel()
    with pytest.raises(asyncio.CancelledError):
        await task
    assert disposed()


@pytest.mark.parametrize("make", CASES)
async def test_explicit_dispose_inside_the_block_makes_the_exit_a_no_op(
    make: CaseFactory,
) -> None:
    vm, disposed = await make()
    with vm:
        _start(vm)
        vm.dispose()
        assert disposed()
    assert disposed()


@pytest.mark.parametrize(
    "make",
    [
        pytest.param(lambda: _component(on_construct=_boom), id="ComponentVM"),
        pytest.param(lambda: _composite(on_construct=_boom), id="CompositeVM"),
    ],
)
def test_construct_that_raises_inside_the_block_still_disposes(make: Callable[[], Any]) -> None:
    vm = make()
    with pytest.raises(RuntimeError, match="construct failed"):
        with vm:
            vm.construct()
    assert vm.status is ConstructionStatus.DISPOSED


def test_with_block_disposes_the_view_model() -> None:
    hub: MessageHub[Message] = MessageHub()
    dispatcher = NULL_DISPATCHER

    # docs-snippet:start python-with-scope
    with ComponentVM.builder().name("user").services(hub, dispatcher).build() as user_vm:
        user_vm.construct()
        assert user_vm.status is ConstructionStatus.CONSTRUCTED

    # Leaving the block disposed the view-model, even though it was never destructed.
    assert user_vm.status is ConstructionStatus.DISPOSED
    # docs-snippet:end python-with-scope
