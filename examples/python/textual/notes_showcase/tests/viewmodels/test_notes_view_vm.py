"""Tests for NotesViewVM."""

from __future__ import annotations

import asyncio
from collections.abc import Callable
from typing import TYPE_CHECKING

import pytest
from reactivex.scheduler import ImmediateScheduler
from reactivex.testing import TestScheduler
from vmx import (
    AsyncResourceStatus,
    ConstructionStatus,
    Filterable,
    IReconstructable,
    ISearchable,
    MessageHub,
    Pageable,
    RxDispatcher,
)
from vmx.messages.protocols import Message

from notes_showcase.models.in_memory_repository import InMemoryNoteRepository
from notes_showcase.models.note_model import NoteModel, note_matches
from notes_showcase.models.seed import build_seed
from notes_showcase.viewmodels.note_vm import NoteVM
from notes_showcase.viewmodels.notes_view_vm import NotesViewVM

if TYPE_CHECKING:
    from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM


def _build(
    *,
    page_size: int = 5,
    debounce: float = 0.0,
    scheduler: object | None = None,
    repository: InMemoryNoteRepository | None = None,
) -> NotesViewVM:
    repo = (
        repository
        if repository is not None
        else InMemoryNoteRepository(
            build_seed(),
            load_all_delay=0.0,
            load_notes_delay=0.0,
            save_note_delay=0.0,
        )
    )
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    builder = (
        NotesViewVM.builder()
        .name("notes")
        .services(hub, dispatcher)
        .repository(repo)
        .page_size(page_size)
        .search_debounce_seconds(debounce)
    )
    if scheduler is not None:
        builder = builder.search_scheduler(scheduler)  # type: ignore[arg-type]
    return builder.build()


def test_capability_set_is_pageable_filterable_searchable_reconstructable() -> None:
    vm = _build()
    assert isinstance(vm, Pageable)
    assert isinstance(vm, Filterable)
    assert isinstance(vm, ISearchable)
    assert isinstance(vm, IReconstructable)


async def test_bind_to_async_loads_notes_for_notebook() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    assert vm.bound_notebook_id == "nb-reviews"
    assert vm.inner.count == 7
    assert vm.visible_items[0].model.notebook_id == "nb-reviews"


async def test_load_in_flight_at_dispose_leaves_no_children() -> None:
    vm = _build()
    vm.construct()
    load = asyncio.ensure_future(vm.bind_to_async("nb-reviews"))
    await asyncio.sleep(0)  # the load is now awaiting the repository

    vm.dispose()
    await load

    assert vm.inner.count == 0
    assert vm.bound_notebook_id is None


class _HeldLoadRepository(InMemoryNoteRepository):
    """Holds each ``load_notes`` call until the test releases it.

    The hold ignores cancellation, so a superseded load still finishes. Its
    result must then be discarded by the view-model.
    """

    def __init__(self) -> None:
        super().__init__(
            build_seed(),
            load_all_delay=0.0,
            load_notes_delay=0.0,
            save_note_delay=0.0,
        )
        self.releases: list[asyncio.Future[None]] = []
        self._closed = False

    async def load_notes(self, notebook_id: str) -> list[NoteModel]:
        if not self._closed:
            release: asyncio.Future[None] = asyncio.get_running_loop().create_future()
            self.releases.append(release)
            while True:
                try:
                    await asyncio.shield(release)
                    break
                except asyncio.CancelledError:
                    continue
        return await super().load_notes(notebook_id)

    def release_all(self) -> None:
        """Finish every held load, and let later loads pass, so no loader outlives the test."""
        self._closed = True
        for release in self.releases:
            if not release.done():
                release.set_result(None)


async def _until(condition: Callable[[], bool]) -> None:
    """Yield to the loop until *condition* holds."""
    for _ in range(100):
        if condition():
            return
        await asyncio.sleep(0)
    raise AssertionError("condition was not reached")


async def test_notes_load_shows_loading_text_while_the_load_is_pending() -> None:
    repo = _HeldLoadRepository()
    vm = _build(repository=repo)
    vm.construct()

    bind = asyncio.ensure_future(vm.bind_to_async("nb-reviews"))
    try:
        # The load is pending once the repository has been called.
        await _until(lambda: len(repo.releases) == 1)
        assert vm.notes_load_status is AsyncResourceStatus.LOADING
        assert vm.notes_status_text == "Loading notes…"
        assert vm.inner.count == 0

        repo.release_all()
        await bind
        assert vm.notes_load_status is AsyncResourceStatus.READY
        assert vm.notes_status_text == ""
        assert vm.inner.count == 7
    finally:
        repo.release_all()


