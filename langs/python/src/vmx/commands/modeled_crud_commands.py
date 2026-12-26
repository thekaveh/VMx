"""ModeledCrudCommands — Create / UpdateCurrent / DeleteCurrent helper.

See spec/06-composite-vm.md §Modeled CRUD commands and ADR-0016.
"""

from __future__ import annotations

from collections.abc import Awaitable, Callable
from typing import Generic, TypeVar

import reactivex as rx

from vmx._disposal import _run_disposal_steps
from vmx._reactive.command_tracking import mark_library_command
from vmx.commands.confirmation_decorator_command import ConfirmationDecoratorCommand
from vmx.commands.protocols import Command
from vmx.commands.relay_command import RelayCommand

VM = TypeVar("VM")
M = TypeVar("M")


class ModeledCrudCommands(Generic[M, VM]):
    """Three CRUD commands wired against a current-VM provider.

    ``current_changed`` is an optional trigger that fires when the value of
    ``current`` changes, typically the owning composite's current-child stream.
    When supplied, it is wired as a trigger on the Update and Delete commands,
    so their ``can_execute_changed`` fires on a selection change and a bound
    control does not keep a stale enabled state (spec/06 §7, ADR-0049). Use it
    when the commands are bound to UI.
    """

    create_new_command: Command
    update_current_command: Command
    delete_current_command: Command

    def __init__(
        self,
        current: Callable[[], VM | None],
        create_new: Callable[[], None],
        update_current: Callable[[VM], None],
        delete_current: Callable[[VM], None],
        confirm_update: Callable[[], Awaitable[bool]] | None = None,
        confirm_delete: Callable[[], Awaitable[bool]] | None = None,
        current_changed: rx.Observable[object] | None = None,
    ) -> None:
        def _do_update() -> None:
            c = current()
            if c is not None:
                update_current(c)

        def _do_delete() -> None:
            c = current()
            if c is not None:
                delete_current(c)

        create = mark_library_command(RelayCommand.builder().task(create_new).build())
        update_builder = (
            RelayCommand.builder().task(_do_update).predicate(lambda: current() is not None)
        )
        delete_builder = (
            RelayCommand.builder().task(_do_delete).predicate(lambda: current() is not None)
        )
        if current_changed is not None:
            update_builder = update_builder.triggers(current_changed)
            delete_builder = delete_builder.triggers(current_changed)
        update = mark_library_command(update_builder.build())
        delete = mark_library_command(delete_builder.build())

        # Track the inner RelayCommands so dispose() can complete their
        # can_execute_changed subjects and release their current_changed
        # trigger subscriptions (parity with C# ModeledCrudCommands.Dispose).
        self._inner_relays = (create, update, delete)
        self._disposed = False

        def _bind(confirm: Callable[[], Awaitable[bool]]) -> Callable[[], Awaitable[bool]]:
            # The prompt names the item current when it opens. A selection change while
            # the prompt is open completes the command without running the action
            # (spec/06 §7, ADR-0283).
            async def bound() -> bool:
                target = current()
                approved = await confirm()
                return approved and target is not None and current() is target

            return bound

        self.create_new_command = create
        self.update_current_command = (
            ConfirmationDecoratorCommand(update, confirm=_bind(confirm_update))
            if confirm_update is not None
            else update
        )
        self.delete_current_command = (
            ConfirmationDecoratorCommand(delete, confirm=_bind(confirm_delete))
            if confirm_delete is not None
            else delete
        )

    def dispose(self) -> None:
        """Dispose the inner RelayCommands and any confirmation wrappers.

        Idempotent: subsequent calls are a no-op.

        The public update/delete commands may be ``ConfirmationDecoratorCommand``
        wrappers (when ``confirm_update`` / ``confirm_delete`` are supplied). Each
        wrapper owns an ``errors`` ``Subject`` whose contract is to complete on
        ``dispose``, so the wrappers are disposed here alongside the inner relays
        — parity with C# ``ModeledCrudCommands.Dispose``, which adds the wrappers
        to its disposables. Each distinct command is disposed exactly once (when
        no confirm hook is supplied the public command *is* the inner relay).
        """
        if self._disposed:
            return
        self._disposed = True
        # The inner relays always own disposable state. create_new_command is
        # always the inner create relay; update/delete may additionally be a
        # ConfirmationDecoratorCommand wrapper whose errors Subject must complete.
        disposables: list[RelayCommand | ConfirmationDecoratorCommand] = list(self._inner_relays)
        for command in (self.update_current_command, self.delete_current_command):
            if isinstance(command, ConfirmationDecoratorCommand):
                disposables.append(command)
        _run_disposal_steps(*(command.dispose for command in disposables))
