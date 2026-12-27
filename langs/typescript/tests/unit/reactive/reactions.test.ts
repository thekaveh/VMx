// Reactions (phase 6, #2147): the kinds, their registration timing and scopes, their handles and their runs (R12, R9.2,
// R16.5), with both internal switches on. It ports the prototype cases of `reactions.test.ts`, `fix-r2.test.ts` (R12.3,
// R12.10), `rules.test.ts` (R12.8, the reaction part of R3.8), `attack-r1-reentrancy` R1 to R6 and
// `attack-r2-reentrancy` RR1 to RR5; R7 is in `commands.test.ts`. The sequences of a construct and a destruct are in
// `sequences.test.ts`, and the disposal in `disposal.test.ts`.
import { Subscription } from "rxjs";
import { describe, expect, it } from "vitest";
import { ComponentVM, ConstructionStatus as S, ForwardingComponentVM, PropertyChangedMessage } from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { untracked } from "../../../src/reactive/graph.js";
import { computed, effect, observable, reaction, signal, whileConstructed } from "../../../src/reactive/helpers.js";
import { setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { captureRxUnhandledErrors } from "../../setup.js";
import { tick } from "./support.js";
import {
  base,
  captureReports,
  hubLog,
  type Services,
  services,
  Source,
  thrownBy,
  useTrackedPredicates,
} from "./vmSupport.js";

useTrackedPredicates();

/** A view-model with one state key and a log. */
class Host extends ComponentVM {
  declare n: number;
  readonly log: string[] = [];

  constructor(s: Services = services(), name = "host") {
    super(base(s, name));
    observable(this, { n: 0 });
  }

  /** The status, read without a dependency. */
  get now(): string {
    return untracked(() => S[this.status]);
  }
}

function observersOf(vm: ComponentVM, name: string): number {
  return stateOf(vm).entries.get(name)!.node.observers.size;
}

describe("R12.1, R12.2 the reaction scope", () => {
  it("a reaction registered in the constructor starts at the construct, not before", () => {
    const vm = new Host();
    effect(vm, () => {
      vm.log.push(`effect:${String(vm.n)}`);
    });
    vm.n = 1;
    expect(vm.log).toEqual([]);
    vm.construct();
    expect(vm.log).toEqual(["effect:1"]);
  });

  it("registered while constructed it starts at once, while destructed at the next construct, after the disposal never", () => {
    const vm = new Host();
    vm.construct();
    effect(vm, () => {
      vm.log.push(`now:${String(vm.n)}`);
    });
    expect(vm.log).toEqual(["now:0"]);
    vm.destruct();
    effect(vm, () => {
      vm.log.push(`later:${String(vm.n)}`);
    });
    expect(vm.log).toEqual(["now:0"]);
    vm.construct();
    expect(vm.log).toEqual(["now:0", "now:0", "later:0"]);
    vm.dispose();
    const inert = effect(vm, () => {
      vm.log.push("never");
    });
    inert();
    expect(vm.log).toHaveLength(3);
    expect(stateOf(vm).reactions).toEqual([]);
  });

  it("runs only while constructed, and the first run sees Constructing", () => {
    const vm = new Host();
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}@${vm.now}`);
    });
    vm.n = 1;
    vm.construct();
    vm.n = 2;
    vm.destruct();
    vm.n = 3;
    expect(vm.log).toEqual(["run:1@Constructing", "run:2@Constructed"]);
  });

  it("an effect that reads isConstructed runs again at Constructed, and never while Destructing (LC6, T2)", () => {
    const vm = new Host();
    effect(vm, () => {
      vm.log.push(`${String(vm.isConstructed)}@${vm.now}`);
    });
    vm.construct();
    vm.destruct();
    expect(vm.log).toEqual(["false@Constructing", "true@Constructed"]);
  });
});

describe("R12.3 effect", () => {
  it("runs again after its cleanup when a dependency changes, cleans up at its stop, and may write", () => {
    const vm = new Host();
    const mirror = signal(vm, 0);
    effect(vm, () => {
      const { n } = vm;
      vm.log.push(`run:${String(n)}`);
      mirror.value = n * 10;
      return () => vm.log.push(`cleanup:${String(n)}`);
    });
    vm.construct();
    vm.n = 1;
    expect(mirror.peek()).toBe(10);
    vm.destruct();
    vm.n = 2;
    expect(vm.log.splice(0)).toEqual(["run:0", "cleanup:0", "run:1", "cleanup:1"]);
    vm.construct();
    expect(vm.log).toEqual(["run:2"]);
    expect(mirror.peek()).toBe(20);
  });

  it.each([true, false])("a cleanup records no dependency of the frame that stops it (native tracking %s)", (native) => {
    setNativeTrackingForTests(native);
    const s = services();
    const vm = new Host(s);
    const source = new Source(s);
    effect(vm, () => () => void source.n);
    vm.construct();
    const driver = new Host(s, "driver");
    effect(driver, () => {
      if (vm.status === S.Constructed) vm.destruct();
    });
    driver.construct();
    expect(vm.status).toBe(S.Destructed);
    expect(observersOf(source, "n")).toBe(0);
  });

  it("an asynchronous effect is tracked up to its first await, and its rejection goes to the stream-fed route", async () => {
    captureReports();
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    let runs = 0;
    effect(vm, (async () => {
      runs += 1;
      if (vm.n > 0) throw new Error("async effect failed");
      await Promise.resolve();
      void vm.now;
    }) as unknown as () => void);
    vm.construct();
    vm.n = 1;
    await tick(); // the rejection
    await tick(); // its report
    expect(runs).toBe(2);
    expect(reported.map(String)).toEqual(["Error: async effect failed"]);
    vm.destruct(); // the promise is no cleanup
    await tick();
    expect(reported).toHaveLength(1);
  });

  it("a run that throws is reported, and the effect stays active with the reads that it made (R16.5)", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}`);
      if (vm.n === 1) throw new Error("run failed");
    });
    vm.construct();
    vm.n = 1;
    vm.n = 2;
    await tick();
    expect(vm.log).toEqual(["run:0", "run:1", "run:2"]);
    expect(reported.map(String)).toEqual(["Error: run failed"]);
  });
});

