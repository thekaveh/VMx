// Members registered with an owner (phase 5, #2142): `member()` and its creating form, the refusals and the containers
// that refuse an owned view-model (R11.1 to R11.3), late registration (R11.4), removal at disposal (R11.5), the member
// walks of construct and destruct (R13.1 step 4, R13.2 step 4), the dispose order (R13.3 step 3), the member part of
// activation (R4.1 step 2, R4.2 c, d) and the tree walks (R11.6). It ports the prototype cases of `members.test.ts`, the
// R11.5 case of `fix-r2.test.ts`, `activation.test.ts` "(c, d)", the `member()` part of `errors.test.ts` L50 and
// `tracking.test.ts` L56. The effect of the prototype's sequence cases is in the tests of #2147.
import { describe, expect, it } from "vitest";
import {
  AggregateVM1,
  AggregateVM2,
  BatchAttachRejectionReason,
  childrenOf,
  ComponentVM,
  type ComponentVMBase,
  ComponentVMOf,
  CompositeVM,
  ConstructionStatus as S,
  ConstructionStatusChangedMessage,
  ExpandableState,
  find,
  ForwardingComponentVM,
  GroupVM,
  HierarchicalVM,
  type IDispatcher,
  type IMessageHub,
  walk,
  walkExpanded,
} from "../../../src/index.js";
import { declareCapabilities } from "../../../src/capabilities/registry.js";
import { memberOwnerOf } from "../../../src/components/memberOwners.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { computed, member, observable } from "../../../src/reactive/helpers.js";
import { ManualDispatcher } from "../../../src/testing/index.js";
import { base, type Services, services, thrownBy, watch } from "./vmSupport.js";

type Step = (() => void) | null;

interface LeafOptions {
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
  readonly name: string;
  readonly log?: string[];
  readonly background?: boolean;
}

/** A view-model that logs its hooks as `<name>.construct`, and so on, and runs an optional step inside each. */
class Leaf extends ComponentVM {
  whileConstructing: Step = null;
  whileDestructing: Step = null;
  whileDisposing: Step = null;
  readonly #log: string[];

  constructor({ log = [], ...options }: LeafOptions) {
    super(options);
    this.#log = log;
  }

  get dispatcherForTest(): IDispatcher {
    return this._dispatcher;
  }

  /** The child-transition helper, for a hook step. */
  transition(children: ComponentVMBase[], construct: boolean): void {
    this._transitionChildren(children, construct);
  }

  /** The member-disposal helper. */
  hold<VM extends ComponentVMBase>(vm: VM): VM {
    return this.ownMember(vm);
  }

  protected override _onConstruct(): void {
    this.#log.push(`${this.name}.construct`);
    this.whileConstructing?.();
  }

  protected override _onDestruct(): void {
    this.#log.push(`${this.name}.destruct`);
    this.whileDestructing?.();
  }

  protected override _onDispose(): void {
    this.#log.push(`${this.name}.dispose`);
    this.whileDisposing?.();
  }
}

class Node extends HierarchicalVM<string, Node> {
  constructor(s: Services, model: string, factory: (parent: Node) => Iterable<Node> = () => []) {
    super({ ...base(s, model), model, childrenFactory: factory });
  }
}

function boom(name: string): () => void {
  return () => {
    throw new Error(`${name} failed`);
  };
}

/** Services, one shared hook log, and a factory of leaves on them. */
function setup(dispatcher?: IDispatcher) {
  const s = dispatcher === undefined ? services() : { ...services(), dispatcher };
  const log: string[] = [];
  return {
    s,
    log,
    leaf: (name: string, options: { readonly background?: boolean } = {}) => new Leaf({ ...s, name, log, ...options }),
    take: () => log.splice(0),
  };
}

/** The statuses that the hub delivered, as `<name>:<status>`. */
function statuses(s: Services): string[] {
  const seen: string[] = [];
  s.hub.messages.subscribe((message) => {
    if (message instanceof ConstructionStatusChangedMessage) seen.push(`${message.senderName}:${S[message.status]}`);
  });
  return seen;
}

function names(vms: Iterable<ComponentVMBase>): string[] {
  return [...vms].map((vm) => vm.name);
}

/** Runs the background hooks and their foreground completions until nothing is queued. */
function pump(dispatcher: ManualDispatcher): void {
  while (dispatcher.queuedCount > 0) dispatcher.flushAll();
}

