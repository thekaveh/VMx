/**
 * The reactive graph core of the registered reactive state layer (phase 1, internal): nodes and versions, tracking
 * frames, writes and settles, change scopes, the drain queue and the producer flush. Phase 3a adds library operations,
 * the publication hold and the commits of native nodes (R5.7, R15.2), which `native.ts` drives. Phase 6 adds the starts
 * of reactions (R12.9) and the release of nodes and frames (R17.1), and phase 8 the probe that a development check
 * evaluates user code in (R19.1).
 *
 * The graph knows nothing about view-models. An owner supplies its state through `NodeOwner`, a published node through
 * its `publish` callback, and a command or a reaction through `Frame`.
 *
 * Algorithm (informative): push-pull coloring with an equality cut-off. A write commits, marks its direct dependents
 * dirty and their transitive dependents "check", and then settles: every marked node that is eager (an activated
 * published computed, or a node that a command or a reaction reads) is brought up to date at most once, lowest height
 * first. The changed set is computed against a snapshot that each node takes the first time it changes in the epoch,
 * so a value that changed and changed back inside one change scope is not a change.
 *
 * Every node carries a version that grows whenever its value changes. A frame records the version of each node it
 * reads, the first read deciding, so a reaction can tell whether a node changed after it read it (R9.2).
 */
import { developmentDiagnosticsFor, reportStreamFed } from "./diagnostics.js";
import { type Equality, errorsEqual, shallowEqual } from "./equality.js";
import { ReactiveCycleError, ReactiveOverflowError, ReactiveWriteError } from "./errors.js";

/** The owner of a node, a command or a reaction: a view-model state (R3.*). */
export interface NodeOwner {
  /** Disposed is published: writes are ignored, nodes evaluate nothing, queued entries are dropped (R6.2, R9.2). */
  readonly disposing: boolean;
  /** `Class(name)`, for diagnostics. */
  readonly label: string;
  /** The owner's development switch (R19.11): on when its hub has development diagnostics on. */
  readonly developmentDiagnostics: boolean;
  /** The view-model that `explain` names as the owner (R19.4); null or absent once there is none. */
  readonly target?: object | null;
}

/** A native node is a version node of a VMx library property (R15.1): each commit adds one to its value. */
export type GraphNodeKind = "state" | "signal" | "computed" | "memo" | "announcement" | "invalidation" | "native";

const CLEAN = 0;
const CHECK = 1;
const DIRTY = 2;
type Color = typeof CLEAN | typeof CHECK | typeof DIRTY;

// TypeScript keeps a property's narrowed type across calls, although a call may write it. These readers read the field
// after such calls, so the checks see the value that the call left.
function cycleOf(node: { cycle: ReactiveCycleError | undefined }): ReactiveCycleError | undefined {
  return node.cycle;
}
function colorOf(node: { color: Color }): Color {
  return node.color;
}

let indexCounter = 0;

/** One process-wide creation-order counter for published nodes, commands and reactions (R3.5). */
export function nextIndex(): number {
  indexCounter += 1;
  return indexCounter;
}

/** Something that reads nodes: a derived node or a frame of a command or a reaction. */
export interface Consumer {
  readonly isDerived: boolean;
  sources: ReactiveNode[];
}

/** The three kinds of drain entry (R9.1). */
export type EntryKind = "announce" | "raise" | "run";

/** One entry of the drain queue (R9.1). */
export interface QueueEntry {
  readonly kind: EntryKind;
  /** The entry is dropped once this owner has published Disposed (R9.2, R9.5). */
  readonly owner: NodeOwner | null;
  /** Names the entry in the overflow diagnostic (R9.6). */
  readonly key: string;
  /** The bound counts by this field (R9.6): the node of an announcement, the frame of a raise or a run. */
  readonly identity: object;
  run(): void;
}

/** A source or derived value with an equality (the node kinds of R3.*). */
export class ReactiveNode {
  readonly index: number;
  readonly observers = new Set<Consumer>();
  height = 0;
  value: unknown;
  hasError = false;
  error: unknown = undefined;
  /** Grows by one whenever the value (or its error state) changes; frames compare it after a run (R9.2). */
  version = 0;
  /** Announces the node; set for published nodes only (state and computed). */
  publish: (() => void) | null = null;
  /** Set by `releaseNode`: no frame keeps the node (R17.1). */
  released = false;
  snapEpoch = 0;
  snapValue: unknown = undefined;
  snapHasError = false;
  snapError: unknown = undefined;
  snapEvaluated = false;
  /** The last comparison made in an epoch, reused by the changed-set check (an equality is called once per pair). */
  cmpEpoch = 0;
  cmpA: unknown = undefined;
  cmpB: unknown = undefined;
  cmpEqual = false;

  constructor(
    readonly kind: GraphNodeKind,
    readonly owner: NodeOwner | null,
    readonly name: string,
    value: unknown,
    readonly equals: Equality<unknown>,
  ) {
    this.index = nextIndex();
    this.value = value;
  }
}

/** A computed or memo node: a node that is also a consumer. */
export class DerivedNode extends ReactiveNode implements Consumer {
  readonly isDerived = true;
  sources: ReactiveNode[] = [];
  color: Color = DIRTY;
  evaluated = false;
  evaluating = false;
  /** The settle that last failed this node: a failed node is evaluated again at most once per settle (R3.9). */
  errorSettle = 0;
  /** A cycle closed through this node during its evaluation; the evaluation fails with it (R16.8). */
  cycle: ReactiveCycleError | undefined = undefined;
  /** Set for the published computeds of an activated view-model (R6.4 i). */
  eagerPublished = false;
  /** Number of command and reaction frames that read this node (R6.4 ii, iii). */
  frameObservers = 0;