async def test_failed_notes_load_ends_in_error_and_keeps_the_previous_notes() -> None:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
    )
    vm = _build(repository=repo)
    vm.construct()
    await vm.bind_to_async("nb-reviews")

    repo.fail_next(RuntimeError("disk gone"))
    await vm.bind_to_async("nb-personal")  # returns normally: the failure is state

    assert vm.notes_load_status is AsyncResourceStatus.ERROR
    assert vm.notes_status_text == "Could not load notes."
    assert vm.bound_notebook_id == "nb-reviews"
    assert vm.inner.count == 7

    # The notebook whose load failed stays selectable and loads again.
    await vm.bind_to_async("nb-personal")
    assert vm.notes_load_status is AsyncResourceStatus.READY
    assert vm.bound_notebook_id == "nb-personal"
    assert vm.inner.count == 2


async def test_overlapping_binds_commit_only_the_latest_request() -> None:
    repo = _HeldLoadRepository()
    vm = _build(repository=repo)
    vm.construct()

    first_a = asyncio.ensure_future(vm.bind_to_async("nb-reviews"))
    to_b: asyncio.Future[None] | None = None
    second_a: asyncio.Future[None] | None = None
    try:
        await _until(lambda: len(repo.releases) == 1)
        to_b = asyncio.ensure_future(vm.bind_to_async("nb-personal"))
        await _until(lambda: len(repo.releases) == 2)
        second_a = asyncio.ensure_future(vm.bind_to_async("nb-reviews"))
        await _until(lambda: len(repo.releases) == 3)

        repo.releases[2].set_result(None)
        await second_a
        latest = list(vm.inner)
        assert vm.bound_notebook_id == "nb-reviews"
        assert vm.notes_load_status is AsyncResourceStatus.READY

        # The superseded loads finish last. Neither may replace the latest notes.
        repo.releases[1].set_result(None)
        repo.releases[0].set_result(None)
        await asyncio.gather(first_a, to_b)
        assert vm.bound_notebook_id == "nb-reviews"
        assert vm.notes_load_status is AsyncResourceStatus.READY
        assert vm.inner.count == len(latest) == 7
        assert all(kept is now for kept, now in zip(latest, vm.inner, strict=True))
    finally:
        repo.release_all()
        await asyncio.gather(*(t for t in (first_a, to_b, second_a) if t is not None))


async def test_destruct_cancels_a_pending_notes_load() -> None:
    repo = _HeldLoadRepository()
    vm = _build(repository=repo)
    vm.construct()

    pending = asyncio.ensure_future(vm.bind_to_async("nb-reviews"))
    try:
        await _until(lambda: len(repo.releases) == 1)
        assert vm.notes_load_status is AsyncResourceStatus.LOADING
        vm.destruct()
        await pending

        assert vm.notes_load_status is AsyncResourceStatus.IDLE
        assert vm.notes_status_text == ""
        assert vm.bound_notebook_id is None
        assert vm.inner.count == 0

        # The superseded load finishes after the destruct and installs nothing.
        repo.release_all()
        await asyncio.sleep(0)
        assert vm.inner.count == 0
    finally:
        repo.release_all()
        vm.dispose()


async def test_show_starred_only_filters_to_starred_notes() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    starred_ids = {n.model.id for n in vm.filtered_items if n.model.starred}
    assert {"note-02", "note-07"}.issubset(starred_ids)
    vm.show_starred_only = True
    assert all(n.model.starred for n in vm.filtered_items)
    assert {n.model.id for n in vm.filtered_items} == {"note-02", "note-07"}


async def test_filter_predicate_narrows_visible_items() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    vm.filter = lambda n: "Auth" in n.model.title
    assert {n.model.id for n in vm.filtered_items} == {"note-02"}
    vm.filter = None
    assert len(vm.filtered_items) == 7


