/**
 * FormVM<TM> — snapshot/revert edit lifecycle ViewModel.
 *
 * See spec/20-form-vm.md and ADR-0030.
 */
import { Subject } from "rxjs";
import type { Observable } from "rxjs";
import { BuilderValidationError } from "../builders/exceptions.js";
import { isUnset } from "../builders/required.js";
import { patchState } from "../builders/builderState.js";
import { RelayCommand } from "../commands/relayCommand.js";
import { FormRevertedMessage } from "../messages/formReverted.js";
import { PropertyChangedMessage } from "../messages/propertyChanged.js";
import type { IMessage } from "../messages/types.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";
import type { IMessageHub } from "../services/messageHub.js";
import { NullMessageHub } from "../services/nullMessageHub.js";
import { defaultSnapshotError, type SnapshotPhase } from "./cloneDiagnostics.js";
import { deepEquals } from "./structuralEquality.js";

// The native nodes of registered reactive state (R15.1). `isDirty` reads the model and the snapshot, `isValid` the errors.
const MODEL: readonly string[] = ["model"];
const SNAPSHOT: readonly string[] = ["snapshot"];
const ERRORS: readonly string[] = ["errors"];
const IS_APPROVING: readonly string[] = ["isApproving"];

/** Consumer-supplied async persister delegate. Throw on failure. */
export type Persister<TM> = (model: TM) => Promise<void>;

/**
 * Optional custom snapshot function. Defaults to `structuredClone`. Pair a
 * custom implementation with a matching {@link ModelEquals} predicate so
 * snapshot, revert, and dirty-tracking semantics stay aligned.
 */
export type Snapshotter<TM> = (model: TM) => TM;

/** Derives the next pristine model from the captured, persisted value. */
export type ResetOnApproved<TM> = (model: TM) => TM;

/** Field-level validator. Return a string error, or null/undefined when valid. */
export type FieldValidator<TM> = (model: TM) => string | null | undefined;

/** Model-level validator returning field-name errors. Null entries clear fields. */
export type ModelValidator<TM> = (model: TM) => Record<string, string | null | undefined>;

/**
 * Optional custom equality predicate for dirty-tracking. Returns `true` when
 * `a` and `b` are considered the *same* (i.e. the form is clean). Defaults to
 * {@link deepEquals}.
 */
export type ModelEquals<TM> = (a: TM, b: TM) => boolean;

/**
 * The result of preparing a model update (§5.4): the next model and error map,
 * and the dirty and valid state before and after it. The dirty state is
 * computed in strict mode only and is false otherwise (§5.2). Every consumer
 * callback the update needs has already run, so committing it runs none.
 */
interface PreparedUpdate<TM> {
  readonly model: TM;
  readonly errors: Record<string, string>;
  readonly wasDirty: boolean;
  readonly wasValid: boolean;
  readonly isDirty: boolean;
}

/**
 * A prepared reset (§5.6): the live model and the new snapshot, each an
 * independent copy of the initial model, with the validation of the live
 * model. The dirty state is computed in strict mode only.
 */
interface PreparedReset<TM> extends PreparedUpdate<TM> {
  readonly snapshot: TM;
}

/**
 * An update queued during an approval's pre-publication window (§5.3): set a
 * model, reset, or deny. It replays as a new call after `onApproved`.
 */
type QueuedUpdate<TM> =
  | { readonly kind: "set"; readonly model: TM }
  | { readonly kind: "reset"; readonly initial: TM }
  | { readonly kind: "deny" };

/**
 * The persister start of a nested approval (§5.4, ADR-0180). `run` calls the
 * persister. `release` frees the approval without calling it after a failed
 * send (ADR-0216). `announced` is set once its admission notification is sent.
 */
interface ApprovalStart {
  readonly run: () => void;
  readonly release: () => void;
  announced: boolean;
}

/**
 * The notifications of one or more updates or approval admissions, in the
 * order they are sent (§5.4, ADR-0180): every error map first, then the other
 * notifications, then the persister starts of nested approvals.
 */
interface Notices {
  readonly errors: Array<() => void>;
  readonly afterScope: Array<() => void>;
  readonly starts: ApprovalStart[];
}

function noNotices(): Notices {
  return { errors: [], afterScope: [], starts: [] };
}

function appendNotices(target: Notices, source: Notices): void {
  target.errors.push(...source.errors);
  target.afterScope.push(...source.afterScope);
  target.starts.push(...source.starts);
}

/** Constructor options for FormVM. */
export interface FormVMOptions<TM> {
  /** Initial domain model; also becomes the initial snapshot. */
  initial: TM;
  /** Async persist delegate. Throw on failure. */
  persister: Persister<TM>;
  /** Message hub. Defaults to NullMessageHub.INSTANCE. */
  hub?: IMessageHub;
  /**
   * When true, `approveCommand.canExecute()` returns false when `isDirty` is false.
   * Default: false.
   */
  strict?: boolean;
  /**
   * Custom snapshot function. Defaults to `structuredClone` — a structured
   * deep clone; nested references are independent between Model and Snapshot.
   * Supply a custom snapshotter if you need shallow semantics or your model
   * contains values structuredClone cannot serialize, and pair it with a
   * matching `equals` predicate. A built-in clone failure is rethrown with the
   * FormVM phase and, when safely determinable, the owning top-level field;
   * the native error remains available as `cause`. Errors from a supplied
   * snapshotter pass through unchanged.
   */
  snapshotter?: Snapshotter<TM>;
  /**
   * Custom equality predicate for dirty-tracking (`isDirty = !equals(model,
   * snapshot)`). Defaults to {@link deepEquals}, a structural deep-equal that
   * matches what the default `structuredClone` snapshotter clones (handles
   * Date/Map/Set/BigInt/circular refs). Supply your own to compare on a subset
   * of fields or with reference semantics. A `setModel` compares the candidate
   * with the live model. Only a strict form's updates also compare with the
   * snapshot (spec/20 §5.2, ADR-0216).
   */
  equals?: ModelEquals<TM>;
  /** Optional field validators keyed by idiomatic field/property name. */
  validators?: Record<string, FieldValidator<TM>>;
  /** Optional model-level validator returning field-name errors. */
  modelValidator?: ModelValidator<TM>;
  /** Optional post-persist callback that derives the next pristine model. */
  resetOnApproved?: ResetOnApproved<TM>;
}

