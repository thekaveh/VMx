import type { ObservableList } from "@thekaveh/vmx";

import { useCollectionSnapshot, type UseCollectionOptions } from "./internal/useCollectionSnapshot.js";

function listen<T>(list: ObservableList<T>, changed: () => void): () => void {
  // One any-change stream: it fires once per effective change (VMx ADR-0304).
  const subscription = list.collectionChanged.subscribe({ next: changed });
  return () => subscription.unsubscribe();
}

function read<T>(list: ObservableList<T>): readonly T[] {
  return list.toArray();
}

/** Return a cached immutable snapshot of a VMx ObservableList. */
export function useObservableList<T>(
  list: ObservableList<T>,
  options?: UseCollectionOptions,
): readonly T[] {
  return useCollectionSnapshot(list, listen, read, options);
}
