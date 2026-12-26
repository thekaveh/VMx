/**
 * The development diagnostics of registered reactive state (phase 8, internal until #2169): the staleness check
 * (R19.1), the unpublished getters (R19.2), the hand-written notification (R19.3), `explain` (R19.4), reactive errors
 * in predicates (R19.6), writes to a view-model that is not activated (R19.7), equal keys (R19.8), late state (R19.9)
 * and asynchronous effects (R19.10). The drain bound of R19.5 is in `graph.ts`.
 *
 * Each function is called where the misuse happens, and reads the switch of the view-model first (R19.11). A check that
 * evaluates user code runs on a later task and in a probe, never inside a read or an activation (R19.12).
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { identityOf, viewModels } from "./activation.js";
import { developmentDiagnosticsFor } from "./diagnostics.js";
import { structurallyEqual } from "./equality.js";
import { ReactiveCycleError, ReactiveWriteError } from "./errors.js";
import {
  compareValues,
  type DerivedNode,
  isConsumerRead,
  isMemoized,
  nextIndex,
  type NodeOwner,
  probe,
} from "./graph.js";
import { isLibraryPrototype, libraryNames } from "./library.js";
import { classOf, isReported, later, reportOnce } from "./reports.js";
import type { ComputedEntry, VMState } from "./vmState.js";

// ── R19.1 Staleness ──────────────────────────────────────────────────────────────────────────────────────────

/** A read of the registered computed `entry` of the activated `state` returned. A consumer read queues one check. */
export function noteRead(state: VMState, entry: ComputedEntry): void {
  const { node } = entry;
  if (!developmentDiagnosticsFor(state) || !isConsumerRead()) return;
  if (!isReported(`stale:${classOf(state)}.${entry.name}`)) later(node.index, node, checkStaleness);
}

function checkStaleness(node: DerivedNode): void {
  const { owner, name, value } = node;
  if (owner === null || !developmentDiagnosticsFor(owner) || !isMemoized(node)) return;
  const same = probe(() => {
    const fresh = node.compute(value);
    return compareValues(node.equals, value, fresh, false) || structurallyEqual(value, fresh, { atLimit: true });
  }).result;
  if (same?.value !== false) return;
  const label = `${classOf(owner)}.${name}`;
  reportOnce(owner, `stale:${label}`, `${label} changed without a tracked dependency`);
}

// ── R19.2 Unpublished getters ────────────────────────────────────────────────────────────────────────────────

/** The view-model of `state` was activated: a later task evaluates its public getters that are not registered. */
export function noteActivation(state: VMState): void {
  if (developmentDiagnosticsFor(state)) later(nextIndex(), state, probeGetters);
}

function probeGetters(state: VMState): void {
  const vm = state.target;
  if (vm === null || !developmentDiagnosticsFor(state)) return;
  const known = new Set<string>();
  // A forwarding decorator shares the local surface of the view-model that it wraps, which announces its names there.
  for (const layer of new Set([vm, identityOf(vm)])) {
    for (const name of libraryNames(layer)) known.add(name);
    for (const name of viewModels().stateOf(layer)?.entries.keys() ?? []) known.add(name);
  }
  let prototype = Object.getPrototypeOf(vm) as object | null;
  for (; prototype !== null && !isLibraryPrototype(prototype); prototype = Object.getPrototypeOf(prototype) as object | null) {
    const className = prototype.constructor.name;
    for (const [name, descriptor] of Object.entries(Object.getOwnPropertyDescriptors(prototype))) {
      // A leading underscore marks a protected member, and an override hides the getters below it.
      if (known.has(name) || name.startsWith("_")) continue;
      known.add(name);
      if (descriptor.get === undefined || !probe(() => descriptor.get?.call(vm) as unknown).reads) continue;
      reportOnce(
        state,
        `probe:${className}.${name}`,
        `${className}.${name} reads reactive state but is not published; register it with computed("${name}")`,
      );
    }
  }
}

// ── R19.3 Hand-written notification ──────────────────────────────────────────────────────────────────────────

/**
 * `source`, a view-model or a forwarding decorator, sends `name` by hand. The graph announces a name that `source`
 * registered. A name that only the wrapped view-model registered is not reported: the decorator can override it.
 */
export function noteHandWritten(source: ComponentVMBase, name: string): void {
  const state = viewModels().stateOf(source);
  if (state?.entries.has(name) !== true) return;
  const label = `${classOf(state)}.${name}`;
  reportOnce(state, `notify:${label}`, `${label}: hand-written _notifyPropertyChanged of a registered name; delete it`);
}

