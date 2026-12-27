/**
 * Native nodes, announcement nodes and library operations of the library classes (phases 3a and 3b, internal until
 * #2168).
 *
 * Rules of `spec/proposals/2026-11-15-registered-reactive-state.md` §3: R15.1 (native nodes), R15.2 (state first, the
 * publication hold, one write per library mutation), R15.3 (announcement nodes, which `read.ts` takes), R5.7 and R5.8
 * (library operations and deliveries run untracked; a library operation is refused inside an evaluation frame), R9.5
 * and R9.8 (producer order) and R16.7.
 *
 * The nodes of each library object are kept by property name, in a module-private map keyed by the object. A node is
 * made at the first read of its property inside a frame, so a commit of a property that no frame read costs one lookup.
 * The owner of a view-model's native node is the view-model's registered state, made then. A forwarding decorator
 * forwards these properties, so the nodes belong to the canonical identity. The nodes of an object that is no
 * view-model have no owner. An object drops its nodes when it is disposed (R15.1, R15.3).
 *
 * An announcement node belongs to (source, name), and a forwarding decorator is a source of its own (R15.3). `read()`
 * through a decorator records the node of each layer that it passes and the node of the view-model itself.
 *
 * Native tracking runs only while the internal switch is on: `setNativeTrackingForTests(true)` installs it into the
 * slot that the classes read (`nativeSwitch.ts`). The switch is off by default; #2168 turns it on. Announcement nodes
 * need no switch.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { ReadonlyComponentVMOf } from "../components/readonlyComponentVMOf.js";
import { HierarchicalVM } from "../hierarchical/hierarchicalVM.js";
import { identityOf, isViewModel, viewModels } from "./activation.js";
import { noteHandWritten } from "./checks.js";
import { commandTracking } from "./commandSwitch.js";
import { hubDevelopmentDiagnostics, reportStreamFed } from "./diagnostics.js";
import { ReactiveWriteError } from "./errors.js";
import {
  abortProbe,
  assertWritable,
  commitDeferredNatives,
  commitNativeNodes,
  flushProducer,
  inEvaluation,
  inLibraryOperation,
  isProbing,
  isTracking,
  libraryOperation,
  noteProbeRead,
  type NodeOwner,
  type OperationKind,
  ReactiveNode,
  readSource,
  setEvaluationReturned,
  untracked,
} from "./graph.js";
import {
  type Announcements,
  announcements,
  type NativeTracking,
  nativeTracking,
  setAnnouncements,
  setNativeTracking,
} from "./nativeSwitch.js";
import { labelOf, stateOf } from "./vmState.js";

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
  setEvaluationReturned(on || commandTracking !== null ? commitDeferredNatives : null);
}

// ── Native and announcement nodes (R15.1, R15.3) ─────────────────────────────────────────────────────────────

type Table = Map<string, ReactiveNode>;

/** The nodes of each library object that a frame read, by property name. Null once the object is disposed. */
const tables = new WeakMap<object, Table | null>();

/**
 * The announcement nodes of the forwarding decorators of each canonical view-model, by decorator. The disposal of the
 * view-model drops them all, and a decorator that nothing else refers to takes its own nodes with it.
 */
const decoratorTables = new WeakMap<ComponentVMBase, WeakMap<ComponentVMBase, Table>>();

/** The nodes of `source`, the canonical view-model `vm` or a forwarding decorator of it, if a frame made one. */
function announcedBy(source: ComponentVMBase, vm: ComponentVMBase): Table | null | undefined {
  return source === vm ? tables.get(vm) : decoratorTables.get(vm)?.get(source);
}

/** The names of the nodes that frames made on `source`, a library object or a decorator; null once it is disposed. */
export function nodeNamesForTests(source: object): readonly string[] | null {
  const vm = isViewModel(source) ? identityOf(source) : null;
  if (tables.get(vm ?? source) === null) return null;
  const table = vm === null ? tables.get(source) : announcedBy(source as ComponentVMBase, vm);
  return [...(table?.keys() ?? [])];
}

