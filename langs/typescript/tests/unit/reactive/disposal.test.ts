// The disposal of a view-model with reactions, and the graph release (phase 6, #2147): R13.3, R9.5, R17.1, R17.2 and
// R17.4, with both internal switches on. It ports the prototype cases of `dispose.test.ts`, `attack-r1-dispose` D1 to D6
// and `attack-r2-dispose` DD1 to DD5 and DD7 (DD6 is in `sequences.test.ts`), and `attack-r1-lifecycle` L6 and
// `attack-r2-lifecycle` LC3.
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { describe, expect, it } from "vitest";
import {
  AggregateVM2,
  ComponentVM,
  type ComponentVMBase,
  CompositeVM,
  ConstructionStatus as S,
  ConstructionStatusChangedMessage,
  ExpandableState,
  ForwardingComponentVM,
  GroupVM,
  PropertyChangedMessage,
  StatusTransitionError,
} from "../../../src/index.js";
import { activate, viewModels } from "../../../src/reactive/activation.js";
import type { DerivedNode, ReactiveNode } from "../../../src/reactive/graph.js";
import { untracked } from "../../../src/reactive/graph.js";
import {
  change,
  computed,
  effect,
  member,
  memo,
  observable,
  reaction,
  relayCommand,
  signal,
  whileConstructed,
} from "../../../src/reactive/helpers.js";
import { read } from "../../../src/reactive/read.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { tick } from "./support.js";
import { base, hubLog, type Services, services, Source, thrownBy, useTrackedPredicates, watch } from "./vmSupport.js";

useTrackedPredicates();

/** A view-model that logs its `_onDispose`, and runs an optional step there. */
class Part extends ComponentVM {
  declare n: number;

  constructor(s: Services, name: string, readonly log: string[] = [], readonly onDispose: () => void = () => undefined) {
    super(base(s, name));
    observable(this, { n: 0 });
  }

  get now(): string {
    return untracked(() => S[this.status]);
  }

  /** Registers an owned resource (spec 02 §2.3). */
  release(resource: () => void): void {
    this.own(resource);
  }

  protected override _onDestruct(): void {
    this.log.push(`${this.name}.destruct`);
  }

  protected override _onDispose(): void {
    this.log.push(`${this.name}.dispose`);
    this.onDispose();
  }
}

function nodeOf(vm: ComponentVMBase, name: string): ReactiveNode {
  return stateOf(vm).entries.get(name)!.node;
}

function gc(): void {
  setFlagsFromString("--expose-gc");
  (runInNewContext("gc") as () => void)();
}

/** Whether the object of `ref` is collected while `churn` keeps changing its former sources (R17.2). */
async function collected(ref: WeakRef<object>, churn: () => void = () => undefined): Promise<boolean> {
  for (let i = 0; i < 10 && ref.deref() !== undefined; i += 1) {
    churn();
    await tick(); // a WeakRef holds its target until the job that read it ends
    gc();
  }
  return ref.deref() === undefined;
}

