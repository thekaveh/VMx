import { shallowRef, toRaw, triggerRef, type ShallowRef } from "vue";

import { bindToHostLifetime } from "./internal/hostLifetime.js";
import { messageSenders } from "./internal/messageSenders.js";
import type { HubBackedValue } from "./useVmProperty.js";

/** Decides whether two selected values are the same. The default is `Object.is`. */
export type Equality<T> = (previous: T, next: T) => boolean;

/**
 * Follow a whole VM, or a value selected from it, for the lifetime of the
 * calling component or effect scope. The whole-VM form triggers on every hub
 * message the VM sends. The selector form re-runs the selector on those
 * messages and updates only when `equality` reports a change. `vm` is a fixed
 * input: give the component a `:key` to rebind it. The binding never
 * constructs or disposes the VM.
 */
export function useVm<TVm extends object & HubBackedValue>(vm: TVm): Readonly<ShallowRef<TVm>>;
export function useVm<TVm extends object & HubBackedValue, TSelected>(
  vm: TVm,
  selector: (vm: TVm) => TSelected,
  equality?: Equality<TSelected>,
): Readonly<ShallowRef<TSelected>>;
export function useVm<TVm extends object & HubBackedValue, TSelected>(
  vm: TVm,
  selector?: (vm: TVm) => TSelected,
  equality: Equality<TSelected> = Object.is,
): Readonly<ShallowRef<TVm | TSelected>> {
  const raw = toRaw(vm);
  const senders = messageSenders(raw);
  const read = (): TVm | TSelected => (selector ? selector(raw) : raw);
  let current = read();
  const value = shallowRef(current) as ShallowRef<TVm | TSelected>;
  const update = (): void => {
    const next = read();
    if (selector && equality(current as TSelected, next as TSelected)) return;
    if (Object.is(next, current)) {
      // A whole VM keeps its reference, as a value changed in place does, so
      // trigger explicitly.
      triggerRef(value);
    } else {
      current = next;
      value.value = next;
    }
  };
  bindToHostLifetime("useVm", () => {
    // Setup code can read a computed value and then change the VM before this
    // subscription exists, so catch up here, in the whole-VM form too.
    update();
    const subscription = raw.hub.messages.subscribe({
      next: (message) => {
        if (senders.has(message.sender)) update();
      },
    });
    return () => subscription.unsubscribe();
  });
  return value;
}
