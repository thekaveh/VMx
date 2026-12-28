/**
 * The internal switch of native tracking (proposal §7.1, phases 3a and 3b; internal until #2168 turns it on).
 *
 * While the switch is off, `nativeTracking` is null and the library classes run exactly as before: each instrumented
 * getter, operation and send reads the slot once. `setNativeTrackingForTests(true)` in `native.ts` installs the
 * implementation. The classes reach native tracking only through this slot, which imports
 * nothing at run time, so a bundle with the switch off carries no graph code for it.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import type { OperationKind } from "./graph.js";

/** What the helper, the local-only raise and the disposal of a view-model call (`native.ts`). */
export interface Announcements {
  /**
   * The helper or the local-only raise of `vm` (R9.8, R15.2, R16.7). Any call except the graph's own announcement
   * flushes `vm`'s queued announcements and delivers as a publication that commits the native node of `name`, unless
   * the library operation that runs it committed that node already. A call bumps the announcement node of `name`,
   * when one exists, before it delivers (R15.3). A call that a decorator forwarded bumps the decorator's node, and
   * unless it is the graph's own announcement it also commits the native node of `name`.
   */
  notify(vm: ComponentVMBase, name: string, deliver: () => void): void;
  /**
   * The graph's own announcement of `name`, registered on `vm`, through the helper of `vm` (R8.3): `send` is no direct
   * send (R9.8).
   */
  announce(vm: ComponentVMBase, name: string, send: () => void): void;
  /** R15.3: `send` passes `name`, which `decorator` sends, to the helper or the local-only raise of its identity. */
  forward(decorator: ComponentVMBase, name: string, send: () => void): void;
  /** R15.3: `vm`, a view-model or a forwarding decorator, registered `names`. */
  registered(vm: ComponentVMBase, names: readonly string[]): void;
  /**
   * R15.1, R15.3: `source` is disposed. Commits its nodes `names`, whose values the disposal changed, then drops its
   * nodes: they are never committed again, and a later read records nothing.
   */
  release(source: object, names?: readonly string[]): void;
}

/** What the library classes call while native tracking is on (`native.ts`). */
export interface NativeTracking extends Announcements {
  /** R15.1: records a read of the native node `name` of `source` in the running frame. */
  track(source: object, name: string): void;
  /** R5.7, R16.7: throws `ReactiveWriteError` inside an evaluation frame, before the operation changes anything. */
  refuse(operation: string): void;
  /**
   * R5.7, R15.2: runs `fn` as a library operation of `kind`. With an `operation` name, it is refused inside an
   * evaluation frame first.
   */
  run<T>(operation: string | null, kind: OperationKind, fn: () => T): T;
  /** R15.2: commits the native nodes `names` of `source` where the library stores their new values, before it delivers. */
  commit(source: object, names: readonly string[]): void;
  /**
   * R15.2: commits as `commit` does, for names that the library then sends through the helper or the local raise in
   * the same operation: those calls commit nothing more.
   */
  commitSent(vm: ComponentVMBase, names: readonly string[]): void;
  /**
   * A library send of `vm` outside the helper (R9.8, R15.2): the commit of `names`, whose state is assigned already,
   * the flush, and the delivery, which holds the drain.
   */
  publish(vm: ComponentVMBase, deliver: () => void, names?: readonly string[]): void;
  /**
   * R9.8: delivers the queued announcements of `sender` before it sends outside the graph. A sender that is no
   * view-model queues none, so the call costs one lookup.
   */
  flush(sender: object): void;
  /**
   * The status transition of `vm` after its flush (R9.5, R15.2): as one publication, the commit of `status`, and of
   * `isConstructed` when `constructedChanges`, then `apply`, which assigns and publishes the status. No user code runs
   * between the commit and the assignment.
   */
  status(vm: ComponentVMBase, constructedChanges: boolean, apply: () => void): void;
  /** R5.7, R5.8: runs a delivery, or user code that a library operation calls, untracked. */
  untracked<T>(fn: () => T): T;
}

/** The installed implementation while the switch is on; null while it is off (the default). */
export let nativeTracking: NativeTracking | null = null;

/**
 * What the helper, the local-only raise and the disposal of a view-model call: native tracking while the switch is on.
 * Announcement nodes need no switch, so the first one that `read()` makes while it is off installs their part (R15.3).
 */
export let announcements: Announcements | null = null;

/** Installs or removes the implementation; `setNativeTrackingForTests` in `native.ts` calls it. */
export function setNativeTracking(value: NativeTracking | null): void {
  nativeTracking = value;
  announcements = value;
}

/** Installs what announcement nodes need while the switch is off (R15.3). */
export function setAnnouncements(value: Announcements): void {
  announcements = value;
}

/**
 * Runs `body` as a library operation of `kind` (R5.7, R15.2): untracked, and with an `operation` name refused inside an
 * evaluation frame first. With the switch off it only calls `body`.
 */
export function runLibrary<T>(operation: string | null, kind: OperationKind, body: () => T): T {
  return nativeTracking === null ? body() : nativeTracking.run(operation, kind, body);
}

/** `runLibrary` for a static `body` that takes its receiver, `source`; the kind is a publication by default. */
export function operate<S extends object, R>(
  operation: string | null,
  source: S,
  body: (source: S) => R,
  arg?: undefined,
  kind?: OperationKind,
): R;
export function operate<S extends object, A, R>(
  operation: string | null,
  source: S,
  body: (source: S, arg: A) => R,
  arg: A,
  kind?: OperationKind,
): R;
export function operate<S extends object, R>(
  operation: string | null,
  source: S,
  body: (source: S, arg?: unknown) => R,
  arg?: unknown,
  kind: OperationKind = "publication",
): R {
  const native = nativeTracking;
  return native === null ? body(source, arg) : native.run(operation, kind, () => body(source, arg));
}

/** Copies the items that a library operation received, untracked (R5.7). */
export function copyItems<T>(items: Iterable<T>): T[] {
  const native = nativeTracking;
  return native === null ? [...items] : native.untracked(() => [...items]);
}
