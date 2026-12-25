/**
 * Checked source of the "Ticks And Interpolation" recipe in
 * docs/content/primitives/state-reactive-helpers.md (ADR-0460). No conformance ID.
 */
import type { SchedulerLike } from "rxjs";
import { describe, expect, it } from "vitest";
import { FakeScheduler } from "./notifications/fakeScheduler.js";

// docs-snippet:start tick-clock
/**
 * A fixed-step tick clock on the injected scheduler. The host runs the ticks
 * that `due()` returns, then reads `alpha` to draw. Nothing here publishes.
 */
class TickClock {
  readonly #scheduler: SchedulerLike;
  readonly #ticksPerSecond: number;
  readonly #maxCatchUp: number;
  #startedAt: number;
  #readAt: number;
  #taken = 0;
  #dropped = 0;

  constructor(scheduler: SchedulerLike, ticksPerSecond: number, maxCatchUp: number) {
    if (!(ticksPerSecond > 0 && ticksPerSecond < Infinity)) {
      throw new RangeError("ticksPerSecond must be a positive number");
    }
    if (!Number.isInteger(maxCatchUp) || maxCatchUp < 1) {
      throw new RangeError("maxCatchUp must be a whole number of 1 or more");
    }
    this.#scheduler = scheduler;
    this.#ticksPerSecond = ticksPerSecond;
    this.#maxCatchUp = maxCatchUp;
    this.#startedAt = this.#readAt = scheduler.now();
  }

