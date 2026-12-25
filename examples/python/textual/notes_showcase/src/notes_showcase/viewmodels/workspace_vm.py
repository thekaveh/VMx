"""WorkspaceVM — root of the Notes Workspace VM tree.

A component view-model that owns three members: a :class:`vmx.AggregateVM6`
of six components per scenario §6.2 (notebooks tree, notes view, note form,
status bar, notifications, and the capability actions bar), the theme seam,
and the global search. The members are registered with ``_own_member`` in
dispose order (theme, global search, aggregate) and constructed and destructed
from the root's own hooks with ``_transition_children`` (spec/02 §6.1, §7.1).

The root composes the aggregate rather than subclassing it. The C# flavor
cannot subclass its sealed ``AggregateVM6``, and the flagships keep the same
shape across languages.
"""

from __future__ import annotations

import asyncio
import dataclasses
import logging
import uuid
from collections.abc import Callable
from datetime import datetime, timedelta, timezone

from reactivex import operators as ops
from reactivex.abc import DisposableBase
from reactivex.subject import Subject
from vmx import (
    AggregateVM6,
    AsyncRelayCommand,
    AsyncResourceStatus,
    ComponentVM,
    ConstructionStatus,
    MessageHub,
    RxDispatcher,
    when_property_changed,
)
from vmx.messages.protocols import Message
from vmx.notifications import INotificationHub, Notification, NotificationHub, NotificationType
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.note_model import NoteModel
from notes_showcase.models.note_repository import INoteRepository
from notes_showcase.viewmodels.capability_actions_vm import CapabilityActionsVM
from notes_showcase.viewmodels.dialog_service import (
    NULL_DIALOG_SERVICE,
    IDialogService,
)
from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM
from notes_showcase.viewmodels.note_form_vm import NoteFormVM
from notes_showcase.viewmodels.note_vm import NoteVM
from notes_showcase.viewmodels.notebooks_root_vm import NotebooksRootVM
from notes_showcase.viewmodels.notes_view_vm import NotesViewVM, default_timer_scheduler
from notes_showcase.viewmodels.notifications_vm import NotificationsVM
from notes_showcase.viewmodels.status_bar_vm import StatusBarVM
from notes_showcase.viewmodels.theme_vm import ThemeVM

_logger = logging.getLogger(__name__)

# Builds the theme seam. The default is :class:`ThemeVM`; tests pass a subclass.
ThemeFactory = Callable[[MessageHub[Message], Dispatcher], ThemeVM]


def _default_theme(hub: MessageHub[Message], dispatcher: Dispatcher) -> ThemeVM:
    return ThemeVM.builder().name("theme").services(hub, dispatcher).build()


