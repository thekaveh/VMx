// Tracked command predicates and the command helpers (phase 4, #2137), with both internal switches on. Each test names
// its rules. It ports the prototype cases of `commands.test.ts`, `fix-r1.test.ts` (R10.7, R19.6), `fix-r2.test.ts`
// (R10.2, R15.2 case 3), `attack-r1-commands.test.ts` (K1 to K3), `errors.test.ts` L50, `attack-r1-cycles` C1 and
// `attack-r2-cycles` CC3. The wrapper commands are in `commandWrappers.test.ts` and the library commands in
// `libraryCommands.test.ts`.
import { Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  AsyncRelayCommand,
  ComponentVM,
  CompositeCommand,
  CompositeVM,
  ConfirmationDecoratorCommand,
  DecoratorCommand,
  ForwardingComponentVM,
  PropertyChangedMessage,
  RelayCommand,
  RelayCommandOf,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveCycleError, ReactiveOverflowError, ReactiveWriteError } from "../../../src/reactive/errors.js";
import type { ReactiveNode } from "../../../src/reactive/graph.js";
import {
  asyncRelayCommand,
  change,
  computed,
  observable,
  relayCommand,
  relayCommandOf,
  type StateWriter,
} from "../../../src/reactive/helpers.js";
import { setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { dependencyCountForTests, setTrackedPredicatesForTests } from "../../../src/reactive/trackedPredicates.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { captureRxUnhandledErrors } from "../../setup.js";
import { StubEffect, tick } from "./support.js";
import {
  base,
  captureReports,
  countRaises,
  deferred,
  Gate,
  type Services,
  services,
  thrownBy,
  useTrackedPredicates,
  type Watch,
  watch,
} from "./vmSupport.js";

useTrackedPredicates();

interface EditorState {
  readonly text: string;
  readonly locked: boolean;
}

/** The prototype's editor: registered state, and one helper command of each kind. */
class Editor extends ComponentVM {
  declare readonly text: string;
  declare readonly locked: boolean;
  readonly write: StateWriter<EditorState>;
  readonly external = new Subject<void>();
  predicateCalls = 0;
  readonly saveCommand = relayCommand(
    this,
    () => undefined,
    () => {
      this.predicateCalls += 1;
      return this.text.length > 0 && !this.locked;
    },
  );
  readonly pickCommand = relayCommandOf<string>(
    this,
    () => undefined,
    (choice) => (choice === "a" ? this.text.length > 0 : !this.locked),
  );
  readonly throwingCommand = relayCommand(
    this,
    () => undefined,
    () => {
      if (this.locked) throw new Error("locked");
      return this.text === "go";
    },
  );
  readonly triggeredCommand = relayCommand(this, () => undefined, undefined, { triggers: [this.external] });
  readonly asyncCommand = asyncRelayCommand(
    this,
    async (signal) => {
      await new Promise<void>((resolve, reject) => {
        signal.addEventListener("abort", () => reject(Object.assign(new Error("aborted"), { name: "AbortError" })));
      });
    },
    () => !this.locked,
    { throwOnCancel: true },
  );

  constructor(s: Services) {
    super(base(s, "editor"));
    this.write = observable(this, { text: "", locked: false });
  }
}

/** The state node `name` of `vm`, to count its observers. */
function stateNodeOf(vm: ComponentVM, name: string): ReactiveNode {
  const entry = stateOf(vm).entries.get(name);
  if (entry === undefined) throw new Error(`no state '${name}'`);
  return entry.node;
}

/** The names of the hub's property changes of `vm`. */
function announcedBy(s: Services, vm: ComponentVM): string[] {
  const names: string[] = [];
  s.hub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage && message.sender === vm) names.push(message.propertyName);
  });
  return names;
}

