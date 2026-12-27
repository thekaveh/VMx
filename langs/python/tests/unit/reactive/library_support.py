"""Builders and reads of the library objects that are no view-model (phase 3b tests).

``<class>_state`` reads every native property of an object. :func:`library_objects`
makes one object of each class that has a ``dispose()``, with such a read.
"""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from typing import Any

import reactivex as rx
from reactivex.testing import TestScheduler

from tests.unit.reactive.vm_support import services
from vmx.capabilities.choice_state import ChoiceState
from vmx.capabilities.expandable_state import ExpandableState
from vmx.capabilities.searchable_state import SearchableState
from vmx.collections.change_set import ChangeSet
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.selection_set import SelectionSet
from vmx.collections.token_paged_composition import TokenPagedComposition
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM
from vmx.dialogs.modal_vm import ModalVM
from vmx.forms.form_vm import FormVM
from vmx.hierarchical.hierarchical_vm import HierarchicalVM
from vmx.hierarchical.tree_selection import TreeSelection
from vmx.notifications.notification import Notification
from vmx.notifications.notification_hub import NotificationHub
from vmx.notifications.notification_type import NotificationType
from vmx.notifications.notification_vm import NotificationVM
from vmx.properties.derived import DerivedProperty
from vmx.services.message_hub import MessageHub
from vmx.state.discriminator_vm import DiscriminatorVM


async def saved(_model: Any) -> None:
    return None


def make_form(hub: MessageHub | None = None, **options: Any) -> FormVM[int]:
    return FormVM(
        1,
        options.pop("persister", saved),
        hub,
        validators={"value": lambda value: "negative" if value < 0 else None},
        **options,
    )


def form_state(form: FormVM[Any]) -> tuple[Any, ...]:
    return (
        form.model,
        form.snapshot,
        form.is_dirty,
        form.errors,
        form.is_valid,
        form.field_error("value"),
        form.is_approving,
    )


def make_searchable(**options: Any) -> SearchableState[str]:
    return SearchableState(
        lambda: ["one", "two"], lambda item, term: term in item, debounce_seconds=0, **options
    )


def pager_state(pager: PagedComposition[int]) -> tuple[Any, ...]:
    return (
        pager.page_size,
        pager.current_page_index,
        pager.page_count,
        pager.is_paging_enabled,
        pager.items,
        pager.count,
    )


Pages = dict[int | None, tuple[list[str], int | None]]


def make_pages() -> Pages:
    """Two pages of one item, then an empty terminal page, by token."""
    return {None: (["a"], 1), 1: (["b"], 2), 2: ([], None)}


def make_token_pager(pages: Pages) -> TokenPagedComposition[str, int]:
    async def fetch(token: int | None) -> tuple[list[str], int | None]:
        return pages[token]

    return TokenPagedComposition(fetch)


def token_state(pager: TokenPagedComposition[str, int]) -> tuple[Any, ...]:
    return pager.items, pager.current_token, pager.has_more


def make_rows(*names: str) -> tuple[CompositeVM[ComponentVM], dict[str, ComponentVM]]:
    hub = MessageHub()
    source: CompositeVM[ComponentVM] = CompositeVM(name="source", **services(hub))
    rows = {name: ComponentVM(name=name, **services(hub)) for name in names}
    for row in rows.values():
        source.add(row)
    return source, rows


def view_state(view: FilteredCompositeVM[ComponentVM]) -> tuple[Any, ...]:
    current = view.current
    return (
        [row.name for row in view.visible],
        view.visible_count,
        [row.name for row in view],
        None if current is None else current.name,
    )


class Tree(HierarchicalVM[str, "Tree"]):
    def __init__(self, hub: MessageHub, name: str) -> None:
        super().__init__(name, lambda _node: (), name=name, **services(hub))


def make_tree() -> tuple[Tree, Tree, TreeSelection[Tree]]:
    hub = MessageHub()
    root = Tree(hub, "root")
    child = Tree(hub, "child")
    root.add_child(child)
    return root, child, TreeSelection(root)


def make_notification() -> tuple[NotificationHub, TestScheduler, Notification]:
    hub = NotificationHub()
    notification = Notification(type=NotificationType.NOTIFICATION, message="saved")
    hub.post(notification)
    return hub, TestScheduler(), notification


def library_objects() -> dict[str, tuple[Any, Callable[[Any], Any]]]:
    root, _child, selection = make_tree()
    del root
    notification_hub, scheduler, notification = make_notification()
    return {
        "ExpandableState": (ExpandableState(), lambda o: o.is_expanded),
        "DiscriminatorVM": (DiscriminatorVM("a"), lambda o: (o.active_key, o.modal_depth)),
        "FormVM": (make_form(), form_state),
        "DerivedProperty": (DerivedProperty(rx.of(1)), lambda o: o.value),
        "SearchableState": (make_searchable(), lambda o: o.search_term),
        "PagedComposition": (PagedComposition([1, 2], 1), pager_state),
        "TokenPagedComposition": (make_token_pager(make_pages()), token_state),
        "ObservableList": (ObservableList[int](), lambda o: o.count),
        "ObservableDictionary": (ObservableDictionary[int, int, int](), lambda o: o.count),
        "SelectionSet": (SelectionSet[int](), lambda o: o.items),
        "ChangeSet": (ChangeSet[int](), lambda o: o.count),
        "ChoiceState": (ChoiceState("ab"), lambda o: (o.current, o.options)),
        "FilteredCompositeVM": (FilteredCompositeVM(make_rows("a")[0]), view_state),
        "TreeSelection": (selection, lambda o: o.current),
        "NotificationVM": (
            NotificationVM(notification, notification_hub, scheduler),
            lambda o: (o.is_resolved, o.opacity),
        ),
        "ModalVM": (ModalVM("cancelled"), lambda o: (o.is_dismissed, o.result)),
        "AsyncRelayCommand": (
            AsyncRelayCommand.builder().task(lambda: asyncio.sleep(0)).build(),
            lambda o: o.is_executing,
        ),
    }
