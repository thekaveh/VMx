import {
  getCurrentInstance,
  getCurrentScope,
  onBeforeMount,
  onScopeDispose,
  shallowRef,
  toRaw,
  triggerRef,
  type ShallowRef,
} from "vue";
import type { Subscription } from "rxjs";
import type { IMessageHub } from "@thekaveh/vmx";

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
  const scope = getCurrentScope();
  if (!scope) {
    throw new TypeError("useVmProperty must be called inside setup() or an effect scope");
  }
  // A VM held in ref(), reactive() or data() arrives as a proxy. VMx reads
  // #private fields, and hub messages carry the raw object, so bind the raw one.
  const raw = toRaw(vm);
  const senders = messageSenders(raw);
  let current = raw[property];
  const value = shallowRef(current) as ShallowRef<TVm[K]>;
  let subscription: Subscription | undefined;
  const start = (): void => {
    if (!scope.active) return;
    current = raw[property];
    value.value = current;
    subscription = raw.hub.messages.subscribe({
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
  };
  // Subscribe just before the first render. A server render never runs mount
  // hooks, so server-side rendering subscribes nothing.
  const instance = getCurrentInstance();
  if (instance && !instance.isMounted) onBeforeMount(start);
  else start();
  onScopeDispose(() => subscription?.unsubscribe());
  return value;
}
