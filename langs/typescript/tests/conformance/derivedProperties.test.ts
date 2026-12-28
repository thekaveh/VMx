// Conformance tests: DPROP-001..021 — derived properties.
// See spec/15-derived-properties.md, ADR-0011, ADR-0191 and ADR-0450.

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

import { BehaviorSubject, defer, type Observable, Subject } from "rxjs";
import { describe, expect, it } from "vitest";

import { type DerivedProperty, fromOne, fromSources } from "../../src/properties/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

const __dirname = dirname(fileURLToPath(import.meta.url));
const FIXTURES_DIR = join(__dirname, "..", "..", "src", "fixtures");

function loadFixture<T = unknown>(filename: string): T {
  const raw = readFileSync(join(FIXTURES_DIR, filename), "utf-8");
  return JSON.parse(raw) as T;
}

describe("DPROP-001", () => {
  it("single-source derived value computes on construction", () => {
    const s1 = new BehaviorSubject<number>(10);
    const dp = fromSources<number>([s1], (...vs) =>
      (vs[0] as number) * 2,
    );
    expect(dp.value).toBe(20);
    dp.dispose();
  });
});

describe("DPROP-002", () => {
  it("source change triggers recompute", () => {
    const s1 = new BehaviorSubject<number>(10);
    const dp = fromSources<number>([s1], (...vs) =>
      (vs[0] as number) * 2,
    );
    s1.next(5);
    expect(dp.value).toBe(10);
    dp.dispose();
  });
});

describe("DPROP-003", () => {
  it("two-source derived value", () => {
    const s1 = new BehaviorSubject<number>(3);
    const s2 = new BehaviorSubject<number>(4);
    const dp = fromSources<number>(
      [s1, s2],
      (a, b) => (a as number) + (b as number),
    );
    expect(dp.value).toBe(7);
    s2.next(6);
    expect(dp.value).toBe(9);
    dp.dispose();
  });
});

describe("DPROP-004", () => {
  it("five-source derived value (spec minimum)", () => {
    const subjects: BehaviorSubject<number>[] = [];
    for (let i = 0; i < 5; i++) subjects.push(new BehaviorSubject(i + 1));
    const dp = fromSources<number>(subjects, (...vs) =>
      (vs as number[]).reduce((a, b) => a + b, 0),
    );
    expect(dp.value).toBe(15);
    dp.dispose();
  });
});

describe("DPROP-005", () => {
  it("mutation of any source recomputes", () => {
    const subjects: BehaviorSubject<number>[] = [];
    for (let i = 0; i < 5; i++) subjects.push(new BehaviorSubject(i + 1));
    const dp = fromSources<number>(subjects, (...vs) =>
      (vs as number[]).reduce((a, b) => a + b, 0),
    );
    subjects[2]!.next(30);
    expect(dp.value).toBe(1 + 2 + 30 + 4 + 5);
    dp.dispose();
  });
});

describe("DPROP-006", () => {
  it("default-built derived property is read-only", () => {
    const s1 = new BehaviorSubject<number>(1);
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number);
    for (const v of [0, 1, 42, -7]) {
      expect(dp.canSet(v)).toBe(false);
    }
    dp.dispose();
  });
});

describe("DPROP-007", () => {
  it("validator + write-back enables setValue", () => {
    const s1 = new BehaviorSubject<number>(0);
    const recorder: number[] = [];
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number, {
      canSet: (v) => v > 0,
      setAction: (v) => recorder.push(v),
    });
    dp.setValue(5);
    expect(recorder).toEqual([5]);
    expect(() => dp.setValue(-1)).toThrow();
    expect(recorder).toEqual([5]);
    dp.dispose();
  });
});

describe("DPROP-008", () => {
  it("write-back action receives the value", () => {
    const s1 = new BehaviorSubject<number>(0);
    const recorder: number[] = [];
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number, {
      canSet: () => true,
      setAction: (v) => recorder.push(v),
    });
    dp.setValue(7);
    expect(recorder).toEqual([7]);
    dp.dispose();
  });
});