  constructor(
    kind: "computed" | "memo",
    owner: NodeOwner | null,
    name: string,
    /** Dropped by `releaseNode` once the node has a last value; it is evaluated no more then. */
    public compute: (previous: unknown) => unknown,
    equals: Equality<unknown>,
  ) {
    super(kind, owner, name, undefined, equals);
  }
}

export interface FrameOptions {
  /** An evaluation frame must not write. Every frame is one except an effect run (R6.10, R16.7). */
  readonly evaluation: boolean;
  /** The reads also count for the running frame: a command predicate (R10.2). */
  readonly passThrough?: boolean;
  /** The reads join the sources of the earlier runs: the predicate of a command with a parameter (R5.2, R10.2). */
  readonly union?: boolean;
}

/** The frame of a command predicate or of a reaction: a consumer that a settle can affect (R6.6). */
export abstract class Frame implements Consumer {
  readonly isDerived = false;
  sources: ReactiveNode[] = [];
  /** The version of each source when the frame first read it, parallel to `sources` (R9.2). */
  sourceVersions: number[] = [];
  /** Set by `forgetFrame`: from here the frame keeps no source (R17.1). */
  released = false;
  abstract readonly index: number;
  abstract readonly frameKind: "command" | "reaction";
  /** A settle changed a node that the frame reads: returns the entry to queue (R6.6 b, c), or null. */
  abstract affected(): QueueEntry | null;

  /** False when the frame keeps no reads of the run that ends now. */
  get keepsReads(): boolean {
    return !this.released;
  }

  /** True when a node the frame read changed after the frame read it (R9.2). */
  changedSinceRead(): boolean {
    for (let i = 0; i < this.sources.length; i += 1) {
      if (this.sources[i]?.version !== this.sourceVersions[i]) return true;
    }
    return false;
  }
}

// ── Tracking ─────────────────────────────────────────────────────────────────────────────────────────────────

interface Tracker {
  readonly consumer: Consumer;
  /** The tracker that the reads count for too (`FrameOptions.passThrough`). */
  readonly parent: Tracker | null;
  readonly union: boolean;
  readonly recorded: ReactiveNode[];
  readonly versions: number[];
  readonly seen: Set<ReactiveNode>;
  /** `releases` when the run started. */
  readonly releases: number;
}

/** Counts the released nodes, so that a run without a release costs one comparison (R17.2). */
let releases = 0;
let tracker: Tracker | null = null;
let evaluationDepth = 0;
/**
 * Called when the outermost evaluation returns: native tracking installs it to commit the native nodes that library
 * changes deferred inside evaluations (R15.2). Null while native tracking is off.
 */
let evaluationReturned: (() => void) | null = null;

/** Installs the call made when the outermost evaluation returns; native tracking passes null when it turns off. */
export function setEvaluationReturned(fn: (() => void) | null): void {
  evaluationReturned = fn;
}

/** True while a frame records reads (R5.1). */
export function isTracking(): boolean {
  return tracker !== null;
}

/** True inside an evaluation frame, where a write throws `ReactiveWriteError` (R16.7). */
export function inEvaluation(): boolean {
  return evaluationDepth > 0;
}

/** Installs the edge from `node` to `consumer`. Returns false when there is one already. */
function link(node: ReactiveNode, consumer: Consumer): boolean {
  if (node.observers.has(consumer)) return false;
  node.observers.add(consumer);
  if (!consumer.isDerived && node instanceof DerivedNode) node.frameObservers += 1;
  return true;
}

function unlink(node: ReactiveNode, consumer: Consumer): void {
  if (!node.observers.delete(consumer)) return;
  if (!consumer.isDerived && node instanceof DerivedNode) node.frameObservers -= 1;
}

/**
 * Records a read of `node` in the running frame, and in the frames that its reads count for too, and installs the edge
 * (R5.1). A node never depends on itself (R5.5).
 */
function track(node: ReactiveNode): void {
  for (let t = tracker; t !== null; t = t.parent) {
    if (t.consumer === PROBE) {
      noteProbeRead();
      return;
    }
    if ((t.consumer as unknown) === node || t.seen.has(node)) continue;
    t.seen.add(node);
    // A union records a node that it has no edge from yet, so its set grows linearly (R10.2).
    if (!link(node, t.consumer) && t.union) continue;
    t.recorded.push(node);
    // The first read decides: a change after it makes the reading reaction run again (R9.2).
    t.versions.push(node.version);
  }
}

/**
 * Replaces the consumer's sources with the reads of the run, and drops the edges that the run did not renew (R5.2). A
 * union adds the reads instead (R10.2). A frame that was stopped or released during its run keeps none, and no consumer
 * keeps a node that was released during the run (R17.1, R17.2).
 */
function commitSources(t: Tracker): void {
  const consumer = t.consumer;
  if (consumer instanceof Frame && !consumer.keepsReads) {
    // Empty, or the reads of a later run that this one started.
    const kept = new Set(consumer.sources);
    for (const node of t.recorded) if (!kept.has(node)) unlink(node, consumer);
    return;
  }
  if (releases !== t.releases) dropReleased(t);
  if (consumer instanceof Frame && t.union) {
    consumer.sources.push(...t.recorded);
    consumer.sourceVersions.push(...t.versions);
    return;
  }
  for (const old of consumer.sources) {
    if (!t.seen.has(old)) unlink(old, consumer);
  }
  consumer.sources = t.recorded;
  if (consumer instanceof Frame) consumer.sourceVersions = t.versions;
}

function dropReleased(t: Tracker): void {
  for (let i = t.recorded.length - 1; i >= 0; i -= 1) {
    const node = t.recorded[i];
    if (node?.released !== true) continue;
    unlink(node, t.consumer);
    t.recorded.splice(i, 1);
    t.versions.splice(i, 1);
  }
}

function updateHeight(node: DerivedNode): void {
  let height = 0;
  for (const source of node.sources) if (source.height > height) height = source.height;
  node.height = height + 1;
}