describe("R12.4 reaction", () => {
  function record(vm: Host): (value: unknown, previous: unknown) => void {
    return (value, previous) => vm.log.push(`${String(previous)}->${String(value)}`);
  }

  it("delivers the value and the previous one for a change by its equality, and a restart takes a new reference", () => {
    const vm = new Host();
    reaction(vm, () => vm.n % 10, record(vm));
    vm.construct();
    vm.n = 1;
    vm.n = 11;
    vm.n = 2;
    vm.destruct();
    vm.n = 3;
    vm.construct();
    vm.n = 4;
    expect(vm.log).toEqual(["0->1", "1->2", "3->4"]);
  });

  it("with immediate it also delivers at each start, with the last delivered value as the previous one", () => {
    const vm = new Host();
    reaction(vm, () => vm.n, record(vm), { immediate: true });
    vm.construct();
    vm.n = 5;
    vm.destruct();
    vm.n = 7;
    vm.construct();
    expect(vm.log).toEqual(["0->0", "0->5", "5->7"]);
  });

  it("compares with its own equality, which adds no dependency (R6.10)", () => {
    const vm = new Host();
    const tolerance = signal(vm, 2);
    let compared = 0;
    const equals = (a: number, b: number): boolean => {
      compared += 1;
      return Math.abs(a - b) < tolerance.value;
    };
    reaction(vm, () => vm.n, record(vm), { equals });
    vm.construct();
    vm.n = 1;
    tolerance.value = 0;
    expect(compared).toBe(1);
    vm.n = 3;
    expect(vm.log).toEqual(["0->3"]);
  });

  it("a select that throws is reported, and an immediate start makes its delivery at the first success (R12.4)", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    const select = (): number => {
      if (vm.n < 2) throw new Error(`select ${String(vm.n)}`);
      return vm.n;
    };
    reaction(vm, select, (value, previous) => vm.log.push(`immediate ${String(previous)}->${String(value)}`), {
      immediate: true,
    });
    reaction(vm, select, (value, previous) => vm.log.push(`plain ${String(previous)}->${String(value)}`));
    vm.construct();
    vm.n = 1;
    vm.n = 2;
    vm.n = 3;
    await tick();
    expect(vm.log).toEqual(["immediate 2->2", "immediate 2->3", "plain 2->3"]);
    expect(reported.map(String)).toEqual(["Error: select 0", "Error: select 0", "Error: select 1", "Error: select 1"]);
  });

  it("a handler that throws is reported and does not loop, and the reference is the new value (R16.5)", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    reaction(
      vm,
      () => vm.n,
      (value, previous) => {
        vm.log.push(`${String(previous)}->${String(value)}`);
        if (value === 1) throw new Error("handler failed");
      },
    );
    vm.construct();
    vm.n = 1;
    vm.n = 2;
    await tick();
    expect(vm.log).toEqual(["0->1", "1->2"]);
    expect(reported.map(String)).toEqual(["Error: handler failed"]);
  });

  it("a restart whose select throws has no reference, so the first success after it delivers nothing", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    const select = (): number => {
      if (vm.n === 1) throw new Error("select failed");
      return vm.n;
    };
    reaction(vm, select, (value, previous) => vm.log.push(`${String(previous)}->${String(value)}`));
    vm.construct();
    vm.destruct();
    expect(observersOf(vm, "n")).toBe(0);
    vm.n = 1;
    vm.construct();
    vm.n = 2;
    vm.n = 3;
    await tick();
    expect(vm.log).toEqual(["2->3"]);
    expect(reported).toHaveLength(1);
  });

  it("the previous value of an immediate start is the last one that the handler received, also when it threw", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    reaction(
      vm,
      () => vm.n,
      (value, previous) => {
        vm.log.push(`${String(previous)}->${String(value)}`);
        if (value === 2) throw new Error("handler failed");
      },
      { immediate: true },
    );
    vm.construct();
    vm.n = 2;
    vm.destruct();
    vm.n = 3;
    vm.construct();
    await tick();
    expect(vm.log).toEqual(["0->0", "0->2", "2->3"]);
    expect(reported).toHaveLength(1);
  });

  it("a handler records no dependency, and a write in the select throws (R16.7)", async () => {
    const reported = captureRxUnhandledErrors();
    const vm = new Host();
    const other = signal(vm, 0);
    reaction(vm, () => vm.n, () => vm.log.push(`handler:${String(other.value)}`));
    reaction(
      vm,
      () => {
        other.value = 9;
        return 0;
      },
      () => undefined,
    );
    vm.construct();
    vm.n = 1;
    other.value = 1;
    expect(vm.log).toEqual(["handler:0"]);
    await tick();
    expect(reported).toHaveLength(1);
    expect(reported[0]).toBeInstanceOf(ReactiveWriteError);
  });
});