describe("R10.2, R10.3 a tracked predicate", () => {
  it("raises once per settle that changes a node of the set, and the library never evaluates the predicate", () => {
    const vm = new Editor(services());
    activate(vm);
    const raises = countRaises(vm.saveCommand);
    expect(vm.saveCommand.canExecute()).toBe(false);
    const evaluated = vm.predicateCalls;
    vm.write({ text: "x", locked: true });
    expect(raises.count).toBe(1);
    expect(vm.predicateCalls).toBe(evaluated);
    // The set was cleared at the raise: no re-read, no further raise (spec 04 §4).
    vm.write({ locked: false });
    expect(raises.count).toBe(1);
    expect(vm.saveCommand.canExecute()).toBe(true);
    vm.write({ text: "xy" });
    expect(raises.count).toBe(2);
  });

  it("is not raised by a write outside the set, nor by a change that changes back (R7.2)", () => {
    const vm = new Editor(services());
    const raises = countRaises(vm.saveCommand);
    expect(vm.saveCommand.canExecute()).toBe(false);
    vm.write({ locked: true }); // not read: the text was empty
    expect(raises.count).toBe(0);
    vm.write({ text: "x", locked: false });
    expect(raises.count).toBe(1);
    expect(vm.saveCommand.canExecute()).toBe(true);
    change(vm, () => {
      vm.write({ locked: true });
      vm.write({ locked: false });
    });
    expect(raises.count).toBe(1);
  });

  it("raises whichever way the command was built", () => {
    const s = services();
    const owner = new ComponentVM(base(s, "owner"));
    const task = (): Promise<void> => Promise.resolve();
    type Made = { readonly canExecuteChanged: RelayCommand["canExecuteChanged"]; ask(): boolean };
    const asking = (command: RelayCommand | AsyncRelayCommand): Made => ({
      canExecuteChanged: command.canExecuteChanged,
      ask: () => command.canExecute(),
    });
    const askingOf = (command: RelayCommandOf<number>): Made => ({
      canExecuteChanged: command.canExecuteChanged,
      ask: () => command.canExecute(1),
    });
    const makers: Record<string, (open: () => boolean) => Made> = {
      "RelayCommand builder": (open) => asking(RelayCommand.builder().predicate(open).build()),
      "RelayCommand constructor": (open) => asking(new RelayCommand(null, open, [])),
      "relayCommand helper": (open) => asking(relayCommand(owner, () => undefined, open)),
      "RelayCommandOf builder": (open) => askingOf(RelayCommandOf.builder<number>().predicate(open).build()),
      "RelayCommandOf constructor": (open) => askingOf(new RelayCommandOf<number>(null, open, [])),
      "relayCommandOf helper": (open) => askingOf(relayCommandOf<number>(owner, () => undefined, open)),
      "AsyncRelayCommand builder": (open) => asking(AsyncRelayCommand.builder().task(task).predicate(open).build()),
      "AsyncRelayCommand constructor": (open) => asking(new AsyncRelayCommand(task, open, [], false)),
      "asyncRelayCommand helper": (open) => asking(asyncRelayCommand(owner, task, open)),
    };
    for (const [name, make] of Object.entries(makers)) {
      const gate = new Gate(s);
      const command = make(() => gate.open);
      const raises = countRaises(command);
      expect(command.ask(), name).toBe(true);
      gate.open = false;
      expect(raises.count, name).toBe(1);
      expect(command.ask(), name).toBe(false);
      gate.open = true;
      expect(raises.count, name).toBe(2);
    }
  });

  it("is raised for a node that only the reason function read (ADR-0330)", () => {
    const s = services();
    const closed = (gate: Gate): string | null => (gate.open ? null : "closed");
    const relayGate = new Gate(s);
    const relay = RelayCommand.builder().blockedReason(() => closed(relayGate)).build();
    const ofGate = new Gate(s);
    const relayOf = RelayCommandOf.builder<number>().blockedReason(() => closed(ofGate)).build();
    const asyncGate = new Gate(s);
    const asynchronous = AsyncRelayCommand.builder().blockedReason(() => closed(asyncGate)).build();
    const cases = [
      { gate: relayGate, command: relay, ask: () => relay.canExecute() },
      { gate: ofGate, command: relayOf, ask: () => relayOf.canExecute(1) },
      { gate: asyncGate, command: asynchronous, ask: () => asynchronous.canExecute() },
    ];
    for (const { gate, command, ask } of cases) {
      const raises = countRaises(command);
      expect(ask()).toBe(true);
      gate.open = false;
      expect(raises.count).toBe(1);
      expect(ask()).toBe(false);
    }
  });

  it("is armed by the check inside execute()", () => {
    const gate = new Gate(services());
    let runs = 0;
    const command = RelayCommand.builder()
      .predicate(() => gate.open)
      .task(() => {
        runs += 1;
      })
      .build();
    const raises = countRaises(command);
    command.execute();
    expect(runs).toBe(1);
    gate.open = false;
    expect(raises.count).toBe(1);
    command.execute();
    expect(runs).toBe(1);
  });

  it("keeps the union of the reads since the last raise for a command with a parameter", () => {
    const vm = new Editor(services());
    const raises = countRaises(vm.pickCommand);
    expect(vm.pickCommand.canExecute("a")).toBe(false);
    expect(vm.pickCommand.canExecute("b")).toBe(true);
    expect(dependencyCountForTests(vm.pickCommand)).toBe(2);
    // `text` was read by the first evaluation only.
    vm.write({ text: "z" });
    expect(raises.count).toBe(1);
    expect(dependencyCountForTests(vm.pickCommand)).toBe(0);
    vm.write({ locked: true });
    expect(raises.count).toBe(1);
    // The next evaluation starts a new union.
    expect(vm.pickCommand.canExecute("b")).toBe(false);
    vm.write({ locked: false });
    expect(raises.count).toBe(2);
  });

  it("keeps one entry per node in the union over many rows (K3)", () => {
    const s = services();
    // Counts the elements that a linear search of the union would scan.
    const measure = (count: number): number => {
      const rows = Array.from({ length: count }, (_, i) => new Gate(s, `row${String(i)}`));
      const remove = relayCommandOf<Gate>(new ComponentVM(base(s, "listing")), () => undefined, (row) => row.open);
      const { includes, indexOf } = Array.prototype;
      let scanned = 0;
      Array.prototype.includes = function (this: unknown[], ...args: Parameters<typeof includes>): boolean {
        scanned += this.length;
        return Reflect.apply(includes, this, args);
      };
      Array.prototype.indexOf = function (this: unknown[], ...args: Parameters<typeof indexOf>): number {
        scanned += this.length;
        return Reflect.apply(indexOf, this, args);
      };
      try {
        for (let pass = 0; pass < 2; pass += 1) for (const row of rows) remove.canExecute(row);
      } finally {
        Array.prototype.includes = includes;
        Array.prototype.indexOf = indexOf;
      }
      expect(dependencyCountForTests(remove)).toBe(count);
      const raises = countRaises(remove);
      const last = rows[count - 1];
      if (last !== undefined) last.open = false;
      expect(raises.count).toBe(1);
      expect(dependencyCountForTests(remove)).toBe(0);
      return scanned;
    };
    expect(measure(8_000)).toBeLessThanOrEqual(32 * 8_000);
  });
});

