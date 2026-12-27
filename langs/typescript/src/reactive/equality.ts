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
      if (!Object.hasOwn(b, key)) return false;
      if (!Object.is(a[key], b[key])) return false;
    }
    return true;
  }
  return false;
}

/** The depth from which `structurallyEqual` compares no further. */
const DEPTH_LIMIT = 32;

/**
 * The structural equality of the development checks (R19.1, R19.8). Two objects must have the same prototype. Arrays
 * compare item by item, maps by keys (identity) and values, sets by members (identity), dates by time, regular
 * expressions by source and flags, and other objects by their own enumerable fields. Functions compare by their source
 * text, so a new closure over tracked state equals the one that it replaces. A pair that is being compared already counts
 * as equal, so a graph with back references ends. A pair at depth 32 gives `atLimit`.
 */
export function structurallyEqual(a: unknown, b: unknown, { atLimit }: { readonly atLimit: boolean }): boolean {
  const comparing = new Map<object, Set<object>>();
  const compare = (x: unknown, y: unknown, depth: number): boolean => {
    if (Object.is(x, y)) return true;
    if (typeof x === "function" && typeof y === "function") return sourceOf(x) === sourceOf(y);
    if (typeof x !== "object" || typeof y !== "object" || x === null || y === null) return false;
    if (Object.getPrototypeOf(x) !== Object.getPrototypeOf(y)) return false;
    if (depth >= DEPTH_LIMIT) return atLimit;
    const partners = comparing.get(x) ?? new Set<object>();
    if (partners.has(y)) return true;
    comparing.set(x, partners.add(y));
    if (Array.isArray(x)) {
      const other = y as readonly unknown[];
      return x.length === other.length && x.every((item, index) => compare(item, other[index], depth + 1));
    }
    if (x instanceof Date) return Object.is(x.getTime(), (y as Date).getTime());
    if (x instanceof RegExp) return x.toString() === (y as RegExp).toString();
    if (x instanceof Map) {
      const other = y as ReadonlyMap<unknown, unknown>;
      return x.size === other.size &&
        [...x].every(([key, value]) => other.has(key) && compare(value, other.get(key), depth + 1));
    }
    if (x instanceof Set) {
      const other = y as ReadonlySet<unknown>;
      return x.size === other.size && [...x].every((member) => other.has(member));
    }
    const keys = Object.keys(x);
    return keys.length === Object.keys(y).length && keys.every((key) =>
      Object.hasOwn(y, key) &&
        compare((x as Record<string, unknown>)[key], (y as Record<string, unknown>)[key], depth + 1));
  };
  return compare(a, b, 0);
}

function sourceOf(fn: object): string {
  return Function.prototype.toString.call(fn);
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
