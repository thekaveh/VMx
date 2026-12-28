"""The helpers that create a command and own it in one call (proposal R10.1, R10.9, §4.4).

The bodies of ``_relay_command``, ``_relay_command_of`` and
``_async_relay_command`` of ``ComponentVMBase``. Each one is refused inside an
evaluation frame before it builds anything (R3.3, R16.7), and otherwise runs
untracked. The command's task is no change scope: its writes settle as they
happen (R10.6).
"""

from __future__ import annotations

import weakref
from collections.abc import Awaitable, Callable, Sequence
from typing import TYPE_CHECKING, Any, ParamSpec, TypeVar

import reactivex as rx

from vmx._reactive import command_tracking as _tracked
from vmx._reactive import diagnostics
from vmx._reactive.errors import ReactiveCycleError, ReactiveWriteError
from vmx._reactive.graph import assert_writable, untracked
from vmx._reactive.registration import state_of
from vmx.commands.async_relay_command import AsyncRelayCommand
from vmx.commands.relay_command import RelayCommand, RelayCommandOf

if TYPE_CHECKING:
    from vmx.components.base import ComponentVMBase

T = TypeVar("T")
_P = ParamSpec("_P")
_CommandT = TypeVar("_CommandT", bound=RelayCommand | RelayCommandOf[Any] | AsyncRelayCommand)


def relay_command(
    vm: ComponentVMBase,
    task: Callable[[], None],
    can_execute: Callable[[], bool] | None,
    triggers: Sequence[rx.Observable[object]],
) -> RelayCommand:
    def build() -> RelayCommand:
        builder = RelayCommand.builder().task(task)
        if can_execute is not None:
            builder = builder.predicate(_reporting(vm, can_execute))
        for trigger in triggers:
            builder = builder.triggers(trigger)
        return builder.build()

    return _create(vm, "_relay_command()", build)


def relay_command_of(
    vm: ComponentVMBase,
    task: Callable[[T], None],
    can_execute: Callable[[T], bool] | None,
    triggers: Sequence[rx.Observable[object]],
) -> RelayCommandOf[T]:
    def build() -> RelayCommandOf[T]:
        builder = RelayCommandOf[T].builder().task(task)
        if can_execute is not None:
            builder = builder.predicate(_reporting(vm, can_execute))
        for trigger in triggers:
            builder = builder.triggers(trigger)
        return builder.build()

    return _create(vm, "_relay_command_of()", build)


def async_relay_command(
    vm: ComponentVMBase,
    task: Callable[[], Awaitable[None]],
    can_execute: Callable[[], bool] | None,
    triggers: Sequence[rx.Observable[object]],
    throw_on_cancel: bool,
) -> AsyncRelayCommand:
    def build() -> AsyncRelayCommand:
        builder = AsyncRelayCommand.builder().task(task).throw_on_cancel(throw_on_cancel)
        if can_execute is not None:
            builder = builder.predicate(_reporting(vm, can_execute))
        for trigger in triggers:
            builder = builder.triggers(trigger)
        return builder.build()

    return _create(vm, "_async_relay_command()", build)


def _reporting(vm: ComponentVMBase, predicate: Callable[_P, bool]) -> Callable[_P, bool]:
    """*predicate*, with a report of a write or a cycle in it (R19.6).

    The command reads the raised error as false (R10.4).
    """

    def check(*args: _P.args, **kwargs: _P.kwargs) -> bool:
        try:
            return predicate(*args, **kwargs)
        except (ReactiveWriteError, ReactiveCycleError) as error:
            diagnostics.note_predicate_error(vm, error)
            raise

    return check


def _create(vm: ComponentVMBase, what: str, build: Callable[[], _CommandT]) -> _CommandT:
    """Build the command and register it with ``_own`` on the ownership identity (R10.1).

    The identity owns the frame: its Disposed drops the queued raises (R9.2),
    and its record lists the frame for the graph release (R10.9, R17.1).
    """
    assert_writable(what)

    def create() -> _CommandT:
        command = build()
        identity = vm._ownership_identity
        if _tracked.active and not identity._reactive_disposal_started:
            frame = command._tracking.frame()
            if frame is not None:
                state = state_of(identity)
                frame.owner = state
                live = [ref for ref in state.command_frames if ref() is not None]
                state.command_frames = [*live, weakref.ref(frame)]
        identity._own(command)
        return command

    return untracked(create)