describe("R12.5 an alive reaction", () => {
  it("runs from the activation in every status until the disposal starts, with no immediate run", () => {
    const vm = new Host();
    reaction(vm, () => vm.n, (value) => vm.log.push(`alive:${String(value)}@${vm.now}`), { alive: true, immediate: true });
    vm.n = 1;
    expect(vm.log).toEqual([]); // not active before the activation
    activate(vm);
    vm.n = 2;
    vm.construct();
    vm.n = 3;
    vm.destruct();
    vm.n = 4;
    vm.dispose();
    vm.n = 5;
    expect(vm.log).toEqual(["alive:2@Destructed", "alive:3@Constructed", "alive:4@Destructed"]);
  });

  it("registered on an activated view-model it starts at once, and it is never construct-scoped", () => {
    const vm = new (class extends Host {
      protected override _onConstruct(): void {
        if (this.log.length === 0) reaction(this, () => this.n, (value) => this.log.push(`n=${String(value)}`), { alive: true });
        this.log.push("construct");
      }
    })();
    vm.construct();
    vm.destruct();
    vm.n = 1;
    expect(vm.log).toEqual(["construct", "n=1"]);
  });

  it("starts after the baselines of the activation, whose computeds it can read", () => {
    const s = services();
    class Doubled extends Host {
      constructor() {
        super(s);
        computed(this, "twice");
        reaction(this, () => this.twice, (value) => this.log.push(String(value)), { alive: true });
      }

      get twice(): number {
        this.log.push("evaluate");
        return this.n * 2;
      }
    }
    const vm = new Doubled();
    activate(vm);
    expect(vm.log).toEqual(["evaluate"]);
    vm.n = 2;
    expect(vm.log).toEqual(["evaluate", "evaluate", "4"]);
  });
});