describe("DPROP-009", () => {
  it("valueChanged emits on recompute", () => {
    const s1 = new BehaviorSubject<number>(1);
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number);
    const observed: number[] = [];
    const sub = dp.valueChanged.subscribe((v) => observed.push(v));
    s1.next(2);
    s1.next(3);
    expect(observed).toEqual([2, 3]);
    sub.unsubscribe();
    dp.dispose();
  });
});

describe("DPROP-014", () => {
  it("value raises until every source emits, and the first value is silent", () => {
    const s1 = new Subject<number>();
    const s2 = new Subject<number>();
    const dp = fromSources<number>(
      [s1, s2],
      (...vs) => (vs[0] as number) + (vs[1] as number),
    );
    const observed: number[] = [];
    const sub = dp.valueChanged.subscribe((v) => observed.push(v));
    s1.next(1);
    expect(() => dp.value).toThrow(/no value yet/);
    s2.next(2);
    expect(dp.value).toBe(3);
    expect(observed).toEqual([]);
    sub.unsubscribe();
    dp.dispose();
  });
});

describe("DPROP-010", () => {
  it("valueChanged does not emit when transform output unchanged", () => {
    const s1 = new BehaviorSubject<number>(5);
    const s2 = new BehaviorSubject<number>(5);
    const dp = fromSources<number>(
      [s1, s2],
      (a, b) => (a as number) + (b as number),
    );
    const observed: number[] = [];
    const sub = dp.valueChanged.subscribe((v) => observed.push(v));
    s1.next(3); // 3+5 = 8 → emit
    s2.next(7); // 3+7 = 10 → emit
    expect(observed).toEqual([8, 10]);
    s1.next(3); // 3+7 still 10 → no emit
    expect(observed).toEqual([8, 10]);
    sub.unsubscribe();
    dp.dispose();
  });
});

describe("DPROP-011", () => {
  it("dispose ends subscriptions; valueChanged completes", () => {
    const s1 = new BehaviorSubject<number>(1);
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number);
    const observed: number[] = [];
    let completed = false;
    const sub = dp.valueChanged.subscribe({
      next: (v) => observed.push(v),
      complete: () => {
        completed = true;
      },
    });
    s1.next(2);
    expect(observed).toEqual([2]);
    dp.dispose();
    expect(completed).toBe(true);
    s1.next(3);
    expect(dp.value).toBe(2);
    sub.unsubscribe();
  });

  // Dispose path — not a conformance ID, but a regression guard for the
  // _disposed idempotence guard. Mirrors the Python test.
  it("dispose is idempotent", () => {
    const s1 = new BehaviorSubject<number>(1);
    const dp = fromSources<number>([s1], (...vs) => vs[0] as number);
    dp.dispose();
    expect(() => dp.dispose()).not.toThrow();
  });
});

type FixtureMutation = [number, unknown];
interface FixtureScenario {
  name: string;
  sources_initial: unknown[];
  transform: string;
  mutations: FixtureMutation[];
  expected_values: unknown[];
  expected_emissions: unknown[];
}
interface Fixture {
  scenarios: FixtureScenario[];
}

const TRANSFORMS: Record<string, (...vs: unknown[]) => unknown> = {
  sum: (...vs) => (vs as number[]).reduce((a, b) => a + b, 0),
  concat: (...vs) => vs.map((v) => String(v)).join(""),
};

