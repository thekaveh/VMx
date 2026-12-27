/**
 * The registered reactive state of one view-model or forwarding decorator (internal): its registered names and nodes
 * (R3.1, R3.2), the reads of its computeds (R3.9, R3.10, R5.6), its part of an activation (R3.12, R4.1 step 3), and the
 * weak list of the decorators that follow it (R3.8). It is the `NodeOwner` of its nodes (R19.11).
 *
 * A view-model holds its record in a private field, made at its first registration. A decorator has its own names,
 * label and activation flag; its disposal, its Disposed state and its development switch follow its identity. The
 * reactions (R12) are on the record of the identity (R3.8). The graph release (R17.1) empties the record, and from
 * there it does not refer to the view-model, so a node that another view-model still keeps does not either.
 */
import type { ComponentVMBase } from "../components/componentVMBase.js";
import { identityOf, viewModels } from "./activation.js";
import { noteActivation, noteRead } from "./checks.js";
import { hubDevelopmentDiagnostics } from "./diagnostics.js";
import type { Equality } from "./equality.js";
import { ReactiveCycleError } from "./errors.js";
import {
  baseline,
  DerivedNode,
  forgetFrame,
  type Frame,
  outsideProbe,
  ReactiveNode,
  readDerived,
  readSource,
  releaseNode,
} from "./graph.js";
import type { Reaction, ReactionOwner } from "./reaction.js";
import { installSequences } from "./sequences.js";

/** A registered state key (R3.1). */
export interface StateEntry {
  readonly kind: "state";
  readonly node: ReactiveNode;
  /** The getter of the installed accessor, which the shadowing check looks for (R3.12). */
  readonly get: () => unknown;
}

/** A registered computed (R3.2). */
export interface ComputedEntry {
  readonly kind: "computed";
  readonly name: string;
  readonly node: DerivedNode;
  /** Bumped by `invalidate(name)`; the node and every plain read of the getter read it (R3.10, R6.1). */
  readonly invalidation: ReactiveNode;
  /** The most-derived getter, called with the view-model as `this` (R3.2). */
  readonly getter: () => unknown;
  /** The getter of the installed accessor (R3.12). */
  readonly get: () => unknown;
  /** Nesting of the plain getter: a re-entry is a cycle (R3.10, R16.8). */
  plainDepth: number;
}

/** `<Class>(<name>)`: the class of the instance and the name it was given (R19.11, R9.6). */
export function labelOf(vm: ComponentVMBase): string {
  const className = (vm.constructor as { readonly name?: string }).name ?? "?";
  return `${className}(${viewModels().nameOf(vm)})`;
}

/** The registered names and nodes of one view-model or forwarding decorator. */
export class VMState implements ReactionOwner {
  /** The registered names, state and computed, in registration order (R3.3). */
  readonly entries = new Map<string, StateEntry | ComputedEntry>();
  /** The registered computeds in index order (R3.5, R4.1 step 3). */
  readonly computeds: ComputedEntry[] = [];
  /** The signals and memos made so far, which number their names. */
  privateCount = 0;
  /** The registered reactions in index order (R3.5, R12). */
  reactions: Reaction[] = [];
  paused = false;
  /** The reactions of a construct start now, before Constructed is published (R13.1 step 5). */
  starting = false;
  /** The decorators that registered on this identity, held weakly in join order (R3.8). */
  decorators: WeakRef<ComponentVMBase>[] = [];
  /** The frames of the live helper commands of this identity, which its graph release forgets (R10.9, R17.1). */
  readonly framesToForget = new Set<Frame>();
  #label: string | null = null;
  #developmentDiagnostics: boolean | null = null;
  /** The nodes of the signals and memos (R3.6), weakly: one that nothing else holds has no edge to release. */
  #privateNodes: WeakRef<ReactiveNode>[] = [];
  #privateLimit = 64;
  /** Null once the graph is released. */
  #vm: ComponentVMBase | null;
  #identity: ComponentVMBase | null;
  /** The activation flag that the graph release found. */
  #wasActivated = false;

  constructor(
    vm: ComponentVMBase,
    /** The canonical ownership identity: the view-model itself, or the view-model that a decorator wraps. */
    identity: ComponentVMBase,
  ) {
    this.#vm = vm;
    this.#identity = identity;
  }

