"""NoteVM — leaf VM for a single note.

Capabilities (plan §3.b.5, scenario §6.2):
    ``ISelectable``, ``IClosable``, ``IDeletable[NoteVM]``, ``ISavable[NoteVM]``,
    ``IReconstructable``.

The close / delete / save callbacks are host-supplied so the leaf stays
decoupled from the container. ``close_command`` invokes ``on_close`` (the host
wires it to ``NotesViewVM.current = None`` so the form clears).
"""

from __future__ import annotations

from collections.abc import Awaitable, Callable

from vmx import (
    AsyncRelayCommand,
    ComponentVMOf,
    ConstructionStatus,
    IClosable,
    IDeletable,
    IReconstructable,
    ISavable,
    ISelectable,
    MessageHubProto,
    RelayCommand,
)
from vmx.commands import ConfirmationDecoratorCommand
from vmx.commands.protocols import Command
from vmx.messages.protocols import Message
from vmx.notifications import INotificationHub, Notification, NotificationType
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.note_model import NoteModel

NoteHandler = Callable[["NoteVM"], Awaitable[None] | None]


class NoteVM(
    ComponentVMOf[NoteModel],
    ISelectable,
    IClosable,
    IReconstructable,
):
    """Leaf VM for a single note."""

    def __init__(
        self,
        *,
        name: str,
        hint: str = "",
        model: NoteModel,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        on_close: Callable[[NoteVM], None] | None = None,
        on_delete: NoteHandler | None = None,
        on_save: NoteHandler | None = None,
        confirm_delete: Callable[[NoteVM], Awaitable[bool]] | None = None,
        notification_hub: INotificationHub | None = None,
    ) -> None:
        super().__init__(
            name=name,
            hint=hint,
            initial_model=model,
            modeled_hinter=lambda m: m.title,
            on_model_changed=None,
            hub=hub,
            dispatcher=dispatcher,
        )
        self._on_close = on_close
        self._on_delete = on_delete
        self._on_save = on_save
        self._confirm_delete = confirm_delete
        self._notification_hub = notification_hub

        self._close_command = self._own(
            RelayCommand.builder().predicate(self.can_close).task(self.close).build()
        )
        self._save_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(lambda: self.can_save(self))
            .task(lambda: self._perform_save(self))
            .build()
        )
        # Spec §5.2.8 / §6.2: when a confirm-delete delegate is wired, wrap
        # the delete in a ConfirmationDecoratorCommand. The inner command
        # invokes `_perform_delete`, which posts a "Note deleted" notification
        # (if a hub is wired) and calls the host delete callback.
        self._inner_delete_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(lambda: self.can_delete(self))
            .task(lambda: self._perform_delete(self))
            .build()
        )
        # The wrapper is registered only when it wraps the inner command, so the inner
        # command is registered once and released once (ADR-0134).
        self._delete_command: Command = (
            self._own(
                ConfirmationDecoratorCommand(
                    self._inner_delete_command,
                    lambda: confirm_delete(self),
                )
            )
            if confirm_delete is not None
            else self._inner_delete_command
        )

    # ── Convenience accessors / proxies ────────────────────────────────────
    @property
    def hub(self) -> MessageHubProto[Message]:
        return self._hub

    @property
    def note_id(self) -> str:
        return self.model.id

    @property
    def title(self) -> str:
        return self.model.title

    @property
    def body(self) -> str:
        return self.model.body

    @property
    def starred(self) -> bool:
        return self.model.starred

    @property
    def tags(self) -> tuple[str, ...]:
        return self.model.tags

    # ── IClosable / ISavable / IDeletable ──────────────────────────────────
    def can_close(self) -> bool:
        return self._status == ConstructionStatus.CONSTRUCTED

    def close(self) -> None:
        if self._on_close is not None:
            self._on_close(self)

    def can_delete(self, item: NoteVM) -> bool:
        return item is self and self._status == ConstructionStatus.CONSTRUCTED

    def delete(self, item: NoteVM) -> None:
        if not self.can_delete(item):
            return
        self._inner_delete_command.execute()

    async def _perform_delete(self, item: NoteVM) -> None:
        """Inner delete: invokes the host callback and posts the notification.

        Called by the (decorated) DeleteCommand pipeline after the confirm
        gate has succeeded. Keeps the raw :meth:`delete` capability method
        notification-free so capability dispatch stays observable-pure.
        """
        if not self.can_delete(item):
            return
        if self._on_delete is not None:
            pending = self._on_delete(item)
            if pending is not None:
                await pending
        if self._notification_hub is not None:
            self._notification_hub.post(
                Notification(
                    NotificationType.NOTIFICATION,
                    f"Note deleted: “{item.title}”",
                )
            )

    def can_save(self, item: NoteVM) -> bool:
        return item is self and self._status == ConstructionStatus.CONSTRUCTED

    def save(self, item: NoteVM) -> None:
        if not self.can_save(item):
            return
        self._save_command.execute()

    async def _perform_save(self, item: NoteVM) -> None:
        if not self.can_save(item):
            return
        if self._on_save is not None:
            pending = self._on_save(item)
            if pending is not None:
                await pending

    # ── Command surface ────────────────────────────────────────────────────
    @property
    def close_command(self) -> RelayCommand:
        return self._close_command

    @property
    def save_command(self) -> AsyncRelayCommand:
        return self._save_command

    @property
    def delete_command(self) -> Command:
        """Delete command. ``ConfirmationDecoratorCommand`` when ``confirm_delete``
        was wired on the builder; raw :class:`AsyncRelayCommand` otherwise.

        The inner delete is asynchronous, so awaiting the wrapper's
        ``execute_async`` completes once the delete itself has finished
        (spec §8.3.2, ADR-0145).
        """
        return self._delete_command

    # ── Model setter override — emit title / starred PCMs ──────────────────
    def _set_model(self, value: NoteModel) -> None:
        old_title = self._model.title
        old_starred = self._model.starred
        super()._set_model(value)
        if old_title != value.title:
            self._notify_property_changed("title")
        if old_starred != value.starred:
            self._notify_property_changed("starred")


# Generic capability ABCs (IDeletable[T], ISavable[T]) cannot be subclassed
# alongside ComponentVMOf[M] without an MRO conflict (multiple Generic bases).
# Register them on NoteVM instead — isinstance checks still pass, which is
# what spec §14.4 capability dispatch relies on (mirrors the C# capability
# discovery via interface checks).
IDeletable.register(NoteVM)
ISavable.register(NoteVM)
