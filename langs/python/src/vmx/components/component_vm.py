"""ComponentVM (non-modeled) and ComponentVMOf[M] (modeled with settable model).

See spec/05-component-vm.md §Variants.
"""

from __future__ import annotations

import operator
from collections.abc import Callable
from functools import partial
from typing import TYPE_CHECKING, Generic, TypeVar, overload

from typing_extensions import deprecated

from vmx._reactive import native as _native
from vmx._renamed_keywords import UNSET, _Unset, resolve_required
from vmx.components.base import _ComponentVMBase, _notify_committed
from vmx.components.protocols import ViewModelType
from vmx.messages.protocols import Message
from vmx.services.dispatcher import Dispatcher
from vmx.services.message_hub import MessageHubProto

if TYPE_CHECKING:
    from vmx.components.builders import ComponentVMBuilder, ComponentVMOfBuilder

M = TypeVar("M")


def _empty_hint(_model: object) -> str:
    """Default modeled hinter: an empty hint, as the builders default (spec/10 §4)."""
    return ""


def _republish_model(vm: _ComponentVMBase) -> None:
    """The explicit republish of the model (spec/05 §3.3).

    While native tracking is on, it is one library mutation that commits
    ``model`` and ``modeled_hint`` before the helper delivers (R5.7, R15.2).
    """
    if not _native.active:
        vm._notify_property_changed("model")
        return

    def republish() -> None:
        _native.commit(vm, "model", "modeled_hint")
        _notify_committed(vm, "model")

    _native.run("republish_model()", republish)


# ---------------------------------------------------------------------------
# ComponentVM — non-modeled leaf VM
# ---------------------------------------------------------------------------


class ComponentVM(_ComponentVMBase):
    """Non-modeled leaf viewmodel.

    No model field. Use ``ComponentVM.builder()`` to construct instances.

    Type identifier: ``ViewModelType.COMPONENT``.
    """

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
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

    @property
    def type(self) -> ViewModelType:
        return ViewModelType.COMPONENT

    @staticmethod
    def builder() -> ComponentVMBuilder:
        """Return a new immutable builder for :class:`ComponentVM`."""
        from vmx.components.builders import ComponentVMBuilder

        return ComponentVMBuilder()

    @classmethod
    def create(
        cls,
        *,
        name: str | None = None,
        hub: MessageHubProto[Message] | None = None,
        dispatcher: Dispatcher | None = None,
        hint: str = "",
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
    ) -> ComponentVM:
        """Construct a :class:`ComponentVM` from keyword options in one call.

        An additive alternative to :meth:`builder` (ADR-0055; spec/10-builders.md §7).
        Delegates to :class:`ComponentVMBuilder`, so required-field validation
        (``BuilderValidationError`` on a missing ``name``/``hub``/``dispatcher``)
        and the resulting VM are identical to the fluent path.
        """
        from vmx.components.builders import ComponentVMBuilder

        builder = ComponentVMBuilder().hint(hint).background(background)
        if name is not None:
            builder = builder.name(name)
        if hub is not None:
            builder = builder._option_hub(hub)
        if dispatcher is not None:
            builder = builder._option_dispatcher(dispatcher)
        if on_construct is not None:
            builder = builder.on_construct(on_construct)
        if on_destruct is not None:
            builder = builder.on_destruct(on_destruct)
        return builder.build()


# ---------------------------------------------------------------------------
# ComponentVMOf[M] — modeled leaf VM (settable model)
# ---------------------------------------------------------------------------


