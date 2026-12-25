import type { IDispatcher } from "../services/dispatcher.js";
import type { IMessageHub } from "../services/messageHub.js";
import { AsyncRelayCommand } from "../commands/asyncRelayCommand.js";
import { RelayCommand } from "../commands/relayCommand.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import { disposeBestEffort } from "../components/disposal.js";
import { ViewModelType } from "../components/types.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { markLibraryClass } from "../reactive/library.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

const STATE: readonly string[] = ["state"];

export enum AsyncResourceStatus {
  Idle = "Idle",
  Loading = "Loading",
  Ready = "Ready",
  Error = "Error",
}

export enum AsyncResourceRetention {
  DiscardPrevious = "DiscardPrevious",
  RetainPrevious = "RetainPrevious",
}

export type AsyncResourceState<T> =
  | Readonly<{ status: AsyncResourceStatus.Idle }>
  | Readonly<{ status: AsyncResourceStatus.Loading; value?: T }>
  | Readonly<{ status: AsyncResourceStatus.Ready; value: T }>
  | Readonly<{ status: AsyncResourceStatus.Error; error: unknown; value?: T }>;

/**
 * Returns the value that `state` carries (`Ready`, or a retained value in
 * `Loading` or `Error`), or `fallback` when it carries none. Presence follows
 * the state's shape: a carried `undefined` or `null` is returned (spec 23 §2).
 */
export function asyncResourceValueOr<T, D = T>(
  state: AsyncResourceState<T>,
  fallback: D,
): T | D {
  return "value" in state ? state.value : fallback;
}

type StableAsyncResourceState<T> = Exclude<
  AsyncResourceState<T>,
  Readonly<{ status: AsyncResourceStatus.Loading; value?: T }>
>;

export interface AsyncResourceVMOptions<T> {
  readonly name: string;
  readonly loader: (signal: AbortSignal) => Promise<T>;
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
  readonly hint?: string;
  readonly retention?: AsyncResourceRetention;
  readonly cleanupValue?: (value: T) => void;
  /**
   * A seed. When the key is present, even with `undefined` or `null`, the resource
   * starts in `Ready` with this value and calls no loader (ARES-018). Presence
   * decides, not the value. The seed is an accepted value for retention and
   * cleanup (ARES-019).
   *
   * Without the compiler option `exactOptionalPropertyTypes`, TypeScript also
   * accepts `initialValue: undefined` for a `T` that does not admit `undefined`,
   * and the resource then starts in `Ready` with `undefined`. To seed only when
   * a value exists, add the key conditionally:
   * `...(value !== undefined ? { initialValue: value } : {})`.
   */
  readonly initialValue?: T;
}

interface PresentValue<T> {
  readonly present: true;
  readonly value: T;
}

interface AbsentValue {
  readonly present: false;
}

type OptionalValue<T> = PresentValue<T> | AbsentValue;

const ABSENT_VALUE: AbsentValue = Object.freeze({ present: false });

function idleState<T>(): StableAsyncResourceState<T> {
  return Object.freeze({ status: AsyncResourceStatus.Idle });
}

/** The loader's own cancellation signal: a rejection whose `name` is "AbortError". */
function isAbortError(error: unknown): boolean {
  return typeof error === "object"
    && error !== null
    && (error as { name?: unknown }).name === "AbortError";
}

function valueOf<T>(state: StableAsyncResourceState<T>): OptionalValue<T> {
  if (state.status === AsyncResourceStatus.Ready) {
    return { present: true, value: state.value };
  }
  if (state.status === AsyncResourceStatus.Error && "value" in state) {
    return { present: true, value: state.value };
  }
  return ABSENT_VALUE;
}

/** Set once the first instance has marked this library class for registered reactive state (R3.3). */
let libraryClassMarked = false;

/**
 * AsyncResourceVM — one cancellable asynchronously acquired presentation value.
 *
 * Spec: spec/23-async-resource-vm.md; ADR-0100.
 */
export class AsyncResourceVM<T> extends ComponentVMBase {
  readonly #loader: (signal: AbortSignal) => Promise<T>;
  readonly #retention: AsyncResourceRetention;
  readonly #cleanupValue: ((value: T) => void) | null;

  #state: AsyncResourceState<T> = idleState<T>();
  #stableState: StableAsyncResourceState<T> = idleState<T>();
  #operationId = 0;
  #controller: AbortController | null = null;
  #disposed = false;