async def test_pagination_boundaries_are_no_ops_at_edges() -> None:
    vm = _build(page_size=3)
    vm.construct()
    await vm.bind_to_async("nb-reviews")  # 7 notes → 3 pages (3/3/1)
    assert vm.page_count == 3
    assert vm.current_page_index == 0
    assert vm.move_to_first_page_command.can_execute() is False
    assert vm.move_to_previous_page_command.can_execute() is False
    assert vm.move_to_next_page_command.can_execute() is True
    assert vm.move_to_last_page_command.can_execute() is True
    vm.move_to_previous_page()
    assert vm.current_page_index == 0  # no-op at first page
    vm.move_to_last_page()
    assert vm.current_page_index == 2
    assert vm.move_to_first_page_command.can_execute() is True
    assert vm.move_to_previous_page_command.can_execute() is True
    assert vm.move_to_next_page_command.can_execute() is False
    assert vm.move_to_last_page_command.can_execute() is False
    vm.move_to_next_page()
    assert vm.current_page_index == 2  # no-op at last page
    vm.move_to_first_page()
    assert vm.current_page_index == 0


async def test_bind_to_swaps_inner_items() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    assert vm.inner.count == 7
    await vm.bind_to_async("nb-personal")
    assert vm.inner.count == 2
    assert {n.model.id for n in vm.inner} == {"note-11", "note-12"}


async def test_notes_of_a_replaced_notebook_reach_disposed_and_clear_the_selection() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    replaced = list(vm.inner)
    vm.current = replaced[0]

    await vm.bind_to_async("nb-personal")

    assert vm.current is None
    assert vm.inner.count == 2
    assert all(note.status == ConstructionStatus.DISPOSED for note in replaced)


async def test_deleted_note_leaves_the_store_clears_the_selection_and_reaches_disposed() -> None:
    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
        delete_note_delay=0.0,
    )
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = NotesViewVM.builder().name("notes").services(hub, dispatcher).repository(repo).build()
    vm.construct()
    await vm.bind_to_async("nb-personal")
    target = vm.inner[0]
    before = vm.inner.count
    vm.current = target

    await target.delete_command.execute_async()

    assert vm.inner.count == before - 1
    assert all(note is not target for note in vm.inner)
    assert vm.current is None
    assert target.status == ConstructionStatus.DISPOSED


async def test_is_empty_derived_property_tracks_filtered_count() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-archive")
    assert vm.is_empty.value is True
    await vm.bind_to_async("nb-personal")
    assert vm.is_empty.value is False


async def test_page_label_derived_property_updates_with_page_changes() -> None:
    vm = _build(page_size=2)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    assert vm.page_label.value == "Page 1 of 4"
    vm.move_to_next_page()
    assert vm.page_label.value == "Page 2 of 4"


async def test_paging_commands_invoke_underlying_methods() -> None:
    vm = _build(page_size=2)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    vm.move_to_next_page_command.execute()
    assert vm.current_page_index == 1
    vm.move_to_last_page_command.execute()
    assert vm.current_page_index == vm.page_count - 1
    vm.move_to_previous_page_command.execute()
    assert vm.current_page_index == vm.page_count - 2
    vm.move_to_first_page_command.execute()
    assert vm.current_page_index == 0


async def test_search_term_with_zero_debounce_filters_immediately() -> None:
    vm = _build(debounce=0.0)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    vm.search_term = "auth"
    assert {n.model.id for n in vm.filtered_items} == {"note-02"}


async def test_search_uses_test_scheduler_for_deterministic_debounce() -> None:
    scheduler = TestScheduler()
    vm = _build(debounce=0.150, scheduler=scheduler)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    # Set the search term; debounce hasn't elapsed yet.
    vm.search_term = "auth"
    # Before debounce elapses, filtered is unchanged (all 7).
    assert len(vm.filtered_items) == 7
    # Advance virtual time past the debounce window.
    scheduler.advance_by(scheduler.to_seconds(0.2))
    assert {n.model.id for n in vm.filtered_items} == {"note-02"}


