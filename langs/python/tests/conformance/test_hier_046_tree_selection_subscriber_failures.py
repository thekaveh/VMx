"""HIER-046 — a failing TreeSelection.current_changed subscriber stops no other one (ADR-0277).

Spec: spec/18-hierarchical-vm.md §10.3, spec/03-messages.md §3.6, ADR-0191, ADR-0277
"""

from __future__ import annotations

import pytest

from tests.conformance.test_hier_033_to_040_tree_selection import Node, Tree, recorder
from vmx.hierarchical import TreeSelection


class SubscriberError(Exception):
    """Raised by the failing subscriber in these tests."""


@pytest.mark.conformance("HIER-046")
def test_HIER_046_failing_subscriber_stops_no_other_subscriber() -> None:
    tree = Tree()
    selection: TreeSelection[Node] = TreeSelection(tree.root)
    failing: list[Node | None] = []

    def fail(node: Node | None) -> None:
        failing.append(node)
        raise SubscriberError

    selection.current_changed.subscribe(fail)
    seen = recorder(selection)

    # Call-fed: each Select and Clear rethrows the failure after every subscriber ran.
    with pytest.raises(SubscriberError):
        selection.select(tree.a)
    with pytest.raises(SubscriberError):
        selection.clear()
    with pytest.raises(SubscriberError):
        selection.select(tree.aa)

    # Stream-fed: removing the selected ancestor clears the selection; the hub discards the failure.
    tree.root.remove_child(tree.a)

    assert failing == [tree.a, None, tree.aa, None]
    assert seen == [tree.a, None, tree.aa, None]
    assert selection.current is None


@pytest.mark.conformance("HIER-046")
def test_HIER_046_failing_completion_observer_stops_no_later_completion() -> None:
    tree = Tree()
    selection: TreeSelection[Node] = TreeSelection(tree.root)
    completed: list[bool] = []

    def fail_on_completion() -> None:
        raise SubscriberError

    selection.current_changed.subscribe(on_completed=fail_on_completion)
    selection.current_changed.subscribe(on_completed=lambda: completed.append(True))

    with pytest.raises(SubscriberError):
        selection.dispose()

    assert completed == [True]
    assert selection.current is None