describe("R11.1, R11.2 registration and injection", () => {
  it("creates a member with the owner's hub and dispatcher, and registers it", () => {
    const dispatcher = new ManualDispatcher();
    const { s, leaf } = setup(dispatcher);
    const owner = leaf("O");
    const created = member(owner, Leaf, { name: "M" });
    expect(created).toBeInstanceOf(Leaf);
    expect(created.hub).toBe(s.hub);
    expect(created.dispatcherForTest).toBe(dispatcher);
    expect(memberOwnerOf(created)).toBe(owner);
    // @ts-expect-error -- the owner passes the hub
    expect(member(owner, Leaf, { name: "N", hub: services().hub }).hub).toBe(s.hub);
    // @ts-expect-error -- the owner passes the dispatcher
    expect(member(owner, Leaf, { name: "P", dispatcher: s.dispatcher }).dispatcherForTest).toBe(dispatcher);
  });

  it("returns the member, also when it is registered again", () => {
    const { leaf } = setup();
    const owner = leaf("O");
    const first = leaf("M");
    expect(member(owner, first)).toBe(first);
    expect(member(owner, first)).toBe(first);
    expect(names(walk(owner))).toEqual(["O", "M"]);
    // A repeat is no late registration: it does not construct a member that was destructed on its own.
    owner.construct();
    first.destruct();
    member(owner, first);
    expect(first.status).toBe(S.Destructed);
  });

  it("throws inside an evaluation frame and registers nothing (R5.7)", () => {
    const { s, leaf } = setup();
    const owner = leaf("O");
    const candidate = leaf("M");
    let created = 0;
    class Counted extends Leaf {
      constructor(options: LeafOptions) {
        super(options);
        created += 1;
      }
    }
    expect(thrownBy(() => watch(s, () => member(owner, candidate)).vm.value)).toBeInstanceOf(ReactiveWriteError);
    expect(thrownBy(() => watch(s, () => member(owner, Counted, { name: "N" })).vm.value)).toBeInstanceOf(
      ReactiveWriteError,
    );
    expect(memberOwnerOf(candidate)).toBeNull();
    expect(created).toBe(0);
    expect(names(walk(owner))).toEqual(["O"]);
  });

  it("registers on the view-model that a forwarding decorator wraps, by ownership identity (R3.8)", () => {
    const { s, leaf } = setup();
    const inner = leaf("I");
    const decorator = new ForwardingComponentVM(inner as never);
    const created = member(decorator, Leaf, { name: "M" });
    expect(memberOwnerOf(created)).toBe(inner);
    expect(created.hub).toBe(s.hub);
    expect(() => member(inner, decorator)).toThrow(/its own member/);

    const owner = leaf("O");
    const wrapped = leaf("W");
    const face = new ForwardingComponentVM(wrapped as never);
    member(owner, face);
    expect(memberOwnerOf(wrapped)).toBe(owner);
    expect(member(owner, wrapped)).toBe(wrapped);
    expect([...childrenOf(owner)]).toEqual([face]);
    owner.construct();
    expect(wrapped.status).toBe(S.Constructed);
    wrapped.dispose();
    expect([...childrenOf(owner)]).toEqual([]);
  });

  it("gives an owner a computed that follows its member's computed (R5.4)", () => {
    const s = services();
    class Child extends ComponentVM {
      declare page: string;

      constructor(options: { hub: IMessageHub; dispatcher: IDispatcher }) {
        super({ name: "child", ...options });
        observable(this, { page: "home" });
        computed(this, "label");
      }

      get label(): string {
        return this.page.toUpperCase();
      }
    }
    class Owner extends ComponentVM {
      readonly child = member(this, Child, {});

      constructor() {
        super(base(s, "owner"));
        computed(this, "summary");
      }

      get summary(): string {
        return `${this.child.label}!`;
      }
    }
    const owner = new Owner();
    const changed: string[] = [];
    owner.propertyChanged.subscribe((name) => changed.push(`${name}=${owner.summary}`));
    owner.child.page = "settings";
    owner.child.page = "SETTINGS"; // the member's computed does not change
    expect(changed).toEqual(["summary=SETTINGS!"]);
  });
});

