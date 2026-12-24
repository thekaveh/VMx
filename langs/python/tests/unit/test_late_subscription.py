"""A subscription made after disposal completes, for every VMx-owned stream (ADR-0310).

Each case builds an owner, disposes it, subscribes late to one of its streams,
and expects only completion. The subject that dispose releases must report
``is_disposed``; the subscribe call must not raise.
"""

from __future__ import annotations

from collections.abc import Callable
from datetime import timedelta
from typing import Any, NamedTuple

import pytest
from reactivex.subject import Subject
from reactivex.testing import TestScheduler

from vmx.capabilities.expandable_state import ExpandableState
from vmx.capabilities.searchable_state import SearchableState
from vmx.collections.change_set import ChangeSet
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.token_paged_composition import TokenPagedComposition
from vmx.commands import (
    AsyncRelayCommand,
    ConfirmationDecoratorCommand,
    RelayCommand,
    RelayCommandOf,
)
from vmx.components.component_vm import ComponentVM
from vmx.composites.builders import CompositeVMOfBuilder
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.forms import FormVM
from vmx.groups.builders import GroupVMBuilder
from vmx.hierarchical import HierarchicalVM, TreeSelection
from vmx.notifications import Notification, NotificationHub, NotificationType, NotificationVM
from vmx.properties import DerivedProperty
from vmx.services import MessageHub, RxDispatcher
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB
from vmx.state.discriminator_vm import DiscriminatorVM


class _Case(NamedTuple):
    name: str
    build: Callable[[], Any]
    stream: Callable[[Any], Any]
    # The subject that dispose releases. None where dispose only completes it
    # (ChangeSet): a stopped subject still gives a late subscriber completion.
    released: Callable[[Any], Any] | None


class _HubRelease:
    """Reads whether a hub's dispose released its subscriber list, as ``is_disposed``."""

    def __init__(self, hub: MessageHub[Any]) -> None:
        self._hub = hub

    @property
    def is_disposed(self) -> bool:
        return self._hub._terminated


def _constructed(container: Any) -> Any:
    container.construct()
    return container


async def _confirm() -> bool:
    return True


async def _persist(_: str) -> None:
    return None


async def _fetch(_: str | None) -> tuple[list[int], str | None]:
    return ([], None)


def _composite_vm() -> Any:
    return _constructed(
        CompositeVM.builder()
        .name("composite")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )


def _composite_vm_of() -> Any:
    return _constructed(
        CompositeVMOfBuilder[str, ComponentVM]()
        .name("composite-of")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children_models(lambda: ["a"])
        .child_model_to_child_view_model(
            lambda name: (
                ComponentVM.builder().name(name).services(NULL_MESSAGE_HUB, NULL_DISPATCHER).build()
            )
        )
        .build()
    )


def _group_vm() -> Any:
    return _constructed(
        GroupVMBuilder()
        .name("group")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )


def _filtered_composite_vm() -> FilteredCompositeVM[ComponentVM]:
    source: CompositeVM[ComponentVM] = _composite_vm()
    return FilteredCompositeVM(source)


def _notification_vm() -> NotificationVM:
    hub = NotificationHub()
    notification = Notification(NotificationType.NOTIFICATION, "note")
    hub.post(notification)
    return NotificationVM(
        notification,
        hub,
        TestScheduler(),
        lifespan=timedelta(seconds=10),
        tick_interval=timedelta(seconds=1),
    )


def _searchable_state() -> SearchableState[str]:
    return SearchableState(
        items=lambda: ["a"], predicate=lambda item, term: True, debounce_seconds=0
    )


def _token_paged_composition() -> TokenPagedComposition[int, str]:
    return TokenPagedComposition(fetch_next=_fetch)


def _hierarchical_root() -> Any:
    return HierarchicalVM(
        model=object(),
        children_factory=lambda _: [],
        hub=MessageHub(),
        dispatcher=RxDispatcher.immediate(),
        name="root",
    )


def _form_vm() -> FormVM[str]:
    return FormVM("valid", _persist, hub=MessageHub())


def _relay_command() -> RelayCommand:
    return RelayCommand.builder().build()


def _relay_command_of() -> RelayCommandOf[int]:
    return RelayCommandOf[int].builder().build()


def _confirmation_command() -> ConfirmationDecoratorCommand:
    return ConfirmationDecoratorCommand(RelayCommand.builder().build(), _confirm)


def _component_vm() -> ComponentVM:
    return ComponentVM.builder().name("component").with_null_services().build()


