import { BehaviorSubject, combineLatest } from "rxjs";
import { describe, expect, it } from "vitest";
import { fromOne } from "../../src/index.js";

describe("many typed sources (ADR-0357)", () => {
  it("six typed sources recompute on every source", () => {
    // docs-snippet:start derived-six-sources
    const name = new BehaviorSubject("ada");
    const count = new BehaviorSubject(1);
    const tags = new BehaviorSubject<readonly string[]>(["x"]);
    const pinned = new BehaviorSubject(false);
    const updated = new BehaviorSubject(new Date(0));
    const id = new BehaviorSubject(7n);
    const summary = fromOne(
      combineLatest({ name, count, tags, pinned, updated, id }),
      ({ name, count, tags, pinned, updated, id }) =>
        `${name.toUpperCase()}:${count + 1}:${tags.join(",")}:${pinned}:${updated.getTime()}:${id}`,
    );
    // docs-snippet:end derived-six-sources

    const trace: string[] = [summary.value];
    name.next("bob");
    trace.push(summary.value);
    count.next(2);
    trace.push(summary.value);
    tags.next(["x", "y"]);
    trace.push(summary.value);
    pinned.next(true);
    trace.push(summary.value);
    updated.next(new Date(5));
    trace.push(summary.value);
    id.next(8n);
    trace.push(summary.value);
    expect(trace).toEqual([
      "ADA:2:x:false:0:7",
      "BOB:2:x:false:0:7",
      "BOB:3:x:false:0:7",
      "BOB:3:x,y:false:0:7",
      "BOB:3:x,y:true:0:7",
      "BOB:3:x,y:true:5:7",
      "BOB:3:x,y:true:5:8",
    ]);

    summary.dispose();
    expect(name.observed).toBe(false);

    /* eslint-disable @typescript-eslint/no-unsafe-return, @typescript-eslint/no-unsafe-call -- misuse probe, never called */
    const misuse = () =>
      // @ts-expect-error count is a number, so it has no toUpperCase
      fromOne(combineLatest({ name, count }), ({ count }) => count.toUpperCase());
    /* eslint-enable @typescript-eslint/no-unsafe-return, @typescript-eslint/no-unsafe-call */
    expect(typeof misuse).toBe("function");
  });
});
