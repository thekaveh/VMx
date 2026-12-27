"""HierarchicalVM[TModel, TVM] — first-class recursive tree ViewModel.

See spec/18-hierarchical-vm.md and ADR-0028.
"""

from __future__ import annotations

from collections.abc import Callable, Hashable, Iterable, Iterator, Sequence
from dataclasses import dataclass, field
from enum import Enum
from functools import partial
from itertools import islice
from typing import Any, Generic, TypeVar, overload

from vmx._reactive import native as _native
from vmx._reactive.activation import activate_attached
from vmx._reactive.graph import ProbeStop, is_probing, untracked
from vmx._refusals import child_is_none
from vmx.components.base import _ComponentVMBase
from vmx.components.protocols import ViewModelType
from vmx.lifecycle.status import ConstructionStatus
from vmx.messages.property_changed import PropertyChangedMessage
from vmx.messages.protocols import Message
from vmx.messages.tree_structure_changed import TreeStructureChange, TreeStructureChangedMessage
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

TModel = TypeVar("TModel")
TVM = TypeVar("TVM", bound="HierarchicalVM[Any, Any]")
_T = TypeVar("_T")


class MissingParentPolicy(Enum):
    """Retention policy for batch items whose parent key is not materialized."""

    PARK = "park"
    REJECT = "reject"


class BatchAttachRejectionReason(Enum):
    """Typed reason why an input item was not attached by ``attach_many``."""

    DUPLICATE_EXISTING_KEY = "duplicate_existing_key"
    DUPLICATE_BATCH_KEY = "duplicate_batch_key"
    ALREADY_ATTACHED = "already_attached"
    MISSING_PARENT = "missing_parent"
    CYCLE = "cycle"
    SELECTOR_FAILED = "selector_failed"
    ATTACHMENT_FAILED = "attachment_failed"


@dataclass(frozen=True)
class BatchAttachRejection(Generic[TVM]):
    """One non-throwing batch-attachment rejection."""

    item: TVM
    reason: BatchAttachRejectionReason
    detail: str | None = None


@dataclass(frozen=True)
class BatchAttachResult(Generic[TVM]):
    """Structured outcome of one ``attach_many`` call."""

    added: list[TVM]
    duplicates: list[TVM]
    orphans: list[TVM]
    rejections: list[BatchAttachRejection[TVM]]


@dataclass(frozen=True)
class _BatchAttachCandidate(Generic[TVM]):
    item: TVM
    key: Hashable
    parent_key: Hashable | None
    retain_if_missing: bool
    # Keys and nodes of the candidate's materialized descendants, pre-order
    # (spec/18 §6, ADR-0212). They join the index when the candidate attaches.
    subtree: tuple[tuple[Hashable, TVM], ...] = ()


@dataclass
class _BatchAttachState(Generic[TVM]):
    """Mutable state that one ``attach_many`` call passes through its phases."""

    root: TVM
    key_of: Callable[[TVM], Hashable]
    parent_key_of: Callable[[TVM], Hashable | None]
    on_missing_parent: MissingParentPolicy
    parked: list[TVM]
    incoming: list[TVM]
    added: list[TVM] = field(default_factory=list)
    duplicates: list[TVM] = field(default_factory=list)
    orphans: list[TVM] = field(default_factory=list)
    rejections: list[BatchAttachRejection[TVM]] = field(default_factory=list)
    # Indexed keys: the existing tree, then each attached candidate and its subtree.
    existing: dict[Hashable, TVM] = field(default_factory=dict)
    candidates: list[_BatchAttachCandidate[TVM]] = field(default_factory=list)
    candidate_keys: set[Hashable] = field(default_factory=set)
    # Each candidate's own key and item; its subtree claims stay in candidate_keys only.
    candidate_items: dict[Hashable, TVM] = field(default_factory=dict)
    # The descendant claims of accepted candidates, by key (ADR-0212).
    descendant_claims: dict[Hashable, TVM] = field(default_factory=dict)
    unresolved: list[_BatchAttachCandidate[TVM]] = field(default_factory=list)

    def result(self) -> BatchAttachResult[TVM]:
        return BatchAttachResult(self.added, self.duplicates, self.orphans, self.rejections)


# ── Native nodes and tree sends (registered reactive state, phase 3a) ─────────
# Each tree getter is a native node of its own (R15.1): children (and
# iteration), parent, depth, is_root, is_leaf, is_first, is_last and path. A
# structural change commits the nodes of every instance that it changes before
# the first send (R15.2): children and is_leaf of each node whose children list
# changes, and parent, is_root, is_first, is_last, depth and path of a node
# whose parent changes, with the depth and path of its materialized
# descendants. The is_first and is_last of the siblings follow the parent's
# children, which their getters read.


def _commit_children(node: HierarchicalVM[Any, Any]) -> None:
    """R15.2: the children list of *node* changed. Native tracking is on."""
    _native.commit(node, "children", "is_leaf")


