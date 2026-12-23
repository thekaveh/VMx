import {
  asyncScheduler,
  BehaviorSubject,
  catchError,
  debounceTime,
  EMPTY,
  map,
  merge,
  type Observable,
  type SchedulerLike,
  Subject,
  skip,
  Subscription,
} from "rxjs";
import { nativeTracking, operate } from "../reactive/nativeSwitch.js";
import { declareCapabilities } from "./registry.js";
import type { ISearchable } from "./search.js";

const SEARCH_TERM: readonly string[] = ["searchTerm"];

export interface SearchableStateOptions<T> {
  items: () => Iterable<T>;
  predicate: (item: T, term: string) => boolean;
  debounceMs?: number; // default: 1000; pass 0 to disable
  scheduler?: SchedulerLike;
  /** Optional invalidation signal; payloads are ignored. */
  sourceChanges?: Observable<unknown>;
}

/**
 * SearchableState — debounced filter helper implementing ISearchable.
 *
 * See spec/06-composite-vm.md §Search / filter and ADR-0014.
 */
export class SearchableState<T> implements ISearchable {
  readonly #items: () => Iterable<T>;
  readonly #predicate: (item: T, term: string) => boolean;
  readonly #termSubject = new BehaviorSubject<string>("");
  readonly #filteredSubject: BehaviorSubject<readonly T[]>;
  readonly #forceSearchSubject = new Subject<void>();
  readonly #subscription: Subscription;
  #disposed = false;

  constructor(opts: SearchableStateOptions<T>) {
    this.#items = opts.items;
    this.#predicate = opts.predicate;
    declareCapabilities(this, "ISearchable");
    const debounceMs = opts.debounceMs ?? 1000;
    const scheduler = opts.scheduler ?? asyncScheduler;
    this.#filteredSubject = new BehaviorSubject<readonly T[]>(
      this.#applyFilter(""),
    );

    // Skip the seeded "" so construction starts no term debounce (ADR-0198).
    // The initial filtered value above already covers the seed.
    const termChanges = this.#termSubject.pipe(skip(1));
    const debouncedTerm: Observable<string> =
      debounceMs > 0
        ? termChanges.pipe(debounceTime(debounceMs, scheduler))
        : termChanges;

    const forceFilter = this.#forceSearchSubject.pipe(
      map(() => this.#termSubject.value),
    );
    const sourceFilter: Observable<string> =
      opts.sourceChanges?.pipe(
        map(() => this.#termSubject.value),
        catchError(() => EMPTY),
      ) ?? EMPTY;

    this.#subscription = merge(
      debouncedTerm,
      forceFilter,
      sourceFilter,
    ).subscribe((term) => operate(null, this, Self.#recompute, term));

    // Close the initial snapshot/attach gap. Callers cannot observe the
    // constructor-only first value; later source pulses flow through the
    // subscription above. A failure here releases the subscription before it
    // reaches the caller, because the caller never receives the helper to
    // dispose (ADR-0232).
    if (opts.sourceChanges !== undefined) {
      try {
        this.#filteredSubject.next(this.#applyFilter(this.#termSubject.value));
      } catch (error) {
        try {
          this.dispose();
        } catch {
          // Keep the original failure (ADR-0224 rule 3).
        }
        // Inside an evaluation frame dispose() is refused (R5.7), and the subscription must still end.
        this.#subscription.unsubscribe();
        throw error;
      }
    }
  }

  get searchTerm(): string {
    // A native node of registered reactive state (R15.1).
    nativeTracking?.track(this, "searchTerm");
    // Inert after dispose: return "" like C#/Python (rxjs BehaviorSubject keeps
    // its last value post-complete, so an explicit guard is required for parity).
    if (this.#disposed) return "";
    return this.#termSubject.value;
  }

  set searchTerm(value: string) {
    operate("searchTerm assignment", this, Self.#setSearchTerm, value);
  }

  static #setSearchTerm<V>(this: void, state: SearchableState<V>, value: string): void {
    // Inert after dispose (parity with C#/Python + this module's own dispose
    // discipline): a post-dispose set would otherwise mutate the BehaviorSubject's
    // retained value even though nothing recomputes.
    if (state.#disposed) return;
    // Spec wording is "emission on a new value" — guard against no-op
    // re-sets so debounce + recompute don't fire when nothing changed.
    if (value === state.#termSubject.value) return;
    // R15.2: committed here, as the subject stores the term before it delivers it.
    nativeTracking?.commit(state, SEARCH_TERM);
    state.#termSubject.next(value);
  }

  /**
   * The current filtered view, recomputed on each debounced term change,
   * explicit {@link search} call, and optional `sourceChanges` pulse. Source
   * completion or failure stops automatic refresh without terminating this
   * observable.
   */
  get filtered(): Observable<readonly T[]> {
    return this.#filteredSubject.asObservable();
  }

  canSearch(): boolean {
    for (const _ of this.#items()) return true;
    return false;
  }

  search(): void {
    operate("search()", this, Self.#search);
  }

  static #search<V>(this: void, state: SearchableState<V>): void {
    if (state.#disposed) return;
    state.#forceSearchSubject.next();
  }

  static #recompute<V>(this: void, state: SearchableState<V>, term: string): void {
    state.#filteredSubject.next(state.#applyFilter(term));
  }

  #applyFilter(term: string): T[] {
    const out: T[] = [];
    for (const item of this.#items()) {
      if (this.#predicate(item, term)) out.push(item);
    }
    return out;
  }

  /** Idempotent: subsequent calls are a no-op. */
  dispose(): void {
    operate("dispose()", this, Self.#dispose);
  }

  static #dispose<V>(this: void, state: SearchableState<V>): void {
    if (state.#disposed) return;
    state.#disposed = true;
    // The term reads empty from here.
    nativeTracking?.release(state, state.#termSubject.value === "" ? undefined : SEARCH_TERM);
    state.#subscription.unsubscribe();
    state.#termSubject.complete();
    state.#filteredSubject.complete();
    state.#forceSearchSubject.complete();
  }
}

/** The class for its own body, which must not name it (see `reactive/library.ts`). */
const Self: typeof SearchableState = SearchableState;
