/**
 * NoteVM — leaf VM for a single note.
 *
 * Capabilities (scenario §6.2): ISelectable, IClosable, IDeletable<NoteVM>,
 * ISavable<NoteVM>, IReconstructable.
 *
 * `closeCommand` invokes a host-supplied close callback (the host wires it to
 * `NotesViewVM.current = null` so the form clears). This avoids back-
 * references from the leaf to its container. Same pattern as the C# / Python
 * flavors.
 */
import {
  ComponentVMOf,
  AsyncRelayCommand,
  ConfirmationDecoratorCommand,
  ConstructionStatus,
  declareCapabilities,
  RelayCommand,
  type ICommand,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";
import {
  type INotificationHub,
  Notification,
  NotificationType,
} from "@thekaveh/vmx/notifications";

import type { NoteModel } from "../models/noteModel.js";

type NoteHandler = (vm: NoteVM) => void | Promise<void>;

export class NoteVM extends ComponentVMOf<NoteModel> {
  readonly #onClose: NoteHandler | null;
  readonly #onDelete: NoteHandler | null;
  readonly #onSave: NoteHandler | null;
  readonly #confirmDelete: ((vm: NoteVM) => Promise<boolean>) | null;
  readonly #notificationHub: INotificationHub | null;
  readonly #closeCommand: RelayCommand;
  readonly #saveCommand: AsyncRelayCommand;
  readonly #innerDeleteCommand: AsyncRelayCommand;
  readonly #deleteCommand: ICommand;
  #publishedTitle: string;
  #publishedStarred: boolean;

  constructor(opts: {
    name: string;
    hint?: string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    model: NoteModel;
    onClose?: NoteHandler | null;
    onDelete?: NoteHandler | null;
    onSave?: NoteHandler | null;
    confirmDelete?: ((vm: NoteVM) => Promise<boolean>) | null;
    notificationHub?: INotificationHub | null;
  }) {
    super({
      name: opts.name,
      hint: opts.hint,
      hub: opts.hub,
      dispatcher: opts.dispatcher,
      model: opts.model,
    });
    this.#publishedTitle = opts.model.title;
    this.#publishedStarred = opts.model.starred;
    this.#onClose = opts.onClose ?? null;
    this.#onDelete = opts.onDelete ?? null;
    this.#onSave = opts.onSave ?? null;
    this.#confirmDelete = opts.confirmDelete ?? null;
    this.#notificationHub = opts.notificationHub ?? null;
    declareCapabilities(
      this,
      "ISelectable",
      "IClosable",
      "IDeletable",
      "ISavable",
      "IReconstructable",
    );

    this.#closeCommand = this.own(
      RelayCommand.builder()
        .predicate(() => this.canClose())
        .task(() => this.close())
        .build(),
    );
    this.#saveCommand = this.own(
      AsyncRelayCommand.builder()
        .predicate(() => this.canSave(this))
        .task(async () => { await this.#performSave(this); })
        .build(),
    );
    // Spec §5.2.8 / §6.2: when a confirm-delete delegate is wired, wrap the
    // delete in a ConfirmationDecoratorCommand. The inner command invokes
    // `#performDelete`, which posts a "Note deleted" notification (if a hub
    // is wired) and calls the host delete callback.
    this.#innerDeleteCommand = this.own(
      AsyncRelayCommand.builder()
        .predicate(() => this.canDelete(this))
        .task(async () => { await this.#performDelete(this); })
        .build(),
    );
    // The confirmation wrapper does not own its inner command (ADR-0134), so the
    // inner command is registered once above, and the wrapper is registered only
    // when a delegate wraps it. Without one, both names hold the inner command.
    this.#deleteCommand =
      this.#confirmDelete !== null
        ? this.own(
            new ConfirmationDecoratorCommand(
              this.#innerDeleteCommand,
              () => this.#confirmDelete!(this),
            ),
          )
        : this.#innerDeleteCommand;
  }

  async #performDelete(item: NoteVM): Promise<void> {
    if (!this.canDelete(item)) return;
    if (this.#onDelete !== null) await this.#onDelete(item);
    if (this.#notificationHub !== null) {
      void this.#notificationHub.post(
        new Notification(NotificationType.Notification, `Note deleted: “${item.title}”`),
      );
    }
  }

  /**
   * Publishes `title` and `starred` after `model` when they changed. It compares
   * them with the last published values, not with the previous model, because a
   * `model` subscriber can assign a newer model first (CVM-013, ADR-0396).
   */
  protected override _setModel(value: NoteModel): void {
    super._setModel(value);
    if (this.title !== this.#publishedTitle) {
      this.#publishedTitle = this.title;
      this._notifyPropertyChanged("title");
    }
    if (this.starred !== this.#publishedStarred) {
      this.#publishedStarred = this.starred;
      this._notifyPropertyChanged("starred");
    }
  }

  /** Note id (proxy on `model`). */
  get noteId(): string {
    return this.model.id;
  }

  get title(): string {
    return this.model.title;
  }

  get body(): string {
    return this.model.body;
  }

  get starred(): boolean {
    return this.model.starred;
  }

  get tags(): readonly string[] {
    return this.model.tags;
  }

  // ── IClosable ─────────────────────────────────────────────────────────────

  canClose(): boolean {
    return this.status === ConstructionStatus.Constructed;
  }

  close(): void {
    if (this.#onClose !== null) this.#onClose(this);
  }

  // ── IDeletable<NoteVM> ────────────────────────────────────────────────────

  canDelete(item: NoteVM): boolean {
    return item === this && this.status === ConstructionStatus.Constructed;
  }

  delete(item: NoteVM): void {
    if (!this.canDelete(item)) return;
    this.#innerDeleteCommand.execute();
  }

  // ── ISavable<NoteVM> ──────────────────────────────────────────────────────

  canSave(item: NoteVM): boolean {
    return item === this && this.status === ConstructionStatus.Constructed;
  }

  save(item: NoteVM): void {
    if (!this.canSave(item)) return;
    this.#saveCommand.execute();
  }

  async #performSave(item: NoteVM): Promise<void> {
    if (!this.canSave(item)) return;
    if (this.#onSave !== null) await this.#onSave(item);
  }

  get closeCommand(): ICommand {
    return this.#closeCommand;
  }

  get saveCommand(): ICommand {
    return this.#saveCommand;
  }

  get deleteCommand(): ICommand {
    return this.#deleteCommand;
  }
}