  /** The view-model of the record, until its graph release. */
  get vm(): ComponentVMBase {
    if (this.#vm === null) throw new Error(`${this.label}: the registered state is released`);
    return this.#vm;
  }

  /** Disposed is published by the identity (R5.6, R6.2, R9.5). */
  get disposing(): boolean {
    return this.#identity === null || viewModels().isDisposed(this.#identity);
  }

  /** The disposal started (R13.3 step 1). */
  get reactionsClosed(): boolean {
    return this.#identity === null || viewModels().isDisposalStarted(this.#identity);
  }

  /** The view-model that `explain` names (R19.4), until the graph release. */
  get target(): ComponentVMBase | null {
    return this.#vm;
  }

  get label(): string {
    return (this.#label ??= labelOf(this.vm));
  }

  /**
   * R19.11: the switch of the identity's hub, a `MessageHub`'s own option. Any other hub takes the Node default.
   * The override of R19.13 decides above it (`developmentDiagnosticsFor`).
   */
  get developmentDiagnostics(): boolean {
    if (this.#developmentDiagnostics === null && this.#identity !== null) {
      this.#developmentDiagnostics = hubDevelopmentDiagnostics(viewModels().hubOf(this.#identity));
    }
    return this.#developmentDiagnostics ?? false;
  }

  get activated(): boolean {
    return this.#vm === null ? this.#wasActivated : viewModels().isActivated(this.#vm);
  }

  /**
   * A live decorator of this identity is not activated: the identity's next trigger activates it (R3.8). A decorator
   * that joins an activated identity waits for that trigger, as one never activates inside its own constructor (R4.5),
   * and one whose activation failed is tried again at each trigger (R3.12).
   */
  get pendingDecorators(): boolean {
    const vms = viewModels();
    return this.decorators.some((ref) => {
      const decorator = ref.deref();
      return decorator !== undefined && !vms.isActivated(decorator);
    });
  }

  /** R3.8: `decorator` registered on this identity; the released decorators leave the list. */
  addDecorator(decorator: ComponentVMBase): void {
    this.decorators = this.decorators.filter((ref) => ref.deref() !== undefined);
    this.decorators.push(new WeakRef(decorator));
  }

  /** The live decorators in join order, for a cascade; the released ones leave the list (R3.8). */
  takeDecorators(): ComponentVMBase[] {
    const live: ComponentVMBase[] = [];
    const refs: WeakRef<ComponentVMBase>[] = [];
    for (const ref of this.decorators) {
      const decorator = ref.deref();
      if (decorator === undefined) continue;
      live.push(decorator);
      refs.push(ref);
    }
    this.decorators = refs;
    return live;
  }

  /** R3.12, R4.1 step 1: each registered name's own property must still be the accessor that registration installed. */
  checkShadowing(): void {
    for (const [name, entry] of this.entries) {
      if (Object.getOwnPropertyDescriptor(this.vm, name)?.get !== entry.get) {
        throw new Error(`${this.label}: '${name}' is shadowed by a class field; declare it with 'declare'`);
      }
    }
  }

  /** From activation on, a read of a registered computed is memoized, and its changes are announced (R3.9, R6.4 i). */
  markEager(): void {
    for (const entry of this.computeds) entry.node.eagerPublished = true;
  }

  /**
   * R4.1 step 3: the baselines in index order, each in its own evaluation frame. One that an earlier baseline brought
   * up to date is not evaluated again; a failing one leaves an error node with no report and no announcement (R16.3).
   * Step 4: the start of the alive reactions, which only evaluates their selects (R12.5). Step 5: the check of the
   * unpublished getters is queued (R19.2).
   */
  finishActivation(): void {
    outsideProbe(() => {
      for (const entry of this.computeds) baseline(entry.node);
      for (const reaction of [...this.reactions]) if (reaction.alive) reaction.start();
    });
    noteActivation(this);
  }

  /** Takes a removed reaction off the list (R12.10). */
  forgetReaction(reaction: Reaction): void {
    this.reactions = this.reactions.filter((other) => other !== reaction);
  }

  /** Keeps the nodes of a signal or a memo for the graph release. The list drops the collected ones as it grows. */
  keepPrivate(...nodes: ReactiveNode[]): void {
    if (this.#privateNodes.length >= this.#privateLimit) {
      this.#privateNodes = this.#privateNodes.filter((ref) => ref.deref() !== undefined);
      this.#privateLimit = Math.max(64, this.#privateNodes.length * 2);
    }
    for (const node of nodes) this.#privateNodes.push(new WeakRef(node));
  }

  /**
   * The graph release (R13.3 step 7, R17.1): no edge to or from the nodes and frames of the view-model remains, and
   * their functions are dropped. The nodes keep their last values. The decorators that follow it release theirs.
   */
  release(): void {
    if (this.#vm === null) return;
    this.#wasActivated = this.activated;
    this.#label ??= labelOf(this.#vm);
    for (const reaction of [...this.reactions].reverse()) reaction.remove();
    for (const frame of this.framesToForget) forgetFrame(frame);
    this.framesToForget.clear();
    for (const entry of this.entries.values()) {
      releaseNode(entry.node);
      if (entry.kind === "computed") releaseNode(entry.invalidation);
    }
    for (const ref of this.#privateNodes.splice(0)) {
      const node = ref.deref();
      if (node !== undefined) releaseNode(node);
    }
    this.entries.clear();
    this.computeds.length = 0;
    const decorators = this.takeDecorators();
    this.decorators = [];
    for (const decorator of decorators) viewModels().stateOf(decorator)?.release();
    this.#vm = null;
    this.#identity = null;
  }

  /**
   * Registers the computed `name` over `accessor`, the most-derived accessor of the name on the prototype chain, which
   * has a getter (R3.2). Validation is the caller's.
   */
  addComputed(name: string, accessor: PropertyDescriptor, equals: Equality<unknown>): ComputedEntry {
    const vm = this.vm;
    const vms = viewModels();
    // The accessor's functions are called with the view-model as `this`.
    // eslint-disable-next-line @typescript-eslint/unbound-method
    const { get: getter, set: setter } = accessor;
    const invalidation = new ReactiveNode("invalidation", this, `${name}:invalidate`, 0, Object.is);
    const bound = (): unknown => getter?.call(vm);
    const node = new DerivedNode(
      "computed",
      this,
      name,
      () => {
        readSource(invalidation);
        return bound();
      },
      equals,
    );
    node.publish = () => {
      vms.notify(vm, name);
    };
    const entry: ComputedEntry = {
      kind: "computed",
      name,
      node,
      invalidation,
      getter: bound,
      get: () => this.readComputed(entry),
      plainDepth: 0,
    };
    const descriptor: PropertyDescriptor = { configurable: true, enumerable: false, get: entry.get };
    // R3.2: an assignment reaches the setter that the name resolved to, unchanged.
    if (setter !== undefined) {
      descriptor.set = (value: unknown): void => {
        setter.call(vm, value);
      };
    }
    Object.defineProperty(vm, name, descriptor);
    this.entries.set(name, entry);
    this.computeds.push(entry);
    return entry;
  }

  /**
   * A read of a registered computed. Activated: through its node (R3.9); after Disposed, its last outcome, recording
   * nothing (R5.6). Before activation, and after Disposed for a node that was never evaluated: a plain call of the
   * getter in the caller's frame, which also reads the invalidation node (R3.10, R5.6).
   */
  readComputed(entry: ComputedEntry): unknown {
    const node = entry.node;
    if (this.activated && (node.evaluated || !this.disposing)) {
      const value = readDerived(node);
      noteRead(this, entry);
      return value;
    }
    readSource(entry.invalidation);
    if (entry.plainDepth > 0) {
      throw new ReactiveCycleError(`${this.label}.${entry.name} was read during its own evaluation`);
    }
    entry.plainDepth += 1;
    try {
      return entry.getter();
    } finally {
      entry.plainDepth -= 1;
    }
  }
}

/** The registered state of `vm`, made at the first call. A decorator joins its identity's list (R3.8). */
export function stateOf(vm: ComponentVMBase): VMState {
  const vms = viewModels();
  let state = vms.stateOf(vm);
  if (state === null) {
    installSequences();
    const identity = identityOf(vm);
    state = new VMState(vm, identity);
    vms.setState(vm, state);
    if (identity !== vm) stateOf(identity).addDecorator(vm);
  }
  return state;
}
