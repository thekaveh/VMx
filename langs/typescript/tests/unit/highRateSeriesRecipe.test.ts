// The high-rate series recipe of state-reactive-helpers.md (#1711). No conformance ID.
import { auditTime, VirtualTimeScheduler, type SchedulerLike, type Subscription } from "rxjs";
import { describe, expect, it } from "vitest";
import { ObservableList } from "../../src/index.js";

// docs-snippet:start high-rate-series
interface Point {
  readonly step: number;
  readonly value: number;
}

interface Bucket {
  readonly step: number;
  readonly min: number;
  readonly max: number;
  readonly last: number;
}

/** Appends one arriving chunk in one batch: one reset, at most one Count. */
function ingest(points: ObservableList<Point>, chunk: readonly Point[]): void {
  points.withBatch(() => {
    for (const point of chunk) points.push(point);
  });
}

/** At most `count` buckets, each with the minimum, maximum and last value. */
function bucketSeries(points: readonly Point[], count: number): Bucket[] {
  const size = Math.max(1, Math.ceil(points.length / count));
  const buckets: Bucket[] = [];
  points.forEach(({ step, value }, index) => {
    const open = buckets.at(-1);
    if (open === undefined || index % size === 0) {
      buckets.push({ step, min: value, max: value, last: value });
    } else {
      buckets[buckets.length - 1] = {
        step: open.step,
        min: Math.min(open.min, value),
        max: Math.max(open.max, value),
        last: value,
      };
    }
  });
  return buckets;
}

/** Draws at most once per interval, from the latest list, after a change. */
function drawSampled(
  points: ObservableList<Point>,
  intervalMs: number,
  buckets: number,
  scheduler: SchedulerLike,
  draw: (view: Bucket[]) => void,
): Subscription {
  return points.reset
    .pipe(auditTime(intervalMs, scheduler))
    .subscribe(() => draw(bucketSeries(points.toArray(), buckets)));
}
// docs-snippet:end high-rate-series

const value = (step: number): number =>
  step === 4_321 ? 10 : step === 7_777 ? -10 : Math.sin(step / 50);

describe("high-rate series recipe", () => {
  it("draws at most once per interval and keeps the extremes", () => {
    const scheduler = new VirtualTimeScheduler();
    const points = new ObservableList<Point>();
    const draws: { at: number; view: Bucket[] }[] = [];
    drawSampled(points, 100, 500, scheduler, (view) => draws.push({ at: scheduler.now(), view }));
    points.withBatch(() => undefined); // An empty batch sends no reset and draws nothing.
    for (let batch = 0; batch < 100; batch += 1) {
      const chunk = Array.from({ length: 100 }, (_, i) => ({ step: batch * 100 + i, value: value(batch * 100 + i) }));
      scheduler.schedule(() => ingest(points, chunk), 5 + batch * 10);
    }
    scheduler.flush();

    // The batch of 105 ms runs before the draw due at 105 ms.
    expect(draws.map((d) => d.at)).toEqual([105, 215, 325, 435, 545, 655, 765, 875, 985, 1_095]);
    const last = draws.at(-1)?.view ?? [];
    const extremes = [Math.min(...last.map((b) => b.min)), Math.max(...last.map((b) => b.max))];
    expect([points.length, last.length, ...extremes]).toEqual([10_000, 500, -10, 10]);
    expect(last.at(-1)?.last).toBe(value(9_999));
  });
});
