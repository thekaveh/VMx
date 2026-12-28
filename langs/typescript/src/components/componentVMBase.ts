import { closesOwnerCycle, memberOwnerOf, setMemberOwner } from "./memberOwners.js";
import { defer, Subject } from "rxjs";
import type { Observable, SchedulerLike, Subscription } from "rxjs";
import type { ViewModelType } from "./types.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { StatusTransitionError } from "../lifecycle/exceptions.js";
import { requireTransition } from "../lifecycle/transitionValidator.js";
import { ConstructionStatusChangedMessage } from "../messages/constructionStatusChanged.js";
import { PropertyChangedMessage } from "../messages/propertyChanged.js";
import { RelayCommand } from "../commands/relayCommand.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { reportUnhandled } from "../services/reportUnhandled.js";
import { declareCapabilities } from "../capabilities/registry.js";
import { disposeBestEffort } from "./disposal.js";
import { queueSelectionInputs } from "./selectionInputScope.js";
import { setLocalChanges, setRunWhenReleased, type ParentTransfer } from "./parentTransfer.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { activateIdentity, activateQuietly, identityOf, setViewModelSeam } from "../reactive/activation.js";
import { markLibraryClass } from "../reactive/library.js";
import { announcements, nativeTracking, runLibrary } from "../reactive/nativeSwitch.js";
import { setSenderActivation } from "../reactive/senderActivation.js";
import { type Deferral, type DeferredLifecycleResult, sequences } from "../reactive/sequenceSwitch.js";
import type { VMState } from "../reactive/vmState.js";
import {
  countedActionsOf,
  drainBackground,
  isRecovering,
  recordOnActiveDrain,
  scheduleCounted,
} from "./schedulerRecovery.js";

/** Registered reactive state: the view-model is activated (R4). */
const REACTIVE_ACTIVATED = 1;
/** Registered reactive state: disposal started at `dispose()` (R13.3 step 1); registrations are ignored. */
const REACTIVE_DISPOSAL_STARTED = 2;

/** Minimal parent interface used by a child for selection delegation. */
export interface IParentVM {
  readonly supportsChildSelection: boolean;
  readonly currentChild: ComponentVMBase | null;
  selectChild(vm: ComponentVMBase): void;
  deselectChild(vm: ComponentVMBase): void;
}

/** @internal Ownership-capable parent link used only by VMx containers. */
export interface IOwningParentVM extends IParentVM {
  readonly owner: ComponentVMBase;
  readonly ownerParent: IOwningParentVM | null;
  containsChild(vm: ComponentVMBase): boolean;
  detachForTransfer(vm: ComponentVMBase): ParentTransfer;
  /**
   * Called once by a child right after it publishes Disposed from its own
   * `dispose()`. A composite clears `current` if that child is still current
   * (spec/06 §4.3 rule 9, ADR-0189); other parents do nothing.
   */
  childDisposed(vm: ComponentVMBase): void;
}

export interface DisposableResource {
  dispose(): void;
}

export interface UnsubscribableResource {
  unsubscribe(): void;
}

export type OwnedResource =
  | (() => void)
  | DisposableResource
  | UnsubscribableResource;

/** A joined child settled outside the target; it surfaced its own failure. */
class JoinedChildFailure extends Error {}

/** One-shot completion of a lifecycle hook deferred by `_transitionChildren`. */
class DeferredLifecycle implements Deferral {
  #result: DeferredLifecycleResult | null = null;
  #callback: ((result: DeferredLifecycleResult) => void) | null = null;

