"""NotebooksRootVM — root of the notebooks tree.

The notebooks form a ``HierarchicalVM[NotebookModel, NotebookVM]`` tree under a
hidden root node, whose children are the top-level notebooks. Each node's
children factory reads the repository models by ``parent_id``. A
``TreeSelection`` on the hidden root holds the current notebook (spec/18 §10):
it rejects a notebook outside the tree and clears itself when the current
notebook leaves it. ``add_notebook`` persists via the repo, attaches the node
with ``add_child``, and also publishes a root-level
:class:`vmx.TreeStructureChangedMessage`.

``all`` is an :class:`~vmx.ObservableList` that mirrors the tree depth first,
because the NiceGUI page refreshes on its ``Count`` change. The root-level
``TreeStructureChangedMessage`` stays because the Textual tree refreshes only on
a message from this VM. No user action removes a notebook. ``populate()``
replaces the tree once at startup, disposing the previous nodes first.
"""

from __future__ import annotations

import dataclasses
import uuid

from vmx import (
    AsyncRelayCommand,
    ComponentVM,
    ConstructionStatus,
    INewCreatable,
    IReconstructable,
    MessageHub,
    MessageHubProto,
    ObservableList,
    RxDispatcher,
    TreeSelection,
    TreeStructureChange,
    TreeStructureChangedMessage,
)
from vmx.messages.protocols import Message
from vmx.notifications import INotificationHub, Notification, NotificationType
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.note_repository import INoteRepository
from notes_showcase.models.notebook_model import NotebookModel
from notes_showcase.viewmodels.notebook_vm import NotebookVM


