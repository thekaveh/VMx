import type { ComponentVMBase } from "./componentVMBase.js";

/** @internal Owner that registered each identity with `ownMember`. */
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
