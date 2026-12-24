"""Adapter sub-package — VMx notifications → Textual widget state.

This sub-package is the *only* view-layer code permitted to subscribe to a VM
(scenario §6.1). Widgets delegate to these bridges; they never subscribe directly.

Notification path (#1669): a bridge reads a VM's ``property_changed`` stream, which
carries each property change and each lifecycle ``status`` change. The hub never
carries ``status``, and it carries every VM's messages. So only
:func:`on_tree_structure_changed` uses the hub, for the tree message that exists only there.

Thread rule (#1669): :func:`bind_property`, :func:`bind_text_area`,
:func:`on_vm_property_change`, the selection mirror of :func:`bind_collection`,
:func:`bind_command`, :func:`on_tree_structure_changed` and
:func:`~notes_showcase.views.adapter.data_table.bind_data_table` read the VM and write
the widget only on the App thread. A change from another thread is queued there.
:func:`bind_derived_property`, :func:`on_derived_change`, :func:`bind_observable_list`
and the row updates of :func:`bind_collection` still run on the emitting thread.

Public surface (plan §4.b, scenario §7.3):

* :func:`bind_property` / :func:`bind_property_two_way` — PropertyBridge.
* :func:`bind_text_area` / :func:`push_text_area_text` — the two halves of a
  ``TextArea.text`` binding. ``TextArea.text`` is not a ``reactive``.
* :func:`bind_command` — CommandBridge.
* :func:`bind_collection` — CollectionBridge.
* :func:`bind_data_table` — DataTableBridge: a projection's rows by key, with
  operator-only selection.
* :class:`BindingOwner` — a widget mixin that disposes the bindings it holds at
  unmount.
* :class:`TextualDispatcher` — implements VMx's ``Dispatcher`` Protocol over
  Textual's asyncio loop.
* :class:`TextualDialogService` — implements ``IDialogService`` against the
  Textual modal stack. Phase 4.b ships the shell only; modal screens land in
  Phase 5.b.
"""

from __future__ import annotations

from notes_showcase.views.adapter.collection import (
    bind_collection,
    bind_observable_list,
    on_tree_structure_changed,
)
from notes_showcase.views.adapter.command import bind_command
from notes_showcase.views.adapter.data_table import bind_data_table
from notes_showcase.views.adapter.dialog import TextualDialogService
from notes_showcase.views.adapter.dispatcher import TextualDispatcher
from notes_showcase.views.adapter.lifetime import BindingOwner
from notes_showcase.views.adapter.property import (
    bind_derived_property,
    bind_property,
    bind_property_two_way,
    bind_text_area,
    on_derived_change,
    on_vm_property_change,
    push_text_area_text,
)

__all__ = [
    "BindingOwner",
    "TextualDialogService",
    "TextualDispatcher",
    "bind_collection",
    "bind_command",
    "bind_data_table",
    "bind_derived_property",
    "bind_observable_list",
    "bind_property",
    "bind_property_two_way",
    "bind_text_area",
    "on_derived_change",
    "on_tree_structure_changed",
    "on_vm_property_change",
    "push_text_area_text",
]
