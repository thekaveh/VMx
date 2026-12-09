/**
 * PagedComposition<TVM> — paged-view decorator for any source array or factory.
 *
 * Decorates any source (array, ObservableList, or lazy factory) with
 * paged-view semantics.  Implements IPageable (CAP-022, ADR-0023).
 *
 * The source is never mutated; this class computes a read-only slice on
 * demand.  If the source is an ObservableList or composite-style collection,
 * mutations are observed automatically so pageCount and items stay in sync.
 *
 * Arrays, other repeatable iterables, and factories stay live: every read
 * enumerates them again.  A source that is itself a one-shot iterator (a
 * generator object, for example) is materialized once at construction, as in
 * Python; pass a factory returning a fresh generator to keep it live.  Every
 * source must be finite, because pageCount needs its total length.
 *
 * pageSize = 0 disables paging: all source items appear on a single page
 * (pageCount = 1, isPagingEnabled = false).
 *
 * Empty source with pageSize > 0: pageCount = 0, currentPageIndex = 0,
 * items = [].  (Spec §5.4.)
 *
 * See spec/21-collections.md §5 and ADR-0023.
 */

import { Observable, Subject, Subscription, filter } from "rxjs";
import type { IPageable } from "../capabilities/pageable.js";
import { declareCapabilities } from "../capabilities/registry.js";
import { RelayCommand } from "../commands/relayCommand.js";
import { disposeBestEffort } from "../components/disposal.js";

// Source type: an array, an iterable, or a zero-arg factory.
export type PagedCompositionSource<T> =
  | readonly T[]
  | T[]
  | Iterable<T>
  | (() => Iterable<T>);

/**
 * True for a direct iterator such as a generator object: it has `next()` and
 * its `[Symbol.iterator]()` returns itself, so it can be enumerated only once.
 * `[Symbol.iterator]` is called only on objects that already expose `next()`.
 */
function isOneShotIterator<T>(source: Iterable<T>): boolean {
  const candidate = source as Partial<Iterator<T>> & Iterable<T>;
  if (typeof candidate.next !== "function") return false;
  const iterator: unknown = candidate[Symbol.iterator]();
  return iterator === source;
}

function requireFiniteInteger(value: number, name: string): number {
  if (!Number.isFinite(value) || !Number.isInteger(value)) {
    throw new RangeError(`${name} must be a finite integer`);
  }
  return value;
}

export class PagedComposition<TVM> implements IPageable {
  readonly #rawSource: PagedCompositionSource<TVM>;
  readonly #factory: () => Iterable<TVM>;
  #pageSize: number;
  #currentPageIndex = 0;
  #disposed = false;

  readonly #propertyChanged = new Subject<string>();
  readonly #subscriptions: Subscription[] = [];
  // Built on first read (ADR-0159), so a pager whose commands are never read
  // holds no trigger subscriptions and disposal creates none.
  #moveToFirstPageCommand: RelayCommand | null = null;
  #moveToPreviousPageCommand: RelayCommand | null = null;
  #moveToNextPageCommand: RelayCommand | null = null;
  #moveToLastPageCommand: RelayCommand | null = null;