describe("R11.3 refusals", () => {
  it("each one throws and registers nothing", () => {
    const { s, leaf } = setup();
    const top = leaf("T");
    const owner = member(top, leaf("O"));
    const first = member(owner, leaf("M1"));
    const other = leaf("other");
    const held = other.hold(leaf("held"));
    const composite = new CompositeVM<ComponentVMBase>(base(s, "C"));
    const child = leaf("child");
    composite.add(child);
    const root = new Node(s, "root");
    const node = new Node(s, "node");
    root.addChild(node);

    expect(() => member(owner, owner)).toThrow(/its own member/);
    expect(() => member(owner, new ForwardingComponentVM(owner as never))).toThrow(/its own member/);
    expect(() => member(other, first)).toThrow(/already has an owner/);
    expect(() => member(owner, held)).toThrow(/already has an owner/);
    expect(() => member(owner, child)).toThrow(/container parent/);
    expect(() => member(owner, node)).toThrow(/container parent/);
    expect(() => member(owner, top)).toThrow(/owner cycle/);
    expect(() => member(first, top)).toThrow(/owner cycle/);

    expect(names(walk(top))).toEqual(["T", "O", "M1"]);
    expect(names(walk(other))).toEqual(["other"]);
    expect(memberOwnerOf(held)).toBe(other);
    for (const refused of [top, child, node]) expect(memberOwnerOf(refused)).toBeNull();
  });

  it("refuses a container that holds the owner at any depth, for ownMember too", () => {
    const { s, leaf } = setup();
    const outer = new CompositeVM<ComponentVMBase>(base(s, "outer"));
    const inner = new CompositeVM<ComponentVMBase>(base(s, "inner"));
    const contained = leaf("contained");
    outer.add(inner);
    inner.add(contained);
    expect(() => member(contained, outer)).toThrow(/owner cycle/);
    const leaf2 = member(contained, leaf("deeper"));
    expect(() => member(leaf2, outer)).toThrow(/owner cycle/);

    const root = new Node(s, "root");
    const node = new Node(s, "node");
    const deep = new Node(s, "deep");
    root.addChild(node);
    node.addChild(deep);
    expect(() => member(deep, root)).toThrow(/owner cycle/);
    expect(() => deep["ownMember"](root)).toThrow(/ownership cycle/);
    expect(memberOwnerOf(root)).toBeNull();
    expect(names(childrenOf(contained))).toEqual(["deeper"]);
  });

  it("checks in one order: a repeat, the owner's disposal, the member's disposal, then the owner links", () => {
    const { leaf } = setup();
    const owner = leaf("O");
    const other = leaf("other");
    const first = member(owner, leaf("M1"));
    const owned = member(other, leaf("owned"));
    first.whileDisposing = () => {
      // The owner's disposal started: it disposes a view-model that another owner has, before it looks at the owner.
      expect(member(owner, owned)).toBe(owned);
    };
    owner.dispose();
    expect(owned.status).toBe(S.Disposed);
    // A disposed view-model registers nothing, although it would be refused.
    const child = leaf("child");
    const container = new CompositeVM<ComponentVMBase>(base(services(), "C"));
    container.add(child);
    child.dispose();
    expect(member(other, child)).toBe(child);
    expect(names(walk(other))).toEqual(["other"]);
  });

  it("CompositeVM and GroupVM refuse an owned view-model before they change anything", () => {
    const { s, leaf } = setup();
    const owner = leaf("O");
    const owned = [member(owner, leaf("M")), owner.hold(leaf("held"))];
    const composite = new CompositeVM<ComponentVMBase>(base(s, "C"));
    const group = new GroupVM<ComponentVMBase>(base(s, "G"));
    for (const container of [composite, group]) {
      container.add(leaf("X"));
      let events = 0;
      container.collectionChanged.subscribe(() => {
        events += 1;
      });
      for (const vm of owned) {
        expect(() => container.add(vm)).toThrow(/member of another view-model/);
        expect(() => container.insert(0, vm)).toThrow(/member of another view-model/);
        expect(() => container.setAt(0, vm)).toThrow(/member of another view-model/);
        expect(vm._parent).toBeNull();
        expect(memberOwnerOf(vm)).toBe(owner);
        expect(vm._ownershipInProgress).toBe(false);
      }
      expect(events).toBe(0);
      expect(names(container)).toEqual(["X"]);
    }
  });

  it("a population with an owned view-model fails the construct and leaves the member alone", () => {
    const { s, leaf } = setup();
    const owner = leaf("O");
    const vm = member(owner, leaf("M"));
    const children = () => [leaf("fresh"), vm] as ComponentVMBase[];
    const containers = [
      CompositeVM.builder<ComponentVMBase>().name("C").services(s.hub, s.dispatcher).children(children).build(),
      GroupVM.builder<ComponentVMBase>().name("G").services(s.hub, s.dispatcher).children(children).build(),
      new AggregateVM1<ComponentVMBase>({ ...base(s, "A"), factory1: () => vm }),
    ];
    for (const container of containers) {
      expect(() => container.construct(), container.name).toThrow(/member of another view-model|already owned/);
      expect(container.status).toBe(S.Destructed);
      expect(names(childrenOf(container))).toEqual([]);
    }
    expect(vm.status).toBe(S.Destructed);
    expect(memberOwnerOf(vm)).toBe(owner);
  });

  it("a hierarchical node refuses an owned child, also from its factory", () => {
    const { s, leaf } = setup();
    const owner = leaf("O");
    const vm = member(owner, new Node(s, "m"));
    const root = new Node(s, "root");
    let changes = 0;
    s.hub.messages.subscribe(() => {
      changes += 1;
    });
    expect(() => root.addChild(vm)).toThrow(/member of another view-model/);
    expect(() => root.reparentChild(vm)).toThrow(/member of another view-model/);
    expect(changes).toBe(0);
    expect(root.isChildrenMaterialized).toBe(false);
    const batch = root.attachMany([vm], { keyOf: (n) => n.model, parentKeyOf: () => null });
    expect(batch.added).toEqual([]);
    expect(batch.rejections.map(({ reason }) => reason)).toEqual([BatchAttachRejectionReason.AttachmentFailed]);
    const lazy = new Node(s, "lazy", () => [vm]);
    expect(() => lazy.children).toThrow(/member of another view-model/);
    expect(vm.parent).toBeNull();
    expect(memberOwnerOf(vm)).toBe(owner);
  });
});