async def test_search_term_publishes_one_change_and_none_for_the_same_value() -> None:
    # A shared workspace keeps other two-way bound pages in step only through
    # this hub message (#763); a same-value write-back must stay silent.
    from vmx import PropertyChangedMessage

    vm = _build(debounce=0.0)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    observed: list[str] = []

    def _capture(m: Message) -> None:
        if isinstance(m, PropertyChangedMessage) and m.sender is vm:
            observed.append(m.property_name)

    vm.hub.messages.subscribe(on_next=_capture)

    vm.search_term = "auth"
    assert observed.count("search_term") == 1

    observed.clear()
    vm.search_term = "auth"
    assert "search_term" not in observed


def test_builder_requires_name_and_repository() -> None:
    with pytest.raises(ValueError, match="name"):
        NotesViewVM.builder().build()
    with pytest.raises(ValueError, match="repository"):
        NotesViewVM.builder().name("x").build()


async def test_current_setter_emits_property_changed() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-personal")
    first = vm.inner[0]
    vm.current = first
    assert vm.current is first
    vm.current = None
    assert vm.current is None


async def test_close_command_on_note_clears_current_via_on_close_hook() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-personal")
    first = vm.inner[0]
    assert isinstance(first, NoteVM)
    vm.current = first
    first.close_command.execute()
    assert vm.current is None


def test_dispose_releases_resources() -> None:
    vm = _build()
    vm.construct()
    vm.dispose()
    from vmx import ConstructionStatus

    assert vm.status == ConstructionStatus.DISPOSED


async def test_destruct_and_direct_dispose_release_all_note_children() -> None:
    from vmx import ConstructionStatus

    destructed = _build()
    destructed.construct()
    await destructed.bind_to_async("nb-personal")
    destructed_children = list(destructed.inner)
    destructed.current = destructed_children[0]

    destructed.destruct()

    assert destructed.inner.count == 0
    assert destructed.current is None
    assert destructed.bound_notebook_id is None
    assert all(child.status == ConstructionStatus.DISPOSED for child in destructed_children)
    destructed.dispose()

    disposed = _build()
    disposed.construct()
    await disposed.bind_to_async("nb-personal")
    disposed_children = list(disposed.inner)

    disposed.dispose()

    assert disposed.inner.count == 0
    assert disposed.bound_notebook_id is None
    assert all(child.status == ConstructionStatus.DISPOSED for child in disposed_children)


# ── delete-confirmation symmetry: delete-with-confirm wiring ───


class _AcceptDialog:
    """IDialogService stub that auto-accepts confirms."""

    async def pick_file_to_open(self, filter=None, title=None) -> str | None:
        return None

    async def pick_file_to_save(self, filter=None, title=None, suggested_name=None) -> str | None:
        return None

    async def confirm(self, message: str, title=None) -> bool:
        return True

    async def notify(self, message, title=None, severity=None) -> None:
        return None


async def test_delete_via_dialog_removes_note_and_posts_notification(tmp_path) -> None:
    """When ``dialog_service`` + ``notification_hub`` are wired, a confirmed
    delete on a NoteVM removes it from the inner collection and posts a
    "Note deleted" notification.
    """
    import asyncio

    from vmx.notifications import Notification, NotificationHub

    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
        delete_note_delay=0.0,
    )
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    notification_hub = NotificationHub()
    observed: list[Notification] = []
    notification_hub.pending.subscribe(
        on_next=lambda snap: [observed.append(n) for n in snap if n not in observed]
    )
    vm = (
        NotesViewVM.builder()
        .name("notes")
        .services(hub, dispatcher)
        .repository(repo)
        .dialog_service(_AcceptDialog())
        .notification_hub(notification_hub)
        .build()
    )
    vm.construct()
    await vm.bind_to_async("nb-personal")
    before = vm.inner.count
    target = vm.inner[0]

    # Execute the decorated delete command — confirm returns True → delete fires.
    target.delete_command.execute()
    # Let the confirm coroutine + scheduled remove coroutine run.
    await asyncio.sleep(0.05)

    assert vm.inner.count == before - 1
    assert any("Note deleted" in n.message for n in observed)


class _GatedDeleteRepository(InMemoryNoteRepository):
    """In-memory repository whose ``delete_note`` blocks until the test releases it."""

    def __init__(self) -> None:
        import asyncio

        super().__init__(
            build_seed(),
            load_all_delay=0.0,
            load_notes_delay=0.0,
            save_note_delay=0.0,
            delete_note_delay=0.0,
        )
        self.delete_started = asyncio.Event()
        self.release_delete: asyncio.Future[None] = asyncio.get_running_loop().create_future()
        self.deleted_ids: list[str] = []

    async def delete_note(self, note_id: str) -> None:
        self.delete_started.set()
        await self.release_delete
        await super().delete_note(note_id)
        self.deleted_ids.append(note_id)


