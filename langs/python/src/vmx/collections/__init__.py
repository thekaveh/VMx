"""Cross-container collection-change event payload + batch-update handle.

Both :class:`vmx.composites.CompositeVM` and :class:`vmx.groups.GroupVM` emit
:class:`CollectionChangedEvent` on their ``on_collection_changed`` Observable.
The schema mirrors WPF's ``NotifyCollectionChangedEventArgs``.

:class:`ServicedObservableCollection` is a standalone observable list that
optionally publishes :class:`CollectionChangedMessage` events to a hub.
See spec/21-collections.md §2 and ADR-0024.

:class:`ObservableList` is a standalone observable list with granular per-mutation
events. See spec/21-collections.md §3 and ADR-0026. :class:`ReadOnlyObservableList`
is its read-only facade, returned by the dictionary key views (ADR-0193).

:class:`ObservableDictionary` is a two-key observable dictionary with distinct-key
observable views. See spec/21-collections.md §4 and ADR-0025.

:class:`ChangeSet` collects keyed ``added``, ``changed`` and ``removed`` marks that
coalesce until the host takes them. See spec/21-collections.md §10 and ADR-0309.

:class:`SelectionSet` holds the selected keys of a collection in selection order and
emits the new keys once per effective operation. See spec/21-collections.md §11 and ADR-0324.

:func:`reconcile` applies a keyed snapshot to a :class:`VmCollectionProto` in one batch.
See spec/06-composite-vm.md §4.5 and ADR-0451.
"""

from __future__ import annotations

from vmx.collections._reconcile import reconcile
from vmx.collections.aggregate_change_stream import (
    AggregateChange,
    AggregateChangeReason,
    AggregateChangeStream,
)
from vmx.collections.batch import BatchUpdateHandle
from vmx.collections.change_set import ChangeSet, ChangeSetDiff
from vmx.collections.collection_changed import CollectionChangedEvent
from vmx.collections.keyed_serviced_observable_collection import (
    KeyedServicedObservableCollection,
)
from vmx.collections.observable_dictionary import ObservableDictionary
from vmx.collections.observable_list import ObservableList, ReadOnlyObservableList
from vmx.collections.observable_membership import ObservableMembershipSource
from vmx.collections.paged_composition import PagedComposition
from vmx.collections.protocols import SelectableVmCollectionProto, VmCollectionProto
from vmx.collections.selection_set import SelectionSet
from vmx.collections.serviced_observable_collection import ServicedObservableCollection
from vmx.collections.token_paged_composition import TokenPagedComposition

__all__ = [
    "AggregateChange",
    "AggregateChangeReason",
    "AggregateChangeStream",
    "BatchUpdateHandle",
    "ChangeSet",
    "ChangeSetDiff",
    "CollectionChangedEvent",
    "KeyedServicedObservableCollection",
    "ObservableDictionary",
    "ObservableList",
    "ObservableMembershipSource",
    "PagedComposition",
    "ReadOnlyObservableList",
    "SelectableVmCollectionProto",
    "SelectionSet",
    "ServicedObservableCollection",
    "TokenPagedComposition",
    "VmCollectionProto",
    "reconcile",
]