def _send_from_node(node: HierarchicalVM[Any, Any], message: Message) -> None:
    """Send *message* from *node* on its hub.

    While native tracking is on, it is a publication of *node* (R9.8, R15.2):
    its queued announcements go first, and the send holds the drain. The
    structural change committed the changed nodes before. When the flush
    disposes *node*, it sends nothing more.
    """
    if not _native.active:
        node._hub.send(message)
        return
    disposed = node._status is ConstructionStatus.DISPOSED

    def send() -> None:
        # Only a disposal that the flush caused stops the send: a node disposed
        # before the call sends as it does while native tracking is off.
        if disposed or node._status is not ConstructionStatus.DISPOSED:
            node._hub.send(message)

    _native.publish(node, (), send)


class _ReadOnlyList(Sequence[_T]):
    """Immutable, list-comparable read-only view over a backing list.

    Reads through to the live backing list but exposes no mutators, so a
    consumer handed a node's ``children``/``path`` cannot mutate it and corrupt
    the identity-cache invariants (HIER-004) or other descendants' paths.
    Compares equal to any list/tuple with the same elements so
    existing ``== [...]`` assertions keep working, and is intentionally
    unhashable (mirroring the ``list`` it replaces).
    """

    __slots__ = ("_backing",)

    def __init__(self, backing: list[_T]) -> None:
        self._backing = backing

    @overload
    def __getitem__(self, index: int) -> _T: ...

    @overload
    def __getitem__(self, index: slice) -> Sequence[_T]: ...

    def __getitem__(self, index: int | slice) -> _T | Sequence[_T]:
        return self._backing[index]

    def __len__(self) -> int:
        return len(self._backing)

    def __eq__(self, other: object) -> bool:
        if isinstance(other, _ReadOnlyList):
            return bool(self._backing == other._backing)
        if isinstance(other, list | tuple):
            return bool(list(self._backing) == list(other))
        return NotImplemented

    __hash__ = None  # type: ignore[assignment]  # unhashable, like the list it wraps

    def __repr__(self) -> str:
        return f"{type(self).__name__}({self._backing!r})"


def _materialized_subtree(start: TVM) -> list[TVM]:
    """Walk *start* and its materialized descendants in pre-order.

    ``attach_many`` calls this function, not the public
    ``materialized_subtree()``, so a subclass override of the public read does
    not change batch attachment (ADR-0337).
    """
    result: list[TVM] = []
    stack: list[TVM] = [start]
    while stack:
        node = stack.pop()
        result.append(node)
        cached = node._children_list
        if cached is not None:
            stack.extend(reversed(cached))
    return result