  /**
   * @param source  Source array, iterable, or zero-arg factory.
   * @param pageSize  Initial page size (default 0 = paging disabled).
   *                  Finite integers are required; negative integers clamp to 0.
   */
  constructor(
    source: PagedCompositionSource<TVM>,
    pageSize = 0,
  ) {
    // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition
    if (source == null) throw new TypeError("source must not be null/undefined");
    this.#rawSource = source;
    this.#pageSize = Math.max(0, requireFiniteInteger(pageSize, "pageSize"));
    declareCapabilities(this, "IPageable");

    // Normalise source into a zero-arg factory for uniform access. A one-shot
    // iterator is materialized first, so a throwing enumeration fails the
    // constructor before any state or subscription exists. The snapshot holds
    // references only; items are never constructed or disposed here.
    if (typeof source === "function") {
      this.#factory = source as () => Iterable<TVM>;
    } else if (isOneShotIterator(source)) {
      const snapshot: readonly TVM[] = [...source];
      this.#factory = () => snapshot;
    } else {
      this.#factory = () => source as Iterable<TVM>;
    }

    // Subscribe to mutation events if the source supports them (duck-typing).
    // A source that exposes the any-change `collectionChanged` stream (one
    // emission per effective change, ObservableList per ADR-0304) is subscribed
    // once through that stream; only a source without it is subscribed to the
    // granular names (replace mutates page contents too).
    const src = source as unknown as Record<string, unknown>;
    if (src.collectionChanged instanceof Observable) {
      this.#subscriptions.push(
        (src.collectionChanged as Observable<unknown>).subscribe({
          next: () => this.#onSourceMutated(),
        }),
      );
    } else {
      for (const key of ["itemAdded", "itemRemoved", "itemReplaced", "reset"] as const) {
        if (src[key] instanceof Observable) {
          this.#subscriptions.push(
            (src[key] as Observable<unknown>).subscribe({
              next: () => this.#onSourceMutated(),
            }),
          );
        }
      }
    }
  }

  // ── IPageable ──────────────────────────────────────────────────────────────

  get pageSize(): number {
    return this.#pageSize;
  }

  set pageSize(value: number) {
    // After dispose(), paging calls change no state and emit nothing (ADR-0214).
    if (this.#disposed) return;
    const clamped = Math.max(0, requireFiniteInteger(value, "pageSize"));
    if (this.#pageSize === clamped) return;
    this.#pageSize = clamped;
    this.#currentPageIndex = this.#clampIndex(this.#currentPageIndex);
    this.#notify("pageSize");
    this.#notify("isPagingEnabled");
    this.#notify("pageCount");
    this.#notify("currentPageIndex");
    this.#notify("items");
  }

  get currentPageIndex(): number {
    return this.#currentPageIndex;
  }

  set currentPageIndex(value: number) {
    if (this.#disposed) return;
    const clamped = this.#clampIndex(requireFiniteInteger(value, "currentPageIndex"));
    if (this.#currentPageIndex === clamped) return;
    this.#currentPageIndex = clamped;
    this.#notify("currentPageIndex");
    this.#notify("items");
  }

  get pageCount(): number {
    if (this.#pageSize === 0) return 1;
    const n = this.#sourceLength();
    // Spec §5.4: empty source → pageCount = 0 (not max(1, …))
    if (n === 0) return 0;
    return Math.ceil(n / this.#pageSize);
  }

  get isPagingEnabled(): boolean {
    return this.#pageSize > 0;
  }

  moveToFirstPage(): void {
    if (this.#disposed) return;
    this.#moveTo(0);
  }

  moveToPreviousPage(): void {
    if (this.#disposed) return;
    // Clamp a stale index first (ADR-0251), so the target is on a page in range.
    const last = Math.max(0, this.pageCount - 1);
    const current = Math.min(Math.max(this.#currentPageIndex, 0), last);
    this.#moveTo(Math.max(0, current - 1));
  }

  moveToNextPage(): void {
    if (this.#disposed) return;
    // Clamp a stale index first (ADR-0251), so the target is on a page in range.
    const last = Math.max(0, this.pageCount - 1);
    const current = Math.min(Math.max(this.#currentPageIndex, 0), last);
    this.#moveTo(Math.min(current + 1, last));
  }

  moveToLastPage(): void {
    if (this.#disposed) return;
    this.#moveTo(Math.max(0, this.pageCount - 1));
  }

  // ── PagedComposition-specific surface ─────────────────────────────────────

  /**
   * Runs `moveToFirstPage()` when `currentPageIndex > 0`. Owned by this pager:
   * `dispose()` disposes it, and callers must not.
   */
  get moveToFirstPageCommand(): RelayCommand {
    this.#moveToFirstPageCommand ??= this.#buildCommand(
      () => this.currentPageIndex > 0,
      () => this.moveToFirstPage(),
    );
    return this.#moveToFirstPageCommand;
  }

  /**
   * Runs `moveToPreviousPage()` when `currentPageIndex > 0`. Owned by this
   * pager: `dispose()` disposes it, and callers must not.
   */
  get moveToPreviousPageCommand(): RelayCommand {
    this.#moveToPreviousPageCommand ??= this.#buildCommand(
      () => this.currentPageIndex > 0,
      () => this.moveToPreviousPage(),
    );
    return this.#moveToPreviousPageCommand;
  }

  /**
   * Runs `moveToNextPage()` when `currentPageIndex < pageCount - 1`. Owned by
   * this pager: `dispose()` disposes it, and callers must not.
   */
  get moveToNextPageCommand(): RelayCommand {
    this.#moveToNextPageCommand ??= this.#buildCommand(
      () => this.currentPageIndex < this.pageCount - 1,
      () => this.moveToNextPage(),
    );
    return this.#moveToNextPageCommand;
  }

  /**
   * Runs `moveToLastPage()` when `currentPageIndex < pageCount - 1`. Owned by
   * this pager: `dispose()` disposes it, and callers must not.
   */
  get moveToLastPageCommand(): RelayCommand {
    this.#moveToLastPageCommand ??= this.#buildCommand(
      () => this.currentPageIndex < this.pageCount - 1,
      () => this.moveToLastPage(),
    );
    return this.#moveToLastPageCommand;
  }

  /**
   * Re-reads the source and clamps the page, for a source the pager cannot
   * observe (a factory, for example). Publishes `pageCount`, then
   * `currentPageIndex` when the clamp changed it, then `items`. A disposed
   * pager changes nothing and publishes nothing.
   */
  refresh(): void {
    if (this.#disposed) return;
    this.#onSourceMutated();
  }

  /**
   * The raw source passed to the constructor (never mutated). For a one-shot
   * iterator this is the exhausted iterator; `items` reads its snapshot.
   */
  get source(): PagedCompositionSource<TVM> {
    return this.#rawSource;
  }

  /**
   * The items on the current page.
   *
   * Returns all source items when paging is disabled (pageSize = 0).
   * Returns an empty array when the source is empty.
   */
  get items(): TVM[] {
    const all = [...this.#factory()];
    if (this.#pageSize === 0) return all;
    if (all.length === 0) return [];
    const start = this.#currentPageIndex * this.#pageSize;
    return all.slice(start, start + this.#pageSize);
  }

  /** Number of items on the current page (not the total source count). */
  get count(): number {
    return this.items.length;
  }

  /**
   * Observable that emits property names whenever they change.
   * Useful for bindings that need to react to page navigation or source mutations.
   */
  get propertyChanged(): Observable<string> {
    return this.#propertyChanged.asObservable();
  }

  /**
   * Disposes the commands that were read, unsubscribes from source
   * observables, then completes `propertyChanged`. Every step runs; the first
   * failure is rethrown. Idempotent. After disposal, `pageSize` and
   * `currentPageIndex` writes, the four move calls and `refresh()` change no
   * state and emit nothing; reads keep the last page (ADR-0214).
   */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    const commands = [
      this.#moveToFirstPageCommand,
      this.#moveToPreviousPageCommand,
      this.#moveToNextPageCommand,
      this.#moveToLastPageCommand,
    ].filter((command) => command !== null);
    disposeBestEffort([
      ...commands.map((command) => () => command.dispose()),
      () => {
        for (const sub of this.#subscriptions) sub.unsubscribe();
        this.#subscriptions.length = 0;
      },
      () => this.#propertyChanged.complete(),
    ]);
  }

  // ── Internal helpers ───────────────────────────────────────────────────────

  #sourceLength(): number {
    const src = this.#factory();
    if (Array.isArray(src)) return src.length;
    let count = 0;
    for (const _ of src) count++;
    return count;
  }

  // A command read after disposal is built without the trigger and disposed at
  // once, so it is inert like the others (ADR-0068, ADR-0214).
  #buildCommand(predicate: () => boolean, task: () => void): RelayCommand {
    let builder = RelayCommand.builder().predicate(predicate).task(task);
    if (!this.#disposed) {
      builder = builder.triggers(
        this.#propertyChanged.pipe(
          filter((name) => name === "currentPageIndex" || name === "pageCount"),
        ),
      );
    }
    const command = builder.build();
    if (this.#disposed) command.dispose();
    return command;
  }

  // Stores a page move and publishes it only when it changes the stored index (ADR-0251).
  #moveTo(target: number): void {
    if (this.#currentPageIndex === target) return;
    this.#currentPageIndex = target;
    this.#notify("currentPageIndex");
    this.#notify("items");
  }

  #clampIndex(index: number): number {
    // When pageCount == 0 (empty source + paging enabled), index stays at 0
    const max = Math.max(0, this.pageCount - 1);
    // `<=` also turns -0 into +0 (#769).
    if (index <= 0) return 0;
    if (index > max) return max;
    return index;
  }

  #onSourceMutated(): void {
    const clamped = this.#clampIndex(this.#currentPageIndex);
    const indexChanged = clamped !== this.#currentPageIndex;
    if (indexChanged) this.#currentPageIndex = clamped;
    this.#notify("pageCount");
    if (indexChanged) this.#notify("currentPageIndex");
    this.#notify("items");
  }

  #notify(name: string): void {
    this.#propertyChanged.next(name);
  }
}
