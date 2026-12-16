"""ForwardingComponentVM — forwarding decorator for ComponentVMOfProto[M].

Every public member delegates to ``_wrapped`` by default. Subclasses
override individual members to customise behaviour.

See spec/09-forwarding.md §1 and the FWD IDs in spec/12-conformance.md.
"""

from __future__ import annotations

from typing import Generic, TypeVar, cast

from vmx.components.base import _ComponentVMBase
from vmx.components.protocols import ComponentVMOfProto
from vmx.forwarding._membership import _ForwardingMembership

M = TypeVar("M")


class ForwardingComponentVM(_ForwardingMembership, Generic[M]):
    """Forwarding decorator for :class:`~vmx.components.protocols.ComponentVMOfProto`.

    Every member delegates to the wrapped instance by default. Subclasses
    override individual members to customise behaviour.

    This is not abstract: the class is usable as-is; subclassing
    is expected rather than enforced. See spec/09-forwarding.md.

    Usage::

        class LoggingVM(ForwardingComponentVM[MyModel]):
            def __init__(self, inner: ComponentVMOfProto[MyModel]) -> None:
                super().__init__(inner)

            @property
            def hint(self) -> str:
                return super().hint
    """

    def __init__(self, wrapped: ComponentVMOfProto[M]) -> None:
        if wrapped is None:
            raise ValueError("wrapped must not be None")
        self._wrapped: ComponentVMOfProto[M] = wrapped
        self._init_membership()

    # ── Model ─────────────────────────────────────────────────────────────────

    @property
    def model(self) -> M:
        return self._wrapped.model

    @model.setter
    def model(self, value: M) -> None:
        self._wrapped.model = value

    @property
    def modeled_hint(self) -> str:
        return self._wrapped.modeled_hint

    def republish_model(self) -> None:
        self._wrapped.republish_model()

    # ── Container membership (shared with ForwardingCompositeVM) ──────────────

    @property
    def _wrapped_component(self) -> _ComponentVMBase:
        return cast(_ComponentVMBase, self._wrapped)
