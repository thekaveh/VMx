import { distinctUntilChanged, Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import { fromOne } from "../../src/index.js";

describe("comparer recipe (ADR-0358)", () => {
  it("drops values equal by id before the factory, so the property never sees them", () => {
    const subject = new Subject<{ id: number; label: string }>();
    const dp = fromOne(
      subject.pipe(distinctUntilChanged((p, q) => p.id === q.id)),
      (x) => x,
    );
    const seen: { id: number; label: string }[] = [];
    dp.valueChanged.subscribe((v) => seen.push(v));

    subject.next({ id: 1, label: "a" });
    const first = dp.value;
    subject.next({ id: 1, label: "b" });
    expect(dp.value).toBe(first);
    expect(seen).toEqual([]);

    subject.next({ id: 2, label: "c" });
    expect(seen).toEqual([{ id: 2, label: "c" }]);
    dp.dispose();
  });
});
