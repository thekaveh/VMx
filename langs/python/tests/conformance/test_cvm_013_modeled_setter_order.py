"""CVM-013 — a modeled leaf prepares the hint, commits Model and modeled_hint together.

It then notifies. A nested assignment makes the outer call's remaining steps
stale, and a local-handler failure is raised after those steps (spec/05 §3, ADR-0282).
"""

from __future__ import annotations

import pytest

from vmx import MessageHub
from vmx.components.component_vm import ComponentVMOf
from vmx.services.dispatcher import RxDispatcher


def _vm(
    model: int,
    hinter: object = None,
    on_changed: object = None,
) -> ComponentVMOf[int]:
    return ComponentVMOf(  # type: ignore[call-overload]
        name="count",
        model=model,
        modeled_hinter=hinter or (lambda value: f"hint:{value}"),
        on_model_changed=on_changed,
        hub=MessageHub(),
        dispatcher=RxDispatcher.immediate(),
    )


@pytest.mark.conformance("CVM-013")
def test_CVM_013_model_observer_reads_the_new_hint() -> None:
    vm = _vm(1)
    observed: list[tuple[int, str]] = []

    def record(name: str) -> None:
        if name == "model":
            observed.append((vm.model, vm.modeled_hint))

    vm.property_changed.subscribe(on_next=record)

    vm.model = 2

    assert observed == [(2, "hint:2")]
    vm.dispose()


@pytest.mark.conformance("CVM-013")
def test_CVM_013_hinter_failure_changes_nothing() -> None:
    def hinter(value: int) -> str:
        if value == 3:
            raise RuntimeError("hinter failed")
        return f"hint:{value}"

    vm = _vm(2, hinter)

    with pytest.raises(RuntimeError, match="hinter failed"):
        vm.model = 3

    assert vm.model == 2
    assert vm.modeled_hint == "hint:2"
    vm.dispose()


@pytest.mark.conformance("CVM-013")
def test_CVM_013_nested_assignment_makes_the_outer_callback_stale() -> None:
    callbacks: list[int] = []
    vm = _vm(1, on_changed=callbacks.append)

    def assign_three(name: str) -> None:
        if name == "model" and vm.model == 2:
            vm.model = 3

    vm.property_changed.subscribe(on_next=assign_three)

    vm.model = 2

    assert vm.model == 3
    assert vm.modeled_hint == "hint:3"
    assert callbacks == [3], "the nested assignment ran the callback for the newer model only"
    vm.dispose()


@pytest.mark.conformance("CVM-013")
def test_CVM_013_local_handler_failure_is_raised_after_the_remaining_steps() -> None:
    callbacks: list[int] = []
    hints: list[str] = []
    vm = _vm(1, on_changed=callbacks.append)

    def fail_on_model(name: str) -> None:
        if name == "model":
            raise RuntimeError("local handler")
        if name == "modeled_hint":
            hints.append(vm.modeled_hint)

    vm.property_changed.subscribe(on_next=fail_on_model)

    with pytest.raises(RuntimeError, match="local handler"):
        vm.model = 2

    assert vm.model == 2
    assert vm.modeled_hint == "hint:2"
    assert callbacks == [2], "the remaining steps ran before the failure was raised"
    assert hints == ["hint:2"]
    vm.dispose()


@pytest.mark.conformance("CVM-013")
def test_CVM_013_nested_assignment_that_keeps_the_hint_publishes_it_once() -> None:
    # The hint is the title, so a nested assignment that only trims the body keeps the
    # committed hint "b". That hint was never published, so the nested call publishes it.
    vm = ComponentVMOf(
        name="pair",
        model=("a", "x"),
        modeled_hinter=lambda pair: pair[0],
        hub=MessageHub(),
        dispatcher=RxDispatcher.immediate(),
    )
    names: list[str] = []

    def trim_body(name: str) -> None:
        names.append(name)
        if name == "model" and vm.model[1].endswith(" "):
            vm.model = (vm.model[0], vm.model[1].rstrip())

    vm.property_changed.subscribe(on_next=trim_body)

    vm.model = ("b", "y ")

    assert vm.model == ("b", "y")
    assert vm.modeled_hint == "b"
    assert names == ["model", "model", "modeled_hint"]
    vm.dispose()