/** The nodes of `source`, made at the first call; null once it is disposed. */
function tableOf(source: object): Table | null {
  let table = tables.get(source);
  if (table === undefined) {
    table = new Map();
    tables.set(source, table);
  }
  return table;
}

/** The nodes of `decorator`, a forwarding decorator of the canonical view-model `vm`, made at the first call. */
function decoratorTableOf(decorator: ComponentVMBase, vm: ComponentVMBase): Table {
  let byDecorator = decoratorTables.get(vm);
  if (byDecorator === undefined) {
    byDecorator = new WeakMap();
    decoratorTables.set(vm, byDecorator);
  }
  let table = byDecorator.get(decorator);
  if (table === undefined) {
    table = new Map();
    byDecorator.set(decorator, table);
  }
  return table;
}

function addNode(
  table: Table,
  kind: "native" | "announcement",
  owner: NodeOwner | null,
  name: string,
): ReactiveNode {
  const node = new ReactiveNode(kind, owner, name, 0, Object.is);
  table.set(name, node);
  return node;
}

/**
 * Records a read of the native node `name` of `source` in the running frame (R15.1, R5.1). The node is made at the
 * first such read. Outside every frame, and once `source` is disposed (R5.6), nothing is recorded.
 */
export function trackNative(source: object, name: string): void {
  if (isProbing()) {
    probeNative(source, name);
    return;
  }
  if (!isTracking()) return;
  const vm = isViewModel(source) ? identityOf(source) : null;
  const table = tableOf(vm ?? source);
  if (table === null) return;
  readSource(table.get(name) ?? addNode(table, "native", vm === null ? null : stateOf(vm), name));
}

/**
 * A read of the native property `name` of `source` in a development check, which makes no node. The model of a read-only
 * view-model never changes, so it is exempt (R15.1, R19.2). A hierarchical node without children would make them now.
 */
function probeNative(source: object, name: string): void {
  const exempt = source instanceof ReadonlyComponentVMOf && (name === "model" || name === "modeledHint");
  if (!exempt) noteProbeRead();
  if (name === "children" && source instanceof HierarchicalVM && !source.isChildrenMaterialized) abortProbe();
}

/**
 * Records a read of the announcement node of (`source`, `name`) in the running frame (R15.3): every emission of `name`
 * that `source`, a view-model or a forwarding decorator, makes on the VM-local surface bumps it. The node does not
 * subscribe, so it activates nothing. `read()` calls it inside a frame only. Once the view-model published Disposed,
 * nothing is recorded (R5.6).
 *
 * A decorator emits on the surface of the view-model that it wraps (ADR-0221). Such an emission bumps only the
 * decorator's announcement node, as the property of the view-model did not change. For a native name, only the
 * automatic announcement of a name that the decorator registered skips the view-model's node: a computed of the
 * decorator over the wrapped property of the same name would otherwise mark itself again without end. The decorator's
 * own send commits that node (R15.1), so a frame that reads the property directly on the decorator follows it.
 */
export function trackAnnouncement(source: ComponentVMBase, name: string): void {
  const vm = identityOf(source);
  if (viewModels().isDisposed(vm)) return;
  if (isProbing()) {
    noteProbeRead();
    return;
  }
  const own = tableOf(vm);
  if (own === null) return;
  const table = source === vm ? own : decoratorTableOf(source, vm);
  installAnnouncements();
  readSource(table.get(name) ?? addNode(table, "announcement", new AnnouncementOwner(source), name));
}

/** Installs what announcement nodes and the report of hand-written sends need while the switch is off (R15.3, R19.3). */
export function installAnnouncements(): void {
  if (announcements === null) setAnnouncements(ANNOUNCEMENTS);
}

/** The owner of an announcement node: it keeps the source weakly, so no frame keeps a disposed one through the node. */
class AnnouncementOwner implements NodeOwner {
  readonly disposing = false;
  readonly label: string;
  readonly developmentDiagnostics: boolean;
  readonly #source: WeakRef<ComponentVMBase>;