class HierarchicalVM(Generic[TModel, TVM], _ComponentVMBase):
    """Abstract recursive tree ViewModel.

    Each node carries a typed ``TModel`` and may contain children of the same
    concrete type ``TVM``.

    Children are **lazy by default**: the ``children_factory`` is not invoked
    until :attr:`children` is first accessed. Eager materialization is
    requested by passing ``eager_children=True`` at construction time: this
    node then materializes its children and constructs each of them during
    :meth:`_on_construct`, in depth-first order. The option applies per node
    (spec/18 §4), so the whole subtree is eager when the factory creates eager
    nodes.

    Parameters
    ----------
    model:
        Domain model for this node.
    children_factory:
        Callable invoked with ``self`` to produce child ``TVM`` instances.
        Called lazily on first access to :attr:`children` unless
        ``eager_children=True``.
    hub:
        Message hub for pub/sub. **Required** — must be wired explicitly so a
        tree never silently fabricates an isolated hub (ADR-0052).
    dispatcher:
        Dispatcher for async/background scheduling. **Required** — see ``hub``.
    name:
        Optional VM name (defaults to the concrete class name).
    hint:
        Optional display hint string.
    eager_children:
        When ``True``, this node materializes and constructs its children at
        :meth:`construct` time (depth-first). The option applies to this node's
        children only. It continues deeper only through children that are
        eager themselves. Default is ``False`` (lazy).
    """

    def __init__(
        self,
        model: TModel,
        children_factory: Callable[[TVM], Iterable[TVM]],
        hub: MessageHubProto[Any],
        dispatcher: Dispatcher,
        name: str | None = None,
        hint: str = "",
        eager_children: bool = False,
    ) -> None:
        super().__init__(
            name=name or type(self).__name__,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._model: TModel = model
        self._children_factory: Callable[[TVM], Iterable[TVM]] = children_factory
        self._eager_children: bool = eager_children

        self._hierarchical_parent: TVM | None = None
        # ADR-0247 §2.1 and ADR-0248 R3: the tree root of this node. A root stores itself.
        self._structural_root: TVM = self  # type: ignore[assignment]  # CRTP self view
        self._children_list: list[TVM] | None = None
        # Cached read-only facade over ``_children_list`` (VMX-078). The view
        # reads through to the live list (mutated in place by add/remove/
        # reparent) and is identity-stable across accesses.
        self._children_view: _ReadOnlyList[TVM] | None = None
        self._path_cache: _ReadOnlyList[TVM] | None = None
        self._materializing_children = False
        self._materialization_reentered = False
        # Missing-parent items retained by attach_many. Calls made on a
        # descendant always redirect here on the structural root.
        self._parked_attach_items: list[TVM] = []

    # ── Abstract requirement (ViewModelType) ─────────────────────────────────

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.COMPONENT

    # ── Model ────────────────────────────────────────────────────────────────

    @property
    def model(self) -> TModel:
        """The domain model carried by this tree node."""
        return self._model

    # ── Tree identity predicates ─────────────────────────────────────────────

    @property
    def parent(self) -> TVM | None:
        """The parent node; ``None`` when this node is the root."""
        if _native.active:
            _native.track(self, "parent")
        return self._hierarchical_parent

    @property
    def is_root(self) -> bool:
        """``True`` when :attr:`parent` is ``None``."""
        if _native.active:
            _native.track(self, "is_root")
        return self._hierarchical_parent is None

    @property
    def depth(self) -> int:
        """Distance from the root. Root is 0; child of root is 1; etc."""
        if _native.active:
            _native.track(self, "depth")
        depth = 0
        ancestor = self._hierarchical_parent
        while ancestor is not None:
            depth += 1
            ancestor = ancestor._hierarchical_parent
        return depth

    @property
    def is_leaf(self) -> bool:
        """``True`` when this node has no children (materializes :attr:`children`)."""
        if _native.active:
            _native.track(self, "is_leaf")
        return len(self.children) == 0

    @property
    def is_first(self) -> bool:
        """``True`` when this is the first child in its parent's list."""
        if _native.active:
            _native.track(self, "is_first")
        if self._hierarchical_parent is None:
            return False
        sibs = self._hierarchical_parent.children
        return len(sibs) > 0 and sibs[0] is self

    @property
    def is_last(self) -> bool:
        """``True`` when this is the last child in its parent's list."""
        if _native.active:
            _native.track(self, "is_last")
        if self._hierarchical_parent is None:
            return False
        sibs = self._hierarchical_parent.children
        return len(sibs) > 0 and sibs[-1] is self

    # ── Children ─────────────────────────────────────────────────────────────

    @property
    def children(self) -> Sequence[TVM]:
        """The ordered, read-only sequence of child nodes (lazily materialized).

        Spec (chapter 18 §2) mandates ``IReadOnlyList<TVM>``; Python returns a
        genuinely read-only view (``_ReadOnlyList``) over the cached list, so a
        caller cannot mutate it and corrupt the HIER-004 identity cache.
        The view reads through to the live list and is identity-stable
        across accesses.
        """
        if _native.active:
            _native.track(self, "children")
        children = self._children_list
        if children is None:
            children = self._materialize_and_activate()
        if self._children_view is None:
            self._children_view = _ReadOnlyList(children)
        return self._children_view

    @property
    def is_children_materialized(self) -> bool:
        """``True`` when this node holds a child cache (spec chapter 18 §4.1).

        It is ``False`` before the first :attr:`children` read, after
        :meth:`invalidate_children`, and after a rejected hydration. Reading it
        calls no children factory, constructs no node and publishes no message.
        """
        return self._children_list is not None

    def materialized_subtree(self) -> list[TVM]:
        """This node and its materialized descendants, in pre-order (spec chapter 18 §4.1).

        The node comes first, then each materialized child cache is walked in
        child order. Reading it calls no children factory, constructs no node and
        publishes no message. Each call returns a new list, so a later structural
        change does not alter a list returned before.
        """
        return _materialized_subtree(self)  # type: ignore[arg-type]

    # ── Path ─────────────────────────────────────────────────────────────────

    @property
    def path(self) -> Sequence[TVM]:
        """Materialized, cached read-only path from the root to this node (inclusive).

        The cache is invalidated when :attr:`parent` changes. The returned value
        is a genuinely read-only view (``_ReadOnlyList``) — HIER-004 asserts
        cached-identity (``grandchild.path is path``) and a mutable return would
        let a caller corrupt the cache.
        """
        # Also on a cache hit, the path is a dependency (R5.2).
        if _native.active:
            _native.track(self, "path")
        if self._path_cache is None:
            self._path_cache = _ReadOnlyList(self._build_path())
        return self._path_cache

    # ── __iter__ — supports walk / walk_expanded ─────────────────────────────

    def __iter__(self) -> Iterator[TVM]:
        """Iterate materialized children — enables ``walk`` / ``walk_expanded``."""
        return iter(self.children)

    # ── Lifecycle override — eager construction ───────────────────────────────

    def _on_construct(self) -> None:
        super()._on_construct()
        if self._eager_children:
            self._complete_lifecycle_hook_after(
                self._transition_children(list(self.children), construct=True)
            )

    # ── Structural mutation ──────────────────────────────────────────────────

    # Each structural call is one library mutation while native tracking is on
    # (R5.7, R15.2): refused inside an evaluation frame before it changes
    # anything, run untracked, and settled once when it returns.

    def add_child(self, child: TVM) -> None:
        """Add *child* to this node's children, set its parent, and publish
        :class:`~vmx.messages.TreeStructureChangedMessage`.
        """
        if _native.active:
            _native.run("add_child()", partial(self._add_child, child))
            return
        self._add_child(child)

    def _add_child(self, child: TVM) -> None:
        self._reject_structural_reentry()
        if child is None:
            raise child_is_none()
        self._reject_if_disposed()
        self._attach_child(child, explicit_reparent=False)

    def remove_child(self, child: TVM) -> None:
        """Remove *child* from this node's children and publish
        :class:`~vmx.messages.TreeStructureChangedMessage`.
        """
        if _native.active:
            _native.run("remove_child()", partial(self._remove_child, child))
            return
        self._remove_child(child)

    def _remove_child(self, child: TVM) -> None:
        self._reject_structural_reentry()
        if child is None:
            raise child_is_none()
        self._reject_if_disposed()
        self._ensure_children_materialized()
        assert self._children_list is not None
        # Match by identity (not value equality) so a TVM overriding __eq__
        # cannot cause the wrong sibling to be removed — consistent with the
        # HIER-018 cycle check and the reparent detach.
        index = next(
            (i for i, sibling in enumerate(self._children_list) if sibling is child),
            -1,
        )
        if index < 0:
            return  # not a child — no-op
        self._children_list.pop(index)
        child._set_hierarchical_parent(None)
        if _native.active:
            _commit_children(self)
        # The structure message goes first; the child's Parent message follows, so a
        # change made by a Parent subscriber is published after it (ADR-0284).
        _send_from_node(
            self,
            TreeStructureChangedMessage(
                sender=self,
                sender_name=self._name,
                change=TreeStructureChange.REMOVED,
                affected=child,
                index=index,
            ),
        )
        child._notify_parent_changed()

    def reparent_child(self, child: TVM) -> None:
        """Move *child* from its current parent to this node and publish a
        REPARENTED :class:`~vmx.messages.TreeStructureChangedMessage`.
        """
        if _native.active:
            _native.run("reparent_child()", partial(self._reparent_child, child))
            return
        self._reparent_child(child)

    def _reparent_child(self, child: TVM) -> None:
        self._reject_structural_reentry()
        if child is None:
            raise child_is_none()
        self._reject_if_disposed()
        self._attach_child(child, explicit_reparent=True)

    def _attach_child(self, child: TVM, *, explicit_reparent: bool) -> None:
        if child._hierarchical_parent is self:
            return  # already our child — no-op
        if child._ownership_identity._member_owner is not None:
            raise ValueError(f"Cannot attach '{child.name}': it already has an owner.")

        # A disposed parent's child list is frozen, so a transfer out of it
        # refuses before any check or materialization (spec/18 §7.1).
        old_parent = child._hierarchical_parent
        if old_parent is not None and old_parent._is_status_disposed():
            raise RuntimeError(
                f"Cannot move '{child.name}' out of disposed parent '{old_parent.name}'."
            )

        self._reject_reparent_cycle(child)

        # Materialize before mutation so factory failure cannot leave a child
        # detached from its original parent.
        self._ensure_children_materialized()
        # The receiver's factory can adopt the child, so read the parent again.
        old_parent = child._hierarchical_parent
        old_index = -1
        if old_parent is not None:
            old_parent._ensure_children_materialized()
            assert old_parent._children_list is not None
            for i, sibling in enumerate(old_parent._children_list):
                if sibling is child:
                    old_index = i
                    break

        assert self._children_list is not None
        new_index = len(self._children_list)
        if old_index >= 0:
            assert old_parent is not None and old_parent._children_list is not None
            del old_parent._children_list[old_index]
        try:
            self._children_list.append(child)
            child._set_hierarchical_parent(self)
        except BaseException:
            self._children_list[:] = [
                candidate for candidate in self._children_list if candidate is not child
            ]
            if old_index >= 0:
                assert old_parent is not None and old_parent._children_list is not None
                old_parent._children_list.insert(old_index, child)
            if child._hierarchical_parent is not old_parent:
                child._set_hierarchical_parent(old_parent)
            raise

        # A structural root that gains a parent hands its parked items to the new
        # structural root, so they stay reachable and counted (spec/18 §6, ADR-0281).
        if child._parked_attach_items:
            self._tree_root()._parked_attach_items.extend(child._parked_attach_items)
            child._parked_attach_items.clear()

        if _native.active:
            # R15.2: the children of both parents; the link committed the child's nodes.
            _commit_children(self)
            if old_index >= 0:
                assert old_parent is not None
                _commit_children(old_parent)

        reparented = explicit_reparent or old_parent is not None
        try:
            # The structure message goes first; the child's Parent message follows, so a
            # change made by a Parent subscriber is published after it (ADR-0284).
            _send_from_node(
                self,
                TreeStructureChangedMessage(
                    sender=self,
                    sender_name=self._name,
                    change=(
                        TreeStructureChange.REPARENTED if reparented else TreeStructureChange.ADDED
                    ),
                    affected=child,
                    index=-1 if reparented else new_index,
                ),
            )
            child._notify_parent_changed()
        finally:
            # R4.2 c: a child added or moved under an activated node is activated, also
            # when a publication raised. Activation is never undone, so a batch attach
            # that rolls the child back leaves it activated, which is harmless.
            activate_attached(self, (child,))

    def _reject_reparent_cycle(self, child: TVM) -> None:
        """Refuse a move that would make *child* this node or its ancestor (HIER-018).

        The cases of ADR-0248 §2.2 run in order. Only case (d) walks ancestors.
        """
        if child is self:  # (a) the candidate is the receiver
            cycle = True
        elif child._structural_root is not self._structural_root:  # (b) no cycle possible
            cycle = False
        elif child._hierarchical_parent is None:  # (c) the candidate is the shared root
            cycle = True
        else:  # (d) the same tree, so the candidate is an ancestor only if it is on our path
            cycle = self._is_self_or_ancestor(child)
        if cycle:
            raise ValueError(
                f"Cannot reparent '{child.name}' under '{self.name}': "
                "it is this node or one of its ancestors (HIER-018)."
            )

    def _is_self_or_ancestor(self, node: TVM) -> bool:
        """Walk the parent links from this node upward. Used only on error and case (d) paths."""
        current: Any = self
        while current is not None:
            if current is node:
                return True
            current = current._hierarchical_parent
        return False

    @property
    def parked_attach_count(self) -> int:
        """Number of missing-parent items retained on the structural root."""
        return len(self._tree_root()._parked_attach_items)

    def attach_many(
        self,
        items: Iterable[TVM],
        *,
        key_of: Callable[[TVM], Hashable],
        parent_key_of: Callable[[TVM], Hashable | None],
        on_missing_parent: MissingParentPolicy = MissingParentPolicy.PARK,
    ) -> BatchAttachResult[TVM]:
        """Attach an out-of-order batch beneath this node's structural root.

        ``None`` from ``parent_key_of`` means a direct child of the root.
        Duplicate keys, missing parents, selector failures, cycles, and
        already-attached nodes are reported rather than raised. Only genuine
        missing-parent items are retained by the ``PARK`` policy.
        """
        if _native.active:
            return _native.run(
                "attach_many()",
                partial(self._attach_many, items, key_of, parent_key_of, on_missing_parent),
            )
        return self._attach_many(items, key_of, parent_key_of, on_missing_parent)

    def _attach_many(
        self,
        items: Iterable[TVM],
        key_of: Callable[[TVM], Hashable],
        parent_key_of: Callable[[TVM], Hashable | None],
        on_missing_parent: MissingParentPolicy,
    ) -> BatchAttachResult[TVM]:
        self._reject_structural_reentry()
        self._reject_if_disposed()
        root = self._tree_root()
        root._reject_if_disposed()
        incoming = list(items)
        parked = list(root._parked_attach_items)
        root._parked_attach_items.clear()
        state = _BatchAttachState(root, key_of, parent_key_of, on_missing_parent, parked, incoming)
        if not self._index_existing(state):
            return state.result()
        self._classify(state)
        self._resolve_parents(state)
        self._classify_unresolved(state)
        return state.result()

    def _index_existing(self, state: _BatchAttachState[TVM]) -> bool:
        """Index the keys of the existing tree. A selector failure rejects every item."""
        root, key_of, parked = state.root, state.key_of, state.parked
        incoming, rejections, existing = state.incoming, state.rejections, state.existing
        try:
            for node in _materialized_subtree(root):
                key = key_of(node)
                self._validate_batch_key(key)
                existing.setdefault(key, node)
        except Exception as exc:  # selectors are consumer code; contain them
            root._parked_attach_items.extend(parked)
            # A parked instance and a repeated incoming instance are each
            # rejected once (HIER-029, ADR-0281 rule 2).
            seen_ids = {id(item) for item in parked}
            fresh: list[TVM] = []
            for item in incoming:
                if id(item) not in seen_ids:
                    seen_ids.add(id(item))
                    fresh.append(item)
            for item in [*parked, *fresh]:
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.SELECTOR_FAILED,
                        str(exc),
                    )
                )
            return False
        return True

    def _classify(self, state: _BatchAttachState[TVM]) -> None:
        """Classify each parked and incoming item, and claim the keys of its subtree."""
        root, key_of, parent_key_of = state.root, state.key_of, state.parent_key_of
        parked, incoming, on_missing_parent = state.parked, state.incoming, state.on_missing_parent
        existing, candidates = state.existing, state.candidates
        candidate_keys, candidate_items = state.candidate_keys, state.candidate_items
        descendant_claims, rejections = state.descendant_claims, state.rejections
        duplicates = state.duplicates
        seen: set[int] = set()
        for item, was_parked in [
            *((item, True) for item in parked),
            *((item, False) for item in incoming),
        ]:
            # A later copy of an instance this batch already classified gets no
            # report; the first copy keeps its outcome (HIER-029, ADR-0281).
            if id(item) in seen:
                continue
            seen.add(id(item))
            try:
                key = key_of(item)
                self._validate_batch_key(key)
                parent_key = parent_key_of(item)
                if parent_key is not None:
                    self._validate_batch_key(parent_key)
            except Exception as exc:
                if was_parked:
                    root._parked_attach_items.append(item)
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.SELECTOR_FAILED,
                        str(exc),
                    )
                )
                continue

            if key in existing:
                duplicates.append(item)
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.DUPLICATE_EXISTING_KEY,
                    )
                )
                continue
            # An item that is a descendant of an earlier candidate is attached
            # outside the indexed tree (spec/18 §6, ADR-0212).
            claimed_descendant = descendant_claims.get(key) is item
            if claimed_descendant:
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.ALREADY_ATTACHED,
                    )
                )
                continue
            # The same instance as the candidate that holds its key is reported once,
            # by that candidate (ADR-0281), so it is skipped here with no report.
            if candidate_items.get(key) is item:
                continue
            if key in candidate_keys:
                duplicates.append(item)
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.DUPLICATE_BATCH_KEY,
                    )
                )
                continue
            if item._hierarchical_parent is not None:
                rejections.append(
                    BatchAttachRejection(
                        item,
                        BatchAttachRejectionReason.ALREADY_ATTACHED,
                    )
                )
                continue

            # The candidate also claims every key of its materialized subtree
            # (spec/18 §6, ADR-0212); the first claim of a key stays
            # authoritative.
            subtree: list[tuple[Hashable, TVM]] = []
            claimed: set[Hashable] = {key}
            subtree_rejection: BatchAttachRejectionReason | None = None
            subtree_detail: str | None = None
            for descendant in islice(_materialized_subtree(item), 1, None):
                try:
                    descendant_key = key_of(descendant)
                    self._validate_batch_key(descendant_key)
                except Exception as exc:
                    subtree_rejection = BatchAttachRejectionReason.SELECTOR_FAILED
                    subtree_detail = str(exc)
                    break
                if descendant_key in existing:
                    subtree_rejection = BatchAttachRejectionReason.DUPLICATE_EXISTING_KEY
                    break
                if descendant_key in candidate_keys or descendant_key in claimed:
                    subtree_rejection = BatchAttachRejectionReason.DUPLICATE_BATCH_KEY
                    break
                claimed.add(descendant_key)
                subtree.append((descendant_key, descendant))
            if subtree_rejection is BatchAttachRejectionReason.SELECTOR_FAILED:
                if was_parked:
                    root._parked_attach_items.append(item)
                rejections.append(BatchAttachRejection(item, subtree_rejection, subtree_detail))
                continue
            if subtree_rejection is not None:
                duplicates.append(item)
                rejections.append(BatchAttachRejection(item, subtree_rejection))
                continue

            candidate_keys.update(claimed)
            candidate_items[key] = item
            descendant_claims.update(subtree)
            candidates.append(
                _BatchAttachCandidate(
                    item,
                    key,
                    parent_key,
                    was_parked or on_missing_parent is MissingParentPolicy.PARK,
                    tuple(subtree),
                )
            )

    def _resolve_parents(self, state: _BatchAttachState[TVM]) -> None:
        """Attach candidates whose parent is indexed, in rounds, until none makes progress."""
        root, existing, added = state.root, state.existing, state.added
        rejections, candidates = state.rejections, state.candidates
        unresolved = candidates
        while unresolved:
            next_unresolved: list[_BatchAttachCandidate[TVM]] = []
            progressed = False
            for candidate in unresolved:
                parent: TVM | None
                if candidate.parent_key is None:
                    parent = root
                else:
                    parent = existing.get(candidate.parent_key)
                if parent is None:
                    next_unresolved.append(candidate)
                    continue

                parked_before = list(candidate.item._parked_attach_items)
                try:
                    parent.add_child(candidate.item)
                except Exception as exc:
                    self._rollback_batch_attach(parent, candidate.item)
                    # A link that succeeded moved the candidate's parked items to the root;
                    # the rolled-back attach returns them, in order (ADR-0281).
                    if parked_before and not candidate.item._parked_attach_items:
                        root._parked_attach_items[:] = [
                            moved
                            for moved in root._parked_attach_items
                            if not any(moved is earlier for earlier in parked_before)
                        ]
                        candidate.item._parked_attach_items.extend(parked_before)
                    rejections.append(
                        BatchAttachRejection(
                            candidate.item,
                            BatchAttachRejectionReason.ATTACHMENT_FAILED,
                            str(exc),
                        )
                    )
                    continue

                existing[candidate.key] = candidate.item
                existing.update(candidate.subtree)
                added.append(candidate.item)
                progressed = True
            unresolved = next_unresolved
            if not progressed:
                break
        state.unresolved = unresolved

    def _classify_unresolved(self, state: _BatchAttachState[TVM]) -> None:
        """Drop stale parked copies, then classify each unresolved candidate."""
        root, added, rejections = state.root, state.added, state.rejections
        orphans, unresolved = state.orphans, state.unresolved
        # An item this batch attached is in the tree now, so an earlier move of its parked
        # copy onto the root's list is stale and is dropped (ADR-0281).
        root._parked_attach_items[:] = [
            item
            for item in root._parked_attach_items
            if not any(item is attached for attached in added)
        ]

        # A subtree key maps to the candidate that claims it, so a parent key
        # that names the candidate's own descendant is a cycle (ADR-0212).
        unresolved_by_key: dict[Hashable, _BatchAttachCandidate[TVM]] = {}
        for candidate in unresolved:
            unresolved_by_key[candidate.key] = candidate
            for subtree_key, _ in candidate.subtree:
                unresolved_by_key[subtree_key] = candidate
        for candidate in unresolved:
            is_cycle = self._batch_parent_chain_cycles(candidate, unresolved_by_key)
            reason = (
                BatchAttachRejectionReason.CYCLE
                if is_cycle
                else BatchAttachRejectionReason.MISSING_PARENT
            )
            rejections.append(BatchAttachRejection(candidate.item, reason))
            if not is_cycle:
                orphans.append(candidate.item)
                if candidate.retain_if_missing:
                    root._parked_attach_items.append(candidate.item)

    def invalidate_children(self) -> None:
        """Drop this node's materialized child cache.

        The next :attr:`children` access invokes ``children_factory`` again.
        Invalidating an unmaterialized node is a no-op. A disposed node
        refuses (spec/18 §7.1).
        """
        if _native.active:
            _native.run("invalidate_children()", self._invalidate_children)
            return
        self._invalidate_children()

    def _invalidate_children(self) -> None:
        self._reject_structural_reentry()
        self._reject_if_disposed()
        self._drop_children_cache()

    def _drop_children_cache(self) -> None:
        if self._children_list is None:
            return
        for child in self._children_list:
            if child._hierarchical_parent is self:
                child._hierarchical_parent = None
                child._restamp_subtree(child)
        self._children_list = None
        self._children_view = None
        if _native.active:
            _commit_children(self)
        _send_from_node(
            self,
            PropertyChangedMessage.create(
                sender=self,
                sender_name=self._name,
                property_name="children",
            ),
        )

    def invalidate_subtree(self) -> None:
        """Drop cached children for this node and all materialized descendants.

        A disposed node refuses. A disposed descendant keeps its cache, and
        its materialized children are still visited (spec/18 §7.1).
        """
        if _native.active:
            _native.run("invalidate_subtree()", self._invalidate_subtree)
            return
        self._invalidate_subtree()

    def _invalidate_subtree(self) -> None:
        self._reject_structural_reentry()
        self._reject_if_disposed()
        self._invalidate_subtree_nodes()

    def _invalidate_subtree_nodes(self) -> None:
        # ADR-0247 §2.3: an explicit stack in the visit order of the recursive form.
        # A node drops its cache after its children have dropped theirs. A disposed
        # node keeps its cache, but its materialized children are still visited.
        stack: list[tuple[TVM, bool]] = [(self, False)]  # type: ignore[list-item]
        while stack:
            node, dropping = stack.pop()
            if dropping:
                if not node._is_status_disposed():
                    node._drop_children_cache()
                continue
            node._reject_structural_reentry()
            if node._children_list is None:
                continue
            stack.append((node, True))
            stack.extend((child, False) for child in reversed(node._children_list))

    def _on_dispose(self) -> None:
        self._parked_attach_items.clear()
        super()._on_dispose()

    # ── Internal helpers ─────────────────────────────────────────────────────

    def _materialize_children(self) -> list[TVM]:
        if self._materializing_children:
            self._materialization_reentered = True
            raise ValueError("children factory re-entered structural materialization")
        self._materializing_children = True
        self._materialization_reentered = False
        try:
            children = list(self._children_factory(self))  # type: ignore[arg-type]
            if self._materialization_reentered:
                raise ValueError("children factory re-entered a structural operation")
            seen: set[int] = set()
            for child in children:
                if child is None:
                    raise ValueError("children factory returned None")
                identity = id(child)
                if identity in seen:
                    raise ValueError("children factory returned duplicate child identity")
                seen.add(identity)
                # ADR-0248 R1: a child with a parent is rejected. The ancestor walk runs
                # only here, to choose the message. A parentless child is an ancestor
                # only when it is the root of this tree.
                if child._hierarchical_parent is not None:
                    if self._is_self_or_ancestor(child):
                        raise ValueError(
                            "children factory returned this node or one of its ancestors"
                        )
                    raise ValueError("children factory returned an already-parented child")
                if child._ownership_identity._member_owner is not None:
                    raise ValueError("children factory returned a view-model that has an owner")
                if child is self._structural_root:
                    raise ValueError("children factory returned this node or one of its ancestors")
            for child in children:
                child._hierarchical_parent = self
                child._restamp_subtree(self._structural_root)
            return children
        finally:
            self._materializing_children = False
            self._materialization_reentered = False

    def _reject_structural_reentry(self) -> None:
        if not self._materializing_children:
            return
        self._materialization_reentered = True
        raise ValueError("children factory re-entered a structural operation on its receiver")

    def _is_status_disposed(self) -> bool:
        return self.status is ConstructionStatus.DISPOSED

    def _reject_if_disposed(self) -> None:
        """Refuse a structural call on a disposed node (spec/18 §7.1, ADR-0190)."""
        if self._is_status_disposed():
            raise RuntimeError(f"Cannot change the children of disposed node '{self.name}'.")

    def _tree_root(self) -> TVM:
        return self._structural_root

    @staticmethod
    def _validate_batch_key(key: Hashable) -> None:
        if key is None:
            raise ValueError("key_of must not return None")
        hash(key)

    @staticmethod
    def _batch_parent_chain_cycles(
        candidate: _BatchAttachCandidate[TVM],
        unresolved: dict[Hashable, _BatchAttachCandidate[TVM]],
    ) -> bool:
        seen: set[Hashable] = set()
        current: _BatchAttachCandidate[TVM] | None = candidate
        while current is not None:
            if current.key in seen:
                return True
            seen.add(current.key)
            if current.parent_key is None:
                return False
            current = unresolved.get(current.parent_key)
        return False

    @staticmethod
    def _rollback_batch_attach(parent: TVM, child: TVM) -> None:
        if parent._children_list is not None:
            parent._children_list[:] = [item for item in parent._children_list if item is not child]
            if _native.active:
                _commit_children(parent)
        child._hierarchical_parent = None
        child._restamp_subtree(child)

    def _ensure_children_materialized(self) -> None:
        if self._children_list is None:
            self._materialize_and_activate()

    def _materialize_and_activate(self) -> list[TVM]:
        """Materialize the children, then activate them under an activated node (R4.2 c).

        The factory runs untracked: its reads are no dependency of a frame
        that reads :attr:`children` (R5.7). The cache is set first, so a
        baseline that reads :attr:`children` does not call the factory again.
        Activation runs untracked and never raises for a failing baseline, so
        a computed's getter may read :attr:`children`. Inside such a getter
        the factory still runs in an evaluation frame, where a registration
        raises ``ReactiveWriteError`` (R16.7).

        While native tracking is on, the materialization is one library
        mutation that is not refused: it commits the nodes of the hydrated
        children, and inside an evaluation those commits wait until the
        outermost evaluation returns (R15.2). A getter or a hook runs it, so a
        failure of its drain goes to the stream-fed route.

        A development check does not materialize the children: it ends here (R19.1).
        """
        if is_probing():
            raise ProbeStop
        if _native.active:
            return _native.run(None, self._materialize_and_activate_now, stream_fed=True)
        return self._materialize_and_activate_now()

    def _materialize_and_activate_now(self) -> list[TVM]:
        children = untracked(self._materialize_children)
        self._children_list = children
        activate_attached(self, tuple(children))
        return children

    def _reactive_children(self) -> tuple[TVM, ...]:
        """The materialized children; the activation cascade materializes nothing (R4.1)."""
        return () if self._children_list is None else tuple(self._children_list)

    def _build_path(self) -> list[TVM]:
        chain: list[Any] = []
        node: Any = self
        while node is not None:
            chain.append(node)
            node = node._hierarchical_parent
        chain.reverse()
        return chain

    # Links this node to parent and restamps its subtree. It publishes nothing: a
    # structural call sends the parent message after its TreeStructureChangedMessage
    # (ADR-0284).
    def _set_hierarchical_parent(self, parent: TVM | None) -> None:
        if self._hierarchical_parent is parent:
            return
        self._hierarchical_parent = parent
        # ADR-0248 R3: a detached node is its own root, and an attached node takes
        # its parent's root. The restamp also clears the path cache of the subtree.
        if parent is None:
            self._restamp_subtree(self)  # type: ignore[arg-type]  # a root stores itself
        else:
            self._restamp_subtree(parent._structural_root)

    # Publishes this node's parent property change on its own hub. A structural call
    # sends it after the receiver's TreeStructureChangedMessage (spec/18 §7, ADR-0284).
    def _notify_parent_changed(self) -> None:
        _send_from_node(self, PropertyChangedMessage.create(self, self._name, "parent"))

    def _restamp_subtree(self, root: TVM) -> None:
        """Stamp *root* on this node and each materialized descendant, and clear their
        path caches. One iterative traversal (ADR-0248 R3).

        Every caller changed this node's parent: while native tracking is on, its
        link nodes commit, and the depth and path of each visited node (R15.2).
        """
        native = _native.active
        if native:
            _native.commit(self, "parent", "is_root", "is_first", "is_last")
        stack: list[TVM] = [self]  # type: ignore[list-item]
        while stack:
            node = stack.pop()
            node._structural_root = root
            node._path_cache = None
            if native:
                _native.commit(node, "depth", "path")
            if node._children_list is not None:
                stack.extend(node._children_list)