  settle(result: DeferredLifecycleResult): void {
    if (this.#result !== null) return;
    this.#result = result;
    const callback = this.#callback;
    this.#callback = null;
    callback?.(result);
  }

  then(callback: (result: DeferredLifecycleResult) => void): void {
    if (this.#result !== null) callback(this.#result);
    else this.#callback = callback;
  }
}

/** A foreground schedule whose subscription VMx keeps for recovery (#1052). */
interface ForegroundTracking {
  readonly work: () => void;
  subscription: Subscription | null;
}

/** One lifecycle phase: the transient status it publishes, its rollback status and its hook. */
interface PhaseSpec {
  readonly transient: ConstructionStatus;
  /** The status a failed phase returns to: the prior settled status (spec/02-lifecycle.md §2.5). */
  readonly rollback: ConstructionStatus;
  readonly hook: () => void;
}

/** construct() or destruct(): one phase, plus the status the transition settles to. */
interface TransitionSpec extends PhaseSpec {
  readonly operation: "construct" | "destruct";
  readonly settled: ConstructionStatus;
}

/**
 * ComponentVMBase — abstract base for all ComponentVM variants.
 *
 * Manages:
 * - Status state machine (construct / destruct / reconstruct / dispose)
 * - Hub publishing (ConstructionStatusChangedMessage, PropertyChangedMessage)
 * - Built-in RelayCommands (select, deselect, selectNext, selectPrev, reconstruct)
 * - Selection predicates and delegation to parent
 * - propertyChanged Observable
 *
 * See spec/05-component-vm.md and spec/02-lifecycle.md.
 */
export abstract class ComponentVMBase {
  readonly #name: string;
  readonly #hint: string;
  readonly #hub: IMessageHub;
  readonly #dispatcher: IDispatcher;
  readonly #onConstructCb: (() => void) | null;
  readonly #onDestructCb: (() => void) | null;
  readonly #background: boolean;

  #status: ConstructionStatus = ConstructionStatus.Destructed;
  #inFlight = false;
  /** Waiting-parent continuations that run once the in-flight guard is released. */
  #afterRelease: Array<() => void> = [];
  #isCurrent = false;
  /** @internal Set by CompositeVMBase / GroupVM to wire parent-child selection delegation. */
  #parent: IOwningParentVM | null = null;
  get _parent(): IOwningParentVM | null { return this.#parent; }
  /** A link that changes re-raises Select and Deselect `canExecuteChanged` (ADR-0242). */
  set _parent(value: IOwningParentVM | null) {
    if (this.#parent === value) return;
    this.#parent = value;
    this.#raiseSelectionInputsChanged();
  }
  /** @internal Rejects nested ownership changes until the active mutation commits. */
  _ownershipInProgress = false;
  /** @internal Canonical component identity shared by forwarding decorators. */
  // eslint-disable-next-line @typescript-eslint/prefer-return-this-type -- decorators return the wrapped root
  get _ownershipIdentity(): ComponentVMBase { return this; }

  readonly #propertyChangedSubject = new Subject<string>();
  readonly #statusTrigger = new Subject<void>();
  /** Fires when IsCurrent or the Parent link changes (ADR-0242). */
  readonly #selectionTrigger = new Subject<void>();
  #triggersDisposed = false;
  #activePropertyNotifications = 0;
  #propertyNotificationTeardownPending = false;
  #ownedResources: OwnedResource[] = [];
  /** Member VMs registered through `ownMember` or the internal `member()`, in registration order. */
  readonly #members: ComponentVMBase[] = [];
  /** Set once `dispose()` starts, so a re-entrant call is a no-op. */
  #disposeStarted = false;
  /**
   * Set when the inline dispose cascade starts, before the first child or
   * member is disposed (spec/02 §7.2, ADR-0175). From then on no lifecycle
   * call starts, no hook is admitted, and no status other than Disposed
   * commits.
   */
  #cascadeStarted = false;
  #activeLifecycleHook = false;
  #terminalCleanupPending = false;
  #terminalCleanupStarted = false;
  /** Set by `_transitionChildren` while a hook waits for a pending child. */
  #deferredLifecycle: DeferredLifecycle | null = null;
  /** Cancels the active child-settle subscription, if any. */
  #cancelChildWait: (() => void) | null = null;
  /**
   * The view-model that this VM's child-transition walk is starting or joining
   * (ADR-0255). Walks follow these targets to refuse a cycle before they wait.
   */
  #walkTarget: ComponentVMBase | undefined = undefined;
  /** The foreground work whose subscription `_scheduleForeground` reports (#1052). */
  #foregroundTracking: ForegroundTracking | null = null;

  // The built-in commands are built on their first read (#1609). A command that was never read has no field value.
  #selectCommand: RelayCommand | null = null;
  #deselectCommand: RelayCommand | null = null;
  #selectNextCommand: RelayCommand | null = null;
  #selectPreviousCommand: RelayCommand | null = null;
  #reconstructCommand: RelayCommand | null = null;

  // Registered reactive state (src/reactive/, internal until #2166).
  /** The REACTIVE_ACTIVATED and REACTIVE_DISPOSAL_STARTED bits. */
  #reactiveFlags = 0;
  /** The registered names and nodes, made at the first registration (R3). */
  #reactiveState: VMState | null = null;

  constructor(opts: {
    name: string;
    /** Defaults to `""`. */
    hint?: string;
    hub: IMessageHub;
    dispatcher: IDispatcher;
    onConstruct?: (() => void) | null;
    onDestruct?: (() => void) | null;
    background?: boolean;
  }) {
    this.#name = opts.name;
    this.#hint = opts.hint ?? "";
    this.#hub = opts.hub;
    this.#dispatcher = opts.dispatcher;
    this.#onConstructCb = opts.onConstruct ?? null;
    this.#onDestructCb = opts.onDestruct ?? null;
    this.#background = opts.background ?? false;

    // The built-in commands are built on their first read, by the getters below (#1609).

    // Lifecycle capabilities are baseline per spec/14-capabilities.md rule 2.
    declareCapabilities(
      this,
      "IConstructable",
      "IDestructable",
      "IReconstructable",
    );
  }

  // ── Identity ────────────────────────────────────────────────────────────

  get name(): string {
    return this.#name;
  }

  get hint(): string {
    return this.#hint;
  }

  get hub(): IMessageHub {
    return this.#hub;
  }

  abstract get type(): ViewModelType;

  // ── Status ───────────────────────────────────────────────────────────────

  get status(): ConstructionStatus {
    // A native node of registered reactive state, as are isConstructed and isCurrent (R15.1).
    nativeTracking?.track(this, "status");
    return this.#status;
  }

  /** Disposed, or the inline dispose cascade has started (spec/02 §7.2). */
  #isDisposedOrCascading(): boolean {
    return this.#status === ConstructionStatus.Disposed || this.#cascadeStarted;
  }

  /**
   * A lifecycle call that starts during the inline dispose cascade fails with
   * the error of the same call on a Disposed VM, before the idempotent no-op,
   * the legality check and the in-flight check (spec/02 §7.2, ADR-0175).
   */
  #refuseDuringDisposeCascade(operation: string): void {
    if (this.#cascadeStarted) {
      throw new StatusTransitionError(ConstructionStatus.Disposed, operation);
    }
  }

  get isConstructed(): boolean {
    nativeTracking?.track(this, "isConstructed");
    return this.#status === ConstructionStatus.Constructed;
  }

  // ── IsCurrent ────────────────────────────────────────────────────────────

  get isCurrent(): boolean {
    nativeTracking?.track(this, "isCurrent");
    return this.#isCurrent;
  }

  /**
   * @deprecated VMx containers commit and publish a flag change through
   * `_commitIsCurrent` and `_publishIsCurrent` (ADR-0173). No public replacement
   * exists, and removal is tracked with #690.
   */
  _setIsCurrent(value: boolean): void {
    if (this._commitIsCurrent(value)) this._publishIsCurrent();
  }

  /**
   * Internal: commits the current flag without publishing it and reports
   * whether it changed. A composite commits `current` and both flags before it
   * publishes any of them (spec/06 §4.3 rule 1, ADR-0173).
   */
  _commitIsCurrent(value: boolean): boolean {
    // Post-dispose guard: spec/02 invariant 3 — Disposed is terminal. A
    // selection change on an already-disposed VM publishes nothing (VMX-006).
    // Only a change to false still applies, when the composite stops making
    // this VM current (ADR-0189); a change to true is a no-op.
    if (this.#status === ConstructionStatus.Disposed) {
      if (!value) this.#isCurrent = false;
      return false;
    }
    if (this.#isCurrent === value) return false;
    this.#isCurrent = value;
    return true;
  }

  /** Internal: publishes a flag change that `_commitIsCurrent` reported. */
  _publishIsCurrent(): void {
    try {
      this._notifyPropertyChanged("isCurrent");
    } finally {
      this.#raiseSelectionInputsChanged();
    }
  }

  /**
   * Re-raises `canExecuteChanged` of Select and Deselect (ADR-0242). Skipped
   * once teardown has started, since a completed Subject must not be fed.
   */
  #raiseSelectionInputsChanged(): void {
    queueSelectionInputs(() => this.#emitSelectionInputs());
  }

  /**
   * Emits the Select and Deselect notification (ADR-0242). It runs when the
   * outermost selection-input scope closes, after the container finishes its
   * membership change.
   */
  #emitSelectionInputs(): void {
    if (!this.#triggersDisposed) {
      this.#selectionTrigger.next();
    }
  }

  // ── propertyChanged observable ───────────────────────────────────────────

  get propertyChanged(): Observable<string> {
    // Trigger (b) of registered reactive state: a subscription activates this VM first (R4.2), also inside a frame.
    return defer(() => {
      activateIdentity(identityOf(this));
      return this.#propertyChangedSubject;
    });
  }

  /**
   * Emit `propertyName` only on the VM-local `propertyChanged` stream. A
   * forwarding decorator emits through its canonical ownership identity, whose
   * stream it exposes (#1352).
   */
  protected _raisePropertyChanged(propertyName: string): void {
    const owner = this._ownershipIdentity;
    if (owner !== this) {
      const forwarded = announcements;
      if (forwarded === null) owner._raisePropertyChanged(propertyName);
      else forwarded.forward(this, propertyName, () => { owner._raisePropertyChanged(propertyName); });
      return;
    }
    if (this.#triggersDisposed) return;
    const announced = announcements;
    if (announced === null) {
      this.#propertyChangedSubject.next(propertyName);
      return;
    }
    // R9.8, R15.2, R15.3: a flush and a publication. The flush can dispose this VM, so the emission checks again.
    announced.notify(this, propertyName, () => {
      if (!this.#triggersDisposed) this.#propertyChangedSubject.next(propertyName);
    });
  }

  /**
   * Publish one hub message, then one VM-local notification for assigned
   * state. A forwarding decorator publishes through its canonical ownership
   * identity: the message names that VM as its sender (#1352).
   */
  protected _notifyPropertyChanged(propertyName: string): void {
    const owner = this._ownershipIdentity;
    if (owner !== this) {
      const forwarded = announcements;
      if (forwarded === null) owner._notifyPropertyChanged(propertyName);
      else forwarded.forward(this, propertyName, () => { owner._notifyPropertyChanged(propertyName); });
      return;
    }
    const announced = announcements;
    if (announced === null) {
      this.#notify(propertyName);
      return;
    }
    if (this.#isNotificationClosed()) return;
    // R9.8, R15.2, R15.3: a flush and a publication. The flush can dispose this VM, so the pair checks again.
    announced.notify(this, propertyName, () => {
      this.#notify(propertyName);
    });
  }

  /** Disposed, or the triggers have completed: no helper pair is admitted. */
  #isNotificationClosed(): boolean {
    return this.#status === ConstructionStatus.Disposed || this.#triggersDisposed;
  }

  /** The helper pair (spec 05 §2.3): one hub message, then one VM-local notification. */
  #notify(propertyName: string): void {
    if (this.#isNotificationClosed()) return;
    this.#activePropertyNotifications += 1;
    try {
      try {
        this.#hub.send(PropertyChangedMessage.create(this, this.#name, propertyName));
      } finally {
        // Complete the admitted pair even when a hub observer disposes this VM.
        this.#propertyChangedSubject.next(propertyName);
      }
    } finally {
      this.#activePropertyNotifications -= 1;
      if (
        this.#activePropertyNotifications === 0 &&
        this.#propertyNotificationTeardownPending
      ) {
        this.#propertyNotificationTeardownPending = false;
        this.#propertyChangedSubject.complete();
      }
    }
  }

  // ── Built-in commands ────────────────────────────────────────────────────

  get selectCommand(): RelayCommand {
    return (this.#selectCommand ??= this.#buildCommand(
      () => this.canSelect(),
      () => this.select(),
      true,
    ));
  }

  get deselectCommand(): RelayCommand {
    return (this.#deselectCommand ??= this.#buildCommand(
      () => this.canDeselect(),
      () => this.deselect(),
      true,
    ));
  }

  // SelectNext / SelectPrevious are placeholder stubs on the leaf base — sibling navigation requires parent
  // enumeration, which Composite/Group override. The hardcoded `predicate(() => false)` makes the command's
  // canExecute report false for any orphan leaf, mirroring GRP-002's "predicates always return false when there's no
  // navigation slot" pattern (spec/12-conformance.md §9 GRP-002).
  //
  // VMX-104: the status trigger is wired too (matching select/deselect and the C#/Python/Swift flavors) so
  // canExecuteChanged fires on lifecycle transitions.
  get selectNextCommand(): RelayCommand {
    return (this.#selectNextCommand ??= this.#buildCommand(() => false, null, false));
  }

  get selectPreviousCommand(): RelayCommand {
    return (this.#selectPreviousCommand ??= this.#buildCommand(() => false, null, false));
  }

  get reconstructCommand(): RelayCommand {
    return (this.#reconstructCommand ??= this.#buildCommand(
      () => this.canReconstruct(),
      () => this.reconstruct(),
      false,
    ));
  }

  /**
   * Builds one built-in command on its first read (#1609). While the triggers are live, the command subscribes to the
   * status trigger, and also to the selection trigger when it is selection-driven. A command built after the triggers
   * have completed is disposed before it is returned, so a first read after disposal returns a disposed command.
   */
  #buildCommand(predicate: () => boolean, task: (() => void) | null, selectionDriven: boolean): RelayCommand {
    let builder = RelayCommand.builder().predicate(predicate);
    if (task !== null) builder = builder.task(task);
    if (!this.#triggersDisposed) {
      builder = builder.triggers(this.#statusTrigger.asObservable());
      if (selectionDriven) builder = builder.triggers(this.#selectionTrigger.asObservable());
    }
    const command = markLibraryCommand(builder.build());
    if (this.#triggersDisposed) command.dispose();
    return command;
  }

  // ── Lifecycle predicates ─────────────────────────────────────────────────

  canConstruct(): boolean {
    return (
      this.#status === ConstructionStatus.Destructed ||
      this.#status === ConstructionStatus.Constructed
    );
  }

  canDestruct(): boolean {
    return (
      this.#status === ConstructionStatus.Constructed ||
      this.#status === ConstructionStatus.Destructed
    );
  }

  canReconstruct(): boolean {
    return this.#status === ConstructionStatus.Constructed;
  }

  // ── Lifecycle operations ─────────────────────────────────────────────────

  construct(): void {
    this.#transition({
      operation: "construct",
      transient: ConstructionStatus.Constructing,
      settled: ConstructionStatus.Constructed,
      rollback: ConstructionStatus.Destructed,
      hook: () => this.#activateAndConstruct(),
    });
  }

  /**
   * The construct hook: trigger (a) of registered reactive state activates this VM after Constructing is published
   * and before `_onConstruct` (R4.2, R13.1 step 2). A usage error fails the construct (R3.12).
   */
  #activateAndConstruct(): void {
    activateIdentity(this);
    this._onConstruct();
  }

  destruct(): void {
    this.#transition({
      operation: "destruct",
      transient: ConstructionStatus.Destructing,
      settled: ConstructionStatus.Destructed,
      rollback: ConstructionStatus.Constructed,
      hook: () => this._onDestruct(),
    });
  }