describe("R13.3 the order of a dispose", () => {
  it("teardowns, members, Disposed, _onDispose, own() resources with the commands, streams", () => {
    const s = services();
    const log: string[] = [];
    const owner = new Part(s, "owner", log);
    const command = relayCommand(owner, () => undefined);
    member(owner, new Part(s, "member", log));
    whileConstructed(owner, () => () => log.push("teardown:a"));
    whileConstructed(owner, () => () => log.push("teardown:b"));
    owner.release(() => log.push("own:first"));
    owner.release(() => log.push("own:last"));
    command.canExecuteChanged.subscribe({ complete: () => log.push("command") });
    owner.propertyChanged.subscribe({ complete: () => log.push("streams") });
    s.hub.messages.subscribe((message) => {
      if (message instanceof ConstructionStatusChangedMessage && message.status === S.Disposed) {
        log.push(`Disposed:${message.senderName}`);
      }
    });
    owner.construct();
    owner.dispose();
    // From Constructed no _onDestruct runs (L6).
    expect(log).toEqual([
      "teardown:b",
      "teardown:a",
      "Disposed:member",
      "member.dispose",
      "Disposed:owner",
      "owner.dispose",
      "own:last",
      "own:first",
      "command",
      "streams",
    ]);
  });

  it("tears the alive and the constructed-kind reactions down while the member that they used is alive (LC3)", () => {
    const s = services();
    const log: string[] = [];
    const owner = new Part(s, "owner", log);
    const part = member(owner, new Part(s, "member", log));
    reaction(owner, () => owner.n, () => log.push("alive"), { alive: true });
    effect(owner, () => () => log.push(`cleanup@${part.now}`));
    owner.construct();
    owner.dispose();
    expect(log).toEqual(["cleanup@Constructed", "member.dispose", "owner.dispose"]);
  });

  it("a composite, a group and an aggregate tear their reactions down while their children are Constructed", () => {
    const s = services();
    const log: string[] = [];
    const composite = new CompositeVM<Part>(base(s, "composite"));
    const group = new GroupVM<Part>(base(s, "group"));
    composite.add(new Part(s, "c", log));
    group.add(new Part(s, "g", log));
    const pair = new AggregateVM2<Part, Part>({
      ...base(s, "pair"),
      factory1: () => new Part(s, "a1", log),
      factory2: () => new Part(s, "a2", log),
    });
    const children: Record<string, () => Part[]> = {
      composite: () => [...composite],
      group: () => [...group],
      pair: () => pair.components() as Part[],
    };
    for (const container of [composite, group, pair]) {
      whileConstructed(container, () => () => {
        log.push(`teardown@${children[container.name]!().map(({ now }) => now).join(",")}`);
      });
      container.construct();
      container.dispose();
    }
    expect(log).toEqual([
      "teardown@Constructed",
      "c.dispose",
      "teardown@Constructed",
      "g.dispose",
      "teardown@Constructed,Constructed",
      "a1.dispose",
      "a2.dispose",
    ]);
  });

  it("a disposal that a membership transaction defers ends the reactions at the call", () => {
    const s = services();
    for (const container of [new CompositeVM<Part>(base(s, "composite")), new GroupVM<Part>(base(s, "group"))]) {
      const log: string[] = [];
      const source = new Source(s);
      container.add(new Part(s, "child", log));
      effect(container, () => {
        log.push(`run:${String(source.n)}`);
        return () => log.push("cleanup");
      });
      container.construct();
      let deferred = false;
      container.collectionChanged.subscribe(() => {
        if (deferred) return;
        deferred = true;
        container.dispose();
        source.n = 5;
        effect(container, () => void log.push("never"));
        log.push(`after the call@${untracked(() => S[container.status])}`);
      });
      container.add(new Part(s, "late", log));
      expect(log).toEqual(["run:1", "cleanup", "after the call@Constructed", "child.dispose", "late.dispose"]);
      expect(container.status).toBe(S.Disposed);
    }
  });

  it("a reaction that is not torn down yet does not run for a write of a later one's teardown (R13.3 step 1)", () => {
    const s = services();
    const source = new Source(s);
    const vm = new Part(s, "vm");
    effect(vm, () => {
      vm.log.push(`run:${String(source.n)}`);
    });
    reaction(vm, () => source.n, () => vm.log.push("alive"), { alive: true });
    whileConstructed(vm, () => () => {
      source.n = 5;
    });
    vm.construct();
    vm.dispose();
    expect(vm.log).toEqual(["run:1", "vm.dispose"]);
  });

  it("a first run that disposes its container inside a membership transaction lets no other reaction start", () => {
    const s = services();
    const container = new CompositeVM<Part>(base(s, "composite"));
    const log: string[] = [];
    effect(container, () => {
      log.push("first");
      container.dispose();
    });
    effect(container, () => void log.push("second"));
    const statuses: string[] = [];
    container.collectionChanged.subscribe(() => {
      if (container.status !== S.Destructed) return;
      container.construct();
      statuses.push(S[container.status]);
    });
    container.add(new Part(s, "child"));
    expect(log).toEqual(["first"]);
    expect(statuses).not.toContain("Disposed"); // the disposal waited for the end of the transaction
    expect(container.status).toBe(S.Disposed);
  });

  it("a lifecycle call in a teardown fails as during the cascade (spec 02 §7.2)", () => {
    const s = services();
    const list = new CompositeVM<Part>(base(s, "list"));
    for (const vm of [new Part(s, "part"), list]) {
      let error: unknown;
      whileConstructed(vm, () => () => {
        error = thrownBy(() => vm.destruct());
      });
      vm.construct();
      vm.dispose();
      expect(error).toBeInstanceOf(StatusTransitionError);
      expect(vm.status).toBe(S.Disposed);
    }
  });

  it("the owner accepts and announces a write while its members are disposed, and none after Disposed (D2, R9.5)", () => {
    const s = services();
    class Owner extends Part {
      constructor() {
        super(s, "owner", [], () => {
          this.n = 6;
        });
        computed(this, "label");
        member(this, new Part(s, "member", [], () => {
          this.log.push(this.now);
          this.n = 5;
        }));
      }

      get label(): string {
        return `n=${String(this.n)}`;
      }
    }
    const owner = new Owner();
    owner.construct();
    const messages = hubLog(s.hub);
    owner.dispose();
    expect(owner.log).toEqual(["Constructed", "owner.dispose"]);
    expect(messages).toEqual(["member:Disposed", "owner.n", "owner.label", "owner:Disposed"]);
    expect([owner.n, owner.label]).toEqual([5, "n=5"]);
  });

  it("an owner that its member's construct disposes ends Disposed, and nothing of it starts (D6)", () => {
    const s = services();
    const log: string[] = [];
    const owner = new Part(s, "owner", log);
    class Closing extends Part {
      protected override _onConstruct(): void {
        owner.dispose();
      }
    }
    const first = member(owner, new Closing(s, "first", log));
    const second = member(owner, new Part(s, "second", log));
    effect(owner, () => void log.push("effect"));
    owner.construct();
    expect([owner, first, second].map(({ status }) => status)).toEqual([S.Disposed, S.Disposed, S.Disposed]);
    expect([...log].sort()).toEqual(["first.dispose", "owner.dispose", "second.dispose"]);
  });

  it("a write accepted before a disposal inside a drain is announced (DD7), also during a producer flush (DD5)", () => {
    const s = services();
    const trigger = new Part(s, "trigger");
    const dialog = new Part(s, "dialog");
    trigger.propertyChanged.subscribe(() => {
      dialog.n = 1;
      dialog.dispose();
    });
    class Mixed extends Part {
      declare a: number;
      declare b: number;

      constructor() {
        super(s, "mixed");
        observable(this, { a: 0, b: 0 });
        effect(this, () => {
          if (this.n === 0) return;
          this.a = this.n;
          this.b = this.n;
          this._notifyPropertyChanged("legacy");
        });
      }
    }
    const mixed = new Mixed();
    mixed.construct();
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "a") mixed.dispose();
    });
    const messages = hubLog(s.hub);
    trigger.n = 1;
    expect(messages.splice(0)).toEqual(["trigger.n", "dialog.n", "dialog:Disposed"]);
    mixed.n = 1;
    expect(mixed.status).toBe(S.Disposed);
    expect(messages.filter((name) => name.startsWith("mixed."))).toEqual(["mixed.n", "mixed.a", "mixed.b"]);
  });

  it("a disposal inside a change scope announces none of the scope's writes (D3, R17.4)", () => {
    const s = services();
    const vm = new Part(s, "vm");
    const other = new Part(s, "other");
    const names: string[] = [];
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) names.push(`${message.senderName}.${message.propertyName}`);
    });
    change(vm, () => {
      vm.n = 1;
      other.n = 1;
      vm.dispose();
      vm.n = 2;
    });
    expect(names).toEqual(["other.n"]);
    expect(vm.n).toBe(1);
  });
});