describe("R12.6 whileConstructed", () => {
  it("runs its setup once per start, untracked, and releases each shape of resource at the stop", () => {
    const vm = new Host();
    const log = (text: string) => (): void => void vm.log.push(text);
    whileConstructed(vm, () => {
      vm.log.push(`setup:${String(vm.n)}`);
      return log("function");
    });
    whileConstructed(vm, () => ({ dispose: log("dispose") }));
    whileConstructed(vm, () => new Subscription(log("unsubscribe")));
    whileConstructed(vm, () => undefined);
    vm.construct();
    vm.n = 1;
    vm.destruct();
    // Last in, first out (R12.7).
    expect(vm.log.splice(0)).toEqual(["setup:0", "unsubscribe", "dispose", "function"]);
    vm.construct();
    expect(vm.log).toEqual(["setup:1"]);
  });

  it("a cleanup, a teardown or a release that throws is swallowed, and the others run (R12.8)", () => {
    const vm = new Host();
    const failing = (): never => {
      throw new Error("teardown failed");
    };
    whileConstructed(vm, () => () => vm.log.push("first"));
    whileConstructed(vm, () => failing);
    whileConstructed(vm, () => ({ dispose: failing }));
    effect(vm, () => failing);
    vm.construct();
    vm.destruct();
    expect(vm.log).toEqual(["first"]);
    vm.construct();
    vm.dispose();
    expect(vm.log).toEqual(["first", "first"]);
  });
});

