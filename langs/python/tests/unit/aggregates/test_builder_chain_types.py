"""Type-inference check for the aggregate builder chain (issue #1931).

The shared builder base types ``name``, ``hint`` and ``services`` with a
self-typed TypeVar, so a chain keeps the concrete builder type. The annotated
assignment below is checked by ``mypy --strict``: if a setter returned the base
type instead, the assignment would fail type checking. The runtime assertion
only confirms the chain yields the expected builder class.
"""

from __future__ import annotations

from vmx.aggregates.builders import AggregateVM2Builder
from vmx.components import ComponentVM


def test_aggregate_builder_chain_keeps_concrete_type() -> None:
    builder: AggregateVM2Builder[ComponentVM, ComponentVM] = (
        AggregateVM2Builder[ComponentVM, ComponentVM]().name("x").hint("h")
    )
    assert isinstance(builder, AggregateVM2Builder)
