/**
 * ChoiceState<T> — one value among N, with a select command and option rows.
 *
 * See spec/14-capabilities.md §5, ADR-0449 and CHOICE-001..CHOICE-005.
 */
import { Subject, type Observable } from "rxjs";
import { RelayCommandOf } from "../commands/relayCommand.js";
import { disposeBestEffort } from "../components/disposal.js";
import { markLibraryCommand } from "../reactive/commandSwitch.js";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";

/**
 * The native nodes that a selection changes (R15.1): `current` and `options`. They are outside the R15.1 table, as the
 * nodes of `SelectionSet` (#2168 adds the rows).
 */
const SELECTED: readonly string[] = ["current", "options"];
/** The native node that disposal changes: no option is enabled from then on. */
const OPTIONS: readonly string[] = ["options"];

/** One option of a {@link ChoiceState}: a value and how to show it. */
export interface ChoiceOption<T> {
  /** The value, as it stands in {@link ChoiceState.values}. */
  readonly value: T;
  /** The text of the option. */
  readonly label: string;
  /** True for the row of {@link ChoiceState.current}. */
  readonly isCurrent: boolean;
  /** {@link ChoiceState.canSelect} of the value. */
  readonly isEnabled: boolean;
  /** True for the row directly before the current one. */
  readonly isBeforeCurrent: boolean;
  /** True for the row directly after the current one. */
  readonly isAfterCurrent: boolean;
}

/** The construction options of a {@link ChoiceState}. */
export interface ChoiceStateOptions<T> {
  /**
   * The value that is current at first. A key that is present counts, even when it holds
   * `undefined`. Without the key, the first value is current.
   */
  readonly initial?: T;
  /** The label of a value. The default is `String(value)`. */
  readonly label?: (value: T) => string;
  /** Whether a value can be selected. By default every value can. */
  readonly enabled?: (value: T) => boolean;
}

/**
 * Holds one current value among a fixed list of values, as a segmented control or a group of
 * option cards shows it (spec/14 §5).
 *
 * The helper is standalone. It publishes nothing on a message hub: its owner forwards
 * {@link currentChanged} to its own property notification. It owns no view-model. Values are
 * compared with `Object.is`. The helper is used from one thread and takes no locks.
 *
 * The helper does not observe what `enabled` reads. When that changes, the owner calls
 * `selectCommand.raiseCanExecuteChanged()` and republishes its options property.
 *
 * @typeParam T - The type of the values.
 */
export class ChoiceState<T> {
  readonly #values: readonly T[];
  readonly #label: (value: T) => string;
  readonly #enabled: ((value: T) => boolean) | undefined;
  // The position of the current value in #values.
  #current: number;
  readonly #changes = new Subject<T>();
  // Changes made while a value is being delivered wait here, so every
  // subscriber sees the changes in order (spec/14 §5.2).
  #pending: T[] = [];
  #emitting = false;
  #disposed = false;
  // Built on first read, so a helper whose command is never read holds no
  // trigger subscription and disposal creates none.
  #selectCommand: RelayCommandOf<T> | null = null;

  /**
   * @param values - The values, in order. The helper keeps a copy.
   * @param options - The initial value, the labels and the enabled values.
   * @throws RangeError when `values` is empty or holds a value twice, or when
   * `initial` is not one of the values.
   */
  constructor(values: readonly T[], options: ChoiceStateOptions<T> = {}) {
    const copy = [...values];
    if (copy.length === 0) throw new RangeError("ChoiceState needs at least one value.");
    if (copy.some((value, index) => indexOf(copy, value) !== index)) {
      throw new RangeError("ChoiceState values must be distinct.");
    }
    const initial = "initial" in options ? indexOf(copy, options.initial) : 0;
    if (initial < 0) {
      throw new RangeError("The initial value of a ChoiceState must be one of its values.");
    }
    this.#values = Object.freeze(copy);
    this.#current = initial;
    this.#label = options.label ?? String;
    this.#enabled = options.enabled;
  }

  /** The values, in the order given to the constructor. The list never changes. */
  get values(): readonly T[] {
    return this.#values;
  }

