"""``read(source, name)``: a tracked read of one property of another VMx object (R15.3, R15.4).

It is the migration bridge between registered state and view-models that notify
by hand. A computed follows such a view-model through an announcement node
(``vmx._reactive.native``), and once the view-model registers the name, the same
call reads the registered node. Internal until #2168.

The rows of :func:`_native_rows` are the native properties of the library
classes (R15.1). A direct read of one of them is tracked without ``read()``; the
rows tell a native name from a name that a view-model announces by hand.
"""

from __future__ import annotations

import weakref
from collections.abc import Mapping
from functools import cache
from typing import TYPE_CHECKING, Any

from vmx._reactive import graph, native
from vmx._reactive.registration import _ComputedEntry, _read_computed

if TYPE_CHECKING:
    from vmx.components.base import ComponentVMBase


@cache
def _native_rows() -> Mapping[type, Mapping[str, tuple[str, ...]]]:
    """The native properties of each library class, each with the nodes that it reads (R15.1)."""
    # Imported here: every one of these modules reaches vmx._reactive itself.
    from vmx.aggregates import aggregate_vm
    from vmx.capabilities.choice_state import ChoiceState
    from vmx.capabilities.expandable_state import ExpandableState
    from vmx.capabilities.searchable_state import SearchableState
    from vmx.collections.change_set import ChangeSet
    from vmx.collections.observable_dictionary import ObservableDictionary
    from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList
    from vmx.collections.paged_composition import PagedComposition
    from vmx.collections.selection_set import SelectionSet
    from vmx.collections.token_paged_composition import TokenPagedComposition
    from vmx.commands.async_relay_command import AsyncRelayCommand
    from vmx.components.base import ComponentVMBase
    from vmx.components.component_vm import ComponentVMOf
    from vmx.components.readonly_component_vm import ReadonlyComponentVMOf
    from vmx.composites.composite_vm import _CompositeVMBase
    from vmx.composites.filtered_composite_vm import FilteredCompositeVM
    from vmx.dialogs.modal_vm import ModalVM
    from vmx.forms.form_vm import FormVM
    from vmx.hierarchical.hierarchical_vm import HierarchicalVM
    from vmx.hierarchical.tree_selection import TreeSelection
    from vmx.notifications.notification_vm import NotificationVM
    from vmx.properties.derived import DerivedProperty
    from vmx.state.async_resource_vm import AsyncResourceVM
    from vmx.state.discriminator_vm import DiscriminatorVM

    def own(*names: str) -> dict[str, tuple[str, ...]]:
        return {name: (name,) for name in names}

    return {
        ComponentVMBase: own("status", "is_constructed", "is_current"),
        ComponentVMOf: own("model", "modeled_hint"),
        ReadonlyComponentVMOf: own("model", "modeled_hint"),
        # A subclass can announce ``current_child`` by hand, which commits a node of that name.
        _CompositeVMBase: {
            **own("current", "count"),
            "current_child": ("current", "current_child"),
        },
        HierarchicalVM: own(
            "children", "parent", "depth", "is_root", "is_leaf", "is_first", "is_last", "path"
        ),
        **{
            getattr(aggregate_vm, f"AggregateVM{arity}"): own(
                *(f"component_{slot}" for slot in range(1, arity + 1))
            )
            for arity in range(1, 7)
        },
        AsyncResourceVM: own("state"),
        ExpandableState: own("is_expanded"),
        DiscriminatorVM: own("active_key", "modal_depth"),
        FormVM: {
            **own("model", "snapshot", "errors", "is_approving"),
            "is_dirty": ("model", "snapshot"),
            "is_valid": ("errors",),
        },
        DerivedProperty: own("value"),
        SearchableState: own("search_term"),
        PagedComposition: {
            **own("page_size", "current_page_index", "page_count", "is_paging_enabled", "items"),
            "count": ("items",),
        },
        TokenPagedComposition: own("items", "current_token", "has_more"),
        ObservableList: own("count"),
        ReadOnlyObservableList: own("count"),
        ObservableDictionary: own("count"),
        SelectionSet: {**own("items"), "count": ("items",)},
        ChangeSet: {**own("count"), "is_empty": ("count",)},
        AsyncRelayCommand: own("is_executing"),
        FilteredCompositeVM: {**own("visible", "current"), "visible_count": ("visible",)},
        TreeSelection: own("current"),
        NotificationVM: {
            **own("remaining_time", "is_resolved"),
            "opacity": ("remaining_time",),
        },
        ModalVM: {**own("is_dismissed"), "result": ("is_dismissed",)},
        # Outside the R15.1 table, as SelectionSet and ChangeSet (#2168 adds the rows).
        ChoiceState: own("current", "options"),
    }


