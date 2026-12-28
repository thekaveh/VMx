"""ReadonlyComponentVMOf[M] — readonly modeled leaf VM.

Model is provided at build time and frozen thereafter.

See spec/05-component-vm.md §Readonly variant.
"""

from __future__ import annotations

from collections.abc import Callable
from typing import TYPE_CHECKING, Generic, TypeVar

from vmx._reactive import native as _native
from vmx.components.base import _ComponentVMBase
from vmx.components.component_vm import _empty_hint, _republish_model
from vmx.components.protocols import ViewModelType
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

if TYPE_CHECKING:
    from vmx.components.builders import ReadonlyComponentVMOfBuilder

M = TypeVar("M")


class ReadonlyComponentVMOf(Generic[M], _ComponentVMBase):
    """Read-only modeled leaf viewmodel.

    The model is fixed at build time and cannot be changed.
    Use ``ReadonlyComponentVMOf.builder()`` to construct instances.

    Type identifier: ``ViewModelType.READONLY_COMPONENT``.
    """

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        model: M,
        modeled_hinter: Callable[[M], str] | None = None,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
    ) -> None:
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
            on_construct=on_construct,
            on_destruct=on_destruct,
            background=background,
        )
        self._model: M = model
        hinter = modeled_hinter if modeled_hinter is not None else _empty_hint
        self._modeled_hint: str = hinter(model)

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.READONLY_COMPONENT

    # model and modeled_hint are native nodes of registered reactive state
    # (R15.1): their reference never changes, and the explicit republish is
    # their publication point.

    @property
    def model(self) -> M:
        """The model value; read-only (no setter)."""
        if _native.active:
            _native.track(self, "model", constant=True)
        return self._model

    @property
    def modeled_hint(self) -> str:
        """Derived hint string; stable (model never changes)."""
        if _native.active:
            _native.track(self, "modeled_hint", constant=True)
        return self._modeled_hint

    def republish_model(self) -> None:
        """Republish the retained model without replacing it."""
        _republish_model(self)

    @staticmethod
    def builder() -> ReadonlyComponentVMOfBuilder[M]:
        """Return a new immutable builder for :class:`ReadonlyComponentVMOf`."""
        from vmx.components.builders import ReadonlyComponentVMOfBuilder

        return ReadonlyComponentVMOfBuilder()
