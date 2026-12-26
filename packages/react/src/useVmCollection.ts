import type { ComponentVMBase, IVmCollection } from "@thekaveh/vmx";

import { useCollectionSnapshot, type UseCollectionOptions } from "./internal/useCollectionSnapshot.js";

function listen<TVm extends ComponentVMBase>(
  collection: IVmCollection<TVm>,
  changed: () => void,
): () => void {
  const subscription = collection.collectionChanged.subscribe({ next: changed });
  return () => subscription.unsubscribe();
}

function read<TVm extends ComponentVMBase>(collection: IVmCollection<TVm>): readonly TVm[] {
  return Array.from(collection);
}

/**
 * Return a cached immutable snapshot of any common VMx child collection. A
 * `null` collection returns an empty array and subscribes to nothing.
 */
export function useVmCollection<TVm extends ComponentVMBase>(
  collection: IVmCollection<TVm> | null,
  options?: UseCollectionOptions,
): readonly TVm[] {
  return useCollectionSnapshot(collection, listen, read, options);
}