// ── R19.4 explain ────────────────────────────────────────────────────────────────────────────────────────────

/** One node that the last evaluation of a computed read. */
export interface ExplainEntry {
  /** The view-model that owns the node. A property of any other library object, or a command, gives the node itself. */
  readonly owner: object;
  readonly name: string;
}

/**
 * R19.4: the nodes that the last evaluation of the registered computed `name` of `vm` read, in read order and without the
 * invalidation nodes. Empty for any other name, and before the activation. It evaluates nothing, and it works with the
 * diagnostics off.
 */
export function explain(vm: ComponentVMBase, name: string): readonly ExplainEntry[] {
  const entry = viewModels().stateOf(vm)?.entries.get(name);
  if (entry?.kind !== "computed") return [];
  return entry.node.sources
    .filter(({ kind }) => kind !== "invalidation")
    .map((source) => ({ owner: source.owner?.target ?? source, name: source.name }));
}

// ── R19.6 Reactive errors in predicates ──────────────────────────────────────────────────────────────────────

/**
 * `error` made the predicate of `command` read as false. `owner` is the view-model that owns a helper's command; the
 * report about any other command names its class.
 */
export function notePredicateFailure(command: object, owner: NodeOwner | null, error: unknown): void {
  if (!(error instanceof ReactiveWriteError || error instanceof ReactiveCycleError)) return;
  const className = owner === null ? command.constructor.name : classOf(owner);
  reportOnce(
    owner,
    `predicate:${className}:${error.name}`,
    `${className}: a command predicate raised ${error.name} (${error.message}); it reads as false`,
  );
}

// ── R19.7 Writes to a view-model that is not activated ───────────────────────────────────────────────────────

/** `state` accepted a write. When it has computeds and is not activated, a later task checks it again. */
export function noteWrite(state: VMState | null): void {
  const first = state?.computeds[0];
  if (state === null || first === undefined || state.activated || !developmentDiagnosticsFor(state)) return;
  if (!isReported(`inactive:${classOf(state)}`)) later(first.invalidation.index, state, checkActivation);
}

function checkActivation(state: VMState): void {
  if (state.activated || state.reactionsClosed) return;
  const className = classOf(state);
  reportOnce(
    state,
    `inactive:${className}`,
    `${className}: registered state changed while the view-model was not activated, so its computeds ` +
      `(${state.computeds.map(({ name }) => name).join(", ")}) were not announced; construct, bind, own or contain it, ` +
      "or call activate()",
  );
}

// ── R19.8 Equal keys ─────────────────────────────────────────────────────────────────────────────────────────

/**
 * A keyed driver of `owner` loads only because `key` differs from `started`, the key of its last load, by its equality:
 * the default one, or a `custom` one. Keys of one structure are reported.
 */
export function noteEqualKey(owner: NodeOwner, started: unknown, key: unknown, custom: boolean): void {
  const className = classOf(owner);
  const report = `${custom ? "keyed-structural" : "keyed"}:${className}`;
  if (!developmentDiagnosticsFor(owner) || isReported(report)) return;
  if (probe(() => structurallyEqual(started, key, { atLimit: false })).result?.value !== true) return;
  reportOnce(
    owner,
    report,
    custom
      ? `${className}: a keyed resource reloaded with a key that is structurally equal to the key of its last load, ` +
        "because its equals reported a difference; pass an equality that compares the nested values, or a primitive key"
      : `${className}: a keyed resource reloaded because key() returned a new object that is structurally equal to the ` +
        "previous key; pass equals: shallowEqual",
  );
}

// ── R19.9 Late state ─────────────────────────────────────────────────────────────────────────────────────────

/** The state `keys` was registered on the activated view-model of `state` (R3.13). */
export function noteLateState(state: VMState, keys: readonly string[]): void {
  const className = classOf(state);
  reportOnce(
    state,
    `late-state:${className}`,
    `${className}: state ${keys.join(", ")} registered after activation; readers in other view-models that read it ` +
      "before are not refreshed. Register state in the constructor",
  );
}

// ── R19.10 Asynchronous effects ──────────────────────────────────────────────────────────────────────────────

/** An effect of `owner` returned a promise (R12.3). */
export function noteAsyncEffect(owner: NodeOwner): void {
  const className = classOf(owner);
  reportOnce(
    owner,
    `async-effect:${className}`,
    `${className}: an effect returned a Promise; reads after its first await are not tracked. Read every input before ` +
      "the first await, or use keyedResource() or asyncRelayCommand()",
  );
}
