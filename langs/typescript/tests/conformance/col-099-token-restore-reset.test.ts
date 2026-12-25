// Conformance tests: COL-099..COL-101 — `restore` and `reset` of a token pager
// (spec 21 §6.2, ADR-0454).

import { config } from "rxjs";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ComponentVM, ConstructionStatus, type TokenPage, TokenPagedComposition } from "../../src/index.js";

type Pager = TokenPagedComposition<number, string>;
type Page = TokenPage<number, string>;

const PROPERTIES = ["items", "currentToken", "hasMore", "load re-signal", "refresh re-signal"];
const REPLACED = ["reset", ...PROPERTIES];

/** Serves `[1, 2]` first, then `[3]`, and records each requested token. */
function backend() {
  const requested: Array<string | null> = [];
  const fetch = (token: string | null): Promise<Page> => {
    requested.push(token);
    return Promise.resolve(token === null ? { items: [1, 2], nextToken: "t1" } : { items: [3], nextToken: null });
  };
  return { requested, fetch };
}

/** A pager that holds `[1]` with the token `t1`, and whose fetch the test settles. */
function gated() {
  let settle!: { resolve: (page: Page) => void; reject: (error: unknown) => void };
  const released: number[] = [];
  const sut = new TokenPagedComposition<number, string>(
    () => new Promise((resolve, reject) => { settle = { resolve, reject }; }),
    { cleanupItem: (item) => { released.push(item); } },
  );
  sut.restore([1], "t1");
  released.splice(0);
  return { sut, released, settle: () => settle };
}

const state = (sut: Pager) => ({ items: sut.items, currentToken: sut.currentToken, hasMore: sut.hasMore });

function recordTrace(sut: Pager): string[] {
  const trace: string[] = [];
  sut.collectionChanged.subscribe((event) => trace.push(event.action));
  sut.propertyChanged.subscribe((name) => trace.push(name));
  sut.loadMoreCommand.canExecuteChanged.subscribe(() => trace.push("load re-signal"));
  sut.refreshCommand.canExecuteChanged.subscribe(() => trace.push("refresh re-signal"));
  return trace;
}

/** The two operations, and the state that each one leaves. */
const CASES = [
  {
    name: "restore",
    operation: (sut: Pager) => sut.restore([7], "t2"),
    expected: { items: [7], currentToken: "t2", hasMore: true },
  },
  {
    name: "reset",
    operation: (sut: Pager) => sut.reset(),
    expected: { items: [], currentToken: null, hasMore: true },
  },
];

describe("COL-099", () => {
  it("restore installs a copy of the items and the token without a fetch", async () => {
    const api = backend();
    const sut: Pager = new TokenPagedComposition(api.fetch);
    await sut.loadMoreCommand.executeAsync();
    const trace = recordTrace(sut);
    const saved = [7, 8];

    sut.restore(saved, "t2");
    saved.push(9);

    expect(state(sut)).toEqual({ items: [7, 8], currentToken: "t2", hasMore: true });
    expect(trace).toEqual(REPLACED);
    expect(api.requested).toEqual([null]);

    await sut.loadMoreCommand.executeAsync();
    expect(api.requested).toEqual([null, "t2"]);
    expect(state(sut)).toEqual({ items: [7, 8, 3], currentToken: null, hasMore: false });
  });

  it("restore with a terminal token leaves nothing to load, and announces equal values again", () => {
    const sut: Pager = new TokenPagedComposition(backend().fetch);
    const trace = recordTrace(sut);

    for (let call = 0; call < 2; call += 1) {
      sut.restore([7], null);
      expect(state(sut)).toEqual({ items: [7], currentToken: null, hasMore: false });
      expect(sut.loadMoreCommand.canExecute()).toBe(false);
      expect(trace.splice(0)).toEqual(REPLACED);
    }
  });

  it("restore of no items into an empty pager publishes no reset", async () => {
    const api = backend();
    const sut: Pager = new TokenPagedComposition(api.fetch);
    const trace = recordTrace(sut);

    sut.restore([], "t5");

    expect(state(sut)).toEqual({ items: [], currentToken: "t5", hasMore: true });
    expect(trace).toEqual(PROPERTIES);
    await sut.loadMoreCommand.executeAsync();
    expect(api.requested).toEqual(["t5"]);
  });

  it("a refresh compares its page with the restored head", async () => {
    const sut: Pager = new TokenPagedComposition(backend().fetch);
    sut.restore([1, 2, 9], "t9");
    const trace = recordTrace(sut);

    await sut.refreshCommand.executeAsync();
    expect(state(sut)).toEqual({ items: [1, 2, 9], currentToken: "t9", hasMore: true });
    expect(trace).not.toContain("reset");

    sut.restore([5, 2, 9], "t9");
    await sut.refreshCommand.executeAsync();
    expect(state(sut)).toEqual({ items: [1, 2], currentToken: "t1", hasMore: true });
  });

  it("restore does not construct its items", () => {
    const item = ComponentVM.builder().name("item").withNullServices().build();
    const sut = new TokenPagedComposition<ComponentVM, string>(
      () => Promise.resolve({ items: [], nextToken: null }),
      { autoConstructOnAdd: true },
    );

    sut.restore([item], null);

    expect(sut.items[0]).toBe(item);
    expect(item.status).toBe(ConstructionStatus.Destructed);
  });

  it("an iterable that throws changes nothing and supersedes nothing", async () => {
    function* failing(): Generator<number> {
      yield 7;
      throw new Error("half way");
    }
    const { sut, released, settle } = gated();
    const load = sut.loadMoreCommand.executeAsync();
    const trace = recordTrace(sut);

    expect(() => sut.restore(failing(), "t2")).toThrow("half way");

    expect(state(sut)).toEqual({ items: [1], currentToken: "t1", hasMore: true });
    expect([trace, released]).toEqual([[], []]);
    settle().resolve({ items: [2], nextToken: null });
    await load;
    expect(state(sut)).toEqual({ items: [1, 2], currentToken: null, hasMore: false });
  });
});

