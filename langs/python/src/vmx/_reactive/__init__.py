"""Registered reactive state, internal phases 1 to 9.

``graph`` is the reactive graph core: nodes and versions, per-thread tracking
frames, the settle, change scopes, the drain, the producer-flush primitive,
library operations, error states, cycles and the development bound.
``registration`` holds the state, computed, signal and memo helpers of
``ComponentVMBase`` and the record that owns a view-model's nodes;
``activation`` activates view-models and cascades over their container children
and forwarding decorators; ``native`` holds the native nodes of the library
classes, their internal switch and the announcement nodes; ``read`` reads one
property of another VMx object; ``command_tracking`` tracks the command
predicates, behind a second switch, and ``commands`` holds the helpers that
create and own a command; ``reactions`` holds the construct-scoped reactions and
the release of a view-model's graph at its disposal; ``keyed`` holds the keyed
resources and the driver that loads them; ``diagnostics`` holds the development
reports; ``gate`` holds the drain, which one thread at a time has, and the leaf
lock of the graph
(``spec/proposals/2026-11-15-registered-reactive-state.md``).
Nothing here is public: the underscore keeps it out of the API baseline until
#2166 renames it to ``vmx.reactive``.
"""
