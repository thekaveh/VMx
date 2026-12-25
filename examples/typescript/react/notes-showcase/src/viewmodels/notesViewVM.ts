/**
 * NotesViewVM — centre pane: paged, searchable, filterable list of notes.
 *
 * Internal pipeline (mirrors the C# / Python / Swift flavors; `PagedComposition`
 * is a sealed read-only decorator, so we compose rather than subclass):
 *   store           = `CompositeVM<NoteVM>` with auto-construct on add; owns the
 *                     notes and the selection (`current`, ADR-0201 §2.1)
 *   visible notes   = `FilteredCompositeVM<NoteVM>` over the store: starred flag,
 *                     then the custom filter, then the search term
 *   paged view      = `PagedComposition<NoteVM>` over the visible notes
 *   search          = `SearchableState<NoteVM>` (debounced 150 ms); each emission
 *                     re-runs the view
 *
 * `bindToAsync(notebookId)` loads through `#notesLoad`, an `AsyncResourceVM`
 * (spec 23): a newer bind supersedes an older load, and only the current load
 * commits its notes.
 */
import {
  asyncScheduler,
  BehaviorSubject,
  map,
  type SchedulerLike,
} from "rxjs";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  CompositeVM,
  ConstructionStatus,
  declareCapabilities,
  DerivedProperty,
  FilteredCompositeVM,
  PagedComposition,
  SearchableState,
  ViewModelType,
  type ICommand,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";
import { type INotificationHub } from "@thekaveh/vmx/notifications";

import { type NoteModel, noteMatches } from "../models/noteModel.js";
import type { INoteRepository } from "../models/noteRepository.js";
import { type IDialogService } from "./dialogService.js";
import { NoteVM } from "./noteVM.js";

const SENTINEL = Symbol("not-set");

/** Persists a note for its save command (ADR-0201 §2.3). */
export type SaveNoteHandler = (vm: NoteVM) => Promise<void>;

/** The notes one notebook's load produced, tagged with the notebook they belong to. */
export interface NotebookNotes {
  readonly notebookId: string;
  readonly notes: readonly NoteModel[];
}

export class NotesViewVM extends ComponentVMBase {
  readonly #repo: INoteRepository;
  readonly #dialogService: IDialogService | null;
  readonly #notificationHub: INotificationHub | null;
  readonly #saveNote: SaveNoteHandler | null;
  readonly #inner: CompositeVM<NoteVM>;
  readonly #view: FilteredCompositeVM<NoteVM>;
  readonly #paged: PagedComposition<NoteVM>;
  readonly #search: SearchableState<NoteVM>;
  readonly #stateSubject: BehaviorSubject<void> = new BehaviorSubject<void>(undefined);
  readonly #isEmptyDerived: DerivedProperty<boolean>;
  readonly #pageLabelDerived: DerivedProperty<string>;
  /** Holds the notes load: latest start wins, and a failed load is `Error`. */
  readonly #notesLoad: AsyncResourceVM<NotebookNotes>;

  #showStarredOnly = false;
  #filter: ((vm: NoteVM) => boolean) | null = null;
  #requestedNotebookId: string | null = null;
  /** The value last committed to the items; a bind that sees it again does nothing. */
  #appliedNotes: NotebookNotes | null = null;
  #boundNotebookId: string | null = null;
  // Edge-case backfill (readonly notebook gating): mirrors the readonly
  // flag of the currently-bound notebook. The host (`WorkspaceVM`) sets
  // this when the user changes notebook selection; `CapabilityActionsVM`
  // consults it to gate `addNoteCommand.canExecute`.
  #currentNotebookIsReadonly = false;