describe("R12.10 registration scopes and handles", () => {
  it("each helper returns a handle that removes its reaction for good, once", () => {
    const vm = new Host();
    const handles = [
      effect(vm, () => {
        vm.log.push(`effect:${String(vm.n)}`);
        return () => vm.log.push("cleanup");
      }),
      reaction(vm, () => vm.n, (value) => vm.log.push(`reaction:${String(value)}`)),
      whileConstructed(vm, () => () => vm.log.push("teardown")),
    ];
    vm.construct();
    vm.n = 1;
    for (const handle of [...handles, ...handles]) handle();
    vm.n = 2;
    vm.destruct();
    vm.construct();
    vm.n = 3;
    expect(vm.log).toEqual(["effect:0", "cleanup", "effect:1", "reaction:1", "cleanup", "teardown"]);
    expect(stateOf(vm).reactions).toEqual([]);
    expect(observersOf(vm, "n")).toBe(0);
  });

  it("a registration and a handle call inside a computed throw, and change nothing (R16.7)", () => {
    const vm = new Host();
    const stop = effect(vm, () => {
      vm.log.push(`run:${String(vm.n)}`);
    });
    vm.construct();
    class Meddler extends ComponentVM {
      readonly attempts: unknown[] = [];

      constructor() {
        super(base(services(), "meddler"));
        computed(this, "value");
      }

      get value(): number {
        this.attempts.push(
          thrownBy(stop),
          thrownBy(() => effect(vm, () => undefined)),
          thrownBy(() => reaction(vm, () => 0, () => undefined)),
          thrownBy(() => whileConstructed(vm, () => undefined)),
        );
        return 0;
      }
    }
    const meddler = new Meddler();
    activate(meddler);
    expect(meddler.attempts).toHaveLength(4);
    for (const attempt of meddler.attempts) expect(attempt).toBeInstanceOf(ReactiveWriteError);
    vm.n = 1;
    expect(vm.log).toEqual(["run:0", "run:1"]);
    expect(stateOf(vm).reactions).toHaveLength(1);
  });

  it("an effect that registers an effect on each run keeps only the inner effect of its latest run (RR5)", () => {
    const vm = new Host();
    const mode = signal(vm, "a");
    effect(vm, () => {
      const outer = mode.value;
      effect(vm, () => {
        vm.log.push(`${outer}:${String(vm.n)}`);
        return () => vm.log.push(`end ${outer}`);
      });
    });
    vm.construct();
    mode.value = "b";
    expect(vm.log.splice(0)).toEqual(["a:0", "end a", "b:0"]);
    vm.n = 1;
    expect(vm.log.splice(0)).toEqual(["end b", "b:1"]);
    // The stop of the outer effect ends the inner one, and the next start registers it again.
    vm.destruct();
    vm.n = 2;
    vm.construct();
    vm.n = 3;
    expect(vm.log).toEqual(["end b", "b:2", "end b", "b:3"]);
  });

  it("what a handler, a setup and a nested run registered ends with it, the deepest first", () => {
    const vm = new Host();
    const teardown = (text: string) => (): (() => void) => () => vm.log.push(text);
    const stop = effect(vm, () => {
      whileConstructed(vm, () => {
        whileConstructed(vm, teardown("deep"));
        return () => vm.log.push("middle");
      });
      whileConstructed(vm, teardown("last"));
      return () => vm.log.push("outer");
    });
    reaction(vm, () => vm.n, (value) => void whileConstructed(vm, teardown(`handler ${String(value)}`)));
    vm.construct();
    stop();
    expect(vm.log.splice(0)).toEqual(["last", "deep", "middle", "outer"]);
    vm.n = 1;
    vm.n = 2;
    expect(vm.log).toEqual(["handler 1"]);
    vm.destruct();
    expect(vm.log).toEqual(["handler 1", "handler 2"]);
    expect(stateOf(vm).reactions).toHaveLength(1);
  });

  it("a reaction that a run registers on another view-model does not belong to that run", () => {
    const s = services();
    const vm = new Host(s);
    const other = new Host(s, "other");
    other.construct();
    let registered = false;
    effect(vm, () => {
      void vm.n;
      if (!registered) effect(other, () => void other.log.push(String(other.n)));
      registered = true;
    });
    vm.construct();
    vm.destruct();
    other.n = 1;
    expect(other.log).toEqual(["0", "1"]);
  });

  it("a cleanup that a run returns after it removed its own reaction runs at once, and each cleanup runs once", () => {
    const vm = new Host();
    const stop: () => void = effect(vm, () => {
      const { n } = vm;
      if (n === 1) stop();
      return () => vm.log.push(`cleanup:${String(n)}`);
    });
    vm.construct();
    vm.n = 1;
    vm.n = 2;
    expect(vm.log).toEqual(["cleanup:0", "cleanup:1"]);
    expect(observersOf(vm, "n")).toBe(0);

    vm.destruct();
    const unset: () => void = whileConstructed(vm, () => {
      unset();
      return () => vm.log.push("teardown");
    });
    vm.log.length = 0;
    vm.construct();
    expect(vm.log).toEqual(["teardown"]);
  });

  it("a run that restarts its own reaction keeps the reads and the cleanup of the new start only", () => {
    const vm = new Host();
    const other = signal(vm, 0);
    effect(vm, () => {
      const { n } = vm;
      vm.log.push(`run:${String(n)}`);
      if (n === 1) {
        vm.n = 2;
        vm.reconstruct();
        void other.value; // a read of the superseded run
      }
      return () => vm.log.push(`cleanup:${String(n)}`);
    });
    vm.construct();
    vm.n = 1;
    expect(vm.log.splice(0)).toEqual(["run:0", "cleanup:0", "run:1", "run:2", "cleanup:1"]);
    other.value = 1;
    expect(vm.log).toEqual([]);
    vm.n = 3;
    vm.destruct();
    expect(vm.log).toEqual(["cleanup:2", "run:3", "cleanup:3"]);
  });

  it("a forwarding decorator registers on the view-model that it wraps (R3.8)", () => {
    const s = services();
    const inner = new Host(s);
    const decorator = new ForwardingComponentVM(inner as never);
    effect(decorator, () => {
      inner.log.push(`run:${String(inner.n)}`);
    });
    expect(stateOf(inner).reactions).toHaveLength(1);
    inner.construct();
    inner.n = 1;
    inner.dispose();
    expect(inner.log).toEqual(["run:0", "run:1"]);
  });
});