async def test_awaited_confirmed_delete_completes_after_the_repository_delete() -> None:
    """Awaiting the confirmed delete waits for the async inner delete, so it
    completes only after the gated repository delete has finished (spec
    §8.3.2, ADR-0145). No polling: the post-delete state holds as soon as the
    awaited call returns.
    """
    import asyncio

    from vmx.commands import ConfirmationDecoratorCommand
    from vmx.notifications import Notification, NotificationHub

    repo = _GatedDeleteRepository()
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    notification_hub = NotificationHub()
    observed: list[Notification] = []
    notification_hub.pending.subscribe(
        on_next=lambda snap: [observed.append(n) for n in snap if n not in observed]
    )
    vm = (
        NotesViewVM.builder()
        .name("notes")
        .services(hub, dispatcher)
        .repository(repo)
        .dialog_service(_AcceptDialog())
        .notification_hub(notification_hub)
        .build()
    )
    vm.construct()
    await vm.bind_to_async("nb-personal")
    before = vm.inner.count
    target = vm.inner[0]
    target_id = target.note_id
    assert isinstance(target.delete_command, ConfirmationDecoratorCommand)

    pending = asyncio.ensure_future(target.delete_command.execute_async())
    await asyncio.wait_for(repo.delete_started.wait(), timeout=2)

    assert not pending.done(), "the awaited delete must wait for the repository delete"
    assert vm.inner.count == before
    assert repo.deleted_ids == []
    assert not any("Note deleted" in n.message for n in observed)

    repo.release_delete.set_result(None)
    await asyncio.wait_for(pending, timeout=2)

    assert repo.deleted_ids == [target_id]
    assert vm.inner.count == before - 1
    assert all(note.note_id != target_id for note in vm.inner)
    assert target.status == ConstructionStatus.DISPOSED
    assert any("Note deleted" in n.message for n in observed)


async def test_capability_save_persists_the_focused_note() -> None:
    """The capability-bar Save action (``NoteVM.save_command``) persists the
    note's current model through the repo.

    Regression guard: Python previously omitted the ``.on_save`` wiring on the
    per-note builder, so ``NoteVM.save()`` early-returned and the action-bar
    Save was a silent no-op — while C#/TS/Swift all wired it. The existing
    capability-actions test only asserted the "Save"
    label was present, not that pressing it persisted.
    """
    import asyncio
    from dataclasses import replace

    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
    )
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = NotesViewVM.builder().name("notes").services(hub, dispatcher).repository(repo).build()
    vm.construct()
    await vm.bind_to_async("nb-personal")
    target = vm.inner[0]
    original = target.model
    target.model = replace(original, title="Saved by capability bar")

    target.save_command.execute()
    await asyncio.sleep(0.05)  # drain the fire-and-forget save

    persisted = await repo.load_notes(original.notebook_id)
    assert any(n.id == original.id and n.title == "Saved by capability bar" for n in persisted)


async def test_repository_search_notes_returns_token_pages_over_all_notes() -> None:
    repo = InMemoryNoteRepository(build_seed(), load_notes_delay=0.0)

    first = await repo.search_notes("review", token=None, page_size=2)

    assert len(first[0]) == 2
    assert first[1] == "2"
    assert all("review" in f"{n.title} {n.body} {' '.join(n.tags)}".lower() for n in first[0])

    second = await repo.search_notes("review", token=first[1], page_size=2)
    assert len(second[0]) > 0
    assert second[0][0].id != first[0][0].id


async def test_repository_search_notes_rejects_malformed_and_extreme_offsets() -> None:
    repo = InMemoryNoteRepository(build_seed(), load_notes_delay=0.0)
    first = await repo.search_notes("review", token=None, page_size=2)

    malformed = await repo.search_notes("review", token="2junk", page_size=2)
    extreme = await repo.search_notes("review", token=str(10**100), page_size=10**100)

    assert malformed[0] == first[0]
    assert extreme == ([], None)


