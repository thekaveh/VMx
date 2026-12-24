"""Smoke tests — boot/teardown plus real-wiring regressions.

The boot test alone masked a dead message log (call_from_thread raised on
the app thread, the hub swallowed the error per HUB-007, and nothing was
rendered); the real-wiring test drives keys and asserts rendered state.
"""

from __future__ import annotations

import pytest
from vmx.tree import children_of

from vmx_inspector.app import VMxInspectorApp
from vmx_inspector.details_view import DetailsView


@pytest.mark.asyncio
async def test_app_boots_and_exits() -> None:
    app = VMxInspectorApp()
    async with app.run_test(size=(120, 40)) as pilot:
        await pilot.pause()


@pytest.mark.asyncio
async def test_lifecycle_keys_feed_the_message_log_and_refresh_labels() -> None:
    """Pressing a lifecycle key must produce hub-message rows in the log
    and refresh the affected tree label (selection-refresh regression)."""
    from textual.widgets import DataTable, Tree

    app = VMxInspectorApp()
    async with app.run_test(size=(120, 40)) as pilot:
        await pilot.pause()
        table = app.query_one(DataTable)
        assert table.row_count == 0

        await pilot.press("down")
        await pilot.press("d")  # destruct the highlighted VM
        for _ in range(4):
            await pilot.pause()

        assert table.row_count > 0, "hub messages must reach the log"
        tree = app.query_one(Tree)

        def _labels(node) -> list[str]:
            out = [str(node.label)]
            for child in node.children:
                out.extend(_labels(child))
            return out

        assert any("DESTRUCTED" in label for label in _labels(tree.root)), (
            "tree labels must refresh on lifecycle changes"
        )


@pytest.mark.asyncio
async def test_sample_tree_includes_state_lab_nodes() -> None:
    from textual.widgets import Tree

    app = VMxInspectorApp()
    async with app.run_test(size=(120, 40)) as pilot:
        await pilot.pause()
        tree = app.query_one(Tree)

        def _labels(node) -> list[str]:
            out = [str(node.label)]
            for child in node.children:
                out.extend(_labels(child))
            return out

        labels = _labels(tree.root)
        assert any("state-lab" in label for label in labels)
        assert any("form-vm" in label for label in labels)
        assert any("discriminator-vm" in label for label in labels)
        assert any("token-paged-composition" in label for label in labels)


@pytest.mark.asyncio
async def test_sample_tree_shows_aggregate_slots() -> None:
    from textual.widgets import Tree

    app = VMxInspectorApp()
    async with app.run_test(size=(120, 40)) as pilot:
        await pilot.pause()
        tree = app.query_one(Tree)

        def _labels(node) -> list[str]:
            out = [str(node.label)]
            for child in node.children:
                out.extend(_labels(child))
            return out

        labels = _labels(tree.root)
        assert any(label.startswith("details ") for label in labels)
        assert any(label.startswith("summary ") for label in labels)
        assert any(label.startswith("metrics ") for label in labels)

        # A reconstruct of the root gives the aggregate new slot VMs, and the
        # tree must show those, not the disposed ones.
        root = tree.root.children[0]
        assert root is tree.cursor_node
        await pilot.press("r")
        for _ in range(4):
            await pilot.pause()

        details = root.children[-1]
        assert details.data is not None
        assert [node.data for node in details.children] == list(children_of(details.data))
        assert not any("DISPOSED" in label for label in _labels(tree.root))
        parents = app.query_one(DetailsView).parent_map
        assert [parents[id(node.data)] for node in details.children] == ["details", "details"]
