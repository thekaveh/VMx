"""Tests for WorkspaceVM."""

from __future__ import annotations

import asyncio
import dataclasses
import gc
from collections.abc import Callable

import pytest
from reactivex.scheduler import ImmediateScheduler
from vmx import AsyncRelayCommand, AsyncResourceStatus, ConstructionStatus, MessageHub, RxDispatcher
from vmx.messages.protocols import Message
from vmx.notifications import Notification, NotificationHub, NotificationType
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.in_memory_repository import InMemoryNoteRepository
from notes_showcase.models.note_model import NoteModel
from notes_showcase.models.seed import build_seed
from notes_showcase.models.theme_model import DARK_PRESET
from notes_showcase.viewmodels.dialog_service import IDialogService
from notes_showcase.viewmodels.theme_vm import ThemeVM
from notes_showcase.viewmodels.workspace_vm import ThemeFactory, WorkspaceVM


def _build(
    *, with_notification_hub: bool = True, theme_factory: ThemeFactory | None = None
) -> WorkspaceVM:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
        add_notebook_delay=0.0,
        export_delay=0.0,
    )
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    builder = (
        WorkspaceVM.builder()
        .name("workspace")
        .repository(repo)
        .message_hub(hub)
        .dispatcher(dispatcher)
    )
    if with_notification_hub:
        builder = builder.notification_hub(NotificationHub())
    if theme_factory is not None:
        builder = builder.theme_factory(theme_factory)
    return builder.build()


async def test_construct_async_populates_notebooks_and_binds_first() -> None:
    ws = _build()
    await ws.construct_async()
    assert ws.is_constructed
    # 5 root notebooks were seeded; one is nested → 4 roots.
    assert len(ws.notebooks_root.roots) == 4
    assert ws.notebooks_root.current is not None
    first = ws.notebooks_root.current
    assert ws.notes_view.bound_notebook_id == first.model.id


async def _until(condition: Callable[[], bool]) -> None:
    """Yield to the loop until *condition* holds."""
    for _ in range(100):
        if condition():
            return
        await asyncio.sleep(0)
    raise AssertionError("condition was not reached")


async def test_failed_selection_bind_is_observed_and_retryable() -> None:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        failure_mode=None,
    )
    ws = WorkspaceVM.builder().repository(repo).build()
    await ws.construct_async()
    personal = next(
        notebook for notebook in ws.notebooks_root.roots if notebook.model.id == "nb-personal"
    )
    loop = asyncio.get_running_loop()
    unhandled: list[dict[str, object]] = []
    previous_handler = loop.get_exception_handler()
    loop.set_exception_handler(lambda _loop, context: unhandled.append(context))
    try:
        repo.fail_next(RuntimeError("transient load failure"))
        ws.notebooks_root.current = personal
        await _until(lambda: ws.notes_view.notes_load_status is AsyncResourceStatus.LOADING)
        await _until(lambda: ws.notes_view.notes_load_status is AsyncResourceStatus.ERROR)

        assert unhandled == []
        assert ws.notes_view.notes_status_text == "Could not load notes."

        work = next(
            notebook for notebook in ws.notebooks_root.roots if notebook.model.id == "nb-work"
        )
        ws.notebooks_root.current = work
        await _until(lambda: ws.notes_view.bound_notebook_id == "nb-work")
        ws.notebooks_root.current = personal
        await _until(lambda: ws.notes_view.bound_notebook_id == "nb-personal")
        assert ws.notes_view.notes_load_status is AsyncResourceStatus.READY
    finally:
        loop.set_exception_handler(previous_handler)
        ws.dispose()


async def test_reselecting_the_previous_notebook_after_a_failed_load_reloads_it() -> None:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        failure_mode=None,
    )
    ws = WorkspaceVM.builder().repository(repo).build()
    await ws.construct_async()
    notebooks = {notebook.model.id: notebook for notebook in ws.notebooks_root.roots}
    try:
        ws.notebooks_root.current = notebooks["nb-personal"]
        await _until(
            lambda: (
                ws.notes_view.bound_notebook_id == "nb-personal"
                and ws.notes_view.notes_load_status is AsyncResourceStatus.READY
            )
        )

        repo.fail_next(RuntimeError("transient load failure"))
        ws.notebooks_root.current = notebooks["nb-work"]
        await _until(lambda: ws.notes_view.notes_load_status is AsyncResourceStatus.ERROR)
        await _until(lambda: ws.notes_view.bound_notebook_id is None)

        # Reselecting the notebook that was bound before the failure loads it
        # again. That clears the error.
        ws.notebooks_root.current = notebooks["nb-personal"]
        await _until(lambda: ws.notes_view.notes_load_status is AsyncResourceStatus.READY)
        assert ws.notes_view.notes_status_text == ""
        assert ws.notes_view.inner.count == 2
    finally:
        ws.dispose()