  /**
   * The body of construct() and destruct() (spec/02 §5). A background VM
   * publishes the transient status here, then runs the hook on the background
   * scheduler. Otherwise the phase runs inline. The in-flight guard is held
   * until the transition settles, or until a deferred completion does.
   */
  #transition(spec: TransitionSpec): void {
    // R5.7: a lifecycle call runs untracked, and is refused inside an evaluation frame.
    runLibrary(`${spec.operation}()`, "call", () => this.#runTransition(spec));
  }

  #runTransition(spec: TransitionSpec): void {
    this.#refuseDuringDisposeCascade(spec.operation);
    if (this.#status === spec.settled) {
      // A construct of a Constructed VM activates the forwarding decorators that joined it since (R3.8). It stays a
      // no-op that cannot fail: a decorator's usage error waits for another trigger (R3.12).
      if (spec.operation === "construct") activateQuietly(this);
      return;
    }

    requireTransition(this.#status, spec.operation);

    if (this.#inFlight) {
      throw new StatusTransitionError(this.#status, spec.operation);
    }
    this.#inFlight = true;

    if (this.#background) {
      try {
        this.#publishTransient(spec);
      } catch (error) {
        this.#releaseInFlight();
        throw error;
      }
      drainBackground(this.#sharedScheduler(), () => {
        this.#scheduleBackground(() => {
          // dispose() may have run between scheduling and execution; Disposed is
          // terminal (spec/02 invariant 3), and a started dispose cascade admits
          // no hook (spec/02 §7.2), so skip the work and the marshalled emission.
          if (this.#isDisposedOrCascading()) {
            this.#releaseInFlight();
            return;
          }
          let deferred: Deferral | null;
          try {
            deferred = this.#runPhaseHook(spec);
          } catch (e) {
            // VMX-007: roll _status back to the prior settled status and clear the
            // in-flight guard so a throwing background hook leaves the VM recoverable.
            this.#rollBackFailedBackgroundHook(spec.rollback, e);
            return;
          }
          // VMX-025: marshal the terminal status onto the foreground scheduler so
          // subscribers observe the change on the foreground (UI) thread, not the
          // background (pool) thread. _setStatus re-checks Disposed, so a dispose()
          // landing before this runs still aborts the transition — no resurrection,
          // no post-dispose publish.
          this.#completeTransition(deferred, spec.settled, spec.rollback, true);
        });
      });
    } else {
      let pending = false;
      try {
        const phase = this.#runPhase(spec);
        if (phase !== null) {
          pending = this.#completeTransition(phase.deferred, spec.settled, spec.rollback, false);
        }
      } finally {
        if (!pending) this.#releaseInFlight();
      }
    }
  }

  /**
   * Publish the transient status of a phase. When the publication fails, restore
   * the rollback status and rethrow; the publication failure stays primary.
   */
  #publishTransient(spec: PhaseSpec): void {
    try {
      this._setStatus(spec.transient);
    } catch (error) {
      this.#restoreStatusAfterPublicationFailure(spec.rollback);
      throw error;
    }
  }

  /**
   * Run one synchronous phase: publish the transient status, then run the hook.
   * Returns null without running the hook when the VM is disposing or disposed.
   * A failing hook publishes the rollback status and rethrows (spec/02-lifecycle.md §2.5).
   */
  #runPhase(spec: PhaseSpec): { readonly deferred: Deferral | null } | null {
    this.#publishTransient(spec);
    if (this.#isDisposedOrCascading()) return null;
    let deferred: Deferral | null;
    try {
      deferred = this.#runPhaseHook(spec);
    } catch (e) {
      // VMX-007: a throwing hook must not wedge the VM in the transient status.
      this._setStatus(spec.rollback);
      throw e;
    }
    return { deferred };
  }

  reconstruct(): void {
    runLibrary("reconstruct()", "call", () => this.#reconstruct());
  }

  #reconstruct(): void {
    this.#refuseDuringDisposeCascade("reconstruct");
    requireTransition(this.#status, "reconstruct");

    if (this.#inFlight) {
      throw new StatusTransitionError(this.#status, "reconstruct");
    }
    this.#inFlight = true;

    let pending = false;
    try {
      const destruct = this.#runPhase({
        transient: ConstructionStatus.Destructing,
        rollback: ConstructionStatus.Constructed,
        hook: () => this._onDestruct(),
      });
      if (destruct === null) return;
      const deferred = destruct.deferred;
      if (deferred !== null) {
        // A background child is still destructing: continue with the construct
        // phase only once every child has reached Destructed (spec/02 §6).
        pending = true;
        let settling = true;
        deferred.then(({ failed, error, rethrow }) => {
          if (failed) {
            try {
              this._setStatus(ConstructionStatus.Constructed);
            } finally {
              this.#releaseInFlight();
            }
            if (rethrow) this.#surfaceSettledFailure(error, settling);
            return;
          }
          try {
            let stillPending = false;
            try {
              stillPending = this.#reconstructConstructPhase();
            } finally {
              if (!stillPending) this.#releaseInFlight();
            }
          } catch (e) {
            // The construct phase has already rolled back (VMX-007). An
            // inline throw here would drop work queued in this flush (#1053).
            this.#surfaceSettledFailure(e, settling);
          }
        });
        settling = false;
        return;
      }
      pending = this.#reconstructConstructPhase();
    } finally {
      if (!pending) this.#releaseInFlight();
    }
  }

  /**
   * The Destructed → Constructing → Constructed half of reconstruct(). Returns
   * true while the construct phase waits for a background child.
   */
  #reconstructConstructPhase(): boolean {
    this._setStatus(ConstructionStatus.Destructed);
    if (this.#isDisposedOrCascading()) return false;

    const phase = this.#runPhase({
      transient: ConstructionStatus.Constructing,
      rollback: ConstructionStatus.Destructed,
      hook: () => this.#activateAndConstruct(),
    });
    if (phase === null) return false;
    return this.#completeTransition(
      phase.deferred,
      ConstructionStatus.Constructed,
      ConstructionStatus.Destructed,
      false,
    );
  }

  /**
   * Publish the terminal status of a transition whose hook has returned. When
   * the hook deferred completion (a background child is still settling), the
   * terminal status — or the rollback status if a child failed — is published
   * once the deferral settles, and the in-flight guard is held until then.
   * Returns true while the transition is pending. A synchronous, non-foreground
   * completion leaves clearing the in-flight guard to the caller.
   *
   * A deferred walk can fail inside a flush of the foreground scheduler, where a
   * throw drops the work queued behind it (#1053, as #726 for a hook). So a
   * rethrown failure goes through `#surfaceRollbackFailure` or
   * `#surfaceSettledFailure`, and completions are queued as counted actions.
   */
  #completeTransition(
    deferred: Deferral | null,
    success: ConstructionStatus,
    rollback: ConstructionStatus,
    foreground: boolean,
  ): boolean {
    // Publish, then release the in-flight guard (as the synchronous path and
    // the C#/Python flavors do), so an observer of the terminal status cannot
    // start a reentrant transition. A parent waiting on this VM continues only
    // after the release (see #runWhenReleased), so it may legally start this
    // VM's next transition (reconstruct).
    let settling = false;
    const finish = (status: ConstructionStatus): void => {
      const failure = status === success ? this.#startReactions(success) : null;
      try {
        this._setStatus(failure === null ? status : rollback);
      } finally {
        this.#releaseInFlight();
      }
      if (failure !== null) this.#surfaceSettledFailure(failure.error, settling);
    };
    if (deferred === null) {
      if (foreground) {
        this.#queueCompletion(() => { finish(success); });
        return false;
      }
      const failure = this.#startReactions(success);
      this._setStatus(failure === null ? success : rollback);
      if (failure !== null) throw failure.error;
      return false;
    }
    settling = true;
    deferred.then(({ failed, error, rethrow }) => {
      const status = failed ? rollback : success;
      if (!foreground) {
        finish(status);
        if (failed && rethrow) this.#surfaceSettledFailure(error, settling);
        return;
      }
      if (!(failed && rethrow)) {
        this.#queueCompletion(() => { finish(status); });
        return;
      }
      this.#surfaceRollbackFailure(() => { finish(status); }, error, false);
    });
    settling = false;
    return true;
  }

  /** The reactions of a construct start before Constructed is published (R13.1 step 5). Returns the failure of a start. */
  #startReactions(status: ConstructionStatus): { readonly error: unknown } | null {
    return sequences === null || status !== ConstructionStatus.Constructed ? null : sequences.start(this);
  }

  /**
   * Clear the in-flight guard, then run the continuations of parents that
   * observed this VM settle during the transition that just ended. A
   * continuation failure is rethrown after every continuation has run, so it
   * surfaces from the work that published this VM's terminal status — for a
   * background VM, the dispatcher's scheduled work, as a throwing background
   * hook does — instead of from inside a propertyChanged subscriber,
   * where rxjs would report it as an unhandled error.
   */
  #releaseInFlight(): void {
    this.#inFlight = false;
    this.#runAfterRelease();
  }

  /**
   * Run the queued parent continuations. `dispose()` runs them too: a VM
   * disposed while its transition is deferred (for example mid-reconstruct)
   * never releases its guard, and a waiting parent must still settle.
   */
  #runAfterRelease(): void {
    if (this.#afterRelease.length === 0) return;
    const continuations = this.#afterRelease;
    this.#afterRelease = [];
    let failed = false;
    let failure: unknown;
    for (const continuation of continuations) {
      try {
        continuation();
      } catch (error) {
        if (!failed) {
          failed = true;
          failure = error;
        }
      }
    }
    if (failed) throw failure;
  }

  /**
   * Run `continuation` once this VM is no longer in flight: immediately when it
   * is idle or Disposed, otherwise right after its current transition releases
   * the guard or this VM is disposed.
   */
  #runWhenReleased(continuation: () => void): void {
    if (this.#inFlight && this.#status !== ConstructionStatus.Disposed) {
      this.#afterRelease.push(continuation);
    } else {
      continuation();
    }
  }

  static {
    // Internal seams for compensateAutoConstruct; they stay out of the declarations.
    setRunWhenReleased((vm, continuation) => { vm.#runWhenReleased(continuation); });
    setLocalChanges((vm) => vm._ownershipIdentity.#propertyChangedSubject);
    // Internal seams of registered reactive state (src/reactive/); they stay out of the declarations.
    markLibraryClass(this.prototype);
    setSenderActivation((identity) => { if (#reactiveFlags in identity) activateIdentity(identity); });
    setViewModelSeam({
      isViewModel: (value): value is ComponentVMBase => #reactiveFlags in value,
      isActivated: (vm) => (vm.#reactiveFlags & REACTIVE_ACTIVATED) !== 0,
      markActivated: (vm) => { vm.#reactiveFlags |= REACTIVE_ACTIVATED; },
      isDisposalStarted: (vm) => (vm.#reactiveFlags & REACTIVE_DISPOSAL_STARTED) !== 0,
      markDisposalStarted: (vm) => { vm.#reactiveFlags |= REACTIVE_DISPOSAL_STARTED; },
      isDisposed: (vm) => vm.#status === ConstructionStatus.Disposed,
      stateOf: (vm) => vm.#reactiveState,
      setState: (vm, state) => { vm.#reactiveState = state; },
      nameOf: (vm) => vm.#name,
      hubOf: (vm) => vm.#hub,
      membersOf: (vm) => vm.#members,
      notify: (vm, name) => {
        const announced = announcements;
        if (announced === null) vm._notifyPropertyChanged(name);
        else announced.announce(vm, name, () => { vm._notifyPropertyChanged(name); });
      },
    });
  }

  /** Run the hook of `spec`, with the walk of the registered members (R13.1 step 4, R13.2 step 4). */
  #runPhaseHook(spec: PhaseSpec): Deferral | null {
    if (sequences === null) return this.#runLifecycleHookPhase(spec.hook);
    const construct = spec.transient === ConstructionStatus.Constructing;
    return sequences.runPhase(this, {
      construct,
      hook: spec.hook,
      run: (body) => this.#runLifecycleHookPhase(body),
      walk: (children, after) => this.#walkChildren(children, construct, after, undefined, undefined),
      schedule: (work) => {
        if (this.#background) this.#scheduleBackground(work);
        else work();
      },
    });
  }

  /** Run a lifecycle hook and return its deferred completion, if it registered one. */
  #runLifecycleHookPhase(hook: () => void): DeferredLifecycle | null {
    this.#deferredLifecycle = null;
    try {
      this.#runLifecycleHook(hook);
    } catch (error) {
      this.#abandonDeferredLifecycle();
      throw error;
    }
    // The hook may have registered a deferral through _transitionChildren.
    const deferred = this.#deferredLifecycle as DeferredLifecycle | null;
    this.#deferredLifecycle = null;
    if (deferred !== null && this.#isDisposedOrCascading()) {
      this.#abandonDeferredLifecycle();
      return null;
    }
    return deferred;
  }

  #abandonDeferredLifecycle(): void {
    this.#deferredLifecycle = null;
    const cancel = this.#cancelChildWait;
    this.#cancelChildWait = null;
    cancel?.();
  }

  /**
   * Stop waiting for a pending child transition without settling this VM, so
   * a child reaching Disposed does not roll this VM back first. The VMx
   * containers do this through `_beginDisposeCascade` at the start of
   * `dispose()`, which also closes hook admission.
   *
   * @deprecated No VMx code calls this member, and no public replacement exists.
   * Removal is tracked with #690.
   */
  protected _abandonChildTransition(): void {
    this.#abandonDeferredLifecycle();
  }

  /**
   * @internal Unsupported: not part of the public API; containers only.
   * Start the inline dispose cascade (spec/02 §7.2, ADR-0175). A container
   * calls this at the start of `dispose()`, before it disposes its first
   * child. It abandons a pending child wait, as `_abandonChildTransition`
   * does, and closes hook admission: until this VM publishes Disposed, a
   * `construct()`, `destruct()` or `reconstruct()` call throws the
   * `StatusTransitionError` of a Disposed VM, no hook runs, and no status
   * other than Disposed commits.
   */
  protected _beginDisposeCascade(): void {
    // R13.3 step 1: registrations are ignored and activation is refused from here (R3.4, R4.3).
    this.#reactiveFlags |= REACTIVE_DISPOSAL_STARTED;
    this.#cascadeStarted = true;
    // R13.3 step 2: the reactions end while the children are alive.
    if (sequences !== null) sequences.tearDown(this);
    this.#abandonDeferredLifecycle();
  }

  /**
   * Construct (`construct === true`) or destruct the given child VMs as part
   * of this VM's own transition (spec/02-lifecycle.md §6.1, ADR-0162). A leaf
   * VM that holds member VMs calls this from its `_onConstruct` or
   * `_onDestruct` override, so the members settle before this VM publishes
   * `Constructed` or `Destructed`:
   *
   * - The walk takes `children` in the order given, one child at a time: a
   *   child starts only after the previous child settled. To destruct in
   *   reverse order, pass a reversed list.
   * - A child already at the target status, or `Disposed`, is skipped. A
   *   child already in the transient status (`Constructing` /
   *   `Destructing`) is joined: the walk waits for it and does not start it
   *   again. A child that reaches `Disposed` during the wait counts as
   *   settled (ADR-0189).
   * - A child left in its transient status (a background child) defers this
   *   VM's terminal status. This VM stays `Constructing` / `Destructing` until
   *   the child settles, and then the walk continues.
   * - A child that settles at any other status (its hook failed) stops the
   *   walk and rolls this VM back to its prior settled status. Siblings that
   *   already reached the target are not undone. A synchronous failure is
   *   thrown from `construct()` / `destruct()`.
   * - `after` runs exactly once, after every child reached the target and
   *   before this VM publishes its terminal status. A throwing `after` rolls
   *   this VM back like a child failure.
   * - A walk that lists its own VM, or that would join a child whose walk
   *   waits back on this VM, throws an `Error` and starts no child (ADR-0255).
   *   This VM then rolls back like a failing child.
   *
   * Call it only from this VM's own construct or destruct hook, including the
   * two phases of `reconstruct()`. A call from anywhere else throws an `Error`
   * and starts no child. `children` is read lazily, one child at a time.
   *
   * @example
   * ```ts
   * protected override _onConstruct(): void {
   *   super._onConstruct();
   *   this._transitionChildren([this.chart, this.table], true);
   * }
   * protected override _onDestruct(): void {
   *   this._transitionChildren([this.table, this.chart], false, () => super._onDestruct());
   * }
   * ```
   */
  protected _transitionChildren(
    children: Iterable<ComponentVMBase>,
    construct: boolean,
    after?: () => void,
  ): void {
    this.#requireOwnLifecycleHook();
    this.#walkChildren(children, construct, after, undefined, undefined);
  }

  /**
   * @internal Unsupported: not part of the public API; containers only.
   * Container form of {@link _transitionChildren}. A child in
   * `joined` already started this transition (factory population): it is
   * joined and its settled status is final, so it is never restarted.
   * `joined` is read live, so a container can extend its walk while it runs.
   * With `isMember`, the walk counts members only (spec/06 §5.1, ADR-0186): it
   * skips a child that is not a member before it starts or joins it, and a
   * child that is no longer a member when it settles does not fail the walk.
   */
  protected _transitionChildrenJoining(
    children: Iterable<ComponentVMBase>,
    construct: boolean,
    after: (() => void) | undefined,
    joined: ReadonlySet<ComponentVMBase>,
    isMember?: (child: ComponentVMBase) => boolean,
  ): void {
    this.#requireOwnLifecycleHook();
    this.#walkChildren(children, construct, after, joined, isMember);
  }

  #requireOwnLifecycleHook(): void {
    if (!this.#activeLifecycleHook) {
      throw new Error(
        "_transitionChildren can only be called from this VM's own construct or destruct hook",
      );
    }
  }

  /**
   * Records that this VM's walk starts or joins `child` (ADR-0255). A walk over
   * its own view-model is refused. Otherwise the walk targets reached from
   * `child` are followed: when they lead back to this VM, the walk would wait
   * on itself through other walks and never settle. Then the walk throws, with
   * no target set, before it starts or joins anything.
   */
  #claimWalkTarget(child: ComponentVMBase): void {
    const target = child._ownershipIdentity;
    if (target === this) {
      throw new Error(`a walk cannot transition its own view-model '${this.name}'`);
    }
    this.#walkTarget = target;
    for (
      let current: ComponentVMBase | undefined = target;
      current !== undefined;
      current = current.#walkTarget
    ) {
      if (current === this) {
        this.#walkTarget = undefined;
        throw new Error(
          `joining '${target.name}' would close a walk cycle through '${this.name}'`,
        );
      }
    }
  }

  /** Clears the walk target once the walk no longer waits on its child (ADR-0255). */
  #releaseWalkTarget(): void {
    this.#walkTarget = undefined;
  }

  #walkChildren(
    children: Iterable<ComponentVMBase>,
    construct: boolean,
    after: (() => void) | undefined,
    joined: ReadonlySet<ComponentVMBase> | undefined,
    isMember: ((child: ComponentVMBase) => boolean) | undefined,
  ): void {
    // A child that is no longer a member does not change this VM (ADR-0186).
    const removed = (child: ComponentVMBase): boolean => isMember?.(child) === false;
    const target = construct ? ConstructionStatus.Constructed : ConstructionStatus.Destructed;
    const transient = construct
      ? ConstructionStatus.Constructing
      : ConstructionStatus.Destructing;
    const targetName = construct ? "Constructed" : "Destructed";
    const iterator = children[Symbol.iterator]();
    let deferred: DeferredLifecycle | null = null;
    const reachedTargetOrDisposed = (child: ComponentVMBase): boolean =>
      child.status === target || child.status === ConstructionStatus.Disposed;

    const settle = (result: DeferredLifecycleResult): void => {
      this.#cancelChildWait = null;
      deferred?.settle(result);
    };

    const waitFor = (child: ComponentVMBase): void => {
      if (deferred === null) {
        if (this.#deferredLifecycle !== null) {
          throw new Error("A lifecycle hook already deferred completion");
        }
        deferred = new DeferredLifecycle();
        this.#deferredLifecycle = deferred;
      }
      let done = false;
      let cancelled = false;
      let subscription: Subscription | undefined;
      const stopWaiting = (): boolean => {
        if (done) return false;
        done = true;
        subscription?.unsubscribe();
        // The walk no longer waits on this child (ADR-0255).
        this.#releaseWalkTarget();
        return true;
      };
      const continueWalk = (): void => {
        // This VM was disposed (or abandoned the wait) in the meantime.
        if (cancelled) return;
        // Read the status now, not at the settle: a joined reconstructing
        // child is Constructed again by its release (spec/02 §6). A child
        // that reached Disposed meanwhile counts as settled (ADR-0189), and
        // one that is no longer a member does not change this VM (ADR-0186).
        if (!reachedTargetOrDisposed(child) && !removed(child)) {
          // The child rolled back and surfaced its own failure.
          settle({
            failed: true,
            error: new Error(`Child '${child.name}' did not reach ${targetName}`),
            rethrow: false,
          });
          return;
        }
        let stillPending: boolean;
        try {
          stillPending = advance();
        } catch (error) {
          settle({ failed: true, error, rethrow: !(error instanceof JoinedChildFailure) });
          return;
        }
        if (!stillPending) settle({ failed: false, error: undefined, rethrow: false });
      };
      // A library wait is no observer: it reads the local surface without activating the child (R4.2 b), so an
      // activation error of the child reaches its own construct, not this subscription.
      subscription = child._ownershipIdentity.#propertyChangedSubject.subscribe({
        next: (name) => {
          // "isConstructed" is the last per-status notification _setStatus raises.
          if (name !== "isConstructed" || child.status === transient) return;
          if (!stopWaiting()) return;
          // Continue only after the child finished publishing and released its
          // in-flight guard, so this VM may start the child's next transition
          // and a failure here does not escape from the child's subscriber.
          child._ownershipIdentity.#runWhenReleased(continueWalk);
        },
        // The child's notifications ended: it is Disposed (ADR-0189).
        complete: () => {
          if (!stopWaiting()) return;
          continueWalk();
        },
      });
      // propertyChanged does not replay, so no settle can have arrived yet.
      this.#cancelChildWait = () => {
        cancelled = true;
        stopWaiting();
      };
    };

    // Returns true when a child is pending and the rest continues on its settle.
    const advance = (): boolean => {
      try {
        for (let next = iterator.next(); next.done !== true; next = iterator.next()) {
          const child = next.value;
          if (removed(child)) continue;
          // A Disposed child is skipped: no lifecycle call (spec/02 §6, ADR-0189).
          if (child.status === ConstructionStatus.Disposed) continue;
          // Refuse a self-walk or a walk cycle before the walk starts or joins
          // the child (ADR-0255).
          if (child.status !== target) this.#claimWalkTarget(child);
          if (
            child.status !== target &&
            child.status !== transient &&
            joined?.has(child) !== true
          ) {
            if (construct) child.construct();
            else child.destruct();
          }
          if (child.status === transient) {
            waitFor(child);
            return true;
          }
          this.#releaseWalkTarget();
          // A child disposed during its own transition counts as settled.
          if (!reachedTargetOrDisposed(child) && !removed(child)) {
            const message = `Child '${child.name}' did not reach ${targetName}`;
            // A joined child already surfaced its own failure.
            throw joined?.has(child) === true ? new JoinedChildFailure(message) : new Error(message);
          }
        }
      } catch (error) {
        this.#releaseWalkTarget();
        throw error;
      }
      after?.();
      return false;
    };

    advance();
  }

  dispose(): void {
    runLibrary("dispose()", "call", () => this.#dispose());
  }

  #dispose(): void {
    // A re-entrant call (for example from a member's disposal) is a no-op;
    // the outer call finishes the teardown.
    if (this.#status === ConstructionStatus.Disposed || this.#disposeStarted) return;
    this.#disposeStarted = true;
    // R13.3 step 1: registrations are ignored and activation is refused from here (R3.4, R4.3).
    this.#reactiveFlags |= REACTIVE_DISPOSAL_STARTED;
    // The member cascade closes hook admission first (spec/02 §7.2).
    this.#cascadeStarted = true;
    // R13.3 step 2: the reactions end while the members are alive.
    if (sequences !== null) sequences.tearDown(this);

    disposeBestEffort([
      // A transition waiting on a child never settles once Disposed.
      () => this.#abandonDeferredLifecycle(),
      // Depth-first (spec/02 §7.1, ADR-0162): members reach Disposed before
      // this VM publishes Disposed.
      () => this.#disposeMembers(),
      () => this._setStatus(ConstructionStatus.Disposed),
      // A composite clears this VM as its current child (spec/06 §4.3 rule 9,
      // ADR-0189). It skips the clear during its own dispose cascade.
      () => this._parent?.childDisposed(this),
      // A member leaves its owner's list (R11.5).
      () => { if (sequences !== null) sequences.disposed(this); },
      // A parent waiting for this VM's release now sees Disposed and settles.
      () => this.#runAfterRelease(),
      () => {
        if (this.#activeLifecycleHook) {
          this.#terminalCleanupPending = true;
        } else {
          this.#finishTerminalCleanup();
        }
      },
    ]);
  }

  #finishTerminalCleanup(): void {
    if (this.#terminalCleanupStarted) return;
    this.#terminalCleanupStarted = true;
    disposeBestEffort([
      () => this._onDispose(),
      // R13.3 step 7: the graph release.
      () => { if (sequences !== null) sequences.release(this); },
      () => this.#disposeOwnedResources(),
      () => {
        if (!this.#triggersDisposed) {
          this.#triggersDisposed = true;
          // R15.3: the VM-local surface announces nothing more.
          announcements?.release(this);
          this.#statusTrigger.complete();
          // Completed, never disposed (ADR-0242): see #emitSelectionInputs.
          this.#selectionTrigger.complete();
          if (this.#activePropertyNotifications === 0) {
            this.#propertyChangedSubject.complete();
          } else {
            this.#propertyNotificationTeardownPending = true;
          }
        }
      },
      // Only the commands that were read exist; disposal builds none (#1609).
      () => this.#selectCommand?.dispose(),
      () => this.#deselectCommand?.dispose(),
      () => this.#selectNextCommand?.dispose(),
      () => this.#selectPreviousCommand?.dispose(),
      () => this.#reconstructCommand?.dispose(),
    ]);
  }

  #restoreStatusAfterPublicationFailure(status: ConstructionStatus): void {
    try {
      this._setStatus(status);
    } catch {
      // The original transition publication failure remains primary.
    }
  }

  #runLifecycleHook(hook: () => void): void {
    this.#activeLifecycleHook = true;
    let hookFailed = false;
    let hookError: unknown;
    try {
      hook();
    } catch (error) {
      hookFailed = true;
      hookError = error;
    }
    this.#activeLifecycleHook = false;

    let cleanupFailed = false;
    let cleanupError: unknown;
    if (this.#terminalCleanupPending) {
      this.#terminalCleanupPending = false;
      try {
        this.#finishTerminalCleanup();
      } catch (error) {
        cleanupFailed = true;
        cleanupError = error;
      }
    }
    if (hookFailed) throw hookError;
    if (cleanupFailed) throw cleanupError;
  }

  // ── Selection ────────────────────────────────────────────────────────────

  canSelect(): boolean {
    return (
      this._parent !== null &&
      this._parent.supportsChildSelection &&
      this._parent.currentChild !== this &&
      this.#status === ConstructionStatus.Constructed
    );
  }

  select(): void {
    runLibrary("select()", "call", () => this.#select());
  }

  #select(): void {
    // A disposed VM's selection calls are silent no-ops (spec/02 §3).
    if (this.#status === ConstructionStatus.Disposed) return;
    if (this._parent !== null) {
      this._parent.selectChild(this);
    }
  }

  canDeselect(): boolean {
    return (
      this.#status !== ConstructionStatus.Disposed &&
      this._parent !== null &&
      this._parent.currentChild === this
    );
  }

  deselect(): void {
    runLibrary("deselect()", "call", () => this.#deselect());
  }

  #deselect(): void {
    if (this.#status === ConstructionStatus.Disposed) return;
    if (this._parent !== null) {
      this._parent.deselectChild(this);
    }
  }

  // ── Overridable lifecycle hooks ──────────────────────────────────────────

  protected _onConstruct(): void {
    if (this.#onConstructCb !== null) this.#onConstructCb();
  }

  protected _onDestruct(): void {
    if (this.#onDestructCb !== null) this.#onDestructCb();
  }

  protected _onDispose(): void {
    // override in subclasses
  }

  protected own<T extends OwnedResource>(resource: T): T {
    // A forwarding decorator registers on the wrapped component (ADR-0151).
    const owner = this._ownershipIdentity;
    if (owner !== this) return owner.own(resource);
    if (this.#status === ConstructionStatus.Disposed) {
      ComponentVMBase.#disposeOwnedResource(resource);
    } else {
      this.#ownedResources.push(resource);
    }
    return resource;
  }

  /**
   * Register `member` as a member VM that this VM disposes (spec/02 §7.1,
   * ADR-0162). `dispose()` disposes the members in registration order before
   * this VM publishes `Disposed`, so a member and its own children reach
   * `Disposed` first. Every member is disposed even when one throws; the
   * first failure is thrown from `dispose()` after the rest of the teardown.
   *
   * A member is not a container child: it has no parent link, takes no part
   * in selection, and is not constructed with this VM. Pass it to
   * {@link _transitionChildren} from the construct and destruct hooks to
   * transition it with this VM.
   *
   * A member registered while this VM is disposing or already disposed is
   * disposed at once, and a failure of that disposal is thrown from this
   * call. Registering this VM itself, or an owner above it, throws an
   * `Error`; so does registering a VM that has a container parent or that
   * another VM registered (ADR-0403). A member records this VM as its owner
   * until this VM takes its members for disposal, and registering it again
   * keeps one registration. Returns `member`, so a field can register it
   * inline:
   * `readonly chart = this.ownMember(new ChartVM(...))`.
   */
  protected ownMember<T extends ComponentVMBase>(member: T): T {
    // A forwarding decorator registers on the wrapped component (ADR-0151).
    const owner = this._ownershipIdentity;
    if (owner !== this) return owner.ownMember(member);
    const identity = member._ownershipIdentity;
    if (identity === owner) {
      throw new Error("A VM cannot register itself as its own member");
    }
    if (closesOwnerCycle(owner, identity)) {
      throw new Error("Member registration would create an ownership cycle");
    }
    const registeredBy = memberOwnerOf(identity);
    if (registeredBy !== owner && (member._parent !== null || registeredBy !== null)) {
      throw new Error(`Cannot register member '${member.name}': already owned`);
    }
    if (this.#disposeStarted || this.#status === ConstructionStatus.Disposed) {
      member.dispose();
    } else if (!this.#members.includes(member)) {
      this.#members.push(member);
      setMemberOwner(identity, owner);
    }
    return member;
  }

  #disposeMembers(): void {
    const members = this.#members.splice(0);
    for (const member of members) {
      const identity = member._ownershipIdentity;
      if (memberOwnerOf(identity) === this) setMemberOwner(identity, null);
    }
    disposeBestEffort(members.map((member) => () => member.dispose()));
  }

  static #disposeOwnedResource(resource: OwnedResource): void {
    try {
      if (typeof resource === "function") resource();
      else if ("dispose" in resource) resource.dispose();
      else resource.unsubscribe();
    } catch {
      // Terminal cleanup is best-effort; one failure must not block the rest.
    }
  }

  #disposeOwnedResources(): void {
    const resources = this.#ownedResources.splice(0).reverse();
    for (const resource of resources) {
      ComponentVMBase.#disposeOwnedResource(resource);
    }
  }

  // ── Internal helpers ─────────────────────────────────────────────────────

  protected _setStatus(newStatus: ConstructionStatus): void {
    if (!this.#admitsStatus(newStatus)) return;
    if (sequences === null) this.#commitStatus(newStatus);
    else sequences.commitStatus(this, newStatus, () => this.#commitStatus(newStatus));
  }

  #commitStatus(newStatus: ConstructionStatus): void {
    const native = nativeTracking;
    if (native === null) {
      this.#applyStatus(newStatus);
      return;
    }
    // R9.5, R9.8: the queued announcements of this VM go first, also before Disposed. Their observers can dispose
    // this VM, so the status is admitted again. R15.2: the commit comes before the assignment, with no user code in
    // between.
    native.flush(this);
    if (!this.#admitsStatus(newStatus)) return;
    const constructed = ConstructionStatus.Constructed;
    native.status(this, (this.#status === constructed) !== (newStatus === constructed), () => {
      this.#applyStatus(newStatus);
    });
  }

  #admitsStatus(newStatus: ConstructionStatus): boolean {
    // Disposed is terminal (spec/02 invariant 3): a background transition
    // racing dispose() must neither resurrect the VM nor publish
    // post-dispose status messages.
    if (this.#status === ConstructionStatus.Disposed) return false;
    // Once the inline dispose cascade has started, the next and last status is
    // Disposed (spec/02 §7.2, ADR-0175). A commit, rollback or restore of a
    // transition that started earlier publishes nothing.
    return !this.#cascadeStarted || newStatus === ConstructionStatus.Disposed;
  }

  #applyStatus(newStatus: ConstructionStatus): void {
    this.#status = newStatus;

    disposeBestEffort([
      () => this.#hub.send(
        ConstructionStatusChangedMessage.create(this, this.#name, newStatus),
      ),
      () => this._raisePropertyChanged("status"),
      () => this._raisePropertyChanged("isConstructed"),
      () => {
        if (!this.#triggersDisposed) {
          this.#statusTrigger.next();
        }
      },
    ]);
  }

  protected get _hub(): IMessageHub {
    return this.#hub;
  }

  protected get _dispatcher(): IDispatcher {
    return this.#dispatcher;
  }

  protected get _name(): string {
    return this.#name;
  }

  /**
   * Roll a failed background hook back to `rollback` on the foreground
   * (spec/11-threading.md §3; `_setStatus` re-checks Disposed), clear the
   * in-flight guard, and surface `error`.
   */
  #rollBackFailedBackgroundHook(rollback: ConstructionStatus, error: unknown): void {
    this.#surfaceRollbackFailure(() => {
      try {
        this._setStatus(rollback);
      } finally {
        this.#releaseInFlight();
      }
    }, error, true);
  }

  /**
   * Queue `restore` on the foreground and surface `error` without dropping a
   * queued completion.
   *
   * `RxDispatcher.immediate()` and `NullDispatcher` use `queueScheduler` for
   * both channels. A throw inside an active flush of that scheduler drops every
   * queued action (#726, #1053). `restore` can queue more work, such as the
   * rollback of a parent that waited on this VM. So `error` takes one of three
   * paths:
   *
   * - A background `construct()` or `destruct()` can still be inside its
   *   `schedule()` call on the shared scheduler. Then the outermost one records
   *   `error`, and it throws the error after the flush drains.
   * - A hook failure (`onBackground`) with separate schedulers throws `error`
   *   on the background, as #842 does. asyncScheduler reports it as an
   *   unobserved async throw.
   * - Otherwise `#throwAfterCountedActions` throws `error` on the foreground.
   */
  #surfaceRollbackFailure(restore: () => void, error: unknown, onBackground: boolean): void {
    this.#queueCompletion(restore);
    if (this.#recordOnActiveDrain(error)) return;
    if (this.#sharedScheduler() === null && onBackground) throw error;
    this.#throwAfterCountedActions(error);
  }

  /**
   * Surface `error` for a transition whose rollback has already run on this
   * call stack. A continuation can run while its own transition is still being
   * set up (`settling`). Then it throws to that caller, as before. Otherwise an
   * active drain records the error, or `#throwAfterCountedActions` throws it.
   */
  #surfaceSettledFailure(error: unknown, settling: boolean): void {
    if (settling) throw error;
    if (this.#recordOnActiveDrain(error)) return;
    this.#throwAfterCountedActions(error);
  }

  /**
   * Record `error` on the active drain of this VM's shared scheduler, if any.
   * The drain keeps the first failure of its flush. It reports every later
   * one through `reportUnhandled` (ADR-0200 §2.3).
   */
  #recordOnActiveDrain(error: unknown): boolean {
    return recordOnActiveDrain(this.#sharedScheduler(), error);
  }

  /** Queue `work` on the foreground as a counted completion (#1053). */
  #queueCompletion(work: () => void): void {
    this._scheduleForegroundCounted(work);
  }

  /**
   * @internal Unsupported: not part of the public API; containers only.
   * Queue `work` through `_scheduleForeground` as a counted foreground
   * action (#1053). A flush error from other work, also work that
   * VMx did not queue, does not drop it: its finalizer runs it (#1052). A
   * composite queues an asynchronous selection delivery here (#1421). A
   * scheduler that marks itself cancelled, such as a disposed
   * `ManualDispatcher`, does not run it.
   */
  protected _scheduleForegroundCounted(work: () => void): void {
    scheduleCounted(this.#dispatcher.foreground, (w) => this.#scheduleForegroundTracked(w), work);
  }

  /** Queue `work` on the background as a counted action (#1053). */
  #scheduleBackground(work: () => void): void {
    const { background } = this.#dispatcher;
    scheduleCounted(background, (w) => background.schedule(w), work);
  }

  /**
   * Schedule `work` through `_scheduleForeground` and return its subscription.
   * Returns null when an override does not pass `work` itself to the base
   * method, so VMx cannot recover that action (#1052).
   */
  #scheduleForegroundTracked(work: () => void): Subscription | null {
    const tracking: ForegroundTracking = { work, subscription: null };
    const outer = this.#foregroundTracking;
    this.#foregroundTracking = tracking;
    try {
      this._scheduleForeground(work);
    } finally {
      this.#foregroundTracking = outer;
    }
    return tracking.subscription;
  }

  /**
   * Throw `error` from a foreground action after the counted actions queued on
   * the foreground have run, so the throw drops none of them.
   *
   * While counted actions are pending, the action queues itself again behind
   * them. A throw can drop a counted action, and an override of
   * `_scheduleForeground` can skip one. Such an action never runs. So if no
   * counted action was queued or ran since the last pass, the action stops
   * waiting. It clears the stale count and throws.
   *
   * Two such failures in one synchronous flush both wait. Only the error of
   * the first throw to run leaves the flush. A throw that the scheduler
   * unsubscribes before it runs, for example after that error, reports
   * `error` through `reportUnhandled` instead (ADR-0200 §2.3). It does so even
   * on a scheduler that marked itself cancelled: cancellation stops work, not
   * reports. An active drain keeps the first recorded failure instead.
   */
  #throwAfterCountedActions(error: unknown): void {
    // During recovery, an error is already leaving the failed flush. This
    // failure is a later one, so it is reported (#1052, ADR-0200 §2.3).
    if (isRecovering(this.#dispatcher.foreground)) {
      reportUnhandled(error);
      return;
    }
    const counted = countedActionsOf(this.#dispatcher.foreground);
    let seen = counted.version;
    const schedule = (): void => {
      let ran = false;
      const attempt = (): void => {
        ran = true;
        if (counted.pending > 0 && counted.version !== seen) {
          seen = counted.version;
          schedule();
          return;
        }
        counted.pending = 0;
        throw error;
      };
      // A custom SchedulerLike can return an object without rxjs `add`.
      const subscription: Partial<Subscription> | null = this.#scheduleForegroundTracked(attempt);
      if (typeof subscription?.add === "function" && subscription.closed !== true) {
        subscription.add(() => {
          if (!ran) reportUnhandled(error);
        });
      }
    };
    schedule();
  }

  /** The scheduler that serves both channels, or null with separate schedulers. */
  #sharedScheduler(): SchedulerLike | null {
    const { foreground, background } = this.#dispatcher;
    return foreground === background ? foreground : null;
  }

  /** Schedule work on the foreground scheduler. */
  protected _scheduleForeground(work: () => void): void {
    const subscription = this.#dispatcher.foreground.schedule(work);
    const tracking = this.#foregroundTracking;
    if (tracking?.work === work) tracking.subscription = subscription;
  }
}
