import { Observable } from "rxjs";
import { ConstructionStatus } from "../lifecycle/status.js";
import type { IComponentVM } from "./types.js";

/**
 * A typed value stream of one property of one view-model (spec/05 §2.4,
 * ADR-0335, CVM-014 to CVM-016). Each subscription reads the source's VM-local
 * `propertyChanged` surface, not the message hub. It emits the property's
 * current value before the subscribe call returns, then emits each value that
 * differs from the subscription's last emitted value under `equality` (default
 * `Object.is`, spec/03 §7.4).
 *
 * The stream completes when the source is disposed. A subscription made after
 * disposal emits nothing and completes at once. Unsubscribing detaches from the
 * source and registers nothing on it. A throwing getter or equality ends the
 * subscription with an error.
 */
export function observeProperty<
  TSource extends IComponentVM,
  K extends keyof TSource & string,
>(
  source: TSource,
  propertyName: K,
  options?: { equality?: (a: TSource[K], b: TSource[K]) => boolean },
): Observable<TSource[K]> {
  const equality = options?.equality ?? Object.is;
  return new Observable<TSource[K]>((subscriber) => {
    if (source.status === ConstructionStatus.Disposed) {
      subscriber.complete();
      return;
    }
    let baseline: TSource[K];
    // Attach first, so a change made while the baseline is read is not missed.
    const notifications = source.propertyChanged.subscribe({
      next: (name) => {
        if (name !== propertyName) return;
        let next: TSource[K];
        try {
          next = source[propertyName];
          if (equality(baseline, next)) return;
        } catch (error) {
          subscriber.error(error);
          return;
        }
        baseline = next;
        subscriber.next(next);
      },
      error: (error: unknown) => subscriber.error(error),
      complete: () => subscriber.complete(),
    });
    if (subscriber.closed) return;
    try {
      baseline = source[propertyName];
    } catch (error) {
      notifications.unsubscribe();
      subscriber.error(error);
      return;
    }
    subscriber.next(baseline);
    return () => notifications.unsubscribe();
  });
}