describe("R10.4, R16.4, R16.8 a failing predicate", () => {
  it("reads as false and keeps the reads that it made", () => {
    const vm = new Editor(services());
    const raises = countRaises(vm.throwingCommand);
    vm.write({ locked: true });
    expect(vm.throwingCommand.canExecute()).toBe(false);
    vm.write({ text: "go" });
    expect(raises.count).toBe(0); // the text was not read before the throw
    vm.write({ locked: false });
    expect(raises.count).toBe(1);
    expect(vm.throwingCommand.canExecute()).toBe(true);
  });

  it.each([true, false])("reads as false when it writes, and applies nothing (development=%s)", (development) => {
    setReactiveDevelopmentDiagnostics(development);
    captureReports();
    class Writer extends ComponentVM {
      declare n: number;
      readonly command = relayCommand(
        this,
        () => undefined,
        () => {
          this.n = 5;
          return true;
        },
      );

      constructor() {
        super(base(services(), "writer"));
        observable(this, { n: 1 });
      }
    }
    const vm = new Writer();
    expect(vm.command.canExecute()).toBe(false);
    expect(vm.n).toBe(1);
  });

  it("does not hide a cycle with a computed (C1)", () => {
    captureReports();
    captureRxUnhandledErrors();
    class Sharer extends ComponentVM {
      declare enabled: boolean;
      readonly shareCommand = relayCommand(
        this,
        () => undefined,
        () => this.enabled && this.showsShare,
      );

      constructor() {
        super(base(services(), "sharer"));
        observable(this, { enabled: true });
        computed(this, "showsShare");
      }

      get showsShare(): boolean {
        return this.shareCommand.canExecute();
      }
    }
    const vm = new Sharer();
    activate(vm);
    expect(() => vm.showsShare).toThrow(ReactiveCycleError);
    vm.enabled = false;
    expect(vm.showsShare).toBe(false);
  });

  it("closes a cycle through a parameter's predicate, which recovers when the cycle opens (CC3)", () => {
    captureReports();
    captureRxUnhandledErrors();
    const s = services();
    class Row extends ComponentVM {
      declare locked: boolean;
      declare looped: boolean;

      constructor() {
        super(base(s, "row"));
        observable(this, { locked: false, looped: false });
      }
    }
    const row = new Row();
    class Listing extends ComponentVM {
      readonly remove = relayCommandOf<Row>(
        this,
        () => undefined,
        (r) => !r.locked && (!r.looped || this.canRemove),
      );

      constructor() {
        super(base(s, "listing"));
        computed(this, "canRemove");
      }

      get canRemove(): boolean {
        return this.remove.canExecute(row);
      }
    }
    const listing = new Listing();
    activate(listing);
    expect(listing.canRemove).toBe(true);
    row.looped = true;
    expect(() => listing.canRemove).toThrow(ReactiveCycleError);
    const names = announcedBy(s, listing);
    row.looped = false;
    expect(listing.canRemove).toBe(true);
    expect(names).toEqual(["canRemove"]);
    row.locked = true;
    expect(listing.canRemove).toBe(false);
  });
});

