/**
 * TokenPagedComposition<TVM, TToken> — accumulated, forward-only token pagination.
 */
import { Subject } from "rxjs";
import type { Observable } from "rxjs";
import { AsyncRelayCommand } from "../commands/asyncRelayCommand.js";
import { ComponentVMBase } from "../components/componentVMBase.js";
import {
  compensateAutoConstruct,
  ContainerRollbackError,
} from "../components/parentTransfer.js";
import { ConstructionStatus } from "../lifecycle/status.js";
import {
  makeCollectionChangedEvent,
  type CollectionChangedEvent,
} from "./collectionChangedEvent.js";

export interface TokenPage<TVM, TToken> {
  readonly items: readonly TVM[];
  readonly nextToken: TToken | null;
}

export interface TokenPagedCompositionOptions<TVM> {
  readonly autoConstructOnAdd?: boolean;
  readonly pagesEqual?: (left: readonly TVM[], right: readonly TVM[]) => boolean;
  /**
   * Releases each item the pager lets go of, once. The callback must not be given an item the
   * pager still holds (spec 21 §6.2, ADR-0301).
   */
  readonly cleanupItem?: (item: TVM) => void;
}

/**
 * The caller owns the items: the composition never disposes an item (spec 21 §6.2, ADR-0273).
 * A caller that passes `cleanupItem` receives each item the pager releases (ADR-0301).
 */
export class TokenPagedComposition<TVM, TToken> {
  readonly #fetchNext: (token: TToken | null) => Promise<TokenPage<TVM, TToken>>;
  readonly #autoConstructOnAdd: boolean;
  readonly #pagesEqual: (left: readonly TVM[], right: readonly TVM[]) => boolean;
  readonly #cleanupItem: ((item: TVM) => void) | null;
  readonly #collectionChanged = new Subject<CollectionChangedEvent>();
  readonly #propertyChanged = new Subject<string>();
  readonly #commandChanged = new Subject<void>();
  readonly #loadMoreCommand: AsyncRelayCommand;
  readonly #refreshCommand: AsyncRelayCommand;
  #items: TVM[] = [];
  #currentToken: TToken | null = null;
  #loadedOnce = false;
  #operationGeneration = 0;
  #disposed = false;

