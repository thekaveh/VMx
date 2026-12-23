"""Unit tests for :class:`notes_showcase.views.adapter.BindingOwner` (#1668)."""

from __future__ import annotations

import pytest
from textual.app import App
from textual.widgets import Static
from vmx import ComponentVMOf, Message, MessageHub, RxDispatcher

from notes_showcase.views.adapter import BindingOwner, bind_property


class _Plain(BindingOwner, Static):
    def __init__(self, vm: ComponentVMOf[str]) -> None:
        super().__init__()
        self._vm = vm

    def on_mount(self) -> None:
        self.hold(bind_property(self, "content", self._vm, "model"))


class _MixinLast(Static, BindingOwner):
    def __init__(self, vm: ComponentVMOf[str]) -> None:
        super().__init__()
        self._vm = vm

    def on_mount(self) -> None:
        self.hold(bind_property(self, "content", self._vm, "model"))


class _WithUnmount(_Plain):
    unmounted = False

    def on_unmount(self) -> None:
        self.unmounted = True


class _HoldsNothing(BindingOwner, Static):
    pass


def _vm() -> ComponentVMOf[str]:
    vm = (
        ComponentVMOf[str]
        .builder()
        .name("n")
        .model("a")
        .services(MessageHub[Message](), RxDispatcher.immediate())
        .build()
    )
    vm.construct()
    return vm


def _observer_count(vm: ComponentVMOf[str]) -> int:
    # The VM-local subject is private; counting its observers is the only
    # direct way to prove that no subscription is left behind.
    return len(vm._property_changed_subject.observers)


async def test_bindings_are_disposed_at_unmount() -> None:
    vm = _vm()
    widget = _Plain(vm)
    before = _observer_count(vm)

    async with App[None]().run_test() as pilot:
        await pilot.app.mount(widget)
        assert _observer_count(vm) == before + 1

        await widget.remove()
        await pilot.pause()
        assert _observer_count(vm) == before


async def test_a_subclass_on_unmount_does_not_skip_the_disposal() -> None:
    vm = _vm()
    widget = _WithUnmount(vm)
    before = _observer_count(vm)

    async with App[None]().run_test() as pilot:
        await pilot.app.mount(widget)
        assert _observer_count(vm) == before + 1

        await widget.remove()
        await pilot.pause()
        assert widget.unmounted
        assert _observer_count(vm) == before


@pytest.mark.parametrize("widget_type", [_Plain, _MixinLast])
async def test_a_widget_that_is_mounted_again_holds_again(
    widget_type: type[_Plain] | type[_MixinLast],
) -> None:
    vm = _vm()
    widget = widget_type(vm)
    before = _observer_count(vm)

    async with App[None]().run_test() as pilot:
        for value in ("first", "second"):
            await pilot.app.mount(widget)
            vm.model = value
            assert widget.content == value
            assert _observer_count(vm) == before + 1

            await widget.remove()
            await pilot.pause()
            assert _observer_count(vm) == before


@pytest.mark.parametrize("held_before", [True, False])
async def test_a_binding_held_after_unmount_is_disposed_at_once(held_before: bool) -> None:
    vm = _vm()
    widget = _Plain(vm) if held_before else _HoldsNothing()
    before = _observer_count(vm)

    async with App[None]().run_test() as pilot:
        await pilot.app.mount(widget)
        await widget.remove()
        await pilot.pause()

        # For example, a task that the widget started finishes late.
        widget.hold(bind_property(widget, "content", vm, "model"))
        assert _observer_count(vm) == before


async def test_bindings_are_disposed_when_the_app_exits() -> None:
    vm = _vm()
    before = _observer_count(vm)

    async with App[None]().run_test() as pilot:
        await pilot.app.mount(_Plain(vm))
        assert _observer_count(vm) == before + 1

    assert _observer_count(vm) == before