async def test_global_search_vm_refreshes_resets_terms_and_loads_more() -> None:
    from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM

    repo = InMemoryNoteRepository(build_seed(), load_notes_delay=0.0)
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = (
        GlobalSearchVM.builder()
        .name("global-search")
        .services(hub, dispatcher)
        .repository(repo)
        .page_size(2)
        .build()
    )

    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    assert len(vm.results) == 2
    assert vm.has_more is True

    await vm.load_more_command.execute_async()
    assert len(vm.results) > 2
    replaced_results = list(vm.results)

    vm.search_term = "travel"
    await vm.refresh_command.execute_async()
    assert all(n.model.notebook_id == "nb-personal" for n in vm.results)
    final_results = list(vm.results)
    vm.dispose()
    assert all(
        result.status is ConstructionStatus.DISPOSED
        for result in [*replaced_results, *final_results]
    )


async def test_global_search_vm_keeps_loaded_results_across_unchanged_term_refresh() -> None:
    from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM

    repo = InMemoryNoteRepository(build_seed(), load_notes_delay=0.0)
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = (
        GlobalSearchVM.builder()
        .name("global-search")
        .services(MessageHub[Message](), dispatcher)
        .repository(repo)
        .page_size(1)
        .build()
    )

    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    await vm.load_more_command.execute_async()
    loaded = [note.model.id for note in vm.results]
    assert len(loaded) == 2

    await vm.refresh_command.execute_async()
    assert [note.model.id for note in vm.results] == loaded

    await vm.load_more_command.execute_async()
    ids = [note.model.id for note in vm.results]
    assert ids[:2] == loaded
    assert len(ids) == 3
    assert len(set(ids)) == len(ids)
    vm.dispose()


class _HeldSearchRepository(InMemoryNoteRepository):
    """In-memory repository that records each search and holds searches on request."""

    def __init__(self) -> None:
        super().__init__(build_seed(), load_notes_delay=0.0)
        self.searches: list[tuple[str, str | None]] = []
        self._open = asyncio.Event()
        self._open.set()
        self._first_pages_only = False

    def hold(self, *, first_pages_only: bool = False) -> None:
        self._first_pages_only = first_pages_only
        self._open.clear()

    def release(self) -> None:
        self._open.set()

    async def search_notes(
        self, term: str, token: str | None, page_size: int
    ) -> tuple[list[NoteModel], str | None]:
        self.searches.append((term, token))
        if token is None or not self._first_pages_only:
            await self._open.wait()
        return await super().search_notes(term, token, page_size)


def _build_global_search(repo: InMemoryNoteRepository) -> GlobalSearchVM:
    from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM

    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    return (
        GlobalSearchVM.builder()
        .name("global-search")
        .services(MessageHub[Message](), dispatcher)
        .repository(repo)
        .page_size(1)
        .build()
    )


def _matches(note: NoteVM, term: str) -> bool:
    return note_matches(note.model, term)


async def _settle(vm: GlobalSearchVM) -> None:
    """Wait until neither search command runs for several loop turns in a row."""
    idle_turns = 0
    for _ in range(500):
        busy = vm.refresh_command.is_executing or vm.load_more_command.is_executing
        idle_turns = 0 if busy else idle_turns + 1
        if idle_turns >= 5:
            return
        await asyncio.sleep(0.005)


async def test_global_search_term_publishes_one_change_and_the_first_fetch_uses_it() -> None:
    from vmx import PropertyChangedMessage

    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)
    observed: list[str] = []

    def _capture(m: Message) -> None:
        if isinstance(m, PropertyChangedMessage) and m.sender is vm:
            observed.append(m.property_name)

    vm.hub.messages.subscribe(on_next=_capture)

    vm.search_term = "review"
    vm.search_term = "review"
    assert observed == ["search_term"]

    vm.search()
    await _settle(vm)
    assert repo.searches[0] == ("review", None)
    assert vm.results
    assert all(_matches(note, "review") for note in vm.results)
    vm.dispose()