/** Runs `fn` in the frame of `consumer`; its reads become the consumer's sources (R5.2). */
export function runFrame<T>(consumer: Consumer, fn: () => T, options: FrameOptions): T {
  const previous = tracker;
  const t: Tracker = {
    consumer,
    parent: options.passThrough === true ? previous : null,
    union: options.union === true,
    recorded: [],
    versions: [],
    seen: new Set(),
    releases,
  };
  tracker = t;
  if (options.evaluation) evaluationDepth += 1;
  try {
    return fn();
  } finally {
    tracker = previous;
    if (options.evaluation) evaluationDepth -= 1;
    commitSources(t);
    if (consumer instanceof DerivedNode) updateHeight(consumer);
    // A derived node calls it once its outcome is stored (`evaluate`).
    else if (options.evaluation) leftEvaluation();
  }
}

/** The deferred native commits wait for the outermost evaluation to return (R15.2). */
function leftEvaluation(): void {
  if (evaluationDepth === 0 && evaluationReturned !== null) evaluationReturned();
}

/** Runs `fn` without recording its reads in the running frame (R5.5). An evaluation frame stays one. */
export function untracked<T>(fn: () => T): T {
  const previous = tracker;
  tracker = null;
  try {
    return fn();
  } finally {
    tracker = previous;
  }
}

/**
 * Runs `fn` untracked and as an evaluation frame that records nothing (an activation, R4.1): its reads are no
 * dependency of the running frame, and a write inside it throws `ReactiveWriteError`.
 */
export function evaluationScope<T>(fn: () => T): T {
  const previous = tracker;
  tracker = null;
  evaluationDepth += 1;
  try {
    return fn();
  } finally {
    evaluationDepth -= 1;
    tracker = previous;
    leftEvaluation();
  }
}

/** Throws `ReactiveWriteError` inside an evaluation frame, before anything changes (R6.2, R16.7). */
export function assertWritable(what: string): void {
  if (evaluationDepth > 0) {
    throw new ReactiveWriteError(
      `${what} inside an evaluation frame (a computed, a memo, a command predicate, a reaction select or an equality) ` +
        "is not allowed",
    );
  }
}

// ── Equalities (R6.10) ───────────────────────────────────────────────────────────────────────────────────────

/**
 * Calls an equality, which is user code, in its own context (R6.10): untracked, so its reads are no dependency of the
 * frame that caused the comparison; as an evaluation frame, so a write inside it throws `ReactiveWriteError` instead of
 * re-entering the settle; and a throw counts as "not equal", reported once on the stream-fed route (R16.11).
 * `Object.is` and `shallowEqual` are library code and run directly. A development check passes `report` false: it does
 * not report a throwing equality again (R19.1).
 */
export function compareValues(equals: Equality<unknown>, a: unknown, b: unknown, report = true): boolean {
  if (equals === Object.is) return Object.is(a, b);
  if (equals === shallowEqual) return shallowEqual(a, b);
  const previous = tracker;
  tracker = null;
  evaluationDepth += 1;
  try {
    return equals(a, b);
  } catch (error) {
    if (report) reportStreamFed(error);
    return false;
  } finally {
    evaluationDepth -= 1;
    tracker = previous;
    leftEvaluation();
  }
}

/** Compares two values of `node` and remembers the pair for the changed-set check of the open epoch (R6.5). */
function compareForNode(node: ReactiveNode, a: unknown, b: unknown): boolean {
  const equal = compareValues(node.equals, a, b);
  rememberComparison(node, a, b, equal);
  return equal;
}

function rememberComparison(node: ReactiveNode, a: unknown, b: unknown, equal: boolean): void {
  if (epoch === null) return;
  node.cmpEpoch = epoch.id;
  node.cmpA = a;
  node.cmpB = b;
  node.cmpEqual = equal;
}

// ── Epochs, marking and evaluation ───────────────────────────────────────────────────────────────────────────

interface Epoch {
  readonly id: number;
  readonly touched: ReactiveNode[];
}

let epoch: Epoch | null = null;
let epochCounter = 0;
/** The number of open change scopes (R7.1, R7.2). */
let changeDepth = 0;
let settling = false;
let settleCounter = 0;
const pendingDerived = new Set<DerivedNode>();
/** The owner of the first node that the open epoch commits (R19.11). */
let epochOwner: NodeOwner | null = null;
let epochOwnerSet = false;
/** The bound owner of the next drain, set by the settle that starts it and read when the drain starts (R19.11). */
let drainOwner: NodeOwner | null = null;

function openEpoch(): void {
  if (epoch !== null) return;
  epochCounter += 1;
  epoch = { id: epochCounter, touched: [] };
}

/** The first node that an epoch commits names the owner whose hub switches the drain bound (R19.11). */
function noteCommit(node: ReactiveNode): void {
  if (epochOwnerSet) return;
  epochOwnerSet = true;
  epochOwner = node.owner;
}

/** Takes the node's snapshot the first time it changes in the open epoch (R6.5 "settled value"). */
function touch(node: ReactiveNode): void {
  const e = epoch;
  if (e === null || node.snapEpoch === e.id) return;
  node.snapEpoch = e.id;
  node.snapValue = node.value;
  node.snapHasError = node.hasError;
  node.snapError = node.error;
  node.snapEvaluated = !(node instanceof DerivedNode) || node.evaluated;
  e.touched.push(node);
}

/** Makes the current value the settled value inside the open epoch (a baseline is no change, R4.1 step 3). */
function rebase(node: ReactiveNode): void {
  const e = epoch;
  if (e === null) return;
  if (node.snapEpoch !== e.id) {
    node.snapEpoch = e.id;
    e.touched.push(node);
  }
  node.snapValue = node.value;
  node.snapHasError = node.hasError;
  node.snapError = node.error;
  node.snapEvaluated = true;
}

/**
 * R6.5: the node changed in the epoch when its outcome differs from its settled outcome. A change from one error to a
 * different error is a change (R16.2); the same error again is not.
 */
