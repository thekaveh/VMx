// The edges of DerivedProperty.values beside DPROP-018..020 (spec/15 §4.3, ADR-0450).
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { type Observable, Subject, take } from "rxjs";
import { describe, expect, it } from "vitest";

import { DerivedProperty, fromOne } from "../../src/properties/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

/** Collects every object that nothing refers to any more. */
async function collectGarbage(): Promise<void> {
  await new Promise((resolve) => setTimeout(resolve, 0)); // a WeakRef holds its target until the job that made it ends
  setFlagsFromString("--expose-gc");
  (runInNewContext("gc") as () => void)();
}

describe("DerivedProperty.values", () => {
  it("delivers every value that a subscriber stores while it handles its replay", () => {
    const source = new Subject<number>();
    const property = new DerivedProperty(source);
    source.next(1);
    const seen: number[] = [];
    property.values.subscribe((value) => {
      seen.push(value);
      if (value === 1) for (const next of [2, 3, 4]) source.next(next);
    });

    expect(seen).toEqual([1, 2, 3, 4]);
  });

  it("seeds a derived property over another one, also with a late first value", () => {
    const source = new Subject<number>();
    const first = fromOne(source, (value) => value * 10);
    const early = fromOne(first.values, (value) => value + 1);
    source.next(1);
    const late = fromOne(first.values, (value) => value + 2);

    expect([early.value, late.value]).toEqual([11, 12]);
    source.next(2);
    expect([early.value, late.value]).toEqual([21, 22]);
  });

  it("replays undefined as a value, and nothing before the first value", () => {
    const source = new Subject<number | undefined>();
    const property = new DerivedProperty(source);
    const seen: unknown[] = [];
    property.values.subscribe((value) => seen.push(value));
    expect(seen).toEqual([]);

    source.next(undefined);
    property.values.subscribe((value) => seen.push(value));
    expect(seen).toEqual([undefined, undefined]);
  });

  it("delivers nothing to a subscriber that left, also when it leaves during a delivery", () => {
    const source = new Subject<number>();
    const property = new DerivedProperty(source);
    source.next(1);
    const once: number[] = [];
    property.values.pipe(take(1)).subscribe((value) => once.push(value));
    const seen: number[] = [];
    property.values.subscribe((value) => {
      if (value === 2) later.unsubscribe();
    });
    const later = property.values.subscribe((value) => seen.push(value));

    source.next(2);
    source.next(3);
    expect(once).toEqual([1]);
    expect(seen).toEqual([1]);
  });

  it("completes a subscriber that disposes the property while it handles its replay", () => {
    const source = new Subject<number>();
    const property = new DerivedProperty(source);
    source.next(1);
    const seen: unknown[] = [];
    property.values.subscribe({
      next: (value) => {
        seen.push(value);
        property.dispose();
        seen.push("disposed");
      },
      complete: () => seen.push("done"),
    });

    expect(seen).toEqual([1, "disposed", "done"]);
  });

  it("delivers the stored value and then completes when a valueChanged subscriber disposes the property", () => {
    const source = new Subject<number>();
    const property = new DerivedProperty(source);
    source.next(1);
    property.valueChanged.subscribe(() => property.dispose());
    const seen: unknown[] = [];
    property.values.subscribe({ next: (value) => seen.push(value), complete: () => seen.push("done") });

    source.next(2);
    expect(seen).toEqual([1, 2, "done"]);
  });

  it("completes without a value when the property is disposed before its first value", () => {
    const property = new DerivedProperty(new Subject<number>());
    const seen: unknown[] = [];
    property.values.subscribe({ next: (value) => seen.push(value), complete: () => seen.push("done") });

    property.dispose();
    expect(seen).toEqual(["done"]);
    expect(() => property.value).toThrow("no value yet");
  });

  it("stays open and keeps the last value when the source fails", async () => {
    const source = new Subject<number>();
    const property = new DerivedProperty(source);
    source.next(1);
    const seen: unknown[] = [];
    property.values.subscribe({ next: (value) => seen.push(value), complete: () => seen.push("done") });

    const unhandled = await withUnhandledErrors(() => source.error(new Error("source failed")));
    property.values.subscribe((value) => seen.push(value));
    expect(seen).toEqual([1, 1]);
    expect(unhandled).toHaveLength(1);
  });

  it("a kept stream holds the value of a live property only", async () => {
    const open = (): { values: Observable<object>; value: WeakRef<object>; dispose: () => void } => {
      const source = new Subject<object>();
      const property = new DerivedProperty(source);
      const value = {};
      source.next(value);
      return { values: property.values, value: new WeakRef(value), dispose: () => property.dispose() };
    };
    const live = open();
    const disposed = open();
    disposed.dispose();
    disposed.dispose = () => {}; // drops the property, which keeps its last value

    await collectGarbage();
    expect(live.value.deref()).toBeDefined();
    expect(disposed.value.deref()).toBeUndefined();
    expect([live.values, disposed.values]).toHaveLength(2);
  });

  it("keeps no subscriber that left", async () => {
    const property = new DerivedProperty(new Subject<number>());
    const subscribeAndLeave = (): WeakRef<object> => {
      const subscription = property.values.subscribe();
      subscription.unsubscribe();
      return new WeakRef(subscription);
    };

    const left = subscribeAndLeave();
    await collectGarbage();
    expect(left.deref()).toBeUndefined();
    property.dispose();
  });
});