  constructor(opts: {
    name: string;
    hint: string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    repository: INoteRepository;
    pageSize: number;
    searchDebounceMs: number;
    searchScheduler?: SchedulerLike;
    dialogService?: IDialogService | null;
    notificationHub?: INotificationHub | null;
    saveNote?: SaveNoteHandler | null;
  }) {
    super({
      name: opts.name,
      hint: opts.hint,
      hub: opts.hub,
      dispatcher: opts.dispatcher,
    });
    this.#repo = opts.repository;
    this.#dialogService = opts.dialogService ?? null;
    this.#notificationHub = opts.notificationHub ?? null;
    this.#saveNote = opts.saveNote ?? null;
    this.own(() => this.#stateSubject.complete());
    declareCapabilities(
      this,
      "IPageable",
      "IFilterable",
      "ISearchable",
      "IReconstructable",
    );

    // The store is owned, not a member: a member is disposed before `_onDispose`,
    // and a disposed composite refuses `clear()`, so `_onDispose` could not empty it.
    this.#inner = this.own(
      CompositeVM.builder<NoteVM>()
        .name(`${opts.name}:notes`)
        .services(this._hub, this._dispatcher)
        .children(() => [])
        .autoConstructOnAdd(true)
        .build(),
    );
    this.#search = new SearchableState<NoteVM>({
      items: () => this.#inner.snapshot(),
      // The term match is the view's predicate too; this stream re-runs the view
      // on each debounced term.
      predicate: (n, term) => noteMatches(n.model, term),
      debounceMs: opts.searchDebounceMs,
      scheduler: opts.searchScheduler ?? asyncScheduler,
    });
    this.own(this.#search);
    this.#view = this.own(
      new FilteredCompositeVM<NoteVM>(this.#inner, { predicate: (vm) => this.#isVisible(vm) }),
    );
    this.own(this.#view.changed.subscribe(() => this.#onViewChanged()));
    // Subscribed after the view exists: `filtered` is a BehaviorSubject, so it
    // calls back once at once, before the view has been assigned otherwise.
    this.#search.filtered.subscribe(() => this.#refreshView());
    this.own(
      this.#inner.propertyChanged.subscribe((name) => {
        if (name === "current") this._notifyPropertyChanged("current");
      }),
    );
    // Reads the requested id when each load starts, so the newest bind's id is used.
    this.#notesLoad = this.own(
      new AsyncResourceVM<NotebookNotes>({
        name: `${opts.name}:notes-load`,
        loader: async () => {
          const notebookId = this.#requestedNotebookId;
          if (notebookId === null) throw new Error("no notebook was requested");
          return { notebookId, notes: await this.#repo.loadNotes(notebookId) };
        },
        hub: this._hub,
        dispatcher: this._dispatcher,
      }),
    );
    this.own(
      this.#notesLoad.propertyChanged.subscribe((name) => {
        if (name !== "state") return;
        this._notifyPropertyChanged("notesLoadStatus");
        this._notifyPropertyChanged("notesStatusText");
      }),
    );
    this.#paged = new PagedComposition<NoteVM>(this.#view, opts.pageSize);
    this.own(this.#paged);
    this.#paged.propertyChanged.subscribe((name) => {
      this._notifyPropertyChanged(name);
      if (name === "currentPageIndex" || name === "pageCount" || name === "pageSize") {
        this._notifyPropertyChanged("pageLabel");
        this._notifyPropertyChanged("visibleItems");
        // pageLabelDerived reads #stateSubject, not propertyChanged; without
        // this push a plain page move left "Page 1 of 2" stale on screen.
        this.#stateSubject.next();
      }
    });

    this.#isEmptyDerived = new DerivedProperty<boolean>(
      this.#stateSubject.asObservable().pipe(map(() => this.#view.visibleCount === 0)),
      null,
      null,
    );
    this.#pageLabelDerived = new DerivedProperty<string>(
      this.#stateSubject.asObservable().pipe(
        map(() => {
          const count = Math.max(1, this.pageCount);
          return `Page ${this.currentPageIndex + 1} of ${count}`;
        }),
      ),
      null,
      null,
    );
    this.own(this.#isEmptyDerived);
    this.own(this.#pageLabelDerived);
    // DerivedProperty caches first value; ensure subscribers see initial state.
    this.#stateSubject.next();
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get inner(): readonly NoteVM[] {
    return this.#inner.snapshot();
  }

  get filteredItems(): readonly NoteVM[] {
    return this.#view.visible;
  }

  get visibleItems(): readonly NoteVM[] {
    return this.#paged.items;
  }

  get count(): number {
    return this.#view.visibleCount;
  }

  // ── ISearchable ──────────────────────────────────────────────────────────

  get searchTerm(): string {
    return this.#search.searchTerm;
  }

  set searchTerm(value: string) {
    if (this.#search.searchTerm === value) return;
    this.#search.searchTerm = value;
    this._notifyPropertyChanged("searchTerm");
  }

  canSearch(): boolean {
    return this.#search.canSearch();
  }

  search(): void {
    this.#search.search();
  }

  get isEmpty(): boolean {
    return this.#view.visibleCount === 0;
  }

  get pageLabel(): string {
    const count = Math.max(1, this.pageCount);
    return `Page ${this.currentPageIndex + 1} of ${count}`;
  }

  get isEmptyDerived(): DerivedProperty<boolean> {
    return this.#isEmptyDerived;
  }

  get pageLabelDerived(): DerivedProperty<string> {
    return this.#pageLabelDerived;
  }

  // ── IFilterable ──────────────────────────────────────────────────────────

  get filter(): ((vm: NoteVM) => boolean) | null {
    return this.#filter;
  }

  set filter(value: ((vm: NoteVM) => boolean) | null) {
    if (this.#filter === value) return;
    this.#filter = value;
    this.#refreshView();
  }

  canFilter(): boolean {
    return this.status === ConstructionStatus.Constructed;
  }

  get showStarredOnly(): boolean {
    return this.#showStarredOnly;
  }

  set showStarredOnly(value: boolean) {
    if (this.#showStarredOnly === value) return;
    this.#showStarredOnly = value;
    this._notifyPropertyChanged("showStarredOnly");
    this.#refreshView();
  }

  // ── IPageable ────────────────────────────────────────────────────────────

  get pageSize(): number {
    return this.#paged.pageSize;
  }

  set pageSize(value: number) {
    this.#paged.pageSize = value;
  }

  get currentPageIndex(): number {
    return this.#paged.currentPageIndex;
  }

  set currentPageIndex(value: number) {
    this.#paged.currentPageIndex = value;
  }

  get pageCount(): number {
    return this.#paged.pageCount;
  }

  get isPagingEnabled(): boolean {
    return this.#paged.isPagingEnabled;
  }

  moveToFirstPage(): void {
    this.#paged.moveToFirstPage();
  }

  moveToPreviousPage(): void {
    this.#paged.moveToPreviousPage();
  }

  moveToNextPage(): void {
    this.#paged.moveToNextPage();
  }

  moveToLastPage(): void {
    this.#paged.moveToLastPage();
  }

  get moveToFirstPageCommand(): ICommand {
    return this.#paged.moveToFirstPageCommand;
  }

  get moveToPreviousPageCommand(): ICommand {
    return this.#paged.moveToPreviousPageCommand;
  }

  get moveToNextPageCommand(): ICommand {
    return this.#paged.moveToNextPageCommand;
  }

  get moveToLastPageCommand(): ICommand {
    return this.#paged.moveToLastPageCommand;
  }

  // ── Current ─────────────────────────────────────────────────────────────

  get current(): NoteVM | null {
    return this.#inner.current;
  }

  set current(value: NoteVM | null) {
    this.#inner.current = value;
  }

  get boundNotebookId(): string | null {
    return this.#boundNotebookId;
  }

  /** Status of the notes load: `Loading` while notes are fetched, `Error` after a failure. */
  get notesLoadStatus(): AsyncResourceStatus {
    return this.#notesLoad.state.status;
  }

  /** The notes list's status text: shown while loading and after a failure, empty otherwise. */
  get notesStatusText(): string {
    switch (this.#notesLoad.state.status) {
      case AsyncResourceStatus.Loading:
        return "Loading notes…";
      case AsyncResourceStatus.Error:
        return "Could not load notes.";
      default:
        return "";
    }
  }

  /**
   * Readonly flag of the currently-bound notebook.
   *
   * Edge-case backfill: set by the host (e.g. `WorkspaceVM`) on notebook
   * selection. `CapabilityActionsVM.addNoteCommand` consults this so the
   * bar disables *Add Note* for readonly notebooks.
   */
  get currentNotebookIsReadonly(): boolean {
    return this.#currentNotebookIsReadonly;
  }

  set currentNotebookIsReadonly(value: boolean) {
    if (this.#currentNotebookIsReadonly === value) return;
    this.#currentNotebookIsReadonly = value;
    this._notifyPropertyChanged("currentNotebookIsReadonly");
  }

  // ── Binding ──────────────────────────────────────────────────────────────

  /** Refresh the list row for *note* after an external update (save):
   * re-seats the persisted model into the matching NoteVM and re-runs the
   * combined filter so row labels, the star marker, the starred filter,
   * and search results reflect the saved values. */
  refreshNote(note: NoteModel): void {
    const vm = this.#inner.snapshot().find((n) => n.model.id === note.id);
    if (vm === undefined) return;
    vm.model = note;
    this.#refreshView();
  }

  /**
   * Loads the notes of `notebookId` and replaces the inner items with them.
   * Resets `current` and the page. A newer bind supersedes an older load, so a
   * stale bind changes nothing; a failed load clears the items and
   * `boundNotebookId` and sets `notesLoadStatus` to `Error`. The notebook stays
   * selectable: a later bind of it loads again.
   */
  async bindToAsync(notebookId: string): Promise<void> {
    this.#requestedNotebookId = notebookId;
    await this.#notesLoad.refresh();
    if (this.status !== ConstructionStatus.Constructed) return;
    const state = this.#notesLoad.state;
    if (state.status === AsyncResourceStatus.Error) {
      if (this.#boundNotebookId === null && this.#inner.count === 0) return;
      this.#replaceItems([]);
      this.#boundNotebookId = null;
      this.#appliedNotes = null;
      return;
    }
    if (state.status !== AsyncResourceStatus.Ready) return;
    const loaded = state.value;
    if (loaded.notebookId !== this.#requestedNotebookId || loaded === this.#appliedNotes) return;
    this.#appliedNotes = loaded;
    this.#boundNotebookId = loaded.notebookId;
    this.#replaceItems(loaded.notes);
  }

  #replaceItems(notes: readonly NoteModel[]): void {
    // One batch for the whole swap: the view and the derived state see the new
    // list once, as the old single recompute did, not each intermediate state.
    const batch = this.#inner.batchUpdate();
    try {
      this.#swapNotes(notes);
    } finally {
      batch.dispose();
    }
    this.#paged.moveToFirstPage();
  }

  #swapNotes(notes: readonly NoteModel[]): void {
    this.#clearNotes();
    for (const m of notes) {
      const dialog = this.#dialogService;
      const vm = new NoteVM({
        name: `note:${m.id}`,
        model: m,
        hub: this._hub,
        dispatcher: this._dispatcher,
        onDelete: (vm) => this.#deleteNoteAsync(vm),
        // Live-binding invariant: the capability bar projects
        // note.saveCommand/closeCommand, but nothing wired the handlers —
        // both actions were silent no-ops.
        onClose: (vm) => {
          if (this.current === vm) this.current = null;
        },
        // ADR-0201 §2.3: the host's save handler when set (WorkspaceVM makes
        // it the editor Save for the edited note), else the stored model.
        onSave: (vm) =>
          this.#saveNote !== null ? this.#saveNote(vm) : this.#repo.saveNote(vm.model),
        confirmDelete:
          dialog === null
            ? null
            : (vm) => dialog.confirm(`Delete “${vm.title}”?`, "Delete note"),
        notificationHub: this.#notificationHub,
      });
      // The store constructs a note it adds while this VM is constructed.
      this.#inner.add(vm);
    }
  }

  async #deleteNoteAsync(note: NoteVM): Promise<void> {
    await this.#repo.deleteNote(note.model.id);
    // Already gone from the store (a reload or dispose cleared it): nothing to do.
    if (!this.#inner.snapshot().includes(note)) return;
    // Removing the current note clears the selection (spec 06 §4.3).
    this.#inner.remove(note);
    note.dispose();
  }

  /** Removes every note from the store, then disposes each removed note. */
  #clearNotes(): void {
    const removed = this.#inner.snapshot();
    this.#inner.clear();
    for (const note of removed) note.dispose();
  }

  /** The view's predicate (ADR-0201 §2.1): starred flag, custom filter, then term. */
  #isVisible(vm: NoteVM): boolean {
    if (this.#showStarredOnly && !vm.model.starred) return false;
    if (this.#filter !== null && !this.#filter(vm)) return false;
    return noteMatches(vm.model, this.#search.searchTerm);
  }

  /** Re-runs the view's predicate; the view's `changed` then refreshes the derived state. */
  #refreshView(): void {
    this.#view.refresh();
  }

  /** Re-notifies the derived state of the visible notes after each view recompute. */
  #onViewChanged(): void {
    for (const name of ["filteredItems", "isEmpty", "visibleItems", "pageLabel", "count"]) {
      this._notifyPropertyChanged(name);
    }
    this.#stateSubject.next();
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    this._transitionChildren([this.#inner], true);
  }

  protected override _onDestruct(): void {
    // Cancel a load still in flight so it cannot repopulate this VM.
    this.#notesLoad.cancel();
    this.#boundNotebookId = null;
    this.#appliedNotes = null;
    this.#clearNotes();
    this._transitionChildren([this.#inner], false, () => super._onDestruct());
  }

  protected override _onDispose(): void {
    // The owned notes load is disposed with this VM, which cancels a load still in flight.
    this.#boundNotebookId = null;
    this.#appliedNotes = null;
    // The store is still open here (it is owned, and disposed after this hook).
    this.#clearNotes();
    super._onDispose();
  }

  static builder(): NotesViewVMBuilder {
    return new NotesViewVMBuilder();
  }
}

export class NotesViewVMBuilder {
  #name: string | null = null;
  #hint = "";
  #hub: IMessageHub | null = null;
  #dispatcher: IDispatcher | null = null;
  #repo: INoteRepository | typeof SENTINEL = SENTINEL;
  #pageSize = 5;
  #searchDebounceMs = 150;
  #searchScheduler: SchedulerLike | null = null;
  #dialogService: IDialogService | null = null;
  #notificationHub: INotificationHub | null = null;
  #saveNote: SaveNoteHandler | null = null;

  constructor(from?: NotesViewVMBuilder) {
    if (from) {
      this.#name = from.#name;
      this.#hint = from.#hint;
      this.#hub = from.#hub;
      this.#dispatcher = from.#dispatcher;
      this.#repo = from.#repo;
      this.#pageSize = from.#pageSize;
      this.#searchDebounceMs = from.#searchDebounceMs;
      this.#searchScheduler = from.#searchScheduler;
      this.#dialogService = from.#dialogService;
      this.#notificationHub = from.#notificationHub;
      this.#saveNote = from.#saveNote;
    }
  }

  name(value: string): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#name = value;
    return b;
  }

  hint(value: string): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#hint = value;
    return b;
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#hub = hub;
    b.#dispatcher = dispatcher;
    return b;
  }

  repository(repo: INoteRepository): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#repo = repo;
    return b;
  }

  pageSize(value: number): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#pageSize = value;
    return b;
  }

  searchDebounceMs(value: number): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#searchDebounceMs = value;
    return b;
  }

  searchScheduler(scheduler: SchedulerLike): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#searchScheduler = scheduler;
    return b;
  }

  dialogService(service: IDialogService): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#dialogService = service;
    return b;
  }

  notificationHub(hub: INotificationHub): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#notificationHub = hub;
    return b;
  }

  /** Optional save handler for each note's save command (ADR-0201 §2.3).
   * Without it, a note save persists the note's stored model. */
  saveNote(handler: SaveNoteHandler): NotesViewVMBuilder {
    const b = new NotesViewVMBuilder(this);
    b.#saveNote = handler;
    return b;
  }

  build(): NotesViewVM {
    if (this.#name === null) throw new Error("name is required");
    if (this.#hub === null || this.#dispatcher === null)
      throw new Error("services (hub + dispatcher) are required");
    if (this.#repo === SENTINEL) throw new Error("repository is required");
    return new NotesViewVM({
      name: this.#name,
      hint: this.#hint,
      hub: this.#hub,
      dispatcher: this.#dispatcher,
      repository: this.#repo,
      pageSize: this.#pageSize,
      searchDebounceMs: this.#searchDebounceMs,
      ...(this.#searchScheduler !== null
        ? { searchScheduler: this.#searchScheduler }
        : {}),
      dialogService: this.#dialogService,
      notificationHub: this.#notificationHub,
      saveNote: this.#saveNote,
    });
  }
}
