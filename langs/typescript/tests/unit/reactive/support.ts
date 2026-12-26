/**
 * Test support for the reactive graph core: a minimal view-model that owns graph nodes, the graph-level constructors
 * of a state, a computed, a memo and an invalidation, and stub frames for a command and an effect.
 */
import { ComponentVM, ConstructionStatus, MessageHub, PropertyChangedMessage, RxDispatcher } from "../../../src/index.js";
import type { Equality } from "../../../src/reactive/equality.js";
import {
  baseline,
  DerivedNode,
  Frame,
  nextIndex,
  type NodeOwner,
  type QueueEntry,
  ReactiveNode,
  readDerived,
  readSource,
  releaseConsumer,
  runFrame,
  untracked,
  writeSources,
} from "../../../src/reactive/graph.js";
import { Reaction, type ReactionOwner } from "../../../src/reactive/reaction.js";

/**
 * A view-model that owns graph nodes. Its owner is disposing once it has published Disposed. `developmentDiagnostics`
 * is the owner's switch (R19.11).
 */
export class TestVM extends ComponentVM {
  readonly owner: NodeOwner;
  readonly messageHub: MessageHub;
  /** The computed nodes in registration order; activation baselines them. */
  readonly computeds: DerivedNode[] = [];

  constructor(
    name: string,
    hub: MessageHub = new MessageHub(),
    developmentDiagnostics = true,
  ) {
    super({ name, hub, dispatcher: RxDispatcher.immediate() });
    this.messageHub = hub;
    // Untracked: graph code reads `disposing`, and `status` is a native node while native tracking is on (R15.1).
    const status = (): ConstructionStatus => untracked(() => this.status);
    this.owner = {
      get disposing(): boolean {
        return status() === ConstructionStatus.Disposed;
      },
      label: `TestVM(${name})`,
      developmentDiagnostics,
    };
  }

  /** Announces `name` through the helper: the hub message, then the VM-local name (R8.3). */
  announce(name: string): void {
    this._notifyPropertyChanged(name);
  }
}

/** A published state node of `vm`. Its publish callback is the helper (R3.1, R8.3). */
export function stateNode(
  vm: TestVM,
  name: string,
  initial: unknown,
  equals: Equality<unknown> = Object.is,
): ReactiveNode {
  const node = new ReactiveNode("state", vm.owner, name, initial, equals);
  node.publish = () => {
    vm.announce(name);
  };
  return node;
}

/** A computed or a memo: its node and the invalidation node that it reads first (R3.2, R3.10, R3.11). */
export interface Derived {
  readonly node: DerivedNode;
  readonly invalidation: ReactiveNode;
}

/** A published computed of `vm` (R3.2): it reads its invalidation node first, and its changes are announced. */
export function computedNode(
  vm: TestVM,
  name: string,
  fn: () => unknown,
  equals: Equality<unknown> = Object.is,
): Derived {
  const invalidation = new ReactiveNode("invalidation", vm.owner, `${name}:invalidate`, 0, Object.is);
  const node = new DerivedNode(
    "computed",
    vm.owner,
    name,
    () => {
      readSource(invalidation);
      return fn();
    },
    equals,
  );
  node.publish = () => {
    vm.announce(name);
  };
  vm.computeds.push(node);
  return { node, invalidation };
}

/** A private memo of `vm` (R3.11): an invalidation node and a derived node that is never announced. */
export function memoNode(
  vm: TestVM,
  fn: (previous: unknown) => unknown,
  equals: Equality<unknown> = Object.is,
): Derived {
  const invalidation = new ReactiveNode("invalidation", vm.owner, "memo:invalidate", 0, Object.is);
  const node = new DerivedNode(
    "memo",
    vm.owner,
    "memo",
    (previous) => {
      readSource(invalidation);
      return fn(previous);
    },
    equals,
  );
  return { node, invalidation };
}

/** A tracked read: a source node, or a derived node that is brought up to date (R5.1, R5.4). */
export function read(node: ReactiveNode): unknown {
  return node instanceof DerivedNode ? readDerived(node) : readSource(node);
}