async def test_global_search_vm_disposes_each_result_it_releases_over_fifty_searches(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    repo = InMemoryNoteRepository(
        build_seed(), load_all_delay=0.0, load_notes_delay=0.0, save_note_delay=0.0
    )
    vm = _build_global_search(repo)
    created: list[NoteVM] = []
    own_result = vm._own_result

    def record(result: NoteVM, term: str) -> NoteVM:
        created.append(result)
        return own_result(result, term)

    monkeypatch.setattr(vm, "_own_result", record)
    matching = ["note", "plan", "review", "idea", "todo", "project", "meeting", "travel"]
    terms = [*matching, *(f"absent-{i}" for i in range(50 - len(matching)))]
    assert len(set(terms)) == 50
    for term in terms:
        vm.search_term = term
        await vm.refresh_command.execute_async()
        await _settle(vm)

    held = {id(note) for note in vm.results}
    released = [note for note in created if id(note) not in held]
    # Some searches must have displaced results, or the test checks nothing.
    assert released
    assert all(note._is_disposed() for note in released)
    assert not any(note._is_disposed() for note in vm.results)
    vm.dispose()
    assert all(note._is_disposed() for note in created)


async def test_global_search_vm_loads_more_for_the_term_of_the_loaded_pages() -> None:
    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)

    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    # Edit the term without a search, then ask for the next page. Only a
    # search() request refreshes, so the edit starts no refresh (#1468).
    vm.search_term = "plan"
    await vm.load_more_command.execute_async()
    await _settle(vm)

    assert repo.searches == [("review", None), ("review", "1")]
    loaded = vm.results
    assert len(loaded) == 2
    assert all(_matches(note, "review") for note in loaded)
    vm.dispose()


async def test_global_search_vm_runs_a_search_requested_during_a_refresh() -> None:
    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)

    vm.search_term = "review"
    repo.hold()
    vm.search()
    assert vm.refresh_command.is_executing
    # The request for the new term arrives while the refresh is held.
    vm.search_term = "plan"
    vm.search()
    repo.release()
    await _settle(vm)

    results = vm.results
    assert results
    assert all(_matches(note, "plan") for note in results)
    assert repo.searches[-1] == ("plan", None)
    vm.dispose()


async def test_global_search_vm_ends_on_current_term_after_load_more_during_refresh() -> None:
    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)

    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    repo.hold()
    vm.search_term = "plan"
    vm.search()
    assert vm.refresh_command.is_executing
    vm.load_more_command.execute()
    repo.release()
    await _settle(vm)

    results = vm.results
    ids = [note.model.id for note in results]
    shared_terms = [t for t in ("review", "plan") if all(_matches(n, t) for n in results)]
    assert results
    assert shared_terms, f"results {ids} mix two terms"
    assert shared_terms == ["plan"], f"results {ids}"
    vm.dispose()


async def test_global_search_vm_ends_on_current_term_after_load_more_then_search() -> None:
    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)

    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    # The load is admitted first. Its task starts after the search began.
    vm.load_more_command.execute()
    vm.search_term = "plan"
    vm.search()
    await _settle(vm)

    results = vm.results
    ids = [note.model.id for note in results]
    assert results
    assert all(_matches(note, "plan") for note in results), f"results {ids}"
    vm.dispose()


async def test_global_search_vm_drops_old_term_pages_when_a_new_first_page_matches() -> None:
    repo = _HeldSearchRepository()
    vm = _build_global_search(repo)

    await vm.refresh_command.execute_async()
    await vm.load_more_command.execute_async()
    assert [note.model.id for note in vm.results] == ["note-01", "note-02"]
    # The first "review" page is note-01 again, the head of the loaded pages.
    vm.search_term = "review"
    await vm.refresh_command.execute_async()
    await _settle(vm)
    await vm.load_more_command.execute_async()
    await _settle(vm)

    assert repo.searches[-2:] == [("review", None), ("review", "1")]
    assert len(vm.results) == 2
    assert all(_matches(note, "review") for note in vm.results)
    vm.dispose()


