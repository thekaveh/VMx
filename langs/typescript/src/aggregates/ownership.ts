import { ComponentVMBase } from "../components/componentVMBase.js";
import { disposeBestEffort } from "../components/disposal.js";
import { memberOwnerOf } from "../components/memberOwners.js";
import { disposeUnownedCandidates } from "../components/unownedCandidates.js";
import { withSelectionScope } from "../components/selectionInputScope.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import type { IOwningParentVM } from "../components/componentVMBase.js";
import type { ParentTransfer } from "../components/parentTransfer.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IDispatcher } from "../services/dispatcher.js";
import { activateAttached } from "../reactive/activation.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";

/** Constructor options that every aggregate signature shares (#1593). */
export interface AggregateVMInit {
  name: string;
  /** Defaults to `""`. */
  hint?: string;
  hub: IMessageHub;
  dispatcher: IDispatcher;
}

/** @internal Fixed-slot parent adaptor used by aggregate implementations. */
export class AggregateParent implements IOwningParentVM {
  readonly supportsChildSelection = false;
  readonly currentChild = null;

  constructor(
    readonly owner: ComponentVMBase,
    private readonly slots: () => readonly ComponentVMBase[],
  ) {}

  get ownerParent(): IOwningParentVM | null { return this.owner._parent; }
  selectChild(_vm: ComponentVMBase): void { /* fixed aggregate has no selection */ }
  deselectChild(_vm: ComponentVMBase): void { /* fixed aggregate has no selection */ }
  childDisposed(_vm: ComponentVMBase): void { /* fixed aggregate has no selection */ }
  containsChild(vm: ComponentVMBase): boolean {
    const identity = vm._ownershipIdentity;
    return this.slots().some((child) => child._ownershipIdentity === identity);
  }
  detachForTransfer(vm: ComponentVMBase): ParentTransfer {
    throw new Error(`Cannot transfer '${vm.name}' out of a fixed aggregate slot`);
  }
}

/**
 * @internal Runs one slot factory. When it throws, the candidates that earlier
 * factories of the same population built are disposed, then the failure
 * propagates (#1324).
 */
export function buildAggregateCandidate<T extends ComponentVMBase>(
  parent: AggregateParent,
  built: ComponentVMBase[],
  factory: () => T,
): T {
  let candidate: T;
  try {
    candidate = factory();
  } catch (error) {
    disposeUnownedCandidates(parent, built);
    throw error;
  }
  built.push(candidate);
  return candidate;
}

/** @internal Validate all factories before overwriting any fixed slot. */
export function validateAggregateSlots(
  parent: AggregateParent,
  children: readonly ComponentVMBase[],
): void {
  const seen = new Set<ComponentVMBase>();
  for (const child of children) {
    const identity = child._ownershipIdentity;
    if (seen.has(identity)) {
      throw new Error("Aggregate factories returned duplicate canonical identity");
    }
    seen.add(identity);
    if (child._parent !== null || memberOwnerOf(identity) !== null) {
      throw new Error(`Cannot populate aggregate with '${child.name}': already owned`);
    }
    let cursor: IOwningParentVM | null = parent;
    while (cursor !== null) {
      if (cursor.owner._ownershipIdentity === identity) {
        throw new Error("Aggregate ownership would create a parent cycle");
      }
      cursor = cursor.ownerParent;
    }
  }
}

/** @internal Replace parent links only after every factory validates. */
export function commitAggregateSlots(
  parent: AggregateParent,
  previous: readonly (ComponentVMBase | null)[],
  next: readonly ComponentVMBase[],
): void {
  for (const child of previous) {
    if (child?._parent === parent) child._parent = null;
  }
  for (const child of next) child._parent = parent;
}

/**
 * @internal Reserve replacement identities across validation, cleanup, and
 * commit, then publish the slots with `notify`. A replacement that commits the
 * slots and then fails publishes them before it throws. Returns false when the
 * slots were not replaced.
 */
export function replaceAggregateSlots(
  parent: AggregateParent,
  previous: readonly (ComponentVMBase | null)[],
  next: readonly ComponentVMBase[],
  assign: () => void,
  notify: () => void,
): boolean {
  const native = nativeTracking;
  if (native === null) return replaceAndNotify(parent, previous, next, assign, notify);
  // R15.2: one write. The slot nodes commit where the slots are stored, before the first send.
  const names = next.map((_, index) => `component${String(index + 1)}`);
  return native.run(null, "mutation", () =>
    replaceAndNotify(parent, previous, next, () => {
      assign();
      native.commitSent(parent.owner, names);
    }, notify),
  );
}

function replaceAndNotify(
  parent: AggregateParent,
  previous: readonly (ComponentVMBase | null)[],
  next: readonly ComponentVMBase[],
  assign: () => void,
  notify: () => void,
): boolean {
  // The slot replacement is a selection-input scope (ADR-0242): a queued Select
  // and Deselect notification runs after the replacement finishes.
  if (!withSelectionScope(() => replaceAggregateSlotsInScope(parent, previous, next, assign, notify))) {
    return false;
  }
  notify();
  return true;
}

function replaceAggregateSlotsInScope(
  parent: AggregateParent,
  previous: readonly (ComponentVMBase | null)[],
  next: readonly ComponentVMBase[],
  assign: () => void,
  notifyCommittedError: () => void,
): boolean {
  const identities = [...new Set(next.map((child) => child._ownershipIdentity))];
  if (identities.some((identity) => identity._ownershipInProgress)) {
    // The preflight refused the population: the old slots stay, and the
    // candidates nobody else owns are disposed (#1324).
    disposeUnownedCandidates(parent, next);
    throw new Error("Aggregate ownership transaction is already in progress");
  }
  for (const identity of identities) identity._ownershipInProgress = true;
  try {
    try {
      validateAggregateSlots(parent, next);
    } catch (error) {
      for (const identity of identities) identity._ownershipInProgress = false;
      disposeUnownedCandidates(parent, next);
      throw error;
    }
    let failed = false;
    let firstError: unknown;
    try {
      disposeBestEffort(previous.map((child) => () => child?.dispose()));
    } catch (error) {
      failed = true;
      firstError = error;
    }
    if (parent.owner.status === ConstructionStatus.Disposed) {
      try {
        disposeBestEffort(next.map((child) => () => child.dispose()));
      } catch (error) {
        if (!failed) {
          failed = true;
          firstError = error;
        }
      }
      if (failed) throw firstError;
      return false;
    }
    assign();
    commitAggregateSlots(parent, previous, next);
    // Trigger (c) of registered reactive state: the committed slots of an activated aggregate are activated before
    // its change sends, also when a previous slot failed to dispose (R4.2).
    activateAttached(parent.owner, next);
    if (failed) {
      notifyCommittedError();
      throw firstError;
    }
    return true;
  } finally {
    for (const identity of identities) identity._ownershipInProgress = false;
  }
}
