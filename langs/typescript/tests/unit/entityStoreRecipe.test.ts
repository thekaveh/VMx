/**
 * Executable form of the "Large Entity Sets" recipe in
 * docs/content/integration/index.md (ADR-0457, #1660). No conformance ID.
 */
import { describe, expect, it } from "vitest";
import { ChangeSet, type ChangeSetDiff } from "../../src/index.js";

// docs-snippet:start entity-store
/** One row per entity. A write that changes nothing marks nothing. */
class EntityStore<K, Row> {
  readonly changes = new ChangeSet<K>();
  readonly #rows = new Map<K, Row>();
  readonly #equals: (a: Row, b: Row) => boolean;

  constructor(equals: (a: Row, b: Row) => boolean) {
    this.#equals = equals;
  }

  get(key: K): Row | undefined {
    return this.#rows.get(key);
  }

  keys(): Iterable<K> {
    return this.#rows.keys();
  }

  /** Pass a new row for each change. A row that was changed in place equals itself. */
  set(key: K, row: Row): void {
    const previous = this.#rows.get(key);
    if (previous !== undefined && this.#equals(previous, row)) return;
    this.#rows.set(key, row);
    if (previous === undefined) this.changes.markAdded(key);
    else this.changes.markChanged(key);
  }

  delete(key: K): void {
    if (this.#rows.delete(key)) this.changes.markRemoved(key);
  }

  dispose(): void {
    this.changes.dispose();
  }
}
// docs-snippet:end entity-store

// docs-snippet:start instance-buffer
/**
 * A renderer-owned buffer with `stride` floats per entity, packed without holes:
 * a removal moves the last entity into the freed slot. `apply` writes only the
 * slots that a taken diff touches, and then reports each of them once.
 */
class InstanceBuffer<K, Row> {
  readonly data: Float32Array;
  readonly #stride: number;
  readonly #write: (row: Row, out: Float32Array, offset: number) => void;
  readonly #slotOf = new Map<K, number>();
  readonly #keyAt: K[] = [];

  constructor(options: {
    readonly capacity: number;
    readonly stride: number;
    readonly write: (row: Row, out: Float32Array, offset: number) => void;
  }) {
    this.#stride = options.stride;
    this.#write = options.write;
    this.data = new Float32Array(options.capacity * options.stride);
  }

  /** The number of entities to draw. */
  get count(): number {
    return this.#keyAt.length;
  }

  apply(
    diff: ChangeSetDiff<K>,
    rowOf: (key: K) => Row | undefined,
    upload: (start: number, count: number) => void,
  ): void {
    const stride = this.#stride;
    const touched = new Set<number>();
    for (const key of diff.removed) {
      const slot = this.#slotOf.get(key);
      if (slot === undefined) continue;
      const last = this.#keyAt.length - 1;
      const moved = this.#keyAt.pop() as K;
      this.#slotOf.delete(key);
      if (slot === last) continue;
      this.data.copyWithin(slot * stride, last * stride, (last + 1) * stride);
      this.#keyAt[slot] = moved;
      this.#slotOf.set(moved, slot);
      touched.add(slot);
    }
    for (const key of [...diff.added, ...diff.changed]) {
      const row = rowOf(key);
      if (row === undefined) continue; // Deleted after the take: the next diff removes it.
      const slot = this.#slotOf.get(key) ?? this.#append(key);
      this.#write(row, this.data, slot * stride);
      touched.add(slot);
    }
    for (const slot of touched) {
      if (slot < this.count) upload(slot * stride, stride);
    }
  }

  #append(key: K): number {
    const slot = this.#keyAt.length;
    // A typed array ignores a write past its end, so a full buffer must fail here.
    if ((slot + 1) * this.#stride > this.data.length) throw new RangeError("The buffer is full.");
    this.#keyAt.push(key);
    this.#slotOf.set(key, slot);
    return slot;
  }
}
// docs-snippet:end instance-buffer

interface Unit {
  readonly x: number;
  readonly y: number;
}

const sameUnit = (a: Unit, b: Unit): boolean => a.x === b.x && a.y === b.y;
const writeUnit = (unit: Unit, out: Float32Array, offset: number): void => {
  out[offset] = unit.x;
  out[offset + 1] = unit.y;
};
const everything = <K>(store: { keys(): Iterable<K> }): ChangeSetDiff<K> => ({
  added: [...store.keys()],
  changed: [],
  removed: [],
});
const ignoreUpload = (): void => {};

/** The rows of a store, or of the first `count` slots of a buffer, in a stable order. */
function sorted(rows: readonly (readonly [number, number])[]): (readonly [number, number])[] {
  return [...rows].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
}
function rowsOf(store: EntityStore<number, Unit>): (readonly [number, number])[] {
  return sorted([...store.keys()].map((id) => store.get(id) as Unit).map((unit) => [unit.x, unit.y]));
}
function slotsOf(data: Float32Array, count: number): (readonly [number, number])[] {
  return sorted(Array.from({ length: count }, (_, slot) => [data[slot * 2]!, data[slot * 2 + 1]!]));
}

describe("large entity set recipe", () => {
  function setup(units: number) {
    const uploads: { start: number; count: number }[] = [];
    // The memory of the graphics card. It changes only through reported ranges.
    const gpu = new Float32Array(20_000);
    const uploadRange = (start: number, count: number): void => {
      uploads.push({ start, count });
      gpu.set(buffer.data.subarray(start, start + count), start);
    };
    // docs-snippet:start entity-tick
    const store = new EntityStore<number, Unit>((a, b) => a.x === b.x && a.y === b.y);
    const buffer = new InstanceBuffer<number, Unit>({
      capacity: 10_000,
      stride: 2,
      write: (unit, out, offset) => {
        out[offset] = unit.x;
        out[offset + 1] = unit.y;
      },
    });
    // Once per rendered frame: take everything that changed since the last frame.
    const frame = (): void => {
      buffer.apply(store.changes.take(), (id) => store.get(id), uploadRange);
    };
    // docs-snippet:end entity-tick
    for (let id = 0; id < units; id += 1) store.set(id, { x: id, y: 0 });
    const expectDrawn = (): void => expect(slotsOf(gpu, buffer.count)).toEqual(rowsOf(store));
    return { store, buffer, uploads, frame, expectDrawn };
  }

  it("uploads one range per changed entity and none for an equal write", () => {
    const { store, uploads, frame, expectDrawn } = setup(1_000);
    frame();
    expect(uploads).toHaveLength(1_000);
    uploads.length = 0;
    for (let id = 0; id < 1_000; id += 5) store.set(id, { x: id, y: 1 }); // 200 move
    for (let id = 1; id < 1_000; id += 5) store.set(id, { x: id, y: 0 }); // equal: no mark
    frame();
    expect(uploads).toHaveLength(200);
    uploads.length = 0;
    frame();
    expect(uploads).toHaveLength(0);
    expectDrawn();
  });

  it("coalesces several ticks into one frame and keeps the buffer packed", () => {
    const { store, buffer, frame, expectDrawn } = setup(10);
    frame();
    store.set(3, { x: 3, y: 5 }); // tick 1: changed
    store.delete(3); //              tick 2: removed
    store.set(10, { x: 10, y: 0 }); // added
    store.delete(10); //              added then removed: nothing
    store.delete(0);
    store.set(11, { x: 11, y: 2 });
    expect(store.changes.count).toBe(3);
    frame();
    expect(buffer.count).toBe(9);
    expectDrawn();
  });

  it("writes a moved entity to its new slot in later frames", () => {
    const { store, uploads, frame, expectDrawn } = setup(4);
    frame();
    store.delete(0); // entity 3 moves from slot 3 to slot 0
    frame();
    uploads.length = 0;
    store.set(3, { x: 3, y: 7 });
    frame();
    expect(uploads).toEqual([{ start: 0, count: 2 }]);
    expectDrawn();
    store.delete(3);
    frame();
    expectDrawn();
  });

  it("reports each touched slot once, and no slot past the drawn count", () => {
    const { store, buffer, uploads, frame, expectDrawn } = setup(4);
    frame();
    uploads.length = 0;
    store.delete(0); // entity 3 moves to slot 0 ...
    store.set(3, { x: 3, y: 7 }); // ... and changes in the same frame
    frame();
    expect(uploads).toEqual([{ start: 0, count: 2 }]);
    uploads.length = 0;
    for (const id of [3, 1, 2]) store.delete(id); // entity 2 moves to slot 0, then leaves
    frame();
    expect(buffer.count).toBe(0);
    expect(uploads).toEqual([]);
    expectDrawn();
  });

  it("draws the store after many random frames", () => {
    const { store, frame, expectDrawn } = setup(40);
    let seed = 7;
    const random = (limit: number): number => {
      seed = (seed * 48_271) % 2_147_483_647;
      return seed % limit;
    };
    for (let round = 0; round < 200; round += 1) {
      for (let write = random(12); write > 0; write -= 1) {
        const id = random(60);
        if (random(3) === 0) store.delete(id);
        else store.set(id, { x: id, y: random(4) });
      }
      frame();
      expectDrawn();
    }
  });

  it("fails when it is full, and a larger buffer starts from all keys", () => {
    const store = new EntityStore<number, Unit>(sameUnit);
    const small = new InstanceBuffer<number, Unit>({ capacity: 2, stride: 2, write: writeUnit });
    for (let id = 0; id < 3; id += 1) store.set(id, { x: id, y: 0 });
    expect(() => small.apply(store.changes.take(), (id) => store.get(id), ignoreUpload)).toThrow(RangeError);
    expect(small.count).toBe(2);
    const large = new InstanceBuffer<number, Unit>({ capacity: 4, stride: 2, write: writeUnit });
    large.apply(everything(store), (id) => store.get(id), ignoreUpload);
    expect(slotsOf(large.data, large.count)).toEqual(rowsOf(store));
  });

  it("gives several buffers one diff, and a late buffer no second slot", () => {
    const store = new EntityStore<number, Unit>(sameUnit);
    const newBuffer = () => new InstanceBuffer<number, Unit>({ capacity: 8, stride: 2, write: writeUnit });
    const [map, minimap] = [newBuffer(), newBuffer()];
    store.set(1, { x: 1, y: 0 });
    // The late buffer starts while the add of entity 1 still waits for a take.
    minimap.apply(everything(store), (id) => store.get(id), ignoreUpload);
    store.set(2, { x: 2, y: 0 });
    const diff = store.changes.take();
    for (const buffer of [map, minimap]) buffer.apply(diff, (id) => store.get(id), ignoreUpload);
    for (const buffer of [map, minimap]) {
      expect(buffer.count).toBe(2);
      expect(slotsOf(buffer.data, buffer.count)).toEqual(rowsOf(store));
    }
    // A second take in the same frame is empty, so it cannot feed a second buffer.
    expect(store.changes.take()).toEqual({ added: [], changed: [], removed: [] });
  });

  it("skips an entity that was deleted after the take, and adds it when it returns", () => {
    const store = new EntityStore<number, Unit>(sameUnit);
    const buffer = new InstanceBuffer<number, Unit>({ capacity: 8, stride: 2, write: writeUnit });
    store.set(1, { x: 1, y: 0 });
    const late = store.changes.take();
    store.delete(1);
    buffer.apply(late, (id) => store.get(id), ignoreUpload);
    expect(buffer.count).toBe(0);
    store.set(1, { x: 1, y: 4 });
    const next = store.changes.take();
    expect(next.changed).toEqual([1]); // removed, then added: the buffer never had it
    buffer.apply(next, (id) => store.get(id), ignoreUpload);
    expect(slotsOf(buffer.data, buffer.count)).toEqual([[1, 4]]);
  });

  it("marks nothing for a row that was changed in place, or for a key it does not hold", () => {
    const store = new EntityStore<number, { x: number; y: number }>(sameUnit);
    const row = { x: 1, y: 0 };
    store.set(1, row);
    store.changes.take();
    row.x = 5;
    store.set(1, row);
    store.delete(2);
    expect(store.changes.isEmpty).toBe(true);
    store.set(1, { ...row, x: 6 });
    expect(store.changes.count).toBe(1);
  });

  it("ends the pending stream with the store", () => {
    const { store, uploads, frame } = setup(1);
    let completions = 0;
    store.changes.pending.subscribe({ complete: () => (completions += 1) });
    store.dispose();
    store.dispose();
    expect(completions).toBe(1);
    store.set(1, { x: 1, y: 1 });
    frame();
    expect(uploads).toEqual([]);
  });
});
