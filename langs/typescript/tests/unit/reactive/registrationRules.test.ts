// Rules of registration and of the drain on registered view-models that no single test above covers: R4.5, R7.3,
// R16.10 and R19.11, ported from the prototype's rules.test.ts, and the per-class library names of R3.3.
import { afterEach, describe, expect, it, vi } from "vitest";
import { captureRxUnhandledErrors } from "../../setup.js";
import {
  ComponentVM,
  CompositeVM,
  ForwardingComponentVM,
  ComponentVMOf,
  MessageHub,
  NullMessageHub,
  PropertyChangedMessage,
  RxDispatcher,
} from "../../../src/index.js";
import { RecordingMessageHub } from "../../../src/testing/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { developmentDiagnosticsFor, setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { change, computed, observable } from "../../../src/reactive/helpers.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { base, Recorder, type Services, services, thrownBy } from "./vmSupport.js";

afterEach(() => {
  setReactiveDevelopmentDiagnostics(null);
});

/** A view-model whose `n` is written again by a hub observer of `n` until it reaches `limit`. */
class Runaway extends ComponentVM {
  declare n: number;

  constructor(hub: MessageHub, limit: number, name = "runaway") {
    super({ name, hub, dispatcher: RxDispatcher.immediate() });
    observable(this, { n: 0 });
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.sender === this && message.propertyName === "n") {
        if (this.n > 0 && this.n < limit) this.n += 1;
      }
    });
  }
}

describe("registration rules (R3.3, R4.5)", () => {
  it("R4.5 no baseline is taken in a constructor: a subclass override that reads a subclass field is safe", () => {
    const s = services();
    class Route extends ComponentVM {
      declare readonly path: string;
      constructor(name: string) {
        super(base(s, name));
        observable(this, { path: "/docs" });
        computed(this, "href");
      }
      get href(): string {
        return `?path=${this.path}`;
      }
    }
    class SearchRoute extends Route {
      readonly #filter = { term: "open" };
      constructor() {
        super("search");
      }
      override get href(): string {
        return `${super.href}&q=${this.#filter.term}`;
      }
    }
    const vm = new SearchRoute();
    vm.construct();
    expect(vm.href).toBe("?path=/docs&q=open");
  });

  it("R3.3 the library names are found once per class, not at each construction", () => {
    const s = services();
    class Shell extends CompositeVM<ComponentVM> {
      declare x: number;
      constructor() {
        super(base(s, "shell"));
        observable(this, { x: 1 });
      }
    }
    const spy = vi.spyOn(Object, "getOwnPropertyNames");
    try {
      const library = new Set<unknown>([CompositeVM.prototype, Object.getPrototypeOf(CompositeVM.prototype)]);
      const reads = (): number => spy.mock.calls.filter(([target]) => library.has(target)).length;
      new Shell();
      const first = reads();
      expect(first).toBeGreaterThan(0);
      new Shell();
      new Shell();
      expect(reads()).toBe(first);
    } finally {
      spy.mockRestore();
    }
  });
});

describe("drain rules (R7.3, R16.10)", () => {
  it("R7.3 the body error of a change scope takes precedence over a drain overflow", () => {
    setReactiveDevelopmentDiagnostics(true);
    const vm = new Runaway(new MessageHub(), Number.POSITIVE_INFINITY);
    expect(() =>
      change(vm, () => {
        vm.n = 1;
        throw new Error("body");
      }),
    ).toThrow("body");
    expect(() => {
      vm.n = 1_000_000;
    }).toThrow(ReactiveOverflowError);
  });

  it("R16.10 a failing hub observer and a failing local observer do not stop the drain", async () => {
    const reports = captureRxUnhandledErrors();
    const s = services();
    class Pair extends ComponentVM {
      declare a: number;
      constructor() {
        super(base(s, "pair"));
        observable(this, { a: 0 });
        computed(this, "b");
      }
      get b(): number {
        return this.a + 1;
      }
    }
    const vm = new Pair();
    s.hub.messages.subscribe(() => {
      throw new Error("hub observer failed");
    });
    vm.propertyChanged.subscribe(() => {
      throw new Error("local observer failed");
    });
    const rec = new Recorder(s.hub).local(vm);
    vm.a = 1;
    expect(rec.take()).toEqual(["hub:pair.a", "local:pair.a", "hub:pair.b", "local:pair.b"]);
    await new Promise((resolve) => setTimeout(resolve, 0));
    const messages = reports.map(String);
    expect(messages.some((message) => message.includes("hub observer failed"))).toBe(true);
    expect(messages.some((message) => message.includes("local observer failed"))).toBe(true);
  });
});

