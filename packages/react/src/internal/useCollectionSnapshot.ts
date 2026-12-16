import { useCallback, useRef, useSyncExternalStore } from "react";

/** Options of `useObservableList` and `useVmCollection`. */
export interface UseCollectionOptions {
  /**
   * `"sync"` (default) re-renders after each change. `"frame"` re-renders at
   * most once per animation frame; without `requestAnimationFrame` it acts as
   * `"sync"`. Items are never lost: a render reads the current collection.
   */
  readonly schedule?: "sync" | "frame";
}

/** The snapshot of a `null` source: one shared frozen array, so renders see the same identity. */
const EMPTY: readonly never[] = Object.freeze([]);

/**
 * Snapshot a collection once per version; a burst copies once, in the next
 * render. A `null` source returns the shared empty array and subscribes to
 * nothing, so the caller keeps one unconditional hook call.
 */
export function useCollectionSnapshot<S extends object, T>(
  source: S | null,
  listen: (source: S, changed: () => void) => () => void,
  read: (source: S) => readonly T[],
  options?: UseCollectionOptions,
): readonly T[] {
  const frame = options?.schedule === "frame";
  const versionRef = useRef(0);
  const cacheRef = useRef<{
    readonly source: S;
    readonly version: number;
    readonly items: readonly T[];
  } | null>(null);

  const subscribe = useCallback(
    (notify: () => void): (() => void) => {
      if (source === null) return () => {};
      let pending: number | null = null;
      const changed = (): void => {
        versionRef.current += 1;
        if (!frame || typeof requestAnimationFrame !== "function") {
          notify();
          return;
        }
        pending ??= requestAnimationFrame(() => {
          pending = null;
          notify();
        });
      };
      const unlisten = listen(source, changed);
      // Catch up with a change made between render and subscribe.
      const cached = cacheRef.current;
      const current = read(source);
      if (
        cached === null || cached.source !== source ||
        cached.items.length !== current.length ||
        cached.items.some((item, index) => !Object.is(item, current[index]))
      ) versionRef.current += 1;
      return () => {
        if (pending !== null) cancelAnimationFrame(pending);
        unlisten();
      };
    },
    [source, listen, read, frame],
  );

  const getVersion = useCallback((): number => versionRef.current, []);
  const version = useSyncExternalStore(subscribe, getVersion, getVersion);

  if (source === null) return EMPTY;
  const cached = cacheRef.current;
  if (cached?.source === source && cached.version === version) return cached.items;
  const items = read(source);
  cacheRef.current = { source, version, items };
  return items;
}