/**
 * ViewModel that wraps a mutable domain model with an edit lifecycle.
 *
 * Captures a snapshot at construction; allows mutation via {@link setModel};
 * provides {@link denyCommand} (revert) and {@link approveCommand} (persist).
 */
export class FormVM<TM> {
  readonly #persister: Persister<TM>;
  readonly #snapshotter: Snapshotter<TM>;
  readonly #usesDefaultSnapshotter: boolean;
  readonly #equals: ModelEquals<TM>;
  readonly #validators: Record<string, FieldValidator<TM>>;
  readonly #modelValidator: ModelValidator<TM> | null;
  readonly #resetOnApproved: ResetOnApproved<TM> | null;
  readonly #strict: boolean;
  readonly #hub: IMessageHub;

  #model: TM;
  #snapshot: TM;
  #errors: Record<string, string>;
  #disposed = false;
  #activeSyncOperations = 0;
  #teardownPending = false;
  // Single-flight admission (§5.3): set when an approval is admitted, cleared
  // when it settles. Disposal leaves it set; a disposed form is inert anyway.
  #approvalInFlight = false;
  // The approval's pre-publication window (§5.3): open from the start of the
  // post-persist commit until onApproved delivery starts. A setModel, reset or
  // deny made inside it is prepared, then queued in #queuedUpdates, and replays
  // after onApproved.
  #approvalPrePublishing = false;
  #queuedUpdates: QueuedUpdate<TM>[] = [];
  // Reset commits (§5.6): advanced by each committed reset. An approval
  // captures it at admission; a different value at its commit means a reset
  // superseded the post-persist commit.
  #resetCount = 0;
  // Update generation (§5.4): advanced by every committed state change (an
  // assignment, a revert, or an approval snapshot advance or reset) and by
  // every update queued during approval publication (§5.3). A preparation that
  // finishes under a newer generation is stale.
  #generation = 0;
  // Nested updates (§5.4, ADR-0180): the setModel and deny frames that are
  // running their preparation or committing. A call nested in one of them
  // queues its notifications in #pendingNotices for the outermost frame.
  #preparationDepth = 0;
  #pendingNotices = noNotices();
  // True while the outermost update sends its error maps. An update made from
  // an errorsChanged observer then queues its notifications in
  // #scopedNotices; its error maps follow the current ones, and the rest
  // follows the outer update's notifications.
  #deliveringErrors = false;
  #scopedNotices = noNotices();

  readonly #onApproved = new Subject<TM>();
  readonly #approveErrors = new Subject<unknown>();
  readonly #errorsChanged = new Subject<Record<string, string>>();
  readonly #canExecuteTrigger = new Subject<void>();

  readonly denyCommand: RelayCommand;
  readonly approveCommand: RelayCommand;

  /**
   * Entry point for the immutable fluent builder. Mirrors the
   * `.builder()` convention used by the other VM family members
   * (`ComponentVM`, `CompositeVM`, …). See ADR-0035 §2 FV1 / FV2. An `initial`
   * argument sets the domain model, as `.initial()` does, so `TM` is inferred
   * from it (ADR-0328).
   */
  static builder<TM>(initial?: TM): FormVMBuilder<TM> {
    const b = new FormVMBuilder<TM>();
    return arguments.length === 0 ? b : b.initial(initial as TM);
  }