describe("DPROP-012", () => {
  it("derived-property scenarios match fixture", () => {
    const fixture = loadFixture<Fixture>("derived-properties.json");
    expect(fixture.scenarios.length).toBeGreaterThan(0);
    for (const scenario of fixture.scenarios) {
      const transform = TRANSFORMS[scenario.transform]!;
      const subjects = scenario.sources_initial.map(
        (v) => new BehaviorSubject<unknown>(v),
      );
      const dp = fromSources<unknown>(subjects, transform);
      const emissions: unknown[] = [];
      const sub = dp.valueChanged.subscribe((v) => emissions.push(v));
      const actuals: unknown[] = [dp.value];
      for (const [idx, val] of scenario.mutations) {
        subjects[idx]!.next(val);
        actuals.push(dp.value);
      }
      expect(actuals).toEqual(scenario.expected_values);
      expect(emissions).toEqual(scenario.expected_emissions);
      sub.unsubscribe();
      dp.dispose();
    }
  });
});

describe("DPROP-013", () => {
  it("a failing valueChanged subscriber stops neither the property nor the other subscribers (one source)", async () => {
    const s1 = new BehaviorSubject<number>(0);
    const dp = fromSources<number>([s1], (...vs) => (vs[0] as number) * 10);
    const a: number[] = [];
    const b: number[] = [];
    dp.valueChanged.subscribe((v) => {
      a.push(v);
      throw new Error("subscriber A failed");
    });
    dp.valueChanged.subscribe((v) => b.push(v));

    const unhandled = await withUnhandledErrors(() => {
      expect(() => s1.next(1)).not.toThrow();
      expect(() => s1.next(2)).not.toThrow();
    });

    expect(dp.value).toBe(20);
    expect(a).toEqual([10, 20]);
    expect(b).toEqual([10, 20]);
    expect(unhandled).toHaveLength(2);
    dp.dispose();
  });

  it("a failing valueChanged subscriber stops neither the property nor the other subscribers (two sources)", async () => {
    const s1 = new BehaviorSubject<number>(1);
    const s2 = new BehaviorSubject<number>(2);
    const dp = fromSources<number>(
      [s1, s2],
      (x, y) => (x as number) + (y as number),
    );
    const a: number[] = [];
    const b: number[] = [];
    dp.valueChanged.subscribe((v) => {
      a.push(v);
      throw new Error("subscriber A failed");
    });
    dp.valueChanged.subscribe((v) => b.push(v));

    const unhandled = await withUnhandledErrors(() => {
      expect(() => s1.next(10)).not.toThrow();
      expect(() => s2.next(20)).not.toThrow();
    });

    expect(dp.value).toBe(30);
    expect(a).toEqual([12, 30]);
    expect(b).toEqual([12, 30]);
    expect(unhandled).toHaveLength(2);
    dp.dispose();
  });
});

describe("DPROP-015", () => {
  it("a failing transform stops one recompute, and the property recovers (one source)", async () => {
    const s = new Subject<number>();
    const dp = fromOne(s, (v) => {
      if (v === 2) throw new Error("bad input");
      return v * 10;
    });
    const changes: number[] = [];
    dp.valueChanged.subscribe((v) => changes.push(v));

    s.next(1);
    const unhandled = await withUnhandledErrors(() => {
      expect(() => s.next(2)).not.toThrow();
    });
    expect(dp.value).toBe(10);
    expect(changes).toEqual([]);
    expect(unhandled).toHaveLength(1);

    s.next(3);
    expect(dp.value).toBe(30);
    expect(changes).toEqual([30]);
    dp.dispose();
  });

  it("a failing first computation leaves no value, and a later valid one stores it silently", async () => {
    const first = new BehaviorSubject<number>(2);
    const second = new BehaviorSubject<number>(0);
    let dp!: DerivedProperty<number>;
    const unhandled = await withUnhandledErrors(() => {
      dp = fromSources<number>([first, second], (...vs) => {
        const head = vs[0] as number;
        if (head === 2) throw new Error("bad input");
        return head * 10 + (vs[1] as number);
      });
    });
    expect(unhandled).toHaveLength(1);
    expect(() => dp.value).toThrow();

    const changes: number[] = [];
    dp.valueChanged.subscribe((v) => changes.push(v));
    first.next(1);
    expect(dp.value).toBe(10);
    expect(changes).toEqual([]);
    dp.dispose();
  });
});