describe("R10.7, R15.2 a frame that asks a command follows its raises", () => {
  /** A command over an input outside the graph, with a trigger, and a computed over it. */
  function toolbar(s: Services, ask: (command: RelayCommand) => unknown = (command) => command.canExecute()) {
    const outside = { ready: false };
    const trigger = new Subject<void>();
    const save = RelayCommand.builder().predicate(() => outside.ready).triggers(trigger).build();
    return { outside, trigger, save, watch: () => watch(s, () => ask(save)) };
  }

  it("depends on the nodes that the predicate read, and is announced by their settle", () => {
    const s = services();
    const editor = new Editor(s);
    const { vm } = watch(s, () => editor.saveCommand.canExecute());
    const order: string[] = [];
    vm.propertyChanged.subscribe((name) => order.push(`${name}=${String(vm.value)}`));
    editor.saveCommand.canExecuteChanged.subscribe(() => order.push("raise"));
    editor.write({ text: "a" });
    // The settle of the write announces it, before the raise (R6.6). The raise finds an equal value.
    expect(order).toEqual(["value=true", "raise"]);
  });

  it("follows triggers and imperative raises for an input outside the graph (R10.6)", () => {
    const s = services();
    const { outside, trigger, save, watch: start } = toolbar(s);
    const { announced } = start();
    outside.ready = true;
    save.raiseCanExecuteChanged();
    expect(announced).toEqual([true]);
    outside.ready = false;
    trigger.next();
    expect(announced).toEqual([true, false]);
  });

  it("follows the raises of a parameterized and of an asynchronous command", () => {
    const s = services();
    const outside = { ready: false };
    const relayOf = RelayCommandOf.builder<number>().predicate(() => outside.ready).build();
    const asynchronous = AsyncRelayCommand.builder().predicate(() => outside.ready).build();
    const overOf = watch(s, () => relayOf.canExecute(1));
    const overAsync = watch(s, () => asynchronous.canExecute());
    outside.ready = true;
    relayOf.raiseCanExecuteChanged();
    asynchronous.raiseCanExecuteChanged();
    expect(overOf.announced).toEqual([true]);
    expect(overAsync.announced).toEqual([true]);
  });

  it("commits before delivery: a listener that subscribed first reads the computed fresh", () => {
    const s = services();
    const { outside, save, trigger, watch: start } = toolbar(s);
    const seen: unknown[] = [];
    let vm: Watch | null = null;
    save.canExecuteChanged.subscribe(() => seen.push(vm?.value));
    ({ vm } = start());
    outside.ready = true;
    save.raiseCanExecuteChanged();
    outside.ready = false;
    trigger.next();
    save.dispose();
    expect(seen).toEqual([true, false, false]);
  });

  it("follows the built-in command of another view-model (R10.10)", () => {
    const s = services();
    const list = new CompositeVM<ComponentVM>(base(s, "list"));
    const row = new ComponentVM(base(s, "row"));
    list.add(row);
    const { vm, announced } = watch(s, () => row.selectCommand.canExecute());
    expect(vm.value).toBe(false);
    list.construct(); // the row becomes Constructed: its selectCommand raises
    expect(announced).toEqual([true]);
  });

  it("follows the raises through blockedReason() of each relay command, and the reads of the reason function", () => {
    const s = services();
    const gate = new Gate(s);
    const outside: { reason: string | null } = { reason: "offline" };
    const reason = (): string | null => (gate.open ? outside.reason : "closed");
    const relay = RelayCommand.builder().blockedReason(reason).build();
    const relayOf = RelayCommandOf.builder<number>().blockedReason(reason).build();
    const asynchronous = AsyncRelayCommand.builder().blockedReason(reason).build();
    const over = [
      watch(s, () => relay.blockedReason()),
      watch(s, () => relayOf.blockedReason(1)),
      watch(s, () => asynchronous.blockedReason()),
    ];
    outside.reason = null;
    for (const command of [relay, relayOf, asynchronous]) command.raiseCanExecuteChanged();
    for (const { announced } of over) expect(announced).toEqual([null]);
    gate.open = false;
    for (const { announced } of over) expect(announced).toEqual([null, "closed"]);
    // The query arms no command.
    expect(dependencyCountForTests(relay)).toBeNull();
  });

  it("delivers a raise inside a computed, commits nothing and reports it (R16.7)", async () => {
    const reported = captureRxUnhandledErrors();
    const s = services();
    const command = RelayCommand.builder().build();
    const raises = countRaises(command);
    let runs = 0;
    watch(s, () => {
      runs += 1;
      const allowed = command.canExecute();
      if (runs < 5) command.raiseCanExecuteChanged();
      return allowed;
    });
    expect(runs).toBe(1);
    expect(raises.count).toBe(1);
    await tick();
    expect(reported).toHaveLength(1);
    expect(reported[0]).toBeInstanceOf(ReactiveWriteError);
  });
});

