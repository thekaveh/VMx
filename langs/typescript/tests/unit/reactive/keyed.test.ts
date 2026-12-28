// The keyed driver of an `AsyncResourceVM` (phase 7, #2152): R14.1 to R14.7, ADR-0238, with both internal switches on.
// It ports the prototype cases of `keyed.test.ts`, `attack-r1-keyed` KR1 to KR9b and `attack-r2-keyed` KD1 to KD6. The
// report of KD4 is a development diagnostic (#2157).
import type { Subject } from "rxjs";
import { describe, expect, it, vi } from "vitest";
import { localChanges } from "../../../src/components/parentTransfer.js";
import {
  AsyncResourceRetention,
  AsyncResourceStatus as Status,
  AsyncResourceVM,
  ComponentVM,
  type ComponentVMBase,
  ConstructionStatus,
  PropertyChangedMessage,
  walk,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { shallowEqual } from "../../../src/reactive/equality.js";
import { ReactiveWriteError } from "../../../src/reactive/errors.js";
import { change, computed, effect, followKey, keyedResource, member, observable, whileConstructed } from "../../../src/reactive/helpers.js";
import type { FollowKeyOptions, KeyedResourceOptions } from "../../../src/reactive/keyedDriver.js";
import { setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import { captureRxUnhandledErrors } from "../../setup.js";
import { tick } from "./support.js";
import {
  base,
  captureReports,
  deferred,
  hubLog,
  type Services,
  services,
  thrownBy,
  useTrackedPredicates,
} from "./vmSupport.js";

useTrackedPredicates();

type Policy = Omit<FollowKeyOptions<string>, "key" | "enabled" | "equals">;

interface OwnerOptions extends Policy, Pick<KeyedResourceOptions<string, string>, "name" | "retention" | "cleanupValue"> {
  /** The loads ignore their abort signal. */
  readonly stubborn?: boolean;
}

/** An owner of one keyed resource whose key is `topic`, enabled while `hidden` is false. Its loads wait for the test. */
class Owner extends ComponentVM {
  declare topic: string;
  declare hidden: boolean;
  /** The key of each load, in start order. */
  readonly loads: string[] = [];
  readonly #results: ReturnType<typeof deferred<string>>[] = [];
  readonly query: AsyncResourceVM<string>;

  constructor(readonly services: Services, { stubborn = false, ...options }: OwnerOptions = { autoLoad: true }) {
    super(base(services, "owner"));
    observable(this, { topic: "t1", hidden: false });
    this.query = keyedResource(this, {
      key: () => this.topic,
      enabled: () => !this.hidden,
      load: (key, signal) => {
        const result = deferred<string>();
        this.loads.push(key);
        this.#results.push(result);
        if (!stubborn) {
          signal.addEventListener("abort", () => result.reject(new DOMException("aborted", "AbortError")));
        }
        return result.promise;
      },
      ...options,
    });
    computed(this, "text");
  }

  get text(): string {
    const { state } = this.query;
    return state.status === Status.Ready ? state.value : state.status;
  }

  /** Ends the load at `index`, the latest one by default. */
  async finish(index = this.loads.length - 1, value = `data(${this.loads[index] ?? ""})`): Promise<void> {
    this.#results[index]?.resolve(value);
    await tick();
  }

  async fail(): Promise<void> {
    this.#results[this.loads.length - 1]?.reject(new Error("offline"));
    await tick();
  }

  /** Hides and shows the owner. */
  blink(): void {
    this.hidden = true;
    this.hidden = false;
  }
}

function owned(options?: OwnerOptions): Owner {
  const owner = new Owner(services(), options);
  owner.construct();
  return owner;
}

/** The faults that the load and the reload command of `resource` send, as `load:<fault>@<state>`, and `reload:` */
function faults(resource: AsyncResourceVM<string>): string[] {
  const log: string[] = [];
  resource.loadCommand.errors.subscribe((error) => log.push(`load:${String(error)}@${resource.state.status}`));
  resource.reloadCommand.errors.subscribe((error) => log.push(`reload:${String(error)}@${resource.state.status}`));
  return log;
}

describe("R14.1 keyedResource", () => {
  it("creates an AsyncResourceVM member with the owner's services and name (R11.1)", () => {
    const owner = new Owner(services());
    const { query } = owner;
    expect(query).toBeInstanceOf(AsyncResourceVM);
    expect([query.name, query.hint]).toEqual(["owner:resource", ""]);
    expect(query.hub).toBe(owner.hub);
    expect((query as ComponentVMBase)["_dispatcher"]).toBe(owner.services.dispatcher);
    expect([...walk(owner)]).toContain(query);
    owner.construct();
    expect(query.status).toBe(ConstructionStatus.Constructed);
    owner.dispose();
    expect(query.status).toBe(ConstructionStatus.Disposed);
  });

  it("passes its name, retention and cleanup to the resource", async () => {
    const cleaned: string[] = [];
    const owner = owned({
      name: "query",
      autoLoad: true,
      retention: AsyncResourceRetention.RetainPrevious,
      cleanupValue: (value) => cleaned.push(value),
    });
    await owner.finish();
    owner.topic = "t2";
    expect(owner.query.name).toBe("query");
    expect(owner.query.state).toEqual({ status: Status.Loading, value: "data(t1)" });
    await owner.finish();
    expect(cleaned).toEqual(["data(t1)"]);
  });

  it("a key that throws in the loader fails that load, and an enable loads again", async () => {
    const reported = captureRxUnhandledErrors();
    class Lazy extends ComponentVM {
      declare id: string | null;
      readonly loads: string[] = [];
      readonly query: AsyncResourceVM<string>;

      constructor() {
        super(base(services(), "lazy"));
        observable(this, { id: null as string | null });
        this.query = keyedResource(this, {
          key: () => {
            if (this.id === null) throw new Error("no id");
            return this.id;
          },
          load: (key) => {
            this.loads.push(key);
            return Promise.resolve(key);
          },
        });
      }
    }
    const vm = new Lazy();
    vm.construct();
    await vm.query.load();
    expect(vm.query.state).toEqual({ status: Status.Error, error: new Error("no id") });
    vm.id = "a";
    await tick();
    expect(vm.loads).toEqual(["a"]);
    expect(reported).toEqual([new Error("no id")]); // the evaluation of the driver
  });

  it("the loader gives the driver the exact key of its load (R14.3)", async () => {
    // The key changes with each read, so the read at the Loading entry and the one of the loader differ.
    let reads = 0;
    const s = services();
    const vm = new (class extends ComponentVM {
      declare on: boolean;
      readonly loads: number[] = [];

      constructor() {
        super(base(s, "vm"));
        observable(this, { on: true });
        keyedResource(this, {
          key: () => (reads += 1),
          enabled: () => this.on,
          equals: (started, key) => {
            this.loads.push(-started);
            return started === key;
          },
          load: (key) => {
            this.loads.push(key);
            return Promise.resolve();
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct(); // reads: 1 the evaluation, 2 the entry, 3 the loader
    await tick();
    vm.on = false;
    vm.on = true;
    expect(vm.loads.slice(0, 2)).toEqual([3, -3]);
  });

  it("without autoLoad the first load stays on demand, and then the latest key wins", async () => {
    const owner = owned({});
    expect(owner.loads).toEqual([]);
    owner.topic = "t0";
    owner.topic = "t1";
    owner.blink();
    expect(owner.loads).toEqual([]);
    void owner.query.load();
    expect(owner.loads).toEqual(["t1"]);
    await owner.finish();
    expect(owner.text).toBe("data(t1)");
    owner.topic = "t2";
    owner.topic = "t3";
    expect(owner.loads).toEqual(["t1", "t2", "t3"]);
    await owner.finish(1);
    expect(owner.text).toBe("Loading");
    await owner.finish(2);
    expect(owner.text).toBe("data(t3)");
  });

  it("with autoLoad the construct starts one load, and the state of the resource is tracked", async () => {
    const owner = new Owner(services());
    activate(owner);
    const messages = hubLog(owner.hub);
    owner.construct();
    expect(owner.loads).toEqual(["t1"]);
    await owner.finish();
    expect(messages).toContain("owner.text");
    expect(owner.text).toBe("data(t1)");
  });

  it("works with native tracking off, which leaves the key and the enable of registered state tracked", async () => {
    setNativeTrackingForTests(false);
    const owner = owned();
    await owner.finish();
    owner.topic = "t2";
    owner.blink();
    expect(owner.loads).toEqual(["t1", "t2", "t2"]);

    // An effect that starts a load does not depend on the key, which the driver reads at the Loading entry.
    let runs = 0;
    effect(owner, () => {
      runs += 1;
      void owner.query.reload();
    });
    owner.topic = "t3";
    expect(runs).toBe(1);
  });

  it("after the disposal started it returns a disposed resource without a driver (R11.4, R12.2)", async () => {
    const s = services();
    const vm = new ComponentVM(base(s, "vm"));
    const loads: string[] = [];
    const make = (key: string) =>
      keyedResource(vm, {
        key: () => key,
        load: (loaded) => {
          loads.push(loaded);
          return Promise.resolve(loaded);
        },
        autoLoad: true,
      });
    const made: AsyncResourceVM<string>[] = [];
    whileConstructed(vm, () => () => made.push(make("during")));
    vm.construct();
    vm.dispose();
    made.push(make("after"));
    await tick();
    expect(made.map(({ status }) => status)).toEqual([ConstructionStatus.Disposed, ConstructionStatus.Disposed]);
    expect(loads).toEqual([]);
    expect(stateOf(vm).reactions).toEqual([]);
  });
});

describe("R14.4 the rules", () => {
  it("rules 1 and 3: a disable cancels a load in flight, and the enable starts it again", async () => {
    const owner = owned();
    expect(owner.text).toBe("Loading");
    owner.hidden = true;
    await tick();
    expect(owner.text).toBe("Idle");
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t1"]);
  });

  it("rule 4: a key change while disabled loads only the new key, at the enable", async () => {
    const owner = owned();
    await owner.finish();
    owner.hidden = true;
    owner.topic = "t2";
    expect(owner.loads).toEqual(["t1"]);
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t2"]);
  });

  it("rule 3, R13.2 step 3: a destruct cancels a load, and the next construct follows the key again", async () => {
    const owner = owned();
    owner.destruct();
    await tick();
    expect(owner.text).toBe("Idle");
    owner.construct();
    expect(owner.loads).toEqual(["t1", "t1"]);
    await owner.finish();
    owner.destruct();
    owner.topic = "t3";
    expect(owner.loads).toEqual(["t1", "t1"]);
    expect(owner.text).toBe("data(t1)"); // R14.5: a destruct cancels nothing else
    owner.construct();
    expect(owner.loads).toEqual(["t1", "t1", "t3"]);
  });

  it("rule 1: an Error loads again at the enable; rule 3: cancelWhenDisabled false keeps the load", async () => {
    const owner = owned();
    await owner.fail();
    expect(owner.text).toBe("Error");
    owner.blink();
    expect(owner.loads).toEqual(["t1", "t1"]);

    const keeping = owned({ autoLoad: true, cancelWhenDisabled: false });
    keeping.blink();
    expect(keeping.text).toBe("Loading");
    expect(keeping.loads).toEqual(["t1"]);
  });

  it("rules 1 and 3 act on a change of the enable only: not on another run, and not at a stop while disabled", async () => {
    const s = services();
    const vm = new (class extends ComponentVM {
      declare viewers: number;
      loads = 0;
      readonly query: AsyncResourceVM<void>;

      constructor() {
        super(base(s, "vm"));
        observable(this, { viewers: 1 });
        this.query = keyedResource(this, {
          key: () => "key",
          enabled: () => this.viewers > 0,
          load: () => {
            this.loads += 1;
            return this.loads === 1 ? Promise.reject(new Error("offline")) : new Promise(() => undefined);
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    await tick();
    vm.viewers = 2;
    expect(vm.query.state.status).toBe(Status.Error);
    expect(vm.loads).toBe(1);
    vm.viewers = 0;
    void vm.query.reload();
    vm.destruct();
    expect(vm.query.state.status).toBe(Status.Loading);
  });

  it("rule 6: a throwing key keeps the last key and is reported once per transition into error", async () => {
    const reported = captureRxUnhandledErrors();
    const s = services();
    const vm = new (class extends ComponentVM {
      declare page: number;
      declare open: boolean;
      readonly loads: number[] = [];
      readonly resource: AsyncResourceVM<number>;

      constructor() {
        super(base(s, "vm"));
        observable(this, { page: 1, open: true });
        this.resource = member(this, new AsyncResourceVM<number>({
          ...base(s, "resource"),
          loader: () => {
            this.loads.push(this.page);
            return Promise.resolve(this.page);
          },
        }));
        followKey(this, this.resource, {
          key: () => {
            if (this.page < 0) throw new Error(`bad page ${String(this.page)}`);
            return this.page;
          },
          enabled: () => {
            if (this.page === 0) throw new Error("no page");
            return this.open;
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    await tick();
    vm.page = -1;
    vm.page = -2;
    vm.open = false;
    vm.open = true; // enabled again with the last key: nothing to load
    vm.page = 2;
    vm.page = -1; // the load of the last key goes on
    expect(vm.resource.state.status).toBe(Status.Loading);
    vm.page = 2;
    await tick();
    expect(vm.loads).toEqual([1, 2]);
    vm.page = -3;
    await tick();
    expect(reported.map(String)).toEqual(["Error: bad page -1", "Error: bad page -1", "Error: bad page -3"]);
    expect(vm.loads).toEqual([1, 2]);

    // R14.3: a throwing enabled() reads as false. The disable cancels the load that is in flight.
    reported.length = 0;
    vm.page = 4;
    expect(vm.resource.state.status).toBe(Status.Loading);
    vm.page = 0;
    expect(vm.resource.state.status).toBe(Status.Idle);
    vm.open = false;
    vm.open = true;
    await tick();
    expect(reported.map(String)).toEqual(["Error: no page"]);
    expect(vm.loads).toEqual([1, 2, 4]);
  });

  it("rule 6, R16.7: a write in the key throws there, so the last key stays", async () => {
    const reported = captureRxUnhandledErrors();
    const s = services();
    const vm = new (class extends ComponentVM {
      declare topic: string;
      declare writes: number;
      readonly loads: string[] = [];

      constructor() {
        super(base(s, "vm"));
        observable(this, { topic: "t1", writes: 0 });
        keyedResource(this, {
          key: () => {
            if (this.topic === "bad") this.writes += 1;
            return this.topic;
          },
          load: (key) => {
            this.loads.push(key);
            return Promise.resolve();
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    vm.topic = "bad";
    vm.topic = "t2";
    await tick();
    expect(vm.loads).toEqual(["t1", "t2"]);
    expect(vm.writes).toBe(0);
    expect(reported).toHaveLength(1);
    expect(reported[0]).toBeInstanceOf(ReactiveWriteError);
  });

  it("rule 6: null and undefined are keys", async () => {
    const s = services();
    const vm = new (class extends ComponentVM {
      declare id: string | null | undefined;
      readonly loads: unknown[] = [];

      constructor() {
        super(base(s, "vm"));
        observable(this, { id: "a" });
        keyedResource(this, {
          key: () => this.id,
          load: (key) => {
            this.loads.push(key);
            return Promise.resolve();
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    vm.id = null;
    vm.id = undefined;
    vm.id = "b";
    await tick();
    expect(vm.loads).toEqual(["a", null, undefined, "b"]);
  });

  it("rule 2, KR1: two key changes inside one drain start one load, with the latest key", async () => {
    const owner = owned();
    await owner.finish();
    owner.hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "topic" && owner.topic === "t2") {
        owner.topic = "t3";
      }
    });
    owner.topic = "t2";
    expect(owner.loads).toEqual(["t1", "t3"]);
  });

  it("rule 2, KR2: superseded loads that end late never replace the latest one and are cleaned up", async () => {
    const cleaned: string[] = [];
    const owner = owned({ autoLoad: true, stubborn: true, cleanupValue: (value) => cleaned.push(value) });
    owner.topic = "t2";
    owner.topic = "t3";
    expect(owner.loads).toEqual(["t1", "t2", "t3"]);
    await owner.finish(2);
    await owner.finish(1);
    await owner.finish(0);
    expect(owner.text).toBe("data(t3)");
    expect(cleaned).toEqual(["data(t2)", "data(t1)"]);
  });

  it("rules 1 and 3, KR3: each hide during a load cancels it and each show starts one; the last load wins", async () => {
    const owner = owned();
    owner.blink();
    owner.blink();
    expect(owner.loads).toEqual(["t1", "t1", "t1"]);
    await owner.finish(0, "first");
    await owner.finish(1, "second");
    await owner.finish(2, "third");
    expect(owner.text).toBe("third");
  });

  it("rules 1 and 4, KR4, KR5: a key change with a show loads once, and with a hide not before the show", async () => {
    const owner = owned();
    await owner.finish();
    owner.hidden = true;
    change(owner, () => {
      owner.hidden = false;
      owner.topic = "t2";
    });
    expect(owner.loads).toEqual(["t1", "t2"]);
    await owner.finish();
    change(owner, () => {
      owner.hidden = true;
      owner.topic = "t3";
    });
    expect(owner.loads).toEqual(["t1", "t2"]);
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t2", "t3"]);
  });

  it("KR6: a hide and a show inside one change scope are no change", async () => {
    const owner = owned();
    change(owner, () => {
      owner.blink();
    });
    expect(owner.loads).toEqual(["t1"]);
    await owner.finish();
    expect(owner.text).toBe("data(t1)");
  });

  it("KR7: after the dispose, which cancels the load, key writes start nothing (R13.3)", async () => {
    const owner = owned();
    owner.dispose();
    owner.topic = "t2";
    owner.blink();
    await tick();
    expect(owner.loads).toEqual(["t1"]);
    expect(stateOf(owner).reactions).toEqual([]);
  });

  it("rule 2, KR8: an object key loads again when the driver's other dependencies change, unless equals compares it", async () => {
    captureReports();
    const s = services();
    class Paged extends ComponentVM {
      declare page: number;
      declare viewers: number;
      readonly loads: number[] = [];

      constructor(options: Pick<FollowKeyOptions<{ page: number }>, "equals">) {
        super(base(s, "paged"));
        observable(this, { page: 1, viewers: 1 });
        keyedResource(this, {
          key: () => ({ page: this.page }),
          enabled: () => this.viewers > 0,
          load: ({ page }) => {
            this.loads.push(page);
            return Promise.resolve();
          },
          autoLoad: true,
          ...options,
        });
      }
    }
    const loose = new Paged({});
    const strict = new Paged({ equals: shallowEqual });
    for (const vm of [loose, strict]) {
      vm.construct();
      await tick();
      vm.viewers = 2;
      await tick();
    }
    expect(loose.loads).toEqual([1, 1]);
    expect(strict.loads).toEqual([1]);
  });

  it("rule 4, KR9: a key that changes and changes back while hidden loads nothing at the show", async () => {
    const owner = owned();
    await owner.finish();
    owner.hidden = true;
    owner.topic = "t2";
    owner.topic = "t1";
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1"]);
    expect(owner.text).toBe("data(t1)");
  });

  it("rule 3, KR9b: a load that a hide cancelled starts again, also after a round trip of the key", async () => {
    const owner = owned();
    owner.hidden = true;
    owner.topic = "t2";
    owner.topic = "t1";
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t1"]);
    await owner.finish();
    expect(owner.text).toBe("data(t1)");
  });

  it("R14.3, KD1: a driver without a key is disabled, and the first key enables it", async () => {
    const reported = captureRxUnhandledErrors();
    const s = services();
    const vm = new (class extends ComponentVM {
      declare ready: boolean;
      readonly loads: string[] = [];
      readonly query: AsyncResourceVM<string>;

      constructor() {
        super(base(s, "vm"));
        observable(this, { ready: false });
        this.query = keyedResource(this, {
          key: () => {
            if (!this.ready) throw new Error("no key yet");
            return "a";
          },
          load: (key) => {
            this.loads.push(key);
            return Promise.resolve(key);
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    await tick();
    expect(vm.query.state.status).toBe(Status.Idle);
    vm.ready = true;
    await tick();
    expect(vm.loads).toEqual(["a"]);
    expect(vm.query.state.status).toBe(Status.Ready);
    expect(reported).toHaveLength(1);
  });

  it("R14.3, KD2: a manual load while disabled clears the outdated mark", async () => {
    const owner = owned();
    owner.hidden = true;
    await tick();
    expect(owner.text).toBe("Idle");
    void owner.query.load();
    await owner.finish();
    expect(owner.text).toBe("data(t1)");
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t1"]);
  });

  it("R14.3: a load that an observer of the cancel starts clears the outdated mark", async () => {
    const owner = owned();
    const stop = owner.query.propertyChanged.subscribe(() => {
      if (owner.query.state.status === Status.Idle) void owner.query.load();
    });
    owner.hidden = true;
    stop.unsubscribe();
    expect(owner.loads).toEqual(["t1", "t1"]);
    await owner.finish();
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t1"]);
    expect(owner.text).toBe("data(t1)");
  });

  it.each([true, false])("rule 2, KD3: a key that an observer of Loading writes is loaded once (driver start %s)", (autoLoad) => {
    const owner = new Owner(services(), { autoLoad });
    owner.hub.messages.subscribe((message) => {
      if (
        message instanceof PropertyChangedMessage && message.sender === owner.query && message.propertyName === "state" &&
        owner.query.state.status === Status.Loading && owner.topic === "t1"
      ) {
        owner.topic = "t2";
      }
    });
    owner.construct();
    if (!autoLoad) void owner.query.load();
    expect(owner.loads).toEqual(["t2"]);
  });

  it("rules 1 and 3, KD4: the equality decides, so a nested key under shallowEqual loads at every show", async () => {
    captureReports();
    const s = services();
    const vm = new (class extends ComponentVM {
      declare hidden: boolean;
      readonly loads: string[] = [];

      constructor() {
        super(base(s, "vm"));
        observable(this, { hidden: false });
        keyedResource(this, {
          key: () => ({ ids: ["1", "2"] }),
          enabled: () => !this.hidden,
          equals: shallowEqual,
          load: ({ ids }) => {
            this.loads.push(ids.join());
            return Promise.resolve();
          },
          autoLoad: true,
        });
      }
    })();
    vm.construct();
    await tick();
    vm.hidden = true;
    vm.hidden = false;
    await tick();
    expect(vm.loads).toEqual(["1,2", "1,2"]);
  });

  it("rule 2, KD5: a key change during a manual load supersedes it", async () => {
    const owner = owned({});
    void owner.query.load();
    owner.topic = "t2";
    expect(owner.loads).toEqual(["t1", "t2"]);
    await owner.finish(0);
    expect(owner.text).toBe("Loading");
    await owner.finish(1);
    expect(owner.text).toBe("data(t2)");
  });

  it("rule 4, KD6: a Ready resource that is hidden and shown with the same key is not loaded again", async () => {
    const owner = owned();
    await owner.finish();
    owner.blink();
    expect(owner.loads).toEqual(["t1"]);
  });
});

describe("R14.2 followKey", () => {
  /** An owner with a member resource that a driver follows. */
  class Follower extends ComponentVM {
    declare topic: string;
    readonly loads: string[] = [];
    readonly resource: AsyncResourceVM<string>;
    readonly stop: () => void;

    constructor(s: Services, seed?: string, options: Pick<FollowKeyOptions<string>, "equals"> = {}) {
      super(base(s, "follower"));
      observable(this, { topic: "t1" });
      this.resource = member(this, new AsyncResourceVM<string>({
        ...base(s, "resource"),
        loader: () => {
          this.loads.push(this.topic);
          return new Promise(() => undefined);
        },
        ...(seed === undefined ? {} : { initialValue: seed }),
      }));
      this.stop = followKey(this, this.resource, { key: () => this.topic, autoLoad: seed === undefined, ...options });
    }
  }

  it("its handle removes the driver once and cancels its load (R12.10)", () => {
    const vm = new Follower(services());
    vm.construct();
    expect(vm.loads).toEqual(["t1"]);
    vm.stop();
    expect(vm.resource.state.status).toBe(Status.Idle);
    vm.stop();
    vm.topic = "t2";
    expect(vm.loads).toEqual(["t1"]);
    expect((localChanges(vm.resource) as Subject<string>).observed).toBe(false);
    expect(stateOf(vm).reactions).toEqual([]);
  });

  it("a resource that is not Idle at the installation loads at the first enable, as its key is unknown (R14.3)", () => {
    const vm = new Follower(services(), "seed");
    expect(vm.resource.state.status).toBe(Status.Ready);
    vm.construct();
    expect(vm.loads).toEqual(["t1"]);
    vm.topic = "t2";
    expect(vm.loads).toEqual(["t1", "t2"]);

    const compared: string[] = [];
    const equals = (started: string, key: string): boolean => compared.push(`${started}=${key}`) > 0;
    const loose = new Follower(services(), "seed", { equals });
    loose.construct();
    expect(loose.loads).toEqual(["t1"]);
    loose.topic = "t2";
    expect(loose.loads).toEqual(["t1"]);
    expect(compared).toEqual(["t1=t2"]);
  });

  it("drives a view-model that subclasses AsyncResourceVM and activates it only at its construct", async () => {
    const s = services();
    class Page extends AsyncResourceVM<string> {
      declare range: string;
      readonly loads: string[] = [];

      constructor() {
        super({
          ...base(s, "page"),
          loader: () => {
            this.loads.push(this.range);
            return Promise.resolve(this.range);
          },
        });
        observable(this, { range: "a" });
        followKey(this, this, { key: () => this.range, autoLoad: true });
        computed(this, "title"); // no late registration: the driver's subscription activated nothing (R4.2)
      }

      get title(): string {
        return `page ${this.range}`;
      }
    }
    const page = new Page();
    expect(stateOf(page).activated).toBe(false);
    page.construct();
    await tick();
    page.range = "b";
    await tick();
    expect(page.loads).toEqual(["a", "b"]);
    expect(page.state.status).toBe(Status.Ready);
    page.dispose();
    expect(page.status).toBe(ConstructionStatus.Disposed);
  });

  it("throws TypeError for another view-model, and after the disposal started returns an inert handle (R12.2)", () => {
    const s = services();
    const vm = new Follower(s);
    const other = new ComponentVM(base(s, "other")) as unknown as AsyncResourceVM<string>;
    expect(() => followKey(vm, other, { key: () => 1 })).toThrow(new TypeError("followKey() takes an AsyncResourceVM"));
    expect(stateOf(vm).reactions).toHaveLength(1);
    vm.dispose();
    const handle = followKey(vm, new AsyncResourceVM({ ...base(s, "late"), loader: () => Promise.resolve("x") }), {
      key: () => 1,
      autoLoad: true,
    });
    handle();
    expect(stateOf(vm).reactions).toEqual([]);
  });

  it("both helpers throw ReactiveWriteError inside an evaluation frame and install nothing (R16.7)", () => {
    const s = services();
    const resource = new AsyncResourceVM({ ...base(s, "resource"), loader: () => Promise.resolve("x") });
    const errors: unknown[] = [];
    class Meddler extends ComponentVM {
      constructor() {
        super(base(s, "meddler"));
        computed(this, "value");
      }

      get value(): number {
        errors.push(
          thrownBy(() => keyedResource(this, { key: () => 1, load: () => Promise.resolve(1) })),
          thrownBy(() => followKey(this, resource, { key: () => 1 })),
        );
        return 0;
      }
    }
    const meddler = new Meddler();
    activate(meddler);
    expect(errors).toHaveLength(2);
    for (const error of errors) expect(error).toBeInstanceOf(ReactiveWriteError);
    expect(errors.map((error) => /\w+\(\)/.exec(String(error))?.[0])).toEqual(["keyedResource()", "followKey()"]);
    expect(stateOf(meddler).reactions).toEqual([]);
    expect([...walk(meddler)]).toEqual([meddler]);
  });
});

describe("R14.6 the policy options", () => {
  it("retryOnEnable false: an Error stays over a hide and a show, and a key change loads", async () => {
    const owner = owned({ autoLoad: true, retryOnEnable: false });
    await owner.fail();
    owner.blink();
    expect(owner.text).toBe("Error");
    expect(owner.loads).toEqual(["t1"]);
    owner.topic = "t2";
    expect(owner.loads).toEqual(["t1", "t2"]);
  });

  it("resumeCancelledFirstLoad false: a first load that a hide cancels stays on demand until a load starts", () => {
    const owner = owned({ resumeCancelledFirstLoad: false });
    void owner.query.load();
    owner.hidden = true;
    expect(owner.text).toBe("Idle");
    owner.hidden = false;
    owner.topic = "t2";
    expect(owner.loads).toEqual(["t1"]);
    void owner.query.load();
    owner.topic = "t3";
    expect(owner.loads).toEqual(["t1", "t2", "t3"]);
    // The load of t3 superseded a first load, so it is none, and the hide marks it.
    owner.blink();
    expect(owner.loads).toEqual(["t1", "t2", "t3", "t3"]);
  });

  it("the defaults start a first load that a hide cancelled again", () => {
    const owner = owned({});
    void owner.query.load();
    owner.blink();
    expect(owner.loads).toEqual(["t1", "t1"]);
  });

  it("resumeCancelledFirstLoad false with DiscardPrevious: a cancelled reload is no first load", async () => {
    const owner = owned({ autoLoad: true, resumeCancelledFirstLoad: false });
    await owner.finish();
    owner.topic = "t2";
    owner.hidden = true;
    expect(owner.text).toBe("Idle");
    owner.hidden = false;
    expect(owner.loads).toEqual(["t1", "t2", "t2"]);
  });

  it("a consumer's reset() starts no load and is no cancelled first load; the next key change loads", async () => {
    for (const during of [false, true]) {
      for (const resumeCancelledFirstLoad of [false, true]) {
        const owner = owned({ autoLoad: true, resumeCancelledFirstLoad });
        if (!during) await owner.finish();
        owner.query.reset();
        owner.blink();
        await tick();
        expect(owner.text).toBe("Idle");
        expect(owner.loads).toEqual(["t1"]);
        owner.topic = "t2";
        expect(owner.loads).toEqual(["t1", "t2"]);
      }
    }
  });
});

describe("R14.7 the error route", () => {
  /** An `AsyncResourceVM` whose intents can reject after they settled. */
  class Fragile extends AsyncResourceVM<string> {
    declare range: string;
    declare open: boolean;
    failing: "load" | "reload" | "cancelled" | "call" | null = null;

    constructor(s: Services) {
      super({ ...base(s, "page"), loader: () => Promise.resolve(this.range) });
      observable(this, { range: "a", open: true });
      followKey(this, this, { key: () => this.range, enabled: () => this.open, autoLoad: true });
    }

    override load(signal?: AbortSignal): Promise<void> {
      if (this.failing === "call") throw new Error("load called");
      return super.load(signal).then(() => this.#fail("load"));
    }

    override reload(signal?: AbortSignal): Promise<void> {
      return super.reload(signal).then(() => this.#fail("reload"));
    }

    #fail(intent: string): void {
      if (this.failing === "cancelled") throw new DOMException("aborted", "AbortError");
      if (this.failing === intent) throw new Error(`${intent} failed`);
    }
  }

  it("a load() that rejects sends one fault on loadCommand.errors, after the load settled", async () => {
    const vm = new Fragile(services());
    const log = faults(vm);
    vm.failing = "load";
    vm.construct();
    await tick();
    expect(log).toEqual(["load:Error: load failed@Ready"]);
    expect(vm.loadCommand.isExecuting).toBe(false);
  });

  it("a reload() that rejects sends one fault on reloadCommand.errors", async () => {
    const vm = new Fragile(services());
    const log = faults(vm);
    vm.failing = "reload";
    vm.construct();
    await tick();
    vm.range = "b";
    await tick();
    expect(log).toEqual(["reload:Error: reload failed@Ready"]);
  });

  it("an override that throws at the call is a fault too, and a cancellation is none", async () => {
    const vm = new Fragile(services());
    const log = faults(vm);
    vm.failing = "call";
    vm.construct();
    await tick();
    expect(log.splice(0)).toEqual(["load:Error: load called@Idle"]);
    vm.failing = "cancelled";
    void vm.load().catch(() => undefined);
    vm.range = "b";
    await tick();
    expect(log).toEqual([]);
  });

  it("a start that never enters Loading clears the outdated mark too (rule 5)", async () => {
    const vm = new Fragile(services());
    const log = faults(vm);
    vm.construct();
    vm.open = false;
    vm.failing = "call";
    vm.open = true;
    vm.open = false;
    vm.open = true;
    await tick();
    expect(log).toEqual(["load:Error: load called@Idle"]);
  });

  it("a command runs its own task again after a driver used its route", async () => {
    const owner = owned();
    await owner.finish();
    owner.query.reloadCommand.execute();
    expect(owner.loads).toEqual(["t1", "t1"]);
  });

  it("a rejection after the disposal of the resource is dropped", async () => {
    const vm = new Fragile(services());
    const log = faults(vm);
    vm.failing = "load";
    vm.construct();
    vm.dispose();
    await tick();
    expect(log).toEqual([]);
  });

  it("a loader failure, a cancellation and a hub handler that throws reach neither channel", async () => {
    const reported = captureRxUnhandledErrors();
    const owner = new Owner(services());
    const log = faults(owner.query);
    const handler = vi.fn((message: unknown) => {
      if (message instanceof PropertyChangedMessage && message.sender === owner.query) throw new Error("handler failed");
    });
    const subscription = owner.hub.messages.subscribe(handler);
    owner.construct();
    subscription.unsubscribe();
    expect(owner.loads).toEqual(["t1"]);
    await owner.fail();
    expect(owner.text).toBe("Error");
    owner.topic = "t2";
    owner.hidden = true;
    await tick();
    expect(log).toEqual([]);
    expect(reported.map(String)).toEqual(["Error: handler failed"]);
  });
});
