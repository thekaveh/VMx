import type { ObservableList } from "@thekaveh/vmx";

import { useCollectionSnapshot, type UseCollectionOptions } from "./internal/useCollectionSnapshot.js";

/**
 * The list members the hook reads. `ObservableList<T>` and the read-only key
 * views of `ObservableDictionary` (`ReadOnlyObservableList<T>`) both match.
 */
export type ListSource<T> = Pick<ObservableList<T>, "collectionChanged" | "toArray">;

function listen<T>(list: ListSource<T>, changed: () => void): () => void {
  // One any-change stream: it fires once per effective change (VMx ADR-0304).
  const subscription = list.collectionChanged.subscribe({ next: changed });
  return () => subscription.unsubscribe();
}

function read<T>(list: ListSource<T>): readonly T[] {
  return list.toArray();
}

/**
 * Return a cached immutable snapshot of a VMx list. A `null` list returns one
 * shared frozen empty array and subscribes to nothing.
 */
export function useObservableList<T>(
  list: ListSource<T> | null,
  options?: UseCollectionOptions,
): readonly T[] {
  return useCollectionSnapshot(list, listen, read, options);
}