describe("R10.1, R10.9 commands that a helper creates and owns", () => {
  it("are disposed with their view-model", () => {
    const vm = new Editor(services());
    vm.write({ text: "x" });
    expect(vm.saveCommand.canExecute()).toBe(true);
    vm.dispose();
    expect(vm.saveCommand.canExecute()).toBe(false);
    expect(vm.triggeredCommand.canExecute()).toBe(false);
    expect(vm.asyncCommand.canExecute()).toBe(false);
    expect(vm.external.observed).toBe(false);
    expect(stateOf(vm).framesToForget.size).toBe(0);
  });

  it("pass triggers and throwOnCancel through", async () => {
    const vm = new Editor(services());
    const raises = countRaises(vm.triggeredCommand);
    vm.external.next();
    expect(raises.count).toBe(1);
    const running = vm.asyncCommand.executeAsync();
    expect(vm.asyncCommand.isExecuting).toBe(true);
    vm.asyncCommand.cancel();
    await expect(running).rejects.toThrow("aborted");
    const swallowing = asyncRelayCommand(vm, (signal) =>
      new Promise((_, reject) => {
        signal.addEventListener("abort", () => reject(Object.assign(new Error("aborted"), { name: "AbortError" })));
      }),
    );
    const cancelled = swallowing.executeAsync();
    swallowing.cancel();
    await expect(cancelled).resolves.toBeUndefined();
    vm.dispose();
  });

  it("belong to the wrapped view-model when a forwarding decorator creates them (R3.8)", () => {
    class Decorated extends ForwardingComponentVM<number> {}
    const s = services();
    const inner = new Gate(s);
    const decorator = new Decorated(inner as never);
    const command = relayCommand(decorator, () => undefined);
    expect(stateOf(inner).framesToForget.size).toBe(1);
    inner.dispose();
    expect(command.canExecute()).toBe(false);
  });

  it("are disposed at once for a view-model that is disposed", () => {
    const vm = new ComponentVM(base(services(), "vm"));
    vm.dispose();
    expect(relayCommand(vm, () => undefined).canExecute()).toBe(false);
  });

  it("throw inside an evaluation frame and register nothing (R5.7)", () => {
    const s = services();
    const owner = new ComponentVM(base(s, "owner"));
    const trigger = new Subject<void>();
    const helpers: (() => unknown)[] = [
      () => relayCommand(owner, () => undefined, undefined, { triggers: [trigger] }),
      () => relayCommandOf<number>(owner, () => undefined, undefined, { triggers: [trigger] }),
      () => asyncRelayCommand(owner, () => Promise.resolve(), undefined, { triggers: [trigger] }),
    ];
    for (const helper of helpers) {
      expect(thrownBy(() => watch(s, helper).vm.value)).toBeInstanceOf(ReactiveWriteError);
    }
    expect(trigger.observed).toBe(false);
    expect(stateOf(owner).framesToForget.size).toBe(0);
  });

  it("run a task that is no change scope: its writes settle as they happen (R10.6)", () => {
    const s = services();
    const editor = new Editor(s);
    const { announced } = watch(s, () => `${editor.text}:${String(editor.locked)}`);
    const both = relayCommand(editor, () => {
      editor.write({ text: "a" });
      editor.write({ locked: true });
    });
    both.execute();
    expect(announced).toEqual(["a:false", "a:true"]);
  });
});