/** An untracked read: records nothing in the running frame (R5.5). */
export function peek(node: ReactiveNode): unknown {
  return node instanceof DerivedNode ? readDerived(node, false) : node.value;
}

/** One write of a state node (R6.1). Returns true when the write is accepted. */
export function write(node: ReactiveNode, value: unknown): boolean {
  return writeSources([[node, value]]);
}

/** Activates `vm`'s computeds: each is published and baselined silently (R4.1, activation of phase 2 at graph level). */
export function activateForTest(vm: TestVM): void {
  for (const node of vm.computeds) {
    node.eagerPublished = true;
    baseline(node);
  }
}

/** A → B, A → C, B + C → D of `vm`, activated. The evaluations are recorded in order. */
export function diamond(vm: TestVM, evaluations: string[]): { a: ReactiveNode; b: Derived; c: Derived; d: Derived } {
  const a = stateNode(vm, "a", 1);
  const b = computedNode(vm, "b", () => {
    evaluations.push("b");
    return (read(a) as number) + 1;
  });
  const c = computedNode(vm, "c", () => {
    evaluations.push("c");
    return (read(a) as number) * 10;
  });
  const d = computedNode(vm, "d", () => {
    evaluations.push("d");
    return `${String(read(b.node))}:${String(read(c.node))}`;
  });
  activateForTest(vm);
  return { a, b, c, d };
}

/** The stub command predicate: a frame that reads through `runFrame` and raises once when a settle changes a read. */
export class StubCommand extends Frame {
  readonly frameKind = "command";
  readonly index = nextIndex();

  constructor(
    readonly owner: NodeOwner,
    private readonly predicate: () => boolean,
    private readonly onRaise: () => void = () => undefined,
  ) {
    super();
  }

  /** Evaluates the predicate as an evaluation frame (R10.2 at graph level). */
  canExecute(): boolean {
    return runFrame(this, this.predicate, { evaluation: true });
  }

  /** One raise entry, then the command's dependency set is cleared (R6.6 b, R10.3). */
  affected(): QueueEntry {
    releaseConsumer(this);
    return {
      kind: "raise",
      owner: this.owner,
      key: `${this.owner.label}:command#${String(this.index)}`,
      identity: this,
      run: this.onRaise,
    };
  }
}

/** `owner` as the owner of a reaction whose view-model never pauses it. */
function reactionOwner(owner: NodeOwner): ReactionOwner {
  return {
    get disposing() {
      return owner.disposing;
    },
    label: owner.label,
    developmentDiagnostics: owner.developmentDiagnostics,
    paused: false,
    reactionsClosed: false,
    forgetReaction: () => undefined,
  };
}

/** The stub effect: a reaction of no view-model whose body reads and writes through `runFrame` (R9.2). */
export class StubEffect extends Reaction {
  constructor(
    owner: NodeOwner,
    private readonly fn: () => void,
  ) {
    super(reactionOwner(owner), "effect");
  }

  protected onStart(): void {
    runFrame(this, this.fn, { evaluation: false });
  }

  protected onRun(): void {
    this.onStart();
  }

  protected onStop(): void {
    // Nothing to clean up.
  }

  protected dropFunctions(): void {
    // The tests keep the function.
  }
}

/** The hub messages and the VM-local names of `vm`, in delivery order: `hub:<sender>.<name>` and `local:<vm>.<name>`. */
export function recordDeliveries(vm: TestVM): string[] {
  const events: string[] = [];
  vm.messageHub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage) {
      events.push(`hub:${message.senderName}.${message.propertyName}`);
    }
  });
  vm.propertyChanged.subscribe((name) => {
    events.push(`local:${vm.name}.${name}`);
  });
  return events;
}

/** The names of the hub messages of `vm`, in delivery order. */
export function hubNames(vm: TestVM): string[] {
  const names: string[] = [];
  vm.messageHub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage) names.push(`${message.senderName}.${message.propertyName}`);
  });
  return names;
}

/** Waits one zero-delay timer, so the rxjs stream-fed reports that a test made have arrived. */
export function tick(): Promise<void> {
  return new Promise((resolve) => {
    setTimeout(resolve, 0);
  });
}
