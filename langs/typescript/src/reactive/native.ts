/**
 * Native nodes and library operations of the view-model classes (phase 3a, internal until #2168).
 *
 * Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3: R15.1 (native nodes), R15.2 (state first, the
 * publication hold, one write per library mutation), R5.7 and R5.8 (library operations and deliveries run untracked;
 * a library operation is refused inside an evaluation frame), R9.5 and R9.8 (producer order) and R16.7.
 *
 * Each view-model's native nodes are kept by property name, in a module-private map keyed by the view-model. A node is
 * made at the first read of its property inside a frame, so a commit of a property that no frame read costs one lookup.
 * A node's owner is the view-model's registered state, made then. A forwarding decorator forwards these properties, so
 * the nodes belong to the canonical identity. The graph release of R17.1 (#2147) drops the table.
 *
 * Everything here runs only while the internal switch is on: `setNativeTrackingForTests(true)` installs it into the
 * slot that the classes read (`nativeSwitch.ts`). The switch is off by default; #2168 turns it on.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { identityOf, viewModels } from "./activation.js";
import { reportStreamFed } from "./diagnostics.js";
import { ReactiveWriteError } from "./errors.js";
import {
  assertWritable,
  commitDeferredNatives,
  commitNativeNodes,
  flushProducer,
  inEvaluation,
  inLibraryOperation,
  isTracking,
  libraryOperation,
  type OperationKind,
  ReactiveNode,
  readSource,
  setEvaluationReturned,
  untracked,
} from "./graph.js";
import { type NativeTracking, nativeTracking, setNativeTracking } from "./nativeSwitch.js";
import { stateOf } from "./vmState.js";

const NO_NAMES: readonly string[] = [];
const STATUS: readonly string[] = ["status"];
const STATUS_AND_CONSTRUCTED: readonly string[] = ["status", "isConstructed"];

/** True while native tracking is on (proposal §7.1). */
export function isNativeTrackingEnabled(): boolean {
  return nativeTracking !== null;
}

/** Turns native tracking on or off. Off by default; until #2168 only tests turn it on (`tests/setup.ts`). */
export function setNativeTrackingForTests(on: boolean): void {
  setNativeTracking(on ? NATIVE : null);
  setEvaluationReturned(on ? commitDeferredNatives : null);
}

// ── Native nodes (R15.1) ─────────────────────────────────────────────────────────────────────────────────────

/** The native nodes of each view-model that a frame read, by property name. */
const nativeTables = new WeakMap<ComponentVMBase, Map<string, ReactiveNode>>();

/**
 * Records a read of the native node `name` of `vm` in the running frame (R15.1, R5.1). The node is made at the first
 * such read. Outside every frame, and once the view-model published Disposed (R5.6), nothing is recorded.
 */
export function trackNative(vm: ComponentVMBase, name: string): void {
  if (!isTracking()) return;
  const identity = identityOf(vm);
  if (viewModels().isDisposed(identity)) return;
  let natives = nativeTables.get(identity);
  if (natives === undefined) {
    natives = new Map<string, ReactiveNode>();
    nativeTables.set(identity, natives);
  }
  let node = natives.get(name);
  if (node === undefined) {
    node = new ReactiveNode("native", stateOf(identity), name, 0, Object.is);
    natives.set(name, node);
  }
  readSource(node);
}

/**
 * Commits the existing native nodes `names` of the canonical view-model `vm` (R15.2). With `sent`, the helper call
 * or local raise of each committed name that follows in the running operation commits nothing more. With
 * `publication`, a commit inside an evaluation frame does nothing (R16.7).
 */
function commitNodes(vm: ComponentVMBase, names: readonly string[], sent: boolean, publication: boolean): void {
  const natives = nativeTables.get(vm);
  if (natives === undefined) return;
  let nodes: ReactiveNode[] | null = null;
  for (const name of names) {
    const node = natives.get(name);
    if (node === undefined) continue;
    (nodes ??= []).push(node);
    if (sent) markSent(vm, name);
  }
  if (nodes !== null) commitNativeNodes(nodes, publication);
}

/**
 * Commits the native nodes `names` of `vm` where the library stores their new values (R15.2): their dependents are
 * marked, and the library operation around the commit settles them. A property that no frame read has no node.
 */
