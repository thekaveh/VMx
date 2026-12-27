import { shallowRef, toRaw, triggerRef, type ShallowRef } from "vue";
import type { IMessageHub } from "@thekaveh/vmx";

import { bindToHostLifetime } from "./internal/hostLifetime.js";
import { messageSenders } from "./internal/messageSenders.js";

/** A VMx view-model: any object that exposes the hub it publishes on. */
export interface HubBackedValue {
  readonly hub: IMessageHub;
}

/**
 * Bind one VM property for the lifetime of the calling component or effect
 * scope. `vm` is a fixed input: give the component a `:key` to rebind it to
 * another VM. The binding never constructs or disposes the VM.
 */
export function useVmProperty<TVm extends object & HubBackedValue, K extends keyof TVm & string>(
  vm: TVm,
  property: K,
): Readonly<ShallowRef<TVm[K]>> {
  // A VM held in ref(), reactive() or data() arrives as a proxy. VMx reads
  // #private fields, and hub messages carry the raw object, so bind the raw one.
  const raw = toRaw(vm);
  const senders = messageSenders(raw);
  let current = raw[property];
  const value = shallowRef(current) as ShallowRef<TVm[K]>;
  bindToHostLifetime("useVmProperty", () => {
    current = raw[property];
    value.value = current;
    const subscription = raw.hub.messages.subscribe({
      next: (message) => {
        // Compare the sender and the name, not the message class, so a
        // second installed copy of @thekaveh/vmx still matches.
        if (!senders.has(message.sender)) return;
        if ((message as { readonly propertyName?: unknown }).propertyName !== property) return;
        const next = raw[property];
        if (Object.is(next, current)) {
          // A republished model keeps its reference, so trigger explicitly.
          triggerRef(value);
        } else {
          current = next;
          value.value = next;
        }
      },
    });
    return () => subscription.unsubscribe();
  });
  return value;
}