function isChanged(node: ReactiveNode, epochId: number): boolean {
  if (!node.snapEvaluated) return true;
  if (node.hasError !== node.snapHasError) return true;
  if (node.hasError) return !errorsEqual(node.snapError, node.error);
  if (node.cmpEpoch === epochId && Object.is(node.cmpA, node.snapValue) && Object.is(node.cmpB, node.value)) {
    return !node.cmpEqual;
  }
  return !compareValues(node.equals, node.snapValue, node.value);
}

function propagateCheck(node: DerivedNode): void {
  for (const observer of node.observers) {
    if (!(observer instanceof DerivedNode)) continue;
    pendingDerived.add(observer);
    if (observer.color === CLEAN) {
      observer.color = CHECK;
      propagateCheck(observer);
    }
  }
}

/** The node changed: direct dependents become dirty, transitive ones "check" (R6.3). */
function markObservers(node: ReactiveNode): void {
  for (const observer of node.observers) {
    if (!(observer instanceof DerivedNode)) continue;
    pendingDerived.add(observer);
    if (observer.color === CLEAN) {
      observer.color = DIRTY;
      propagateCheck(observer);
    } else {
      observer.color = DIRTY;
    }
  }
}

function ownerDisposing(node: ReactiveNode): boolean {
  return node.owner !== null && node.owner.disposing;
}

function describe(node: ReactiveNode): string {
  return node.owner === null ? node.name : `${node.owner.label}.${node.name}`;
}

/** Evaluates a derived node and commits its outcome (R3.9, R6.4, R16.1). */
function evaluate(node: DerivedNode, report: boolean): void {
  touch(node);
  const hadValue = node.evaluated;
  const hadError = node.hasError;
  const previous = node.value;
  let next: unknown;
  let failed = false;
  let error: unknown;
  node.cycle = undefined;
  node.evaluating = true;
  try {
    next = runFrame(node, () => node.compute(previous), { evaluation: true });
  } catch (err) {
    failed = true;
    error = err;
  } finally {
    node.evaluating = false;
  }
  // R16.8: a cycle cannot be hidden. A getter that caught the cycle error still fails with it.
  const cycle = cycleOf(node);
  if (!failed && cycle !== undefined) {
    failed = true;
    error = cycle;
  }
  node.cycle = undefined;
  node.color = CLEAN;
  if (failed) {
    node.errorSettle = settling ? settleCounter : 0;
    // An error is an outcome, as a value is. Without this flag a node that only ever fails has no settled outcome, so
    // every settle would announce it again (R6.5, R16.2).
    node.evaluated = true;
    const previousError = node.error;
    node.error = error;
    // R16.2, R16.3: a transition into error, or a change to a different error, is a change. It is reported once on
    // the stream-fed route when a settle finds it.
    if (!hadError || !errorsEqual(previousError, error)) {
      node.hasError = true;
      node.version += 1;
      if (report && settling) reportStreamFed(error);
      markObservers(node);
    }
  } else {
    const changed = !hadValue || hadError || !compareForNode(node, previous, next);
    node.evaluated = true;
    node.hasError = false;
    node.error = undefined;
    if (changed) {
      node.value = next;
      node.version += 1;
      markObservers(node);
    }
  }
  // After the outcome is stored, so that a deferred native commit can mark this node dirty again (R15.2).
  leftEvaluation();
}

/** The error for a node that is read during its own evaluation; the node's evaluation then fails with it (R16.8). */
function cycleError(node: DerivedNode): ReactiveCycleError {
  const error = new ReactiveCycleError(`${describe(node)} was read during its own evaluation`);
  node.cycle ??= error;
  return error;
}

/** Brings `node` up to date: verifies "check" sources first, evaluates when dirty (R6.4, R3.9). */
function refresh(node: DerivedNode, forRead: boolean): void {
  if (ownerDisposing(node)) return;
  if (node.evaluating) throw cycleError(node);
  if (node.color === CHECK) {
    for (const source of node.sources) {
      if (source instanceof DerivedNode) refresh(source, false);
      if (colorOf(node) !== CHECK) break;
    }
    if (colorOf(node) === CHECK) node.color = CLEAN;
  }
  // A node in error state is evaluated again on every read, at most once per settle (R3.9, R6.4).
  if (node.color === CLEAN && forRead && node.hasError && !(settling && node.errorSettle === settleCounter)) {
    node.color = DIRTY;
  }
  if (node.color === DIRTY) evaluate(node, true);
}

/** Evaluates the baseline of an activated computed: silent and unreported (R4.1 step 3, R16.3). */
export function baseline(node: DerivedNode): void {
  if (ownerDisposing(node)) return;
  // An earlier baseline of the same activation may have pulled this node already (at most once, R6.4).
  if (!(node.evaluated && node.color === CLEAN)) {
    node.color = DIRTY;
    evaluate(node, false);
  }
  rebase(node);
}

/** A tracked read of a source node (state, signal, announcement or invalidation). Records nothing after disposal. */
export function readSource(node: ReactiveNode): unknown {
  if (!ownerDisposing(node)) track(node);
  return node.value;
}

/**
 * A read of a derived node: pulled when dirty, tracked after the pull so the frame records the version it actually
 * read (R5.4, R9.2), and rethrows its error (R16.1). `trackRead` false is `peek` (R5.5).
 */
export function readDerived(node: DerivedNode, trackRead = true): unknown {
  if (ownerDisposing(node)) {
    // A disposed view-model's node returns its last value and records nothing (R5.6).
    if (node.hasError) throw node.error;
    return node.value;
  }
  if (probing !== null) {
    if (trackRead) track(node);
    return readInProbe(probing, node);
  }
  if (node.evaluating) {
    // R16.8: the reader that closes a cycle records its edge before the error, so that every node of the cycle
    // recovers when the cycle opens.
    if (trackRead) track(node);
    throw cycleError(node);
  }
  try {
    refresh(node, true);
  } finally {
    if (trackRead) track(node);
  }
  if (node.hasError) throw node.error;
  return node.value;
}

