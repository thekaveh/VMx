/**
 * The registration helpers of registered reactive state (internal until #2166): one module function per member of
 * proposal §4.2, with the view-model first. `observable` registers public state, `computed` wraps getters as computed
 * nodes, `signal` and `memo` make private nodes, `invalidate` writes the invalidation nodes of named computeds, and
 * `change` opens a change scope (R3, R6.1, R7). `member` registers a member (R11), and `effect`, `reaction` and
 * `whileConstructed` register reactions (R12). `keyedResource` and `followKey` install a keyed driver (R14).
 * `relayCommand`, `relayCommandOf` and `asyncRelayCommand` create a command and own it in one call (R10.1).
 *
 * Each registration validates every name before it registers any (R3.3), and throws `ReactiveWriteError` inside an
 * evaluation frame, also during an activation (R3.3, R4.4). After the disposal of the view-model started, a
 * registration installs nothing (R3.4).
 */
import type { Observable } from "rxjs";
import { AsyncRelayCommand, type AsyncTask } from "../commands/asyncRelayCommand.js";
import { RelayCommand, RelayCommandOf } from "../commands/relayCommand.js";
import type { ComponentVMBase, OwnedResource } from "../components/componentVMBase.js";
import type { IDispatcher } from "../services/dispatcher.js";
import type { IMessageHub } from "../services/messageHub.js";
import { AsyncResourceVM } from "../state/asyncResourceVM.js";
import { disposalStarted, identityOf, viewModels } from "./activation.js";
import { noteLateState, noteWrite } from "./checks.js";
import { reportStreamFed } from "./diagnostics.js";
import type { Equality } from "./equality.js";
import {
  assertWritable,
  baseline,
  bumpVersions,
  change as changeScope,
  DerivedNode,
  type NodeOwner,
  ReactiveNode,
  readDerived,
  readSource,
  untracked,
  writeSources,
} from "./graph.js";
import { type FollowKeyOptions, KeyedDriver, type KeyedResourceOptions } from "./keyedDriver.js";
import { libraryNames } from "./library.js";
import { registerMember } from "./members.js";
import { installAnnouncements } from "./native.js";
import { announcements } from "./nativeSwitch.js";
import { EffectReaction, type ReactionOptions, ValueReaction, WhileConstructedReaction } from "./reactions.js";
import { addReaction } from "./sequences.js";
import { isTrackedPredicatesEnabled, ownCommandFrame } from "./trackedPredicates.js";
import { labelOf, stateOf, type VMState } from "./vmState.js";

/** Writes several registered state keys as one write (R3.1). */
export type StateWriter<S> = (patch: Partial<S>) => void;

/** A private source value of a view-model, never announced (R3.11). */
export interface Signal<T> {
  /** A tracked read; an assignment is one write. */
  value: T;
  /** The value, recording nothing. */
  peek(): T;
}

/** A private derived value of a view-model, lazy and never announced (R3.11). */
export interface Memo<T> {
  /** A tracked read that brings the memo up to date. */
  readonly value: T;
  /** Brings the memo up to date, recording nothing. */
  peek(): T;
  /** One write that makes the memo dirty. */
  invalidate(): void;
}

// ── Validation (R3.3) ────────────────────────────────────────────────────────────────────────────────────────

function usageError(vm: ComponentVMBase, name: string, reason: string): Error {
  return new Error(`${labelOf(vm)}: '${name}' ${reason}`);
}

/** The first descriptor of `name` on the prototype chain of `vm`, past its own properties. */
function findOnPrototype(vm: ComponentVMBase, name: string): PropertyDescriptor | undefined {
  for (let proto = Object.getPrototypeOf(vm) as object | null; proto !== null; ) {
    const descriptor = Object.getOwnPropertyDescriptor(proto, name);
    if (descriptor !== undefined) return descriptor;
    proto = Object.getPrototypeOf(proto) as object | null;
  }
  return undefined;
}

/** The R3.3 checks that every registered name takes; it returns the name's descriptor on the prototype chain. */
function checkName(vm: ComponentVMBase, name: string, seen: Set<string>): PropertyDescriptor | undefined {
  if (seen.has(name) || viewModels().stateOf(vm)?.entries.has(name) === true) {
    throw usageError(vm, name, "is already registered");
  }
  if (libraryNames(vm).has(name)) {
    throw usageError(vm, name, "is a member of a VMx library class (a native node)");
  }
  if (Object.hasOwn(vm, name)) {
    throw usageError(vm, name, "is already an own property of the instance; declare it with 'declare'");
  }
  seen.add(name);
  return findOnPrototype(vm, name);
}