describe("R13.1 step 4, R13.2 step 4, R13.3 step 3 the sequences", () => {
  it("construct, destruct and reconstruct run the members around the owner's hooks", () => {
    const { s, leaf, take } = setup();
    const seen = statuses(s);
    const owner = leaf("O");
    member(owner, leaf("M1"));
    member(owner, leaf("M2"));
    owner.construct();
    expect(take()).toEqual(["O.construct", "M1.construct", "M2.construct"]);
    expect(seen.filter((name) => name.endsWith(":Constructed"))).toEqual([
      "M1:Constructed",
      "M2:Constructed",
      "O:Constructed",
    ]);
    owner.destruct();
    expect(take()).toEqual(["M2.destruct", "M1.destruct", "O.destruct"]);
    owner.construct();
    take();
    owner.reconstruct();
    expect(take()).toEqual([
      "M2.destruct",
      "M1.destruct",
      "O.destruct",
      "O.construct",
      "M1.construct",
      "M2.construct",
    ]);
    seen.length = 0;
    owner.dispose();
    expect(take()).toEqual(["M1.dispose", "M2.dispose", "O.dispose"]);
    expect(seen).toEqual(["M1:Disposed", "M2:Disposed", "O:Disposed"]);
  });

  it("a composite and an aggregate take their children first at construct and dispose, and last at destruct", () => {
    const { s, leaf, take } = setup();
    class Shelf extends CompositeVM<ComponentVMBase> {}
    const composite = new Shelf(base(s, "C"));
    composite.add(leaf("X"));
    member(composite, leaf("M"));
    composite.construct();
    composite.destruct();
    composite.dispose();
    const children = ["X.construct", "M.construct", "M.destruct", "X.destruct", "X.dispose", "M.dispose"];
    expect(take()).toEqual(children);

    class Pair extends AggregateVM2<Leaf, Leaf> {}
    const pair = new Pair({ ...base(s, "A"), factory1: () => leaf("S1"), factory2: () => leaf("S2") });
    member(pair, leaf("M"));
    pair.construct();
    expect(take()).toEqual(["S1.construct", "S2.construct", "M.construct"]);
    pair.reconstruct();
    expect(take()).toEqual([
      "M.destruct",
      "S1.destruct",
      "S2.destruct",
      "S1.dispose",
      "S2.dispose",
      "S1.construct",
      "S2.construct",
      "M.construct",
    ]);
    pair.destruct();
    expect(take()).toEqual(["M.destruct", "S1.destruct", "S2.destruct"]);
  });

  it("a failing member rolls the owner back, and the members before it stay Constructed", () => {
    const { s, leaf } = setup();
    const seen = statuses(s);
    const owner = leaf("O");
    const first = member(owner, leaf("M1"));
    const second = member(owner, leaf("M2"));
    second.whileConstructing = boom("M2");
    expect(() => owner.construct()).toThrow("M2 failed");
    expect([owner.status, first.status, second.status]).toEqual([S.Destructed, S.Constructed, S.Destructed]);
    expect(seen.filter((name) => name.startsWith("O:"))).toEqual(["O:Constructing", "O:Destructed"]);
    second.whileConstructing = null;
    owner.construct();
    expect([owner.status, second.status]).toEqual([S.Constructed, S.Constructed]);
  });

  it("a member that fails to destruct leaves the owner Constructed, and _onDestruct does not run", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const first = member(owner, leaf("M1"));
    const second = member(owner, leaf("M2"));
    owner.construct();
    take();
    first.whileDestructing = boom("M1");
    expect(() => owner.destruct()).toThrow("M1 failed");
    expect(take()).toEqual(["M2.destruct", "M1.destruct"]);
    expect([owner.status, first.status, second.status]).toEqual([S.Constructed, S.Constructed, S.Destructed]);
  });

  it("an owner that is disposed during a walk runs no hook after it", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const vm = member(owner, leaf("M"));
    owner.construct();
    take();
    vm.whileDestructing = () => owner.dispose();
    owner.destruct();
    expect(take()).toEqual(["M.destruct", "M.dispose", "O.dispose"]);
    expect(owner.status).toBe(S.Disposed);

    const early = leaf("early");
    member(early, leaf("never"));
    early.whileConstructing = () => early.dispose();
    early.construct();
    expect(take()).toEqual(["early.construct", "never.dispose", "early.dispose"]);
  });
});