  readonly loadCommand: AsyncRelayCommand;
  readonly reloadCommand: AsyncRelayCommand;
  readonly cancelCommand: RelayCommand;

  constructor(options: AsyncResourceVMOptions<T>) {
    super({
      name: options.name,
      hint: options.hint ?? "",
      hub: options.hub,
      dispatcher: options.dispatcher,
    });
    libraryClassMarked ||= markLibraryClass(Self.prototype);
    this.#loader = options.loader;
    this.#retention = options.retention ?? AsyncResourceRetention.DiscardPrevious;
    this.#cleanupValue = options.cleanupValue ?? null;

    this.loadCommand = AsyncRelayCommand.builder()
      .task((signal) => this.load(signal))
      .predicate(() => this.#canLoad())
      .build();
    this.reloadCommand = AsyncRelayCommand.builder()
      .task((signal) => this.reload(signal))
      .predicate(() => this.#canReload())
      .build();
    this.cancelCommand = RelayCommand.builder()
      .task(() => this.cancel())
      .predicate(() => this.#canCancel())
      .build();

    // The seed is the last step, so nothing above can throw after it is taken
    // over: a construction that throws leaves no seed for VMx to clean (ARES-019).
    if ("initialValue" in options) {
      const seeded: StableAsyncResourceState<T> = Object.freeze({
        status: AsyncResourceStatus.Ready,
        value: options.initialValue,
      });
      this.#state = seeded;
      this.#stableState = seeded;
    }
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get state(): AsyncResourceState<T> {
    // A native node of registered reactive state (R15.1).
    nativeTracking?.track(this, "state");
    return this.#state;
  }

  // Each intent is one library mutation while native tracking is on (R5.7, R15.2): inside an evaluation frame it
  // throws before it changes anything, and its synchronous part is one write. The asynchronous bodies are static and
  // take the receiver, so a call without one still rejects instead of throwing.

  load(signal?: AbortSignal): Promise<void> {
    const native = nativeTracking;
    if (native === null) return Self.#load(this, signal);
    return native.run("load()", "mutation", () => Self.#load(this, signal));
  }

  static async #load<V>(vm: AsyncResourceVM<V>, signal?: AbortSignal): Promise<void> {
    if (!vm.#canLoad()) return;
    await vm.#start(signal);
  }

  reload(signal?: AbortSignal): Promise<void> {
    const native = nativeTracking;
    if (native === null) return Self.#reload(this, signal);
    return native.run("reload()", "mutation", () => Self.#reload(this, signal));
  }

  static async #reload<V>(vm: AsyncResourceVM<V>, signal?: AbortSignal): Promise<void> {
    if (!vm.#canReload()) return;
    await vm.#start(signal);
  }

  /**
   * Loads from Idle and reloads from Loading, Ready or Error; a reload from
   * Loading supersedes the current operation (chapter 23 §4, ARES-014). A
   * disposed VM is a silent no-op. Admission reads the status once, before
   * the first await.
   */
  refresh(signal?: AbortSignal): Promise<void> {
    const native = nativeTracking;
    if (native === null) return Self.#refresh(this, signal);
    return native.run("refresh()", "mutation", () => Self.#refresh(this, signal));
  }

  static async #refresh<V>(vm: AsyncResourceVM<V>, signal?: AbortSignal): Promise<void> {
    if (vm.#isInert()) return;
    await vm.#start(signal);
  }

  /**
   * Loads from Idle, retries from Error, and does nothing from Loading or
   * Ready. It never waits for a running operation (chapter 23 §4, ARES-015).
   * A disposed VM is a silent no-op.
   */
  ensureLoaded(signal?: AbortSignal): Promise<void> {
    const native = nativeTracking;
    if (native === null) return Self.#ensureLoaded(this, signal);
    return native.run("ensureLoaded()", "mutation", () => Self.#ensureLoaded(this, signal));
  }

  static async #ensureLoaded<V>(vm: AsyncResourceVM<V>, signal?: AbortSignal): Promise<void> {
    if (!vm.#canEnsureLoaded()) return;
    await vm.#start(signal);
  }

  cancel(): void {
    const native = nativeTracking;
    if (native === null) this.#cancel();
    else native.run("cancel()", "mutation", () => {
      this.#cancel();
    });
  }

  #cancel(): void {
    if (!this.#canCancel()) return;
    const controller = this.#controller;
    this.loadCommand.cancel();
    this.reloadCommand.cancel();
    controller?.abort();
  }

  /**
   * Returns a loaded, failed or loading resource to Idle and releases its value
   * (chapter 23 §4, ARES-016, ARES-017). It has no command. A reset from Idle and
   * a reset after disposal are silent no-ops that never call the loader. Like
   * cancel(), it does not throw.
   */
  reset(): void {
    const native = nativeTracking;
    if (native === null) this.#reset();
    else native.run("reset()", "mutation", () => {
      this.#reset();
    });
  }

  #reset(): void {
    if (this.#isInert() || this.#state.status === AsyncResourceStatus.Idle) return;

    this.#operationId += 1;
    const operationId = this.#operationId;
    const controller = this.#controller;
    this.#controller = null;
    const accepted = valueOf(this.#stableState);
    const idle = idleState<T>();
    this.#stableState = idle;
    this.#state = idle;
    // R15.2: committed where it is stored, before the abort listeners and the cleanup run.
    nativeTracking?.commitSent(this, STATE);

    controller?.abort();
    this.loadCommand.cancel();
    this.reloadCommand.cancel();
    if (accepted.present) this.#cleanup(accepted.value);
    if (!this.#isInert() && this.#operationId === operationId && this.#state === idle) {
      this.#notifyStateChanged();
    }
  }

  protected override _onDispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#operationId += 1;
    const controller = this.#controller;
    this.#controller = null;
    controller?.abort();
    this.loadCommand.cancel();
    this.reloadCommand.cancel();
    this.loadCommand.dispose();
    this.reloadCommand.dispose();
    this.cancelCommand.dispose();

    const accepted = valueOf(this.#stableState);
    this.#stableState = idleState<T>();
    if (accepted.present) this.#cleanup(accepted.value);
  }

  /**
   * ComponentVMBase publishes Disposed before _onDispose() sets #disposed, so an
   * observer of that publication sees only the status. Starts check both.
   */
  #isInert(): boolean {
    return this.#disposed || this.status === ConstructionStatus.Disposed;
  }

  #canLoad(): boolean {
    return !this.#isInert() && this.#state.status === AsyncResourceStatus.Idle;
  }

  #canReload(): boolean {
    return !this.#isInert() && this.#state.status !== AsyncResourceStatus.Idle;
  }

  #canEnsureLoaded(): boolean {
    if (this.#isInert()) return false;
    const status = this.#state.status;
    return status === AsyncResourceStatus.Idle || status === AsyncResourceStatus.Error;
  }

  #canCancel(): boolean {
    return !this.#disposed && this.#state.status === AsyncResourceStatus.Loading;
  }

  async #start(externalSignal?: AbortSignal): Promise<void> {
    if (externalSignal?.aborted) return;

    const previousController = this.#controller;
    const operationId = this.#operationId + 1;
    this.#operationId = operationId;

    const controller = new AbortController();
    this.#controller = controller;
    previousController?.abort();

    if (this.#retention === AsyncResourceRetention.DiscardPrevious) {
      const previous = valueOf(this.#stableState);
      if (previous.present) {
        this.#stableState = idleState<T>();
        this.#cleanup(previous.value);
      }
    }

    const baseline = this.#stableState;
    const retained = this.#retention === AsyncResourceRetention.RetainPrevious
      ? valueOf(baseline)
      : ABSENT_VALUE;
    const loading: AsyncResourceState<T> = retained.present
      ? Object.freeze({ status: AsyncResourceStatus.Loading, value: retained.value })
      : Object.freeze({ status: AsyncResourceStatus.Loading });

    let unlinkExternal = (): void => {};
    let resolveCancellation!: () => void;
    const cancellation = new Promise<"cancelled">((resolve) => {
      resolveCancellation = () => resolve("cancelled");
    });
    const finishCancellation = (): void => {
      unlinkExternal();
      resolveCancellation();
      if (!this.#isCurrent(operationId, controller)) return;
      this.#operationId += 1;
      this.#controller = null;
      try {
        this.#setState(baseline);
      } catch {
        // Cancellation is nonthrowing; state rollback remains authoritative.
      }
    };
    controller.signal.addEventListener("abort", finishCancellation, { once: true });

    if (externalSignal !== undefined) {
      const abortFromExternal = (): void => controller.abort(externalSignal.reason);
      if (externalSignal.aborted) {
        controller.abort(externalSignal.reason);
      } else {
        externalSignal.addEventListener("abort", abortFromExternal, { once: true });
        unlinkExternal = () => externalSignal.removeEventListener("abort", abortFromExternal);
      }
    }

    if (this.#isCurrent(operationId, controller)) {
      try {
        this.#setState(loading);
      } catch (error) {
        if (this.#isCurrent(operationId, controller)) {
          this.#operationId += 1;
          this.#controller = null;
          this.#state = baseline;
          nativeTracking?.commitSent(this, STATE);
          controller.signal.removeEventListener("abort", finishCancellation);
          unlinkExternal();
          controller.abort();
          try {
            this.#notifyStateChanged();
          } catch {
            // The admitted loading-publication failure remains primary.
          }
        } else {
          controller.signal.removeEventListener("abort", finishCancellation);
          unlinkExternal();
          controller.abort();
        }
        throw error;
      }
    }
    if (controller.signal.aborted) return;

    let loaderPromise: Promise<T>;
    try {
      const result: unknown = this.#loader(controller.signal);
      // A result that is not a promise is a loader failure (ARES-003), as in
      // the other flavors.
      if (typeof (result as { then?: unknown } | null)?.then !== "function") {
        throw new TypeError("The loader did not return a promise.");
      }
      // Adopt any thenable, so a non-native `then` cannot leave the load pending.
      loaderPromise = Promise.resolve(result as PromiseLike<T>);
    } catch (error: unknown) {
      loaderPromise = Promise.resolve().then(() => {
        throw error;
      });
    }
    const outcome = await Promise.race([
      loaderPromise.then(
        (value) => ({ kind: "success" as const, value }),
        (error: unknown) => ({ kind: "failure" as const, error }),
      ),
      cancellation,
    ]);

    if (outcome === "cancelled") {
      void loaderPromise.then(
        (value) => this.#cleanup(value),
        () => {},
      );
      return;
    }

    if (outcome.kind === "success") {
      if (!this.#isCurrent(operationId, controller)) {
        this.#cleanup(outcome.value);
        return;
      }

      unlinkExternal();
      const previous = valueOf(this.#stableState);
      this.#controller = null;
      const ready: StableAsyncResourceState<T> = Object.freeze({
        status: AsyncResourceStatus.Ready,
        value: outcome.value,
      });
      this.#stableState = ready;
      if (previous.present) this.#cleanup(previous.value);
      if (!this.#disposed && this.#operationId === operationId && this.#stableState === ready) {
        this.#setState(ready);
      }
      return;
    }

    if (!this.#isCurrent(operationId, controller)) return;
    unlinkExternal();
    this.#controller = null;

    if (isAbortError(outcome.error)) {
      // The loader cancelled itself: restore the baseline as cancel() does
      // (ADR-0199, ARES-012).
      controller.signal.removeEventListener("abort", finishCancellation);
      this.#operationId += 1;
      try {
        this.#setState(baseline);
      } catch {
        // Cancellation is nonthrowing; state rollback remains authoritative.
      }
      return;
    }

    const previous = this.#retention === AsyncResourceRetention.RetainPrevious
      ? valueOf(this.#stableState)
      : ABSENT_VALUE;
    const failed: StableAsyncResourceState<T> = previous.present
      ? Object.freeze({
        status: AsyncResourceStatus.Error,
        value: previous.value,
        error: outcome.error,
      })
      : Object.freeze({ status: AsyncResourceStatus.Error, error: outcome.error });
    this.#stableState = failed;
    this.#setState(failed);
  }

  #isCurrent(operationId: number, controller: AbortController): boolean {
    return !this.#disposed
      && this.#operationId === operationId
      && this.#controller === controller;
  }

  #setState(state: AsyncResourceState<T>): void {
    if (this.#disposed || this.#state === state) return;
    this.#state = state;
    this.#notifyStateChanged();
  }

  #notifyStateChanged(): void {
    const native = nativeTracking;
    if (native === null) this.#publishState();
    // R15.2: the state publication and the three raises are one write, also when a load completes.
    else native.run(null, "mutation", () => {
      this.#publishState();
    });
  }

  /** The helper commits the `state` node before it delivers (R15.2); the command raises follow. */
  #publishState(): void {
    disposeBestEffort([
      () => this._notifyPropertyChanged("state"),
      () => this.loadCommand.raiseCanExecuteChanged(),
      () => this.reloadCommand.raiseCanExecuteChanged(),
      () => this.cancelCommand.raiseCanExecuteChanged(),
    ]);
  }

  #cleanup(value: T): void {
    try {
      this.#cleanupValue?.(value);
    } catch {
      // Best-effort ownership cleanup, matching ComponentVMBase.own().
    }
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof AsyncResourceVM = AsyncResourceVM;