describe("R17.1 the graph release", () => {
  it("removes every edge to and from the nodes and frames, and the nodes keep their last values", () => {
    const s = services();
    const settings = new Part(s, "settings");
    class Item extends Part {
      readonly shade = signal(this, 1);
      readonly deep = memo(this, () => settings.n * 10);
      readonly save = relayCommand(this, () => undefined, () => settings.n >= 0);

      constructor() {
        super(s, "item", [], () => {
          settings.n = 9; // it reaches nothing of the item
          this.save.canExecute(); // the command reads it again
        });
        computed(this, "label");
        effect(this, () => void settings.n);
        reaction(this, () => settings.n, () => undefined, { alive: true });
      }

      get label(): string {
        return `${String(settings.n)}/${String(this.shade.value)}/${String(this.deep.value)}`;
      }
    }
    const item = new Item();
    item.construct();
    item.save.canExecute();
    const reader = watch(s, () => `${item.label} ${String(item.shade.value)} ${String(item.deep.value)} ${S[item.status]}`);
    // Neither reads the status, so the publication of Disposed evaluates neither again.
    const quiet = watch(s, () => `${item.label}${String(item.shade.value)}${String(item.deep.value)}`, "quiet");
    const logger = new Part(s, "logger");
    effect(logger, () => void logger.log.push(String(item.n)));
    logger.construct();
    const nodes = [nodeOf(item, "label"), nodeOf(item, "n")];
    // The own() resources run last in first out: this one before the command, whose frame is released already.
    item.release(() => item.log.push(`own:${String(nodeOf(settings, "n").observers.size)}`));
    expect(nodeOf(settings, "n").observers.size).toBe(5);
    const names = hubLog(s.hub);
    item.dispose();
    expect(names.filter((name) => name.startsWith("item."))).toEqual([]);
    expect(nodeOf(settings, "n").observers.size).toBe(0);
    for (const node of nodes) {
      expect(node.observers.size).toBe(0);
      expect(node.publish).toBeNull();
    }
    expect((nodeOf(quiet.vm, "value") as DerivedNode).sources).toEqual([stateOf(quiet.vm).computeds[0]!.invalidation]);
    const [logging] = stateOf(logger).reactions;
    expect([logging!.sources, logging!.sourceVersions]).toEqual([[], []]);
    expect(item.log).toEqual(["item.dispose", "own:0"]);
    settings.n = 2;
    expect([item.label, item.shade.value, item.deep.value, item.shade.peek()]).toEqual(["0/1/0", 1, 0, 1]);
    expect(reader.vm.value).toBe("0/1/0 1 0 Disposed");
    expect(reader.announced).toEqual(["0/1/0 1 0 Disposed"]);
    expect(stateOf(item).reactions).toEqual([]);
    expect(stateOf(item).framesToForget.size).toBe(0);
  });

  it("releases a view-model that registered only state, and the decorators that follow it (R3.8)", () => {
    const s = services();
    const source = new Source(s);
    const inner = new Part(s, "inner");
    class Decorated extends ForwardingComponentVM<number> {
      constructor() {
        super(inner as never);
        computed(this, "twice");
      }

      get twice(): number {
        return source.n * 2;
      }
    }
    const decorator = new Decorated();
    activate(decorator);
    expect(nodeOf(source, "n").observers.size).toBe(1);
    const reader = watch(s, () => inner.n);
    inner.dispose();
    expect(nodeOf(source, "n").observers.size).toBe(0);
    expect(decorator.twice).toBe(2);
    expect(reader.vm.value).toBe(0);
  });

  it("an effect that disposes its own view-model keeps no edge to what it read", () => {
    const s = services();
    const source = new Part(s, "source");
    const other = new Part(s, "other");
    const vm = new Part(s, "vm");
    let runs = 0;
    effect(vm, () => {
      runs += 1;
      if (source.n !== 1) return;
      void other.n; // a dependency that is new in this run
      vm.dispose();
    });
    vm.construct();
    source.n = 1;
    source.n = 2;
    expect(runs).toBe(2);
    expect([nodeOf(source, "n").observers.size, nodeOf(other, "n").observers.size]).toEqual([0, 0]);
  });

  it("a computed over a disposed member sees its last values and goes on (D4, DD3, DD4)", () => {
    const s = services();
    class Owner extends Part {
      readonly child = member(this, new Part(s, "child"));

      constructor() {
        super(s, "owner");
        computed(this, "label");
      }

      get label(): string {
        return `${this.child.isConstructed ? "" : "gone:"}${String(this.child.n)}${"!".repeat(this.n)}`;
      }
    }
    const owner = new Owner();
    owner.construct();
    const labels: string[] = [];
    owner.propertyChanged.subscribe((name) => {
      if (name === "label") labels.push(owner.label);
    });
    owner.child.n = 1;
    owner.child.dispose();
    owner.child.n = 2;
    owner.n = 1;
    expect(labels).toEqual(["1", "gone:1", "gone:1!"]);

    const box = new Part(s, "box");
    const never = memo(box, () => 42);
    box.dispose();
    expect(never.value).toBe(42);
  });

  it("a source that an observer disposes during a drain leaves its dependents consistent (D5)", () => {
    const s = services();
    const settings = new Part(s, "settings");
    const a = watch(s, () => settings.n, "a").vm;
    const b = watch(s, () => settings.n, "b").vm;
    const seen: string[] = [];
    a.propertyChanged.subscribe(() => {
      settings.dispose();
      seen.push(`${String(a.value)}/${String(b.value)}`);
    });
    b.propertyChanged.subscribe(() => seen.push(`${String(a.value)}/${String(b.value)}`));
    settings.n = 1;
    settings.n = 2;
    expect(seen).toEqual(["1/1", "1/1"]);
  });
});