  constructor(source: ComponentVMBase) {
    this.label = labelOf(source);
    this.developmentDiagnostics = hubDevelopmentDiagnostics(viewModels().hubOf(source));
    this.#source = new WeakRef(source);
  }

  get target(): ComponentVMBase | null {
    return this.#source.deref() ?? null;
  }
}

/**
 * Commits the nodes `names` that `table`, the nodes of one source, has (R15.2). With `sentBy`, the helper call or local
 * raise that this view-model makes of each committed name later in the running operation commits nothing more. With
 * `publication`, a commit inside an evaluation frame does nothing (R16.7); without it, the commit waits for the
 * outermost evaluation to return.
 */
function commitNodes(
  table: Table | null | undefined,
  names: readonly string[],
  publication: boolean,
  sentBy: ComponentVMBase | null = null,
): void {
  if (table === undefined || table === null) return;
  let nodes: ReactiveNode[] | null = null;
  for (const name of names) {
    const node = table.get(name);
    if (node === undefined) continue;
    (nodes ??= []).push(node);
    if (sentBy !== null) markSent(sentBy, name);
  }
  if (nodes !== null) commitNativeNodes(nodes, publication);
}

/**
 * Commits the native nodes `names` of `source` where the library stores their new values (R15.2): their dependents
 * are marked, and the library operation around the commit settles them. A property that no frame read has no node.
 */
export function commitNative(source: object, names: readonly string[]): void {
  commitNodes(tables.get(isViewModel(source) ? identityOf(source) : source), names, false);
}

/**
 * R15.1, R15.3: commits `names`, whose values the disposal of `source` changed, then drops the nodes of `source` and of
 * its forwarding decorators.
 */
