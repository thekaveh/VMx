/**
 * Parent transfer and container compensation for ComponentVMBase (internal).
 *
 * `beginParentTransfer` stages a child's move from its old container to a new
 * one as one transaction. `compensateAutoConstruct` returns an auto-started
 * child to Destructed after a failed container change (spec/06 §4.2, ADR-0218
 * rule 7). Only `ContainerRollbackError` is public: the package index exports
 * it and no other name in this module.
 */
import type { Subscription } from "rxjs";
import type { ComponentVMBase, IOwningParentVM } from "./componentVMBase.js";
import { closesOwnerCycle, refuseOwned } from "./memberOwners.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import { reportUnhandled } from "../services/reportUnhandled.js";

/** @internal One-shot staged old-parent removal. */
export class ParentTransfer {
  #finished = false;

  constructor(
    private readonly commitAction: () => void,
    private readonly rollbackAction: () => void,
  ) {}

  commit(): void {
    if (this.#finished) throw new Error("Parent transfer is already finished");
    this.#finished = true;
    this.commitAction();
  }

  rollback(): void {
    if (this.#finished) throw new Error("Parent transfer is already finished");
    this.#finished = true;
    this.rollbackAction();
  }
}

/** @internal Commit ownership without interrupting destination publication. */
export function captureParentTransferCommit(transfer: ParentTransfer): Error | undefined {
  try {
    transfer.commit();
  } catch (error) {
    return error instanceof Error
      ? error
      : new Error("Parent transfer commit failed", { cause: error });
  }
  return undefined;
}

/**
 * Thrown when a lifecycle operation fails and its compensation also fails, so
 * the exact rollback cannot finish (spec/06 §4.2, ADR-0218). The throwers are
 * `CompositeVMBase` and `GroupVM` mutations, and `TokenPagedComposition` load
 * and refresh with auto-construct (ADR-0261). `cause` is the original failure,
 * and `rollbackError` is the first compensation failure.
 */
export class ContainerRollbackError extends Error {
  readonly rollbackError: unknown;

  constructor(originalError: unknown, rollbackError: unknown) {
    super("Lifecycle operation failed and its compensation also failed", {
      cause: originalError,
    });
    this.name = "ContainerRollbackError";
    this.rollbackError = rollbackError;
  }
}

/** Set by the `ComponentVMBase` static block: runs `continuation` once `vm` is released. */
let runWhenReleased: (vm: ComponentVMBase, continuation: () => void) => void;
/** Set by the `ComponentVMBase` static block: the local surface of `vm`, read without activating it (R4.2 b). */
export let localChanges: (vm: ComponentVMBase) => ComponentVMBase["propertyChanged"];

/** @internal Install the seam that `compensateAutoConstruct` calls. */
export function setRunWhenReleased(
  run: (vm: ComponentVMBase, continuation: () => void) => void,
): void {
  runWhenReleased = run;
}

/** @internal Install the seam that reads a local surface as a library wait does, activating nothing. */
export function setLocalChanges(read: (vm: ComponentVMBase) => ComponentVMBase["propertyChanged"]): void {
  localChanges = read;
}

/**
 * @internal Return a child that a failed container change auto-started to
 * `Destructed` (spec/06 §4.2, ADR-0218 rule 7). Call it after the rollback
 * took the child out of the container. Returns the failure of an immediate
 * compensation, or `undefined`.
 *
 * - A child that was not `Destructed` before the change is left alone.
 * - A `Constructed` child is destructed now.
 * - A child whose construct is still in flight is not waited for. Once its
 *   construct settles `Constructed` with no parent, its `destruct()` runs. A
 *   failure of that later call goes to `reportUnhandled` (ADR-0200 §2.3).
 */
export function compensateAutoConstruct(
  child: ComponentVMBase,
  originalStatus: ConstructionStatus,
): unknown {
  if (originalStatus !== ConstructionStatus.Destructed) return undefined;
  if (child.status === ConstructionStatus.Constructed) {
    try {
      child.destruct();
    } catch (error) {
      return error;
    }
    return undefined;
  }
  if (child.status !== ConstructionStatus.Constructing) return undefined;
  let done = false;
  let subscription: Subscription | undefined;
  const stop = (): boolean => {
    if (done) return false;
    done = true;
    subscription?.unsubscribe();
    return true;
  };
  subscription = localChanges(child).subscribe({
    next: (name) => {
      // "isConstructed" is the last per-status notification _setStatus raises.
      if (name !== "isConstructed" || child.status === ConstructionStatus.Constructing) return;
      if (!stop()) return;
      // Destruct only after the child released its in-flight guard.
      runWhenReleased(child._ownershipIdentity, () => {
        if (child.status !== ConstructionStatus.Constructed || child._parent !== null) return;
        try {
          child.destruct();
        } catch (error) {
          reportUnhandled(error);
        }
      });
    },
    // The child's notifications ended: it is Disposed.
    complete: () => { stop(); },
  });
  return undefined;
}

/** @internal Validate exclusive ownership/cycles and stage the old removal. */
export function beginParentTransfer(
  child: ComponentVMBase,
  destination: IOwningParentVM,
): ParentTransfer {
  const identity = child._ownershipIdentity;
  if (identity._ownershipInProgress) {
    throw new Error(
      `Cannot transfer '${child.name}': ownership transaction is already in progress`,
    );
  }
  identity._ownershipInProgress = true;
  let staged: ParentTransfer | null;
  try {
    refuseOwned(child);
    if (destination.containsChild(child)) {
      throw new Error(`Cannot add '${child.name}': destination already contains that identity`);
    }

    // The owner walk of the registration (spec/02 §7.1 rule 1) also refuses a cycle that
    // runs through a member owner (LIFE-027, ADR-0510).
    if (closesOwnerCycle(destination.owner, identity)) {
      throw new Error(`Cannot add '${child.name}': operation would create a parent cycle`);
    }
    staged = child._parent?.detachForTransfer(child) ?? null;
  } catch (error) {
    identity._ownershipInProgress = false;
    throw error;
  }

  const finish = (commit: boolean): void => {
    try {
      if (staged !== null) {
        if (commit) staged.commit();
        else staged.rollback();
      }
    } finally {
      identity._ownershipInProgress = false;
    }
  };
  return new ParentTransfer(() => finish(true), () => finish(false));
}