  constructor(
    fetchNext: (token: TToken | null) => Promise<TokenPage<TVM, TToken>>,
    options: TokenPagedCompositionOptions<TVM> = {},
  ) {
    this.#fetchNext = fetchNext;
    this.#autoConstructOnAdd = options.autoConstructOnAdd ?? false;
    this.#pagesEqual = options.pagesEqual ?? shallowEqual;
    this.#cleanupItem = options.cleanupItem ?? null;
    this.#loadMoreCommand = AsyncRelayCommand.builder()
      .predicate(() => this.hasMore && !this.#disposed)
      .triggers(this.#commandChanged)
      .task(async () => { await this.#loadMore(); })
      .build();
    this.#refreshCommand = AsyncRelayCommand.builder()
      .predicate(() => !this.#disposed)
      .triggers(this.#commandChanged)
      .task(async () => { await this.#refresh(); })
      .build();
  }

  get items(): TVM[] {
    return [...this.#items];
  }

  get currentToken(): TToken | null {
    return this.#currentToken;
  }

  get hasMore(): boolean {
    return !this.#loadedOnce || this.#currentToken !== null;
  }

  get loadMoreCommand(): AsyncRelayCommand {
    return this.#loadMoreCommand;
  }

  get refreshCommand(): AsyncRelayCommand {
    return this.#refreshCommand;
  }

  get collectionChanged(): Observable<CollectionChangedEvent> {
    return this.#collectionChanged.asObservable();
  }

  get propertyChanged(): Observable<string> {
    return this.#propertyChanged.asObservable();
  }

  async #loadMore(): Promise<void> {
    // A load that finds a terminal token at body start is not an operation
    // start: it fetches nothing and supersedes nothing (spec 21 §6.2, ADR-0169).
    // executeAsync runs this body in the admission turn, so today the check
    // matches the predicate; it keeps the rule explicit in every flavor.
    if (this.#disposed || !this.hasMore) return;
    const generation = ++this.#operationGeneration;
    const page = await this.#fetchNext(this.#currentToken);
    let committed = false;
    try {
      if (!this.#isOperationCurrent(generation)) return;
      this.#constructIfNeeded(page.items, generation);
      if (!this.#isOperationCurrent(generation)) return;
      this.#items.push(...page.items);
      this.#currentToken = page.nextToken;
      this.#loadedOnce = true;
      committed = true;
      // An empty page does not mutate the accumulator: no collection event, only
      // the property notifications (spec 21 §6.2, ADR-0287).
      if (page.items.length === 0) {
        this.#notifyProperties();
      } else {
        this.#notifyReset();
      }
    } finally {
      // A page that is not committed is released after its operation (ADR-0301).
      if (!committed) this.#releaseItems(page.items);
    }
  }

  async #refresh(): Promise<void> {
    if (this.#disposed) return;
    const generation = ++this.#operationGeneration;
    const page = await this.#fetchNext(null);
    let displaced: readonly TVM[] = [];
    let replaced = false;
    try {
      if (!this.#isOperationCurrent(generation)) return;
      const head = this.#items.slice(0, page.items.length);
      const headMatches = this.#pagesEqual(page.items, head) && head.length === page.items.length;
      // Items and currentToken must describe one loaded prefix (spec 21 §6.2,
      // ADR-0136). A matching page as long as the accumulator refreshes its
      // continuation; a shorter matching non-terminal page keeps the prior one,
      // because its token addresses items the accumulator already holds.
      const sameLength = page.items.length === this.#items.length;
      const retain = headMatches && (sameLength || (page.items.length > 0 && page.nextToken !== null));
      if (!retain) this.#constructIfNeeded(page.items, generation);
      if (!this.#isOperationCurrent(generation)) return;
      if (!retain) {
        displaced = this.#items;
        replaced = true;
        this.#items = [...page.items];
      }
      if (!retain || sameLength) this.#currentToken = page.nextToken;
      this.#loadedOnce = true;
      if (retain) this.#notifyProperties();
      else this.#notifyReset();
    } finally {
      // Released after the operation's notifications (ADR-0301): the displaced items
      // of a replacing refresh, otherwise the fetched page that was not committed.
      if (replaced) this.#releaseItems(displaced);
      else this.#releaseItems(page.items);
    }
  }

  #isOperationCurrent(generation: number): boolean {
    return !this.#disposed && generation === this.#operationGeneration;
  }

  #constructIfNeeded(items: readonly TVM[], generation: number): void {
    if (!this.#autoConstructOnAdd) return;
    const constructed: { item: ComponentVMBase; originalStatus: ConstructionStatus }[] = [];
    try {
      for (const item of items) {
        // A hook (pagesEqual or an item's construct) may dispose this
        // composition or start a newer operation; stale work stops before it
        // constructs anything else (spec/21 §6).
        if (!this.#isOperationCurrent(generation)) return;
        if (item instanceof ComponentVMBase && !item.isConstructed) {
          const originalStatus = item.status;
          item.construct();
          constructed.push({ item, originalStatus });
        }
      }
    } catch (originalError) {
      // Destruct what this operation constructed, last first, back to
      // Destructed (spec/21 §6.2, ADR-0261). The first compensation failure is
      // the rollback failure, which keeps the original failure (ADR-0123).
      let compensationError: unknown;
      for (const { item, originalStatus } of constructed.reverse()) {
        const failure = compensateAutoConstruct(item, originalStatus);
        if (compensationError === undefined) compensationError = failure;
      }
      if (compensationError !== undefined) {
        throw new ContainerRollbackError(originalError, compensationError);
      }
      throw originalError;
    }
  }

  #notifyReset(): void {
    if (this.#disposed) return;
    this.#collectionChanged.next(makeCollectionChangedEvent("reset"));
    this.#notifyProperties();
  }

  #notifyProperties(): void {
    for (const name of ["items", "currentToken", "hasMore"]) {
      if (this.#disposed) return;
      this.#propertyChanged.next(name);
    }
    if (this.#disposed) return;
    this.#commandChanged.next();
  }

  /**
   * Releases each unit the operation let go of, in order, exactly once (spec 21 §6.2,
   * ADR-0301). Each returned item is its own unit, even when it is reference-identical to
   * another. A caller that passes `cleanupItem` must not return an item the pager still
   * holds. A failing callback skips no later unit.
   */
  #releaseItems(units: readonly TVM[]): void {
    const cleanup = this.#cleanupItem;
    if (cleanup === null) return;
    for (const item of units) {
      try {
        cleanup(item);
      } catch {
        // Best-effort cleanup, as in spec 23 §9.
      }
    }
  }

  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#loadMoreCommand.dispose();
    this.#refreshCommand.dispose();
    this.#collectionChanged.complete();
    this.#propertyChanged.complete();
    this.#commandChanged.complete();
    // The held items are released once, after the dispose steps (ADR-0301).
    this.#releaseItems(this.#items);
  }
}

function shallowEqual<T>(left: readonly T[], right: readonly T[]): boolean {
  return left.length === right.length && left.every((item, index) => Object.is(item, right[index]));
}
