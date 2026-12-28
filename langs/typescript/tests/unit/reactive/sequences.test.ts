// Reactions in the construct, destruct and rollback sequences of a view-model (phase 6, #2147): R13.1, R13.2, R12.12,
// R16.6 and ADR-0484, with both internal switches on. It ports the prototype cases of `reactions.test.ts` (R13 failures),
// `fix-r1.test.ts` (lifecycle windows), `fix-r2.test.ts` (R13.2, R12.10), `attack-r1-lifecycle` L1 to L7 and T1a to T1d
// (T2 is in `reactions.test.ts`) and `attack-r2-lifecycle` LC1 to LC5 and LC7.
import { Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  AggregateVM2,
  ComponentVM,
  type ComponentVMBase,
  CompositeVM,
  ConstructionStatus as S,
  ConstructionStatusChangedMessage,
  type IDispatcher,
  type IMessageHub,
  PropertyChangedMessage,
} from "../../../src/index.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { untracked } from "../../../src/reactive/graph.js";
import { change, effect, member, observable, reaction, whileConstructed } from "../../../src/reactive/helpers.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { ManualDispatcher } from "../../../src/testing/index.js";
import { captureRxUnhandledErrors } from "../../setup.js";
import { tick } from "./support.js";
import { base, type Services, services, thrownBy, useTrackedPredicates } from "./vmSupport.js";

useTrackedPredicates();

type Step = (() => void) | null;

interface PartOptions {
  readonly hub: IMessageHub;
  readonly dispatcher: IDispatcher;
  readonly name: string;
  readonly log: string[];
  readonly background?: boolean;
}

/** A view-model with one state key that logs its hooks as `<name>.construct`, and so on. */
class Part extends ComponentVM {
  declare n: number;
  readonly log: string[];
  onConstruct: Step = null;
  onDestruct: Step = null;

  constructor({ log, ...options }: PartOptions) {
    super(options);
    this.log = log;
    observable(this, { n: 0 });
  }

  get now(): string {
    return untracked(() => S[this.status]);
  }

  /** An effect that logs its runs and its cleanups as `<text>` and `end <text>`. */
  logging(text: string): void {
    effect(this, () => {
      this.log.push(text);
      return () => this.log.push(`end ${text}`);
    });
  }

  protected override _onConstruct(): void {
    this.log.push(`${this.name}.construct`);
    this.onConstruct?.();
  }

  protected override _onDestruct(): void {
    this.log.push(`${this.name}.destruct`);
    this.onDestruct?.();
  }
}

function setup(dispatcher?: IDispatcher) {
  const s = dispatcher === undefined ? services() : { ...services(), dispatcher };
  const log: string[] = [];
  return {
    s,
    log,
    part: (name: string, background = false) => new Part({ ...s, name, log, background }),
    take: () => log.splice(0),
  };
}

/** Logs the statuses that `vm` publishes on its hub as `<status>`. */
function logStatuses(s: Services, vm: ComponentVMBase, log: string[]): void {
  s.hub.messages.subscribe((message) => {
    if (message instanceof ConstructionStatusChangedMessage && message.sender === vm) log.push(S[message.status]);
  });
}

function fail(text: string): () => never {
  return () => {
    throw new Error(text);
  };
}

function pump(dispatcher: ManualDispatcher): void {
  while (dispatcher.queuedCount > 0) dispatcher.flushAll();
}

