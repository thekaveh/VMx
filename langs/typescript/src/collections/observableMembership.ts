import type { Subscription } from "rxjs";

/**
 * The native node of a list's membership in registered reactive state (R15.1): `length`, iteration and every item
 * read record it.
 */
export const MEMBERSHIP: readonly string[] = ["length"];

/** Read-only ordered membership with payload-free structural notifications. */
export interface ObservableMembershipSource<T> {
  snapshot(): readonly T[];
  subscribeMembership(callback: () => void): Subscription;
}