describe("the owner of a view-model's nodes (R19.11)", () => {
  const nodeDefault = process.env.NODE_ENV === "development" || process.env.NODE_ENV === "test";

  it("R19.11 a view-model's switch is its MessageHub's option, the override decides above it, and any other hub takes the Node default", () => {
    const quiet = new ComponentVM({
      name: "quiet",
      hub: new MessageHub({ developmentDiagnostics: false }),
      dispatcher: RxDispatcher.immediate(),
    });
    const loud = new ComponentVM({
      name: "loud",
      hub: new MessageHub({ developmentDiagnostics: true }),
      dispatcher: RxDispatcher.immediate(),
    });
    // A RecordingMessageHub wraps a MessageHub with these options, and still takes the Node default.
    const recorded = new ComponentVM({
      name: "recorded",
      hub: new RecordingMessageHub({ developmentDiagnostics: !nodeDefault }),
      dispatcher: RxDispatcher.immediate(),
    });
    const nulled = new ComponentVM({ name: "nulled", hub: NullMessageHub.INSTANCE, dispatcher: RxDispatcher.immediate() });
    expect(stateOf(quiet).developmentDiagnostics).toBe(false);
    expect(stateOf(loud).developmentDiagnostics).toBe(true);
    expect(stateOf(recorded).developmentDiagnostics).toBe(nodeDefault);
    expect(stateOf(nulled).developmentDiagnostics).toBe(nodeDefault);
    expect(developmentDiagnosticsFor(stateOf(quiet))).toBe(false);
    setReactiveDevelopmentDiagnostics(true);
    expect(developmentDiagnosticsFor(stateOf(quiet))).toBe(true);
    setReactiveDevelopmentDiagnostics(false);
    expect(developmentDiagnosticsFor(stateOf(loud))).toBe(false);
    setReactiveDevelopmentDiagnostics(null);
    expect(developmentDiagnosticsFor(stateOf(quiet))).toBe(false);
  });

  it("R19.11 the drain bound follows the switch of the hub of the view-model whose write started the drain", () => {
    const quiet = new Runaway(new MessageHub({ developmentDiagnostics: false }), 12_000, "quiet");
    quiet.n = 1;
    expect(quiet.n).toBe(12_000);
    const loud = new Runaway(new MessageHub({ developmentDiagnostics: true }), 12_000, "loud");
    const error = thrownBy(() => {
      loud.n = 1;
    });
    expect(error).toBeInstanceOf(ReactiveOverflowError);
    expect((error as Error).message).toContain("Runaway(loud).n");
  });

  it("R19.11 the owner's label is <Class>(<name>); a decorator has its own label, and its disposal and switch follow its identity", () => {
    const s: Services = {
      hub: new MessageHub({ developmentDiagnostics: false }),
      dispatcher: RxDispatcher.immediate(),
    };
    const wrapped = new ComponentVMOf<number>({ ...base(s, "wrapped"), model: 1 });
    class Labelled extends ForwardingComponentVM<number> {
      get label(): string {
        return String(this.model);
      }
    }
    const decorator = new Labelled(wrapped);
    computed(decorator, "label");
    const owner = stateOf(decorator);
    expect(owner.label).toBe("Labelled(wrapped)");
    expect(stateOf(wrapped).label).toBe("ComponentVMOf(wrapped)");
    expect(owner.developmentDiagnostics).toBe(false);
    expect(owner.disposing).toBe(false);
    activate(decorator);
    decorator.dispose();
    expect(owner.disposing).toBe(true);
  });
});
