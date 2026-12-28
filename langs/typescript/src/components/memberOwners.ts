import { hierarchicalParent } from "../reactive/library.js";
import type { ComponentVMBase } from "./componentVMBase.js";

/** @internal Owner that registered each identity with `ownMember` or `member()`. */
const owners = new WeakMap<ComponentVMBase, ComponentVMBase>();

/** @internal */
export function memberOwnerOf(identity: ComponentVMBase): ComponentVMBase | null {
  return owners.get(identity) ?? null;
}

/** @internal */
export function setMemberOwner(identity: ComponentVMBase, owner: ComponentVMBase | null): void {
  if (owner === null) owners.delete(identity);
  else owners.set(identity, owner);
}

/**
 * @internal Whether registering `identity` as a member of `owner`, both ownership identities, would close an owner
 * cycle (spec 02 §7.1): `identity` is `owner`, or an owner above it at any depth. The walk goes up from a view-model to
 * the owner of its container, else to its hierarchical parent, else to the view-model that registered it.
 */
export function closesOwnerCycle(owner: ComponentVMBase, identity: ComponentVMBase): boolean {
  const visited = new Set<ComponentVMBase>();
  let cursor: ComponentVMBase | null = owner;
  while (cursor !== null && !visited.has(cursor)) {
    if (cursor === identity) return true;
    visited.add(cursor);
    const above: ComponentVMBase | null = cursor._parent?.owner ?? hierarchicalParent(cursor) ?? memberOwnerOf(cursor);
    cursor = above === null ? null : above._ownershipIdentity;
  }
  return false;
}

/** @internal Throw when `child` is a member of another view-model: no container takes it (R11.3, ADR-0236 §2.1). */
export function refuseOwned(child: ComponentVMBase): void {
  if (memberOwnerOf(child._ownershipIdentity) !== null) {
    throw new Error(`Cannot add '${child.name}': it is a member of another view-model`);
  }
}
