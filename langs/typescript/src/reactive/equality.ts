/**
 * Equalities of the registered reactive state layer. `Object.is` is the default of every node (R3.1, R3.2).
 *
 * A node's equality is user code. The graph calls it through `compareValues` (graph.ts), which gives it a defined
 * context (R6.10).
 */

/** Equality of two values of one node. */
export type Equality<T> = (a: T, b: T) => boolean;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null) return false;
  const proto: unknown = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

/**
 * `Object.is`; or two arrays of equal length whose items are `Object.is`-equal; or two plain objects (prototype
 * `Object.prototype` or `null`) with the same own enumerable keys whose values are `Object.is`-equal.
 */
export function shallowEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return false;
    for (let i = 0; i < a.length; i += 1) {
      if (!Object.is(a[i], b[i])) return false;
    }
    return true;
  }
  if (isPlainObject(a) && isPlainObject(b)) {
    const keysA = Object.keys(a);
    const keysB = Object.keys(b);
    if (keysA.length !== keysB.length) return false;
    for (const key of keysA) {
      if (!Object.prototype.hasOwnProperty.call(b, key)) return false;
      if (!Object.is(a[key], b[key])) return false;
    }
    return true;
  }
  return false;
}

/**
 * The equality of two errors of one node (R16.2): the same value, or two `Error` objects with the same prototype,
 * `name` and `message`. A computed that fails with the same error on every evaluation keeps one error state; a
 * computed whose error changes (another message, another class) has changed.
 */
export function errorsEqual(a: unknown, b: unknown): boolean {
  if (Object.is(a, b)) return true;
  if (!(a instanceof Error) || !(b instanceof Error)) return false;
  return Object.getPrototypeOf(a) === Object.getPrototypeOf(b) && a.name === b.name && a.message === b.message;
}
