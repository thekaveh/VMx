"""NotesViewVM — paged, searchable, filterable list of notes.

VMx-API adaptation: the spec calls for ``PagedComposition[NoteVM]`` as a base
class, but :class:`vmx.PagedComposition` is a read-only decorator, not a
subclass-able VM. Composition instead:

* store: :class:`vmx.CompositeVM` ``[NoteVM]``, built with auto-construct on
  add. It is a member of this VM and owns the selection (``current``).
* visible notes: :class:`vmx.FilteredCompositeVM` over the store. Its
  predicate is the starred flag, then the custom filter, then the search term.
* paged view: :class:`vmx.PagedComposition` over the visible notes.
* search: :class:`vmx.SearchableState` (debounced 150 ms).
* notes load: one :class:`vmx.AsyncResourceVM` of :class:`NotebookNotes`
  (spec/23). A newer bind cancels an older load.
"""

from __future__ import annotations

import asyncio
import dataclasses
from collections.abc import Awaitable, Callable
from typing import cast

from reactivex.abc import SchedulerBase
from reactivex.scheduler import ImmediateScheduler, TimeoutScheduler
from reactivex.scheduler.eventloop import AsyncIOThreadSafeScheduler
from vmx import (
    AsyncResourceReady,
    AsyncResourceStatus,
    AsyncResourceVM,
    ComponentVM,
    CompositeVM,
    ConstructionStatus,
    DerivedProperty,
    Filterable,
    FilteredCompositeVM,
    IReconstructable,
    ISearchable,
    MessageHub,
    MessageHubProto,
    Pageable,
    PagedComposition,
    RelayCommand,
    RxDispatcher,
    SearchableState,
    from_sources,
)
from vmx.messages.protocols import Message
from vmx.notifications import INotificationHub
from vmx.services.dispatcher import Dispatcher

from notes_showcase.models.note_model import NoteModel, note_matches
from notes_showcase.models.note_repository import INoteRepository
from notes_showcase.viewmodels.dialog_service import IDialogService
from notes_showcase.viewmodels.note_vm import NoteVM

_DEFAULT_PAGE_SIZE = 5
_DEFAULT_SEARCH_DEBOUNCE_S = 0.150


def default_timer_scheduler(dispatcher: Dispatcher) -> SchedulerBase:
    """Pick a scheduler whose timed actions run on the host's thread.

    Resolution order:

    1. a timer-capable dispatcher foreground (e.g. ``RxDispatcher.asyncio``
       in the NiceGUI host) → that scheduler, so results land on the UI loop;
    2. a running asyncio loop (the Textual host builds the workspace inside
       ``asyncio.run``) → a scheduler bound to that loop, so timer actions
       run on the loop thread that owns the widgets (#1642);
    3. otherwise → ``TimeoutScheduler`` (threaded timer, loop-less hosts).
    """
    foreground = dispatcher.foreground
    if not isinstance(foreground, ImmediateScheduler):
        return foreground
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        return TimeoutScheduler()
    return AsyncIOThreadSafeScheduler(loop)


@dataclasses.dataclass(frozen=True)
class NotebookNotes:
    """The notes that one notebook load produced: the value of the notes resource."""

    notebook_id: str
    notes: tuple[NoteModel, ...]


def default_search_scheduler(dispatcher: Dispatcher, debounce_seconds: float) -> SchedulerBase:
    """Pick a scheduler that can actually run a ``debounce_seconds`` timer.

    ``ImmediateScheduler`` cannot wait: a positive debounce on it raises
    ``WouldBlockException``, which silently terminates the search pipeline
    (search then never filters). With no debounce it returns
    ``ImmediateScheduler`` and the timer is never used; otherwise it returns
    :func:`default_timer_scheduler`.

    Tests that need deterministic timing inject a ``TestScheduler`` instead.
    """
    if debounce_seconds <= 0:
        return ImmediateScheduler()
    return default_timer_scheduler(dispatcher)