class _BrokenNotesRepository(InMemoryNoteRepository):
    """Returns a list with no note model for one notebook, so its populate raises."""

    def __init__(self) -> None:
        super().__init__(build_seed(), load_all_delay=0.0, load_notes_delay=0.0)

    async def load_notes(self, notebook_id: str) -> list[NoteModel]:
        if notebook_id == "nb-personal":
            return [None]  # type: ignore[list-item]
        return await super().load_notes(notebook_id)


async def test_a_selection_bind_that_raises_is_logged(caplog: pytest.LogCaptureFixture) -> None:
    ws = WorkspaceVM.builder().repository(_BrokenNotesRepository()).build()
    await ws.construct_async()
    loop = asyncio.get_running_loop()
    unhandled: list[dict[str, object]] = []
    previous_handler = loop.get_exception_handler()
    loop.set_exception_handler(lambda _loop, context: unhandled.append(context))
    try:
        ws.notebooks_root.current = next(
            notebook for notebook in ws.notebooks_root.roots if notebook.model.id == "nb-personal"
        )
        await _until(lambda: "notes bind failed" in caplog.messages)
        # A task that is collected with an unread exception reports it to the loop.
        gc.collect()

        assert [record.exc_info is not None for record in caplog.records] == [True]
        assert unhandled == []
    finally:
        loop.set_exception_handler(previous_handler)
        ws.dispose()


async def test_construct_synchronous_does_not_populate() -> None:
    ws = _build()
    ws.construct()
    assert ws.is_constructed
    # populate() not called in sync construct → 0 notebooks.
    assert ws.notebooks_root.all.count == 0


def test_capability_components_are_exposed_after_construct() -> None:
    ws = _build()
    ws.construct()
    assert ws.notebooks_root is not None
    assert ws.notes_view is not None
    assert ws.note_form is not None
    assert ws.status_bar is not None
    assert ws.notifications is not None
    assert ws.capability_actions is not None


async def test_new_notebook_command_predicate_requires_constructed_status() -> None:
    ws = _build()
    assert ws.new_notebook_command.can_execute() is False
    ws.construct()
    assert ws.new_notebook_command.can_execute() is True


async def test_new_note_command_predicate_requires_current_notebook() -> None:
    ws = _build()
    await ws.construct_async()
    # current notebook is set after construct_async → command enabled.
    assert ws.new_note_command.can_execute() is True


def test_set_focus_updates_focused_vm_and_triggers_recompute() -> None:
    ws = _build()
    ws.construct()
    nb_label_set = {a.label for a in ws.capability_actions.actions.value}
    assert nb_label_set == set()  # no focus initially
    # Now focus on the notebooks_root itself (INewCreatable).
    ws.set_focus(ws.notebooks_root)
    labels = {a.label for a in ws.capability_actions.actions.value}
    assert "New" in labels


async def test_selecting_note_updates_capability_focus() -> None:
    ws = _build()
    await ws.construct_async()
    note = ws.notes_view.inner[0]

    ws.notes_view.current = note

    labels = {a.label for a in ws.capability_actions.actions.value}
    assert {"Close", "Save"}.issubset(labels)
    assert "Expand" not in labels

    ws.notes_view.current = None
    fallback = {a.label for a in ws.capability_actions.actions.value}
    assert "Expand" in fallback
    assert "Save" not in fallback


async def test_dispose_propagates_through_aggregate() -> None:
    ws = _build()
    await ws.construct_async()
    ws.dispose()
    assert ws.status == ConstructionStatus.DISPOSED


def test_root_status_follows_construct_destruct_and_dispose() -> None:
    ws = _build()
    assert ws.status == ConstructionStatus.DESTRUCTED
    ws.construct()
    assert ws.status == ConstructionStatus.CONSTRUCTED
    ws.destruct()
    assert ws.status == ConstructionStatus.DESTRUCTED
    ws.dispose()
    assert ws.status == ConstructionStatus.DISPOSED


