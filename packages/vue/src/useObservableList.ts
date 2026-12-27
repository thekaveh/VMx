import { shallowRef, toRaw, type ShallowRef } from "vue";
import type { ObservableList } from "@thekaveh/vmx";

import { bindToHostLifetime } from "./internal/hostLifetime.js";

/**
 * Follow a VMx `ObservableList` as a frozen array snapshot for the lifetime of
 * the calling component or effect scope. Each add, remove, replace or reset
 * gives a new snapshot; items keep their identity and order.
 */
export function useObservableList<T>(list: ObservableList<T>): Readonly<ShallowRef<readonly T[]>> {
  const raw = toRaw(list);
  const snapshot = (): readonly T[] => Object.freeze(raw.toArray());
  const items = shallowRef<readonly T[]>(snapshot());
  const refresh = (): void => {
    items.value = snapshot();
  };
  bindToHostLifetime("useObservableList", () => {
    refresh();
    // The published core 3.30.0 has these four streams and no collectionChanged (ADR-0428).
    const subscriptions = [
      raw.itemAdded.subscribe({ next: refresh }),
      raw.itemRemoved.subscribe({ next: refresh }),
      raw.itemReplaced.subscribe({ next: refresh }),
      raw.reset.subscribe({ next: refresh }),
    ];
    return () => subscriptions.forEach((subscription) => subscription.unsubscribe());
  });
  return items;
}
