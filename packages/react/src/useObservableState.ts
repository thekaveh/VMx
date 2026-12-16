import { useCallback, useRef } from "react";
import type { Observable } from "rxjs";

import { useVersionedSelector, type Equality } from "./internal/useVersionedSelector.js";

/**
 * Read a value from a VMx object that has no hub, such as `TreeSelection` or
 * `DiscriminatorVM`, and render again when its change stream emits and the
 * read value differs. `changed` and `read` take the source, so the hook
 * subscribes once per source. A `null` source returns `null` and subscribes
 * to nothing.
 */
export function useObservableState<TSource extends object, T>(
  source: TSource,
  changed: (source: TSource) => Observable<unknown>,
  read: (source: TSource) => T,
  equality?: Equality<T>,
): T;
export function useObservableState<TSource extends object, T>(
  source: TSource | null,
  changed: (source: TSource) => Observable<unknown>,
  read: (source: TSource) => T,
  equality?: Equality<T>,
): T | null;
export function useObservableState<TSource extends object, T>(
  source: TSource | null,
  changed: (source: TSource) => Observable<unknown>,
  read: (source: TSource) => T,
  equality?: Equality<T>,
): T | null {
  const changedRef = useRef(changed);
  changedRef.current = changed;
  const sourceSubscribe = useCallback(
    (invalidate: () => void): (() => void) => {
      if (source === null) return () => {};
      const subscription = changedRef.current(source).subscribe({ next: invalidate });
      return () => subscription.unsubscribe();
    },
    [source],
  );
  return useVersionedSelector<T | null>(
    sourceSubscribe,
    () => (source === null ? null : read(source)),
    (current, next) =>
      source === null ? Object.is(current, next) : (equality ?? Object.is)(current as T, next as T),
  );
}