describe("R13.1 step 5 the starts of a construct", () => {
  it("come after the hook and the members, in index order, and before Constructed is published (L7)", () => {
    const { s, log, part, take } = setup();
    const owner = part("O");
    logStatuses(s, owner, log);
    owner.logging("effect:O");
    whileConstructed(owner, () => void log.push(`setup:O@${owner.now}`));
    member(owner, part("a")).logging("effect:a");
    member(owner, part("b")).logging("effect:b");
    owner.construct();
    expect(take()).toEqual([
      "Constructing",
      "O.construct",
      "a.construct",
      "effect:a",
      "b.construct",
      "effect:b",
      "effect:O",
      "setup:O@Constructing",
      "Constructed",
    ]);
  });

  it("a reaction registered in _onConstruct starts with them, and one copy of it lives (LC7)", () => {
    const { part, take } = setup();
    const vm = part("O");
    vm.onConstruct = () => {
      effect(vm, () => {
        vm.log.push(`${String(vm.n)}@${vm.now}`);
      });
    };
    vm.construct();
    vm.reconstruct();
    vm.reconstruct();
    take();
    vm.n = 1;
    expect(take()).toEqual(["1@Constructed"]);
    vm.destruct();
    expect(stateOf(vm).reactions).toEqual([]);
  });

  it("a member that a first run or a setup registers is constructed with the owner, and adds no run (L1, T1c)", () => {
    const { part, take } = setup();
    const owner = part("O");
    const late: Part[] = [];
    effect(owner, () => {
      owner.log.push(`run@${owner.now}`);
      if (late.length === 0) late.push(member(owner, part("M1")));
    });
    whileConstructed(owner, () => void late.push(member(owner, part("M2"))));
    owner.construct();
    expect(late.map(({ status }) => status)).toEqual([S.Constructed, S.Constructed]);
    expect(take()).toEqual(["O.construct", "run@Constructing", "M1.construct", "M2.construct"]);
  });

  it("a start that throws stops the started reactions, last in first out, and fails the construct (R16.6)", () => {
    const { s, log, part, take } = setup();
    const vm = part("O");
    logStatuses(s, vm, log);
    vm.logging("a");
    whileConstructed(vm, () => () => log.push("teardown:b"));
    let failing = true;
    effect(vm, () => {
      if (failing) throw new Error("first run failed");
    });
    vm.logging("never");
    expect(() => vm.construct()).toThrow("first run failed");
    expect(vm.status).toBe(S.Destructed);
    expect(take()).toEqual(["Constructing", "O.construct", "a", "teardown:b", "end a", "Destructed"]);
    vm.n = 1;
    expect(take()).toEqual([]);
    failing = false;
    vm.construct();
    expect(take()).toEqual(["Constructing", "O.construct", "a", "never", "Constructed"]);
  });

  it("a cleanup of a failed construct registers a reaction that never starts and leaves with that construct", () => {
    const { part, take } = setup();
    const vm = part("O");
    effect(vm, () => () => {
      effect(vm, () => void vm.log.push("late"));
    });
    const stop = effect(vm, fail("first run failed"));
    expect(() => vm.construct()).toThrow("first run failed");
    stop();
    vm.construct();
    expect(take()).toEqual(["O.construct", "O.construct"]);
  });

  it("an immediate handler that throws fails it too, and a select that throws does not (R12.4, R16.6)", async () => {
    const reported = captureRxUnhandledErrors();
    const { part } = setup();
    const vm = part("O");
    const stop = reaction(vm, () => vm.n, fail("handler failed"), { immediate: true });
    expect(() => vm.construct()).toThrow("handler failed");
    stop();
    reaction(vm, fail("select failed"), () => undefined, { immediate: true });
    vm.construct();
    expect(vm.status).toBe(S.Constructed);
    await tick();
    expect(reported.map(String)).toEqual(["Error: select failed"]);
  });

  it("a first run that writes what it read and then throws leaves no pending run", () => {
    const { part, take } = setup();
    const vm = part("O");
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}`);
      vm.n += 1;
      throw new Error("first run failed");
    });
    expect(() => vm.construct()).toThrow("first run failed");
    expect(take()).toEqual(["O.construct", "run:0"]);
  });

  it("a start that throws while the scope is open throws from the registration and stays registered (R12.12)", () => {
    const { part, take } = setup();
    const vm = part("O");
    vm.construct();
    const error = thrownBy(() =>
      effect(vm, () => {
        vm.log.push(`run:${String(vm.n)}`);
        if (vm.n === 0) throw new Error("start failed");
      }),
    );
    expect(String(error)).toBe("Error: start failed");
    vm.n = 1;
    expect(take()).toEqual(["O.construct", "run:0", "run:1"]);
    expect(vm.status).toBe(S.Constructed);
  });

  it("an overflow of the drain that a start began fails the construct, and later writes run nothing (R9.6)", () => {
    setReactiveDevelopmentDiagnostics(true);
    const { part } = setup();
    const vm = part("O");
    let runs = 0;
    let cleanups = 0;
    effect(vm, () => {
      runs += 1;
      vm.n += 1;
      return () => {
        cleanups += 1;
      };
    });
    const error = thrownBy(() => vm.construct());
    expect(error).toBeInstanceOf(ReactiveOverflowError);
    expect(String(error)).toMatch(/Part\(O\):effect#\d+ x\d+/);
    expect(vm.status).toBe(S.Destructed);
    expect(cleanups).toBe(runs);
    vm.n = 0;
    expect(cleanups).toBe(runs);
  });

  it("a start error wins over an error of its drain (R12.9)", () => {
    setReactiveDevelopmentDiagnostics(true);
    const { part } = setup();
    const vm = part("O");
    vm.construct();
    effect(vm, () => {
      if (vm.n > 0) vm.n += 1;
    });
    const error = thrownBy(() =>
      effect(vm, () => {
        vm.n = 1;
        throw new Error("start failed");
      }),
    );
    expect(String(error)).toBe("Error: start failed");
  });

  it("inside a change scope the starts run at once, and what they wrote is delivered at its exit", () => {
    const { part, take } = setup();
    const vm = part("O");
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}`);
      if (vm.n === 0) vm.n = 1;
    });
    change(vm, () => {
      vm.construct();
      vm.log.push(vm.now);
    });
    expect(take()).toEqual(["O.construct", "run:0", "Constructed", "run:1"]);
  });

  it("a view-model's first reaction starts at once while Constructed is being published", () => {
    const { s, part, take } = setup();
    const vm = new ComponentVM(base(s, "plain"));
    member(part("other"), part("unrelated")); // the sequences are installed, and `vm` has no record
    const log: string[] = [];
    s.hub.messages.subscribe((message) => {
      if (!(message instanceof ConstructionStatusChangedMessage) || message.status !== S.Constructed) return;
      effect(vm, () => void log.push(untracked(() => S[vm.status])));
    });
    vm.construct();
    expect(log).toEqual(["Constructed"]);
    expect(take()).toEqual([]);
  });

  it("a construct inside a drain delivers what its starts queued before Constructed is published (R9.8)", () => {
    const { s, part, take } = setup();
    const trigger = part("trigger");
    const vm = part("O");
    effect(vm, () => {
      vm.n = 1;
    });
    vm.propertyChanged.subscribe((name) => {
      if (name === "n") vm.log.push(`n@${vm.now}`);
    });
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.sender === trigger) vm.construct();
    });
    trigger.n = 1;
    expect(take()).toEqual(["O.construct", "n@Constructing"]);
  });
});