  /**
   * Takes the ticks to run now: at most `maxCatchUp`, and older ones are
   * dropped. A lockstep game passes the number of ticks that have their orders;
   * the others stay due.
   */
  due(ready = Infinity): number {
    const owed = Math.floor(this.#owed());
    const late = Math.max(owed - this.#maxCatchUp, 0);
    const run = Math.min(owed - late, ready);
    this.#dropped += late;
    this.#taken += late + run;
    return run;
  }

  /** 0 when the last tick was due, 1 one tick length later. Never above 1. */
  get alpha(): number {
    return Math.min(this.#owed(), 1);
  }

  /** Ticks that `due()` skipped because the host fell behind. */
  get dropped(): number {
    return this.#dropped;
  }

  /** The time since the start, in ticks, less the ticks already taken. */
  #owed(): number {
    const now = this.#scheduler.now();
    // A system clock can be set back. Count no time then, or the game stops
    // until the clock reaches its old time again.
    if (now < this.#readAt) this.#startedAt -= this.#readAt - now;
    this.#readAt = now;
    const elapsed = ((now - this.#startedAt) * this.#ticksPerSecond) / 1_000;
    return Math.max(elapsed - this.#taken, 0);
  }
}

/** The values of the previous and the current tick. `T` is never mutated. */
class Sampled<T> {
  #previous: T;
  #current: T;

  constructor(value: T) {
    this.#previous = value;
    this.#current = value;
  }

  /** A jump, such as a spawn: both samples take the value, so nothing slides. */
  snap(value: T): void {
    this.#previous = value;
    this.#current = value;
  }

  /** Call on every tick, also when the value did not change. */
  advance(next: T): void {
    this.#previous = this.#current;
    this.#current = next;
  }

  /** The value to draw at `alpha`, from the previous to the current sample. */
  at(alpha: number, lerp: (from: T, to: T, t: number) => T): T {
    return lerp(this.#previous, this.#current, alpha);
  }
}
// docs-snippet:end tick-clock

const lerp = (from: number, to: number, t: number): number => from + (to - from) * t;

/** A stand-in simulation: one unit that moves 10 units per tick. */
class World {
  tick = 0;
  x = 0;

  step(): void {
    this.tick += 1;
    this.x += 10;
  }
}

/** Draws one frame every `frameMs` up to `durationMs`, at 20 ticks per second. */
function run(frameMs: number, durationMs: number) {
  const scheduler = new FakeScheduler();
  const world = new World();
  const drawn: number[] = [];
  const draw = (x: number): void => void drawn.push(x);
  // docs-snippet:start tick-clock-frame
  const clock = new TickClock(scheduler, 20, 5); // 20 ticks per second
  const position = new Sampled(world.x);

  function frame(): void {
    for (let ticks = clock.due(); ticks > 0; ticks -= 1) {
      world.step(); // the simulation never reads the clock
      position.advance(world.x); // the presenter projects each tick
    }
    draw(position.at(clock.alpha, lerp));
  }
  // docs-snippet:end tick-clock-frame
  for (let t = frameMs; t <= durationMs; t += frameMs) {
    scheduler.advanceTo(t);
    frame();
  }
  return { world, drawn };
}

describe("tick clock recipe", () => {
  it("runs due ticks, caps the catch-up and counts the dropped ticks", () => {
    const scheduler = new FakeScheduler();
    const clock = new TickClock(scheduler, 20, 3);
    scheduler.advanceTo(49);
    expect(clock.due()).toBe(0);
    scheduler.advanceTo(50);
    expect(clock.due()).toBe(1);
    expect(clock.due()).toBe(0);
    scheduler.advanceTo(350); // six ticks are owed
    expect(clock.due()).toBe(3);
    expect(clock.dropped).toBe(3);
    scheduler.advanceTo(400);
    expect(clock.due()).toBe(1);
    expect(clock.dropped).toBe(3);
  });

  it("derives alpha from the time when the last tick was due", () => {
    const scheduler = new FakeScheduler();
    const clock = new TickClock(scheduler, 20, 5);
    scheduler.advanceTo(60); // the frame comes 10 ms after the tick was due
    expect(clock.due()).toBe(1);
    expect(clock.alpha).toBeCloseTo(0.2, 12);
    scheduler.advanceTo(75);
    expect(clock.alpha).toBe(0.5);
    scheduler.advanceTo(400);
    expect(clock.alpha).toBe(1); // no extrapolation
  });

  it.each([8, 16, 40, 60, 120])("moves evenly with a frame every %i ms", (frameMs) => {
    // A drawn value trails the simulation by one tick: 10 units per 50 ms.
    const { drawn } = run(frameMs, 1_200);
    drawn.forEach((x, index) => {
      const time = (index + 1) * frameMs;
      expect(x).toBeCloseTo(Math.max(time - 50, 0) / 5, 9);
    });
  });

  it("keeps the simulation independent of the frame rate", () => {
    const fast = run(8, 1_000); // 125 frames
    const slow = run(40, 1_000); // 25 frames
    expect(fast.world.tick).toBe(20);
    expect(slow.world.tick).toBe(20);
    expect(fast.world.x).toBe(slow.world.x);
  });

  it("holds the current value while a lockstep tick waits for its orders", () => {
    const scheduler = new FakeScheduler();
    const clock = new TickClock(scheduler, 20, 3);
    const position = new Sampled(0);
    let x = 0;
    const frame = (time: number, ready: number): number => {
      scheduler.advanceTo(time);
      for (let ticks = clock.due(ready); ticks > 0; ticks -= 1) position.advance((x += 10));
      return position.at(clock.alpha, lerp);
    };
    expect(frame(50, 1)).toBe(0);
    expect(frame(75, 0)).toBe(5);
    expect(frame(100, 0)).toBe(10); // the second tick is due and has no orders
    expect(frame(190, 0)).toBe(10); // two ticks wait
    expect(frame(190, 1)).toBe(20); // one tick got its orders, the other stays due
    expect(frame(190, 5)).toBeCloseTo(28, 9);
    expect(clock.dropped).toBe(0);
    expect(frame(1_000, 0)).toBe(30); // seventeen are owed: the clock keeps three
    expect(clock.dropped).toBe(14);
    expect(clock.due()).toBe(3);
  });

  it("counts no time when the clock stands still or is set back", () => {
    const scheduler = new FakeScheduler();
    scheduler.advanceTo(3_600_000);
    const clock = new TickClock(scheduler, 20, 5);
    scheduler.advanceTo(3_600_075);
    expect(clock.due()).toBe(1);
    expect([clock.due(), clock.alpha]).toEqual([0, 0.5]);
    scheduler.advanceTo(0); // an hour back
    expect([clock.due(), clock.alpha]).toEqual([0, 0.5]);
    scheduler.advanceTo(25);
    expect([clock.due(), clock.alpha]).toEqual([1, 0]);
    scheduler.advanceTo(10); // back again, seen first by a draw
    expect(clock.alpha).toBe(0);
    scheduler.advanceTo(60);
    expect(clock.due()).toBe(1);
  });

  it("never owes less than nothing when a set-back clock has fractions", () => {
    const scheduler = new FakeScheduler();
    scheduler.advanceTo(8.3);
    const clock = new TickClock(scheduler, 20, 5);
    scheduler.advanceTo(58.3);
    expect(clock.due()).toBe(1);
    scheduler.advanceTo(0.1); // rounding gives -1e-16 owed ticks here
    expect([clock.due(), clock.alpha]).toEqual([0, 0]);
  });

  it("does not drift: each of a million ticks is due on time", () => {
    const scheduler = new FakeScheduler();
    const clock = new TickClock(scheduler, 60, 5);
    let ticks = 0;
    let wrong = 0;
    for (let time = 50; ticks < 1_000_000; time += 50) {
      scheduler.advanceTo(time); // three ticks of 16.67 ms
      ticks += clock.due();
      if (ticks !== (time * 60) / 1_000) wrong += 1;
    }
    expect([ticks, wrong, clock.dropped]).toEqual([1_000_002, 0, 0]);
  });

  it("refuses a rate or a limit that can never run a tick", () => {
    const scheduler = new FakeScheduler();
    for (const rate of [0, -20, NaN, Infinity]) {
      expect(() => new TickClock(scheduler, rate, 5)).toThrow(RangeError);
    }
    for (const limit of [0, -1, 2.5, NaN, Infinity]) {
      expect(() => new TickClock(scheduler, 20, limit)).toThrow(RangeError);
    }
  });

  it("interpolates between two ticks, rests when unchanged and snaps on a jump", () => {
    const position = new Sampled(0);
    position.advance(10);
    expect([0, 0.5, 1].map((alpha) => position.at(alpha, lerp))).toEqual([0, 5, 10]);
    position.advance(10); // an unchanged tick still counts
    expect([0, 0.5, 1].map((alpha) => position.at(alpha, lerp))).toEqual([10, 10, 10]);
    position.snap(100);
    expect(position.at(0.5, lerp)).toBe(100);
  });
});