describe("DPROP-016", () => {
  it("a failing source keeps the last value and does not complete valueChanged", async () => {
    const s = new Subject<number>();
    const dp = fromOne(s, (v) => v * 10);
    let completed = false;
    dp.valueChanged.subscribe({ complete: () => (completed = true) });
    s.next(1);

    const unhandled = await withUnhandledErrors(() => {
      expect(() => s.error(new Error("source failed"))).not.toThrow();
    });
    expect(dp.value).toBe(10);
    expect(completed).toBe(false);
    expect(unhandled).toHaveLength(1);

    dp.dispose();
    expect(completed).toBe(true);
  });

  it("a completing source keeps the last value; valueChanged completes only at dispose", () => {
    const s = new Subject<number>();
    const dp = fromOne(s, (v) => v * 10);
    let completed = false;
    dp.valueChanged.subscribe({ complete: () => (completed = true) });
    s.next(1);

    s.complete();
    expect(dp.value).toBe(10);
    expect(completed).toBe(false);

    dp.dispose();
    expect(completed).toBe(true);
  });
});

describe("DPROP-017", () => {
  it("equality follows Object.is: NaN is not republished, -0 differs from 0", () => {
    const s = new Subject<number>();
    const dp = fromOne(s, (v) => v);
    const changes: number[] = [];
    dp.valueChanged.subscribe((v) => changes.push(v));

    for (const v of [1, NaN, NaN, 0, -0]) s.next(v);

    expect(changes.map((x) => (Object.is(x, -0) ? "-0" : String(x)))).toEqual(["NaN", "0", "-0"]);
    dp.dispose();
  });

  it("a value-equal new instance is published, since TypeScript compares by identity", () => {
    const s = new Subject<{ x: number }>();
    const dp = fromOne(s, (v) => v);
    const changes: { x: number }[] = [];
    dp.valueChanged.subscribe((v) => changes.push(v));

    s.next({ x: 1 });
    s.next({ x: 1 });

    expect(changes).toHaveLength(1);
    dp.dispose();
  });
});

/** Records each value and the completion that `stream` delivers, in order. */
function record<T>(stream: Observable<T>): (T | "done")[] {
  const seen: (T | "done")[] = [];
  stream.subscribe({ next: (v) => seen.push(v), complete: () => seen.push("done") });
  return seen;
}

describe("DPROP-018", () => {
  it("values replays the current value, then delivers each later value", async () => {
    const s = new Subject<number>();
    const dp = fromOne(s, (v) => v);
    const a: number[] = [];
    const log: [string, number, number][] = [];
    dp.values.subscribe((v) => {
      a.push(v);
      log.push(["A", v, dp.value]);
      throw new Error("subscriber A failed");
    });
    dp.valueChanged.subscribe((v) => log.push(["C", v, dp.value]));

    const unhandled = await withUnhandledErrors(() => {
      expect(() => s.next(1)).not.toThrow();
      s.next(1);
      const b = record(dp.values);
      expect(b).toEqual([1]);
      dp.values.subscribe((v) => log.push(["B", v, dp.value]));
      expect(() => s.next(2)).not.toThrow();
      expect(b).toEqual([1, 2]);
    });

    expect(a).toEqual([1, 2]);
    expect(log).toEqual([
      ["A", 1, 1],
      ["B", 1, 1],
      ["C", 2, 2],
      ["A", 2, 2],
      ["B", 2, 2],
    ]);
    expect(unhandled).toHaveLength(2);
    dp.dispose();
  });
});