class NotesViewVM(
    ComponentVM,
    Pageable,
    ISearchable,
    IReconstructable,
):
    """Centre-pane VM for browsing/searching notes within a notebook."""

    def __init__(
        self,
        *,
        name: str,
        hint: str,
        hub: MessageHubProto[Message],
        dispatcher: Dispatcher,
        repository: INoteRepository,
        page_size: int = _DEFAULT_PAGE_SIZE,
        search_debounce_seconds: float = _DEFAULT_SEARCH_DEBOUNCE_S,
        search_scheduler: SchedulerBase | None = None,
        dialog_service: IDialogService | None = None,
        notification_hub: INotificationHub | None = None,
        save_note: Callable[[NoteVM], Awaitable[None]] | None = None,
    ) -> None:
        super().__init__(name=name, hint=hint, hub=hub, dispatcher=dispatcher)
        self._repo = repository
        # ADR-0201 §2.3: the host (WorkspaceVM) may route a note's Save through
        # the editor. Without a hook, Save persists the note's stored model.
        self._save_note_hook = save_note
        self._dialog_service = dialog_service
        self._notification_hub = notification_hub
        self._search_scheduler = search_scheduler or default_search_scheduler(
            dispatcher, search_debounce_seconds
        )

        self._show_starred_only: bool = False
        self._filter: Callable[[NoteVM], bool] | None = None
        self._bound_notebook_id: str | None = None

        # Store: the notes are children of this composite, which owns the
        # selection. It is constructed and destructed with this VM (the hooks
        # below), and auto-construct covers the notes added after that. It is
        # owned, not a member: a member is disposed before this VM's dispose
        # hook, which must still clear the store (see _on_dispose).
        self._inner: CompositeVM[NoteVM] = self._own(
            CompositeVM.builder()
            .name(f"{name}-notes")
            .services(hub, dispatcher)
            .children(lambda: ())
            .auto_construct_on_add(True)
            .build()
        )
        # Visible notes: the store filtered by the starred flag, the custom
        # filter and the search term. It never reads or writes the selection.
        self._view: FilteredCompositeVM[NoteVM] = self._own(
            FilteredCompositeVM(self._inner, predicate=self._build_predicate())
        )
        self._paged: PagedComposition[NoteVM] = PagedComposition(
            self._view,
            page_size=page_size,
        )
        # Re-broadcast paged property changes through our own hub.
        self._paged.on_property_changed.subscribe(on_next=self._on_paged_changed)
        # The notebook of the newest bind request. The notes load reads it when
        # it starts; a newer bind cancels an older load (spec/23 §6), so the
        # latest selection wins.
        self._requested_notebook_id: str | None = None
        # The notes last installed in the items. A load result that is already
        # installed is not applied again, which would dispose the live notes.
        self._applied_notes: NotebookNotes | None = None
        # Owned: disposed with this VM, and cancelled on destruct and dispose.
        self._notes_load: AsyncResourceVM[NotebookNotes] = self._own(
            AsyncResourceVM(
                name=f"{name}:notes-load",
                loader=self._load_requested_notes,
                hub=hub,
                dispatcher=dispatcher,
            )
        )
        self._notes_load_changed = self._own(
            self._notes_load.property_changed.subscribe(on_next=self._on_notes_load_changed)
        )
        # Edge-case backfill (readonly notebook gating): mirrors the readonly
        # flag of the currently-bound notebook. Set by the WorkspaceVM when
        # the user changes notebook selection; consulted by
        # CapabilityActionsVM.add_note_command.can_execute.
        self._current_notebook_is_readonly: bool = False

        # Derived properties (replayed via a self-subject so derived recomputes
        # are triggered explicitly by `_on_view_changed` even when no source
        # identity changed). Must be initialised BEFORE SearchableState below,
        # which refreshes the view synchronously during subscribe.
        from reactivex.subject import BehaviorSubject

        self._self_subject: BehaviorSubject[NotesViewVM] = BehaviorSubject(self)
        self._is_empty: DerivedProperty[bool] = from_sources(
            self._self_subject,
            transform=lambda nv: cast(NotesViewVM, nv)._view.visible_count == 0,
        )
        self._page_label: DerivedProperty[str] = from_sources(
            self._self_subject,
            transform=lambda nv: cast(NotesViewVM, nv)._build_page_label(),
        )
        # Each projection recompute re-notifies the derived state.
        self._view_changed = self._own(
            self._view.on_changed.subscribe(on_next=lambda _: self._on_view_changed())
        )

        self._search: SearchableState[NoteVM] = SearchableState(
            items=lambda: list(self._inner),
            predicate=lambda note, term: note_matches(note.model, term),
            debounce_seconds=search_debounce_seconds,
            scheduler=self._search_scheduler,
        )
        # Re-run the view on every debounced term update.
        self._search.filtered.subscribe(on_next=lambda _: self._refresh_view())
        # The selection lives in the store; re-publish its "current" change here.
        self._selection_changed = self._own(
            self._inner.property_changed.subscribe(on_next=self._on_inner_property_changed)
        )

    # ── Convenience hub accessor ───────────────────────────────────────────
    @property
    def inner(self) -> CompositeVM[NoteVM]:
        return self._inner

    @property
    def filtered_items(self) -> list[NoteVM]:
        return list(self._view.visible)

    @property
    def visible_items(self) -> list[NoteVM]:
        return list(self._paged.items)

    @property
    def bound_notebook_id(self) -> str | None:
        return self._bound_notebook_id

    @property
    def notes_load_status(self) -> AsyncResourceStatus:
        """Status of the notes load: Idle, Loading, Ready or Error."""
        return self._notes_load.state.status

    @property
    def notes_status_text(self) -> str:
        """Status line for the notes list: loading, a load failure, or empty."""
        status = self._notes_load.state.status
        if status is AsyncResourceStatus.LOADING:
            return "Loading notes…"
        if status is AsyncResourceStatus.ERROR:
            return "Could not load notes."
        return ""

    @property
    def current_notebook_is_readonly(self) -> bool:
        """Readonly flag of the currently-bound notebook.

        Set by the host (e.g. :class:`WorkspaceVM`) on notebook selection.
        :class:`CapabilityActionsVM.add_note_command` consults this so the
        bar disables *Add Note* for readonly notebooks.
        """
        return self._current_notebook_is_readonly

    @current_notebook_is_readonly.setter
    def current_notebook_is_readonly(self, value: bool) -> None:
        if self._current_notebook_is_readonly == value:
            return
        self._current_notebook_is_readonly = value
        self._notify_property_changed("current_notebook_is_readonly")

    @property
    def dialog_service(self) -> IDialogService | None:
        """Dialog service used for delete confirmation (late-bindable)."""
        return self._dialog_service

    @dialog_service.setter
    def dialog_service(self, value: IDialogService | None) -> None:
        self._dialog_service = value

    @property
    def is_empty(self) -> DerivedProperty[bool]:
        return self._is_empty

    @property
    def page_label(self) -> DerivedProperty[str]:
        return self._page_label

    @property
    def current(self) -> NoteVM | None:
        return self._inner.current

    @current.setter
    def current(self, value: NoteVM | None) -> None:
        self._inner.current = value

    # ── ISearchable ────────────────────────────────────────────────────────
    @property
    def search_term(self) -> str:
        return self._search.search_term

    @search_term.setter
    def search_term(self, value: str) -> None:
        # Publish only when SearchableState's effective term changes: a
        # same-value write (a two-way binding echoing back) or a write after
        # dispose leaves the term as it was and publishes nothing. Other
        # pages bound to a shared workspace follow the term from this change.
        previous = self._search.search_term
        self._search.search_term = value
        if self._search.search_term != previous:
            self._notify_property_changed("search_term")

    def can_search(self) -> bool:
        return self._search.can_search()

    def search(self) -> None:
        self._search.search()

    # ── IFilterable[NoteVM] (registered below to avoid Generic MRO conflict) ──
    @property
    def filter(self) -> Callable[[NoteVM], bool] | None:
        return self._filter

    @filter.setter
    def filter(self, value: Callable[[NoteVM], bool] | None) -> None:
        if value is self._filter:
            return
        self._filter = value
        self._refresh_view()

    def can_filter(self) -> bool:
        return self._status == ConstructionStatus.CONSTRUCTED

    @property
    def show_starred_only(self) -> bool:
        return self._show_starred_only

    @show_starred_only.setter
    def show_starred_only(self, value: bool) -> None:
        if self._show_starred_only == value:
            return
        self._show_starred_only = value
        self._notify_property_changed("show_starred_only")
        self._refresh_view()

    # ── Pageable ───────────────────────────────────────────────────────────
    @property
    def page_size(self) -> int:
        return self._paged.page_size

    @page_size.setter
    def page_size(self, value: int) -> None:
        self._paged.page_size = value

    @property
    def current_page_index(self) -> int:
        return self._paged.current_page_index

    @current_page_index.setter
    def current_page_index(self, value: int) -> None:
        self._paged.current_page_index = value

    @property
    def page_count(self) -> int:
        return self._paged.page_count

    @property
    def is_paging_enabled(self) -> bool:
        return self._paged.is_paging_enabled

    def move_to_first_page(self) -> None:
        self._paged.move_to_first_page()

    def move_to_previous_page(self) -> None:
        self._paged.move_to_previous_page()

    def move_to_next_page(self) -> None:
        self._paged.move_to_next_page()

    def move_to_last_page(self) -> None:
        self._paged.move_to_last_page()

    # The pager owns these commands and disposes them with itself.
    @property
    def move_to_first_page_command(self) -> RelayCommand:
        return self._paged.move_to_first_page_command

    @property
    def move_to_previous_page_command(self) -> RelayCommand:
        return self._paged.move_to_previous_page_command

    @property
    def move_to_next_page_command(self) -> RelayCommand:
        return self._paged.move_to_next_page_command

    @property
    def move_to_last_page_command(self) -> RelayCommand:
        return self._paged.move_to_last_page_command

    # ── Bind-to (async fetch) ──────────────────────────────────────────────
    async def bind_to_async(self, notebook_id: str) -> None:
        """Load the notes of *notebook_id* and show them, unless a newer bind supersedes.

        The load is the notes :class:`vmx.AsyncResourceVM` (spec/23). A newer
        bind cancels it, so the latest selection wins. A failed load clears the
        items and :attr:`bound_notebook_id`, and sets :attr:`notes_load_status`
        to ``Error``. The call returns after the items change.
        """
        self._requested_notebook_id = notebook_id
        await self._notes_load.refresh()
        self._commit_loaded_notes()

    async def _load_requested_notes(self) -> NotebookNotes:
        # Zero-argument loader. bind_to_async sets the id just before it starts
        # the load, and a newer bind cancels a load that has not yet begun.
        notebook_id = self._requested_notebook_id
        assert notebook_id is not None
        notes = await self._repo.load_notes(notebook_id)
        return NotebookNotes(notebook_id, tuple(notes))

    def _commit_loaded_notes(self) -> None:
        # Install only the newest successful load for the requested notebook,
        # and each loaded value once. A failed load clears the list.
        if self.status is not ConstructionStatus.CONSTRUCTED:
            return
        state = self._notes_load.state
        if state.status is AsyncResourceStatus.ERROR:
            if self._bound_notebook_id is not None or self._inner.count > 0:
                self._replace_items([])
                self._bound_notebook_id = None
                self._applied_notes = None
            return
        if not isinstance(state, AsyncResourceReady):
            return
        loaded = state.value
        if loaded.notebook_id != self._requested_notebook_id or loaded is self._applied_notes:
            return
        self._applied_notes = loaded
        self._bound_notebook_id = loaded.notebook_id
        self._replace_items(list(loaded.notes))

    def _replace_items(self, notes: list[NoteModel]) -> None:
        # A clear does not dispose a child: copy the previous notes, clear the
        # store (which also clears the selection), then dispose each copy.
        previous = list(self._inner)
        with self._inner.batch_update():
            self._inner.clear()
            for n in notes:
                # Read the dialog service at confirm time, not at NoteVM
                # build time: the composition root late-binds the real
                # TextualDialogService after the App exists, and a
                # default-arg capture here froze the boot NullDialogService
                # (confirm -> False) into every NoteVM, making deletion
                # impossible (runtime behavior). A still-unbound
                # service falls back to proceed-unconfirmed, matching the
                # behavior when no service was attached at all.
                async def _confirm(_vm: NoteVM) -> bool:
                    ds = self._dialog_service
                    if ds is None:
                        return True
                    return await ds.confirm(
                        f"Delete “{_vm.title}”?",
                        title="Delete note",
                    )

                vm = NoteVM(
                    name=f"note:{n.id}",
                    hub=self.hub,
                    dispatcher=self._dispatcher,
                    model=n,
                    on_close=self._close_note,
                    on_delete=self._delete_note,
                    on_save=self._save_note,
                    confirm_delete=_confirm,
                    notification_hub=self._notification_hub,
                )
                self._inner.append(vm)
        for prev in previous:
            prev.dispose()
        self._paged.move_to_first_page()

    def refresh_note(self, note: NoteModel) -> None:
        """Refresh the list row for *note* after an external update (save).

        Re-seats the persisted model into the matching :class:`NoteVM` and
        re-runs the combined filter so row labels, the starred filter, and
        search results reflect the saved values (rows otherwise kept their
        construction-time title/star).
        """
        for vm in self._inner:
            if vm.model.id == note.id:
                vm.model = note
                break
        else:
            return
        self._refresh_view()

    def _clear_current(self) -> None:
        self.current = None

    async def _delete_note(self, note: NoteVM) -> None:
        """Persist the deletion before mutating the live list mirror."""
        await self._repo.delete_note(note.model.id)
        # The store clears the selection when the removed note is current. A
        # removal does not dispose the note, so dispose it after the removal.
        self._inner.remove(note)
        note.dispose()

    async def _save_note(self, note: NoteVM) -> None:
        """Persist ``note`` and surface repository failure through the command.

        Uses the host's save hook when one is set (ADR-0201 §2.3).
        """
        if self._save_note_hook is not None:
            await self._save_note_hook(note)
            return
        await self._repo.save_note(note.model)

    def _close_note(self, closed: NoteVM) -> None:
        # Closing a note clears the selection only when that note is current,
        # as in the other flavors.
        if self.current is closed:
            self._clear_current()

    # ── Combined filter pipeline ───────────────────────────────────────────
    def _build_predicate(self) -> Callable[[NoteVM], bool]:
        """Visibility rule of the view: starred flag, custom filter, then term.

        Read at each refresh, so the starred flag, the filter and the search
        term take effect when the view is refreshed.
        """

        def visible(note: NoteVM) -> bool:
            if self._show_starred_only and not note.model.starred:
                return False
            if self._filter is not None and not self._filter(note):
                return False
            return note_matches(note.model, self._search.search_term)

        return visible

    def _refresh_view(self) -> None:
        # Reruns the predicate. The selection is never read or changed here
        # (ADR-0201 §2.1); the pager re-clamps its page on the view's reset.
        self._view.refresh()

    def _on_view_changed(self) -> None:
        # Re-push self into the subject so DerivedProperties recompute.
        self._self_subject.on_next(self)
        self._notify_property_changed("filtered_items")
        self._notify_property_changed("is_empty")
        self._notify_property_changed("visible_items")
        self._notify_property_changed("page_label")

    def _on_inner_property_changed(self, property_name: str) -> None:
        # The store publishes the selection change; this VM re-publishes it.
        if property_name == "current":
            self._notify_property_changed("current")

    def _on_notes_load_changed(self, property_name: str) -> None:
        # Every notes-load transition publishes "state"; the status and its text derive from it.
        if property_name == "state":
            self._notify_property_changed("notes_load_status")
            self._notify_property_changed("notes_status_text")

    def _build_page_label(self) -> str:
        pages = max(1, self._paged.page_count)
        return f"Page {self._paged.current_page_index + 1} of {pages}"

    def _on_paged_changed(self, property_name: str) -> None:
        self._notify_property_changed(property_name)
        if property_name in {"current_page_index", "page_count", "page_size"}:
            # Push a fresh self emission so derived "page_label" recomputes.
            self._self_subject.on_next(self)
            self._notify_property_changed("page_label")
            self._notify_property_changed("visible_items")

    # ── Lifecycle override ─────────────────────────────────────────────────
    def _release_children(self) -> None:
        # A clear does not dispose a child: copy, clear, then dispose each copy.
        previous = list(self._inner)
        self._inner.clear()
        for prev in previous:
            prev.dispose()
        self._bound_notebook_id = None
        self._applied_notes = None

    def _on_construct(self) -> None:
        self._complete_lifecycle_hook_after(
            self._transition_children([self._inner], construct=True)
        )
        super()._on_construct()

    def _on_destruct(self) -> None:
        # Cancel a load still in flight so it cannot repopulate this VM.
        self._notes_load.cancel()
        self._release_children()
        self._complete_lifecycle_hook_after(
            self._transition_children([self._inner], construct=False)
        )
        super()._on_destruct()

    def _on_dispose(self) -> None:
        # Cancel a load still in flight so it cannot repopulate this VM.
        self._notes_load.cancel()
        self._release_children()
        # kept in the hook: children, paged and search release in this order.
        self._paged.dispose()
        self._search.dispose()
        self._is_empty.dispose()
        self._page_label.dispose()
        self._self_subject.on_completed()
        self._self_subject.dispose()
        super()._on_dispose()

    # ── Builder entry-point ────────────────────────────────────────────────
    @staticmethod
    def builder() -> NotesViewVMBuilder:  # type: ignore[override]
        # Narrows ComponentVM.builder() to the showcase NotesViewVMBuilder.
        return NotesViewVMBuilder()


