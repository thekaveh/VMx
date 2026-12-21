/**
 * The membership transaction of a container, shared by CompositeVMBase and
 * GroupVM (spec/06 §4.2 and §4.3, spec/07 §1.1, ADR-0218). It holds the
 * transaction and dispose flags and their guards, and the attach, compensation
 * and rollback sequence of add, insert, setAt and population. Each container
 * keeps its own parent link, staging, publication and dispose policy as the
 * steps it passes in. Internal; not exported from the package.
 */
import type { ComponentVMBase, IOwningParentVM } from "./componentVMBase.js";
import type { ParentTransfer } from "./parentTransfer.js";
import {
  beginParentTransfer,
  captureParentTransferCommit,
  compensateAutoConstruct,
  ContainerRollbackError,
} from "./parentTransfer.js";
import { enterSelectionScope, leaveSelectionScope } from "./selectionInputScope.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { reportUnhandled } from "../services/reportUnhandled.js";
import { activateAttached } from "../reactive/activation.js";

/** The error of a structural change inside an open membership transaction (spec/06 §4.3 rule 4). */
export function transactionInProgress(): Error {
  return new Error("Container membership transaction is already in progress");
}

function disposingError(): Error {
  return new Error("Cannot attach a child while the container is disposing");
}

/**
 * The flags and guards of one container's membership transaction. The owner
 * gives its `dispose()` and, optionally, the check that lets a deferred
 * disposal run when the transaction ends.
 */
export class MembershipTransaction {
  #active = false;
  #disposeRequested = false;
  #disposeDeferred = false;
  /** A publication deferred until the transaction ends (ADR-0266). */
  #deferredPublication: (() => void) | null = null;
  readonly #dispose: () => void;
  readonly #canRunDeferredDispose: () => boolean;

  constructor(dispose: () => void, canRunDeferredDispose: () => boolean = () => true) {
    this.#dispose = dispose;
    this.#canRunDeferredDispose = canRunDeferredDispose;
  }

  /** A membership transaction is open. */
  get active(): boolean {
    return this.#active;
  }

  get disposeRequested(): boolean {
    return this.#disposeRequested;
  }

  get disposeDeferred(): boolean {
    return this.#disposeDeferred;
  }

  /** A disposal is requested or deferred (spec/06 §4.3 rule 3). */
  get disposePending(): boolean {
    return this.#disposeRequested || this.#disposeDeferred;
  }

  /** The admission guard: refuses while disposing and inside an open transaction. */
  requireAdmission(): void {
    if (this.disposePending) throw disposingError();
    if (this.#active) throw transactionInProgress();
  }

  /** The continue guard: refuses an attach that a disposal has overtaken. */
  requireCanContinue(): void {
    if (this.disposePending) throw disposingError();
  }

  /**
   * Opens the transaction after the admission guard. The transaction is a
   * selection-input scope (ADR-0242), which its end closes.
   */
  begin(): void {
    this.requireAdmission();
    this.#active = true;
    enterSelectionScope();
  }

  /**
   * Defers `publish` until this transaction ends (ADR-0266). It runs while the
   * transaction is still held, so a structural call from its subscribers is
   * refused like any other publication. At most one publication is deferred:
   * a later one replaces it, and the owner's Reset describes the final state.
   */
  deferPublication(publish: () => void): void {
    this.#deferredPublication = publish;
  }

  /**
   * Ends the transaction. A deferred publication runs first, still under the
   * transaction. Then the scope closes, so a queued Select and Deselect
   * notification runs with no membership change in progress (ADR-0242). Then a
   * deferred disposal runs once the owner allows it. `propagateDisposeFailure`
   * is false on a failure path, where the caller already rethrows its own
   * error. There a deferred publication's failure takes the stream-fed route,
   * rxjs `config.onUnhandledError` (spec/03 §3.6 rule 4, ADR-0408), and a
   * deferred disposal's failure is dropped.
   */
  end(propagateDisposeFailure = true): void {
    let publicationFailure: { readonly error: unknown } | undefined;
    const publish = this.#deferredPublication;
    if (publish !== null) {
      this.#deferredPublication = null;
      try {
        publish();
      } catch (error) {
        if (propagateDisposeFailure) publicationFailure = { error };
        else reportUnhandled(error);
      }
    }
    this.#active = false;
    try {
      leaveSelectionScope();
    } finally {
      if (this.#disposeDeferred && this.#canRunDeferredDispose()) {
        this.runDeferredDispose(propagateDisposeFailure);
      }
    }
    if (publicationFailure !== undefined) throw publicationFailure.error;
  }

  /**
   * Runs the deferred disposal now. The flag is cleared first; the owner's
   * `dispose()` defers again when a transaction is still open.
   */
  runDeferredDispose(propagateDisposeFailure: boolean): void {
    this.#disposeDeferred = false;
    try {
      this.#dispose();
    } catch (error) {
      if (propagateDisposeFailure) throw error;
    }
  }

  /** Defers a disposal requested while a transaction or publication is open (spec/06 §4.3 rule 5). */
  deferDispose(): void {
    this.#disposeDeferred = true;
  }

  /** Admits a disposal: it is requested, and no longer deferred. */
  markDisposeRequested(): void {
    this.#disposeRequested = true;
    this.#disposeDeferred = false;
  }

  /**
   * Publishes the committed change, rethrows a failed commit, and ends the
   * transaction. A failure while publishing or committing ends it without
   * propagating a deferred dispose failure, then rethrows that failure.
   */
  publishAndEnd(publish: () => void, commitError?: Error): void {
    try {
      publish();
      if (commitError !== undefined) throw commitError;
    } catch (error) {
      this.end(false);
      throw error;
    }
    this.end();
  }
}

/**
 * The member index of a container (#2503): each member's ownership identity
 * mapped to the member, so that a membership test does not scan the child
 * list. It changes only with the container's `_children`, under the same gate.
 * Internal; not exported from the package.
 */
export class MemberIndex<VM extends ComponentVMBase> {
  readonly #members = new Map<ComponentVMBase, VM>();