function release(source: object, names: readonly string[] = NO_NAMES): void {
  commitNodes(tables.get(source), names, false);
  tables.set(source, null);
  decoratorTables.delete(source as ComponentVMBase);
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
 * R9.8: delivers, in queue order, the queued announcements up to and including the last one of `sender`, and of the
 * forwarding decorators whose announcements it sends (R3.8). A sender with nothing queued costs one lookup; one that
 * is no view-model never has an entry.
 */
function flush(sender: object): void {
  if (!isViewModel(sender)) {
    flushProducer(sender);
    return;
  }
  const vms = viewModels();
  const state = vms.stateOf(sender);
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
  commitNodes(tables.get(identity), names, true);
  flush(identity);
  run(null, "publication", deliver);
}

/**
 * R16.7: a helper call or a local raise that user code makes inside an evaluation frame delivers and commits nothing.
 * It is reported on the stream-fed route.
 */
function reportInEvaluation(vm: ComponentVMBase, name: string): void {
  if (!inEvaluation()) return;
  reportStreamFed(
    new ReactiveWriteError(
      `A library publication of ${vm.name}.${name} inside an evaluation frame commits no native node`,
    ),
  );
}

/**
 * The emission of a name that the helper or the local raise of the canonical view-model `vm` delivers next. `source`,
 * `vm` itself or a forwarding decorator of it, makes the emission; its nodes are the ones that it bumps (R15.3).
 */
interface Emission {
  readonly vm: ComponentVMBase;
  readonly source: ComponentVMBase;
  readonly name: string;
  /** The graph's own announcement (R8.3), which is no direct send (R9.8). */
  readonly byGraph: boolean;
}

/** Null when nothing says more about the next emission: its view-model then makes it, by hand. */
let emission: Emission | null = null;

function emitAs(source: ComponentVMBase, name: string, byGraph: boolean, send: () => void): void {
  const saved = emission;
  emission = { vm: identityOf(source), source, name, byGraph };
  try {
    send();
  } finally {
    emission = saved;
  }
}

/** Takes the emission of `name` by `vm`, so that one of the same name that an observer makes during it is its own. */
function takeEmission(vm: ComponentVMBase, name: string): Emission {
  const current = emission;
  if (current?.vm !== vm || current.name !== name) return { vm, source: vm, name, byGraph: false };
  emission = null;
  return current;
}

/** The graph's own announcement of `name`, which `vm`, a view-model or a forwarding decorator, registered (R8.3). */
function announce(vm: ComponentVMBase, name: string, send: () => void): void {
  emitAs(vm, name, true, send);
}

/** `decorator` sends `name` through the view-model that it wraps, by hand or for the graph. */
function forward(decorator: ComponentVMBase, name: string, send: () => void): void {
  if (emission?.source === decorator && emission.name === name) send();
  else emitAs(decorator, name, false, send);
}

/**
 * Delivers the graph's announcement. A frame that read the name before its source registered it follows the announcement
 * too (R15.3, proposal §6 question 1).
 */
function deliverAnnouncement(table: Table | null | undefined, name: string, deliver: () => void): void {
  if (table?.has(name) !== true) {
    deliver();
    return;
  }
  // Inside an evaluation frame the commit waits: the graph did change the value.
  commitNodes(table, [name], false);
  run(null, "publication", deliver);
}

/**
 * The forwarding decorator `vm` registered `names`: the frames that read one of them through it evaluate again, and then
 * read its own node (proposal §6 question 1). The registration stands whatever that write's drain does: its failure goes
 * to the stream-fed route, as for a late state registration (R3.13).
 */
function registered(vm: ComponentVMBase, names: readonly string[]): void {
  const identity = identityOf(vm);
  if (identity === vm) return;
  const table = announcedBy(vm, identity);
  if (table === undefined) return;
  try {
    run(null, "mutation", () => {
      commitNodes(table, names, false);
    });
  } catch (error) {
    reportStreamFed(error);
  }
}

/** What announcement nodes need while the switch is off (R15.3): a followed name is a publication, any other is as before. */
const ANNOUNCEMENTS: Announcements = {
  notify(vm, name, deliver) {
    const { source, byGraph } = takeEmission(vm, name);
    // A registered or hand-notified name: with the switch off there is no native node.
    const table = announcedBy(source, vm);
    if (!byGraph) noteHandWritten(source, name);
    if (byGraph) {
      deliverAnnouncement(table, name, deliver);
    } else if (table?.has(name) === true) {
      reportInEvaluation(vm, name);
      commitNodes(table, [name], true);
      run(null, "publication", deliver);
    } else {
      deliver();
    }
  },
  announce,
  forward,
  registered,
  release,
};

const NATIVE: NativeTracking = {
  track: trackNative,
  refuse: assertWritable,
  run,
  commit: commitNative,
  commitSent: (vm, names) => {
    const identity = identityOf(vm);
    commitNodes(tables.get(identity), names, false, identity);
  },
  publish,
  release,

  announce,
  forward,
  registered,

  notify(vm, name, deliver) {
    const { source, byGraph } = takeEmission(vm, name);
    if (byGraph) {
      deliverAnnouncement(announcedBy(source, vm), name, deliver);
      return;
    }
    noteHandWritten(source, name);
    reportInEvaluation(vm, name);
    if (source !== vm) commitNodes(announcedBy(source, vm), [name], true);
    // R15.1: a decorator's own send of a name that is native below it commits that node too, in the same write.
    const done = source === vm ? takeCommittedSend(vm, name) : tables.get(vm)?.get(name)?.kind !== "native";
    publish(vm, deliver, done ? NO_NAMES : [name]);
  },

  flush,

  status(vm, constructedChanges, apply) {
    run(null, "publication", () => {
      commitNodes(tables.get(vm), constructedChanges ? STATUS_AND_CONSTRUCTED : STATUS, false, vm);
      // The local raise of an unchanged isConstructed commits nothing either.
      if (!constructedChanges && tables.get(vm)?.has("isConstructed") === true) markSent(vm, "isConstructed");
      apply();
    });
  },

  untracked,
};