  /** The selected value: always one of {@link values}. It stays readable after {@link dispose}. */
  get current(): T {
    nativeTracking?.track(this, "current");
    return this.#values[this.#current] as T;
  }

  /**
   * Emits the new {@link current} once for every effective change. Hot: a new
   * subscriber receives no replayed value. Completes on {@link dispose}.
   */
  get currentChanged(): Observable<T> {
    return this.#changes.asObservable();
  }

  /**
   * One row for each value, in order, computed on each read. The rows show the state at the start
   * of the read.
   */
  get options(): readonly ChoiceOption<T>[] {
    nativeTracking?.track(this, "options");
    const current = this.#current;
    return this.#values.map((value, index) => ({
      value,
      label: this.#label(value),
      isCurrent: index === current,
      isEnabled: this.canSelect(value),
      isBeforeCurrent: index === current - 1,
      isAfterCurrent: index === current + 1,
    }));
  }

  /**
   * Runs {@link select} when {@link canSelect} is true for its parameter. Owned by this helper:
   * `dispose()` disposes it, and callers must not.
   */
  get selectCommand(): RelayCommandOf<T> {
    this.#selectCommand ??= this.#buildCommand();
    return this.#selectCommand;
  }

  /**
   * True when `value` is one of {@link values} and is enabled. False after {@link dispose}. The
   * current value can be selected too: {@link select} then does nothing.
   */
  canSelect(value: T): boolean {
    return this.#selectable(value) >= 0;
  }

  /**
   * Makes `value` the current value and emits it. Does nothing when `value` is current already,
   * when {@link canSelect} is false for it, or after {@link dispose}.
   */
  select(value: T): void {
    operate("select()", this, Self.#select, value);
  }

  static #select<V>(this: void, state: ChoiceState<V>, value: V): void {
    const index = state.#selectable(value);
    // `enabled` is user code: it may have selected this value or disposed the helper.
    if (index < 0 || state.#disposed || index === state.#current) return;
    state.#current = index;
    // R15.2: also a re-entrant change commits here, before its value waits.
    nativeTracking?.commit(state, SELECTED);
    state.#pending.push(state.#values[index] as V);
    if (state.#emitting) return;
    state.#emitting = true;
    try {
      while (state.#pending.length > 0) {
        state.#changes.next(state.#pending.shift() as V);
      }
    } finally {
      state.#emitting = false;
    }
  }

  /**
   * Disposes the select command if it was read, then completes {@link currentChanged}. Every step
   * runs; the first failure is rethrown. {@link current} keeps its value, and {@link select} does
   * nothing from then on. Idempotent.
   */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<V>(this: void, state: ChoiceState<V>): void {
    if (state.#disposed) return;
    state.#disposed = true;
    nativeTracking?.release(state, OPTIONS);
    state.#pending = [];
    const command = state.#selectCommand;
    disposeBestEffort([
      () => command?.dispose(),
      () => state.#changes.complete(),
    ]);
  }

  // The position of `value` when it can be selected, or -1.
  #selectable(value: T): number {
    if (this.#disposed) return -1;
    const index = indexOf(this.#values, value);
    if (index < 0 || this.#enabled === undefined) return index;
    return this.#enabled(this.#values[index] as T) ? index : -1;
  }

  // A command read after disposal is built without the completed trigger and
  // disposed at once, so it is inert like the others (ADR-0068).
  #buildCommand(): RelayCommandOf<T> {
    let builder = RelayCommandOf.builder<T>()
      .predicate((value) => this.canSelect(value))
      .task((value) => this.select(value));
    if (!this.#disposed) builder = builder.triggers(this.#changes);
    const command = markLibraryCommand(builder.build());
    if (this.#disposed) command.dispose();
    return command;
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof ChoiceState = ChoiceState;

/** The position of `value` in `values`, or -1. Unlike `indexOf`, it finds a `NaN`. */
function indexOf<T>(values: readonly T[], value: T): number {
  return values.findIndex((item) => Object.is(item, value));
}