describe("R13.1 step 4, R13.2 step 4 background members and owners (spec 02 §6.1)", () => {
  function background() {
    const dispatcher = new ManualDispatcher();
    return { dispatcher, ...setup(dispatcher), settle: () => pump(dispatcher) };
  }

  it("a background member keeps its owner Constructing until it settles", () => {
    const { s, leaf, take, settle } = background();
    const seen = statuses(s);
    const owner = leaf("O");
    const first = member(owner, leaf("M1", { background: true }));
    const second = member(owner, leaf("M2"));
    owner.construct();
    expect([owner.status, first.status, second.status]).toEqual([S.Constructing, S.Constructing, S.Destructed]);
    settle();
    expect([owner.status, second.status]).toEqual([S.Constructed, S.Constructed]);
    expect(take()).toEqual(["O.construct", "M1.construct", "M2.construct"]);
    expect(seen.filter((name) => name.startsWith("O:"))).toEqual(["O:Constructing", "O:Constructed"]);
  });

  it("the member walk starts after a background child of the owner's hook settled", () => {
    const { s, leaf, take, settle } = background();
    const composite = new CompositeVM<ComponentVMBase>(base(s, "C"));
    composite.add(leaf("X", { background: true }));
    const vm = member(composite, leaf("M"));
    composite.construct();
    expect([composite.status, vm.status]).toEqual([S.Constructing, S.Destructed]);
    settle();
    expect(composite.status).toBe(S.Constructed);
    expect(take()).toEqual(["X.construct", "M.construct"]);
  });

  it("after a background member, _onDestruct runs as a hook of its own and can transition children", () => {
    const { leaf, take, settle } = background();
    const owner = leaf("O");
    const helper = leaf("H");
    member(owner, leaf("M", { background: true }));
    owner.whileConstructing = () => owner.transition([helper], true);
    owner.whileDestructing = () => owner.transition([helper], false);
    owner.construct();
    settle();
    take();
    owner.destruct();
    expect(owner.status).toBe(S.Destructing);
    expect(take()).toEqual([]);
    settle();
    expect([owner.status, helper.status]).toEqual([S.Destructed, S.Destructed]);
    expect(take()).toEqual(["M.destruct", "O.destruct", "H.destruct"]);
    owner.construct();
    settle();
    take();
    owner.reconstruct();
    settle();
    expect(owner.status).toBe(S.Constructed);
    expect(take()).toEqual([
      "M.destruct",
      "O.destruct",
      "H.destruct",
      "O.construct",
      "H.construct",
      "M.construct",
    ]);
  });

  it("a background owner walks its members with its hook, and runs a waiting _onDestruct on the background", () => {
    const { dispatcher, leaf, take, settle } = background();
    const owner = leaf("O", { background: true });
    member(owner, leaf("M1"));
    const waiting = member(owner, leaf("M2", { background: true }));
    owner.construct();
    settle();
    expect(owner.status).toBe(S.Constructed);
    expect(take()).toEqual(["O.construct", "M1.construct", "M2.construct"]);
    owner.destruct();
    dispatcher.flushBackground(); // the owner's walk starts M2, whose hook is queued
    dispatcher.flushBackground();
    dispatcher.flushForeground(); // M2 settles, and the walk goes on
    expect(waiting.status).toBe(S.Destructed);
    expect(take()).toEqual(["M2.destruct", "M1.destruct"]);
    expect(dispatcher.backgroundQueuedCount).toBe(1);
    expect(owner.status).toBe(S.Destructing);
    settle();
    expect(take()).toEqual(["O.destruct"]);
    expect(owner.status).toBe(S.Destructed);
  });

  it("a failure after a wait rolls the owner back, and the scheduler gets the error", () => {
    const { leaf, settle } = background();
    const owner = leaf("O");
    const failing = member(owner, leaf("M", { background: true }));
    failing.whileConstructing = boom("M");
    owner.construct();
    // The member surfaces its own failure on its background scheduler, as a background child does.
    expect(() => settle()).toThrow("M failed");
    settle();
    expect(owner.status).toBe(S.Destructed);

    failing.whileConstructing = null;
    owner.construct();
    settle();
    owner.whileDestructing = boom("O");
    owner.destruct();
    expect(() => settle()).toThrow("O failed");
    expect([owner.status, failing.status]).toEqual([S.Constructed, S.Destructed]);
  });

  it("an owner that is disposed while it waits settles nothing more", () => {
    const { leaf, take, settle } = background();
    const owner = leaf("O");
    member(owner, leaf("M", { background: true }));
    owner.construct();
    settle();
    take();
    owner.destruct();
    owner.dispose();
    settle();
    expect(owner.status).toBe(S.Disposed);
    expect(take()).toEqual(["M.dispose", "O.dispose"]);
  });
});

