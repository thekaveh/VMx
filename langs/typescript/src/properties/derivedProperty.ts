import { combineLatest, Observable, OperatorFunction, Subject, Subscription } from "rxjs";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";
import { reportUnhandled } from "../services/reportUnhandled.js";
import { CurrentValueStream } from "./currentValueStream.js";

const VALUE: readonly string[] = ["value"];

/**
 * Registry key of the internal state seam that VMx's own adapters (for
 * example `@thekaveh/vmx-react`) use to observe the silent first value. It is
 * not part of the specified DerivedProperty surface, but published
 * `@thekaveh/vmx-react` versions read this key for every core in `^3.24.1`,
 * so a 3.x core must keep it, or installed adapters break.
 */
const OBSERVE_STATE: symbol = Symbol.for("@thekaveh/vmx:DerivedProperty.observeState");

/**
 * Maps like rxjs `map`, but a throwing transform is reported through
 * `reportUnhandled` and that one value is dropped (spec/15 §4.2). The source
 * stays subscribed, so the next value recomputes.
 */
function guardedMap<T, R>(project: (value: T) => R): OperatorFunction<T, R> {
  return (source) =>
    new Observable<R>((subscriber) =>
      source.subscribe({
        next(value) {
          let result: R;
          try {
            result = project(value);
          } catch (error) {
            reportUnhandled(error);
            return;
          }
          subscriber.next(result);
        },
        error: (error: unknown) => subscriber.error(error),
        complete: () => subscriber.complete(),
      }),
    );
}

/**
 * DerivedProperty — value derived from N source observables.
 *
 * See spec/15-derived-properties.md and ADR-0011.
 */
export class DerivedProperty<TValue> {
  #value: TValue | undefined;
  #hasValue = false;
  readonly #changes = new Subject<TValue>();
  // Changes made while a value is being delivered wait here, so every subscriber
  // receives the values in order (ADR-0474, spec/15 §4.3).
  #pending: TValue[] = [];
  #emitting = false;
  readonly #values = new CurrentValueStream<TValue>();
  /** Signals the first value and every later change; carries no value. */
  readonly #states = new Subject<void>();
  readonly #subscription: Subscription;
  #disposed = false;
  readonly #canSet: ((v: TValue) => boolean) | null;
  readonly #setAction: ((v: TValue) => void) | null;

  constructor(
    derivedStream: Observable<TValue>,
    canSet: ((v: TValue) => boolean) | null = null,
    setAction: ((v: TValue) => void) | null = null,
  ) {
    this.#canSet = canSet;
    this.#setAction = setAction;
    this.#subscription = derivedStream.subscribe({
      next: (v) => {
        const first = !this.#hasValue;
        if (!first && Object.is(v, this.#value)) return;
        this.#value = v;
        this.#hasValue = true;
        this.#values.set(v);
        const native = nativeTracking;
        if (native === null) DerivedProperty.#publish(this, v, first);
        // R15.2: the native node commits before the delivery.
        else native.run(null, "publication", () => {
          native.commit(this, VALUE);
          DerivedProperty.#publish(this, v, first);
        });
      },
      // A failing source ends that source; the last value stays (spec/15 §4.2).
      error: (error: unknown) => reportUnhandled(error),
    });
  }

