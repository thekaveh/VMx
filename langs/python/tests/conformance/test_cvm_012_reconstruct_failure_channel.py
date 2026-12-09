"""Conformance test: CVM-012 — a failed reconstruct is reported once on the command's channel.

Python raises the failure out of ``reconstruct_command.execute()`` (spec/05 §5,
ADR-0263). The VM rolls back to ``Destructed``. A successful reconstruct raises
nothing.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from vmx.components.builders import ComponentVMBuilder
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMBuilder
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.dispatcher import RxDispatcher
from vmx.services.message_hub import MessageHub


class _ReconstructHookError(RuntimeError):
    """Raised by an onConstruct hook on its second call (the reconstruct construct phase)."""


def _fail_on_second_call(error: Exception) -> Callable[[], None]:
    calls = 0

    def hook() -> None:
        nonlocal calls
        calls += 1
        if calls == 2:
            raise error

    return hook


@pytest.mark.conformance("CVM-012")
def test_CVM_012_failed_component_reconstruct_raises_from_command_and_destructs() -> None:
    """CVM-012: a component whose onConstruct raises on its second call fails its command.

    ``reconstruct_command.execute()`` raises the hook's exception, and the status is Destructed.
    """
    error = _ReconstructHookError("component reconstruct construct failure")
    vm = (
        ComponentVMBuilder()
        .name("cvm-012-component")
        .services(MessageHub(), RxDispatcher.immediate())
        .on_construct(_fail_on_second_call(error))
        .build()
    )
    vm.construct()
    assert vm.status is ConstructionStatus.CONSTRUCTED

    with pytest.raises(_ReconstructHookError) as raised:
        vm.reconstruct_command.execute()

    assert raised.value is error
    assert vm.status is ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("CVM-012")
def test_CVM_012_failed_composite_child_reconstruct_raises_from_command_and_destructs() -> None:
    """CVM-012: a composite whose child's onConstruct raises on its second call fails its command.

    ``reconstruct_command.execute()`` on the composite raises the child's exception once,
    and the composite status is Destructed.
    """
    hub: MessageHub = MessageHub()
    dispatcher = RxDispatcher.immediate()
    error = _ReconstructHookError("child reconstruct construct failure")
    child = (
        ComponentVMBuilder()
        .name("cvm-012-child")
        .services(hub, dispatcher)
        .on_construct(_fail_on_second_call(error))
        .build()
    )
    parent = (
        CompositeVMBuilder[ComponentVM]()
        .name("cvm-012-parent")
        .services(hub, dispatcher)
        .children(lambda: (child,))
        .build()
    )
    parent.construct()
    assert parent.status is ConstructionStatus.CONSTRUCTED

    with pytest.raises(_ReconstructHookError) as raised:
        parent.reconstruct_command.execute()

    assert raised.value is error
    assert parent.status is ConstructionStatus.DESTRUCTED


@pytest.mark.conformance("CVM-012")
def test_CVM_012_successful_reconstruct_command_raises_nothing() -> None:
    """CVM-012: a component whose hooks succeed raises nothing from its reconstruct command."""
    vm = (
        ComponentVMBuilder()
        .name("cvm-012-success")
        .services(MessageHub(), RxDispatcher.immediate())
        .build()
    )
    vm.construct()

    vm.reconstruct_command.execute()

    assert vm.status is ConstructionStatus.CONSTRUCTED