describe("R10.9 a disposed command", () => {
  it("keeps no edge and raises nothing more, and one of a disposed source is not raised (K1)", () => {
    const s = services();
    const gate = new Gate(s);
    const node = stateNodeOf(gate, "open");
    const command = RelayCommand.builder().predicate(() => gate.open).build();
    const raises = countRaises(command, () => command.canExecute());
    expect(command.canExecute()).toBe(true);
    expect(node.observers.size).toBe(1);
    gate.open = false;
    gate.open = true;
    expect(raises.count).toBe(2);
    command.dispose();
    expect(raises.count).toBe(3); // the final notification
    expect(node.observers.size).toBe(0);
    gate.open = false;
    expect(raises.count).toBe(3);

    const other = RelayCommand.builder().predicate(() => gate.open).build();
    const others = countRaises(other);
    expect(other.canExecute()).toBe(false);
    gate.dispose();
    gate.open = true;
    expect(others.count).toBe(0);
    expect(other.canExecute()).toBe(false); // the last value of the disposed gate
  });

  it("is dropped from the drain once its view-model published Disposed (R9.2)", () => {
    const s = services();
    const gate = new Gate(s);
    const owner = new ComponentVM(base(s, "owner"));
    const owned = relayCommand(owner, () => undefined, () => gate.open);
    const unowned = RelayCommand.builder().predicate(() => gate.open).build();
    const ownedRaises = countRaises(owned);
    const unownedRaises = countRaises(unowned);
    owned.canExecute();
    unowned.canExecute();
    // The owner has published Disposed, and has not disposed its command yet.
    s.hub.messages.subscribe((message) => {
      if (message.sender === owner) gate.open = false;
    });
    owner.dispose();
    expect(unownedRaises.count).toBe(1);
    expect(ownedRaises.count).toBe(1); // the final notification only
  });

  it("reaches the frames over it when its commit settles after the disposal", () => {
    const s = services();
    const inner = RelayCommand.builder().build();
    const outer = RelayCommand.builder().predicate(() => inner.canExecute()).build();
    const raises = countRaises(outer);
    expect(outer.canExecute()).toBe(true);
    change(new ComponentVM(base(s, "scope")), () => inner.dispose());
    expect(raises.count).toBe(1);
    expect(outer.canExecute()).toBe(false);
  });

  it.each([true, false])("takes effect inside its own predicate, and a computed follows it (native=%s)", (native) => {
    setNativeTrackingForTests(native);
    const gate = new Gate(services());
    let armed = false;
    const command: RelayCommand = RelayCommand.builder()
      .predicate(() => {
        if (armed) command.dispose();
        return gate.open;
      })
      .build();
    const outer = RelayCommand.builder().predicate(() => command.canExecute()).build();
    const raises = countRaises(outer);
    expect(outer.canExecute()).toBe(true);
    armed = true;
    expect(command.canExecute()).toBe(false);
    expect(raises.count).toBe(1);
    expect(outer.canExecute()).toBe(false);
    // The evaluation that disposed the command left no edge.
    expect(stateNodeOf(gate, "open").observers.size).toBe(0);
  });

  it("settles a computed that disposes the command that it reads", () => {
    const s = services();
    let armed = false;
    const command = RelayCommand.builder().build();
    const { vm } = watch(s, () => {
      const allowed = command.canExecute();
      if (armed) command.dispose();
      return allowed;
    });
    expect(vm.evaluations).toBe(1);
    armed = true;
    command.raiseCanExecuteChanged();
    expect(vm.evaluations).toBe(3);
    expect(vm.value).toBe(false);
  });
});

