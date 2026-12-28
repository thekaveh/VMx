"""Fluent command composition helpers for VMx.

Module-level functions that are ergonomic shortcuts over the explicit
decorator constructors. They add no new behaviour.

See spec/04-commands.md §9 and ADR-0027.
"""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from typing import TypeVar

from vmx._reactive.command_tracking import mark_library_command
from vmx.commands.composite_command import CompositeCommand
from vmx.commands.confirmation_decorator_command import ConfirmationDecoratorCommand
from vmx.commands.decorator_command import DecoratorCommand
from vmx.commands.protocols import Command, ParameterizedCommand
from vmx.commands.relay_command import RelayCommand
from vmx.dialogs.dialog_service import DialogService

T = TypeVar("T")


def confirm(
    command: Command,
    confirm_callback: Callable[[], Awaitable[bool]],
) -> ConfirmationDecoratorCommand:
    """Return a :class:`ConfirmationDecoratorCommand` wrapping *command*.

    Equivalent to ``ConfirmationDecoratorCommand(command, confirm_callback)``.

    Args:
        command: The inner command to gate.
        confirm_callback: An async callable (``async def () -> bool``) that
            returns ``True`` when the user accepts.
    """
    return ConfirmationDecoratorCommand(command, confirm_callback)


def confirm_with_dialog_service(
    command: Command,
    dialog_service: DialogService,
    prompt: str,
) -> ConfirmationDecoratorCommand:
    """Return a :class:`ConfirmationDecoratorCommand` that gates *command* via
    :meth:`DialogService.confirm`.

    Equivalent to ``confirm(command, lambda: dialog_service.confirm(prompt))``.

    Args:
        command: The inner command to gate.
        dialog_service: The host-side dialog service (ADR-0029).
        prompt: The confirmation message shown to the user.
    """

    async def _confirm_callback() -> bool:
        return await dialog_service.confirm(prompt)

    return confirm(command, _confirm_callback)


def precede_with(command: Command, other: Command) -> CompositeCommand:
    """Return a :class:`CompositeCommand` where *other* executes before *command*.

    Equivalent to ``CompositeCommand(other, command)``.

    Args:
        command: The receiver (executes second).
        other: The command that executes first.
    """
    return CompositeCommand(other, command)


def succeed_with(command: Command, other: Command) -> CompositeCommand:
    """Return a :class:`CompositeCommand` where *other* executes after *command*.

    Equivalent to ``CompositeCommand(command, other)``.

    Args:
        command: The receiver (executes first).
        other: The command that executes second.
    """
    return CompositeCommand(command, other)


def wrap_with(
    command: Command,
    predicate: Callable[[], bool] | None = None,
    pre: Callable[[], None] | None = None,
    post: Callable[[], None] | None = None,
) -> DecoratorCommand:
    """Return a :class:`DecoratorCommand` wrapping *command*.

    Equivalent to
    ``DecoratorCommand(command, pre_execute=pre, post_execute=post,
    extra_predicate=predicate)``.

    All arguments are optional; passing none yields a semantically transparent
    decorator.

    Args:
        command: The inner command to wrap.
        predicate: Optional extra can-execute gate (no-arg, returns bool).
        pre: Optional action invoked before *command* executes.
        post: Optional action invoked after *command* executes (always, even
            on error).
    """
    return DecoratorCommand(
        command,
        pre_execute=pre,
        post_execute=post,
        extra_predicate=predicate,
    )


def with_parameter(
    command: ParameterizedCommand[T],
    parameter: Callable[[], T],
) -> RelayCommand:
    """Return a :class:`RelayCommand` that runs *command* with the value *parameter* returns.

    The predicate is ``command.can_execute(parameter())``, the task is
    ``command.execute(parameter())`` and the trigger is ``command.can_execute_changed``.
    *parameter* is read at each ``can_execute`` and ``execute``. A change of its value
    raises no notification by itself: raise ``can_execute_changed`` on *command* to make
    observers read it again. Disposing the result does not dispose *command* (spec/04 §9.5).

    Args:
        command: The parameterized command to run.
        parameter: A no-arg callable that returns the parameter value at call time.
    """
    # Its trigger forwards the raises of *command*, so a tracked predicate would raise twice
    # for one change (R10.10).
    return mark_library_command(
        RelayCommand.builder()
        .predicate(lambda: command.can_execute(parameter()))
        .task(lambda: command.execute(parameter()))
        .triggers(command.can_execute_changed)
        .build()
    )