describe("R11.4 late registration", () => {
  it("follows the owner's status", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const early = member(owner, leaf("early"));
    expect(early.status).toBe(S.Destructed);
    let inHook = early;
    owner.whileConstructing = () => {
      inHook = member(owner, leaf("inHook"));
      expect(inHook.status).toBe(S.Destructed); // it joins the walk
    };
    owner.construct();
    owner.whileConstructing = null;
    expect(take()).toEqual(["O.construct", "early.construct", "inHook.construct"]);

    expect(member(owner, leaf("immediate")).status).toBe(S.Constructed);
    const failing = leaf("failing");
    failing.whileConstructing = boom("failing");
    expect(() => member(owner, failing)).toThrow("failing failed");
    expect(memberOwnerOf(failing)).toBe(owner); // it stays registered

    owner.destruct();
    expect(member(owner, leaf("waiting")).status).toBe(S.Destructed);
    take();
    failing.whileConstructing = null;
    owner.construct();
    expect(take()).toEqual(
      ["O", "early", "inHook", "immediate", "failing", "waiting"].map((name) => `${name}.construct`),
    );
    owner.dispose();
    expect(failing.status).toBe(S.Disposed);
    const late = leaf("late");
    expect(member(owner, late)).toBe(late);
    expect(late.status).toBe(S.Disposed);
  });

  it("visits a member that another member's construct registers", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const first = member(owner, leaf("M1"));
    member(owner, leaf("M2"));
    first.whileConstructing = () => {
      expect(member(owner, leaf("N")).status).toBe(S.Destructed);
    };
    owner.construct();
    expect(take()).toEqual(["O.construct", "M1.construct", "M2.construct", "N.construct"]);
  });

  it("constructs at once after the walk of a construct, and waits again in the next construct", () => {
    const dispatcher = new ManualDispatcher();
    const { s, leaf, take } = setup(dispatcher);
    const owner = leaf("O", { background: true });
    member(owner, leaf("M"));
    owner.construct();
    dispatcher.flushBackground();
    expect(owner.status).toBe(S.Constructing);
    expect(member(owner, leaf("late")).status).toBe(S.Constructed);
    pump(dispatcher);
    expect(take()).toEqual(["O.construct", "M.construct", "late.construct"]);

    owner.destruct();
    pump(dispatcher);
    let next: Leaf | null = null;
    s.hub.messages.subscribe((message) => {
      if (message.sender !== owner || owner.status !== S.Constructing || next !== null) return;
      next = member(owner, leaf("next"));
      expect(next.status).toBe(S.Destructed);
    });
    owner.construct();
    expect(next).not.toBeNull();
    pump(dispatcher);
    expect(owner.status).toBe(S.Constructed);
  });

  it("joins a member that is constructing already", () => {
    const dispatcher = new ManualDispatcher();
    const { leaf, take } = setup(dispatcher);
    const owner = leaf("O");
    owner.construct();
    const vm = leaf("M", { background: true });
    vm.construct();
    expect(member(owner, vm)).toBe(vm);
    pump(dispatcher);
    expect(vm.status).toBe(S.Constructed);
    expect(take()).toEqual(["O.construct", "M.construct"]);
  });

  it("disposes a new member once the owner's disposal started, also when a container defers it", () => {
    const { s, leaf, take } = setup();
    const owner = leaf("O");
    member(owner, leaf("M")).whileDisposing = () => {
      expect(member(owner, leaf("late")).status).toBe(S.Disposed);
    };
    owner.dispose();
    expect(take()).toEqual(["M.dispose", "late.dispose", "O.dispose"]);

    const container = new CompositeVM<ComponentVMBase>(base(s, "C"));
    let atOnce: S | null = null;
    container.collectionChanged.subscribe(() => {
      container.dispose(); // the membership transaction of the add defers the rest
      atOnce = member(container, leaf("deferred")).status;
    });
    container.add(leaf("X"));
    expect(atOnce).toBe(S.Disposed);
    expect(container.status).toBe(S.Disposed);
  });
});