describe("R5.7, R16.7 the operations of a command inside a computed", () => {
  const relay = (runs: string[]): RelayCommand =>
    RelayCommand.builder()
      .task(() => {
        runs.push("run");
      })
      .build();
  const asynchronous = (runs: string[]): AsyncRelayCommand =>
    AsyncRelayCommand.builder()
      .task(() => {
        runs.push("run");
        return Promise.resolve();
      })
      .build();
  const confirmation = (runs: string[]): ConfirmationDecoratorCommand =>
    new ConfirmationDecoratorCommand(relay(runs), () => {
      runs.push("confirm");
      return Promise.resolve(true);
    });

  const refused: Record<string, (runs: string[]) => unknown> = {
    "RelayCommand.execute": (runs) => relay(runs).execute(),
    "RelayCommandOf.execute": (runs) => RelayCommandOf.builder<number>(() => runs.push("run")).build().execute(1),
    "AsyncRelayCommand.execute": (runs) => asynchronous(runs).execute(),
    "AsyncRelayCommand.executeAsync": (runs) => asynchronous(runs).executeAsync(),
    "AsyncRelayCommand.cancel": (runs) => asynchronous(runs).cancel(),
    "CompositeCommand.execute": (runs) => new CompositeCommand(relay(runs)).execute(),
    "DecoratorCommand.execute": (runs) =>
      new DecoratorCommand(relay(runs), { preExecute: () => runs.push("pre") }).execute(),
    "ConfirmationDecoratorCommand.execute": (runs) => confirmation(runs).execute(),
    "ConfirmationDecoratorCommand.executeAsync": (runs) => confirmation(runs).executeAsync(),
  };
  it.each(Object.entries(refused))("%s throws at the call and changes nothing", async (_name, operation) => {
    const runs: string[] = [];
    let error: unknown;
    watch(services(), () => {
      // A promise that rejects would not be the refusal: it is thrown at the call.
      error = thrownBy(() => operation(runs));
      return 0;
    });
    expect(error).toBeInstanceOf(ReactiveWriteError);
    await tick();
    expect(runs).toEqual([]);
  });

  it("each disposal takes effect (ADR-0479)", () => {
    const s = services();
    const inner = RelayCommand.builder().build();
    const relayOf = RelayCommandOf.builder<number>().build();
    const cases = [
      ...[
        RelayCommand.builder().build(),
        AsyncRelayCommand.builder().build(),
        new CompositeCommand(inner),
        new DecoratorCommand(inner),
        new ConfirmationDecoratorCommand(inner, () => Promise.resolve(true)),
      ].map((command) => ({ command, ask: () => command.canExecute() })),
      { command: relayOf, ask: () => relayOf.canExecute(1) },
    ];
    for (const { command, ask } of cases) {
      const raises = countRaises(command);
      const { vm } = watch(s, () => {
        command.dispose();
        return ask();
      });
      expect(vm.value).toBe(false);
      expect(raises.count).toBe(1);
    }
    expect(inner.canExecute()).toBe(true);
  });

  it("an execution or a disposal inside an effect adds no dependency to the effect", () => {
    const s = services();
    const gate = new Gate(s);
    const command = RelayCommand.builder()
      .predicate(() => gate.open)
      .task(() => void gate.open)
      .build();
    const asynchronousCommand = AsyncRelayCommand.builder()
      .predicate(() => gate.open)
      .task(() => {
        void gate.open;
        return Promise.resolve();
      })
      .build();
    const ending = RelayCommand.builder().build();
    ending.canExecuteChanged.subscribe({ next: () => void gate.open, complete: () => void gate.open });
    const effect = new StubEffect(stateOf(gate), () => {
      command.execute();
      asynchronousCommand.execute();
      ending.dispose();
    });
    effect.start();
    expect(effect.sources).toEqual([]);
  });
});