// ── State (R3.1, R3.13) ──────────────────────────────────────────────────────────────────────────────────────

const IGNORE_PATCH = (): void => undefined;

/**
 * R3.1: one state node for each own enumerable key of `initial`, in key order, each behind an own, configurable,
 * enumerable accessor whose setter is one write. Registration announces nothing. The returned writer writes its patch
 * as one write; a key that it did not register raises the usage error before anything is written.
 *
 * R3.13: on an activated view-model the registration is one write that evaluates each registered computed again and
 * announces each one that changed. The state is registered whatever that write's drain does; a failure of the drain
 * goes to the stream-fed route.
 */
export function observable<V extends ComponentVMBase, K extends keyof V & string>(
  vm: V,
  initial: { [P in K]: V[P] },
  equals?: { [P in K]?: Equality<V[P]> },
): StateWriter<{ [P in K]: V[P] }> {
  assertWritable("observable()");
  if (disposalStarted(vm)) return IGNORE_PATCH;
  const values = initial as Readonly<Record<string, unknown>>;
  const equalities = (equals ?? {}) as Readonly<Record<string, Equality<unknown> | undefined>>;
  const keys = Object.keys(values);
  const seen = new Set<string>();
  for (const key of keys) {
    const descriptor = checkName(vm, key, seen);
    if (descriptor !== undefined && (descriptor.get !== undefined || descriptor.set !== undefined)) {
      throw usageError(vm, key, "names an accessor on the prototype chain");
    }
  }
  const state = stateOf(vm);
  const vms = viewModels();
  const nodes = new Map<string, ReactiveNode>();
  for (const key of keys) {
    const node = new ReactiveNode("state", state, key, values[key], equalities[key] ?? Object.is);
    node.publish = () => {
      vms.notify(vm, key);
    };
    const get = (): unknown => readSource(node);
    Object.defineProperty(vm, key, {
      configurable: true,
      enumerable: true,
      get,
      set: (value: unknown): void => {
        write(state, [[node, value]]);
      },
    });
    state.entries.set(key, { kind: "state", node, get });
    nodes.set(key, node);
  }
  installAnnouncements();
  announcements?.registered(vm, keys);
  if (keys.length > 0 && state.activated) {
    noteLateState(state, keys);
    try {
      bumpVersions(state.computeds.map((entry) => entry.invalidation));
    } catch (error) {
      reportStreamFed(error);
    }
  }
  return (patch) => {
    const changes: [ReactiveNode, unknown][] = [];
    for (const [key, value] of Object.entries(patch)) {
      const node = nodes.get(key);
      if (node === undefined) throw new Error(`${state.label}: the writer has no state key '${key}'`);
      changes.push([node, value]);
    }
    write(state, changes);
  };
}

/** One write of the state of a view-model, or of its private values (R6.1). */
function write(state: VMState | null, changes: Iterable<readonly [ReactiveNode, unknown]>): void {
  if (writeSources(changes)) noteWrite(state);
}

// ── Computed (R3.2, R4.3) ────────────────────────────────────────────────────────────────────────────────────

/**
 * R3.2: one computed node per name, in argument order (key order for the second form), over the most-derived getter of
 * the name. Before activation a read calls the getter (R3.10); on an activated view-model each new computed takes its
 * silent baseline at once (R4.3). The equality is `Object.is`, or the given function.
 */
export function computed<V extends ComponentVMBase>(vm: V, ...names: (keyof V & string)[]): void;
// K is inferred from the keys of `equals`, as `observable` infers its keys, so each equality is typed by its property.
// eslint-disable-next-line @typescript-eslint/no-unnecessary-type-parameters
export function computed<V extends ComponentVMBase, K extends keyof V & string>(
  vm: V,
  equals: { readonly [P in K]: Equality<V[P]> },
): void;
export function computed(vm: ComponentVMBase, ...args: unknown[]): void {
  assertWritable("computed()");
  if (disposalStarted(vm)) return;
  const first = args[0];
  const specs: (readonly [string, Equality<unknown>])[] =
    args.length === 1 && typeof first === "object" && first !== null
      ? Object.entries(first as Readonly<Record<string, Equality<unknown> | undefined>>).map(
          ([name, equality]) => [name, equality ?? Object.is] as const,
        )
      : args.map((name) => [String(name), Object.is] as const);
  const seen = new Set<string>();
  const accessors = specs.map(([name]) => {
    const descriptor = checkName(vm, name, seen);
    if (descriptor?.get === undefined) throw usageError(vm, name, "has no getter on the prototype chain");
    return descriptor;
  });
  const state = stateOf(vm);
  const added = specs.map(([name, equality], index) =>
    state.addComputed(name, accessors[index] as PropertyDescriptor, equality),
  );
  if (state.activated) {
    for (const entry of added) {
      entry.node.eagerPublished = true;
      baseline(entry.node);
    }
  }
  installAnnouncements();
  announcements?.registered(vm, [...seen]);
}