describe("COL-100", () => {
  it("reset returns to the never-loaded state", async () => {
    const api = backend();
    const sut: Pager = new TokenPagedComposition(api.fetch);
    await sut.loadMoreCommand.executeAsync();
    await sut.loadMoreCommand.executeAsync();
    expect(sut.loadMoreCommand.canExecute()).toBe(false);
    const trace = recordTrace(sut);

    sut.reset();

    expect(state(sut)).toEqual({ items: [], currentToken: null, hasMore: true });
    expect(trace).toEqual(REPLACED);
    expect(sut.loadMoreCommand.canExecute()).toBe(true);

    await sut.loadMoreCommand.executeAsync();
    expect(api.requested).toEqual([null, "t1", null]);
    expect(state(sut)).toEqual({ items: [1, 2], currentToken: "t1", hasMore: true });
  });

  it("reset of a never-loaded pager publishes no reset", () => {
    const sut: Pager = new TokenPagedComposition(backend().fetch);
    const trace = recordTrace(sut);

    sut.reset();

    expect(trace).toEqual(PROPERTIES);
    expect(state(sut)).toEqual({ items: [], currentToken: null, hasMore: true });
  });
});

describe("COL-101", () => {
  for (const { name, operation, expected } of CASES) {
    for (const commandName of ["loadMoreCommand", "refreshCommand"] as const) {
      for (const fails of [false, true]) {
        it(`${name} supersedes a ${commandName} run whose fetch ${fails ? "fails" : "succeeds"}`, async () => {
          const { sut, released, settle } = gated();
          const command = sut[commandName];
          const errors: unknown[] = [];
          command.errors.subscribe((error) => errors.push(error));
          command.execute();
          const trace = recordTrace(sut);
          // The callback runs after the re-signal step.
          sut.refreshCommand.canExecuteChanged.subscribe(() => trace.push(`released ${released.length}`));

          operation(sut);

          expect(state(sut)).toEqual(expected);
          expect(trace.splice(0)).toEqual([...REPLACED, "released 0"]);
          expect(released).toEqual([1]);
          // VMx does not cancel the superseded run, so its command stays in flight.
          expect(command.isExecuting).toBe(true);

          if (fails) settle().reject(new Error("offline"));
          else settle().resolve({ items: [4], nextToken: "t4" });
          await vi.waitFor(() => {
            expect(command.isExecuting).toBe(false);
            expect(errors).toHaveLength(fails ? 1 : 0);
          });

          expect(state(sut)).toEqual(expected);
          // The superseded command signals its own end, and nothing else is published.
          expect(trace.filter((entry) => !entry.startsWith("released"))).toEqual([
            commandName === "loadMoreCommand" ? "load re-signal" : "refresh re-signal",
          ]);
          expect(released).toEqual(fails ? [1] : [1, 4]);
        });
      }
    }

    it(`${name} from the fetch function supersedes its own load`, async () => {
      const sut: Pager = new TokenPagedComposition<number, string>(() => {
        operation(sut);
        return Promise.resolve({ items: [4], nextToken: "t4" });
      });

      await sut.loadMoreCommand.executeAsync();

      expect(state(sut)).toEqual(expected);
    });

    it(`${name} from each notification of a restore commits`, () => {
      for (const step of ["reset", "items", "currentToken", "hasMore"]) {
        const { sut, released } = gated();
        let runs = 0;
        const nested = (entry: string): void => {
          if (entry !== step || runs > 0) return;
          runs += 1;
          operation(sut);
        };
        sut.collectionChanged.subscribe((event) => nested(event.action));
        sut.propertyChanged.subscribe(nested);

        sut.restore([5, 6], "t5");

        expect(runs).toBe(1);
        expect(state(sut), step).toEqual(expected);
        expect([...released].sort(), step).toEqual([1, 5, 6]);
      }
    });
  }

  it("both calls are inert after dispose, and restore releases its items", async () => {
    const released: number[] = [];
    const sut: Pager = new TokenPagedComposition(backend().fetch, {
      cleanupItem: (item) => { released.push(item); },
    });
    await sut.loadMoreCommand.executeAsync();
    const before = state(sut);
    const trace = recordTrace(sut);
    sut.dispose();
    trace.splice(0);

    sut.restore([7, 8], "t2");
    sut.reset();

    expect(state(sut)).toEqual(before);
    expect(trace).toEqual([]);
    expect(released).toEqual([1, 2, 7, 8]);
  });
});

describe("TokenPagedComposition restore and reset with a failing subscriber", () => {
  afterEach(() => {
    config.onUnhandledError = null;
  });

  it("skips no later step and returns normally, as COL-073 states for a load", async () => {
    const reported: unknown[] = [];
    config.onUnhandledError = (error) => { reported.push(error); };
    const { sut } = gated();
    sut.collectionChanged.subscribe(() => { throw new Error("subscriber failed"); });
    const trace = recordTrace(sut);

    sut.reset();

    expect(trace).toEqual(REPLACED);
    await vi.waitFor(() => expect(reported).toHaveLength(1));
  });
});