describe("R10.5 the execution state of an asynchronous command", () => {
  it("is not in the dependency set, and the predicate re-arms after the completion (K2)", async () => {
    const gate = new Gate(services());
    const run = deferred<void>();
    const start = AsyncRelayCommand.builder().task(() => run.promise).predicate(() => gate.open).build();
    const raises = countRaises(start, () => start.canExecute());
    expect(start.canExecute()).toBe(true);
    expect(dependencyCountForTests(start)).toBe(1);
    const done = start.executeAsync();
    expect(raises.count).toBe(1);
    // In flight the view asks again: the command answers without its predicate and keeps its set.
    expect(start.canExecute()).toBe(false);
    expect(dependencyCountForTests(start)).toBe(1);
    gate.open = false;
    expect(raises.count).toBe(2);
    run.resolve();
    await done;
    expect(raises.count).toBe(3);
    gate.open = true;
    expect(raises.count).toBe(4);
    expect(start.canExecute()).toBe(true);
  });

  it("reaches a computed over canExecute() at the start and at the completion, one settle each", async () => {
    const s = services();
    const run = deferred<void>();
    const command = AsyncRelayCommand.builder().task(() => run.promise).build();
    const { vm, announced } = watch(s, () => `${String(command.canExecute())}:${String(command.isExecuting)}`);
    const done = command.executeAsync();
    expect(announced).toEqual(["false:true"]);
    expect(vm.evaluations).toBe(2);
    run.resolve();
    await done;
    expect(announced).toEqual(["false:true", "true:false"]);
    expect(vm.evaluations).toBe(3);
  });

  it("keeps the native node of a command that is disposed while it runs, and drops its raise node", async () => {
    const s = services();
    const run = deferred<void>();
    const command = AsyncRelayCommand.builder().task(() => run.promise).build();
    const executing = watch(s, () => command.isExecuting);
    const allowed = watch(s, () => command.canExecute());
    const done = command.executeAsync();
    command.dispose();
    expect(allowed.announced).toEqual([false]);
    run.resolve();
    await done;
    expect(executing.announced).toEqual([true, false]);
  });

  it("does not follow a call that the predicate makes to its own command", () => {
    const gate = new Gate(services());
    const command: AsyncRelayCommand = AsyncRelayCommand.builder()
      .predicate(() => !command.canExecute() && gate.open)
      .build();
    const raises = countRaises(command, () => command.canExecute());
    expect(command.canExecute()).toBe(true);
    expect(dependencyCountForTests(command)).toBe(1);
    command.raiseCanExecuteChanged();
    expect(raises.count).toBe(1);
  });
});

describe("R9.3, R9.6 the raises in the drain", () => {
  it("converge without recursion when a listener writes what the predicate reads (R7)", () => {
    const s = services();
    class Counter extends ComponentVM {
      declare n: number;
      constructor() {
        super(base(s, "counter"));
        observable(this, { n: 0 });
      }
    }
    const vm = new Counter();
    const command = relayCommand(vm, () => undefined, () => vm.n > 5);
    let depth = 0;
    let deepest = 0;
    let raises = 0;
    command.canExecuteChanged.subscribe(() => {
      depth += 1;
      deepest = Math.max(deepest, depth);
      raises += 1;
      if (!command.canExecute()) vm.n += 1;
      depth -= 1;
    });
    expect(command.canExecute()).toBe(false);
    vm.n = 1;
    expect(vm.n).toBe(6);
    expect(raises).toBe(6);
    expect(deepest).toBe(1);
  });

  it("count toward the development bound, which names the command by its owner or by its class", () => {
    setReactiveDevelopmentDiagnostics(true);
    const s = services();
    const gate = new Gate(s);
    const owner = new ComponentVM(base(s, "owner"));
    const overflow = (command: RelayCommand): unknown => {
      const subscription = command.canExecuteChanged.subscribe(() => {
        command.canExecute();
        gate.open = !gate.open;
      });
      command.canExecute();
      const error = thrownBy(() => {
        gate.open = !gate.open;
      });
      subscription.unsubscribe();
      command.dispose();
      return error;
    };
    const owned = overflow(relayCommand(owner, () => undefined, () => gate.open));
    expect(owned).toBeInstanceOf(ReactiveOverflowError);
    expect(String(owned)).toMatch(/ComponentVM\(owner\):command#\d+ x\d+/);
    expect(String(overflow(RelayCommand.builder().predicate(() => gate.open).build()))).toMatch(
      /RelayCommand:command#\d+ x\d+/,
    );
  });
});

describe("§7.1 with the switch off", () => {
  it("a command keeps no set, raises as before and is still owned by its helper's view-model", () => {
    setTrackedPredicatesForTests(false);
    const s = services();
    const gate = new Gate(s);
    const command = relayCommand(gate, () => undefined, () => gate.open);
    const raises = countRaises(command);
    expect(command.canExecute()).toBe(true);
    gate.open = false;
    expect(raises.count).toBe(0);
    expect(dependencyCountForTests(command)).toBeNull();
    expect(stateOf(gate).framesToForget.size).toBe(0);
    command.raiseCanExecuteChanged();
    expect(raises.count).toBe(1);
    gate.dispose();
    expect(raises.count).toBe(2);
    expect(command.canExecute()).toBe(false);
  });
});
