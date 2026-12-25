"""VMx composites module.

Public re-exports:

- :class:`CompositeVMProto` — Protocol for CompositeVM<VM>
- :class:`CompositeVMOfProto` — Protocol marker for CompositeVMOf<M, VM>
- :class:`CompositeVM` — non-modeled composite VM
- :class:`CompositeVMOf` — modeled composite VM
- :class:`CompositeVMBuilder` — builder for CompositeVM
- :class:`CompositeVMOfBuilder` — builder for CompositeVMOf
- :class:`KeyedCompositeVM` — composite that opens one child per key

The shared :class:`vmx.collections.CollectionChangedEvent` payload is emitted
on ``CompositeVM.on_collection_changed``.
"""

from __future__ import annotations

from vmx.composites.builders import CompositeVMBuilder, CompositeVMOfBuilder
from vmx.composites.composite_vm import CompositeVM, CompositeVMOf
from vmx.composites.filtered_composite_vm import FilteredCompositeVM, FilteredCursorPolicy
from vmx.composites.keyed_composite_vm import KeyedCompositeVM, KeyedRetention
from vmx.composites.protocols import CompositeVMOfProto, CompositeVMProto
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM

__all__ = [
    "CompositeVM",
    "CompositeVMBuilder",
    "CompositeVMOf",
    "CompositeVMOfBuilder",
    "CompositeVMOfProto",
    "CompositeVMProto",
    "FilteredCompositeVM",
    "FilteredCursorPolicy",
    "KeyedCompositeVM",
    "KeyedRetention",
    "ScoredFilteredCompositeVM",
]
