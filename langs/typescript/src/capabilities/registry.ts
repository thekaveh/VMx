// Capability registry. Spec/14-capabilities.md, ADR-0010.
//
// TypeScript interfaces are structural, so a runtime answer to
// "does this object satisfy ISelectable?" requires an explicit marker, not
// structural matching (otherwise a bare ComponentVM with a `select()` method
// would falsely report true — violating spec rule 2 and CAP-020).
//
// Implementers opt in by calling `declareCapabilities(this, "ISelectable", ...)`
// from their constructor. The `hasCapability` helper consults the marker.

import type { IApprovable, ICancelable, IClosable } from "./dialog.js";
import type {
  IDeletable,
  INewCreatable,
  ISavable,
  IUpdatable,
} from "./crud.js";
import type { ICurrentDeletable, ICurrentUpdatable } from "./currentCrud.js";
import type {
  ICollapsible,
  IExpandable,
  IExpansionTogglable,
} from "./expansion.js";
import type { IFilterable } from "./filter.js";
import type {
  IConstructable,
  IDestructable,
  IReconstructable,
} from "./lifecycleCapabilities.js";
import type { IManagable } from "./management.js";
import type { IPageable } from "./pageable.js";
import type { ISearchable } from "./search.js";
import type {
  IDeselectable,
  ISelectable,
  ISelectionTogglable,
} from "./selection.js";

export const CAPABILITIES = Symbol("vmx.capabilities");

export type CapabilityName =
  | "ISelectable"
  | "IDeselectable"
  | "ISelectionTogglable"
  | "IExpandable"
  | "ICollapsible"
  | "IExpansionTogglable"
  | "IConstructable"
  | "IDestructable"
  | "IReconstructable"
  | "IClosable"
  | "IApprovable"
  | "ICancelable"
  | "ISearchable"
  | "INewCreatable"
  | "IDeletable"
  | "IUpdatable"
  | "ISavable"
  | "ICurrentDeletable"
  | "ICurrentUpdatable"
  | "IManagable"
  | "IFilterable"
  | "IPageable";

/**
 * Maps each capability name to its interface. A generic interface maps to its
 * `<unknown>` form: a caller can read and call its members, but cannot assign
 * a typed function to `IFilterable<unknown>.filter`, because `filter` is a
 * function-typed property and `strict` checks its parameter contravariantly.
 */
export interface CapabilityMap {
  ISelectable: ISelectable;
  IDeselectable: IDeselectable;
  ISelectionTogglable: ISelectionTogglable;
  IExpandable: IExpandable;
  ICollapsible: ICollapsible;
  IExpansionTogglable: IExpansionTogglable;
  IConstructable: IConstructable;
  IDestructable: IDestructable;
  IReconstructable: IReconstructable;
  IClosable: IClosable;
  IApprovable: IApprovable;
  ICancelable: ICancelable;
  ISearchable: ISearchable;
  INewCreatable: INewCreatable;
  IDeletable: IDeletable<unknown>;
  IUpdatable: IUpdatable<unknown>;
  ISavable: ISavable<unknown>;
  ICurrentDeletable: ICurrentDeletable;
  ICurrentUpdatable: ICurrentUpdatable;
  IManagable: IManagable<unknown>;
  IFilterable: IFilterable<unknown>;
  IPageable: IPageable;
}

interface CapabilityHolder {
  [CAPABILITIES]?: Set<CapabilityName>;
}

export function declareCapabilities(
  obj: object,
  ...caps: CapabilityName[]
): void {
  const holder = obj as CapabilityHolder;
  let set = holder[CAPABILITIES];
  if (!set) {
    set = new Set<CapabilityName>();
    Object.defineProperty(obj, CAPABILITIES, {
      value: set,
      writable: false,
      enumerable: false,
      configurable: false,
    });
  }
  for (const cap of caps) set.add(cap);
}

export function hasCapability(
  obj: unknown,
  cap: CapabilityName,
): boolean {
  if (typeof obj !== "object" || obj === null) return false;
  const holder = obj as CapabilityHolder;
  const set = holder[CAPABILITIES];
  return set !== undefined && set.has(cap);
}

/**
 * Returns `obj` typed as the interface of `cap` when `obj` declared `cap`
 * with `declareCapabilities`, and `undefined` otherwise. Like `hasCapability`,
 * the marker decides, not the shape.
 */
export function asCapability<K extends CapabilityName>(
  obj: unknown,
  cap: K,
): CapabilityMap[K] | undefined {
  return hasCapability(obj, cap) ? (obj as CapabilityMap[K]) : undefined;
}