def test_failed_theme_construct_rolls_the_root_back_to_destructed() -> None:
    class _FailingThemeVM(ThemeVM):
        def _on_construct(self) -> None:
            raise RuntimeError("theme failed to construct")

    def _failing_theme(hub: MessageHub[Message], dispatcher: Dispatcher) -> ThemeVM:
        return _FailingThemeVM(
            name="theme", hint="", initial=DARK_PRESET, hub=hub, dispatcher=dispatcher
        )

    ws = _build(theme_factory=_failing_theme)
    with pytest.raises(RuntimeError, match="theme failed to construct"):
        ws.construct()
    # Only the root's status is asserted: spec/02 §6.1 does not undo the
    # aggregate, which constructed before the theme failed.
    assert ws.status == ConstructionStatus.DESTRUCTED
    ws.dispose()


def test_builder_requires_repository() -> None:
    with pytest.raises(ValueError, match="repository"):
        WorkspaceVM.builder().build()


# ── toolbar-command coverage: toolbar-command body coverage ──────────────────────


class _StubDialogService(IDialogService):
    """Test stub that returns a pre-canned save path and dismisses confirms."""

    def __init__(self, save_path: str | None) -> None:
        self._save_path = save_path
        self.save_calls = 0
        self.confirm_calls = 0
        self.notify_calls = 0

    async def pick_file_to_open(self, filter=None, title=None) -> str | None:
        return None

    async def pick_file_to_save(self, filter=None, title=None, suggested_name=None) -> str | None:
        self.save_calls += 1
        return self._save_path

    async def confirm(self, message: str, title=None) -> bool:
        self.confirm_calls += 1
        return True

    async def notify(self, message, title=None, severity=None) -> None:
        self.notify_calls += 1


async def test_new_notebook_command_adds_notebook_and_fires_notification() -> None:
    """``new_notebook_command.execute()`` persists a new notebook and posts the
    "Notebook added" notification.
    """
    notification_hub = NotificationHub()
    observed: list[Notification] = []
    notification_hub.pending.subscribe(
        on_next=lambda snapshot: [observed.append(n) for n in snapshot if n not in observed]
    )
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(
            InMemoryNoteRepository(
                build_seed(),
                load_all_delay=0.0,
                add_notebook_delay=0.02,
            )
        )
        .notification_hub(notification_hub)
        .build()
    )
    await ws.construct_async()
    before = ws.notebooks_root.all.count

    await ws.new_notebook_command.execute_async()

    assert ws.notebooks_root.all.count == before + 1
    assert any("Notebook added" in n.message for n in observed)


async def test_new_note_command_adds_note_to_current_notebook() -> None:
    """``new_note_command.execute()`` saves a new note into the current notebook
    via the repo and re-binds the notes view.
    """
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
    )
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()
    nb_id = ws.notebooks_root.current.model.id  # type: ignore[union-attr]
    before = len(await repo.load_notes(nb_id))

    await ws.new_note_command.execute_async()

    after = len(await repo.load_notes(nb_id))
    assert after == before + 1


class _CountingRepo(InMemoryNoteRepository):
    """Wraps InMemoryNoteRepository with export-call counters for assertions."""

    def __init__(self, *args, **kwargs) -> None:  # type: ignore[no-untyped-def]
        super().__init__(*args, **kwargs)
        self.export_count = 0
        self.last_export_path: str | None = None

    async def export(self, notebooks, notes, path):  # type: ignore[override]
        self.export_count += 1
        self.last_export_path = path
        await super().export(notebooks, notes, path)


async def test_export_command_uses_dialog_service_and_writes_via_repo(tmp_path) -> None:
    """``export_command.execute()`` calls ``dialog_service.pick_file_to_save``
    and then ``repo.export`` when the dialog returns a path.
    """
    out_path = str(tmp_path / "notes-export.json")
    repo = _CountingRepo(
        build_seed(),
        load_all_delay=0.0,
        export_delay=0.0,
    )
    dialog = _StubDialogService(save_path=out_path)
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(dialog)
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()

    await ws.export_command.execute_async()

    assert dialog.save_calls == 1
    assert repo.export_count == 1
    assert repo.last_export_path == out_path


