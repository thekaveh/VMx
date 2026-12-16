"""NotebookVM — leaf VM for a notebook tree node.

Capabilities (plan §3.b.5, scenario §6.2):
    ``ISelectable``, ``IExpandable``, ``ICollapsible``, ``IExpansionTogglable``,
    ``IReconstructable``.

The node is a ``HierarchicalVM[NotebookModel, NotebookVM]``, so ``parent``,
``children`` and ``path`` come from VMx, and :class:`NotebooksRootVM` tracks the
current notebook with a ``TreeSelection`` (spec/18 §10). Capability ABCs are
layered on via MRO; ``ExpandableState`` provides the expand/collapse mix-in.
"""

from __future__ import annotations

import dataclasses
from collections.abc import Callable, Iterable

from vmx import (
    ExpandableState,
    HierarchicalVM,
    ICollapsible,
    IExpandable,
    IExpansionTogglable,
    IReconstructable,
    ISelectable,
    MessageHub,
    MessageHubProto,
    RxDispatcher,
)
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.notebook_model import NotebookModel

NotebookChildrenFactory = Callable[["NotebookVM"], Iterable["NotebookVM"]]


class NotebookVM(
    HierarchicalVM[NotebookModel, "NotebookVM"],
    ISelectable,
    IExpandable,
    ICollapsible,
    IExpansionTogglable,
    IReconstructable,
):
    """One node of the notebooks tree."""

    def __init__(
        self,
        *,
        name: str,
        hint: str,
        model: NotebookModel,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        initially_expanded: bool = False,
        children_factory: NotebookChildrenFactory | None = None,
    ) -> None:
        super().__init__(
            model=model,
            children_factory=children_factory if children_factory is not None else _no_children,
            hub=hub,
            dispatcher=dispatcher,
            name=name,
            hint=hint,
        )
        self._expansion = self._own(ExpandableState(initially_expanded))

    # ── Convenience accessors ──────────────────────────────────────────────
    @property
    def hub(self) -> MessageHubProto[Message]:
        """Public hub accessor — exposed so views/tests can subscribe."""
        return self._hub

    @property
    def notebook_name(self) -> str:
        """Derived display name (proxy on :attr:`model`)."""
        return str(self.model.name)

    # ── IExpandable / ICollapsible / IExpansionTogglable ───────────────────
    @property
    def is_expanded(self) -> bool:
        return self._expansion.is_expanded

    def can_expand(self) -> bool:
        return self._expansion.can_expand()

    def expand(self) -> None:
        if not self._expansion.can_expand():
            return
        self._expansion.expand()
        self._emit_expansion_change()

    def can_collapse(self) -> bool:
        return self._expansion.can_collapse()

    def collapse(self) -> None:
        if not self._expansion.can_collapse():
            return
        self._expansion.collapse()
        self._emit_expansion_change()

    def can_toggle_expansion(self) -> bool:
        return self._expansion.can_toggle_expansion()

    def toggle_expansion(self) -> None:
        if self._expansion.is_expanded:
            self.collapse()
        else:
            self.expand()

    def _emit_expansion_change(self) -> None:
        self._notify_property_changed("is_expanded")

    @staticmethod
    def builder() -> NotebookVMBuilder:
        return NotebookVMBuilder()


def _no_children(_: NotebookVM) -> list[NotebookVM]:
    return []


@dataclasses.dataclass(frozen=True, slots=True)
class NotebookVMBuilder:
    """Immutable fluent builder for :class:`NotebookVM` (spec ch. 10)."""

    _name: str | None = None
    _hint: str = ""
    _model: NotebookModel | None = None
    _hub: MessageHubProto[Message] | None = None
    _dispatcher: Dispatcher | None = None
    _initially_expanded: bool = False

    def name(self, value: str) -> NotebookVMBuilder:
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> NotebookVMBuilder:
        return dataclasses.replace(self, _hint=value)

    def model(self, value: NotebookModel) -> NotebookVMBuilder:
        return dataclasses.replace(self, _model=value)

    def services(self, hub: MessageHubProto[Message], dispatcher: Dispatcher) -> NotebookVMBuilder:
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def initially_expanded(self, value: bool) -> NotebookVMBuilder:
        return dataclasses.replace(self, _initially_expanded=value)

    def build(self) -> NotebookVM:
        if self._name is None:
            raise ValueError("name is required")
        if self._model is None:
            raise ValueError("model is required")
        hub = self._hub if self._hub is not None else MessageHub[Message]()
        dispatcher = self._dispatcher if self._dispatcher is not None else RxDispatcher.immediate()
        return NotebookVM(
            name=self._name,
            hint=self._hint,
            model=self._model,
            hub=hub,
            dispatcher=dispatcher,
            initially_expanded=self._initially_expanded,
        )
