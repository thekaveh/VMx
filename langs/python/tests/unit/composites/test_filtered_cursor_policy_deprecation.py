"""``PRESERVE_IF_VISIBLE`` warns once, at the code that builds the view (ADR-0443, #1764).

Python hides a ``DeprecationWarning`` that names library code, so the warning must
name the caller also for the scored view and for a generic alias.
"""

from __future__ import annotations

from collections.abc import Callable

import pytest

from vmx.components.component_vm import ComponentVM
from vmx.composites.composite_vm import CompositeVM
from vmx.composites.filtered_composite_vm import FilteredCompositeVM, FilteredCursorPolicy
from vmx.composites.scored_filtered_composite_vm import ScoredFilteredCompositeVM
from vmx.services.null_dispatcher import NULL_DISPATCHER
from vmx.services.null_message_hub import NULL_MESSAGE_HUB

_ALIAS = FilteredCursorPolicy.PRESERVE_IF_VISIBLE
_View = FilteredCompositeVM[ComponentVM]


def _source() -> CompositeVM[ComponentVM]:
    vm: CompositeVM[ComponentVM] = (
        CompositeVM.builder()
        .name("source")
        .services(NULL_MESSAGE_HUB, NULL_DISPATCHER)
        .children(lambda: [])
        .build()
    )
    return vm


@pytest.mark.parametrize(
    "build",
    [
        pytest.param(lambda: FilteredCompositeVM(_source(), cursor_policy=_ALIAS), id="direct"),
        pytest.param(
            lambda: ScoredFilteredCompositeVM(_source(), scorer=lambda _: 1, cursor_policy=_ALIAS),
            id="scored",
        ),
        pytest.param(
            lambda: FilteredCompositeVM[ComponentVM](_source(), cursor_policy=_ALIAS),
            id="generic-alias",
        ),
    ],
)
def test_the_warning_names_the_code_that_builds_the_view(build: Callable[[], _View]) -> None:
    with pytest.warns(DeprecationWarning, match="use FilteredCursorPolicy.CLEAR") as seen:
        build()

    assert [warning.filename for warning in seen] == [__file__]