describe("R12.9, R9.2, R9.3 starts and runs in the drain", () => {
  /** An effect that sets the flag that it read on its first run, and then reads `other`. */
  class Normalizer extends Host {
    declare flag: boolean;
    declare other: number;

    constructor(register: boolean) {
      super();
      observable(this, { flag: false, other: 0 });
      if (register) this.track();
    }

    track(): void {
      effect(this, () => {
        const { flag } = this;
        this.log.push(`enter:${String(flag)}`);
        if (!flag) this.flag = true;
        else this.log.push(`other:${String(this.other)}`);
        this.log.push(`exit:${String(flag)}`);
      });
    }
  }
  const SEQUENTIAL = ["enter:false", "exit:false", "enter:true", "other:0", "exit:true"];

  it("a first run completes before the run that it caused starts, at a construct and at a registration (R1, R2)", () => {
    const atConstruct = new Normalizer(true);
    atConstruct.construct();
    expect(atConstruct.log).toEqual(SEQUENTIAL);
    const late = new Normalizer(false);
    late.construct();
    late.track();
    expect(late.log.splice(0)).toEqual(SEQUENTIAL);
    // The effect keeps the dependencies of its latest run.
    late.other = 1;
    expect(late.log).toEqual(["enter:true", "other:1", "exit:true"]);
  });

  it("every cleanup that a run returned runs once (R3)", () => {
    const vm = new Host();
    effect(vm, () => {
      const { n } = vm;
      if (n === 0) vm.n = 1;
      vm.log.push(`open:${String(n)}`);
      return () => vm.log.push(`close:${String(n)}`);
    });
    vm.construct();
    vm.destruct();
    expect(vm.log).toEqual(["open:0", "close:0", "open:1", "close:1"]);
  });

  it("an immediate handler that writes what its select reads is not entered again (R4)", () => {
    const vm = new Host();
    reaction(
      vm,
      () => vm.n,
      (value) => {
        vm.log.push(`enter:${String(value)}`);
        if (value === 0) vm.n = 1;
        vm.log.push(`exit:${String(value)}`);
      },
      { immediate: true },
    );
    vm.construct();
    expect(vm.log).toEqual(["enter:0", "exit:0", "enter:1", "exit:1"]);
  });

  it("a start inside a drain runs at its call site, and what it queued comes later", () => {
    const s = services();
    const source = new Source(s);
    const vm = new Host(s);
    vm.construct();
    source.propertyChanged.subscribe(() => {
      effect(vm, () => {
        vm.log.push(`run:${String(vm.n)}`);
        if (vm.n === 0) vm.n = 1;
      });
      vm.log.push("registered");
    });
    vm.propertyChanged.subscribe((name) => vm.log.push(name));
    source.n = 5;
    expect(vm.log).toEqual(["run:0", "registered", "n", "run:1"]);
  });

  it("inside a run a write settles at once and is announced after the run, and the run is not repeated (R6)", () => {
    const s = services();
    class Mirror extends Host {
      declare mirror: number;

      constructor() {
        super(s, "mirror");
        observable(this, { mirror: 0 });
        computed(this, "text");
        effect(this, () => {
          this.mirror = this.n * 2;
          this.log.push(`effect:${this.text}`);
        });
      }

      get text(): string {
        return `m${String(this.mirror)}`;
      }
    }
    const vm = new Mirror();
    vm.construct();
    vm.log.length = 0;
    s.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) vm.log.push(`hub:${message.propertyName}`);
    });
    vm.n = 3;
    expect(vm.log).toEqual(["hub:n", "effect:m6", "hub:mirror", "hub:text"]);
  });

  it("delivers each write at top level, and samples two writes made in one drain once (R12.11, RR3)", () => {
    const s = services();
    const make = (name: string): Host => {
      const vm = new Host(s, name);
      reaction(vm, () => vm.n, (value, previous) => vm.log.push(`${String(previous)}->${String(value)}`));
      vm.construct();
      return vm;
    };
    const top = make("top");
    top.n = 1;
    top.n = 0;
    expect(top.log).toEqual(["0->1", "1->0"]);
    const nested = make("nested");
    const messages = hubLog(s.hub);
    top.propertyChanged.subscribe(() => {
      nested.n = 1;
      nested.n = 0;
    });
    top.n = 2;
    expect(nested.log).toEqual([]);
    expect(messages.filter((name) => name === "nested.n")).toHaveLength(2);
  });

  it("two reactions that a write marks run in index order, and a removal by the first drops the second's run", () => {
    const vm = new Host();
    let stopSecond: () => void = () => undefined;
    effect(vm, () => {
      vm.log.push(`first:${String(vm.n)}`);
      if (vm.n === 2) stopSecond();
    });
    stopSecond = effect(vm, () => {
      vm.log.push(`second:${String(vm.n)}`);
    });
    vm.construct();
    vm.n = 1;
    vm.n = 2;
    expect(vm.log).toEqual(["first:0", "second:0", "first:1", "second:1", "first:2"]);
  });

  it("a state equality adds no dependency to the effect that writes the state (RR2)", () => {
    const s = services();
    const settings = new Host(s, "settings");
    const sensor = new Host(s, "sensor");
    class Display extends ComponentVM {
      declare shown: number;
      runs = 0;

      constructor() {
        super(base(s, "display"));
        observable(this, { shown: 0 }, { shown: (a, b) => Math.abs(a - b) < settings.n });
        effect(this, () => {
          this.runs += 1;
          this.shown = sensor.n;
        });
      }
    }
    const display = new Display();
    display.construct();
    settings.n = 5;
    expect(display.runs).toBe(1);
    sensor.n = 3;
    expect(display.runs).toBe(2);
  });

  it("an equality that writes another view-model announces each change once (RR1)", () => {
    const s = services();
    const audit = new Host(s, "audit");
    class Rounded extends Host {
      constructor() {
        super(s, "source");
        computed(this, {
          rounded: (a, b) => {
            audit.n += 1;
            return a === b;
          },
        });
      }

      get rounded(): number {
        return Math.round(this.n);
      }
    }
    captureRxUnhandledErrors();
    const source = new Rounded();
    activate(source);
    const messages = hubLog(s.hub);
    source.n = 2;
    // The write inside the equality throws there (R6.10).
    expect(messages).toEqual(["source.n", "source.rounded"]);
    expect(audit.n).toBe(0);
  });

  it("a hub observer that writes in a drain reads another view-model's computed fresh (R5, RR4)", () => {
    const s = services();
    const source = new Host(s, "source");
    class View extends ComponentVM {
      constructor() {
        super(base(s, "view"));
        computed(this, "text");
      }

      get text(): string {
        return `n=${String(source.n)}`;
      }
    }
    const view = new View();
    const trigger = new Host(s, "trigger");
    activate(view);
    const reads: string[] = [];
    trigger.propertyChanged.subscribe(() => {
      source.n = 5;
      reads.push(view.text);
    });
    trigger.n = 1;
    expect(reads).toEqual(["n=5"]);
  });
});