export function commitNative(vm: ComponentVMBase, names: readonly string[]): void {
  commitNodes(identityOf(vm), names, false, false);
}

/**
 * The names whose helper call or local raise the running library operation committed before it sends them: that
 * call commits nothing more (R15.2). A call takes its name; the outermost operation clears the rest.
 */
const committedSends = new Map<ComponentVMBase, Set<string>>();

function markSent(vm: ComponentVMBase, name: string): void {
  let names = committedSends.get(vm);
  if (names === undefined) {
    names = new Set<string>();
    committedSends.set(vm, names);
  }
  names.add(name);
}

function takeCommittedSend(vm: ComponentVMBase, name: string): boolean {
  return committedSends.get(vm)?.delete(name) === true;
}

// ── Library operations (R5.7, R15.2) ─────────────────────────────────────────────────────────────────────────

/** Runs a library operation; with an `operation` name it is refused inside an evaluation frame first (R5.7). */
function run<T>(operation: string | null, kind: OperationKind, fn: () => T): T {
  if (operation !== null) assertWritable(operation);
  try {
    return libraryOperation(kind, fn);
  } finally {
    if (!inLibraryOperation()) committedSends.clear();
  }
}

// ── Publications and producer order (R9.5, R9.8, R15.2) ──────────────────────────────────────────────────────

/**
 * R9.8: delivers, in queue order, the queued announcements up to and including the last one of `vm`, and of the
 * forwarding decorators whose announcements `vm` sends (R3.8). A view-model with nothing queued costs one lookup.
 */
function flush(vm: ComponentVMBase): void {
  const vms = viewModels();
  const state = vms.stateOf(vm);
  if (state === null) return;
  flushProducer(state);
  for (const ref of state.decorators) {
    const decorator = ref.deref();
    const own = decorator === undefined ? null : vms.stateOf(decorator);
    if (own !== null) flushProducer(own);
  }
}

/**
 * A library publication of `vm` (R9.8, R15.2): the commit of `names`, whose state the caller assigned already, then
 * the producer flush, whose observers read it fresh, then the delivery as one library operation that holds the drain.
 * Inside an evaluation frame the commit marks nothing (R16.7).
 */
function publish(vm: ComponentVMBase, deliver: () => void, names: readonly string[] = NO_NAMES): void {
  const identity = identityOf(vm);
  commitNodes(identity, names, false, true);
  flush(identity);
  run(null, "publication", deliver);
}

/** The graph's announcement that the helper delivers now (R9.8); the helper takes it. */
let graphEmission: { readonly vm: ComponentVMBase; readonly name: string } | null = null;

const NATIVE: NativeTracking = {
  track: trackNative,
  refuse: assertWritable,
  run,
  commit: commitNative,
  commitSent: (vm, names) => {
    commitNodes(identityOf(vm), names, true, false);
  },
  publish,

  notify(vm, name, deliver) {
    const emission = graphEmission;
    if (emission?.vm === vm && emission.name === name) {
      // Taken, so a send of the same name that an observer makes during this delivery is a direct send.
      graphEmission = null;
      deliver();
      return;
    }
    if (inEvaluation()) {
      reportStreamFed(
        new ReactiveWriteError(
          `A library publication of ${vm.name}.${name} inside an evaluation frame commits no native node`,
        ),
      );
    }
    publish(vm, deliver, takeCommittedSend(vm, name) ? NO_NAMES : [name]);
  },

  flush,

  status(vm, constructedChanges, apply) {
    run(null, "publication", () => {
      commitNodes(vm, constructedChanges ? STATUS_AND_CONSTRUCTED : STATUS, true, false);
      // The local raise of an unchanged isConstructed commits nothing either.
      if (!constructedChanges && nativeTables.get(vm)?.has("isConstructed") === true) markSent(vm, "isConstructed");
      apply();
    });
  },

  announce(vm, name, send) {
    const saved = graphEmission;
    graphEmission = { vm: identityOf(vm), name };
    try {
      send();
    } finally {
      graphEmission = saved;
    }
  },

  untracked(fn) {
    untracked(fn);
  },
};