class ComponentVMOf(Generic[M], _ComponentVMBase):
    """Modeled leaf viewmodel with settable model.

    Use ``ComponentVMOf.builder()`` to construct instances.

    Type identifier: ``ViewModelType.COMPONENT``.
    """

    @overload
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        model: M,
        modeled_hinter: Callable[[M], str] | None = None,
        on_model_changed: Callable[[M], None] | None = None,
        model_equals: Callable[[M, M], bool] | None = None,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
        vm_type: ViewModelType = ViewModelType.COMPONENT,
    ) -> None: ...

    @overload
    @deprecated("initial_model is deprecated; use model (#1593).")
    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        initial_model: M,
        modeled_hinter: Callable[[M], str] | None = None,
        on_model_changed: Callable[[M], None] | None = None,
        model_equals: Callable[[M, M], bool] | None = None,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
        vm_type: ViewModelType = ViewModelType.COMPONENT,
    ) -> None: ...

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        model: M | _Unset = UNSET,
        initial_model: M | _Unset = UNSET,
        modeled_hinter: Callable[[M], str] | None = None,
        on_model_changed: Callable[[M], None] | None = None,
        model_equals: Callable[[M, M], bool] | None = None,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
        vm_type: ViewModelType = ViewModelType.COMPONENT,
    ) -> None:
        resolved = resolve_required("ComponentVMOf", "model", model, "initial_model", initial_model)
        super().__init__(
            name=name,
            hint=hint,
            hub=hub,
            dispatcher=dispatcher,
            on_construct=on_construct,
            on_destruct=on_destruct,
            background=background,
        )
        self._model: M = resolved
        self._modeled_hinter: Callable[[M], str] = (
            modeled_hinter if modeled_hinter is not None else _empty_hint
        )
        self._on_model_changed_cb: Callable[[M], None] | None = on_model_changed
        self._model_equals: Callable[[M, M], bool] = (
            model_equals if model_equals is not None else operator.eq
        )
        self._modeled_hint: str = self._modeled_hinter(resolved)
        # The hint last published as modeled_hint: a nested assignment that keeps the
        # committed hint publishes it once (ADR-0396).
        self._published_hint: str = self._modeled_hint
        # Counts accepted assignments; a nested assignment makes an outer one stale (CVM-013).
        self._model_generation: int = 0
        self._vm_type: ViewModelType = vm_type

    @property
    def type(self) -> ViewModelType:
        return self._vm_type

    # model and modeled_hint are native nodes of registered reactive state (R15.1).

    @property
    def model(self) -> M:
        """The current model value."""
        if _native.active:
            _native.track(self, "model")
        return self._model

    @model.setter
    def model(self, value: M) -> None:
        """Set the model, emitting PropertyChangedMessage only on actual change."""
        # R5.7, R15.2: a library mutation while native tracking is on.
        if _native.active:
            _native.run("model assignment", partial(self._set_model, value))
            return
        self._set_model(value)

    @property
    def modeled_hint(self) -> str:
        """Derived hint computed from the current model via modeled_hinter."""
        if _native.active:
            _native.track(self, "modeled_hint")
        return self._modeled_hint

    def republish_model(self) -> None:
        """Republish the retained model without running assignment work."""
        _republish_model(self)

    def _set_model(self, value: M) -> None:
        """Apply terminal- and equality-guarded update per spec/05-component-vm.md."""
        if self._is_disposed():
            return
        # An equal candidate is silent: no commit, hint, notification or callback (CVM-017).
        if self._model_equals(self._model, value):
            return

        # Prepare the hint first: a hinter failure propagates and changes nothing.
        # Then commit Model and modeled_hint together, so every observer sees a
        # consistent pair (spec/05 §3, CVM-013).
        new_hint = self._modeled_hinter(value)
        self._model_generation += 1
        generation = self._model_generation
        # R15.2: both native nodes commit at their joint assignment (ADR-0282), before
        # the model send; the helper calls below commit nothing more.
        if _native.active:
            _native.commit(
                self, "model", *(("modeled_hint",) if new_hint != self._modeled_hint else ())
            )
        self._model = value
        self._modeled_hint = new_hint

        # A local-handler failure is held until the remaining steps have run, then the
        # first failure is raised (the call-fed route, spec/03 §3.6).
        first_error: BaseException | None = None

        def hold(step: Callable[[], None]) -> None:
            nonlocal first_error
            try:
                step()
            except BaseException as error:
                if first_error is None:
                    first_error = error

        hold(lambda: _notify_committed(self, "model"))
        # A nested assignment already published the newer hint and callback, so this
        # outer call stops here (CVM-013).
        if generation == self._model_generation:
            if self._modeled_hint != self._published_hint:
                self._published_hint = self._modeled_hint
                hold(lambda: _notify_committed(self, "modeled_hint"))
            if self._on_model_changed_cb is not None:
                callback = self._on_model_changed_cb
                hold(lambda: callback(value))
        if first_error is not None:
            raise first_error

    @staticmethod
    def builder() -> ComponentVMOfBuilder[M]:
        """Return a new immutable builder for :class:`ComponentVMOf`."""
        from vmx.components.builders import ComponentVMOfBuilder

        return ComponentVMOfBuilder()

    @classmethod
    def create(
        cls,
        *,
        name: str | None = None,
        model: M,
        hub: MessageHubProto[Message] | None = None,
        dispatcher: Dispatcher | None = None,
        hint: str = "",
        modeled_hinter: Callable[[M], str] | None = None,
        on_model_changed: Callable[[M], None] | None = None,
        model_equals: Callable[[M, M], bool] | None = None,
        on_construct: Callable[[], None] | None = None,
        on_destruct: Callable[[], None] | None = None,
        background: bool = False,
        vm_type: ViewModelType = ViewModelType.COMPONENT,
    ) -> ComponentVMOf[M]:
        """Construct a :class:`ComponentVMOf` from keyword options in one call.

        An additive alternative to :meth:`builder` (ADR-0055; spec/10-builders.md §7).
        Delegates to :class:`ComponentVMOfBuilder`, so required-field validation
        (``BuilderValidationError`` on a missing ``name``/``hub``/``dispatcher``)
        and the resulting VM are identical to the fluent path. ``model`` is a
        required keyword.
        """
        from vmx.components.builders import ComponentVMOfBuilder

        builder: ComponentVMOfBuilder[M] = ComponentVMOfBuilder()
        builder = builder.model(model).hint(hint).background(background).vm_type(vm_type)
        if name is not None:
            builder = builder.name(name)
        if hub is not None:
            builder = builder._option_hub(hub)
        if dispatcher is not None:
            builder = builder._option_dispatcher(dispatcher)
        if modeled_hinter is not None:
            builder = builder.modeled_hinter(modeled_hinter)
        if on_model_changed is not None:
            builder = builder.on_model_changed(on_model_changed)
        if model_equals is not None:
            builder = builder.model_equals(model_equals)
        if on_construct is not None:
            builder = builder.on_construct(on_construct)
        if on_destruct is not None:
            builder = builder.on_destruct(on_destruct)
        return builder.build()
