"""Immutable fluent builders for CompositeVM and CompositeVMOf.

Each setter returns a NEW builder instance via ``dataclasses.replace`` (BLD-001).
``build()`` validates required fields and raises ``BuilderValidationError`` on failure
(BLD-002).

See spec/10-builders.md.
"""

from __future__ import annotations

import dataclasses
from collections.abc import Callable, Iterable
from typing import Generic, TypeVar

from vmx.builders import _validation
from vmx.builders.exceptions import BuilderValidationError
from vmx.components.base import _ComponentVMBase
from vmx.components.child_order import ChildOrder, _require_child_order
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

VM = TypeVar("VM", bound=_ComponentVMBase)
M = TypeVar("M")


# ---------------------------------------------------------------------------
# CompositeVMBuilder — non-modeled CompositeVM
# ---------------------------------------------------------------------------


@dataclasses.dataclass(frozen=True, slots=True)
class CompositeVMBuilder(Generic[VM]):
    """Immutable fluent builder for :class:`~vmx.composites.composite_vm.CompositeVM`.

    Required fields: ``name``, ``services(hub, dispatcher)``, ``children(factory)``.
    """

    __orig_class__: object = dataclasses.field(init=False, repr=False, compare=False)
    _name: str | None = dataclasses.field(default=None)
    _hint: str = dataclasses.field(default="")
    _hub: MessageHubProto[Message] | None = dataclasses.field(default=None)
    _dispatcher: Dispatcher | None = dataclasses.field(default=None)
    _async_selection: bool = dataclasses.field(default=False)
    _auto_construct_on_add: bool = dataclasses.field(default=False)
    _children_factory: Callable[[], Iterable[VM]] | None = dataclasses.field(default=None)
    _on_construct: Callable[[], None] | None = dataclasses.field(default=None)
    _on_destruct: Callable[[], None] | None = dataclasses.field(default=None)
    _current_selector: Callable[[Iterable[VM]], VM | None] | None = dataclasses.field(default=None)
    _on_current_changed: Callable[[VM | None], None] | None = dataclasses.field(default=None)
    _destruct_order: ChildOrder = dataclasses.field(default=ChildOrder.INSERTION)

    # ── Fluent setters ───────────────────────────────────────────────────────

    def name(self, value: str) -> CompositeVMBuilder[VM]:
        """Set the required ``name`` field."""
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> CompositeVMBuilder[VM]:
        """Set the optional ``hint`` field (default: empty string)."""
        return dataclasses.replace(self, _hint=value)

    def services(
        self, hub: MessageHubProto[Message], dispatcher: Dispatcher
    ) -> CompositeVMBuilder[VM]:
        """Set the required hub and dispatcher."""
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def _option_hub(self, hub: MessageHubProto[Message]) -> CompositeVMBuilder[VM]:
        """Retain a hub supplied through the options factory until build validation."""
        return dataclasses.replace(self, _hub=hub)

    def _option_dispatcher(self, dispatcher: Dispatcher) -> CompositeVMBuilder[VM]:
        """Retain a dispatcher supplied through the options factory until build validation."""
        return dataclasses.replace(self, _dispatcher=dispatcher)

    def async_selection(self, value: bool) -> CompositeVMBuilder[VM]:
        """Enable/disable async selection dispatch (default: False)."""
        return dataclasses.replace(self, _async_selection=value)

    def auto_construct_on_add(self, value: bool) -> CompositeVMBuilder[VM]:
        """When True, children added after the composite is Constructed are auto-constructed."""
        return dataclasses.replace(self, _auto_construct_on_add=value)

    def children(self, factory: Callable[[], Iterable[VM]]) -> CompositeVMBuilder[VM]:
        """Set the required children factory, invoked lazily on construct().

        For a composite with no initial children, pass ``lambda: ()`` or
        ``lambda: []`` (per spec/10-builders.md §3 / ADR-0035).
        """
        return dataclasses.replace(self, _children_factory=factory)

    def on_construct(self, callback: Callable[[], None]) -> CompositeVMBuilder[VM]:
        """Set the optional on_construct lifecycle callback."""
        return dataclasses.replace(self, _on_construct=callback)

    def on_destruct(self, callback: Callable[[], None]) -> CompositeVMBuilder[VM]:
        """Set the optional on_destruct lifecycle callback."""
        return dataclasses.replace(self, _on_destruct=callback)

    def current(self, selector: Callable[[Iterable[VM]], VM | None]) -> CompositeVMBuilder[VM]:
        """Set an optional selector that picks the initial ``current`` child during construct.

        The selector runs after all children reach ``Constructed`` and before
        the composite itself transitions to ``Constructed``. Another thread's
        membership transaction never makes the assignment raise or wait. A
        ``None`` result or a value that is not a committed child leaves
        ``current`` at its prior value (initially ``None``). No notification
        fires. The same holds while the composite is being disposed. A child
        that an add or population has attached but not yet admitted is not
        committed yet. On a thread that owns an uncommitted membership
        transaction of the composite, the assignment is a no-op even for a
        committed child. See ADR-0042, ADR-0165, ADR-0173 and spec/06 §3.2
        and §4.3 (COMP-025).
        """
        return dataclasses.replace(self, _current_selector=selector)

    def on_current_changed(self, callback: Callable[[VM | None], None]) -> CompositeVMBuilder[VM]:
        """Set an optional callback invoked synchronously after every ``current`` transition.

        The callback fires AFTER the state is updated, the hub publishes
        ``PropertyChangedMessage("current")`` and its paired local notification
        have fired. Receives the new ``current`` value (which may be ``None``).
        The callback also fires for the initial assignment driven by
        :meth:`current`. See ADR-0042 and spec/06 §3.2 (COMP-026).
        """
        return dataclasses.replace(self, _on_current_changed=callback)

    def destruct_order(self, order: ChildOrder) -> CompositeVMBuilder[VM]:
        """Set the order of the destruct walk and dispose cascade (default: insertion).

        ``ChildOrder.REVERSE`` destructs and disposes the children from the last
        index to the first. Construct order does not change (ADR-0161).
        """
        return dataclasses.replace(self, _destruct_order=_require_child_order(order))

    # ── Build ────────────────────────────────────────────────────────────────

    def build(self) -> CompositeVM[VM]:
        """Validate and construct a :class:`~vmx.composites.composite_vm.CompositeVM`.

        Raises :class:`~vmx.builders.exceptions.BuilderValidationError`
        if a required field is missing.
        """
        from vmx.composites.composite_vm import CompositeVM

        name = _validation.require_field(self._name, "name")
        hub, dispatcher = _validation.require_services(self._hub, self._dispatcher)
        children_factory = _validation.require_field(self._children_factory, "children")

        return CompositeVM(
            name=name,
            hint=self._hint,
            hub=hub,
            dispatcher=dispatcher,
            async_selection=self._async_selection,
            auto_construct_on_add=self._auto_construct_on_add,
            children_factory=children_factory,
            on_construct=self._on_construct,
            on_destruct=self._on_destruct,
            current_selector=self._current_selector,
            on_current_changed=self._on_current_changed,
            destruct_order=self._destruct_order,
        )