def _observe_notifications(
    notification_hub: NotificationHub,
    on_post: Callable[[Notification], object] | None = None,
) -> list[Notification]:
    """Records each notification once, when it first appears in ``pending``.
    ``on_post`` runs for each new notification, so a test can check the
    state at that moment."""
    observed: list[Notification] = []

    def _record(snapshot: tuple[Notification, ...]) -> None:
        for notification in snapshot:
            if notification not in observed:
                observed.append(notification)
                if on_post is not None:
                    on_post(notification)

    notification_hub.pending.subscribe(on_next=_record)
    return observed


async def test_export_command_posts_a_notification_after_the_export(tmp_path) -> None:
    """A successful export posts one NOTIFICATION after the repository wrote
    the file (#1329)."""
    out_path = str(tmp_path / "notes-export.json")
    repo = _CountingRepo(build_seed(), load_all_delay=0.0, export_delay=0.0)
    notification_hub = NotificationHub()
    exports_at_post: list[int] = []
    observed = _observe_notifications(
        notification_hub, lambda _n: exports_at_post.append(repo.export_count)
    )
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(_StubDialogService(save_path=out_path))
        .notification_hub(notification_hub)
        .build()
    )
    await ws.construct_async()

    await ws.export_command.execute_async()

    assert [n.type for n in observed] == [NotificationType.NOTIFICATION]
    assert observed[0].message == f"Exported to {out_path}"
    assert exports_at_post == [1]


async def test_export_command_cancelled_posts_no_notification() -> None:
    """A cancelled dialog runs no export and posts nothing (#1329)."""
    repo = _CountingRepo(build_seed(), load_all_delay=0.0, export_delay=0.0)
    notification_hub = NotificationHub()
    observed = _observe_notifications(notification_hub)
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(_StubDialogService(save_path=None))
        .notification_hub(notification_hub)
        .build()
    )
    await ws.construct_async()

    await ws.export_command.execute_async()

    assert repo.export_count == 0
    assert observed == []


class _FailingExportRepo(_CountingRepo):
    async def export(self, notebooks, notes, path):  # type: ignore[override]
        self.export_count += 1
        raise OSError("disk full")


async def test_export_command_failure_posts_only_an_error() -> None:
    """A failed export posts one ERROR and no NOTIFICATION (#1329)."""
    repo = _FailingExportRepo(build_seed(), load_all_delay=0.0, export_delay=0.0)
    notification_hub = NotificationHub()
    observed = _observe_notifications(notification_hub)
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(_StubDialogService(save_path="/no/such/dir/out.json"))
        .notification_hub(notification_hub)
        .build()
    )
    await ws.construct_async()

    await ws.export_command.execute_async()

    assert repo.export_count == 1
    assert [n.type for n in observed] == [NotificationType.ERROR]


async def test_export_command_cancelled_does_not_call_repo() -> None:
    """If the dialog returns ``None`` (user cancelled), the repo is not called."""
    repo = _CountingRepo(
        build_seed(),
        load_all_delay=0.0,
        export_delay=0.0,
    )
    dialog = _StubDialogService(save_path=None)
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(dialog)
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()

    await ws.export_command.execute_async()

    assert dialog.save_calls == 1
    assert repo.export_count == 0


def test_dialog_service_property_round_trips() -> None:
    """``WorkspaceVM.dialog_service`` is a late-bindable property — covers the
    getter/setter on the workspace.
    """
    ws = _build()
    initial = ws.dialog_service
    other = _StubDialogService(save_path=None)
    ws.dialog_service = other
    assert ws.dialog_service is other
    # Restoring the original is a no-op for tests.
    ws.dialog_service = initial
    assert ws.dialog_service is initial


async def test_new_note_command_no_op_when_no_current_notebook() -> None:
    """The new-note operation safely returns when no notebook is current."""
    ws = _build()
    ws.construct()
    # No populate → current notebook is None.
    assert ws.new_note_command.can_execute() is False
    # Direct internal coroutine should also no-op gracefully.
    await ws._add_new_note_to_current()  # type: ignore[attr-defined]