describe("R11.5 a member that is disposed elsewhere", () => {
  it("leaves the list, so the walks and the sequences skip it", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const first = member(owner, leaf("M1"));
    member(owner, leaf("M2"));
    first.dispose();
    expect(memberOwnerOf(first)).toBeNull();
    expect(names(walk(owner))).toEqual(["O", "M2"]);
    expect(names(viewModels().membersOf(owner))).toEqual(["M2"]); // the owner keeps no reference to it
    take();
    owner.construct();
    expect(take()).toEqual(["O.construct", "M2.construct"]);
  });

  it("registers nothing when it is disposed before", () => {
    const { leaf } = setup();
    const owner = leaf("O");
    const done = leaf("done");
    done.dispose();
    expect(member(owner, done)).toBe(done);
    expect(memberOwnerOf(done)).toBeNull();
    expect(names(walk(owner))).toEqual(["O"]);
  });

  it("is skipped when a member before it disposes it during the walk", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const first = member(owner, leaf("M1"));
    const second = member(owner, leaf("M2"));
    member(owner, leaf("M3"));
    first.whileConstructing = () => second.dispose();
    owner.construct();
    expect(owner.status).toBe(S.Constructed);
    expect(take()).toEqual(["O.construct", "M1.construct", "M2.dispose", "M3.construct"]);
  });
});

describe("R11.1 ownMember alone is disposal only (ADR-0162 §2.2)", () => {
  it("a view-model that only ownMember registered is not constructed, activated or visited", () => {
    const { leaf, take } = setup();
    const owner = leaf("O");
    const a = owner.hold(leaf("a"));
    const b = owner.hold(leaf("b"));
    const c = owner.hold(leaf("c"));
    member(owner, c);
    member(owner, a);
    // `member()` keeps the place in the one list.
    expect(names(walk(owner))).toEqual(["O", "a", "c"]);
    const d = member(owner, leaf("d"));
    expect(owner.hold(d)).toBe(d);
    owner.construct();
    expect(take()).toEqual(["O.construct", "a.construct", "c.construct", "d.construct"]);
    expect(b.status).toBe(S.Destructed);
    owner.dispose();
    expect(take()).toEqual(["a.dispose", "b.dispose", "c.dispose", "d.dispose", "O.dispose"]);
  });
});