describe("DPROP-019", () => {
  it("values completes at disposal and adds no source subscription", () => {
    const s = new BehaviorSubject<number>(7);
    let subscriptions = 0;
    const counted = defer(() => {
      subscriptions += 1;
      return s;
    });
    const dp = fromOne(counted, (v) => v);
    const a = record(dp.values);
    const b = record(dp.values);

    s.complete();
    expect(a).toEqual([7]);
    expect(b).toEqual([7]);
    expect(record(dp.values)).toEqual([7]);

    dp.dispose();
    dp.dispose();
    expect(a).toEqual([7, "done"]);
    expect(b).toEqual([7, "done"]);
    expect(record(dp.values)).toEqual(["done"]);
    expect(subscriptions).toBe(1);
  });

  it("a values subscriber that disposes the property ends every subscriber after the same value", () => {
    const s = new BehaviorSubject<number>(1);
    const dp = fromOne(s, (v) => v);
    const a: (number | "done")[] = [];
    dp.values.subscribe({
      next: (v) => {
        a.push(v);
        if (v === 2) dp.dispose();
      },
      complete: () => a.push("done"),
    });
    const b = record(dp.values);

    s.next(2);
    expect(a).toEqual([1, 2, "done"]);
    expect(b).toEqual([1, 2, "done"]);
  });
});

describe("DPROP-020", () => {
  it("values keeps the stored order when a subscriber changes a source", () => {
    const s = new BehaviorSubject<number>(1);
    const dp = fromOne(s, (v) => v);
    const a: number[] = [];
    const c: number[] = [];
    let fromA: unknown[] = [];
    let fromC: unknown[] = [];
    // A records a value at the end of its callback, so a nested delivery would come first.
    dp.values.subscribe((v) => {
      if (v === 2) s.next(3);
      if (v === 6) fromA = record(dp.values);
      a.push(v);
    });
    const b = record(dp.values);
    dp.valueChanged.subscribe((v) => {
      c.push(v);
      if (v === 4) s.next(5);
      if (v === 6) fromC = record(dp.values);
    });

    s.next(2);
    expect(a).toEqual([1, 2, 3]);
    expect(b).toEqual([1, 2, 3]);
    expect(c).toEqual([2, 3]);

    s.next(4);
    expect(a.slice(3)).toEqual([4, 5]);
    expect(b.slice(3)).toEqual([4, 5]);

    s.next(6);
    expect(fromA).toEqual([6]);
    expect(fromC).toEqual([6]);

    const late: number[] = [];
    dp.values.subscribe((v) => {
      late.push(v);
      if (v === 6) s.next(7);
    });
    expect(late).toEqual([6, 7]);
    expect(a.slice(5)).toEqual([6, 7]);
    expect(b.slice(5)).toEqual([6, 7]);
    dp.dispose();
  });
});

describe("DPROP-021", () => {
  it("valueChanged delivers the values in order to every subscriber", () => {
    const s = new BehaviorSubject<number>(1);
    const dp = fromOne(s, (v) => v);
    const first: number[] = [];
    const second: number[] = [];
    dp.valueChanged.subscribe((v) => {
      first.push(v);
      if (v === 2) s.next(3);
    });
    dp.valueChanged.subscribe((v) => second.push(v));

    s.next(2);

    expect(first).toEqual([2, 3]);
    expect(second).toEqual([2, 3]);
    expect(dp.value).toBe(3);
  });

  it("disposal inside a delivery drops the waiting change", () => {
    const s = new BehaviorSubject<number>(1);
    const dp = fromOne(s, (v) => v);
    const second: number[] = [];
    let completions = 0;
    dp.valueChanged.subscribe((v) => {
      if (v === 2) {
        s.next(3);
        dp.dispose();
      }
    });
    dp.valueChanged.subscribe({ next: (v) => second.push(v), complete: () => (completions += 1) });

    s.next(2);

    // Disposal completes the stream at once, so the current value does not reach the
    // later subscriber, and the waiting change 3 is dropped (ADR-0474 §2).
    expect(second).not.toContain(3);
    expect(completions).toBe(1);
  });
});