async def test_export_command_internal_returns_early_when_no_dialog_path() -> None:
    """Direct coroutine call exercising the early-return branch for cancelled
    dialogs (extra coverage on _export_internal).
    """
    repo = _CountingRepo(build_seed(), load_all_delay=0.0)
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        .dialog_service(_StubDialogService(save_path=None))
        .build()
    )
    ws.construct()
    await ws._export_internal()  # type: ignore[attr-defined]
    assert repo.export_count == 0


# ── current-selection rebinding: WorkspaceVM observes notes_view.current and rebinds
# the note form so the right-pane editor reflects the selection. Without
# this subscription, the editor stays empty in the running app.


async def test_setting_notes_view_current_rebinds_note_form() -> None:
    ws = _build()
    await ws.construct_async()
    assert ws.note_form.has_bound_note is False
    await ws.notes_view.bind_to_async("nb-personal")
    first = ws.notes_view.inner[0]
    ws.notes_view.current = first
    # Subscription fires synchronously on the immediate scheduler.
    assert ws.note_form.has_bound_note is True
    assert ws.note_form.title == first.title
    assert ws.note_form.body == first.body


# ── cleared-selection form behavior: selecting + deleting clears the form ──────────────
#
# When notes_view.current transitions to None (e.g. the user deletes the
# selected note), the WorkspaceVM subscription must call note_form.unbind()
# so the right pane does not display ghost data from the just-removed note.


class _AcceptDialog(IDialogService):
    """Test-only dialog service whose confirm() always accepts."""

    async def pick_file_to_open(self, filter=None, title=None) -> str | None:
        return None

    async def pick_file_to_save(self, filter=None, title=None, suggested_name=None) -> str | None:
        return None

    async def confirm(self, message: str, title=None) -> bool:
        return True

    async def notify(self, message, title=None, severity=None) -> None:
        return None


async def test_selecting_a_note_then_deleting_it_clears_the_form() -> None:
    import asyncio

    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
        delete_note_delay=0.0,
    )
    ws = (
        WorkspaceVM.builder()
        .name("ws")
        .repository(repo)
        # AlwaysAcceptDialog ensures the ConfirmationDecorator on
        # NoteVM.delete_command proceeds with the actual delete.
        .dialog_service(_AcceptDialog())
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()
    # Pick a note from the auto-bound first notebook.
    note = ws.notes_view.inner[0]
    ws.notes_view.current = note
    assert ws.note_form.has_bound_note is True
    assert ws.note_form.title == note.title

    # Invoke the in-list delete pathway — confirm() returns True, the inner
    # task runs, and NotesViewVM._delete_note_async clears current.
    note.delete_command.execute()
    await asyncio.sleep(0.05)

    assert ws.notes_view.current is None
    # The form must have been unbound — no ghost data left over.
    assert ws.note_form.has_bound_note is False
    assert ws.note_form.title == ""
    assert ws.note_form.body == ""


# ── ADR-0201 interaction policies ──────────────────────────────────────────


def _policy_workspace() -> tuple[WorkspaceVM, InMemoryNoteRepository, list[Notification]]:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
    )
    notification_hub = NotificationHub()
    observed: list[Notification] = []
    notification_hub.pending.subscribe(
        on_next=lambda snapshot: [observed.append(n) for n in snapshot if n not in observed]
    )
    ws = WorkspaceVM.builder().repository(repo).notification_hub(notification_hub).build()
    return ws, repo, observed


async def _stored_title(repo: InMemoryNoteRepository, notebook_id: str, note_id: str) -> str:
    notes = await repo.load_notes(notebook_id)
    return next(n.title for n in notes if n.id == note_id)


def _save_action(ws: WorkspaceVM) -> AsyncRelayCommand:
    action = next(a for a in ws.capability_actions.actions.value if a.label == "Save")
    assert isinstance(action.command, AsyncRelayCommand)
    return action.command


async def test_a_search_that_hides_the_current_note_keeps_it_and_its_draft() -> None:
    # ADR-0201 §2.1: a search never changes current; the editor keeps the note
    # and its draft; the note is on the visible page again once it matches.
    ws, _repo, _observed = _policy_workspace()
    await ws.construct_async()
    note = ws.notes_view.inner[0]
    ws.notes_view.current = note
    ws.note_form.title = "Draft title"

    ws.notes_view.search_term = "no-note-matches-this-term"
    await asyncio.sleep(0.3)  # the 150 ms search debounce

    assert note not in ws.notes_view.visible_items
    assert ws.notes_view.current is note
    assert ws.note_form.title == "Draft title"
    assert ws.note_form.is_dirty.value is True

    ws.notes_view.search_term = ""
    await asyncio.sleep(0.3)

    assert ws.notes_view.current is note
    assert note in ws.notes_view.visible_items
    assert ws.note_form.title == "Draft title"