# Filterable is Generic[T] — register at class level to avoid MRO conflict.
Filterable.register(NotesViewVM)


@dataclasses.dataclass(frozen=True, slots=True)
class NotesViewVMBuilder:
    """Immutable fluent builder for :class:`NotesViewVM`."""

    _name: str | None = None
    _hint: str = ""
    _hub: MessageHubProto[Message] | None = None
    _dispatcher: Dispatcher | None = None
    _repo: INoteRepository | None = None
    _page_size: int = _DEFAULT_PAGE_SIZE
    _search_debounce_seconds: float = _DEFAULT_SEARCH_DEBOUNCE_S
    _search_scheduler: SchedulerBase | None = None
    _dialog_service: IDialogService | None = None
    _notification_hub: INotificationHub | None = None
    _save_note: Callable[[NoteVM], Awaitable[None]] | None = None

    def name(self, value: str) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _name=value)

    def hint(self, value: str) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _hint=value)

    def services(self, hub: MessageHubProto[Message], dispatcher: Dispatcher) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _hub=hub, _dispatcher=dispatcher)

    def repository(self, repo: INoteRepository) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _repo=repo)

    def page_size(self, value: int) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _page_size=value)

    def search_debounce_seconds(self, value: float) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _search_debounce_seconds=value)

    def search_scheduler(self, scheduler: SchedulerBase) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _search_scheduler=scheduler)

    def dialog_service(self, service: IDialogService) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _dialog_service=service)

    def notification_hub(self, nh: INotificationHub) -> NotesViewVMBuilder:
        return dataclasses.replace(self, _notification_hub=nh)

    def save_note(self, handler: Callable[[NoteVM], Awaitable[None]]) -> NotesViewVMBuilder:
        """Set the handler that a note's Save runs (ADR-0201 §2.3).

        Without one, Save persists the note's stored model.
        """
        return dataclasses.replace(self, _save_note=handler)

    def build(self) -> NotesViewVM:
        if self._name is None:
            raise ValueError("name is required")
        if self._repo is None:
            raise ValueError("repository is required")
        hub = self._hub if self._hub is not None else MessageHub[Message]()
        dispatcher = self._dispatcher if self._dispatcher is not None else RxDispatcher.immediate()
        return NotesViewVM(
            name=self._name,
            hint=self._hint,
            hub=hub,
            dispatcher=dispatcher,
            repository=self._repo,
            page_size=self._page_size,
            search_debounce_seconds=self._search_debounce_seconds,
            search_scheduler=self._search_scheduler,
            dialog_service=self._dialog_service,
            notification_hub=self._notification_hub,
            save_note=self._save_note,
        )
