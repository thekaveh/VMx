/**
 * The internal switch of native tracking (proposal §7.1, phase 3a; internal until #2168 turns it on).
 *
 * While the switch is off, `nativeTracking` is null and the view-model classes run exactly as before: each instrumented
 * getter, operation and send reads the slot once and allocates nothing. `setNativeTrackingForTests(true)` in
 * `native.ts` installs the implementation. The classes reach native tracking only through this slot, which imports
 * nothing at run time, so a bundle with the switch off carries no graph code for it.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import type { OperationKind } from "./graph.js";

/** What the view-model classes call while native tracking is on (`native.ts`). */
export interface NativeTracking {
  /** R15.1: records a read of the native node `name` of `vm` in the running frame. */
  track(vm: ComponentVMBase, name: string): void;
  /** R5.7, R16.7: throws `ReactiveWriteError` inside an evaluation frame, before the operation changes anything. */
  refuse(operation: string): void;
  /**
   * R5.7, R15.2: runs `fn` as a library operation of `kind`. With an `operation` name, it is refused inside an
   * evaluation frame first.
   */
  run<T>(operation: string | null, kind: OperationKind, fn: () => T): T;
  /** R15.2: commits the native nodes `names` of `vm` where the library stores their new values, before it delivers. */
  commit(vm: ComponentVMBase, names: readonly string[]): void;
  /**
   * R15.2: commits as `commit` does, for names that the library then sends through the helper or the local raise in
   * the same operation: those calls commit nothing more.
   */
  commitSent(vm: ComponentVMBase, names: readonly string[]): void;
  /**
   * The helper or the local-only raise of `vm` (R9.8, R15.2, R16.7): the graph's own announcement only delivers.
   * Any other call flushes `vm`'s queued announcements and delivers as a publication that commits the native node
   * of `name`, unless the library operation that runs it committed that node already.
   */
  notify(vm: ComponentVMBase, name: string, deliver: () => void): void;
  /**
   * A library send of `vm` outside the helper (R9.8, R15.2): the commit of `names`, whose state is assigned already,
   * the flush, and the delivery, which holds the drain.
   */
  publish(vm: ComponentVMBase, deliver: () => void, names?: readonly string[]): void;
  /** R9.8: delivers the queued announcements of `vm` before it sends outside the graph. */
  flush(vm: ComponentVMBase): void;
  /**
   * The status transition of `vm` after its flush (R9.5, R15.2): as one publication, the commit of `status`, and of
   * `isConstructed` when `constructedChanges`, then `apply`, which assigns and publishes the status. No user code runs
   * between the commit and the assignment.
   */
  status(vm: ComponentVMBase, constructedChanges: boolean, apply: () => void): void;
  /** The graph's own announcement of `name` through the helper of `vm` (R8.3): `send` is no direct send (R9.8). */
  announce(vm: ComponentVMBase, name: string, send: () => void): void;
  /** R5.8: runs a delivery untracked. */
  untracked(fn: () => void): void;
}

/** The installed implementation while the switch is on; null while it is off (the default). */
export let nativeTracking: NativeTracking | null = null;

/** Installs or removes the implementation; `setNativeTrackingForTests` in `native.ts` calls it. */
export function setNativeTracking(value: NativeTracking | null): void {
  nativeTracking = value;
}