async def test_selecting_another_note_discards_the_unsaved_draft() -> None:
    # ADR-0201 §2.2: a note switch discards the draft with no prompt.
    ws, repo, _observed = _policy_workspace()
    await ws.construct_async()
    first, second = ws.notes_view.inner[0], ws.notes_view.inner[1]
    stored_title = first.title
    ws.notes_view.current = first
    ws.note_form.title = "Unsaved draft"

    ws.notes_view.current = second

    assert ws.note_form.title == second.title
    assert ws.note_form.is_dirty.value is False

    ws.notes_view.current = first

    assert ws.note_form.title == stored_title
    assert ws.note_form.is_dirty.value is False
    assert await _stored_title(repo, first.model.notebook_id, first.model.id) == stored_title


async def test_action_bar_save_on_the_edited_note_saves_the_editor_draft() -> None:
    # ADR-0201 §2.3: the action-bar Save is the editor Save for the note that
    # the editor holds: it persists the draft and posts the "Saved" toast.
    ws, repo, observed = _policy_workspace()
    await ws.construct_async()
    note = ws.notes_view.inner[0]
    ws.notes_view.current = note
    ws.note_form.title = "Saved from the action bar"

    await _save_action(ws).execute_async()

    stored = await _stored_title(repo, note.model.notebook_id, note.model.id)
    assert stored == "Saved from the action bar"
    assert ws.note_form.is_dirty.value is False
    assert any("Saved" in n.message for n in observed)


async def test_action_bar_save_with_an_invalid_draft_writes_nothing() -> None:
    ws, repo, observed = _policy_workspace()
    await ws.construct_async()
    note = ws.notes_view.inner[0]
    stored_title = note.title
    ws.notes_view.current = note
    ws.note_form.title = ""
    saved: list[str] = []
    original_save = repo.save_note

    async def _counting_save(model: NoteModel) -> None:
        saved.append(model.id)
        await original_save(model)

    repo.save_note = _counting_save  # type: ignore[method-assign]

    await _save_action(ws).execute_async()

    assert saved == []
    assert await _stored_title(repo, note.model.notebook_id, note.model.id) == stored_title
    assert ws.note_form.title == ""
    assert not any("Saved" in n.message for n in observed)


async def test_action_bar_save_with_a_clean_draft_writes_nothing() -> None:
    ws, repo, observed = _policy_workspace()
    await ws.construct_async()
    note = ws.notes_view.inner[0]
    ws.notes_view.current = note
    saved: list[str] = []
    original_save = repo.save_note

    async def _counting_save(model: NoteModel) -> None:
        saved.append(model.id)
        await original_save(model)

    repo.save_note = _counting_save  # type: ignore[method-assign]

    await _save_action(ws).execute_async()

    assert saved == []
    assert not any("Saved" in n.message for n in observed)


async def test_action_bar_save_on_a_note_the_editor_does_not_hold_saves_its_model() -> None:
    # ADR-0201 §2.3: for any other focused note, Save persists the stored model.
    ws, repo, _observed = _policy_workspace()
    await ws.construct_async()
    edited, focused = ws.notes_view.inner[0], ws.notes_view.inner[1]
    ws.notes_view.current = edited
    ws.note_form.title = "Draft that stays unsaved"
    focused.model = dataclasses.replace(focused.model, title="Model title")
    ws.set_focus(focused)

    await _save_action(ws).execute_async()

    assert await _stored_title(repo, focused.model.notebook_id, focused.model.id) == "Model title"
    assert await _stored_title(repo, edited.model.notebook_id, edited.model.id) == edited.title