  constructor(options: FormVMOptions<TM>) {
    const {
      initial,
      persister,
      hub,
      strict = false,
      snapshotter,
      equals,
      validators,
      modelValidator,
      resetOnApproved,
    } = options;

    if (initial === null || initial === undefined) {
      throw new Error("initial must not be null or undefined");
    }
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition
    if (persister === null || persister === undefined) {
      throw new Error("persister must not be null or undefined");
    }

    this.#persister = persister;
    this.#hub = hub ?? NullMessageHub.INSTANCE;
    this.#strict = strict;
    this.#usesDefaultSnapshotter = snapshotter === undefined;
    this.#snapshotter = snapshotter ?? ((m: TM) => structuredClone(m));
    this.#equals = equals ?? ((a: TM, b: TM) => deepEquals(a, b));
    this.#validators = fieldRecord(validators);
    this.#modelValidator = modelValidator ?? null;
    this.#resetOnApproved = resetOnApproved ?? null;

    this.#model = initial;
    this.#snapshot = this.#takeSnapshot(initial, "construction");
    // The same preparation as an update (§5.4): a throwing validator fails
    // construction, so no form exists.
    this.#errors = this.#validate(initial);

    this.denyCommand = markLibraryCommand(
      RelayCommand.builder()
        .task(() => this.#deny())
        .build(),
    );

    this.approveCommand = markLibraryCommand(
      RelayCommand.builder()
        .task(() => {
          // Fire-and-forget: ApproveCommand.execute() is synchronous (void), so a
          // rejecting persister cannot propagate to the caller. Surface it on the
          // approveErrors channel instead of swallowing it (VMX-008) — a bare
          // `void` here would also turn the rejection into a fatal unhandled
          // rejection on Node >= 15. Callers who want to await the failure inline
          // use approveAsync() directly.
          void this.approveAsync().catch((err: unknown) => {
            // A failure observed after disposal is intentionally dropped. If an
            // observer disposes reentrantly while this admitted publication is in
            // flight, defer teardown until every current observer has received it.
            if (this.#disposed) return;
            this.#beginSyncOperation();
            try {
              this.#approveErrors.next(err);
            } finally {
              this.#endSyncOperation();
            }
          });
        })
        // While an approval is in flight the command is disabled, so execute()
        // refuses a second approval before reaching the task (§5.3).
        .predicate(() =>
          !this.#approvalInFlight && this.isValid && (!this.#strict || this.isDirty))
        .triggers(this.#canExecuteTrigger)
        .build(),
    );
  }

  // ── Properties ─────────────────────────────────────────────────────────────

  /** Live, editable model. Set via {@link setModel} to mutate. */
  get model(): TM {
    nativeTracking?.track(this, "model");
    return this.#model;
  }

  /** Read-only snapshot captured at construction (until next approve). */
  get snapshot(): TM {
    nativeTracking?.track(this, "snapshot");
    return this.#snapshot;
  }

  /**
   * True when `model` is structurally not equal to `snapshot`.
   * Uses the injectable `equals` predicate (default {@link deepEquals}).
   */
  get isDirty(): boolean {
    const native = nativeTracking;
    native?.track(this, "model");
    native?.track(this, "snapshot");
    return !this.#equals(this.#model, this.#snapshot);
  }

  /** Current validation errors keyed by field/property name. */
  get errors(): Record<string, string> {
    nativeTracking?.track(this, "errors");
    return { ...this.#errors };
  }

  /** True when the current model has no validation errors. */
  get isValid(): boolean {
    nativeTracking?.track(this, "errors");
    return Object.keys(this.#errors).length === 0;
  }

  /**
   * True from an admitted approval until it settles (§5.3), and false after
   * {@link dispose}. It reads the same in-flight mark as the approve predicate.
   * `approveCommand.canExecuteChanged` announces its changes, at admission and
   * at settlement.
   */
  get isApproving(): boolean {
    nativeTracking?.track(this, "isApproving");
    return !this.#disposed && this.#approvalInFlight;
  }

  /** Observable that emits the current model after each successful persist. */
  get onApproved(): Observable<TM> {
    return this.#onApproved.asObservable();
  }

  /**
   * Observable that surfaces the error thrown by the persister when the approve
   * COMMAND (`approveCommand.execute()`) fails. That path is fire-and-forget
   * (`RelayCommand.execute` is `void`), so a rejection cannot propagate to the
   * caller — it is emitted here instead of being swallowed. The
   * awaitable {@link approveAsync} path keeps its throw behavior; await it
   * directly to handle the failure inline. Completes on {@link dispose}.
   */
  get approveErrors(): Observable<unknown> {
    return this.#approveErrors.asObservable();
  }

  /** Emits only when the effective validation error map changes. */
  get errorsChanged(): Observable<Record<string, string>> {
    return this.#errorsChanged.asObservable();
  }

  /** Return the current validation error for a field, if any. */
  fieldError(field: string): string | undefined {
    nativeTracking?.track(this, "errors");
    return ownValue(this.#errors, field);
  }

  // ── Mutation ───────────────────────────────────────────────────────────────

  /**
   * Replaces the current model. May change `isDirty`; in strict mode fires
   * `approveCommand.canExecuteChanged` on dirty transitions.
   * A call begun after disposal returns before inspecting the candidate.
   *
   * The update is failure-atomic (§5.4): the equality comparisons and the
   * validators run before anything is committed. If one throws, the error
   * propagates and the form is unchanged, with nothing published. If a
   * callback disposes the form or commits another update, this call commits
   * and publishes nothing.
   *
   * A call made from `resetOnApproved`, the approval's snapshotter or
   * validators, or a settlement `errorsChanged` or `canExecuteChanged`
   * observer is queued (§5.3, ADR-0174). It runs the same preparation first,
   * so a failure still reaches the caller, but it commits and publishes
   * nothing until it replays after `onApproved`.
   *
   * A call made from a preparation callback of another `setModel` or deny,
   * or from an `errorsChanged` observer of one, commits at once but returns
   * before its notifications. The outermost update sends them before it
   * returns, and drops them once the form is disposed (§5.4, ADR-0180).
   */
  setModel(model: TM): void {
    // R5.7, R15.2: an update is one publication. Its callbacks run untracked, and the announcements of their own writes
    // follow the update's notifications.
    operate("setModel()", this, Self.#setModel, model);
  }

  static #setModel<T>(this: void, form: FormVM<T>, model: T): void {
    if (form.#disposed) return;
    // Reject a missing model before any deferral (spec/20 §5.2), so a null
    // queued during approval settlement cannot fail that approval later.
    if (model === null || model === undefined) {
      throw new Error("model must not be null or undefined");
    }
    form.#runUpdate((own) => form.#applySetModel(model, own));
  }

  #applySetModel(model: TM, own: Notices): void {
    // Preparation: every consumer callback runs before any commit.
    const generation = this.#generation;
    const unchanged = this.#equals(this.#model, model);
    if (this.#approvalPrePublishing) {
      // §5.3: prepare at call time so a failure reaches this caller. An
      // equal candidate is still queued, because an earlier queued update
      // can change the model before this one replays. The replay prepares
      // again, so the result here is discarded.
      this.#prepare(model);
      this.#enqueue(generation, { kind: "set", model });
      return;
    }
    if (unchanged) return;
    const update = this.#prepare(model);
    if (this.#isStale(generation)) return;

    // Commit in one step, then queue the notifications; no consumer callback
    // runs between.
    const errorsChanged = this.#commit(update.model, update.errors);
    if (errorsChanged) {
      const errors = { ...update.errors };
      own.errors.push(() => this.#errorsChanged.next(errors));
    }
    if (this.#approveStateChanged(update)) {
      own.afterScope.push(() => this.#canExecuteTrigger.next());
    }
    const message = PropertyChangedMessage.create(this, "FormVM", "model");
    own.afterScope.push(() => this.#send(message));
  }

  /**
   * Replaces the model and the snapshot together with `initial`, without
   * persisting (§5.6). The form then has no dirty state, and its errors are the
   * validation of `initial`. It publishes the notifications of a `setModel`,
   * and no `FormRevertedMessage`. A disposed form ignores the call. A null
   * `initial` throws.
   *
   * A reset is an update: it is failure-atomic, it commits even when `initial`
   * equals the current model, and the calls it may make from a callback follow
   * the rules of {@link setModel} (§5.3, §5.4). A reset that commits while an
   * approval is in flight supersedes that approval's post-persist commit. The
   * approval still settles and publishes `onApproved` for the value it saved,
   * but it does not call `resetOnApproved` and does not advance the snapshot
   * (§5.1, §5.6).
   */
  reset(initial: TM): void {
    operate("reset()", this, Self.#reset, initial);
  }

  static #reset<T>(this: void, form: FormVM<T>, initial: T): void {
    if (form.#disposed) return;
    if (initial === null || initial === undefined) {
      throw new Error("initial must not be null or undefined");
    }
    form.#runUpdate((own) => form.#applyReset(initial, own));
  }

  #applyReset(initial: TM, own: Notices): void {
    // Preparation: every consumer callback runs before any commit (§5.6 rule 2).
    const generation = this.#generation;
    const update = this.#prepareReset(initial);
    if (this.#approvalPrePublishing) {
      // §5.3: prepared at call time, committed when it replays.
      this.#enqueue(generation, { kind: "reset", initial });
      return;
    }
    if (this.#isStale(generation)) return;

    // Commit in one step, then queue the notifications; no consumer callback
    // runs between. The order is the §5.2 order of any other update, not the
    // deny order of §8, and no FormRevertedMessage is sent (§5.6 rule 5).
    const errorsChanged = this.#commitReset(update);
    if (errorsChanged) {
      const errors = { ...update.errors };
      own.errors.push(() => this.#errorsChanged.next(errors));
    }
    if (this.#approveStateChanged(update)) {
      own.afterScope.push(() => this.#canExecuteTrigger.next());
    }
    const message = PropertyChangedMessage.create(this, "FormVM", "model");
    own.afterScope.push(() => this.#send(message));
  }

  // ── Async core ─────────────────────────────────────────────────────────────

  /**
   * Awaitable approve flow. Invokes the persister, advances `snapshot` on success,
   * and fires `onApproved`. Throws when the persister throws (no state mutation).
   * Only one approval runs at a time: a call made while another is in flight
   * returns without persisting, mutating, throwing, or emitting (§5.3).
   *
   * A `setModel`, `reset` or deny queued during the post-persist commit or
   * settlement replays after `onApproved` (or after a failed commit's
   * settlement). If a replay throws, the later ones still run, and the first
   * replay failure is thrown here after the last one, unless the approval
   * already failed.
   *
   * A call made from a preparation callback of a `setModel` or deny, or from
   * an `errorsChanged` observer of one, is admitted at once. Its
   * `canExecuteChanged` and its persister call wait for the outermost update
   * (§5.4, ADR-0180). A `dispose()` before the persister starts prevents the
   * call, and the returned promise then resolves (§10). When a send of that
   * update's notifications fails, the approval is released without calling
   * the persister, and the returned promise resolves (§5.4, ADR-0216).
   */
  approveAsync(): Promise<void> {
    return operate("approveAsync()", this, Self.#approveAsync, undefined, "call");
  }

  // The asynchronous bodies are static and take the receiver, so a call without one still rejects instead of throwing.
  static async #approveAsync<T>(this: void, form: FormVM<T>): Promise<void> {
    await form.#approve();
  }

  /**
   * Like {@link approveAsync}, but resolves `true` only when this call's
   * persister completed and its post-persist commit was applied. It resolves
   * `false` when the call was refused (disposed, invalid, or another approval
   * in flight), released before its persister started, when a reset that
   * committed since admission superseded its commit, or when disposal
   * suppressed the commit. Failures reject exactly as `approveAsync` does.
   */
  tryApproveAsync(): Promise<boolean> {
    return operate("tryApproveAsync()", this, Self.#tryApproveAsync, undefined, "call");
  }

  static async #tryApproveAsync<T>(this: void, form: FormVM<T>): Promise<boolean> {
    return form.#approve();
  }

  /**
   * The approval flow of {@link approveAsync} and {@link tryApproveAsync}. It
   * resolves with whether this call committed (see `tryApproveAsync`).
   */
  async #approve(): Promise<boolean> {
    // A disposed form is a full no-op — the persister must not be invoked
    // (symmetric with the deny guard).
    if (this.#disposed) return false;
    if (!this.isValid) return false;
    // A refused call is observably the same as approving an invalid form,
    // whether it comes from a caller, the persister, or an observer.
    if (this.#approvalInFlight) return false;

    // Admission: mark the approval in flight before the capture and the
    // persister call, then announce the disabled command once.
    this.#approvalInFlight = true;
    const current = this.#model;
    const admittedResets = this.#resetCount;
    if (this.#isNested()) {
      nativeTracking?.commit(this, IS_APPROVING);
      // §5.4: the outermost update sends the admission notification, then
      // calls the persister after the rest of its queue.
      return new Promise<boolean>((resolve, reject) => {
        const start: ApprovalStart = {
          run: () => {
            void this.#runAdmitted(current, admittedResets).then(resolve, reject);
          },
          release: () => {
            this.#releaseNestedApproval(start);
            resolve(false);
          },
          announced: false,
        };
        this.#takeNotices({
          errors: [],
          afterScope: [() => {
            start.announced = true;
            this.#canExecuteTrigger.next();
          }],
          starts: [start],
        });
      });
    }
    try {
      operate(null, this, Self.#publishApproving);
    } catch (error: unknown) {
      // The publication failed (R9.6), so no approval follows that would settle.
      this.#settleFailedApproval();
      throw error;
    }
    return this.#runAdmitted(current, admittedResets);
  }

  /**
   * Releases a nested approval whose persister has not started, after a
   * failed send of the outermost update's queue (§5.4 rule 7, ADR-0216). The
   * in-flight mark clears. The command is re-announced once when the
   * admission was announced, and a failure of that send is discarded.
   */
  #releaseNestedApproval(start: ApprovalStart): void {
    this.#approvalInFlight = false;
    nativeTracking?.commit(this, IS_APPROVING);
    if (!start.announced || this.#disposed) return;
    try {
      this.#canExecuteTrigger.next();
    } catch {
      // Discarded: the failure that stopped the queue propagates instead.
    }
  }

  /**
   * Runs an admitted approval: calls the persister, then commits and settles.
   * A form disposed since admission, by an admission observer or before a
   * nested approval's start, never calls the persister (§10). Resolves true
   * when the post-persist commit was applied (see `tryApproveAsync`).
   */
  async #runAdmitted(current: TM, admittedResets: number): Promise<boolean> {
    if (this.#disposed) return false;

    try {
      // May throw — intentional. No state mutation if this throws.
      await this.#persister(current);
    } catch (error: unknown) {
      // Failure or cancellation settles the approval before the error reaches
      // its one channel: this awaiter, or approveErrors on the command path.
      this.#settleFailedApproval();
      throw error;
    }

    // dispose() may have run during the await; rxjs would silently no-op
    // the emissions below, but the snapshot advance is a real state
    // mutation on a disposed form (C#/Python guard identically). The
    // analyzer narrows #disposed from the entry guard, but the await is a
    // genuine interleaving point.
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition
    if (this.#disposed) return false;

    // §5.3: the pre-publication window opens with the post-persist commit, so a
    // setModel, reset or deny from the reset, the snapshotter, a validator, or a
    // settlement observer is queued.
    this.#approvalPrePublishing = true;
    this.#beginSyncOperation();
    let committed = false;
    let failure: { readonly error: unknown } | undefined;
    try {
      const native = nativeTracking;
      committed = native === null
        ? this.#commitAndPublishApproval(current, admittedResets)
        // R15.2: the commit and its deliveries are one publication of their own, in this later job.
        : native.run(null, "publication", () => this.#commitAndPublishApproval(current, admittedResets));
    } catch (error: unknown) {
      failure = { error };
    } finally {
      this.#approvalPrePublishing = false;
      this.#endSyncOperation();
    }

    // The queued updates replay after the publication scope ends. A failure
    // the approval already carries wins over a replay failure.
    const replayFailure = this.#replayQueuedUpdates();
    const routed = failure ?? replayFailure;
    if (routed !== undefined) throw routed.error;
    return committed;
  }

  /**
   * Commits a persisted approval, then publishes its settlement and
   * `onApproved`. A failed commit settles the approval as failed and rethrows.
   * Runs inside the pre-publication window and closes it before `onApproved`
   * delivery, or before a failed settlement's notification. Returns whether the
   * commit was applied: false when a reset that committed since admission
   * superseded it (§5.6 rule 7). The return stays true when a later observer
   * disposes the form.
   */
  #commitAndPublishApproval(current: TM, admittedResets: number): boolean {
    // Success: atomically install the configured reset state, or preserve the
    // legacy snapshot-advance behavior when no reset is configured. A reset
    // that committed since admission supersedes both (§5.6 rule 7), and the
    // state it left stands. Reset calls made inside this synchronous commit are
    // queued (§5.3), so none can commit between this check and the install.
    let errorsChanged = false;
    let applied = false;
    try {
      if (this.#resetCount === admittedResets) {
        if (this.#resetOnApproved !== null) {
          // Prepare callback output, two independent values, and validation
          // before committing any local field. A failure therefore leaves
          // state intact.
          const reset = this.#resetOnApproved(current);
          const nextModel = this.#takeSnapshot(reset, "approve reset model");
          const nextSnapshot = this.#takeSnapshot(reset, "approve reset snapshot");
          const nextErrors = this.#validate(nextModel);

          this.#snapshot = nextSnapshot;
          errorsChanged = this.#commit(nextModel, nextErrors);
        } else {
          this.#snapshot = this.#takeSnapshot(current, "approve snapshot advance");
          this.#generation += 1;
        }
        nativeTracking?.commit(this, SNAPSHOT);
        applied = true;
      }
    } catch (error: unknown) {
      // A failed reset or snapshot advance commits nothing and settles the
      // approval exactly like a persister failure. The window ends with the
      // failure, so the failed settlement's observers update directly.
      this.#approvalPrePublishing = false;
      this.#settleFailedApproval();
      throw error;
    }

    // Settlement: clear the mark first, so every notification below reaches
    // an idle form and an approval started by an observer is admitted.
    this.#approvalInFlight = false;
    nativeTracking?.commit(this, IS_APPROVING);
    if (errorsChanged) {
      this.#errorsChanged.next({ ...this.#errors });
      // A synchronous observer may dispose the form reentrantly.
      if (this.#disposed) return applied;
    }
    // Exactly one notification per settlement. It also covers any
    // strict-mode dirty or validity change the commit made.
    this.#canExecuteTrigger.next();
    // A synchronous observer may dispose the form reentrantly.
    if (this.#disposed) return applied;
    this.#approvalPrePublishing = false;

    // Emit the value that was actually persisted (parity with C#'s captured
    // `current`): a SetModel racing the persister await must not swap the
    // approved payload for a newer un-persisted model.
    this.#onApproved.next(current);
    return applied;
  }

  /**
   * Queues an update prepared at `generation` (§5.3), unless a preparation
   * callback disposed the form or made another update meanwhile (§5.4).
   */
  #enqueue(generation: number, update: QueuedUpdate<TM>): void {
    if (this.#isStale(generation)) return;
    this.#queuedUpdates.push(update);
    this.#generation += 1;
  }

  /**
   * Replays the queued updates in call order, each as a new call (§5.3). A
   * failing replay does not stop the later ones. Returns the first failure.
   */
  #replayQueuedUpdates(): { readonly error: unknown } | undefined {
    const updates = this.#queuedUpdates;
    this.#queuedUpdates = [];
    let failure: { readonly error: unknown } | undefined;
    for (const update of updates) {
      try {
        if (update.kind === "set") {
          this.setModel(update.model);
        } else if (update.kind === "reset") {
          this.reset(update.initial);
        } else {
          this.#deny();
        }
      } catch (error: unknown) {
        failure ??= { error };
      }
    }
    return failure;
  }

  // ── Dispose ────────────────────────────────────────────────────────────────

  /** Complete the `onApproved` observable and dispose resources. Idempotent. */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<T>(this: void, form: FormVM<T>): void {
    if (form.#disposed) return;
    form.#disposed = true;
    // A disposed form is not approving.
    nativeTracking?.release(form, form.#approvalInFlight ? IS_APPROVING : undefined);
    if (form.#activeSyncOperations > 0) {
      form.#teardownPending = true;
      return;
    }
    form.#teardown();
  }

  #teardown(): void {
    this.#onApproved.complete();
    this.#approveErrors.complete();
    this.#errorsChanged.complete();
    this.#canExecuteTrigger.complete();
    this.denyCommand.dispose();
    this.approveCommand.dispose();
  }

  // ── Internal ───────────────────────────────────────────────────────────────

  #deny(): void {
    if (this.#disposed) return;
    operate(null, this, Self.#runDeny);
  }

  static #runDeny<T>(this: void, form: FormVM<T>): void {
    form.#runUpdate((own) => form.#applyDeny(own));
  }

  #applyDeny(own: Notices): void {
    // Preparation (§5.4): the snapshotter, validators, and equality
    // comparisons all run before any commit.
    const generation = this.#generation;
    const reverted = this.#takeSnapshot(this.#snapshot, "deny/revert");
    const update = this.#prepare(reverted);
    if (this.#approvalPrePublishing) {
      // §5.3: prepared at call time, committed when it replays.
      this.#enqueue(generation, { kind: "deny" });
      return;
    }
    if (this.#isStale(generation)) return;

    const errorsChanged = this.#commit(update.model, update.errors);
    if (errorsChanged) {
      const errors = { ...update.errors };
      own.errors.push(() => this.#errorsChanged.next(errors));
    }
    const revertedMessage = new FormRevertedMessage(this, "FormVM");
    const modelMessage = PropertyChangedMessage.create(this, "FormVM", "model");
    own.afterScope.push(() => this.#send(revertedMessage));
    own.afterScope.push(() => this.#send(modelMessage));
    if (this.#approveStateChanged(update)) {
      own.afterScope.push(() => this.#canExecuteTrigger.next());
    }
  }

  /**
   * Runs one `setModel` or deny frame (§5.4, ADR-0180). `apply` prepares,
   * commits, and adds the update's notifications to `own`. A frame nested in
   * another update queues them for the outermost one, which sends the whole
   * queue before it returns. A failure of `apply` propagates after that.
   */
  #runUpdate(apply: (own: Notices) => void): void {
    this.#beginSyncOperation();
    const own = noNotices();
    let failure: { readonly error: unknown } | undefined;
    this.#preparationDepth += 1;
    try {
      apply(own);
    } catch (error: unknown) {
      failure = { error };
    }
    this.#preparationDepth -= 1;
    const delivery = this.#takeNotices(own);
    const deliveryFailure = delivery === undefined ? undefined : this.#deliver(delivery);
    this.#endSyncOperation();
    const routed = failure ?? deliveryFailure;
    if (routed !== undefined) throw routed.error;
  }

  /** True when a call comes from a nested window of an update (§5.4). */
  #isNested(): boolean {
    return this.#preparationDepth > 0 || this.#deliveringErrors;
  }

  /**
   * Adds `own` to the queue. A nested call's notifications are dropped once
   * the form is disposed. Returns the queue to send when the caller is the
   * outermost update, or undefined when the caller is nested. Inside the
   * error-map phase of a delivery, the outermost frame of an update moves the
   * whole queue, with the notifications of its own nested calls, to that
   * delivery.
   */
  #takeNotices(own: Notices): Notices | undefined {
    if (this.#preparationDepth > 0) {
      appendNotices(this.#pendingNotices, this.#markedNested(own));
      return undefined;
    }
    const delivery = this.#pendingNotices;
    this.#pendingNotices = noNotices();
    if (this.#deliveringErrors) {
      appendNotices(delivery, this.#markedNested(own));
      appendNotices(this.#scopedNotices, delivery);
      return undefined;
    }
    appendNotices(delivery, own);
    return delivery;
  }

  /** `notices`, marked as queued by a nested call (§5.4, ADR-0180). */
  #markedNested(notices: Notices): Notices {
    return {
      errors: notices.errors.map((send) => this.#unlessDisposed(send)),
      afterScope: notices.afterScope.map((send) => this.#unlessDisposed(send)),
      starts: notices.starts,
    };
  }

  #unlessDisposed(send: () => void): () => void {
    return () => {
      if (!this.#disposed) send();
    };
  }

  /** One hub send of the form, after its producer flush (R9.8). */
  #send(message: IMessage): void {
    nativeTracking?.flush(this);
    this.#hub.send(message);
  }

  /**
   * Sends a queue (§5.4): every error map, including those that updates made
   * from an errorsChanged observer add meanwhile, then the other
   * notifications, then the persister starts of nested approvals. A failing
   * send stops the later sends, and each nested approval is released without
   * calling its persister (rule 7, ADR-0216). Returns the failure.
   */
  #deliver(notices: Notices): { readonly error: unknown } | undefined {
    let failure: { readonly error: unknown } | undefined;
    this.#deliveringErrors = true;
    try {
      for (let sent = 0; sent < notices.errors.length;) {
        (notices.errors[sent] as () => void)();
        sent += 1;
        if (sent === notices.errors.length) {
          appendNotices(notices, this.#scopedNotices);
          this.#scopedNotices = noNotices();
        }
      }
    } catch (error: unknown) {
      failure = { error };
    }
    // After a failure, the queues of updates made from the failing observer
    // join this one, so their nested approvals are released below.
    appendNotices(notices, this.#scopedNotices);
    this.#scopedNotices = noNotices();
    this.#deliveringErrors = false;
    if (failure === undefined) {
      try {
        for (const send of notices.afterScope) send();
      } catch (error: unknown) {
        failure = { error };
      }
    }
    if (failure !== undefined) {
      for (const start of notices.starts) start.release();
      return failure;
    }
    for (const start of notices.starts) {
      try {
        start.run();
      } catch (error: unknown) {
        failure ??= { error };
      }
    }
    return failure;
  }

  /**
   * Prepares an update to `model` (§5.4): runs the validators and, in strict
   * mode only, the dirty comparisons (§5.2, ADR-0216), without changing any
   * form state. A throwing callback propagates with nothing prepared.
   */
  #prepare(model: TM): PreparedUpdate<TM> {
    const wasDirty = this.#strict && !this.#equals(this.#model, this.#snapshot);
    const wasValid = this.isValid;
    const errors = this.#validate(model);
    const isDirty = this.#strict && !this.#equals(model, this.#snapshot);
    return { model, errors, wasDirty, wasValid, isDirty };
  }

  /**
   * Prepares a reset to `initial` (§5.6 rule 2): the live model and the new
   * snapshot are two independent copies of `initial`, and the validators run on
   * the live model. In strict mode the dirty state before and after the reset
   * is computed. Nothing in the form changes.
   */
  #prepareReset(initial: TM): PreparedReset<TM> {
    const model = this.#takeSnapshot(initial, "reset model");
    const snapshot = this.#takeSnapshot(initial, "reset snapshot");
    const wasDirty = this.#strict && !this.#equals(this.#model, this.#snapshot);
    const wasValid = this.isValid;
    const errors = this.#validate(model);
    const isDirty = this.#strict && !this.#equals(model, snapshot);
    return { model, snapshot, errors, wasDirty, wasValid, isDirty };
  }

  /**
   * Installs a prepared reset: the snapshot, then the model and error map in
   * one step (§5.6 rule 4). Advances the reset count, which supersedes an
   * in-flight approval's post-persist commit. Returns true when the effective
   * error map changed.
   */
  #commitReset(update: PreparedReset<TM>): boolean {
    this.#snapshot = update.snapshot;
    this.#resetCount += 1;
    nativeTracking?.commit(this, SNAPSHOT);
    return this.#commit(update.model, update.errors);
  }

  /**
   * True when a preparation begun at `generation` may not commit: a callback
   * disposed the form or another update committed while it ran.
   */
  #isStale(generation: number): boolean {
    return this.#disposed || generation !== this.#generation;
  }

  /**
   * Installs a prepared model and error map in one step and advances the
   * commit generation. Runs no consumer callback. Returns true when the
   * effective error map changed. Their native nodes commit here (R15.2).
   */
  #commit(model: TM, errors: Record<string, string>): boolean {
    this.#model = model;
    this.#generation += 1;
    nativeTracking?.commit(this, MODEL);
    if (sameErrors(errors, this.#errors)) return false;
    this.#errors = errors;
    nativeTracking?.commit(this, ERRORS);
    return true;
  }

  /** Whether a committed update changes what the approve gates depend on. */
  #approveStateChanged(update: PreparedUpdate<TM>): boolean {
    const isValid = Object.keys(update.errors).length === 0;
    return (this.#strict && update.isDirty !== update.wasDirty)
      || isValid !== update.wasValid;
  }

  /**
   * Settles an approval whose persister, reset, or snapshot advance failed:
   * clear the mark, then raise the one settlement notification. The caller
   * rethrows, so the outcome is routed after both. Disposal suppresses it.
   */
  #settleFailedApproval(): void {
    if (this.#disposed) return;
    this.#approvalInFlight = false;
    operate(null, this, Self.#publishApproving);
  }

  /**
   * Publishes a changed `isApproving`: its native node commits (R15.2), then one approve re-evaluation is raised. A
   * reentrant dispose waits for it.
   */
  static #publishApproving<T>(this: void, form: FormVM<T>): void {
    nativeTracking?.commit(form, IS_APPROVING);
    form.#beginSyncOperation();
    try {
      form.#canExecuteTrigger.next();
    } finally {
      form.#endSyncOperation();
    }
  }

  #beginSyncOperation(): void {
    this.#activeSyncOperations += 1;
  }

  #endSyncOperation(): void {
    this.#activeSyncOperations -= 1;
    if (this.#activeSyncOperations === 0 && this.#teardownPending) {
      this.#teardownPending = false;
      this.#teardown();
    }
  }

  #validate(model: TM): Record<string, string> {
    const errors = fieldRecord<string>();
    for (const [field, validator] of Object.entries(this.#validators)) {
      const error = validator(model);
      if (error !== null && error !== undefined) errors[field] = error;
    }
    if (this.#modelValidator !== null) {
      for (const [field, error] of Object.entries(this.#modelValidator(model))) {
        if (error === null || error === undefined) {
          Reflect.deleteProperty(errors, field);
        } else {
          errors[field] = error;
        }
      }
    }
    return errors;
  }

  #takeSnapshot(model: TM, phase: SnapshotPhase): TM {
    if (!this.#usesDefaultSnapshotter) return this.#snapshotter(model);
    try {
      return this.#snapshotter(model);
    } catch (cause: unknown) {
      throw defaultSnapshotError(model, phase, cause);
    }
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof FormVM = FormVM;

function sameErrors(a: Record<string, string>, b: Record<string, string>): boolean {
  const aKeys = Object.keys(a);
  const bKeys = Object.keys(b);
  if (aKeys.length !== bKeys.length) return false;
  for (const key of aKeys) {
    if (ownValue(b, key) !== a[key]) return false;
  }
  return true;
}

/**
 * Field names are data. Validator and error maps are null-prototype records, so
 * names such as `__proto__`, `constructor`, or `toString` are ordinary own keys
 * and no inherited member leaks into a lookup. Public snapshots are spread into
 * plain objects, which keeps every key as an own, enumerable property.
 */
function fieldRecord<V>(source?: Readonly<Record<string, V>>): Record<string, V> {
  const record = Object.create(null) as Record<string, V>;
  if (source !== undefined) {
    for (const key of Object.keys(source)) record[key] = source[key] as V;
  }
  return record;
}

function ownValue<V>(record: Readonly<Record<string, V>>, key: string): V | undefined {
  return Object.hasOwn(record, key) ? record[key] : undefined;
}

// ---------------------------------------------------------------------------
// Builder (colocated per the canonical TS builder pattern; see
// `componentVM.ts` for the reference structure). Per ADR-0035 §2 FV1 / FV2.
// ---------------------------------------------------------------------------

/**
 * Immutable fluent builder for {@link FormVM}.
 *
 * Required setters: {@link initial}, {@link persister}.
 * Optional setters: {@link hub}, {@link strict}, {@link snapshotter},
 * {@link equals}, {@link validator}, {@link modelValidator},
 * {@link resetOnApproved}.
 *
 * Each setter returns a NEW builder instance (BLD-001). `build()`
 * validates the required fields and throws {@link BuilderValidationError}
 * on the first missing one (BLD-002).
 */
interface FormVMBuilderState<TM> {
  initial: TM | undefined;
  initialSet: boolean;
  persister: Persister<TM> | null;
  hub: IMessageHub | null;
  strict: boolean;
  snapshotter: Snapshotter<TM> | null;
  equals: ModelEquals<TM> | null;
  validators: Record<string, FieldValidator<TM>>;
  modelValidator: ModelValidator<TM> | null;
  resetOnApproved: ResetOnApproved<TM> | null;
}

function formVMBuilderDefaults<TM>(): FormVMBuilderState<TM> {
  return {
    initial: undefined,
    initialSet: false,
    persister: null,
    hub: null,
    strict: false,
    snapshotter: null,
    equals: null,
    validators: fieldRecord<FieldValidator<TM>>(),
    modelValidator: null,
    resetOnApproved: null,
  };
}

/** Builds a {@link FormVM}. Its build() validates the required fields (spec/10-builders.md). */
export class FormVMBuilder<TM> {
  #state: Readonly<FormVMBuilderState<TM>>;

  constructor(from?: FormVMBuilder<TM>) {
    this.#state = from ? from.#state : formVMBuilderDefaults<TM>();
  }

  #with(patch: Partial<FormVMBuilderState<TM>>): FormVMBuilder<TM> {
    const b = new FormVMBuilder<TM>();
    b.#state = patchState(this.#state, patch);
    return b;
  }

  /** Set the required initial domain model. */
  initial(value: TM): FormVMBuilder<TM> {
    return this.#with({ initial: value, initialSet: true });
  }

  /** Set the required async persister delegate `(model) => Promise<void>`. */
  persister(value: Persister<TM>): FormVMBuilder<TM> {
    return this.#with({ persister: value });
  }

  /** Set the optional message hub (default: {@link NullMessageHub.INSTANCE}). */
  hub(value: IMessageHub): FormVMBuilder<TM> {
    return this.#with({ hub: value });
  }

  /**
   * Enable strict mode (`approveCommand.canExecute()` returns false when
   * `isDirty` is false). Default: `false`.
   */
  strict(value: boolean): FormVMBuilder<TM> {
    return this.#with({ strict: value });
  }

  /**
   * Set a custom snapshot function (default: `structuredClone`). The default
   * requires a structured-cloneable model and reports phase/field context on
   * failure. Pair a custom snapshotter with {@link equals}; custom errors pass
   * through unchanged.
   */
  snapshotter(value: Snapshotter<TM>): FormVMBuilder<TM> {
    return this.#with({ snapshotter: value });
  }

  /** Set a custom dirty-tracking equality predicate (default: {@link deepEquals}). */
  equals(value: ModelEquals<TM>): FormVMBuilder<TM> {
    return this.#with({ equals: value });
  }

  /** Register a field validator. The returned builder is a new instance. */
  validator(field: string, value: FieldValidator<TM>): FormVMBuilder<TM> {
    // Copy before writing: the record is shared with every earlier builder.
    const validators = fieldRecord(this.#state.validators);
    validators[field] = value;
    return this.#with({ validators });
  }

  /** Register a model-level validator returning field-name errors. */
  modelValidator(value: ModelValidator<TM>): FormVMBuilder<TM> {
    return this.#with({ modelValidator: value });
  }

  /** Derive the next pristine model after persistence succeeds. */
  resetOnApproved(value: ResetOnApproved<TM>): FormVMBuilder<TM> {
    return this.#with({ resetOnApproved: value });
  }

  /**
   * Validate required fields and construct a {@link FormVM}.
   *
   * @throws {BuilderValidationError} If `initial` or `persister` is not set.
   */
  build(): FormVM<TM> {
    const s = this.#state;
    if (!s.initialSet) throw new BuilderValidationError("initial");
    if (isUnset(s.persister)) throw new BuilderValidationError("persister");

    const options: FormVMOptions<TM> = {
      initial: s.initial as TM,
      persister: s.persister,
    };
    if (s.hub !== null) options.hub = s.hub;
    options.strict = s.strict;
    if (s.snapshotter !== null) options.snapshotter = s.snapshotter;
    if (s.equals !== null) options.equals = s.equals;
    if (Object.keys(s.validators).length > 0) options.validators = { ...s.validators };
    if (s.modelValidator !== null) options.modelValidator = s.modelValidator;
    if (s.resetOnApproved !== null) options.resetOnApproved = s.resetOnApproved;

    return new FormVM<TM>(options);
  }
}