// ── Probes (R19.1, R19.2) ────────────────────────────────────────────────────────────────────────────────────

/** What a probe keeps instead of changing the graph. */
interface Probe {
  /** The values of the nodes that were not up to date, each evaluated once and for the probe only. */
  readonly values: Map<DerivedNode, unknown>;
  /** The nodes whose functions run now, and whether a read closed a cycle through each (R16.8). */
  readonly evaluating: Map<DerivedNode, boolean>;
  /** The function read a node or a library property that is not exempt (R19.2). */
  reads: boolean;
  /** The function read something that a read would change, so the probe decides nothing. */
  undecided: boolean;
}

/** The consumer of the reads that a probed function makes in its own frame: it takes no edge. */
const PROBE: Consumer = { isDerived: false, sources: [] };
let probing: Probe | null = null;

/** True inside a probe. The library makes no node, frame or subscription for a read there. */
export function isProbing(): boolean {
  return probing !== null;
}

/** Notes a read of reactive state in the probe, unless it is untracked (R19.2). */
export function noteProbeRead(): void {
  if (probing !== null && tracker !== null) probing.reads = true;
}

/** Ends the probed function where a read would change a library object: the probe then decides nothing. */
export function abortProbe(): never {
  if (probing !== null) probing.undecided = true;
  throw new Error("A development check does not read this property, because the read would change the object");
}

/** True for a read from outside every frame and probe, and so outside a settle, which reads in frames only (R19.1). */
export function isConsumerRead(): boolean {
  return tracker === null && evaluationDepth === 0;
}

/** True when a read of `node` returns its value without an evaluation (R19.1). */
export function isMemoized(node: DerivedNode): boolean {
  return node.evaluated && !node.hasError && node.color === CLEAN && !node.released;
}

/**
 * Calls `fn`, user code that a development check runs on a later task, in a probe: an evaluation frame of no node. Its
 * reads install no edge, and they leave every node, command and lazy tree as it is: a node that is not up to date is
 * evaluated for the probe only. Returns null as `result` when `fn` threw or the probe decides nothing. `reads` tells
 * whether `fn` read a node that is not exempt (R19.2).
 */
export function probe<T>(fn: () => T): { readonly reads: boolean; readonly result: { readonly value: T } | null } {
  const run: Probe = { values: new Map(), evaluating: new Map(), reads: false, undecided: false };
  const previous = tracker;
  probing = run;
  tracker = { consumer: PROBE, parent: null, union: false, recorded: [], versions: [], seen: new Set(), releases };
  evaluationDepth += 1;
  let result: { readonly value: T } | null = null;
  try {
    result = { value: fn() };
  } catch {
    // R19.1, R19.2: an error of the function is ignored.
  } finally {
    evaluationDepth -= 1;
    tracker = previous;
    probing = null;
    leftEvaluation();
  }
  return { reads: run.reads, result: run.undecided ? null : result };
}

/** Runs `fn`, the evaluations of an activation that a probed function causes, outside the probe: they are the graph's. */
export function outsideProbe(fn: () => void): void {
  const outer = probing;
  probing = null;
  try {
    fn();
  } finally {
    probing = outer;
  }
}

function readInProbe(run: Probe, node: DerivedNode): unknown {
  if (isMemoized(node)) return node.value;
  if (run.values.has(node)) return run.values.get(node);
  if (run.evaluating.has(node)) {
    run.evaluating.set(node, true);
    throw new ReactiveCycleError(`${describe(node)} was read during its own evaluation`);
  }
  run.evaluating.set(node, false);
  let value: unknown;
  let cycle: boolean | undefined;
  try {
    value = untracked(() => node.compute(node.value));
  } finally {
    cycle = run.evaluating.get(node);
    run.evaluating.delete(node);
  }
  if (cycle === true) throw new ReactiveCycleError(`${describe(node)} was read during its own evaluation`);
  run.values.set(node, value);
  return value;
}

// ── Writes ───────────────────────────────────────────────────────────────────────────────────────────────────

/**
 * One write of several source nodes (R6.1, R6.2): values equal to the current ones are skipped. Returns true when the
 * write is accepted; a write that changes nothing is not accepted and settles nothing.
 */
export function writeSources(changes: Iterable<readonly [ReactiveNode, unknown]>): boolean {
  assertWritable("A write");
  let accepted = false;
  for (const [node, value] of changes) {
    if (ownerDisposing(node)) continue;
    const old = node.value;
    // The equality runs before anything changes (R6.2), in its own context (R6.10).
    if (compareValues(node.equals, old, value)) continue;
    if (!accepted) {
      openEpoch();
      accepted = true;
    }
    noteCommit(node);
    touch(node);
    rememberComparison(node, old, value, false);
    node.value = value;
    node.version += 1;
    markObservers(node);
  }
  if (accepted) afterCommit();
  return accepted;
}

/** One write that bumps version nodes: accepted unless their owner is disposed (R6.1, invalidation nodes). */
export function bumpVersions(nodes: Iterable<ReactiveNode>): boolean {
  assertWritable("An invalidation");
  const accepted = bump(nodes);
  if (accepted) afterCommit();
  return accepted;
}

/** Adds one to each version node and marks its dependents (R6.3). Returns true when a node was committed. */
function bump(nodes: Iterable<ReactiveNode>): boolean {
  let accepted = false;
  for (const node of nodes) {
    if (ownerDisposing(node)) continue;
    if (!accepted) {
      openEpoch();
      accepted = true;
    }
    noteCommit(node);
    touch(node);
    node.value = (node.value as number) + 1;
    node.version += 1;
    markObservers(node);
  }
  return accepted;
}