// ── Signals and memos (R3.11, R3.4) ──────────────────────────────────────────────────────────────────────────

/** The owner of a signal or memo made after the disposal of its view-model started: released at once (R3.4). */
function releasedOwner(vm: ComponentVMBase): NodeOwner {
  return { disposing: true, label: labelOf(vm), developmentDiagnostics: false };
}

/** The owner of a new signal or memo, its record until the disposal started, and the number in its name. */
function privateOwner(vm: ComponentVMBase): {
  readonly owner: NodeOwner;
  readonly state: VMState | null;
  readonly number: number;
} {
  if (disposalStarted(vm)) return { owner: releasedOwner(vm), state: null, number: 0 };
  const state = stateOf(vm);
  state.privateCount += 1;
  return { owner: state, state, number: state.privateCount };
}

class SignalBox<T> implements Signal<T> {
  readonly #node: ReactiveNode;
  readonly #state: VMState | null;

  constructor(node: ReactiveNode, state: VMState | null) {
    this.#node = node;
    this.#state = state;
  }

  get value(): T {
    return readSource(this.#node) as T;
  }

  set value(value: T) {
    write(this.#state, [[this.#node, value]]);
  }

  peek(): T {
    return this.#node.value as T;
  }
}

class MemoBox<T> implements Memo<T> {
  readonly #node: DerivedNode;
  readonly #invalidation: ReactiveNode;
  readonly #state: VMState | null;

  constructor(node: DerivedNode, invalidation: ReactiveNode, state: VMState | null) {
    this.#node = node;
    this.#invalidation = invalidation;
    this.#state = state;
  }

  get value(): T {
    return this.#read(true);
  }

  peek(): T {
    return this.#read(false);
  }

  invalidate(): void {
    if (bumpVersions([this.#invalidation])) noteWrite(this.#state);
  }

  #read(track: boolean): T {
    const node = this.#node;
    // R3.4, R5.6: a released memo, or one read after Disposed with no last value, is a plain call that memoizes
    // nothing, as a computed before activation is (R3.10). The graph release leaves it its function.
    if (node.owner?.disposing === true && !node.evaluated) {
      return (track ? node.compute(undefined) : untracked(() => node.compute(undefined))) as T;
    }
    return readDerived(node, track) as T;
  }
}

/** R3.11: a private signal. A read of `value` is tracked, an assignment is one write, and `peek()` records nothing. */
export function signal<T>(vm: ComponentVMBase, initial: T, equals?: Equality<T>): Signal<T> {
  assertWritable("signal()");
  const { owner, state, number } = privateOwner(vm);
  const name = `signal#${String(number)}`;
  const node = new ReactiveNode("signal", owner, name, initial, (equals ?? Object.is) as Equality<unknown>);
  state?.keepPrivate(node);
  return new SignalBox<T>(node, state);
}

/**
 * R3.11: a private memo, evaluated lazily when a read finds it dirty. Its function receives the previous value
 * (`undefined` before the first evaluation).
 */
export function memo<T>(vm: ComponentVMBase, fn: (previous: T | undefined) => T, equals?: Equality<T>): Memo<T> {
  assertWritable("memo()");
  const { owner, state, number } = privateOwner(vm);
  const name = `memo#${String(number)}`;
  const invalidation = new ReactiveNode("invalidation", owner, `${name}:invalidate`, 0, Object.is);
  const node = new DerivedNode(
    "memo",
    owner,
    name,
    (previous) => {
      readSource(invalidation);
      return fn(previous as T | undefined);
    },
    (equals ?? Object.is) as Equality<unknown>,
  );
  state?.keepPrivate(node, invalidation);
  return new MemoBox(node, invalidation, state);
}

// ── Invalidation and change scopes (R6.1, R7) ────────────────────────────────────────────────────────────────

/**
 * R6.1: one write of the invalidation nodes of the named registered computeds, always accepted until the view-model
 * publishes Disposed. A name that is not a registered computed of `vm` raises the usage error before anything is
 * written (R3.3).
 */
export function invalidate<V extends ComponentVMBase>(vm: V, ...names: (keyof V & string)[]): void {
  assertWritable("invalidate()");
  const entries = viewModels().stateOf(vm)?.entries;
  const nodes = names.map((name) => {
    const entry = entries?.get(name);
    if (entry?.kind !== "computed") throw usageError(vm, name, "is not a registered computed");
    return entry.invalidation;
  });
  if (bumpVersions(nodes)) noteWrite(viewModels().stateOf(vm));
}

/** R7: runs `fn` as one change; the outermost scope settles and drains once when it exits. */
export function change<R>(_vm: ComponentVMBase, fn: () => R): R {
  return changeScope(fn);
}

// ── Members (R11.1, R11.2) ───────────────────────────────────────────────────────────────────────────────────

/** The services that an owner passes to a member that it creates (R11.2). */
export interface MemberServices {
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
}

/**
 * R11.1: registers `vm` as a member of `owner` and returns it. A member follows the construct, destruct, dispose and
 * activation of its owner, and the tree walks visit it. It gets no parent link and no selection. A forwarding decorator
 * registers on the view-model that it wraps (R3.8). R11.3 lists the refusals, which throw a usage error and register
 * nothing, and R11.4 what a late registration does.
 */
export function member<VM extends ComponentVMBase>(owner: ComponentVMBase, vm: VM): VM;
/**
 * R11.2: creates `new ctor({ ...options, hub, dispatcher })` with the hub and the dispatcher of `owner`, and registers
 * the result as the other form does.
 */
export function member<O extends MemberServices, VM extends ComponentVMBase>(
  owner: ComponentVMBase,
  ctor: new (options: O) => VM,
  options: Omit<O, "hub" | "dispatcher">,
): VM;
export function member(
  owner: ComponentVMBase,
  target: ComponentVMBase | (new (options: MemberServices) => ComponentVMBase),
  options?: object,
): ComponentVMBase {
  assertWritable("member()");
  return untracked(() => {
    const vm = typeof target === "function" ? new target({ ...options, ...servicesOf(owner) }) : target;
    registerMember(identityOf(owner), vm);
    return vm;
  });
}

function servicesOf(owner: ComponentVMBase): MemberServices {
  const identity = identityOf(owner);
  return { hub: identity.hub, dispatcher: identity["_dispatcher"] };
}

// ── Reactions (R12) ──────────────────────────────────────────────────────────────────────────────────────────

/**
 * R12.3: `fn` runs at each construct of `vm`, before Constructed is published, and again when a value that it read
 * changes. It may write, and it may return a cleanup, which runs before the next run and at the stop. Returns the handle
 * that removes the reaction (R12.10), as the two helpers below do.
 */
export function effect(vm: ComponentVMBase, fn: () => void | (() => void)): () => void {
  return addReaction(vm, "effect()", (owner) => new EffectReaction(owner, fn));
}

/**
 * R12.4, R12.5: calls `handler(value, previous)` untracked when the value of `select` changes while `vm` is constructed,
 * or in every status with `alive`.
 */
export function reaction<T>(
  vm: ComponentVMBase,
  select: () => T,
  handler: (value: T, previous: T) => void,
  options: ReactionOptions<T> = {},
): () => void {
  return addReaction(vm, "reaction()", (owner) => new ValueReaction(owner, select, handler, options));
}

/** R12.6: runs `setup` untracked at each construct of `vm`, and releases the resource that it returned at the stop. */
export function whileConstructed(vm: ComponentVMBase, setup: () => OwnedResource | void): () => void {
  return addReaction(vm, "whileConstructed()", (owner) => new WhileConstructedReaction(owner, setup));
}

// ── Keyed resources (R14) ────────────────────────────────────────────────────────────────────────────────────

/**
 * R14.1: an `AsyncResourceVM` member of `owner`, with the hub and the dispatcher of `owner`. Each load calls
 * `options.load` with the value of `key()`, read untracked when the load starts; a throwing `key()` fails that load. A
 * keyed driver follows `key()` and `enabled()` while `owner` is constructed: a key change loads again, a disable cancels
 * a load in flight, and the next enable starts it again (R14.4, R14.6). The first load stays on demand unless `autoLoad`
 * is true. After the disposal of `owner` started, the resource is disposed at once and nothing follows it (R11.4, R12.2).
 */
export function keyedResource<K, T>(owner: ComponentVMBase, options: KeyedResourceOptions<K, T>): AsyncResourceVM<T> {
  assertWritable("keyedResource()");
  return untracked(() => {
    const { key, load, name = `${owner.name}:resource`, retention, cleanupValue } = options;
    let driver: KeyedDriver<K> | null = null;
    const resource = member(owner, new AsyncResourceVM<T>({
      name,
      ...servicesOf(owner),
      loader: (signal) => {
        const startKey = untracked(key);
        driver?.noteLoadKey(startKey);
        return load(startKey, signal);
      },
      ...(retention === undefined ? {} : { retention }),
      ...(cleanupValue === undefined ? {} : { cleanupValue }),
    }));
    addReaction(owner, "keyedResource()", (state) => (driver = new KeyedDriver(state, resource, options)));
    return resource;
  });
}

/**
 * R14.2: a keyed driver, as above, for a resource that exists already: a member of `owner`, or `owner` itself. Its loader
 * reads its own inputs. Returns the handle that removes the driver (R12.10).
 */
export function followKey<K, T>(
  owner: ComponentVMBase,
  resource: AsyncResourceVM<T>,
  options: FollowKeyOptions<K>,
): () => void {
  if (!((resource as unknown) instanceof AsyncResourceVM)) throw new TypeError("followKey() takes an AsyncResourceVM");
  return untracked(() => addReaction(owner, "followKey()", (state) => new KeyedDriver(state, resource, options)));
}

// ── Commands (R10.1) ─────────────────────────────────────────────────────────────────────────────────────────

export interface CommandOptions {
  /** Streams that raise the command, for inputs outside the graph (R10.6). */
  readonly triggers?: readonly Observable<unknown>[];
}

export interface AsyncCommandOptions extends CommandOptions {
  /** Makes `executeAsync()` reject when the command itself cancels the run (spec 04 §10.3). */
  readonly throwOnCancel?: boolean;
}

/** What the three command builders share, as the helpers use them. */
interface Builder<B, P, C> {
  predicate(predicate: P): B;
  triggers(trigger: Observable<unknown>): B;
  build(): C;
}

/**
 * Builds a command and registers it with `own()` on the canonical ownership identity of `vm` in the same call (R10.1).
 * A helper is a library operation: it runs untracked, and it throws inside an evaluation frame (R5.7).
 */
function ownCommand<B extends Builder<B, P, C>, P, C extends { dispose(): void }>(
  vm: ComponentVMBase,
  operation: string,
  start: () => B,
  canExecute: P | undefined,
  options: CommandOptions | undefined,
): C {
  assertWritable(operation);
  return untracked(() => {
    let builder = start();
    if (canExecute !== undefined) builder = builder.predicate(canExecute);
    for (const trigger of options?.triggers ?? []) builder = builder.triggers(trigger);
    const command = builder.build();
    // From the start of the disposal on, the command's own disposal releases its frame.
    if (isTrackedPredicatesEnabled() && !disposalStarted(vm)) ownCommandFrame(command, stateOf(identityOf(vm)));
    return vm["own"](command);
  });
}

/**
 * R10.1: a `RelayCommand` that `vm` owns, with a tracked predicate (R10.2). Its task is no change scope: the writes of
 * the task settle as they happen (R10.6).
 */
export function relayCommand(
  vm: ComponentVMBase,
  task: () => void,
  canExecute?: () => boolean,
  options?: CommandOptions,
): RelayCommand {
  return ownCommand(vm, "relayCommand()", () => RelayCommand.builder().task(task), canExecute, options);
}

/** R10.1: a `RelayCommandOf` that `vm` owns. Its dependency set is the union of its reads since its last raise (R10.2). */
export function relayCommandOf<T>(
  vm: ComponentVMBase,
  task: (parameter: T) => void,
  canExecute?: (parameter: T) => boolean,
  options?: CommandOptions,
): RelayCommandOf<T> {
  return ownCommand(vm, "relayCommandOf()", () => RelayCommandOf.builder(task), canExecute, options);
}

/** R10.1: an `AsyncRelayCommand` that `vm` owns, with a tracked predicate (R10.2). */
export function asyncRelayCommand(
  vm: ComponentVMBase,
  task: AsyncTask,
  canExecute?: () => boolean,
  options?: AsyncCommandOptions,
): AsyncRelayCommand {
  const start = (): ReturnType<typeof AsyncRelayCommand.builder> => {
    const builder = AsyncRelayCommand.builder().task(task);
    return options?.throwOnCancel === undefined ? builder : builder.throwOnCancel(options.throwOnCancel);
  };
  return ownCommand(vm, "asyncRelayCommand()", start, canExecute, options);
}
