"""Conformance tests: FWD-001..005.

FWD-001: ForwardingComponentVM with no overrides delegates every member to wrapped.
FWD-002: Selective override of ``hint`` returns "OVERRIDE"; all others still delegate.
FWD-003: ForwardingCompositeVM iteration yields wrapped's children in order.
FWD-005: Resources registered through a decorator belong to the wrapped component.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import Any
from unittest.mock import MagicMock, PropertyMock

import pytest

from vmx.components.builders import ComponentVMOfBuilder
from vmx.components.protocols import ViewModelType
from vmx.composites.builders import CompositeVMBuilder
from vmx.forwarding.component import ForwardingComponentVM
from vmx.forwarding.composite import ForwardingCompositeVM
from vmx.groups.builders import GroupVMBuilder
from vmx.lifecycle.status import ConstructionStatus
from vmx.services.dispatcher import RxDispatcher

# ---------------------------------------------------------------------------
# Helpers
# ---------------------------------------------------------------------------


def _make_component_inner() -> MagicMock:
    """Minimal ComponentVMOfProto[str] mock with deterministic values.

    Each command and each ``can_*`` predicate returns its own object, so an
    identity check fails when a forwarder returns a different member.
    """
    m = MagicMock()
    type(m).name = PropertyMock(return_value="inner-name")
    type(m).hint = PropertyMock(return_value="inner-hint")
    type(m).type = PropertyMock(return_value=ViewModelType.COMPONENT)
    type(m).is_current = PropertyMock(return_value=False)
    type(m).is_constructed = PropertyMock(return_value=True)
    type(m).status = PropertyMock(return_value=ConstructionStatus.CONSTRUCTED)
    type(m).model = PropertyMock(return_value="inner-model")
    type(m).modeled_hint = PropertyMock(return_value="inner-modeled-hint")
    type(m).property_changed = PropertyMock(return_value=MagicMock())
    type(m).select_command = PropertyMock(return_value=MagicMock(name="select_command"))
    type(m).deselect_command = PropertyMock(return_value=MagicMock(name="deselect_command"))
    type(m).select_next_command = PropertyMock(return_value=MagicMock(name="select_next_command"))
    type(m).select_previous_command = PropertyMock(
        return_value=MagicMock(name="select_previous_command")
    )
    type(m).reconstruct_command = PropertyMock(return_value=MagicMock(name="reconstruct_command"))
    m.can_construct.return_value = MagicMock(name="can_construct")
    m.can_destruct.return_value = MagicMock(name="can_destruct")
    m.can_reconstruct.return_value = MagicMock(name="can_reconstruct")
    m.can_select.return_value = MagicMock(name="can_select")
    m.can_deselect.return_value = MagicMock(name="can_deselect")
    return m


def _make_composite_inner(children: list[Any]) -> MagicMock:
    """Minimal CompositeVMProto[Any] mock with fixed children list."""
    m = MagicMock()
    type(m).name = PropertyMock(return_value="comp-name")
    type(m).hint = PropertyMock(return_value="comp-hint")
    type(m).type = PropertyMock(return_value=ViewModelType.COMPOSITE)
    type(m).is_current = PropertyMock(return_value=False)
    type(m).is_constructed = PropertyMock(return_value=True)
    type(m).status = PropertyMock(return_value=ConstructionStatus.CONSTRUCTED)
    type(m).property_changed = PropertyMock(return_value=MagicMock())
    _cmd = MagicMock()
    type(m).select_command = PropertyMock(return_value=_cmd)
    type(m).deselect_command = PropertyMock(return_value=_cmd)
    type(m).select_next_command = PropertyMock(return_value=_cmd)
    type(m).select_previous_command = PropertyMock(return_value=_cmd)
    type(m).reconstruct_command = PropertyMock(return_value=_cmd)
    type(m).current = PropertyMock(return_value=None)
    type(m).on_collection_changed = PropertyMock(return_value=MagicMock())
    type(m).count = PropertyMock(return_value=len(children))
    m.can_construct.return_value = True
    m.can_destruct.return_value = True
    m.can_reconstruct.return_value = False
    m.can_select.return_value = False
    m.can_deselect.return_value = False
    m.can_select_component.return_value = True
    m.__iter__ = MagicMock(return_value=iter(children))
    return m


# ---------------------------------------------------------------------------
# FWD-001: concrete no-override subclass delegates every member to inner
# ---------------------------------------------------------------------------


class _NoOverrideVM(ForwardingComponentVM[str]):
    def __init__(self, inner: Any) -> None:
        super().__init__(inner)


@pytest.mark.conformance("FWD-001")
def test_FWD_001_no_override_delegates_every_member() -> None:
    """Every public member of the forwarding VM reads/invokes the wrapped VM."""
    inner = _make_component_inner()
    fwd = _NoOverrideVM(inner)

    # ── Identity ──────────────────────────────────────────────────────────────
    assert fwd.name == inner.name
    assert fwd.hint == inner.hint
    assert fwd.type is inner.type

    # ── State ─────────────────────────────────────────────────────────────────
    assert fwd.is_current == inner.is_current
    assert fwd.is_constructed == inner.is_constructed
    assert fwd.status is inner.status

    # ── Model ─────────────────────────────────────────────────────────────────
    assert fwd.model == inner.model
    assert fwd.modeled_hint == inner.modeled_hint

    # ── Commands (reference equality — same object from inner) ────────────────
    assert fwd.select_command is inner.select_command
    assert fwd.deselect_command is inner.deselect_command
    assert fwd.select_next_command is inner.select_next_command
    assert fwd.select_previous_command is inner.select_previous_command
    assert fwd.reconstruct_command is inner.reconstruct_command

    # ── Lifecycle predicates ──────────────────────────────────────────────────
    assert fwd.can_construct() is inner.can_construct()
    assert fwd.can_destruct() is inner.can_destruct()
    assert fwd.can_reconstruct() is inner.can_reconstruct()

    # ── Lifecycle mutators call through to inner ──────────────────────────────
    fwd.construct()
    inner.construct.assert_called_once()

    fwd.destruct()
    inner.destruct.assert_called_once()

    fwd.reconstruct()
    inner.reconstruct.assert_called_once()

    fwd.dispose()
    inner.dispose.assert_called_once()

    # ── Selection predicates ──────────────────────────────────────────────────
    assert fwd.can_select() is inner.can_select()
    assert fwd.can_deselect() is inner.can_deselect()

    # ── Selection mutators ────────────────────────────────────────────────────
    fwd.select()
    inner.select.assert_called_once()

    fwd.deselect()
    inner.deselect.assert_called_once()


@pytest.mark.conformance("FWD-001")
def test_forwarding_component_is_a_transparent_container_child() -> None:
    inner = ComponentVMOfBuilder[str]().name("inner").model("model").with_null_services().build()
    forwarding = ForwardingComponentVM(inner)
    composite = (
        CompositeVMBuilder[ForwardingComponentVM[str]]()
        .name("root")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: ())
        .build()
    )

    composite.add(forwarding)
    composite.construct()
    forwarding.select_command.execute()

    assert composite.current is forwarding
    assert forwarding.is_current
    assert inner.is_current


@pytest.mark.conformance("FWD-004")
def test_FWD_004_forwarding_component_transfers_one_underlying_owner() -> None:
    """Attaching a decorator moves its wrapped identity out of any old parent."""
    inner = ComponentVMOfBuilder[str]().name("inner").model("model").with_null_services().build()
    old_parent = (
        CompositeVMBuilder[Any]()
        .name("old")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: ())
        .build()
    )
    group = (
        GroupVMBuilder[Any]()
        .name("group")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: ())
        .build()
    )
    destination = (
        CompositeVMBuilder[Any]()
        .name("destination")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: ())
        .build()
    )
    old_parent.add(inner)
    forwarding = ForwardingComponentVM(inner)

    group.add(forwarding)

    assert old_parent.snapshot() == ()
    assert group.snapshot() == (forwarding,)

    alternate_forwarding = ForwardingComponentVM(inner)
    destination.add(alternate_forwarding)
    destination.construct()
    alternate_forwarding.select_command.execute()

    assert group.snapshot() == ()
    assert destination.snapshot() == (alternate_forwarding,)
    assert destination.current is alternate_forwarding
    assert inner.is_current

    group.add(forwarding)

    assert destination.snapshot() == ()
    assert destination.current is None
    assert group.snapshot() == (forwarding,)

    nested = ForwardingComponentVM(forwarding)
    destination.add(nested)
    final_alias = ForwardingComponentVM(inner)
    group.add(final_alias)

    assert destination.snapshot() == ()
    assert group.snapshot() == (final_alias,)

    destination.add(nested)
    assert group.snapshot() == ()
    assert destination.snapshot() == (nested,)

    duplicate_composite = (
        CompositeVMBuilder[Any]()
        .name("duplicate-composite")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: [ForwardingComponentVM(inner), ForwardingComponentVM(inner)])
        .build()
    )
    duplicate_group = (
        GroupVMBuilder[Any]()
        .name("duplicate-group")
        .services(inner.hub, RxDispatcher.immediate())
        .children(lambda: [ForwardingComponentVM(inner), ForwardingComponentVM(inner)])
        .build()
    )

    with pytest.raises(ValueError, match="duplicate canonical child identity"):
        duplicate_composite.construct()
    with pytest.raises(ValueError, match="duplicate canonical child identity"):
        duplicate_group.construct()


# ---------------------------------------------------------------------------
# FWD-002: selective override of ``hint`` returns "OVERRIDE"; others delegate
# ---------------------------------------------------------------------------


class _HintOverrideVM(ForwardingComponentVM[str]):
    """Subclass that overrides only ``hint`` to return a fixed string."""

    def __init__(self, inner: Any) -> None:
        super().__init__(inner)

    @property
    def hint(self) -> str:
        return "OVERRIDE"


@pytest.mark.conformance("FWD-002")
def test_FWD_002_hint_override_returns_override_all_others_delegate() -> None:
    """Overriding hint returns 'OVERRIDE'; every other member still delegates."""
    inner = _make_component_inner()
    fwd = _HintOverrideVM(inner)

    # Overridden member.
    assert fwd.hint == "OVERRIDE"

    # All other members still delegate to inner.
    assert fwd.name == inner.name
    assert fwd.type is inner.type
    assert fwd.is_current == inner.is_current
    assert fwd.is_constructed == inner.is_constructed
    assert fwd.status is inner.status
    assert fwd.model == inner.model
    assert fwd.modeled_hint == inner.modeled_hint
    assert fwd.select_command is inner.select_command
    assert fwd.can_construct() is inner.can_construct()
    assert fwd.can_select() is inner.can_select()


# ---------------------------------------------------------------------------
# FWD-003: ForwardingCompositeVM iteration yields wrapped's children in order
# ---------------------------------------------------------------------------


class _NoOverrideCompositeVM(ForwardingCompositeVM[Any]):
    def __init__(self, inner: Any) -> None:
        super().__init__(inner)


@pytest.mark.conformance("FWD-003")
def test_FWD_003_forwarding_composite_iteration_yields_children_in_order() -> None:
    """Iterating the forwarding composite yields vm1, vm2 in order from wrapped."""
    vm1 = MagicMock(name="vm1")
    vm2 = MagicMock(name="vm2")
    inner = _make_composite_inner([vm1, vm2])
    fwd = _NoOverrideCompositeVM(inner)

    result = list(fwd)
    assert result == [vm1, vm2], f"Expected [vm1, vm2], got {result}"
    assert result[0] is vm1
    assert result[1] is vm2


def test_forwarding_composite_setitem_delegates_to_wrapped() -> None:
    """fwd[i] = value forwards to wrapped[i] = value (parity with C# this[int] setter)."""
    vm1 = MagicMock(name="vm1")
    vm2 = MagicMock(name="vm2")
    vm3 = MagicMock(name="vm3")
    inner = _make_composite_inner([vm1, vm2])
    fwd = _NoOverrideCompositeVM(inner)

    fwd[1] = vm3

    inner.__setitem__.assert_called_once_with(1, vm3)


class _OwningDecorator(ForwardingComponentVM[str]):
    def register(self, resource: Callable[[], None]) -> None:
        self._own(resource)


def _make_real_inner() -> Any:
    return ComponentVMOfBuilder[str]().name("inner").model("m").with_null_services().build()


@pytest.mark.conformance("FWD-005")
def test_FWD_005_decorators_register_owned_resources_on_the_wrapped_component() -> None:
    inner = _make_real_inner()
    first = _OwningDecorator(inner)
    second = _OwningDecorator(first)
    released: list[str] = []
    first.register(lambda: released.append("r1"))
    second.register(lambda: released.append("r2"))
    inner.construct()

    second.dispose()

    assert inner.status is ConstructionStatus.DISPOSED
    assert released == ["r2", "r1"]

    first.register(lambda: released.append("r3"))
    assert released == ["r2", "r1", "r3"]

    first.dispose()
    second.dispose()
    inner.dispose()
    assert released == ["r2", "r1", "r3"]


@pytest.mark.conformance("FWD-005")
def test_FWD_005_disposing_the_wrapped_component_releases_decorator_resources() -> None:
    inner = _make_real_inner()
    first = _OwningDecorator(inner)
    second = _OwningDecorator(first)
    released: list[str] = []
    first.register(lambda: released.append("r1"))
    second.register(lambda: released.append("r2"))

    inner.dispose()

    assert released == ["r2", "r1"]
    second.dispose()
    assert released == ["r2", "r1"]