  /** True when `vm` itself is a member, not a forwarding alias of one (#2503). */
  isMember(vm: ComponentVMBase): boolean {
    return this.#members.get(vm._ownershipIdentity) === vm;
  }

  /** True when a member has the ownership identity of `vm`. */
  has(vm: ComponentVMBase): boolean {
    return this.#members.has(vm._ownershipIdentity);
  }

  add(child: VM): void {
    this.#members.set(child._ownershipIdentity, child);
  }

  remove(child: VM): void {
    this.#members.delete(child._ownershipIdentity);
  }

  clear(): void {
    this.#members.clear();
  }

  /**
   * Reverses a `place` for an attached child: it leaves `children` and the
   * index, and its parent link is cleared when `parent` owns it.
   */
  unplace(children: VM[], child: VM, parent: IOwningParentVM): void {
    const actual = children.lastIndexOf(child);
    if (actual >= 0) {
      children.splice(actual, 1);
      this.remove(child);
    }
    if (child._parent === parent) child._parent = null;
  }
}

/** The container-specific steps of one attach (spec/06 §4.2, spec/07 §1.1). */
export interface AttachSteps<VM extends ComponentVMBase> {
  /** The container that owns the children. */
  readonly owner: ComponentVMBase;
  /** The parent that the child transfers to: the container, or a group's parent adapter. */
  readonly parent: IOwningParentVM;
  /** Links the child into the container: the insert, push or replace, and its parent link. */
  place(child: VM): void;
  /** Reverses `place` for an attached child; the child has left the container afterwards. */
  unplace(child: VM): void;
  /** Auto-constructs an added child (the container's `_maybeAutoConstruct`). */
  autoConstruct(child: VM): void;
  /** Composite only: marks an attached child as unadmitted (spec/06 §4.3 rule 2). */
  stage?(child: VM): void;
  /** Composite only: admits the staged children after the commit, or forgets them on rollback. */
  admit?(): void;
}

/** The steps of a factory population: the attach steps and the population join. */
export interface PopulationSteps<VM extends ComponentVMBase> extends AttachSteps<VM> {
  /** Joins a child that the population started to the construct walk. */
  join(child: VM): void;
  /** Runs after the rollback when the population fails before any child hook runs. */
  refused?(): void;
}

/**
 * Attaches `child` as one membership change. It transfers the child from its
 * old parent, links it in, auto-constructs it and checks that the transaction
 * can continue. On failure it unplaces the child, compensates its
 * auto-construct, rolls the transfer back and ends the transaction, then
 * rethrows; the error is a `ContainerRollbackError` when the compensation also
 * fails. Otherwise it commits the transfer and admits the staged child.
 *
 * The caller has begun the transaction and publishes the change. Returns the
 * failure of the transfer commit, or `undefined`. The committed child of an
 * activated container is activated before that change send, also when the
 * transfer commit failed (trigger (c) of registered reactive state, R4.2).
 */
export function attachChild<VM extends ComponentVMBase>(
  tx: MembershipTransaction,
  child: VM,
  steps: AttachSteps<VM>,
): Error | undefined {
  let transfer: ParentTransfer | null = null;
  let attached = false;
  const originalStatus = child.status;
  try {
    transfer = beginParentTransfer(child, steps.parent);
    tx.requireCanContinue();
    steps.place(child);
    attached = true;
    steps.stage?.(child);
    steps.autoConstruct(child);
    tx.requireCanContinue();
  } catch (error) {
    if (attached) steps.unplace(child);
    // Compensation runs after the child left the container (ADR-0218 rule 7).
    const compensationError = compensateAutoConstruct(child, originalStatus);
    try {
      transfer?.rollback();
    } finally {
      steps.admit?.();
      tx.end(false);
    }
    if (compensationError !== undefined) {
      throw new ContainerRollbackError(error, compensationError);
    }
    throw error;
  }
  const commitError = captureParentTransferCommit(transfer);
  // Admitted after the old parent's detach commit (COMP-006, spec/06 §4.3 rule 2).
  steps.admit?.();
  activateAttached(steps.owner, [child]);
  return commitError;
}

/**
 * Attaches a factory population as one membership change: each child is
 * transferred, linked in and staged, then constructed or auto-constructed as a
 * whole, so no child hook runs before the full snapshot is visible. On failure
 * every placed child is unplaced and compensated, last first, keeping only the
 * first compensation failure; the transfers are then rolled back, last first.
 *
 * The caller has begun the transaction and publishes the change. Returns the
 * first failure of the transfer commits, or `undefined`. The committed children
 * of an activated container are activated before that change send (trigger (c)
 * of registered reactive state, R4.2).
 */
export function attachPopulation<VM extends ComponentVMBase>(
  tx: MembershipTransaction,
  children: readonly VM[],
  steps: PopulationSteps<VM>,
): Error | undefined {
  const transfers: ParentTransfer[] = [];
  const placed: { child: VM; originalStatus: ConstructionStatus }[] = [];
  let hooksStarted = false;
  try {
    tx.requireCanContinue();
    for (const child of children) {
      transfers.push(beginParentTransfer(child, steps.parent));
      // Recorded before `place`, so a child that is only partly placed is still unwound.
      placed.push({ child, originalStatus: child.status });
      steps.place(child);
      steps.stage?.(child);
    }
    // Make the entire snapshot visible before any child hook runs.
    hooksStarted = true;
    for (const child of children) {
      if (
        steps.owner.status === ConstructionStatus.Constructing &&
        child.status !== ConstructionStatus.Constructed
      ) {
        child.construct();
        steps.join(child);
      } else {
        steps.autoConstruct(child);
      }
    }
    tx.requireCanContinue();
  } catch (error) {
    let compensationError: unknown;
    for (const { child, originalStatus } of [...placed].reverse()) {
      steps.unplace(child);
      // Compensate every child; keep only the first failure. The call is not
      // skipped after a failure, so each child is still compensated.
      const failure = compensateAutoConstruct(child, originalStatus);
      compensationError ??= failure;
    }
    try {
      for (const transfer of [...transfers].reverse()) transfer.rollback();
    } finally {
      steps.admit?.();
      tx.end(false);
    }
    if (!hooksStarted) steps.refused?.();
    if (compensationError !== undefined) {
      throw new ContainerRollbackError(error, compensationError);
    }
    throw error;
  }
  let commitError: Error | undefined;
  for (const transfer of transfers) {
    // Every commit runs, so each transfer finishes; only the first failure is kept.
    const failure = captureParentTransferCommit(transfer);
    commitError ??= failure;
  }
  // Admitted after the old parents' detach commits (COMP-006, spec/06 §4.3 rule 2).
  steps.admit?.();
  activateAttached(steps.owner, children);
  return commitError;
}
