/**
 * The slot of the lifecycle sequences of registered reactive state (internal until #669): what the construct, destruct
 * and dispose of a view-model, its activation and the tree walks do for its registered members (R11, R13).
 *
 * The slot is null until the first `member()` call, so a program that registers no member runs none of it, and a bundle
 * without the helpers carries none of it. The library classes reach the sequences only through this module, which
 * imports nothing at run time.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";

/** The outcome of a lifecycle hook whose completion was deferred to child settles. */
export interface DeferredLifecycleResult {
  readonly failed: boolean;
  readonly error: unknown;
  /** True when the error was not already surfaced by the failing child. */
  readonly rethrow: boolean;
}

/** A lifecycle hook that waits for a child or a member. The callback runs once, at once when it settled already. */
export interface Deferral {
  then(callback: (result: DeferredLifecycleResult) => void): void;
}

/** What one construct or destruct phase of a view-model lends to its sequence. */
export interface PhaseHost {
  readonly construct: boolean;
  /** `_onConstruct()` or `_onDestruct()`. */
  readonly hook: () => void;
  /** Runs `body` as a lifecycle hook, and returns the deferral of the children that it waits for. */
  run(body: () => void): Deferral | null;
  /** The child-transition walk (spec 02 §6.1), inside `run`. `after` runs once every child settled. */
  walk(children: Iterable<ComponentVMBase>, after?: () => void): void;
  /** Runs `work` where the hooks of the view-model run: on the background scheduler for a background one. */
  schedule(work: () => void): void;
}

export interface Sequences {
  /**
   * The members that follow the lifecycle of `vm`, in registration order: a copy (R11.1). A forwarding decorator has
   * those of the view-model that it wraps.
   */
  membersOf(vm: ComponentVMBase): readonly ComponentVMBase[];
  /**
   * R13.1 steps 3 and 4, R13.2 steps 4 and 5: the hook of a phase of `vm` with its member walk, which comes after the
   * children of a construct and before the hook of a destruct. Returns the deferral of what the phase waits for.
   */
  runPhase(vm: ComponentVMBase, host: PhaseHost): Deferral | null;
  /** R11.5: `vm` published Disposed, so it leaves the member list of its owner. */
  disposed(vm: ComponentVMBase): void;
}

/** The sequences once the first member is registered; null before. */
export let sequences: Sequences | null = null;

/** Installs the sequences; `member()` calls it. */
export function setSequences(value: Sequences): void {
  sequences = value;
}