class WorkspaceVM(ComponentVM):
    """Root of the Notes Workspace VM tree: a component that owns its members."""

    def __init__(
        self,
        *,
        name: str,
        hint: str,
        repository: INoteRepository,
        dialog_service: IDialogService,
        notification_hub: INotificationHub,
        hub: MessageHub[Message],
        dispatcher: Dispatcher,
        notification_lifespan: timedelta | None = None,
        theme_factory: ThemeFactory | None = None,
    ) -> None:
        super().__init__(name=name, hint=hint, hub=hub, dispatcher=dispatcher)
        self._repo = repository
        self._dialog_service = dialog_service
        # Notebook-bind race bookkeeping (see _fire_bind_notes): the id of
        # the most recent bind request, and a COUNTER of binds currently
        # awaiting the repository. A counter, not an id — an id-keyed
        # marker collides when two outstanding binds target the same
        # notebook (B,A,B: the first B's cleanup erased the second B's
        # marker and resurrected the race; overlapping-bind cleanup).
        self._requested_notebook_id: str | None = None
        self._inflight_binds: int = 0
        # Strong references to the bind tasks until they finish (asyncio keeps only weak ones).
        self._notes_binds: set[asyncio.Task[None]] = set()
        self._notification_hub = notification_hub
        self._dispatcher = dispatcher
        self._focused: object | None = None
        # Re-evaluation trigger for the toolbar commands (parity with the C#
        # WorkspaceVM ``_commandTrigger``): fired on construction, focus and
        # notebook-selection changes so ``can_execute`` (e.g. *New note* on a
        # readonly notebook) is re-published to bound buttons.
        # Owned: released at dispose, after the members (spec/02 §7.1).
        self._command_trigger: Subject[None] = self._own(Subject())
        # The status publication re-fires the trigger too. The hook's ``after``
        # runs before this VM publishes Constructed, so the predicates read
        # False there; this re-fire leaves the commands in the final state.
        self._own(
            self.property_changed.pipe(ops.filter(lambda name: name == "status")).subscribe(
                on_next=lambda _: self._fire_command_trigger()
            )
        )

        # Pre-build children so the status bar and capability bar can wire
        # to live references via lazy factories.
        notebooks = (
            NotebooksRootVM.builder()
            .name("notebooks")
            .services(hub, dispatcher)
            .repository(repository)
            .notification_hub(notification_hub)
            .build()
        )
        notes_view = (
            NotesViewVM.builder()
            .name("notes")
            .services(hub, dispatcher)
            .repository(repository)
            .page_size(5)
            .dialog_service(dialog_service)
            .notification_hub(notification_hub)
            .save_note(self._save_note)
            .build()
        )
        note_form = (
            NoteFormVM.builder()
            .name("form")
            .services(hub, dispatcher)
            .repository(repository)
            .notification_hub(notification_hub)
            .build()
        )
        status_bar = (
            StatusBarVM.builder()
            .name("status")
            .services(hub, dispatcher)
            .notes_view(notes_view)
            .notebooks(notebooks)
            .note_form(note_form)
            .build()
        )
        notifications_builder = (
            NotificationsVM.builder()
            .name("notifications")
            .services(hub, dispatcher)
            .notification_hub(notification_hub)
            .scheduler(default_timer_scheduler(dispatcher))
        )
        if notification_lifespan is not None:
            notifications_builder = notifications_builder.lifespan(notification_lifespan)
        notifications = notifications_builder.build()
        capability_actions = (
            CapabilityActionsVM.builder()
            .name("capabilities")
            .services(hub, dispatcher)
            .focused_getter(lambda: self._focused)
            # Edge-case backfill (readonly notebook gating): the bar's
            # *Add Note* command is gated on the currently-bound notebook's
            # readonly flag (mirrored into notes_view by this VM on
            # selection change), and on the workspace being constructed
            # with a current notebook.
            .can_add_note(
                lambda: (
                    self.is_constructed
                    and self.notebooks_root.current is not None
                    and not self.notes_view.current_notebook_is_readonly
                )
            )
            .add_note_action(self._add_new_note_to_current)
            .build()
        )
        global_search = (
            GlobalSearchVM.builder()
            .name("global-search")
            .services(hub, dispatcher)
            .repository(repository)
            .page_size(5)
            .build()
        )

        # Members are registered in dispose order: theme, global search, then
        # the aggregate. Construct and destruct orders are set in the hooks.
        # VMX-129: the theme seam is a workspace-owned sibling of the six
        # aggregate children. Composing it as a seventh aggregate child would
        # require an AggregateVM7 in core (declined in ADR-0058); it shares the
        # workspace hub + dispatcher so its ThemeChangedMessage rides the same
        # bus, and ``views.app`` binds the Textual ``theme_adapter`` to it.
        self._theme: ThemeVM = self._own_member((theme_factory or _default_theme)(hub, dispatcher))
        self._global_search: GlobalSearchVM = self._own_member(global_search)
        self._agg: AggregateVM6[
            NotebooksRootVM,
            NotesViewVM,
            NoteFormVM,
            StatusBarVM,
            NotificationsVM,
            CapabilityActionsVM,
        ] = self._own_member(
            AggregateVM6(
                name=name,
                hint=hint,
                hub=hub,
                dispatcher=dispatcher,
                component_1=lambda: notebooks,
                component_2=lambda: notes_view,
                component_3=lambda: note_form,
                component_4=lambda: status_bar,
                component_5=lambda: notifications,
                component_6=lambda: capability_actions,
            )
        )

        # current-selection rebinding: rebind note_form whenever notes_view.current
        # changes (e.g. user clicks a different note in the list). Without
        # this the right-pane editor stays empty in the running app. Mirror
        # of the C# WorkspaceVM subscription (parity with the TS view
        # which performs the same wiring inline in NotesList.tsx).
        #
        # cleared-selection form behavior: when current transitions to None (e.g. the
        # selected note is deleted in NotesViewVM._delete_note_async, or the
        # host explicitly clears selection) the form must be unbound —
        # otherwise the right pane keeps the title/body of the deleted note
        # and approve would attempt to persist a ghost.
        #
        # foreground dispatch: marshal delivery onto the foreground
        # scheduler so bind_to / unbind (which raise PropertyChanged) always
        # fire on the UI thread. Today current is set from the Textual UI
        # thread so this is defensive, but matches the foreground-marshal
        # contract documented in the THR-001 conformance test.
        #
        # VMX-017: the typed ``when_property_changed`` hub helper replaces the
        # hand-rolled ``filter(isinstance + sender is + property_name)`` filter
        # (still filtering FIRST, then ``observe_on`` so only matching messages
        # hop to the foreground scheduler).
        def _on_notes_view_msg(_m: Message) -> None:
            # Queued work can run after dispose(); the members are gone then.
            if self.status is ConstructionStatus.DISPOSED:
                return
            current = notes_view.current
            if current is not None:
                note_form.bind_to(current.model)
                self.set_focus(current)
            else:
                note_form.unbind()
                self.set_focus(notebooks.current)

        self._current_note_subscription: DisposableBase = self._own(
            when_property_changed(notes_view.hub, notes_view, "current")
            .pipe(
                ops.observe_on(dispatcher.foreground),
            )
            .subscribe(on_next=_on_notes_view_msg)
        )

        # the tree view sets notebooks.current on
        # node selection, but nothing re-bound the notes view — the centre
        # pane stayed on the first notebook forever. Mirror the
        # construct_async wiring on every notebook-selection change.
        def _on_notebook_msg(_m: Message) -> None:
            if self.status is ConstructionStatus.DISPOSED:
                return
            nb = notebooks.current
            if nb is None:
                return
            self.set_focus(nb)
            notes_view.current_notebook_is_readonly = nb.model.is_readonly
            self._fire_command_trigger()
            self._fire_bind_notes(nb.model.id)

        self._notebook_subscription: DisposableBase = self._own(
            when_property_changed(notebooks.hub, notebooks, "current")
            .pipe(
                ops.observe_on(dispatcher.foreground),
            )
            .subscribe(on_next=_on_notebook_msg)
        )

        # refresh the saved note's list row (title /
        # star marker were construction-time snapshots and went stale after
        # every save).
        self._saved_note_subscription: DisposableBase = self._own(
            note_form.on_saved.pipe(
                ops.observe_on(dispatcher.foreground),
            ).subscribe(on_next=notes_view.refresh_note)
        )

        self._new_notebook_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(lambda: self.is_constructed)
            .task(self._add_new_notebook)
            .triggers(self._command_trigger)
            .build()
        )
        self._new_note_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(
                lambda: (
                    self.is_constructed
                    and self.notebooks_root.current is not None
                    and not self.notes_view.current_notebook_is_readonly
                )
            )
            .task(self._add_new_note_to_current)
            .triggers(self._command_trigger)
            .build()
        )
        self._export_command = self._own(
            AsyncRelayCommand.builder()
            .predicate(lambda: self.is_constructed)
            .task(self._export_internal)
            .triggers(self._command_trigger)
            .build()
        )

    # ── Public surface ─────────────────────────────────────────────────────
    @property
    def notebooks_root(self) -> NotebooksRootVM:
        assert self._agg.component_1 is not None
        return self._agg.component_1

    @property
    def notes_view(self) -> NotesViewVM:
        assert self._agg.component_2 is not None
        return self._agg.component_2

    @property
    def note_form(self) -> NoteFormVM:
        assert self._agg.component_3 is not None
        return self._agg.component_3

    @property
    def status_bar(self) -> StatusBarVM:
        assert self._agg.component_4 is not None
        return self._agg.component_4

    @property
    def notifications(self) -> NotificationsVM:
        assert self._agg.component_5 is not None
        return self._agg.component_5

    @property
    def capability_actions(self) -> CapabilityActionsVM:
        assert self._agg.component_6 is not None
        return self._agg.component_6

    @property
    def global_search(self) -> GlobalSearchVM:
        return self._global_search

    @property
    def theme(self) -> ThemeVM:
        """Theme seam (THEME-001..005). Workspace-owned, not an aggregate
        child — ``views.app`` binds the Textual ``theme_adapter`` to it so the
        scenario is exercised in the running app (VMX-129)."""
        return self._theme

    @property
    def dialog_service(self) -> IDialogService:
        """Currently-bound :class:`IDialogService` (may be late-swapped)."""
        return self._dialog_service

    @dialog_service.setter
    def dialog_service(self, value: IDialogService) -> None:
        """Late-bind the dialog service (used by the composition root once
        the host UI exists — Avalonia / Textual / React). Forwarded to the
        notes view, whose delete-confirmation path reads it (the boot-time
        NullDialogService denies every confirm).
        """
        self._dialog_service = value
        notes_view = self._agg.component_2
        if notes_view is not None:
            notes_view.dialog_service = value

    @property
    def focused_vm(self) -> object | None:
        return self._focused

    def _fire_command_trigger(self) -> None:
        # reactivex Subjects raise on post-dispose use (ADR-0009 divergence).
        if self.status is not ConstructionStatus.DISPOSED:
            self._command_trigger.on_next(None)

    def set_focus(self, focused: object | None) -> None:
        """Set the currently-focused VM and refresh the capability bar."""
        if self._focused is focused:
            return
        self._focused = focused
        self.capability_actions.recompute_actions()
        self._fire_command_trigger()

    @property
    def new_notebook_command(self) -> AsyncRelayCommand:
        return self._new_notebook_command

    @property
    def new_note_command(self) -> AsyncRelayCommand:
        return self._new_note_command

    @property
    def export_command(self) -> AsyncRelayCommand:
        return self._export_command

    # ── Lifecycle ──────────────────────────────────────────────────────────
    def _on_construct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(
                [self._agg, self._theme, self._global_search],
                construct=True,
                after=self._fire_command_trigger,
            )
        )
        super()._on_construct()

    def _on_destruct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children(
                [self._theme, self._global_search, self._agg],
                construct=False,
                after=self._fire_command_trigger,
            )
        )
        super()._on_destruct()

    async def construct_async(self) -> None:
        """Async construct: construct the tree, populate notebooks, bind notes view."""
        self.construct()
        await self.notebooks_root.populate()
        first = next(iter(self.notebooks_root.roots), None)
        if first is not None:
            # Edge-case backfill (readonly notebook gating): mirror the
            # notebook's readonly flag into notes_view so
            # CapabilityActionsVM.add_note_command observes it.
            self.notes_view.current_notebook_is_readonly = first.model.is_readonly
            # Bind BEFORE assigning current: the notebook-selection
            # subscription fires on the assignment and would otherwise queue
            # a concurrent bind whose newer load supersedes (cancels) this
            # awaited one; with the notes view already bound the queued task
            # dedupes on bound_notebook_id and exits.
            await self.notes_view.bind_to_async(first.model.id)
            await self.note_form.refresh_tag_suggestions_async()
            self.notebooks_root.current = first
            self.set_focus(first)
        self._fire_command_trigger()

    # ── Selection-observation task ─────────────────────────────────────────
    def _fire_bind_notes(self, notebook_id: str) -> None:
        async def _bind() -> None:
            if self._requested_notebook_id != notebook_id:
                return  # superseded by a newer selection before we ran
            # Skip only a notebook whose notes are bound and loaded. Until a
            # failed load clears the list, the bound notes belong to an earlier
            # selection, so reselecting the bound notebook must load it again.
            bound_and_loaded = (
                self.notes_view.bound_notebook_id == notebook_id
                and self.notes_view.notes_load_status is not AsyncResourceStatus.ERROR
            )
            if bound_and_loaded and self._inflight_binds == 0:
                # Already bound and nothing racing: construct_async awaits
                # the initial bind explicitly, so the task its own
                # current-assignment queues must not reload. The in-flight
                # check matters for A→B→A: with a bind to B mid-await,
                # "bound is still A" does NOT mean A needs no rebind — the
                # newer notes load must discard B's result (race confirmed by
                # the overlapping-bind test).
                return
            self._inflight_binds += 1
            try:
                await self.notes_view.bind_to_async(notebook_id)
            finally:
                self._inflight_binds -= 1
            # A bind that did not commit (its load failed, or a newer bind took
            # over) clears the request, so the notebook stays selectable and
            # loads again on reselect (the Swift rule).
            if (
                self.notes_view.bound_notebook_id != notebook_id
                and self._requested_notebook_id == notebook_id
            ):
                self._requested_notebook_id = None

        self._requested_notebook_id = notebook_id
        try:
            loop = asyncio.get_running_loop()
        except RuntimeError:
            asyncio.run(_bind())
        else:
            task = loop.create_task(_bind())
            self._notes_binds.add(task)
            task.add_done_callback(self._notes_bind_done)

    def _notes_bind_done(self, task: asyncio.Task[None]) -> None:
        """Release a finished selection bind, and log the failure of one that raised."""
        self._notes_binds.discard(task)
        if not task.cancelled() and task.exception() is not None:
            _logger.error("notes bind failed", exc_info=task.exception())

    async def _save_note(self, note: NoteVM) -> None:
        """Save one note for the capability action bar (ADR-0201 §2.3).

        When the editor holds *note*, this is the editor Save: the same
        validation, the same "Saved" toast, and no write for a clean or
        invalid draft. Otherwise it persists the note's stored model.
        """
        form = self.note_form
        if form.has_bound_note and form.snapshot.id == note.model.id:
            await form.approve_command.execute_async()
            return
        await self._repo.save_note(note.model)

    async def _add_new_note_to_current(self) -> None:
        nb = self.notebooks_root.current
        if nb is None:
            return
        now = datetime.now(timezone.utc)
        note = NoteModel(
            id=f"note-{uuid.uuid4().hex[:8]}",
            notebook_id=nb.model.id,
            title="Untitled",
            tags=(),
            body="",
            starred=False,
            created_at=now,
            updated_at=now,
        )
        await self._repo.save_note(note)
        await self.notes_view.bind_to_async(nb.model.id)

    async def _add_new_notebook(self) -> None:
        await self.notebooks_root.add_notebook(parent_id=None, name="New Notebook")

    async def _export_internal(self) -> None:
        path = await self._dialog_service.pick_file_to_save(
            filter=None, title="Export workspace", suggested_name="notes-export.json"
        )
        if not path:
            return
        try:
            notebooks, notes = await self._repo.load_all()
            await self._repo.export(notebooks, notes, path)
        except Exception as error:
            # Surface the failure (e.g. a missing directory) instead of
            # leaving it on the command's unobserved error channel.
            self._notification_hub.post(
                Notification(NotificationType.ERROR, f"Export failed: {error}")
            )
            return
        # The scenario's Export step confirms the written file with a toast.
        self._notification_hub.post(
            Notification(NotificationType.NOTIFICATION, f"Exported to {path}")
        )

    # ── Builder entry-point ────────────────────────────────────────────────
    @staticmethod
    def builder() -> WorkspaceVMBuilder:  # type: ignore[override]
        # Narrows ComponentVM.builder() to the showcase WorkspaceVMBuilder.
        return WorkspaceVMBuilder()