/** Native commits made inside evaluation frames, committed when the outermost evaluation returns (R15.2). */
const deferredNatives: ReactiveNode[] = [];

/**
 * Commits native nodes at their publication point (R15.1, R15.2): each one changes, so its dependents are marked. It
 * settles nothing: the library operation around it settles. Inside an evaluation frame nothing can be marked. A
 * library change that runs there (a lazy children factory that a computed calls) defers its commits until the
 * outermost evaluation returns, and a publication commits nothing (R16.7).
 */
export function commitNativeNodes(nodes: readonly ReactiveNode[], publication: boolean): void {
  if (nodes.length === 0) return;
  if (evaluationDepth === 0) bump(nodes);
  else if (!publication) deferredNatives.push(...nodes);
}

/**
 * Commits the deferred native commits once no evaluation runs (R15.2), as one library mutation: inside a settle they
 * join it, otherwise they settle as one write. Its drain failure goes to the stream-fed route, as the evaluation that
 * deferred them has returned already.
 */
export function commitDeferredNatives(): void {
  if (deferredNatives.length === 0) return;
  const nodes = deferredNatives.splice(0);
  try {
    libraryOperation("mutation", () => bump(nodes));
  } catch (error) {
    reportStreamFed(error);
  }
}

/** Settles and drains after an accepted write, unless a change scope is open (R6.4, R7.1). */
function afterCommit(): void {
  if (changeDepth > 0) return;
  settle();
  drain();
}

/**
 * Runs `fn` as one change (R7.1 to R7.4): its writes commit without settling, and the outermost scope settles and drains
 * once when it exits, normally or by an exception. A throwing body keeps its writes and its error takes precedence over
 * a diagnostic that the drain raises (R7.3).
 */
export function change<R>(fn: () => R): R {
  assertWritable("change()");
  changeDepth += 1;
  openEpoch();
  let result: R | undefined;
  let failed = false;
  let error: unknown;
  try {
    result = fn();
  } catch (err) {
    failed = true;
    error = err;
  }
  changeDepth -= 1;
  if (changeDepth === 0) {
    try {
      settle();
      drain();
    } catch (drainError) {
      if (!failed) throw drainError;
    }
  }
  if (failed) throw error;
  return result as R;
}

/**
 * The kinds of library operation (R5.7, R15.2):
 * - `call`: an operation that commits no native node itself: a lifecycle call, a selection call. It only
 *   runs untracked. Each status transition inside a lifecycle call is its own publication, so a lifecycle call is one
 *   write per transition.
 * - `mutation`: also one write of the native nodes that it commits, settled when the outermost operation returns.
 * - `batched`: a mutation inside an open container batch. Its commits keep reads fresh and settle when the batch
 *   closes, after its `reset`, or with a write that settles before.
 * - `publication`: a mutation that also holds the drain until it returns, so that the entries that its observers
 *   queue are delivered after the library's own messages.
 */
export type OperationKind = "call" | "mutation" | "batched" | "publication";

/** The open mutations and publications (R15.2). */
let operationDepth = 0;

/** True inside a library mutation or publication (R15.2). */
export function inLibraryOperation(): boolean {
  return operationDepth > 0;
}

/**
 * Runs one VMx library operation of `kind` untracked (R5.7, R5.8): its reads are no dependency of the frame that
 * called it. A mutation is one write: the native commits made inside it settle once, when the outermost operation
 * returns, after the library's own messages and callbacks. A write that user code makes during the operation (a hub
 * observer, `onModelChanged`) is its own write and settles at once, together with the native commits made before it.
 * Inside a change scope the scope settles (R7.1); inside an evaluation frame nothing settles (R15.2). A failure of the
 * operation takes precedence over a diagnostic of its drain, as in a change scope (R7.3).
 */
export function libraryOperation<T>(kind: OperationKind, fn: () => T): T {
  const saved = tracker;
  tracker = null;
  if (kind === "call") {
    try {
      return fn();
    } finally {
      tracker = saved;
    }
  }
  operationDepth += 1;
  if (kind === "publication") holdDepth += 1;
  let failed = false;
  let error: unknown;
  let result: T | undefined;
  try {
    result = fn();
  } catch (err) {
    failed = true;
    error = err;
  }
  operationDepth -= 1;
  if (kind === "publication") holdDepth -= 1;
  tracker = saved;
  if (changeDepth === 0 && !settling && evaluationDepth === 0) {
    try {
      if (operationDepth === 0 && kind !== "batched" && epoch !== null) settle();
      if (holdDepth === 0) drain();
    } catch (drainError) {
      if (!failed) throw drainError;
    }
  }
  if (failed) throw error;
  return result as T;
}

function isEager(node: DerivedNode): boolean {
  if (ownerDisposing(node)) return false;
  return node.eagerPublished || node.frameObservers > 0;
}

function byHeightThenIndex(a: ReactiveNode, b: ReactiveNode): number {
  return a.height - b.height || a.index - b.index;
}