  // Static, so that an instance carries no private-method brand (no new per-instance memory).
  static #publish<T>(property: DerivedProperty<T>, value: T, first: boolean): void {
    // The first value is not a ValueChanged emission (DPROP-009).
    if (!first) DerivedProperty.#emitChange(property, value);
    property.#values.deliver();
    property.#states.next();
  }

  static {
    // Internal adapter seam, defined here so it can read #states but stays
    // out of the declarations: calls `listener` when the first value is
    // stored and after every `valueChanged` emission, without subscribing
    // upstream again. Returns an idempotent unsubscribe function.
    Object.defineProperty(DerivedProperty.prototype, OBSERVE_STATE, {
      value(this: DerivedProperty<unknown>, listener: () => void): () => void {
        const subscription = this.#states.subscribe({ next: listener });
        return () => subscription.unsubscribe();
      },
    });
  }

  get value(): TValue {
    // A native node of registered reactive state (R15.1), also while there is no value yet.
    nativeTracking?.track(this, "value");
    if (!this.#hasValue) {
      throw new Error(
        "Derived property has no value yet — no source has emitted.",
      );
    }
    return this.#value as TValue;
  }

  get valueChanged(): Observable<TValue> {
    return this.#changes.asObservable();
  }

  /**
   * Replays the current value to each new subscriber, then delivers each later value, the first one included. Each
   * value arrives after its `valueChanged` emission. Completes on `dispose()`; a later subscriber receives completion
   * only (spec/15 §4.3, ADR-0450).
   */
  get values(): Observable<TValue> {
    return this.#values.asObservable();
  }

  canSet(value: TValue): boolean {
    // A disposed property rejects writes (spec/15 §4).
    if (this.#disposed) return false;
    return this.#canSet ? this.#canSet(value) : false;
  }

  setValue(value: TValue): void {
    // The setter action is user code, so its writes deliver as they happen (R15.2).
    operate("setValue()", this, DerivedProperty.#setValue, value, "mutation");
  }

  static #setValue<T>(this: void, property: DerivedProperty<T>, value: T): void {
    if (!property.canSet(value)) {
      throw new Error("canSet returned false for the given value");
    }
    if (property.#setAction) property.#setAction(value);
  }

  dispose(): void {
    operate("dispose()", this, DerivedProperty.#dispose);
  }

  // Delivers a change in order: one that a subscriber causes while a value is delivered
  // waits until that value has reached every subscriber.
  static #emitChange<T>(property: DerivedProperty<T>, value: T): void {
    property.#pending.push(value);
    if (property.#emitting) return;
    property.#emitting = true;
    try {
      while (property.#pending.length > 0) {
        property.#changes.next(property.#pending.shift() as T);
      }
    } finally {
      property.#emitting = false;
    }
  }

  static #dispose<T>(this: void, property: DerivedProperty<T>): void {
    if (property.#disposed) return;
    property.#disposed = true;
    // The changes that wait are dropped, so the stream completes once (ADR-0474 §2).
    property.#pending = [];
    nativeTracking?.release(property);
    property.#subscription.unsubscribe();
    property.#changes.complete();
    property.#values.complete();
    property.#states.complete();
  }
}

export interface DerivedFromSourcesOptions<TValue> {
  canSet?: (value: TValue) => boolean;
  setAction?: (value: TValue) => void;
}

/** Build a DerivedProperty from one typed source (ADR-0035 §2 DP2). */
export function fromOne<T1, TValue>(
  s1: Observable<T1>,
  transform: (v1: T1) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  return new DerivedProperty<TValue>(
    s1.pipe(guardedMap((v1) => transform(v1))),
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/** Build a DerivedProperty from two typed sources (ADR-0035 §2 DP2). */
export function fromTwo<T1, T2, TValue>(
  s1: Observable<T1>,
  s2: Observable<T2>,
  transform: (v1: T1, v2: T2) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  return new DerivedProperty<TValue>(
    combineLatest([s1, s2]).pipe(guardedMap(([v1, v2]) => transform(v1, v2))),
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/** Build a DerivedProperty from three typed sources (ADR-0035 §2 DP2). */
export function fromThree<T1, T2, T3, TValue>(
  s1: Observable<T1>,
  s2: Observable<T2>,
  s3: Observable<T3>,
  transform: (v1: T1, v2: T2, v3: T3) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  return new DerivedProperty<TValue>(
    combineLatest([s1, s2, s3]).pipe(
      guardedMap(([v1, v2, v3]) => transform(v1, v2, v3)),
    ),
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/** Build a DerivedProperty from four typed sources (ADR-0035 §2 DP2). */
export function fromFour<T1, T2, T3, T4, TValue>(
  s1: Observable<T1>,
  s2: Observable<T2>,
  s3: Observable<T3>,
  s4: Observable<T4>,
  transform: (v1: T1, v2: T2, v3: T3, v4: T4) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  return new DerivedProperty<TValue>(
    combineLatest([s1, s2, s3, s4]).pipe(
      guardedMap(([v1, v2, v3, v4]) => transform(v1, v2, v3, v4)),
    ),
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/** Build a DerivedProperty from five typed sources (ADR-0035 §2 DP2). */
export function fromFive<T1, T2, T3, T4, T5, TValue>(
  s1: Observable<T1>,
  s2: Observable<T2>,
  s3: Observable<T3>,
  s4: Observable<T4>,
  s5: Observable<T5>,
  transform: (v1: T1, v2: T2, v3: T3, v4: T4, v5: T5) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  return new DerivedProperty<TValue>(
    combineLatest([s1, s2, s3, s4, s5]).pipe(
      guardedMap(([v1, v2, v3, v4, v5]) => transform(v1, v2, v3, v4, v5)),
    ),
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/**
 * Build a DerivedProperty from N source observables.
 */
export function fromSources<TValue>(
  sources: Observable<unknown>[],
  transform: (...values: unknown[]) => TValue,
  opts?: DerivedFromSourcesOptions<TValue>,
): DerivedProperty<TValue> {
  if (sources.length === 0) {
    throw new Error("At least one source is required");
  }
  let stream: Observable<TValue>;
  if (sources.length === 1) {
    const [first] = sources;
    if (!first) throw new Error("Source observable is undefined");
    stream = first.pipe(guardedMap((v) => transform(v)));
  } else {
    stream = combineLatest(sources).pipe(guardedMap((arr) => transform(...arr)));
  }
  return new DerivedProperty<TValue>(
    stream,
    opts?.canSet ?? null,
    opts?.setAction ?? null,
  );
}

/**
 * Alias of {@link fromSources}.
 *
 * @deprecated Use {@link fromSources}. `fromMany` is removed in 4.0.0 (#1586).
 */
export const fromMany = fromSources;