_native_names_cache: weakref.WeakKeyDictionary[type, Mapping[str, tuple[str, ...]]] = (
    weakref.WeakKeyDictionary()
)


def _native_names(cls: type) -> Mapping[str, tuple[str, ...]]:
    """The native properties of an instance of *cls*, each with the nodes that it reads (R15.1)."""
    names = _native_names_cache.get(cls)
    if names is None:
        rows = _native_rows()
        merged: dict[str, tuple[str, ...]] = {}
        for klass in cls.__mro__:
            merged.update(rows.get(klass, {}))
        names = _native_names_cache[cls] = merged
    return names


def read(source: object, name: str) -> Any:
    """Return ``getattr(source, name)`` and, inside a frame, record the dependency (R15.3).

    For a view-model it is the registered node of *name*, or its native node, or
    else its announcement node, which every emission of *name* by *source*
    bumps. A forwarding decorator can override a property or pass it on, so a
    read through one records the announcement node of each decorator layer and
    the node of the view-model that it wraps, down to the first layer that
    registered *name*. Outside every frame nothing is recorded, and no node is
    made. A native node needs native tracking: while it is off, a native name is
    not followed.

    Any other source needs a native property *name*; ``read()`` raises
    ``RuntimeError`` for a plain object and for any other name (§4.7). It
    activates nothing.
    """
    from vmx.components.base import ComponentVMBase
    from vmx.messages._sender import canonical_sender

    # The type decides, as for ``canonical_sender``: a mock synthesizes every attribute.
    identity = canonical_sender(source)
    vm: Any = source
    # A dependency is recorded before the read, so a getter that raises is followed too
    # (R16.1), and a change that it makes counts (R9.2). It is recorded also for an
    # override of a native getter that does not read the library's property.
    if not issubclass(type(identity), ComponentVMBase):
        nodes = _native_names(type(source)).get(name)
        if nodes is None or issubclass(type(source), ComponentVMBase):
            raise RuntimeError(
                f"read(): {type(source).__name__} has no node '{name}' "
                "(not a VMx object, or no native property of that name)"
            )
        if native.active:
            for node in nodes:
                native.track_object(vm, node)
        return getattr(source, name)
    if not graph.is_tracking():
        return getattr(source, name)
    registered = _record(vm, identity, name)
    try:
        return getattr(vm, name)
    finally:
        if registered is not None:
            _record_computed(*registered)


def _record(
    source: ComponentVMBase, identity: ComponentVMBase, name: str
) -> tuple[ComponentVMBase, _ComputedEntry] | None:
    """Record *name* on *source* and each layer below it, down to the one that registered it.

    A registered computed is returned instead with its layer: the getter of
    *source* normally reads it.
    """
    layer: Any = source
    while True:
        state = layer._reactive_state
        entry = None if state is None else state.entries.get(name)
        if isinstance(entry, _ComputedEntry):
            return layer, entry
        if entry is not None:
            graph.read_source(entry.node)
            return None
        if layer is identity:
            break
        native.track_announcement(identity, layer, name)
        layer = layer._wrapped_component
    nodes = _native_names(type(identity)).get(name)
    if nodes is None:
        native.track_announcement(identity, identity, name)
    elif native.active:
        for node in nodes:
            native.track(identity, node)
    return None


def _record_computed(layer: ComponentVMBase, entry: _ComputedEntry) -> None:
    """Record the registered computed *entry* of *layer* when the getter did not read it."""
    state = layer._reactive_state
    if state is None or state.disposing:
        return
    if graph.is_recorded(entry.node) or graph.is_recorded(entry.invalidation):
        return
    try:
        _read_computed(layer, entry)
    except Exception:
        # The dependency stands (R16.1), and the getter decides what ``read()`` returns.
        # A cycle still fails the running evaluation (R16.8).
        pass
