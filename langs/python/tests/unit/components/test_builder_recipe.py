"""A reusable builder recipe is a plain function (ADR-0359).

The docs-snippet region backs
docs/content/primitives/builders-collections-tree-utilities.md.
"""

from __future__ import annotations

import gc
import weakref

from vmx import ComponentVM, ComponentVMBuilder, MessageHub, NullDispatcher


def test_recipe_gives_independent_builds_and_local_override_wins() -> None:
    hub = MessageHub()
    dispatcher = NullDispatcher()

    # docs-snippet:start builder-recipe
    def panel(builder: ComponentVMBuilder) -> ComponentVMBuilder:
        return builder.services(hub, dispatcher).hint("panel")

    first = panel(ComponentVM.builder().name("first")).build()
    second = panel(ComponentVM.builder().name("second")).hint("local").build()
    # docs-snippet:end builder-recipe

    assert first is not second
    assert first.hint == "panel"
    assert second.hint == "local"
    ref = weakref.ref(first)
    del first
    gc.collect()
    assert ref() is None