# ---------------------------------------------------------------------------
# CompositeVMOfBuilder — modeled CompositeVMOf
# ---------------------------------------------------------------------------


@dataclasses.dataclass(frozen=True, slots=True)
class CompositeVMOfBuilder(Generic[M, VM]):
    """Immutable fluent builder for :class:`~vmx.composites.composite_vm.CompositeVMOf`.

    Required fields: ``name``, ``services(hub, dispatcher)``,
    ``children_models``, ``child_model_to_child_view_model``.
    """

    __orig_class__: object = dataclasses.field(init=False, repr=False, compare=False)
    _name: str | None = dataclasses.field(default=None)
    _hint: str = dataclasses.field(default="")
    _hub: MessageHubProto[Message] | None = dataclasses.field(default=None)
    _dispatcher: Dispatcher | None = dataclasses.field(default=None)
    _async_selection: bool = dataclasses.field(default=False)
    _auto_construct_on_add: bool = dataclasses.field(default=False)
    _children_models: Callable[[], Iterable[M]] | None = dataclasses.field(default=None)
    _child_model_to_child_vm: Callable[[M], VM] | None = dataclasses.field(default=None)
    _on_construct: Callable[[], None] | None = dataclasses.field(default=None)
    _on_destruct: Callable[[], None] | None = dataclasses.field(default=None)
    _current_selector: Callable[[Iterable[VM]], VM | None] | None = dataclasses.field(default=None)
    _on_current_changed: Callable[[VM | None], None] | None = dataclasses.field(default=None)
    _destruct_order: ChildOrder = dataclasses.field(default=ChildOrder.INSERTION)

    # ── Fluent setters ───────────────────────────────────────────────────────

    def name(self, value: str) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _hint=value)

    def services(
        self, hub: MessageHubProto[Message], dispatcher: Dispatcher
    ) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def async_selection(self, value: bool) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _async_selection=value)

    def auto_construct_on_add(self, value: bool) -> CompositeVMOfBuilder[M, VM]:
        """When True, children added after the composite is Constructed are auto-constructed."""
        return dataclasses.replace(self, _auto_construct_on_add=value)

    def children_models(self, factory: Callable[[], Iterable[M]]) -> CompositeVMOfBuilder[M, VM]:
        """Set the required model factory."""
        return dataclasses.replace(self, _children_models=factory)

    def child_model_to_child_view_model(
        self, mapper: Callable[[M], VM]
    ) -> CompositeVMOfBuilder[M, VM]:
        """Set the required model→VM mapper."""
        return dataclasses.replace(self, _child_model_to_child_vm=mapper)

    def on_construct(self, callback: Callable[[], None]) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _on_construct=callback)

    def on_destruct(self, callback: Callable[[], None]) -> CompositeVMOfBuilder[M, VM]:
        return dataclasses.replace(self, _on_destruct=callback)

    def current(self, selector: Callable[[Iterable[VM]], VM | None]) -> CompositeVMOfBuilder[M, VM]:
        """Set an optional selector that picks the initial ``current`` child during construct.

        The selector runs after all children reach ``Constructed`` and before
        the composite itself transitions to ``Constructed``. Another thread's
        membership transaction never makes the assignment raise or wait. A
        ``None`` result or a value that is not a committed child leaves
        ``current`` at its prior value (initially ``None``). No notification
        fires. The same holds while the composite is being disposed. A child
        that an add or population has attached but not yet admitted is not
        committed yet. On a thread that owns an uncommitted membership
        transaction of the composite, the assignment is a no-op even for a
        committed child. See ADR-0042, ADR-0165, ADR-0173 and spec/06 §3.2
        and §4.3 (COMP-025).
        """
        return dataclasses.replace(self, _current_selector=selector)

    def on_current_changed(
        self, callback: Callable[[VM | None], None]
    ) -> CompositeVMOfBuilder[M, VM]:
        """Set an optional callback invoked synchronously after every ``current`` transition.

        The callback fires AFTER the state is updated, the hub publishes
        ``PropertyChangedMessage("current")`` and its paired local notification
        have fired. Receives the new ``current`` value (which may be ``None``).
        The callback also fires for the initial assignment driven by
        :meth:`current`. See ADR-0042 and spec/06 §3.2 (COMP-026).
        """
        return dataclasses.replace(self, _on_current_changed=callback)

    def destruct_order(self, order: ChildOrder) -> CompositeVMOfBuilder[M, VM]:
        """Set the order of the destruct walk and dispose cascade (default: insertion).

        ``ChildOrder.REVERSE`` destructs and disposes the children from the last
        index to the first. Construct order does not change (ADR-0161).
        """
        return dataclasses.replace(self, _destruct_order=_require_child_order(order))

    # ── Build ────────────────────────────────────────────────────────────────

    def build(self) -> CompositeVMOf[M, VM]:
        """Validate and construct a :class:`~vmx.composites.composite_vm.CompositeVMOf`.

        Raises :class:`~vmx.builders.exceptions.BuilderValidationError`
        if a required field is missing.
        """
        from vmx.composites.composite_vm import CompositeVMOf

        name = _validation.require_field(self._name, "name")
        hub, dispatcher = _validation.require_services(self._hub, self._dispatcher)
        if self._children_models is None:
            raise BuilderValidationError("children_models")
        if self._child_model_to_child_vm is None:
            raise BuilderValidationError("child_model_to_child_view_model")

        return CompositeVMOf(
            name=name,
            hint=self._hint,
            hub=hub,
            dispatcher=dispatcher,
            async_selection=self._async_selection,
            auto_construct_on_add=self._auto_construct_on_add,
            children_models=self._children_models,
            child_model_to_child_vm=self._child_model_to_child_vm,
            on_construct=self._on_construct,
            on_destruct=self._on_destruct,
            current_selector=self._current_selector,
            on_current_changed=self._on_current_changed,
            destruct_order=self._destruct_order,
        )


# Forward references
from vmx.composites.composite_vm import CompositeVM, CompositeVMOf  # noqa: E402

__all__ = [
    "CompositeVMBuilder",
    "CompositeVMOfBuilder",
]