/** Settles the open epoch and appends its entries to the drain queue (R6.4 to R6.6). */
function settle(): void {
  const e = epoch;
  if (e === null) return;
  if (!drainOwnerHeld) drainOwner = epochOwner;
  epochOwner = null;
  epochOwnerSet = false;
  settling = true;
  settleCounter += 1;
  try {
    while (pendingDerived.size > 0) {
      const batch: DerivedNode[] = [];
      for (const node of pendingDerived) if (isEager(node)) batch.push(node);
      pendingDerived.clear();
      if (batch.length === 0) break;
      batch.sort(byHeightThenIndex);
      for (const node of batch) refresh(node, false);
    }
  } finally {
    settling = false;
    epoch = null;
    // A deferred native commit that joined this settle names no owner for the next epoch (R19.11).
    epochOwner = null;
    epochOwnerSet = false;
  }

  const changed = new Set<ReactiveNode>();
  for (const node of e.touched) {
    if (isChanged(node, e.id)) changed.add(node);
  }

  // (a) announcements, by height then index (R6.6 a, R8.1).
  const announced: ReactiveNode[] = [];
  for (const node of changed) {
    if (node.publish !== null && !ownerDisposing(node)) announced.push(node);
  }
  announced.sort(byHeightThenIndex);
  for (const node of announced) {
    const publish = node.publish;
    if (publish !== null) {
      enqueue({ kind: "announce", owner: node.owner, key: describe(node), identity: node, run: publish });
    }
  }

  // (b) command raises, then (c) reaction runs, each by index (R6.6 b, c). The edges are installed at read time, so
  // the observers of a changed node include a frame that is running now (an effect that wrote what it read).
  const affected = new Set<Frame>();
  for (const node of changed) {
    for (const observer of node.observers) {
      if (observer instanceof Frame) affected.add(observer);
    }
  }
  const frames = [...affected].sort((a, b) => a.index - b.index);
  for (const kind of ["command", "reaction"] as const) {
    for (const frame of frames) {
      if (frame.frameKind !== kind) continue;
      const entry = frame.affected();
      if (entry !== null) enqueue(entry);
    }
  }
}

// ── The drain ────────────────────────────────────────────────────────────────────────────────────────────────

/** The development bound: one entry (the same announcement, command or reaction) processed this often (R9.6). */
const DRAIN_LIMIT = 10_000;
const queue: (QueueEntry | undefined)[] = [];
let head = 0;
let draining = false;
/** A library publication holds the drain until it returns (R15.2): the open publications. */
let holdDepth = 0;
/** A drain that a publication held keeps the bound owner of the write that asked for it first (R19.11). */
let drainOwnerHeld = false;
/** Queued announcement entries per owner, so that a direct send with nothing queued costs one lookup (R9.8). */
const queuedAnnouncements = new Map<object, number>();
/** Producer flushes deliver synchronously; this bounds their nesting (R9.8). */
const FLUSH_DEPTH_LIMIT = 32;
let flushDepth = 0;

/** Appends an entry to the FIFO drain queue (R9.1). */
export function enqueue(entry: QueueEntry): void {
  queue.push(entry);
  if (entry.kind === "announce" && entry.owner !== null) {
    queuedAnnouncements.set(entry.owner, (queuedAnnouncements.get(entry.owner) ?? 0) + 1);
  }
}

/** An entry left the queue: delivered, dropped or abandoned. */
function dequeued(entry: QueueEntry): void {
  if (entry.kind !== "announce" || entry.owner === null) return;
  const count = (queuedAnnouncements.get(entry.owner) ?? 0) - 1;
  if (count > 0) queuedAnnouncements.set(entry.owner, count);
  else queuedAnnouncements.delete(entry.owner);
}

/** How often the active drain processed one entry (R9.6). */
interface Repetition {
  readonly key: string;
  count: number;
}
/** The repetitions of the active drain by entry identity; null while no drain runs or its bound is off. */
let drainCounts: Map<object, Repetition> | null = null;
/**
 * Set while `drainCounts` belongs to the coming drain: a producer flush under a publication hold delivers entries of
 * the drain that the hold defers, so it counts them for that drain (R9.6, R9.8).
 */
let drainCountsOpen = false;
/** Set when a delivery of the active drain passed the bound; the drain throws it (R9.6). */
let drainOverflow: ReactiveOverflowError | null = null;

function overflowMessage(repetitions: Iterable<Repetition>): string {
  const repeats = [...repetitions]
    .filter(({ count }) => count > 1)
    .sort((a, b) => b.count - a.count)
    .slice(0, 10)
    .map(({ key, count }) => `${key} x${String(count)}`);
  return (
    `Reactive drain processed one entry more than ${String(DRAIN_LIMIT)} times; cycle involving: ` +
    repeats.join(", ")
  );
}

/** Starts the repetition counts of the coming drain, whose bound owner is `bound` (R9.6), unless they are open. */
function openCounts(bound: NodeOwner | null): void {
  if (drainCountsOpen) return;
  drainCounts = developmentDiagnosticsFor(bound) ? new Map<object, Repetition>() : null;
  drainCountsOpen = true;
}

function closeCounts(): void {
  drainCounts = null;
  drainOverflow = null;
  drainCountsOpen = false;
}

/** Counts one delivery of the active drain (R9.6, R9.8). Returns false when the entry passed the bound. */
function countDelivery(entry: QueueEntry): boolean {
  if (drainOverflow !== null) return false;
  const counts = drainCounts;
  if (counts === null) return true;
  let repetition = counts.get(entry.identity);
  if (repetition === undefined) {
    repetition = { key: entry.key, count: 0 };
    counts.set(entry.identity, repetition);
  }
  repetition.count += 1;
  if (repetition.count <= DRAIN_LIMIT) return true;
  drainOverflow = new ReactiveOverflowError(overflowMessage(counts.values()));
  return false;
}

/**
 * Runs the queue in FIFO order until it is empty (R9.2). A write made while a drain is active only appends its entries
 * and returns (R9.3), so delivery never recurses on the call stack. Entries run untracked, so an observer never records
 * into the frame that caused the delivery (R5.8). A failing entry goes to the stream-fed route and the drain continues
 * (R16.10). The drain's bound owner is the owner that its starting write committed (R19.11). It is fixed when the drain
 * starts, so a write made during the drain does not change it. A drain that a publication holds starts when the hold
 * ends, with the owner of the first write that asked for it.
 */