describe("R13.1 step 5 on the background and deferred paths", () => {
  it("a background view-model starts on the foreground and stops on the calling thread", () => {
    const dispatcher = new ManualDispatcher();
    const { s, log, part, take } = setup(dispatcher);
    const vm = part("O", true);
    logStatuses(s, vm, log);
    vm.logging("effect");
    vm.construct();
    dispatcher.flushBackground();
    expect(take()).toEqual(["Constructing", "O.construct"]);
    // Registered after the hook ran, it starts with the others.
    vm.logging("late");
    expect(take()).toEqual([]);
    dispatcher.flushForeground();
    expect(take()).toEqual(["effect", "late", "Constructed"]);
    vm.destruct();
    expect(take()).toEqual(["Destructing", "end late", "end effect"]);
    pump(dispatcher);
    expect(take()).toEqual(["O.destruct", "Destructed"]);
  });

  it("a background start that fails rolls back, and the scheduler gets the error", () => {
    const dispatcher = new ManualDispatcher();
    const { part, take } = setup(dispatcher);
    const vm = part("O", true);
    vm.logging("effect");
    whileConstructed(vm, fail("setup failed"));
    vm.construct();
    dispatcher.flushBackground();
    expect(() => pump(dispatcher)).toThrow("setup failed");
    expect(vm.status).toBe(S.Destructed);
    expect(take()).toEqual(["O.construct", "effect", "end effect"]);
    pump(dispatcher);
    expect(() => vm.construct()).not.toThrow(); // the in-flight guard was released
  });

  it("the starts wait for a background member and for a background child, and a failing one rolls back", () => {
    const dispatcher = new ManualDispatcher();
    const { s, log, part, take } = setup(dispatcher);
    const list = new CompositeVM<ComponentVMBase>(base(s, "list"));
    logStatuses(s, list, log);
    list.add(part("child", true));
    member(list, part("member", true));
    let failing = false;
    effect(list, () => {
      log.push(`effect@${untracked(() => S[list.status])}`);
      if (failing) throw new Error("start failed");
    });
    list.construct();
    expect(take()).toEqual(["Constructing"]);
    pump(dispatcher);
    expect(take()).toEqual(["child.construct", "member.construct", "effect@Constructing", "Constructed"]);
    list.destruct();
    pump(dispatcher);
    take();
    failing = true;
    list.construct();
    expect(() => pump(dispatcher)).toThrow("start failed");
    pump(dispatcher);
    expect(list.status).toBe(S.Destructed);
    expect(take().slice(-2)).toEqual(["effect@Constructing", "Destructed"]);
  });

  it("an aggregate and a composite start their reactions while Constructing (ADR-0484)", () => {
    const { s, log, part, take } = setup();
    const pair = new AggregateVM2<Part, Part>({
      ...base(s, "pair"),
      factory1: () => part("S1"),
      factory2: () => part("S2"),
    });
    const list = new CompositeVM<ComponentVMBase>({ ...base(s, "list"), autoConstructOnAdd: true });
    list.add(part("C"));
    for (const container of [pair, list]) {
      whileConstructed(container, () => void log.push(`setup@${untracked(() => S[container.status])}`));
      container.construct();
    }
    expect(take()).toEqual(["S1.construct", "S2.construct", "setup@Constructing", "C.construct", "setup@Constructing"]);
    // A child that a setup adds joins an autoconstructing container.
    list.destruct();
    whileConstructed(list, () => list.add(part("late")));
    list.construct();
    expect([...list].map(({ status }) => status)).toEqual([S.Constructed, S.Constructed]);
  });
});