async def test_page_is_clamped_when_the_filtered_list_shrinks() -> None:
    import asyncio

    from reactivex.scheduler import ImmediateScheduler
    from vmx import MessageHub, RxDispatcher

    from notes_showcase.models.in_memory_repository import InMemoryNoteRepository
    from notes_showcase.models.seed import build_seed
    from notes_showcase.viewmodels.workspace_vm import WorkspaceVM

    class _Approve:
        async def confirm(self, message: str, title: str | None = None) -> bool:
            return True

    repo = InMemoryNoteRepository(
        build_seed(),
        load_all_delay=0.0,
        load_notes_delay=0.0,
        save_note_delay=0.0,
        add_notebook_delay=0.0,
        export_delay=0.0,
        delete_note_delay=0.0,
    )
    workspace = (
        WorkspaceVM.builder()
        .name("w")
        .repository(repo)
        .message_hub(MessageHub())
        .dispatcher(RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler()))
        .build()
    )
    await workspace.construct_async()
    notes = workspace.notes_view
    notes.dialog_service = _Approve()  # type: ignore[assignment]
    reviews = next(n for n in workspace.notebooks_root.roots if n.model.id == "nb-reviews")
    workspace.notebooks_root.current = reviews
    await asyncio.sleep(0.05)
    notes.move_to_last_page()
    assert notes.current_page_index == 1

    for note in list(notes.visible_items):
        await note.delete_command.execute_async()

    assert notes.current_page_index == 0
    assert notes.page_label.value == "Page 1 of 1"
    assert notes.visible_items


async def test_closing_a_note_that_is_not_current_keeps_the_selection() -> None:
    vm = _build()
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    first, second = vm.inner[0], vm.inner[1]
    vm.current = first

    second.close_command.execute()

    assert vm.current is first


async def test_starred_filter_search_and_paging_never_change_current() -> None:
    # ADR-0201 §2.1: a refilter or a page change never changes ``current``;
    # the note is on the visible page again once it matches.
    vm = _build(page_size=2)
    vm.construct()
    await vm.bind_to_async("nb-reviews")
    note = next(n for n in vm.inner if not n.model.starred)
    vm.current = note

    vm.show_starred_only = True
    assert note not in vm.visible_items
    assert vm.current is note
    vm.show_starred_only = False

    vm.search_term = "no-note-matches-this-term"
    assert vm.visible_items == []
    assert vm.current is note
    vm.search_term = ""

    vm.move_to_last_page()
    assert note not in vm.visible_items
    assert vm.current is note
    vm.move_to_first_page()

    assert vm.current is note
    assert note in vm.visible_items


# ── One search rule across flavors (#1330) ─────────────────────────────────
# Note A is "Auth migration plan" (tags security, q2) and note B is "Standup
# notes" (no tags), with their seed bodies. The term is trimmed, an empty term
# matches every note, and a note matches when its title, its body or one tag
# contains the term, ignoring case.
_SEARCH_RULE_CASES = [
    ("plan ", ["Auth migration plan"]),
    ("  ", ["Auth migration plan", "Standup notes"]),
    ("notes (seed", []),
]


def _search_rule_repo() -> InMemoryNoteRepository:
    import dataclasses

    notebooks, notes = build_seed()
    picked = [
        dataclasses.replace(note, notebook_id="nb-reviews")
        for note in notes
        if note.id in ("note-02", "note-08")
    ]
    return InMemoryNoteRepository((notebooks, picked), load_all_delay=0.0, load_notes_delay=0.0)


@pytest.mark.parametrize(("query", "expected"), _SEARCH_RULE_CASES)
async def test_notes_list_search_uses_the_shared_rule(query: str, expected: list[str]) -> None:
    hub = MessageHub[Message]()
    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = (
        NotesViewVM.builder()
        .name("notes")
        .services(hub, dispatcher)
        .repository(_search_rule_repo())
        .search_debounce_seconds(0.0)
        .build()
    )
    vm.construct()
    await vm.bind_to_async("nb-reviews")

    vm.search_term = query

    assert [n.title for n in vm.filtered_items] == expected
    vm.dispose()


@pytest.mark.parametrize(("query", "expected"), _SEARCH_RULE_CASES)
async def test_global_search_uses_the_shared_rule(query: str, expected: list[str]) -> None:
    from notes_showcase.viewmodels.global_search_vm import GlobalSearchVM

    dispatcher = RxDispatcher(foreground=ImmediateScheduler(), background=ImmediateScheduler())
    vm = (
        GlobalSearchVM.builder()
        .name("global-search")
        .services(MessageHub[Message](), dispatcher)
        .repository(_search_rule_repo())
        .page_size(5)
        .build()
    )

    vm.search_term = query
    await vm.refresh_command.execute_async()

    assert [n.title for n in vm.results] == expected
    vm.dispose()