class NotebooksRootVM(ComponentVM, INewCreatable, IReconstructable):
    """Root VM owning the notebooks tree and its current notebook."""

    def __init__(
        self,
        *,
        name: str,
        hint: str,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        repository: INoteRepository,
        notification_hub: INotificationHub | None = None,
    ) -> None:
        super().__init__(name=name, hint=hint, hub=hub, dispatcher=dispatcher)
        self._repo = repository
        self._notification_hub = notification_hub
        # Repository models; the children factory reads them by parent_id.
        self._models: list[NotebookModel] = []
        # Depth-first mirror of the tree (parents before children).
        self._notebooks: ObservableList[NotebookVM] = ObservableList()
        # Hidden root node; its children are the top-level notebooks.
        self._tree = self._build_node(NotebookModel(id="", name="", parent_id=None))
        self._selection: TreeSelection[NotebookVM] = TreeSelection(self._tree)
        # Forward the helper's changes (spec/14 rule 6).
        self._current_forwarding = self._selection.current_changed.subscribe(
            on_next=lambda _: self._notify_property_changed("current")
        )

        self._add_notebook_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(self.can_create_new)
            .task(self._add_default_notebook)
            .build()
        )

    # ── Convenience hub accessor ───────────────────────────────────────────
    @property
    def hub(self) -> MessageHubProto[Message]:
        return self._hub

    # ── Collection projections ─────────────────────────────────────────────
    @property
    def all(self) -> ObservableList[NotebookVM]:
        """All notebook VMs, depth first."""
        return self._notebooks

    @property
    def roots(self) -> list[NotebookVM]:
        """Top-level notebook VMs (children of the hidden root node)."""
        return list(self._tree.children)

    def children_of(self, parent: NotebookVM) -> list[NotebookVM]:
        """Children of *parent*."""
        return list(parent.children)

    def walk(self) -> list[NotebookVM]:
        """All notebook VMs, depth first."""
        return list(self._notebooks)

    # ── current (two-way bindable) ─────────────────────────────────────────
    @property
    def current(self) -> NotebookVM | None:
        """The current notebook; ``None`` once it leaves the tree."""
        return self._selection.current

    @current.setter
    def current(self, value: NotebookVM | None) -> None:
        if value is None:
            self._selection.clear()
            return
        if value is self._tree:
            raise ValueError("The hidden tree root is not a notebook")
        self._selection.select(value)

    # ── INewCreatable ──────────────────────────────────────────────────────
    def can_create_new(self) -> bool:
        return self._status == ConstructionStatus.CONSTRUCTED

    def create_new(self) -> None:
        """Enter the observable async command path for a default notebook."""
        self._add_notebook_command.execute()

    async def _add_default_notebook(self) -> None:
        await self.add_notebook(parent_id=None, name="New Notebook")

    @property
    def add_notebook_command(self) -> AsyncRelayCommand:
        return self._add_notebook_command

    # ── Async mutation ─────────────────────────────────────────────────────
    async def add_notebook(self, parent_id: str | None, name: str) -> NotebookVM:
        """Persist a new notebook via the repo and publish TreeStructureChanged.

        Returns the newly created :class:`NotebookVM`.
        """
        nb_id = f"nb-{uuid.uuid4().hex[:6]}"
        model = NotebookModel(id=nb_id, name=name, parent_id=parent_id)
        # Resolve the parent before persisting, so an unknown parent writes nothing.
        parent = (
            self._tree
            if parent_id is None
            else next((nb for nb in self._notebooks if nb.model.id == parent_id), None)
        )
        if parent is None:
            raise ValueError(f"Unknown parent notebook {parent_id!r}")
        await self._repo.add_notebook(model)
        vm = self._build_node(model)
        vm.construct()
        # Attach before recording the model: add_child materializes the
        # parent's children from _models first, which must not yet contain
        # this model.
        parent.add_child(vm)
        self._models.append(model)
        self._notebooks.insert(self._depth_first().index(vm), vm)
        self._hub.send(
            TreeStructureChangedMessage(
                sender=self,
                sender_name=self._name,
                change=TreeStructureChange.ADDED,
                affected=vm,
                index=len(parent.children) - 1,
            )
        )
        # Spec §6.2: publish a "Notebook added" notification (cross-flavor
        # parity with the C# and TypeScript flavors). No-op when no
        # notification hub is wired.
        if self._notification_hub is not None:
            self._notification_hub.post(
                Notification(
                    NotificationType.NOTIFICATION,
                    f"Notebook added: “{name}”",
                )
            )
        return vm

    async def populate(self) -> None:
        """Replace the tree with fresh data from the repo.

        Disposes any previously-held VMs first. Called by
        :meth:`WorkspaceVM.construct_async` during workspace startup.
        """
        notebooks, _ = await self._repo.load_all()
        previous = list(self._notebooks)
        self._models = list(notebooks)
        # Dropping the cache detaches the old nodes, so the selection clears.
        self._tree.invalidate_children()
        for prev in previous:
            prev.dispose()
        nodes = self._depth_first()
        for nb in nodes:
            nb.construct()
        # Replace via a single Reset emission rather than per-item churn.
        self._notebooks.replace_all(nodes)
        # Re-broadcast a tree-structure reset so subscribers refresh.
        self._hub.send(
            TreeStructureChangedMessage(
                sender=self,
                sender_name=self._name,
                change=TreeStructureChange.ADDED,
                affected=self,
                index=-1,
            )
        )

    # ── Lifecycle overrides ────────────────────────────────────────────────
    def _on_destruct(self) -> None:
        for nb in list(self._notebooks):
            nb.destruct()
        super()._on_destruct()

    def _on_dispose(self) -> None:
        # kept in the hook: the selection releases before the nodes it watches;
        # the nodes live in a runtime list and do not cascade (spec/18 §3).
        self._current_forwarding.dispose()
        self._selection.dispose()
        for nb in list(self._notebooks):
            nb.dispose()
        self._tree.dispose()
        super()._on_dispose()

    # ── Node helpers ───────────────────────────────────────────────────────
    def _build_node(self, model: NotebookModel) -> NotebookVM:
        return NotebookVM(
            name="nb:root" if model.id == "" else f"nb:{model.id}",
            hint="",
            model=model,
            hub=self._hub,
            dispatcher=self._dispatcher,
            children_factory=self._children_for,
        )

    def _children_for(self, parent: NotebookVM) -> list[NotebookVM]:
        parent_id = None if parent is self._tree else parent.model.id
        return [self._build_node(m) for m in self._models if m.parent_id == parent_id]

    def _depth_first(self) -> list[NotebookVM]:
        nodes: list[NotebookVM] = []

        def visit(parent: NotebookVM) -> None:
            for child in parent.children:
                nodes.append(child)
                visit(child)

        visit(self._tree)
        return nodes

    # ── Builder entry-point ────────────────────────────────────────────────
    @staticmethod
    def builder() -> NotebooksRootVMBuilder:  # type: ignore[override]
        # Narrows ComponentVM.builder() to the showcase NotebooksRootVMBuilder.
        return NotebooksRootVMBuilder()


@dataclasses.dataclass(frozen=True, slots=True)
class NotebooksRootVMBuilder:
    """Immutable fluent builder for :class:`NotebooksRootVM`."""

    _name: str | None = None
    _hint: str = ""
    _hub: MessageHubProto[Message] | None = None
    _dispatcher: Dispatcher | None = None
    _repo: INoteRepository | None = None
    _notification_hub: INotificationHub | None = None

    def name(self, value: str) -> NotebooksRootVMBuilder:
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> NotebooksRootVMBuilder:
        return dataclasses.replace(self, _hint=value)

    def services(
        self, hub: MessageHubProto[Message], dispatcher: Dispatcher
    ) -> NotebooksRootVMBuilder:
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def repository(self, repo: INoteRepository) -> NotebooksRootVMBuilder:
        return dataclasses.replace(self, _repo=repo)

    def notification_hub(self, nh: INotificationHub) -> NotebooksRootVMBuilder:
        return dataclasses.replace(self, _notification_hub=nh)

    def build(self) -> NotebooksRootVM:
        if self._name is None:
            raise ValueError("name is required")
        if self._repo is None:
            raise ValueError("repository is required")
        hub = self._hub if self._hub is not None else MessageHub[Message]()
        dispatcher = self._dispatcher if self._dispatcher is not None else RxDispatcher.immediate()
        return NotebooksRootVM(
            name=self._name,
            hint=self._hint,
            hub=hub,
            dispatcher=dispatcher,
            repository=self._repo,
            notification_hub=self._notification_hub,
        )