describe("R13.2 the destruct", () => {
  it("stops the reactions, last in first out, before the members and the hook, while the members are Constructed", () => {
    const { s, log, part, take } = setup();
    const owner = part("O");
    const connection = member(owner, part("M"));
    logStatuses(s, owner, log);
    effect(owner, () => () => log.push(`cleanup@${connection.now}`)); // LC1
    whileConstructed(owner, () => () => log.push(`teardown@${connection.now}`)); // LC2
    owner.construct();
    take();
    owner.destruct();
    expect(take()).toEqual([
      "Destructing",
      "teardown@Constructed",
      "cleanup@Constructed",
      "M.destruct",
      "O.destruct",
      "Destructed",
    ]);
    owner.construct();
    take();
    owner.reconstruct();
    expect(take()).toEqual([
      "Destructing",
      "teardown@Constructed",
      "cleanup@Constructed",
      "M.destruct",
      "O.destruct",
      "Destructed",
      "Constructing",
      "O.construct",
      "M.construct",
      "Constructed",
    ]);
  });

  it("runs no effect during the publication of Destructing, and a reaction registered then waits (L2)", () => {
    const { s, part, take } = setup();
    const vm = part("O");
    reaction(vm, () => vm.n, (n) => vm.log.push(`alive:${String(n)}@${vm.now}`), { alive: true });
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}`);
    });
    vm.construct();
    let registered = false;
    s.hub.messages.subscribe((message) => {
      if (!(message instanceof ConstructionStatusChangedMessage) || message.status !== S.Destructing) return;
      vm.n = 5;
      if (!registered) effect(vm, () => void vm.log.push(`late@${vm.now}`));
      registered = true;
    });
    vm.onDestruct = () => {
      vm.n = 6;
    };
    vm.destruct();
    expect(take()).toEqual(["O.construct", "run:0", "alive:5@Destructing", "O.destruct", "alive:6@Destructing"]);
    vm.construct();
    expect(take()).toEqual(["O.construct", "run:6", "late@Constructing"]);
  });

  it("rolled back by its hook, it restarts each stopped reaction once, and one registered meanwhile", () => {
    const { part, take } = setup();
    const vm = part("O");
    whileConstructed(vm, () => {
      vm.log.push("setup");
      return () => vm.log.push("teardown");
    });
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}@${vm.now}`);
    });
    vm.construct();
    take();
    vm.onDestruct = () => {
      vm.n = 42;
      effect(vm, () => void vm.log.push(`meanwhile@${vm.now}`));
      throw new Error("destruct failed");
    };
    expect(() => vm.destruct()).toThrow("destruct failed");
    expect(vm.status).toBe(S.Constructed);
    expect(take()).toEqual(["teardown", "O.destruct", "setup", "run:42@Constructed", "meanwhile@Constructed"]);
    vm.n = 43;
    expect(take()).toEqual(["run:43@Constructed"]);
  });

  it("rolled back by a member, it restarts the reactions, and a member that destructed stays Destructed", () => {
    const { part } = setup();
    const owner = part("O");
    const fragile = member(owner, part("fragile"));
    const second = member(owner, part("second"));
    fragile.onDestruct = fail("member failed");
    const raw = new Subject<number>();
    whileConstructed(owner, () => raw.subscribe((value) => owner.log.push(`raw:${String(value)}`)));
    effect(owner, () => void owner.log.push(`second:${String(second.isConstructed)}`));
    owner.construct();
    raw.next(1);
    owner.log.length = 0;
    expect(() => owner.destruct()).toThrow("member failed");
    expect([owner.status, second.status]).toEqual([S.Constructed, S.Destructed]);
    raw.next(2);
    expect(owner.log.filter((text) => !text.includes("."))).toEqual(["second:false", "raw:2"]);
  });

  it("a restart that fails is reported, and the destruct keeps its own error (R13.2)", async () => {
    const reported = captureRxUnhandledErrors();
    const { part, take } = setup();
    const vm = part("O");
    let starts = 0;
    whileConstructed(vm, () => {
      starts += 1;
      if (starts === 2) throw new Error("restart failed");
    });
    vm.logging("effect");
    vm.construct();
    take();
    vm.onDestruct = fail("destruct failed");
    expect(() => vm.destruct()).toThrow("destruct failed");
    expect(vm.status).toBe(S.Constructed);
    expect(take()).toEqual(["end effect", "O.destruct", "effect"]);
    await tick();
    expect(reported.map(String)).toEqual(["Error: restart failed"]);
  });

  it("a construct-scoped reaction survives a destruct that rolls back, and a completed one removes it (R12.10)", () => {
    const { part, take } = setup();
    const vm = part("O");
    vm.onConstruct = () => {
      effect(vm, () => {
        vm.log.push(`run:${String(vm.n)}`);
      });
    };
    vm.construct();
    vm.onDestruct = fail("destruct failed");
    expect(() => vm.destruct()).toThrow("destruct failed");
    take();
    vm.n = 1;
    expect(take()).toEqual(["run:1"]);
    vm.onDestruct = null;
    vm.destruct();
    vm.construct();
    take();
    vm.n = 2;
    expect(take()).toEqual(["run:2"]);
  });

  it("a construct that rolls back removes the reactions that it registered", () => {
    const { part } = setup();
    const vm = part("O");
    vm.onConstruct = () => {
      vm.logging("scoped");
      throw new Error("construct failed");
    };
    expect(() => vm.construct()).toThrow("construct failed");
    expect(stateOf(vm).reactions).toEqual([]);
  });

  it("a failed publication of Destructing leaves no reaction paused, and a marked one runs once", () => {
    const { s, log } = setup();
    // A hub whose own observer throws, as a host's hub can.
    let failing = false;
    let onDestructing: Step = null;
    const hub = new Proxy(s.hub, {
      get: (target, key) => {
        if (key !== "send") return Reflect.get(target, key, target) as unknown;
        return (message: unknown) => {
          target.send(message as never);
          if (message instanceof ConstructionStatusChangedMessage && message.status === S.Destructing) {
            onDestructing?.();
            if (failing) throw new Error("send failed");
          }
        };
      },
    });
    const vm = new Part({ hub, dispatcher: s.dispatcher, name: "O", log });
    effect(vm, () => {
      log.push(`run:${String(vm.n)}`);
      return () => log.push("cleanup");
    });
    vm.construct();
    failing = true;
    onDestructing = () => {
      vm.n = 7;
    };
    expect(() => vm.destruct()).toThrow("send failed");
    expect(vm.status).toBe(S.Constructed);
    expect(log.splice(0)).toEqual(["O.construct", "run:0", "cleanup", "run:7"]);
    vm.n = 8;
    expect(log.splice(0)).toEqual(["cleanup", "run:8"]);
    failing = false;
    vm.destruct();
    expect(log).toEqual(["cleanup", "O.destruct"]);
  });

  it("a cleanup that disposes its view-model ends it Disposed, and no hook runs (DD6)", () => {
    const { part, take } = setup();
    for (const operation of ["destruct", "reconstruct"] as const) {
      const vm = part("O");
      effect(vm, () => {
        vm.log.push(`run:${String(vm.n)}`);
        return () => {
          vm.log.push("cleanup");
          vm.dispose();
        };
      });
      whileConstructed(vm, () => () => vm.log.push("teardown"));
      vm.construct();
      take();
      vm[operation]();
      vm.n = 1;
      expect(vm.status).toBe(S.Disposed);
      expect(take()).toEqual(["teardown", "cleanup"]);
    }
  });

  it("a member that another member's destruct registers waits for the next construct (LC4)", () => {
    const { part } = setup();
    const owner = part("O");
    let late: Part | null = null;
    member(owner, part("first")).onDestruct = () => {
      late ??= member(owner, part("late"));
    };
    owner.construct();
    owner.destruct();
    expect(late).toMatchObject({ status: S.Destructed });
    owner.construct();
    expect(late).toMatchObject({ status: S.Constructed });
  });
});

describe("R5.7 library calls inside an effect add no hidden dependency (T1)", () => {
  it("a dispose, a construct, a reconstruct and a container change of other view-models", () => {
    const { s, part } = setup();
    const item = part("item");
    const child = part("child");
    member(child, part("leaf"));
    const list = new CompositeVM<ComponentVMBase>(base(s, "list"));
    const driver = part("driver");
    let runs = 0;
    effect(driver, () => {
      runs += 1;
      if (item.n > 0) item.dispose();
      if (driver.n === 0) child.construct();
      else if (driver.n === 1) child.reconstruct();
      else if (driver.n === 2) list.add(part("row"));
    });
    driver.construct();
    item.n = 1;
    expect(runs).toBe(2);
    driver.n = 1;
    expect(runs).toBe(3);
    child.destruct();
    expect(runs).toBe(3);
    driver.n = 2;
    list.construct();
    expect(runs).toBe(4);
  });
});