_CASES: tuple[_Case, ...] = (
    _Case("MessageHub.messages", MessageHub, lambda o: o.messages, lambda o: _HubRelease(o)),
    _Case(
        "ExpandableState.is_expanded_changed",
        ExpandableState,
        lambda o: o.is_expanded_changed,
        lambda o: o._changes,
    ),
    _Case(
        "DiscriminatorVM.active_changed",
        lambda: DiscriminatorVM("a"),
        lambda o: o.active_changed,
        lambda o: o._active_changed,
    ),
    _Case(
        "DerivedProperty.value_changed",
        lambda: DerivedProperty(Subject[int]()),
        lambda o: o.value_changed,
        lambda o: o._changes,
    ),
    _Case(
        "DerivedProperty.values", lambda: DerivedProperty(Subject[int]()), lambda o: o.values, None
    ),
    _Case(
        "SearchableState.filtered",
        _searchable_state,
        lambda o: o.filtered,
        lambda o: o._filtered_subject,
    ),
    _Case(
        "ComponentVM.property_changed",
        _component_vm,
        lambda o: o.property_changed,
        lambda o: o._property_changed_subject,
    ),
    _Case(
        "NotificationVM.property_changed",
        _notification_vm,
        lambda o: o.property_changed,
        lambda o: o._property_changed_subject,
    ),
    _Case("ChangeSet.pending", ChangeSet, lambda o: o.pending, None),
    _Case(
        "ObservableList.on_item_added",
        ObservableList,
        lambda o: o.on_item_added,
        lambda o: o._added_subject,
    ),
    _Case(
        "ObservableList.on_item_removed",
        ObservableList,
        lambda o: o.on_item_removed,
        lambda o: o._removed_subject,
    ),
    _Case(
        "ObservableList.on_item_replaced",
        ObservableList,
        lambda o: o.on_item_replaced,
        lambda o: o._replaced_subject,
    ),
    _Case(
        "ObservableList.on_reset",
        ObservableList,
        lambda o: o.on_reset,
        lambda o: o._reset_subject,
    ),
    _Case(
        "ObservableList.on_collection_changed",
        ObservableList,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed_subject,
    ),
    _Case(
        "ObservableList.on_property_changed",
        ObservableList,
        lambda o: o.on_property_changed,
        lambda o: o._prop_changed_subject,
    ),
    _Case(
        "ObservableDictionary.on_item_added",
        ObservableDictionary,
        lambda o: o.on_item_added,
        lambda o: o._added_subject,
    ),
    _Case(
        "ObservableDictionary.on_item_removed",
        ObservableDictionary,
        lambda o: o.on_item_removed,
        lambda o: o._removed_subject,
    ),
    _Case(
        "ObservableDictionary.on_item_replaced",
        ObservableDictionary,
        lambda o: o.on_item_replaced,
        lambda o: o._replaced_subject,
    ),
    _Case(
        "ObservableDictionary.on_reset",
        ObservableDictionary,
        lambda o: o.on_reset,
        lambda o: o._reset_subject,
    ),
    _Case(
        "PagedComposition.on_property_changed",
        lambda: PagedComposition([1, 2, 3], page_size=2),
        lambda o: o.on_property_changed,
        lambda o: o._prop_changed,
    ),
    _Case(
        "TokenPagedComposition.on_collection_changed",
        _token_paged_composition,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed,
    ),
    _Case(
        "TokenPagedComposition.on_property_changed",
        _token_paged_composition,
        lambda o: o.on_property_changed,
        lambda o: o._property_changed,
    ),
    _Case(
        "AsyncRelayCommand.can_execute_changed",
        lambda: AsyncRelayCommand.builder().build(),
        lambda o: o.can_execute_changed,
        lambda o: o._can_execute_changed_subject,
    ),
    _Case(
        "AsyncRelayCommand.errors",
        lambda: AsyncRelayCommand.builder().build(),
        lambda o: o.errors,
        lambda o: o._errors,
    ),
    _Case(
        "ConfirmationDecoratorCommand.errors",
        _confirmation_command,
        lambda o: o.errors,
        lambda o: o._errors,
    ),
    _Case(
        "RelayCommand.can_execute_changed",
        _relay_command,
        lambda o: o.can_execute_changed,
        lambda o: o._core.can_execute_changed_subject,
    ),
    _Case(
        "RelayCommandOf.can_execute_changed",
        _relay_command_of,
        lambda o: o.can_execute_changed,
        lambda o: o._core.can_execute_changed_subject,
    ),
    _Case(
        "CompositeVM.on_collection_changed",
        _composite_vm,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed_subject,
    ),
    _Case(
        "CompositeVMOf.on_collection_changed",
        _composite_vm_of,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed_subject,
    ),
    _Case(
        "GroupVM.on_collection_changed",
        _group_vm,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed_subject,
    ),
    _Case(
        "FilteredCompositeVM.on_changed",
        _filtered_composite_vm,
        lambda o: o.on_changed,
        lambda o: o._changed,
    ),
    _Case(
        "FilteredCompositeVM.on_collection_changed",
        _filtered_composite_vm,
        lambda o: o.on_collection_changed,
        lambda o: o._collection_changed,
    ),
    _Case("FormVM.on_approved", _form_vm, lambda o: o.on_approved, lambda o: o._on_approved),
    _Case(
        "FormVM.approve_errors",
        _form_vm,
        lambda o: o.approve_errors,
        lambda o: o._approve_errors,
    ),
    _Case(
        "FormVM.errors_changed",
        _form_vm,
        lambda o: o.errors_changed,
        lambda o: o._errors_changed,
    ),
    _Case(
        "TreeSelection.current_changed",
        lambda: TreeSelection(_hierarchical_root()),
        lambda o: o.current_changed,
        lambda o: o._changes,
    ),
)


@pytest.mark.parametrize("case", _CASES, ids=lambda case: case.name)
async def test_subscription_after_disposal_completes_only(case: _Case) -> None:
    """ADR-0310 — a late subscriber gets completion only, and the subject stays released."""
    # async: NotificationVM needs a running event loop to build.
    owner = case.build()
    released = case.released(owner) if case.released is not None else None
    owner.dispose()
    if released is not None:
        assert released.is_disposed

    seen: list[str] = []
    case.stream(owner).subscribe(
        on_next=lambda _: seen.append("next"),
        on_error=lambda _: seen.append("error"),
        on_completed=lambda: seen.append("completed"),
    )

    assert seen == ["completed"]
