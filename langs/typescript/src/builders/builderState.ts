/**
 * Shared mechanics for the immutable fluent builders (spec/10-builders.md §1:
 * every setter returns a new builder, and the builder it was called on does
 * not change).
 *
 * A builder keeps one state object in a `#state` field. Each setter returns a
 * new builder whose state is `patchState(this.#state, patch)`. Internal to the
 * package; not exported from `index.ts`.
 */

/**
 * Marks a required builder field that has not been set. Used as a default
 * value, so `build()` can tell "not set" from a value that was set to `null`.
 */
export const NOT_SET = Symbol("not-set");

/** Returns a new state object with `patch` applied. Neither argument changes. */
export function patchState<S extends object>(
  state: Readonly<S>,
  patch: Partial<S>,
): Readonly<S> {
  return { ...state, ...patch };
}
