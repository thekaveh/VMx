import type { ComponentVMBase, IOwningParentVM } from "./componentVMBase.js";
import { disposeBestEffort } from "./disposal.js";
import { memberOwnerOf } from "./memberOwners.js";
import { ConstructionStatus } from "../lifecycle/status.js";

/**
 * @internal Disposes the candidates that a failed population built and nobody
 * owns (#1324). A population fails when a later factory or projector throws,
 * or when its preflight refuses it before the commit.
 *
 * A candidate that has a parent, that another view-model registered as its
 * member (ADR-0407), that another ownership transaction holds, or that is an
 * owner on the ancestor chain of `parent`, belongs to someone else and is
 * skipped. Each canonical identity is disposed once. The disposal is
 * best-effort: the population's own failure is the one that propagates.
 *
 * The checks and the disposal run in one synchronous step. Another
 * population can take a candidate only before the checks, and then the
 * checks skip it.
 */
export function disposeUnownedCandidates(
  parent: IOwningParentVM,
  candidates: readonly (ComponentVMBase | null | undefined)[],
): void {
  const seen = new Set<ComponentVMBase>();
  for (const candidate of candidates) {
    if (candidate === null || candidate === undefined) continue;
    const identity = candidate._ownershipIdentity;
    if (seen.has(identity)) continue;
    seen.add(identity);
    if (hasOwner(candidate)) continue;
    if (ownsOnChain(parent, identity)) continue;
    try {
      candidate.dispose();
    } catch {
      // Best-effort: the population's own failure propagates.
    }
  }
}

/**
 * @internal Whether `vm` has a parent or a member owner, or an ownership
 * transaction holds it.
 */
export function hasOwner(vm: ComponentVMBase): boolean {
  const identity = vm._ownershipIdentity;
  return (
    vm._parent !== null || identity._ownershipInProgress || memberOwnerOf(identity) !== null
  );
}

/**
 * @internal Ends the life of a child that a library operation removed from its container:
 * destructs it when it is Constructed, and then disposes it. A child that has an owner again
 * is skipped (spec/06 §4.5 rule 9 and §10 rule 4). Both steps run; the first failure is
 * rethrown.
 */
export function retire(child: ComponentVMBase): void {
  if (hasOwner(child)) return;
  disposeBestEffort([
    () => {
      if (child.status === ConstructionStatus.Constructed) child.destruct();
    },
    () => {
      child.dispose();
    },
  ]);
}

function ownsOnChain(parent: IOwningParentVM, identity: ComponentVMBase): boolean {
  for (let cursor: IOwningParentVM | null = parent; cursor !== null; cursor = cursor.ownerParent) {
    if (cursor.owner._ownershipIdentity === identity) return true;
  }
  return false;
}