describe("R17.2 a disposed view-model is collected", () => {
  it("while the sources that it read keep changing", async () => {
    const s = services();
    const settings = new Part(s, "settings");
    const expansion = new ExpandableState(false);
    const save = relayCommand(settings, () => undefined, () => settings.n >= 0);
    settings.construct();
    const make = (): WeakRef<object> => {
      class Item extends Part {
        readonly #shade = memo(this, () => settings.n + 1);
        readonly #mine = relayCommand(this, () => undefined, () => settings.n > this.n);

        constructor() {
          super(s, "item");
          computed(this, "label");
          effect(this, () => void this.label);
          reaction(this, () => settings.n, () => undefined, { alive: true });
          whileConstructed(this, () => () => void this.n);
          member(this, new Part(s, "member"));
        }

        get label(): string {
          return [this.#shade.value, read(expansion, "isExpanded"), save.canExecute(), this.#mine.canExecute()].join();
        }
      }
      const item = new Item();
      item.construct();
      settings.n += 1;
      item.dispose();
      return new WeakRef(item);
    };
    expect(
      await collected(make(), () => {
        settings.n += 1;
        expansion.toggleExpansion();
        save.canExecute();
      }),
    ).toBe(true);
  });

  it("although a live view-model read its state and its native properties, and has not read again", async () => {
    const s = services();
    const lazy = new Part(s, "lazy");
    const make = (): { ref: WeakRef<object>; last: { value: unknown } } => {
      const holder: { target: Part | null } = { target: new Part(s, "gone") };
      const last = memo(lazy, () => (holder.target === null ? "gone" : `${String(holder.target.n)}${holder.target.now}${String(holder.target.isConstructed)}`));
      void last.value;
      const ref = new WeakRef(holder.target!);
      holder.target!.dispose();
      holder.target = null;
      return { ref, last };
    };
    const { ref, last } = make();
    expect(await collected(ref)).toBe(true);
    expect(last.value).toBeDefined();
  });

  it("an effect that disposes a view-model that it read in the same run keeps no reference to it (D1)", async () => {
    const s = services();
    for (const outside of [false, true]) {
      const owner = new Part(s, "owner");
      owner.construct();
      const make = (): WeakRef<Part> => {
        const holder: { target: Part | null } = { target: new Part(s, "child") };
        const ref = new WeakRef(holder.target!);
        effect(owner, () => {
          const { target } = holder;
          if (target === null || target.n === 0) return;
          holder.target = null;
          if (outside) queueMicrotask(() => target.dispose());
          else target.dispose();
        });
        ref.deref()!.n = 1;
        for (const { sources } of stateOf(owner).reactions) {
          expect(sources.every(({ released }) => !released)).toBe(true);
        }
        return ref;
      };
      expect(await collected(make(), () => (owner.n += 1))).toBe(true);
    }
  });

  it("although a live object keeps one of its memos", async () => {
    const s = services();
    const settings = new Part(s, "settings");
    const make = () => {
      const item = new Part(s, "item");
      const sum = memo(item, () => settings.n + item.n);
      void sum.value;
      item.dispose();
      return { ref: new WeakRef(item), sum };
    };
    const { ref, sum } = make();
    expect(await collected(ref)).toBe(true);
    expect(sum.value).toBe(0);
  });

  it("and the handle of a removed reaction keeps nothing that the reaction captured (R17.1)", async () => {
    const s = services();
    const vm = new Part(s, "vm");
    vm.construct();
    const make = () => {
      const captured = { n: 1 };
      const stops = [
        effect(vm, () => () => void captured.n),
        reaction(vm, () => captured.n, () => void captured.n),
        whileConstructed(vm, () => () => void captured.n),
      ];
      for (const stop of stops) stop();
      return { ref: new WeakRef(captured), stops };
    };
    const { ref, stops } = make();
    expect(await collected(ref)).toBe(true);
    for (const stop of stops) stop();
  });

  it("although its long-lived owner registered it as a member (DD1)", async () => {
    const s = services();
    const shell = new Part(s, "shell");
    shell.construct();
    const open = (registered: boolean): WeakRef<object> => {
      const page = new Part(s, "page");
      if (registered) member(shell, page);
      page.dispose();
      return new WeakRef(page);
    };
    expect(await collected(open(true))).toBe(true);
    expect(await collected(open(false))).toBe(true);
    expect(viewModels().membersOf(shell)).toEqual([]);
  });
});
