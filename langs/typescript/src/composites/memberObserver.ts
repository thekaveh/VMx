/**
 * The seam through which a library composite learns where its members and `current` change
 * (internal; it adds no class member and no static block, see `reactive/library.ts`).
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";

/**
 * Each call runs in the step that commits the change, before anything publishes it. It must not
 * call back into the composite.
 */
export interface MemberObserver<VM extends ComponentVMBase> {
  /** An add, insert, replacement or population admitted `child`. */
  admitted(child: VM): void;
  /** `child` left the composite for good. The rollback of a failed change is no leave. */
  left(child: VM): void;
  /** `current` is now `value`. */
  currentCommitted(value: VM | null): void;
}

const OBSERVER = Symbol("vmx.memberObserver");

/** Installs the one observer of `composite`. */
export function observeMembers<VM extends ComponentVMBase>(
  composite: ComponentVMBase,
  observer: MemberObserver<VM>,
): void {
  Object.defineProperty(composite, OBSERVER, { value: observer });
}

/** The observer of `composite`, if a library subclass installed one. */
export function memberObserver<VM extends ComponentVMBase>(
  composite: ComponentVMBase,
): MemberObserver<VM> | undefined {
  return (composite as { readonly [OBSERVER]?: MemberObserver<VM> })[OBSERVER];
}