class _WriteFirstRepository(InMemoryNoteRepository):
    """Writes each save when it starts, then holds its answer until the test
    releases that save, so saves can settle out of order (#1379)."""

    def __init__(self) -> None:
        super().__init__(
            build_seed(),
            load_all_delay=0.0,
            load_notes_delay=0.0,
            save_note_delay=0.0,
        )
        self.held: list[asyncio.Event] = []
        # Indexes of the saves that raise when released, before they write.
        self.failing: set[int] = set()

    async def save_note(self, note: NoteModel) -> None:
        index = len(self.held)
        if index not in self.failing:
            await super().save_note(note)
        release = asyncio.Event()
        self.held.append(release)
        await release.wait()
        if index in self.failing:
            raise OSError("disk full")


async def _wait_for(condition: Callable[[], bool]) -> None:
    for _ in range(200):
        if condition():
            return
        await asyncio.sleep(0.005)
    raise AssertionError("condition not reached")


async def test_an_older_save_that_settles_last_keeps_the_newer_values() -> None:
    repo = _WriteFirstRepository()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    ws = (
        WorkspaceVM.builder()
        .name("workspace")
        .repository(repo)
        .message_hub(MessageHub[Message]())
        .dispatcher(dispatcher)
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()
    notes = ws.notes_view.inner
    note, other = notes[0], notes[1]
    note_id = note.model.id
    form = ws.note_form

    # The approve command admits one run at a time, so the test starts each
    # save through approve_async, as a second Save path can.
    ws.notes_view.current = note
    form.title = "Older title"
    save_a = asyncio.create_task(form.approve_async())
    await _wait_for(lambda: len(repo.held) == 1)
    # Leave the note and return while save A is held, then start save B.
    ws.notes_view.current = other
    ws.notes_view.current = note
    assert form.title != "Older title"
    form.title = "Newer title"
    save_b = asyncio.create_task(form.approve_async())
    await _wait_for(lambda: len(repo.held) == 2)

    # The newer save settles first, then the older one.
    repo.held[1].set()
    await asyncio.wait_for(save_b, timeout=1)
    repo.held[0].set()
    await asyncio.wait_for(save_a, timeout=1)
    await asyncio.sleep(0.01)

    assert form.title == "Newer title"
    assert form.is_dirty.value is False
    row = next(n for n in ws.notes_view.inner if n.model.id == note_id)
    assert row.title == "Newer title"

    # A later save stores the newer values.
    form.body = "Body after both saves"
    save_c = asyncio.create_task(form.approve_async())
    await _wait_for(lambda: len(repo.held) == 3)
    repo.held[2].set()
    await asyncio.wait_for(save_c, timeout=1)
    _notebooks, stored = await repo.load_all()
    saved = next(n for n in stored if n.id == note_id)
    assert saved.title == "Newer title"
    assert saved.body == "Body after both saves"
    ws.dispose()


@pytest.mark.parametrize("older_settles_first", [True, False])
async def test_an_older_save_shows_when_the_newer_save_fails(older_settles_first: bool) -> None:
    """The newer save of a note fails and the older one succeeds. The list row
    shows the older save's values, which the repository keeps (#1379)."""
    repo = _WriteFirstRepository()
    repo.failing.add(1)
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    ws = (
        WorkspaceVM.builder()
        .name("workspace")
        .repository(repo)
        .message_hub(MessageHub[Message]())
        .dispatcher(dispatcher)
        .notification_hub(NotificationHub())
        .build()
    )
    await ws.construct_async()
    notes = ws.notes_view.inner
    note, other = notes[0], notes[1]
    note_id = note.model.id
    form = ws.note_form

    ws.notes_view.current = note
    form.title = "Older title"
    save_a = asyncio.create_task(form.approve_async())
    await _wait_for(lambda: len(repo.held) == 1)
    ws.notes_view.current = other
    ws.notes_view.current = note
    form.title = "Newer title"
    save_b = asyncio.create_task(form.approve_async())
    await _wait_for(lambda: len(repo.held) == 2)

    order = [(0, save_a), (1, save_b)] if older_settles_first else [(1, save_b), (0, save_a)]
    for index, save in order:
        repo.held[index].set()
        await asyncio.wait_for(asyncio.gather(save, return_exceptions=True), timeout=1)
    await asyncio.sleep(0.01)

    _notebooks, stored = await repo.load_all()
    assert next(n for n in stored if n.id == note_id).title == "Older title"
    row = next(n for n in ws.notes_view.inner if n.model.id == note_id)
    assert row.title == "Older title"
    # The failed save keeps its unsaved edits in the editor.
    assert form.title == "Newer title"
    ws.dispose()
