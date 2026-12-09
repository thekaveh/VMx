/**
 * WorkspaceVM — root VM for the Notes Workspace.
 *
 * A component view-model (ADR-0162) that owns three members: the six-slot
 * `AggregateVM6` (exposed as `notebooksRoot`, `notesView`, `noteForm`,
 * `statusBar`, `notifications`, and `capabilityActions`), the `ThemeVM` seam,
 * and `GlobalSearchVM`. It registers them with `ownMember` and transitions them
 * with `_transitionChildren`, so the root's own status follows the cascade
 * (spec/02 §6.1, §7.1). Its subscriptions and commands are released with `own`.
 *
 * Adds the toolbar commands (`newNotebookCommand`, `newNoteCommand`,
 * `exportCommand`) and a `focusedVM` derivation — a reactive projection of the
 * currently-focused child. `CapabilityActionsVM` reads the focused VM through a
 * `focusedGetter` callback (see the builder wiring below), not through this
 * derivation.
 */
import { BehaviorSubject, Subject, observeOn } from "rxjs";
import {
  AggregateVM6,
  AsyncRelayCommand,
  ComponentVMBase,
  DerivedProperty,
  MessageHub,
  RxDispatcher,
  ViewModelType,
  whenPropertyChanged,
  type ICommand,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";
import {
  type INotificationHub,
  Notification,
  NotificationHub,
  NotificationType,
} from "@thekaveh/vmx/notifications";

import type { NoteModel } from "../models/noteModel.js";
import type { NotebookVM } from "./notebookVM.js";
import type { INoteRepository } from "../models/noteRepository.js";
import { CapabilityActionsVM } from "./capabilityActionsVM.js";
import { type IDialogService, NullDialogService } from "./dialogService.js";
import { GlobalSearchVM } from "./globalSearchVM.js";
import { NoteFormVM } from "./noteFormVM.js";
import { NotebooksRootVM } from "./notebooksRootVM.js";
import { NotesViewVM } from "./notesViewVM.js";
import { NotificationsVM } from "./notificationsVM.js";
import { StatusBarVM } from "./statusBarVM.js";
import { ThemeVM } from "./themeVM.js";

const SENTINEL = Symbol("not-set");

/** Builds the theme seam on the shared services. The default is a plain `ThemeVM`. */
export type ThemeFactory = (hub: IMessageHub, dispatcher: IDispatcher) => ThemeVM;

const defaultThemeFactory: ThemeFactory = (hub, dispatcher) =>
  new ThemeVM({ name: "theme", hint: "", hub, dispatcher });

export class WorkspaceVM extends ComponentVMBase {
  readonly #repo: INoteRepository;
  readonly #dialogService: IDialogService;
  readonly #notificationHub: INotificationHub;
  readonly #notebooks: NotebooksRootVM;
  readonly #notesView: NotesViewVM;
  readonly #noteForm: NoteFormVM;
  readonly #statusBar: StatusBarVM;
  readonly #notifications: NotificationsVM;
  readonly #capabilityActions: CapabilityActionsVM;
  readonly #globalSearch: GlobalSearchVM;
  // VMX-129: the theme seam is a workspace-owned sibling of the six aggregate
  // children (an AggregateVM7 was declined in ADR-0058). Lifecycle is driven
  // alongside the aggregate; the React `useThemeAdapter` hook binds to it.
  readonly #theme: ThemeVM;
  #noteCounter = 0;
  readonly #aggregate: AggregateVM6<
    NotebooksRootVM,
    NotesViewVM,
    NoteFormVM,
    StatusBarVM,
    NotificationsVM,
    CapabilityActionsVM
  >;

  readonly #newNotebookCommand: AsyncRelayCommand;
  readonly #newNoteCommand: AsyncRelayCommand;
  readonly #exportCommand: AsyncRelayCommand;

  // Pushed whenever toolbar-command predicates may have flipped
  // (construct completes, notebook selection changes) — without a trigger
  // the commands' canExecuteChanged never fires and useCommand's disabled
  // mirror otherwise stays frozen at first render.
  readonly #commandTrigger = new Subject<void>();

  readonly #focusSubject: BehaviorSubject<object | null>;
  readonly #focusedVMDerived: DerivedProperty<object | null>;
  #focused: object | null = null;

  constructor(opts: {
    name: string;
    hint: string;
    repository: INoteRepository;
    dialogService: IDialogService;
    notificationHub: INotificationHub;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    themeFactory?: ThemeFactory;
  }) {
    super({
      name: opts.name,
      hint: opts.hint,
      hub: opts.hub,
      dispatcher: opts.dispatcher,
    });
    this.#repo = opts.repository;
    this.#dialogService = opts.dialogService;
    this.#notificationHub = opts.notificationHub;

    this.#notebooks = NotebooksRootVM.builder()
      .name("notebooks")
      .services(opts.hub, opts.dispatcher)
      .repository(opts.repository)
      .notificationHub(opts.notificationHub)
      .build();
    this.#notesView = NotesViewVM.builder()
      .name("notes")
      .services(opts.hub, opts.dispatcher)
      .repository(opts.repository)
      .pageSize(5)
      .searchDebounceMs(150)
      .dialogService(opts.dialogService)
      .notificationHub(opts.notificationHub)
      // ADR-0201 §2.3: the action-bar Save on the note the editor holds is
      // the editor Save, with its dirty and valid gate; any other note saves
      // its stored model.
      .saveNote(async (note) => {
        const form = this.#noteForm;
        if (form.hasBoundNote && form.snapshot.id === note.model.id) {
          if (form.isDirty && form.isValid) await form.approveAsync();
        } else {
          await opts.repository.saveNote(note.model);
        }
      })
      .build();
    this.#noteForm = NoteFormVM.builder()
      .name("form")
      .services(opts.hub, opts.dispatcher)
      .repository(opts.repository)
      .notificationHub(opts.notificationHub)
      .build();
    this.#statusBar = StatusBarVM.builder()
      .name("status")
      .services(opts.hub, opts.dispatcher)
      .notesView(this.#notesView)
      .notebooks(this.#notebooks)
      .noteForm(this.#noteForm)
      .build();
    this.#notifications = NotificationsVM.builder()
      .name("notifications")
      .services(opts.hub, opts.dispatcher)
      .notificationHub(opts.notificationHub)
      .build();
    this.#capabilityActions = CapabilityActionsVM.builder()
      .name("capabilities")
      .services(opts.hub, opts.dispatcher)
      .focusedGetter(() => this.#focused)
      // Edge-case backfill (readonly notebook gating): the bar's *Add Note*
      // command is gated on the currently-bound notebook's readonly flag
      // (mirrored into notesView by this VM on selection change), and on
      // the workspace being constructed with a current notebook.
      .canAddNote(
        () =>
          this.isConstructed &&
          this.#notebooks.current !== null &&
          !this.#notesView.currentNotebookIsReadonly,
      )
      .addNoteAction(() => this.#addNewNoteToCurrentAsync())
      .build();
    // Registration order is the dispose order (spec/02 §7.1): the theme seam,
    // then global search, then the aggregate, as the hand-written cascade had it.
    // VMX-129: the theme seam is workspace-owned and sits beside the aggregate.
    const themeFactory = opts.themeFactory ?? defaultThemeFactory;
    this.#theme = this.ownMember(themeFactory(opts.hub, opts.dispatcher));
    this.#globalSearch = this.ownMember(
      GlobalSearchVM.builder()
        .name("global-search")
        .services(opts.hub, opts.dispatcher)
        .repository(opts.repository)
        .pageSize(5)
        .searchDebounceMs(150)
        .build(),
    );

    this.#aggregate = this.ownMember(
      AggregateVM6.builder<
        NotebooksRootVM,
        NotesViewVM,
        NoteFormVM,
        StatusBarVM,
        NotificationsVM,
        CapabilityActionsVM
      >()
        .name(opts.name)
        .hint(opts.hint)
        .services(opts.hub, opts.dispatcher)
        .component1(() => this.#notebooks)
        .component2(() => this.#notesView)
        .component3(() => this.#noteForm)
        .component4(() => this.#statusBar)
        .component5(() => this.#notifications)
        .component6(() => this.#capabilityActions)
        .build(),
    );

    this.#focusSubject = new BehaviorSubject<object | null>(null);
    this.#focusedVMDerived = this.own(
      new DerivedProperty<object | null>(
        this.#focusSubject.asObservable(),
        null,
        null,
      ),
    );
    this.own(() => this.#focusSubject.complete());

    // current-selection rebinding: subscribe to notesView "current" PropertyChanged
    // and rebind the note form. Captures locals so we don't reference
    // `this.#notesView` / `this.#noteForm` before they're assigned during
    // the rest of the constructor.
    //
    // cleared-selection form behavior: when current transitions to null (e.g. the
    // selected note is deleted in NotesViewVM.#deleteNoteAsync) the form
    // must be unbound — otherwise the right pane keeps the deleted note's
    // title/body and approve would persist a ghost.
    //
    // foreground dispatch: marshal delivery onto the foreground scheduler
    // so bindTo / unbind (which raise PropertyChanged for React subscribers
    // via useSyncExternalStore) always run on the rendering thread. Today
    // current is set from React click handlers (already main-thread) so
    // this is defensive, but matches the foreground-marshal contract the
    // spec requires for PropertyChanged delivery (THR-001 parity).
    const notesViewRef = this.#notesView;
    const noteFormRef = this.#noteForm;
    // The VM-level subscription is the single bridge — views set
    // `notesView.current` and everything downstream flows from here.
    // VMX-017: the typed `whenPropertyChanged` hub helper replaces the
    // hand-rolled `filter(instanceof + sender === + propertyName)` filter.
    this.own(
      whenPropertyChanged(notesViewRef.hub, notesViewRef, "current")
        .pipe(observeOn(opts.dispatcher.foreground))
        .subscribe(() => {
          const current = notesViewRef.current;
          if (current !== null) {
            noteFormRef.bindTo(current.model);
            this.setFocus(current);
          } else {
            noteFormRef.unbind();
            this.setFocus(this.#notebooks.current);
          }
        }),
    );

    // Live-binding invariant: refresh the saved note's list row (title /
    // star were construction-time snapshots and went stale after every
    // save). Mirrors the Python flagship's on_saved → refresh_note wiring.
    this.own(
      this.#noteForm.onSaved
        .pipe(observeOn(opts.dispatcher.foreground))
        .subscribe((saved) => {
          notesViewRef.refreshNote(saved);
        }),
    );

    this.own(() => this.#commandTrigger.complete());
    this.#newNotebookCommand = this.own(
      AsyncRelayCommand.builder()
        .predicate(() => this.isConstructed)
        .task(async () => { await this.#notebooks.addNotebookAsync(null, "New Notebook"); })
        .triggers(this.#commandTrigger)
        .build(),
    );
    this.#newNoteCommand = this.own(
      AsyncRelayCommand.builder()
        .predicate(
          () =>
            this.isConstructed &&
            this.#notebooks.current !== null &&
            !this.#notesView.currentNotebookIsReadonly,
        )
        .task(async () => { await this.#addNewNoteToCurrentAsync(); })
        .triggers(this.#commandTrigger)
        .build(),
    );
    this.#exportCommand = this.own(
      AsyncRelayCommand.builder()
        .predicate(() => this.isConstructed)
        .task(async () => { await this.#exportInternalAsync(); })
        .triggers(this.#commandTrigger)
        .build(),
    );
  }

  /** The root's kind, as its members are component view-models. */
  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  /**
   * Selects *nb* as the current notebook: updates the tree selection,
   * focus, the readonly mirror the capability bar gates on, and rebinds
   * the notes view. A notebook that is no longer in the tree is ignored.
   * The single entry the tree view calls — the readonly
   * mirror was previously set only at construct time, so capability
   * gating otherwise goes stale on every selection change.
   */
  selectNotebook(nb: NotebookVM): void {
    // A view that has not re-rendered since `populateAsync` can still hold a
    // dropped node; a UI handler must not throw for it, so ignore it.
    if (!this.#notebooks.canSelectNotebook(nb)) return;
    this.#notebooks.current = nb;
    // Set the readonly mirror before setFocus fires the command trigger, so
    // the re-evaluated predicates see the new notebook (as in C# and Swift).
    this.#notesView.currentNotebookIsReadonly = nb.model.isReadonly ?? false;
    this.setFocus(nb);
    void this.#bindNotesObservedAsync(nb.model.id);
  }

  async #bindNotesObservedAsync(notebookId: string): Promise<void> {
    try {
      await this.#notesView.bindToAsync(notebookId);
    } catch {
      // The synchronous selection entry point has no error result. Observe
      // the rejected promise so a transient repository fault does not become
      // a global unhandled rejection; a later selection can retry.
    }
  }

  // ── Component accessors ───────────────────────────────────────────────────

  get notebooksRoot(): NotebooksRootVM {
    return this.#notebooks;
  }

  get notesView(): NotesViewVM {
    return this.#notesView;
  }

  get noteForm(): NoteFormVM {
    return this.#noteForm;
  }

  get statusBar(): StatusBarVM {
    return this.#statusBar;
  }

  get notifications(): NotificationsVM {
    return this.#notifications;
  }

  /**
   * Posts an error notification for a failed fire-and-forget command.
   * `AsyncRelayCommand.execute()` sends a rejected task to the command's
   * `errors` channel, so the toolbar passes this method to `useCommand` as
   * `onError` and the toast overlay shows the failure.
   */
  reportFailure(action: string, error: unknown): void {
    const reason = error instanceof Error ? error.message : String(error);
    void this.#notificationHub.post(
      new Notification(NotificationType.Error, `${action} failed: ${reason}`),
    );
  }

  get capabilityActions(): CapabilityActionsVM {
    return this.#capabilityActions;
  }

  get globalSearch(): GlobalSearchVM {
    return this.#globalSearch;
  }

  /**
   * Theme seam (THEME-001..005). Workspace-owned, not an aggregate child —
   * the React `useThemeAdapter` hook binds to it so the scenario is exercised
   * in the running app (VMX-129).
   */
  get theme(): ThemeVM {
    return this.#theme;
  }

  get newNotebookCommand(): ICommand {
    return this.#newNotebookCommand;
  }

  get newNoteCommand(): ICommand {
    return this.#newNoteCommand;
  }

  get exportCommand(): ICommand {
    return this.#exportCommand;
  }

  get focusedVM(): DerivedProperty<object | null> {
    return this.#focusedVMDerived;
  }

  // ── Focus tracking ────────────────────────────────────────────────────────

  setFocus(focused: object | null): void {
    if (this.#focused === focused) return;
    this.#focused = focused;
    this.#focusSubject.next(focused);
    this.#capabilityActions.recomputeActions();
    this.#commandTrigger.next();
  }

  // ── Lifecycle ─────────────────────────────────────────────────────────────

  /** Construct cascade: the aggregate, then the theme seam, then global search. */
  protected override _onConstruct(): void {
    super._onConstruct();
    this._transitionChildren(
      [this.#aggregate, this.#theme, this.#globalSearch],
      true,
    );
  }

  /** Destruct cascade: the reverse of construct, then the base destruct hook. */
  protected override _onDestruct(): void {
    this._transitionChildren(
      [this.#theme, this.#globalSearch, this.#aggregate],
      false,
      () => super._onDestruct(),
    );
  }

  /**
   * Async construct: constructs the members, populates notebooks, sets the
   * first root as current, and binds the notes view to it.
   */
  async constructAsync(): Promise<void> {
    this.construct();
    await this.#notebooks.populateAsync();
    const [first] = this.#notebooks.roots;
    if (first !== undefined) {
      this.#notebooks.current = first;
      this.setFocus(first);
      // Edge-case backfill (readonly notebook gating): mirror the
      // notebook's readonly flag into notesView so
      // CapabilityActionsVM.addNoteCommand observes it.
      this.#notesView.currentNotebookIsReadonly =
        first.model.isReadonly ?? false;
      await this.#notesView.bindToAsync(first.model.id);
      await this.#noteForm.refreshTagSuggestionsAsync();
    }
    this.#commandTrigger.next();
  }

  // ── Internal command implementations ──────────────────────────────────────

  #newNoteId(): string {
    this.#noteCounter += 1;
    return `note-new-${Date.now().toString(36)}-${this.#noteCounter}`;
  }

  async #addNewNoteToCurrentAsync(): Promise<void> {
    const nb = this.#notebooks.current;
    if (nb === null) return;
    const now = new Date().toISOString();
    const note: NoteModel = {
      id: this.#newNoteId(),
      notebookId: nb.model.id,
      title: "Untitled",
      tags: [],
      body: "",
      starred: false,
      createdAt: now,
      updatedAt: now,
    };
    await this.#repo.saveNote(note);
    await this.#notesView.bindToAsync(nb.model.id);
  }

  async #exportInternalAsync(): Promise<void> {
    const path = await this.#dialogService.pickFileToSave(
      null,
      "Export workspace",
      "notes-export.json",
    );
    if (path === null || path.length === 0) return;
    const { notebooks, notes } = await this.#repo.loadAll();
    await this.#repo.export(notebooks, notes, path);
    // The scenario's Export step confirms the written file with a toast.
    void this.#notificationHub.post(
      new Notification(NotificationType.Notification, `Exported to ${path}`),
    );
  }

  static builder(): WorkspaceVMBuilder {
    return new WorkspaceVMBuilder();
  }
}

export class WorkspaceVMBuilder {
  #name = "workspace";
  #hint = "";
  #repo: INoteRepository | typeof SENTINEL = SENTINEL;
  #dialogService: IDialogService | null = null;
  #notificationHub: INotificationHub | null = null;
  #hub: IMessageHub | null = null;
  #dispatcher: IDispatcher | null = null;
  #themeFactory: ThemeFactory | null = null;

  constructor(from?: WorkspaceVMBuilder) {
    if (from) {
      this.#name = from.#name;
      this.#hint = from.#hint;
      this.#repo = from.#repo;
      this.#dialogService = from.#dialogService;
      this.#notificationHub = from.#notificationHub;
      this.#hub = from.#hub;
      this.#dispatcher = from.#dispatcher;
      this.#themeFactory = from.#themeFactory;
    }
  }

  name(value: string): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#name = value;
    return b;
  }

  hint(value: string): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#hint = value;
    return b;
  }

  repository(repo: INoteRepository): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#repo = repo;
    return b;
  }

  dialogService(service: IDialogService): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#dialogService = service;
    return b;
  }

  notificationHub(hub: INotificationHub): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#notificationHub = hub;
    return b;
  }

  messageHub(hub: IMessageHub): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#hub = hub;
    return b;
  }

  dispatcher(dispatcher: IDispatcher): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#dispatcher = dispatcher;
    return b;
  }

  /** Replaces the default `ThemeVM` seam; tests use it to inject a failing theme. */
  themeFactory(factory: ThemeFactory): WorkspaceVMBuilder {
    const b = new WorkspaceVMBuilder(this);
    b.#themeFactory = factory;
    return b;
  }

  build(): WorkspaceVM {
    if (this.#repo === SENTINEL) throw new Error("repository is required");
    return new WorkspaceVM({
      name: this.#name,
      hint: this.#hint,
      repository: this.#repo,
      dialogService: this.#dialogService ?? NullDialogService.INSTANCE,
      notificationHub: this.#notificationHub ?? new NotificationHub(),
      hub: this.#hub ?? new MessageHub(),
      dispatcher: this.#dispatcher ?? RxDispatcher.immediate(),
      ...(this.#themeFactory !== null ? { themeFactory: this.#themeFactory } : {}),
    });
  }
}
