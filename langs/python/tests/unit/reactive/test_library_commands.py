"""The commands that VMx builds for itself track no predicate (phase 4, R10.10).

Each runs its predicate untracked and keeps no dependency set, so it raises as
its chapter says. A frame that asks one follows its raises (R10.7). One case per
construction site.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

import pytest

from tests.unit.reactive.command_support import Gate, Raises, dependencies, tracking_of
from tests.unit.reactive.library_support import (
    make_form,
    make_notification,
    make_pages,
    make_token_pager,
)
from tests.unit.reactive.native_support import probe
from tests.unit.reactive.vm_support import services
from vmx.capabilities.choice_state import ChoiceState
from vmx.capabilities.expandable_state import ExpandableState
from vmx.collections.paged_composition import PagedComposition
from vmx.commands.fluent import with_parameter
from vmx.commands.modeled_crud_commands import ModeledCrudCommands
from vmx.commands.relay_command import RelayCommand, RelayCommandOf
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.notifications.confirmation_vm import ConfirmationVM
from vmx.notifications.notification_vm import NotificationVM
from vmx.services.message_hub import MessageHub
from vmx.state.async_resource_vm import AsyncResourceReady, AsyncResourceVM

pytestmark = pytest.mark.usefixtures("native_tracking", "tracked_predicates")


def _built_in() -> list[Any]:
    rows: CompositeVM[ComponentVM] = CompositeVM(name="list", **services())
    row = ComponentVM(name="row", **services())
    rows.add(row)
    rows.construct()
    commands = "select", "deselect", "select_next", "select_previous", "reconstruct"
    return [getattr(row, f"{name}_command") for name in commands]


def _built_in_container() -> list[Any]:
    rows: CompositeVM[ComponentVM] = CompositeVM(name="list", **services())
    return [rows.select_command, rows.reconstruct_command]


def _form() -> list[Any]:
    form = make_form()
    return [form.approve_command, form.deny_command]


def _expansion() -> list[Any]:
    state = ExpandableState()
    return [state.expand_command, state.collapse_command, state.toggle_expansion_command]


def _choice() -> list[Any]:
    return [ChoiceState("ab").select_command]


def _crud() -> list[Any]:
    rows: CompositeVM[ComponentVM] = CompositeVM(name="list", **services())
    crud: ModeledCrudCommands[Any, ComponentVM] = ModeledCrudCommands(
        lambda: rows.current, lambda: None, lambda _row: None, lambda _row: None
    )
    return [crud.create_new_command, crud.update_current_command, crud.delete_current_command]


def _resource() -> list[Any]:
    async def load() -> str:
        return "data"

    resource = AsyncResourceVM(name="resource", loader=load, **services())
    return [resource.load_command, resource.reload_command, resource.cancel_command]


def _token_pager() -> list[Any]:
    pager = make_token_pager(make_pages())
    return [pager.load_more_command, pager.refresh_command]


def _pager() -> list[Any]:
    pager = PagedComposition([1, 2, 3], 1)
    pages = "first", "previous", "next", "last"
    return [getattr(pager, f"move_to_{page}_page_command") for page in pages]


def _notification() -> list[Any]:
    hub, scheduler, notification = make_notification()
    return [NotificationVM(notification, hub, scheduler).dismiss_command]


def _confirmation() -> list[Any]:
    hub, scheduler, notification = make_notification()
    vm = ConfirmationVM(notification, hub, scheduler)
    return [vm.dismiss_command, vm.approve_command, vm.reject_command]


def _with_parameter() -> list[Any]:
    gate = Gate()
    inner = RelayCommandOf[int].builder().predicate(lambda _n: gate.open).build()
    return [with_parameter(inner, lambda: 1)]


SITES = [
    _built_in,
    _built_in_container,
    _form,
    _expansion,
    _choice,
    _crud,
    _resource,
    _token_pager,
    _pager,
    _notification,
    _confirmation,
    _with_parameter,
]


def check(command: Any) -> None:
    assert tracking_of(command).library is True
    # Its raise node is all that a frame over it records.
    consumer = RelayCommand.builder().predicate(lambda: command.can_execute("a") or True).build()
    assert consumer.can_execute() is True
    assert (dependencies(command), dependencies(consumer)) == (0, 1)
    reader = probe(MessageHub(), lambda: command.can_execute("a"))
    evaluated = reader.evaluations
    command.raise_can_execute_changed()
    assert reader.evaluations == evaluated + 1


@pytest.mark.parametrize("site", SITES, ids=lambda site: site.__name__.strip("_"))
async def test_each_library_command_keeps_no_set_and_a_computed_follows_its_raises(
    site: Callable[[], list[Any]],
) -> None:
    """R10.7, R10.10."""
    for command in site():
        check(command)


def test_with_parameter_raises_once_per_inner_raise_and_not_for_its_parameter() -> None:
    """R10.10, ADR-0329."""
    gate = Gate()
    selected = Gate(name="selected")
    inner = RelayCommandOf[bool].builder().predicate(lambda _open: gate.open).build()
    bound = with_parameter(inner, lambda: selected.open)
    raises = Raises(bound)
    assert bound.can_execute() is True
    selected.set(open=False)
    assert raises.count == 0
    gate.set(open=False)
    assert raises.count == 1


async def test_a_consumer_command_over_a_library_property_is_tracked() -> None:
    """R10.2, R15.1: the control of the cases above."""

    async def load() -> str:
        return "data"

    resource = AsyncResourceVM(name="resource", loader=load, **services())
    command = (
        RelayCommand.builder()
        .predicate(lambda: isinstance(resource.state, AsyncResourceReady))
        .build()
    )
    raises = Raises(command)
    assert command.can_execute() is False
    await resource.load()
    assert raises.count == 1
    assert command.can_execute() is True
