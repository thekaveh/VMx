/**
 * NoteFormVM — VM for the note editor pane.
 *
 * VMx-API adaptation (mirrors C# / Python flavors): VMx's `FormVM<TM>` is
 * suitable for composition but we layer extra validation, tag mutation
 * commands, and a post-approve notification on top. This VM owns a
 * `FormVM<NoteModel>` in strict mode (so `approveCommand.canExecute` already
 * gates on `isDirty`), and our own predicate additionally gates on `isValid`.
 *
 * `onApproved` persists via the repository (delegated through the FormVM's
 * `persister`) and then publishes a "Saved" notification.
 */
import { Subject, Subscription, type Observable } from "rxjs";

import {
  AsyncRelayCommand,
  ComponentVMBase,
  declareCapabilities,
  DiscriminatorVM,
  FormVM,
  RelayCommand,
  RelayCommandOf,
  SearchableState,
  ViewModelType,
  type ICommand,
  type ICommandOf,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";
import {
  Notification,
  NotificationType,
  type INotificationHub,
} from "@thekaveh/vmx/notifications";

import type { NoteModel } from "../models/noteModel.js";
import type { INoteRepository } from "../models/noteRepository.js";

const SENTINEL = Symbol("not-set");
const TITLE_REQUIRED = "Title is required.";
export type EditorMode = "edit" | "preview";

const EMPTY: NoteModel = {
  id: "",
  notebookId: "",
  title: "",
  tags: [],
  body: "",
  starred: false,
  createdAt: new Date(0).toISOString(),
  updatedAt: new Date(0).toISOString(),
};

/**
 * Save-order state of one note id (#1379). `running` holds the numbers of the
 * saves that started and have not settled. `shown` is the number of the
 * newest save shown. `held` is the newest save that succeeded while a newer
 * save was running; it is shown if every newer save fails.
 */
interface NoteSaves {
  readonly running: Set<number>;
  shown: number;
  held: { readonly save: number; readonly source: FormVM<NoteModel>; readonly saved: NoteModel } | null;
}

export class NoteFormVM extends ComponentVMBase {
  readonly #repo: INoteRepository;
  readonly #notificationHub: INotificationHub | null;
  readonly #approveCommand: AsyncRelayCommand;
  readonly #addTagCommand: RelayCommand;
  readonly #removeTagCommand: RelayCommandOf<string>;
  readonly #denyCommand: RelayCommand;
  readonly #showEditModeCommand: RelayCommand;
  readonly #showPreviewModeCommand: RelayCommand;
  readonly #onSaved = new Subject<NoteModel>();
  readonly #editorMode = new DiscriminatorVM<EditorMode>("edit");
  readonly #editorModeSub: Subscription;
  readonly #tagSearch: SearchableState<string>;
  readonly #tagSearchSub: Subscription;
  #form: FormVM<NoteModel> | null = null;
  #bound: NoteModel | null = null;
  #tagDraft = "";
  #tagCatalog: readonly string[] = [];
  #tagSuggestions: readonly string[] = [];
  /** Inner approvals admitted so far; see `#approveFormAsync`. */
  #admissions = 0;
  /**
   * Save order (#1379): the note id and number of the save each form runs,
   * and the save-order state of each note id with a save running. A
   * successful save refreshes its list row and rebinds the editor only when
   * no newer save of that note is running or shown. So an older save that
   * settles last never shows the older values, and an older save is still
   * shown when every newer save fails.
   */
  #savesStarted = 0;
  readonly #formSaves = new Map<FormVM<NoteModel>, { noteId: string; save: number }>();
  readonly #noteSaves = new Map<string, NoteSaves>();
  /**
   * Forms with an approval in flight, with the number of pending calls. A
   * form rebound or unbound mid-save is retired but not disposed until its
   * approval settles: FormVM suppresses settlement on a disposed form, so an
   * early dispose would drop the saved list-row refresh and the toast while
   * the repository already holds the new value.
   */
  readonly #settling = new Map<FormVM<NoteModel>, number>();

  constructor(opts: {
    name: string;
    hint: string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    repository: INoteRepository;
    notificationHub?: INotificationHub | null;
  }) {
    super({
      name: opts.name,
      hint: opts.hint,
      hub: opts.hub,
      dispatcher: opts.dispatcher,
    });
    this.#repo = opts.repository;
    this.#notificationHub = opts.notificationHub ?? null;
    declareCapabilities(this, "IReconstructable");
    this.own(this.#editorMode);
    this.own(() => this.#onSaved.complete());
    this.#tagSearch = new SearchableState<string>({
      items: () => this.#tagCatalog,
      predicate: (tag, term) => {
        const normalized = term.trim().toLowerCase();
        if (normalized.length === 0) return false;
        if (!tag.toLowerCase().includes(normalized)) return false;
        return !this.draft.tags.some((existing) =>
          existing.toLowerCase() === tag.toLowerCase(),
        );
      },
      debounceMs: 0,
      scheduler: opts.dispatcher.foreground,
    });
    this.own(this.#tagSearch);

    // Stable deny delegate: the inner FormVM's
    // denyCommand publishes with sender = FormVM, which useVm's sender
    // filter drops — the DOM never re-rendered a revert. One stable command
    // delegates to the live form and re-emits this VM's own draft channels.
    this.#denyCommand = RelayCommand.builder()
      .task(() => {
        this.#form?.denyCommand.execute();
        this.#emitDraftChanges();
      })
      .build();

    this.#approveCommand = AsyncRelayCommand.builder()
      .predicate(() => this.isDirty && this.isValid)
      .task(async () => { await this.approveAsync(); })
      .build();
    this.#addTagCommand = RelayCommand.builder()
      .predicate(
        () => this.hasBoundNote && this.#tagDraft.trim().length > 0,
      )
      .task(() => this.#addTag())
      .build();
    this.#removeTagCommand = RelayCommandOf.builder<string>()
      .predicate((tag) => this.hasBoundNote && tag.length > 0)
      .task((tag) => this.#removeTag(tag))
      .build();
    this.#showEditModeCommand = RelayCommand.builder()
      .predicate(() => this.isPreviewMode)
      .task(() => this.#editorMode.setActiveKey("edit"))
      .triggers(this.#editorMode.activeChanged)
      .build();
    this.#showPreviewModeCommand = RelayCommand.builder()
      .predicate(() => this.isEditMode)
      .task(() => this.#editorMode.setActiveKey("preview"))
      .triggers(this.#editorMode.activeChanged)
      .build();
    this.own(this.#denyCommand);
    this.own(this.#approveCommand);
    this.own(this.#addTagCommand);
    this.own(this.#removeTagCommand);
    this.own(this.#showEditModeCommand);
    this.own(this.#showPreviewModeCommand);
    this.#editorModeSub = this.#editorMode.activeChanged.subscribe(() => {
      this._notifyPropertyChanged("editorMode");
      this._notifyPropertyChanged("isPreviewMode");
      this._notifyPropertyChanged("isEditMode");
      this._notifyPropertyChanged("showEditModeCommand");
      this._notifyPropertyChanged("showPreviewModeCommand");
    });
    this.own(this.#editorModeSub);
    this.#tagSearchSub = this.#tagSearch.filtered.subscribe((suggestions) => {
      this.#tagSuggestions = suggestions;
      this.#emitTagSuggestionChanges();
    });
    this.own(this.#tagSearchSub);
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get hub(): IMessageHub {
    return this._hub;
  }

  get hasBoundNote(): boolean {
    return this.#form !== null;
  }

  get editorMode(): EditorMode {
    return this.#editorMode.activeKey;
  }

  get isPreviewMode(): boolean {
    return this.#editorMode.isActive("preview");
  }

  get isEditMode(): boolean {
    return this.#editorMode.isActive("edit");
  }

  get showEditModeCommand(): ICommand {
    return this.#showEditModeCommand;
  }

  get showPreviewModeCommand(): ICommand {
    return this.#showPreviewModeCommand;
  }

  /** Live editable draft. Returns EMPTY before `bindTo`. */
  get draft(): NoteModel {
    return this.#form?.model ?? this.#bound ?? EMPTY;
  }

  set draft(value: NoteModel) {
    if (this.#form === null) return;
    this.#form.setModel(value);
    this.#emitDraftChanges();
  }

  /** Snapshot — advances on each successful approve. */
  get snapshot(): NoteModel {
    return this.#form?.snapshot ?? this.#bound ?? EMPTY;
  }

  get isDirty(): boolean {
    return this.#form?.isDirty ?? false;
  }

  get isValid(): boolean {
    return this.#form?.isValid ?? false;
  }

  get titleError(): string | null {
    return this.#form?.fieldError("title") ?? null;
  }

  /** Comma-joined tag list — bind UI text labels to this so the rendered
   * string is "alpha, beta" instead of an array repr. Mirrors Py
   * ``tags_text`` (flattened tag binding) and C# ``TagsText``. */
  get tagsText(): string {
    return this.draft.tags.join(", ");
  }

  get approveCommand(): ICommand {
    return this.#approveCommand;
  }

  get denyCommand(): ICommand {
    return this.#denyCommand;
  }

  /** Emits the persisted NoteModel after each successful save — the
   * workspace refreshes the matching list row (row labels / star /
   * filter inputs were construction-time snapshots otherwise). */
  get onSaved(): Observable<NoteModel> {
    return this.#onSaved.asObservable();
  }

  get tagDraft(): string {
    return this.#tagDraft;
  }

  set tagDraft(value: string) {
    if (this.#tagDraft === value) return;
    this.#tagDraft = value;
    this._notifyPropertyChanged("tagDraft");
    this.#addTagCommand.raiseCanExecuteChanged();
    this.#tagSearch.searchTerm = value;
    this.#tagSearch.search();
  }

  get addTagCommand(): ICommand {
    return this.#addTagCommand;
  }

  get removeTagCommand(): ICommandOf<string> {
    return this.#removeTagCommand;
  }

  get tagSuggestions(): readonly string[] {
    return this.#tagSuggestions;
  }

  get tagSuggestionsText(): string {
    return this.#tagSuggestions.join(", ");
  }

  /** Binds the form to `note` (creates / replaces the inner FormVM). */
  bindTo(note: NoteModel): void {
    this.#retireForm();
    this.#bound = note;
    const form: FormVM<NoteModel> = new FormVM<NoteModel>({
      initial: note,
      persister: (m) => this.#persistAsync(form, m),
      hub: this._hub,
      strict: true,
      validators: {
        title: (m) => m.title.trim().length === 0 ? TITLE_REQUIRED : null,
      },
    });
    this.#form = form;
    form.onApproved.subscribe((m) => {
      // A newer save of this note is running or shown. This save is held,
      // and shown only if every newer save fails (#1379).
      if (!this.#settleSave(form, m)) return;
      this.#showSaved(form, m);
    });
    this.#emitDraftChanges();
  }

  #showSaved(source: FormVM<NoteModel>, saved: NoteModel): void {
    this.#onSaved.next(saved);
    this.#adoptSaved(source, saved);
  }

  /**
   * A save on a retired form settled (#761). If the user returned to that
   * note mid-save, the bound form holds the pre-save values, so a clean form
   * is rebound to the saved model. A dirty form keeps its unsaved edits.
   */
  #adoptSaved(source: FormVM<NoteModel>, saved: NoteModel): void {
    const bound = this.#form;
    if (bound === null || bound === source) return;
    if (bound.snapshot.id !== saved.id || bound.isDirty) return;
    this.bindTo(saved);
  }

  /**
   * Clears the form back to its initial empty state — disposes the inner
   * FormVM, resets `hasBoundNote` to `false`, and emits PropertyChanged so
   * widgets re-read (draft / snapshot / tagsText flip to EMPTY).
   *
   * cleared-selection form behavior: called by `WorkspaceVM` when `notesView.current`
   * transitions to `null` (e.g. the selected note is deleted in
   * `NotesViewVM.#deleteNoteAsync`) so the right-pane editor does not show
   * ghost data from the just-removed note. Mirrors C# `NoteFormVM.Unbind`
   * and Python `NoteFormVM.unbind`.
   *
   * complete form reset: also reset ``tagDraft``. The user-typed tag input
   * buffer is part of the editor state, so a binding transition must
   * clear it too — otherwise the chip input still shows the orphan text
   * after the note disappears. Cross-flavor parity with C# `TagDraft =
   * string.Empty` and Python `self._tag_draft = ""`.
   */
  unbind(): void {
    const hadTagDraft = this.#tagDraft.length > 0;
    if (this.#form === null && this.#bound === null && !hadTagDraft) return;
    this.#retireForm();
    this.#form = null;
    this.#bound = null;
    if (hadTagDraft) {
      this.#tagDraft = "";
      this._notifyPropertyChanged("tagDraft");
    }
    this.#emitDraftChanges();
  }

  /**
   * Awaitable approve cycle — persists via the repo and, only when this call
   * saved, publishes a "Saved" notification and refreshes tag suggestions.
   * Useful in tests.
   */
  async approveAsync(): Promise<void> {
    const form = this.#form;
    if (form === null) return;
    this.#settling.set(form, (this.#settling.get(form) ?? 0) + 1);
    let saved: boolean;
    try {
      saved = await this.#approveFormAsync(form);
    } finally {
      const pending = (this.#settling.get(form) ?? 1) - 1;
      if (pending > 0) {
        this.#settling.set(form, pending);
      } else {
        this.#settling.delete(form);
        // Retired while saving: its settlement has now published, so the
        // deferred dispose runs here.
        if (form !== this.#form) form.dispose();
      }
    }
    // A save that settles after the user moved to another note still
    // refreshes its row (via onSaved) and posts its toast; only the editor
    // re-read below is about the form that is bound now.
    if (!saved) return;
    this.#emitDraftChanges();
    if (this.#notificationHub !== null) {
      void this.#notificationHub.post(
        new Notification(
          NotificationType.Notification,
          `Saved “${form.snapshot.title}”`,
        ),
      );
    }
    await this.refreshTagSuggestionsAsync();
  }

  async refreshTagSuggestionsAsync(): Promise<void> {
    try {
      const snapshot = await this.#repo.loadAll();
      const seen = new Map<string, string>();
      for (const raw of snapshot.notes.flatMap((note) => note.tags)) {
        const tag = raw.trim();
        const key = tag.toLowerCase();
        if (tag.length > 0 && !seen.has(key)) seen.set(key, tag);
      }
      this.#tagCatalog = [...seen.values()].sort((left, right) => {
        const leftKey = left.toLowerCase();
        const rightKey = right.toLowerCase();
        if (leftKey < rightKey) return -1;
        if (leftKey > rightKey) return 1;
        return left < right ? -1 : left > right ? 1 : 0;
      });
      this.#tagSearch.search();
    } catch {
      this.#tagCatalog = [];
      this.#tagSearch.search();
    }
  }

  /**
   * Runs one inner approval and resolves `true` only when it saved. FormVM
   * admits one approval at a time (spec 20 §5.3): a call made while a save is
   * pending is refused and resolves without persisting or emitting
   * `onApproved`. A call saved when the form admitted it (admission runs
   * `#persistAsync` before `form.approveAsync()` returns) and then published
   * its approval. Both checks are needed: `await` always yields, so a refused
   * call can resume after the pending save has published.
   */
  async #approveFormAsync(form: FormVM<NoteModel>): Promise<boolean> {
    let approved = false;
    const subscription = form.onApproved.subscribe(() => {
      approved = true;
    });
    try {
      const admissions = this.#admissions;
      const approving = form.approveAsync();
      const admitted = this.#admissions !== admissions;
      await approving;
      return admitted && approved;
    } finally {
      subscription.unsubscribe();
    }
  }

  /** Disposes the bound form unless an approval on it is still in flight. */
  #retireForm(): void {
    const form = this.#form;
    if (form !== null && !this.#settling.has(form)) form.dispose();
  }

  async #persistAsync(form: FormVM<NoteModel>, note: NoteModel): Promise<void> {
    // The form calls its persister only for an admitted approval.
    this.#admissions += 1;
    const save = this.#beginSave(form, note.id);
    try {
      await this.#repo.saveNote(note);
    } catch (error) {
      // A failed save never settles; an older held save may show now.
      this.#failSave(form, note.id, save);
      throw error;
    }
  }

  #beginSave(form: FormVM<NoteModel>, noteId: string): number {
    this.#savesStarted += 1;
    const save = this.#savesStarted;
    this.#formSaves.set(form, { noteId, save });
    let saves = this.#noteSaves.get(noteId);
    if (saves === undefined) {
      saves = { running: new Set<number>(), shown: 0, held: null };
      this.#noteSaves.set(noteId, saves);
    }
    saves.running.add(save);
    return save;
  }

  /**
   * Settles the successful save of `source`. Returns `true` when no newer
   * save of its note is running or shown; otherwise holds it.
   */
  #settleSave(source: FormVM<NoteModel>, saved: NoteModel): boolean {
    const entry = this.#formSaves.get(source);
    if (entry === undefined) return true;
    this.#formSaves.delete(source);
    const saves = this.#noteSaves.get(entry.noteId);
    if (saves === undefined) return true;
    const { save } = entry;
    saves.running.delete(save);
    const show = save > saves.shown && [...saves.running].every((other) => save > other);
    if (show) {
      saves.shown = save;
      saves.held = null;
    } else if (saves.held === null || saves.held.save < save) {
      saves.held = { save, source, saved };
    }
    this.#forgetSettled(entry.noteId, saves);
    return show;
  }

  /**
   * Forgets a failed save. Shows the held save of its note when no newer
   * save is running or shown.
   */
  #failSave(form: FormVM<NoteModel>, noteId: string, save: number): void {
    const entry = this.#formSaves.get(form);
    if (entry?.noteId === noteId && entry.save === save) this.#formSaves.delete(form);
    const saves = this.#noteSaves.get(noteId);
    if (saves === undefined) return;
    saves.running.delete(save);
    const held = saves.held;
    const show =
      held !== null &&
      held.save > saves.shown &&
      [...saves.running].every((other) => held.save > other);
    if (held !== null && show) {
      saves.shown = held.save;
      saves.held = null;
    }
    this.#forgetSettled(noteId, saves);
    if (held !== null && show) this.#showSaved(held.source, held.saved);
  }

  #forgetSettled(noteId: string, saves: NoteSaves): void {
    // With no save running, a later save outnumbers every earlier one.
    if (saves.running.size === 0) this.#noteSaves.delete(noteId);
  }

  #addTag(): void {
    const trimmed = this.#tagDraft.trim();
    if (trimmed.length === 0) return;
    if (this.draft.tags.some((t) => t.toLowerCase() === trimmed.toLowerCase()))
      return;
    this.draft = { ...this.draft, tags: [...this.draft.tags, trimmed] };
    this.tagDraft = "";
    this.#tagSearch.search();
  }

  #removeTag(tag: string): void {
    if (tag.length === 0) return;
    this.draft = {
      ...this.draft,
      tags: this.draft.tags.filter(
        (t) => t.toLowerCase() !== tag.toLowerCase(),
      ),
    };
    this.#tagSearch.search();
  }

  #emitDraftChanges(): void {
    // stable-command rebinding: also fire for ``approveCommand`` /
    // ``denyCommand`` whose getters delegate to the inner ``#form`` (and to
    // ``#noopCommand`` before bindTo). Without this, bindings keep the
    // stale references after the form is rebound.
    //
    // derived-tag notification parity (cross-flavor parity): ``tagsText`` is a derived
    // accessor that re-projects on every draft mutation; without firing
    // PropertyChanged here any consumer subscribed specifically to
    // ``tagsText`` (e.g. a chip-strip label) would miss notifications.
    // Mirrors the C# emission list (``TagsText``) and the Python
    // ``tags_text`` DerivedProperty (which re-emits via ``_self_subject``).
    for (const name of [
      "draft",
      "snapshot",
      "isDirty",
      "isValid",
      "titleError",
      "tagsText",
      "tagSuggestions",
      "tagSuggestionsText",
      "approveCommand",
      "denyCommand",
    ]) {
      this._notifyPropertyChanged(name);
    }
    // These predicates read the draft and the bound note, so a command-only
    // binding (such as the Mod+S hotkey) needs canExecuteChanged to see the
    // new state, as the triggers do in the other flavors.
    this.#approveCommand.raiseCanExecuteChanged();
    this.#addTagCommand.raiseCanExecuteChanged();
    this.#removeTagCommand.raiseCanExecuteChanged();
  }

  #emitTagSuggestionChanges(): void {
    for (const name of ["tagSuggestions", "tagSuggestionsText"]) {
      this._notifyPropertyChanged(name);
    }
  }

  protected override _onDispose(): void {
    // kept in the hook: the form is replaced after creation (by each new draft), and
    // the settling forms are added and removed after creation, so the hook releases them.
    this.#form?.dispose();
    for (const form of this.#settling.keys()) form.dispose();
    this.#settling.clear();
    super._onDispose();
  }

  static builder(): NoteFormVMBuilder {
    return new NoteFormVMBuilder();
  }
}

export class NoteFormVMBuilder {
  #name: string | null = null;
  #hint = "";
  #hub: IMessageHub | null = null;
  #dispatcher: IDispatcher | null = null;
  #repo: INoteRepository | typeof SENTINEL = SENTINEL;
  #notificationHub: INotificationHub | null = null;

  constructor(from?: NoteFormVMBuilder) {
    if (from) {
      this.#name = from.#name;
      this.#hint = from.#hint;
      this.#hub = from.#hub;
      this.#dispatcher = from.#dispatcher;
      this.#repo = from.#repo;
      this.#notificationHub = from.#notificationHub;
    }
  }

  name(value: string): NoteFormVMBuilder {
    const b = new NoteFormVMBuilder(this);
    b.#name = value;
    return b;
  }

  hint(value: string): NoteFormVMBuilder {
    const b = new NoteFormVMBuilder(this);
    b.#hint = value;
    return b;
  }

  services(hub: IMessageHub, dispatcher: IDispatcher): NoteFormVMBuilder {
    const b = new NoteFormVMBuilder(this);
    b.#hub = hub;
    b.#dispatcher = dispatcher;
    return b;
  }

  repository(repo: INoteRepository): NoteFormVMBuilder {
    const b = new NoteFormVMBuilder(this);
    b.#repo = repo;
    return b;
  }

  notificationHub(hub: INotificationHub): NoteFormVMBuilder {
    const b = new NoteFormVMBuilder(this);
    b.#notificationHub = hub;
    return b;
  }

  build(): NoteFormVM {
    if (this.#name === null) throw new Error("name is required");
    if (this.#hub === null || this.#dispatcher === null)
      throw new Error("services (hub + dispatcher) are required");
    if (this.#repo === SENTINEL) throw new Error("repository is required");
    return new NoteFormVM({
      name: this.#name,
      hint: this.#hint,
      hub: this.#hub,
      dispatcher: this.#dispatcher,
      repository: this.#repo,
      notificationHub: this.#notificationHub,
    });
  }
}