describe("R4.1 step 2, R4.2 c, d activation", () => {
  class Probe extends ComponentVM {
    constructor(s: Services, name: string, readonly log: string[]) {
      super(base(s, name));
      computed(this, "value");
    }

    get value(): number {
      this.log.push(this.name);
      return 0;
    }
  }

  it("reaches the members before the children, depth-first, and a late member at its registration", () => {
    const s = services();
    const log: string[] = [];
    class Shelf extends CompositeVM<ComponentVMBase> {
      constructor() {
        super(base(s, "O"));
        computed(this, "value");
      }

      get value(): number {
        log.push("O");
        return 0;
      }
    }
    const owner = new Shelf();
    owner.add(new Probe(s, "C", log));
    const vm = member(owner, new Probe(s, "M", log));
    member(vm, new Probe(s, "MM", log));
    expect(log).toEqual([]);
    activate(owner);
    expect(log.splice(0)).toEqual(["MM", "M", "C", "O"]);
    member(owner, new Probe(s, "late", log));
    expect(log.splice(0)).toEqual(["late"]);
    member(new Probe(s, "idle", log), new Probe(s, "quiet", log));
    expect(log).toEqual([]);
  });

  it("a member's usage error does not fail member(), and the owner's activation keeps the first one (R3.12)", () => {
    const s = services();
    class Shadowed extends ComponentVM {
      declare n: number;

      constructor(name: string) {
        super(base(s, name));
        observable(this, { n: 1 });
        Object.defineProperty(this, "n", { value: 2, configurable: true });
      }
    }
    const active = new ComponentVM(base(s, "active"));
    activate(active);
    expect(member(active, new Shadowed("late")).name).toBe("late");
    const owner = new ComponentVM(base(s, "owner"));
    member(owner, new Shadowed("first"));
    member(owner, new Shadowed("second"));
    expect(() => activate(owner)).toThrow(/first.*shadowed/);
  });
});

describe("R11.6 the tree walks", () => {
  /** A leaf that yields view-models through the tree-children hook. */
  class Panel extends Leaf {
    listed: ComponentVMBase[] = [];

    [Symbol.iterator](): Iterator<ComponentVMBase> {
      return this.listed[Symbol.iterator]();
    }
  }

  it("visit the children or slots, then the members, depth-first and once each", () => {
    const { s, leaf } = setup();
    const composite = new CompositeVM<ComponentVMBase>(base(s, "C"));
    composite.add(leaf("X"));
    const first = member(composite, leaf("M1"));
    member(first, leaf("M2"));
    member(composite, leaf("M3"));
    expect(names(walk(composite))).toEqual(["C", "X", "M1", "M2", "M3"]);
    expect(names(walkExpanded(composite))).toEqual(["C", "X", "M1", "M2", "M3"]);
    expect(names(childrenOf(composite))).toEqual(["X", "M1", "M3"]);

    const aggregate = new AggregateVM1<Leaf>({ ...base(s, "A"), factory1: () => leaf("S") });
    aggregate.construct();
    member(aggregate, leaf("N"));
    expect(names(walk(aggregate))).toEqual(["A", "S", "N"]);

    const panel = new Panel({ ...s, name: "P" });
    const listed = member(panel, leaf("listed"));
    member(panel, leaf("other"));
    panel.listed = [listed];
    expect(names(walk(panel))).toEqual(["P", "listed", "other"]);
  });

  it("find stops at the first match, and walkExpanded skips the members of a collapsed node", () => {
    const { s, leaf } = setup();
    const owner = leaf("O");
    member(member(owner, leaf("M1")), leaf("M2"));
    const visited: string[] = [];
    const found = find(owner, (vm) => {
      visited.push(vm.name);
      return vm.name === "M1";
    });
    expect(found?.name).toBe("M1");
    expect(visited).toEqual(["O", "M1"]);

    class Folder extends CompositeVM<ComponentVMBase> {
      readonly expansion = new ExpandableState();

      constructor() {
        super(base(s, "F"));
        declareCapabilities(this, "IExpandable");
      }

      get isExpanded(): boolean {
        return this.expansion.isExpanded;
      }
    }
    const folder = new Folder();
    folder.add(leaf("child"));
    member(folder, leaf("hidden"));
    expect(names(walkExpanded(folder))).toEqual(["F"]);
    folder.expansion.expand();
    expect(names(walkExpanded(folder))).toEqual(["F", "child", "hidden"]);
  });

  it("a decorator is walked with the members of the view-model that it wraps (R3.8)", () => {
    const s = services();
    const inner = ComponentVMOf.builder<number>().name("I").model(0).services(s.hub, s.dispatcher).build();
    const face = new ForwardingComponentVM(inner);
    member(face, new ComponentVM(base(s, "M")));
    const composite = new CompositeVM<ComponentVMBase>(base(s, "C"));
    composite.add(face);
    expect(names(walk(composite))).toEqual(["C", "I", "M"]);
    expect(names(walk(inner))).toEqual(["I", "M"]);
  });

  it("a chain of 10,000 members is walked and activated without recursion", () => {
    const s = services();
    let top = new ComponentVM(base(s, "0"));
    for (let level = 1; level < 10_000; level += 1) {
      const above = new ComponentVM(base(s, String(level)));
      member(above, top);
      top = above;
    }
    expect([...walk(top)]).toHaveLength(10_000);
    activate(top);
  });
});