@dataclasses.dataclass(frozen=True, slots=True)
class WorkspaceVMBuilder:
    """Immutable fluent builder for :class:`WorkspaceVM`."""

    _name: str = "workspace"
    _hint: str = ""
    _repo: INoteRepository | None = None
    _dialog_service: IDialogService | None = None
    _notification_hub: INotificationHub | None = None
    _hub: MessageHub[Message] | None = None
    _dispatcher: Dispatcher | None = None
    _notification_lifespan: timedelta | None = None
    _theme_factory: ThemeFactory | None = None

    def name(self, value: str) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _hint=value)

    def repository(self, repo: INoteRepository) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _repo=repo)

    def dialog_service(self, service: IDialogService) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _dialog_service=service)

    def notification_hub(self, nh: INotificationHub) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _notification_hub=nh)

    def message_hub(self, hub: MessageHub[Message]) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _hub=hub)

    def dispatcher(self, dispatcher: Dispatcher) -> WorkspaceVMBuilder:
        return dataclasses.replace(self, _dispatcher=dispatcher)

    def notification_lifespan(self, value: timedelta) -> WorkspaceVMBuilder:
        """Shorten the toast lifespan (tests use a few milliseconds)."""
        return dataclasses.replace(self, _notification_lifespan=value)

    def theme_factory(self, factory: ThemeFactory) -> WorkspaceVMBuilder:
        """Replace the default :class:`ThemeVM` (tests use a subclass whose hooks fail)."""
        return dataclasses.replace(self, _theme_factory=factory)

    def build(self) -> WorkspaceVM:
        if self._repo is None:
            raise ValueError("repository is required")
        return WorkspaceVM(
            name=self._name,
            hint=self._hint,
            repository=self._repo,
            dialog_service=self._dialog_service or NULL_DIALOG_SERVICE,
            notification_hub=self._notification_hub or NotificationHub(),
            hub=self._hub if self._hub is not None else MessageHub[Message](),
            dispatcher=self._dispatcher
            if self._dispatcher is not None
            else RxDispatcher.immediate(),
            notification_lifespan=self._notification_lifespan,
            theme_factory=self._theme_factory,
        )