export function drain(): void {
  if (draining) {
    drainOwner = null;
    return;
  }
  if (holdDepth > 0) {
    if (drainOwner !== null) drainOwnerHeld = true;
    return;
  }
  const bound = drainOwner;
  drainOwner = null;
  drainOwnerHeld = false;
  if (head >= queue.length) {
    queue.length = 0;
    head = 0;
    closeCounts();
    return;
  }
  draining = true;
  const savedTracker = tracker;
  tracker = null;
  // R9.6: a cycle detector counts repetitions of one entry. One write that fans out to many distinct entries is finite
  // and is never cut; an entry that keeps coming back is. The bound applies only when the owner's diagnostics are on.
  // A producer flush under the publication hold that deferred this drain counted for it already.
  openCounts(bound);
  try {
    while (head < queue.length) {
      const entry = queue[head];
      head += 1;
      if (entry === undefined) continue;
      dequeued(entry);
      if (!countDelivery(entry)) break;
      if (entry.owner !== null && entry.owner.disposing) continue;
      try {
        entry.run();
      } catch (error) {
        reportStreamFed(error);
      }
      // A producer flush inside the run passed the bound (R9.8).
      if (drainOverflow !== null) break;
    }
    if (drainOverflow !== null) throw drainOverflow;
  } finally {
    closeCounts();
    // An abandoned rest of the queue (the development overflow) leaves no pending count behind.
    for (let i = head; i < queue.length; i += 1) {
      const entry = queue[i];
      if (entry !== undefined) dequeued(entry);
    }
    queue.length = 0;
    head = 0;
    draining = false;
    tracker = savedTracker;
  }
}

/**
 * Runs `fn`, a start of a reaction that `owner` owns, as one drain entry (R12.9): at its call site and never queued. Its
 * writes settle at once and only append their entries, which are delivered after `fn` returned: right after it, or by
 * the drain, the publication or the change scope that is active. An error of `fn` propagates, and it takes precedence
 * over a diagnostic of the drain. The bound owner of that drain is `owner` (R19.11).
 */
export function runAsDrainEntry(owner: NodeOwner, fn: () => void): void {
  if (draining || holdDepth > 0) {
    untracked(fn);
    return;
  }
  draining = true;
  let failed = false;
  let error: unknown;
  try {
    untracked(fn);
  } catch (err) {
    failed = true;
    error = err;
  }
  draining = false;
  if (changeDepth === 0 && !settling && evaluationDepth === 0) {
    drainOwner = owner;
    try {
      drain();
    } catch (drainError) {
      if (!failed) throw drainError;
    }
  }
  if (failed) throw error;
}

/** Appends `entries` outside a settle (R13.2, the runs of resumed reactions) and drains, unless a drain is active. */
export function enqueueAndDrain(owner: NodeOwner, entries: readonly QueueEntry[]): void {
  for (const entry of entries) enqueue(entry);
  if (changeDepth > 0) return;
  drainOwner = owner;
  drain();
}

/**
 * Producer order (R9.8): before `owner` sends a message outside the graph, delivers, in queue order, the queued
 * announcements up to and including the last one of `owner`. The end is found again after each delivery, so an
 * announcement of `owner` that an observer queues during the flush also precedes the send. Command raises and reaction
 * runs keep their places. The deliveries run untracked. Outside a drain the entries belong to the drain that a
 * publication holds, so the flush counts them for that drain (R9.6).
 */
export function flushProducer(owner: object): void {
  // A flush delivers synchronously. Past a fixed depth the entries stay in the queue, where the drain delivers them in
  // order and its development bound (R9.6) names the cycle.
  if (!queuedAnnouncements.has(owner) || flushDepth >= FLUSH_DEPTH_LIMIT) return;
  if (!draining && holdDepth > 0) openCounts(drainOwner);
  const savedTracker = tracker;
  tracker = null;
  flushDepth += 1;
  try {
    // One entry at a time: a nested flush (a delivery that makes another direct send) sees the rest in order.
    for (let i = head; i < queue.length && queuedAnnouncements.has(owner); i += 1) {
      const entry = queue[i];
      if (entry === undefined || entry.kind !== "announce") continue;
      // Over the bound the entry stays queued and the drain throws (R9.6). The flush does not throw: it usually runs in
      // an rxjs observer, which would report the error later instead of failing the write.
      if (!countDelivery(entry)) break;
      queue[i] = undefined;
      dequeued(entry);
      if (entry.owner !== null && entry.owner.disposing) continue;
      try {
        entry.run();
      } catch (error) {
        reportStreamFed(error);
      }
    }
  } finally {
    flushDepth -= 1;
    tracker = savedTracker;
  }
}

// ── Release of edges ─────────────────────────────────────────────────────────────────────────────────────────

function clearSources(consumer: Consumer): void {
  consumer.sources = [];
  if (consumer instanceof Frame) consumer.sourceVersions = [];
}

/** Removes every edge from the consumer's sources (a command raise, R6.6 b, R10.3). */
export function releaseConsumer(consumer: Consumer): void {
  for (const source of consumer.sources) unlink(source, consumer);
  clearSources(consumer);
}

/**
 * Releases a node of a disposed view-model (R17.1): no edge to or from it remains, and it drops its functions. It keeps
 * its last value for readers, and the nodes and frames that read it keep theirs and lose this source.
 */
export function releaseNode(node: ReactiveNode): void {
  releases += 1;
  node.released = true;
  node.publish = null;
  for (const observer of [...node.observers]) {
    unlink(node, observer);
    const at = observer.sources.indexOf(node);
    if (at < 0) continue;
    observer.sources.splice(at, 1);
    if (observer instanceof Frame) observer.sourceVersions.splice(at, 1);
  }
  if (node instanceof DerivedNode) {
    releaseConsumer(node);
    pendingDerived.delete(node);
    node.color = CLEAN;
    // A node that was never evaluated has no last value: its reader calls the function then (R5.6).
    if (node.evaluated) node.compute = RELEASED;
  }
}

const RELEASED = (): undefined => undefined;

/** Releases a frame for good: no edge remains, also from a run in progress (R10.9, R17.1). */
export function forgetFrame(frame: Frame): void {
  frame.released = true;
  releaseConsumer(frame);
}
