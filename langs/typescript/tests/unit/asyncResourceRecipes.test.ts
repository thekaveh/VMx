/**
 * Executable form of the AsyncResourceVM recipes in
 * docs/content/primitives/state-reactive-helpers.md and the token-paging failure
 * and status recipes in docs/content/primitives/builders-collections-tree-utilities.md.
 * The docs-snippet regions are shown there verbatim, dedented, and
 * `make docs-check` keeps them equal. No conformance ID (recipes; #657).
 * The async-command region backs docs/content/primitives/patterns-and-anti-patterns.md.
 */
import { asyncScheduler, type SchedulerLike } from "rxjs";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceRetention,
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVMBase,
  DelayedTask,
  MessageHub,
  RxDispatcher,
  TokenPagedComposition,
  ViewModelType,
  wrapWith,
  type DecoratorCommand,
  type IDispatcher,
  type IMessageHub,
  type TokenPage,
} from "../../src/index.js";

interface Metric {
  value: number;
}

interface MetricsApi {
  fetch(signal: AbortSignal): Promise<Metric[]>;
}

// docs-snippet:start polling-panel
class MetricsPanelVM extends ComponentVMBase {
  readonly resource: AsyncResourceVM<Metric[]>;
  readonly retryCommand: DecoratorCommand;
  readonly #poll: DelayedTask;

  constructor(
    api: MetricsApi,
    hub: IMessageHub,
    dispatcher: IDispatcher,
    scheduler: SchedulerLike,
  ) {
    super({ name: "metrics-panel", hub, dispatcher });
    this.resource = this.own(
      new AsyncResourceVM({
        name: "metrics",
        hub,
        dispatcher,
        loader: (signal) => api.fetch(signal),
        // A reload keeps the last value visible instead of blanking the view.
        retention: AsyncResourceRetention.RetainPrevious,
      }),
    );
    // Retry is a reload, offered only after a failure.
    this.retryCommand = this.own(
      wrapWith(
        this.resource.reloadCommand,
        () => this.resource.state.status === AsyncResourceStatus.Error,
      ),
    );
    // The poll runs on the injected scheduler, never through the dispatcher.
    this.#poll = this.own(new DelayedTask(scheduler));
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  // Poll while constructed: load at once, then reload every 30 s.
  protected override _onConstruct(): void {
    super._onConstruct();
    this.#poll.schedule(0, this.#tick);
  }

  // Each tick schedules the next one.
  readonly #tick = (): void => {
    const { status } = this.resource.state;
    if (status === AsyncResourceStatus.Idle) void this.resource.load();
    // Skip a tick while a load runs; a reload would supersede it.
    else if (status !== AsyncResourceStatus.Loading) void this.resource.reload();
    this.#poll.schedule(30_000, this.#tick);
  };

  protected override _onDestruct(): void {
    this.#poll.cancel();
    this.resource.cancel();
    super._onDestruct();
  }
}
// docs-snippet:end polling-panel

/** A fake API whose fetches the test settles one by one. */
function controlledApi() {
  const pending: {
    signal: AbortSignal;
    resolve: (value: Metric[]) => void;
    reject: (error: unknown) => void;
  }[] = [];
  const api: MetricsApi = {
    fetch: (signal) =>
      new Promise<Metric[]>((resolve, reject) => {
        pending.push({ signal, resolve, reject });
      }),
  };
  return { api, pending };
}

const hub = () => new MessageHub();

describe("AsyncResourceVM recipes", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  const dispatcher = () => new RxDispatcher(asyncScheduler, asyncScheduler);

  it("offers retry only in Error, and retry reloads to Ready", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);
    let retryChanges = 0;
    panel.retryCommand.canExecuteChanged.subscribe(() => (retryChanges += 1));

    expect(panel.retryCommand.canExecute()).toBe(false); // Idle
    void panel.resource.load();
    expect(panel.retryCommand.canExecute()).toBe(false); // Loading
    pending[0]!.reject(new Error("offline"));
    await vi.advanceTimersByTimeAsync(0);

    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Error);
    expect(panel.retryCommand.canExecute()).toBe(true);
    expect(panel.resource.loadCommand.canExecute()).toBe(false);
    expect(retryChanges).toBeGreaterThanOrEqual(2);

    panel.retryCommand.execute();
    expect(panel.retryCommand.canExecute()).toBe(false); // Loading again
    pending[1]!.resolve([{ value: 1 }]);
    await vi.advanceTimersByTimeAsync(0);

    expect(panel.resource.state).toEqual({
      status: AsyncResourceStatus.Ready,
      value: [{ value: 1 }],
    });
    expect(panel.retryCommand.canExecute()).toBe(false);
    panel.dispose();
  });

  it("lets the latest start win without rejection handling", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);
    const errors: unknown[] = [];
    panel.resource.reloadCommand.errors.subscribe((error) => errors.push(error));
    void panel.resource.load();
    pending[0]!.resolve([{ value: 1 }]);
    await vi.advanceTimersByTimeAsync(0);

    const first = panel.resource.reload();
    const second = panel.resource.reload();
    pending[2]!.reject(new Error("offline"));
    pending[1]!.resolve([{ value: 2 }]); // stale: ignored

    const settled = await Promise.allSettled([first, second]);
    expect(settled.map((result) => result.status)).toEqual(["fulfilled", "fulfilled"]);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Error);
    expect(panel.resource.state).toMatchObject({ value: [{ value: 1 }] });

    panel.resource.reloadCommand.execute();
    pending[3]!.reject(new Error("still offline"));
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Error);
    expect(errors).toEqual([]);
    panel.dispose();
  });

  it("lets a reload supersede a load that loadCommand started", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);

    panel.resource.loadCommand.execute();
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.reloadCommand.canExecute()).toBe(true);
    panel.resource.reloadCommand.execute();
    await vi.advanceTimersByTimeAsync(0);
    expect(pending).toHaveLength(2);

    pending[0]!.resolve([{ value: 1 }]); // superseded: ignored
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Loading);
    pending[1]!.resolve([{ value: 2 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state).toEqual({
      status: AsyncResourceStatus.Ready,
      value: [{ value: 2 }],
    });
    panel.dispose();
  });

  it("reloads from Error on the next tick", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);

    panel.construct();
    await vi.advanceTimersByTimeAsync(0);
    pending[0]!.reject(new Error("offline"));
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Error);

    await vi.advanceTimersByTimeAsync(30_000);
    expect(pending).toHaveLength(2);
    panel.dispose();
  });

  it("polls while constructed and skips ticks during a load", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);

    panel.construct();
    await vi.advanceTimersByTimeAsync(0);
    expect(pending).toHaveLength(1); // the first tick loads
    pending[0]!.resolve([{ value: 1 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Ready);

    await vi.advanceTimersByTimeAsync(30_000);
    expect(pending).toHaveLength(2); // the next tick reloads
    // RetainPrevious: the view keeps the last value while the reload runs.
    expect(panel.resource.state).toEqual({
      status: AsyncResourceStatus.Loading,
      value: [{ value: 1 }],
    });

    // A load longer than the interval: later ticks start nothing.
    await vi.advanceTimersByTimeAsync(90_000);
    expect(pending).toHaveLength(2);
    expect(pending[1]!.signal.aborted).toBe(false);
    pending[1]!.resolve([{ value: 2 }]);
    await vi.advanceTimersByTimeAsync(0);
    expect(panel.resource.state).toEqual({
      status: AsyncResourceStatus.Ready,
      value: [{ value: 2 }],
    });
    panel.dispose();
  });

  it("stops polling and cancels the running load at destruct", async () => {
    const { api, pending } = controlledApi();
    const panel = new MetricsPanelVM(api, hub(), dispatcher(), asyncScheduler);

    panel.construct();
    await vi.advanceTimersByTimeAsync(0);
    panel.destruct();

    expect(pending[0]!.signal.aborted).toBe(true);
    expect(panel.resource.state.status).toBe(AsyncResourceStatus.Idle);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(pending).toHaveLength(1);

    panel.construct(); // constructing again resumes polling
    await vi.advanceTimersByTimeAsync(0);
    expect(pending).toHaveLength(2);
    panel.dispose();
    expect(pending[1]!.signal.aborted).toBe(true);
  });

  it("cancels only the operations started with an aborted signal", async () => {
    const { api, pending } = controlledApi();
    const resource = new AsyncResourceVM({
      name: "metrics",
      hub: hub(),
      dispatcher: dispatcher(),
      loader: (signal) => api.fetch(signal),
    });
    const construct = new AbortController();

    void resource.load(construct.signal);
    construct.abort();
    await vi.advanceTimersByTimeAsync(0);
    expect(pending[0]!.signal.aborted).toBe(true);
    expect(resource.state.status).toBe(AsyncResourceStatus.Idle);

    void resource.load(); // started without the signal
    construct.abort();
    expect(pending[1]!.signal.aborted).toBe(false);
    resource.cancel(); // cancels whichever operation is current
    expect(pending[1]!.signal.aborted).toBe(true);
    resource.dispose();
  });
});

interface Note {
  id: number;
}

describe("TokenPagedComposition failure recipe", () => {
  it("surfaces a failed fetch only on the command's errors stream", async () => {
    const pages: TokenPage<Note, string>[] = [{ items: [{ id: 1 }], nextToken: "2" }];
    const api = {
      page: (token: string | null): Promise<TokenPage<Note, string>> =>
        token === null || pages.length > 0
          ? Promise.resolve(pages.shift() ?? { items: [], nextToken: null })
          : Promise.reject(new Error(`page ${token} failed`)),
    };
    const shown: unknown[] = [];
    const notify = (error: unknown): void => {
      shown.push(error);
    };

    // docs-snippet:start token-paged-failures
    const pager = new TokenPagedComposition<Note, string>((token) => api.page(token));
    // execute() has no caller to reject, so a failed fetch arrives here.
    pager.loadMoreCommand.errors.subscribe(notify);
    pager.refreshCommand.errors.subscribe(notify);
    // docs-snippet:end token-paged-failures

    await pager.loadMoreCommand.executeAsync();
    expect(pager.items).toEqual([{ id: 1 }]);
    let published = 0;
    pager.collectionChanged.subscribe(() => (published += 1));
    pager.propertyChanged.subscribe(() => (published += 1));

    pager.loadMoreCommand.execute();
    await vi.waitFor(() => expect(shown).toHaveLength(1));

    expect((shown[0] as Error).message).toBe("page 2 failed");
    expect(pager.items).toEqual([{ id: 1 }]);
    expect(pager.currentToken).toBe("2");
    expect(pager.hasMore).toBe(true);
    expect(published).toBe(0);

    // Awaiting executeAsync() rejects instead of reaching the errors stream.
    await expect(pager.loadMoreCommand.executeAsync()).rejects.toThrow("page 2 failed");
    expect(shown).toHaveLength(1);
    pager.dispose();
  });

  it("surfaces a failed refresh the same way", async () => {
    const pager = new TokenPagedComposition<Note, string>(() =>
      Promise.reject(new Error("refresh failed")),
    );
    const shown: unknown[] = [];
    pager.refreshCommand.errors.subscribe((error) => shown.push(error));

    pager.refreshCommand.execute();
    await vi.waitFor(() => expect(shown).toHaveLength(1));

    expect(pager.items).toEqual([]);
    expect(pager.hasMore).toBe(true);
    pager.dispose();
  });

  it("lets a failed operation supersede an older one in progress", async () => {
    let resolveFirst!: (page: TokenPage<Note, string>) => void;
    const fetches = [
      new Promise<TokenPage<Note, string>>((resolve) => (resolveFirst = resolve)),
      Promise.reject(new Error("refresh failed")),
    ];
    const pager = new TokenPagedComposition<Note, string>(() => fetches.shift()!);

    const load = pager.loadMoreCommand.executeAsync();
    await expect(pager.refreshCommand.executeAsync()).rejects.toThrow("refresh failed");
    resolveFirst({ items: [{ id: 1 }], nextToken: null });
    await load;

    expect(pager.items).toEqual([]); // the older load's page is dropped
    pager.dispose();
  });
});

/** A pager whose fetches the test settles one by one, and the status recipe on it. */
function pagerWithStatus() {
  const fetches: {
    resolve: (page: TokenPage<Note, string>) => void;
    reject: (error: unknown) => void;
  }[] = [];
  const pager = new TokenPagedComposition<Note, string>(
    () =>
      new Promise<TokenPage<Note, string>>((resolve, reject) => {
        fetches.push({ resolve, reject });
      }),
  );
  const seen: { loading: boolean; lastError: unknown }[] = [];
  const changed = (): void => {
    seen.push({ loading, lastError });
  };

  // docs-snippet:start token-paged-status
  let loading = false;
  let lastError: unknown = null;
  const running = new Set<AsyncRelayCommand>();
  let latest: AsyncRelayCommand | null = null; // the command that started last

  for (const command of [pager.refreshCommand, pager.loadMoreCommand]) {
    const update = (executing: boolean): void => {
      if (executing && !running.has(command)) {
        running.add(command);
        latest = command; // this start supersedes a run of the other command
        lastError = null; // a new operation clears the old error
      } else if (!executing) {
        running.delete(command);
      }
      loading = running.size > 0;
      changed();
    };
    command.canExecuteChanged.subscribe(() => update(command.isExecuting));
    command.errors.subscribe({
      next: (error) => {
        // Skip the error of an older run: a later one has started since.
        if (command !== latest || command.isExecuting) return;
        lastError = error;
        changed();
      },
      // A disposal does not report the end of a run, so end it here.
      complete: () => update(false),
    });
  }

  /** Call this before `pager.restore()` or `pager.reset()`: they are not commands. */
  const clearStatus = (): void => {
    latest = null; // the run that the call supersedes can still fail
    lastError = null;
    changed();
  };
  // docs-snippet:end token-paged-status

  /** Lets the settled fetches reach the commands and their streams. */
  const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 0));
  return { pager, fetches, settle, seen, clearStatus, status: () => ({ loading, lastError }) };
}

const notePage = (id: number): TokenPage<Note, string> => ({
  items: [{ id }],
  nextToken: String(id + 1),
});

describe("TokenPagedComposition status recipe (ADR-0455)", () => {
  const idle = { loading: false, lastError: null };
  const busy = { loading: true, lastError: null };

  it("shows a load in flight, its failure, and clears both on the next load", async () => {
    const { pager, fetches, settle, seen, status } = pagerWithStatus();
    expect(status()).toEqual(idle);

    pager.loadMoreCommand.execute();
    expect(status()).toEqual(busy);
    const offline = new Error("offline");
    fetches[0]!.reject(offline);
    await vi.waitFor(() => expect(status()).toEqual({ loading: false, lastError: offline }));
    expect(seen.at(-1), "the view was told").toEqual(status());

    pager.loadMoreCommand.execute();
    expect(status(), "a new operation clears the old error").toEqual(busy);
    fetches[1]!.resolve(notePage(1));
    await settle();
    expect(status()).toEqual(idle);
    expect(seen.at(-1)).toEqual(idle);
    expect(pager.items).toEqual([{ id: 1 }]);
    pager.dispose();
  });

  it("clears a failed load with a refresh, and shows a failed refresh", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    fetches[0]!.reject("load failed");
    await settle();
    expect(status()).toEqual({ loading: false, lastError: "load failed" });

    pager.refreshCommand.execute();
    expect(status()).toEqual(busy);
    fetches[1]!.reject("refresh failed");
    await settle();
    expect(status()).toEqual({ loading: false, lastError: "refresh failed" });
    pager.dispose();
  });

  it("stays loading until both overlapping operations end", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    pager.refreshCommand.execute();
    fetches[1]!.resolve(notePage(1));
    await settle();
    expect(pager.items).toEqual([{ id: 1 }]);
    expect(status()).toEqual(busy);
    fetches[0]!.resolve(notePage(7)); // superseded: dropped
    await settle();
    expect(pager.items).toEqual([{ id: 1 }]);
    expect(status()).toEqual(idle);
    pager.dispose();
  });

  it("clears the error when a retry starts during the other operation", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    pager.refreshCommand.execute();
    fetches[1]!.reject("refresh failed");
    await settle();
    expect(status()).toEqual({ loading: true, lastError: "refresh failed" });
    pager.refreshCommand.execute();
    expect(status()).toEqual(busy);
    pager.dispose();
  });

  it("ignores the failure of a superseded operation", async () => {
    for (const older of ["loadMoreCommand", "refreshCommand"] as const) {
      const later = older === "loadMoreCommand" ? "refreshCommand" : "loadMoreCommand";
      const { pager, fetches, settle, status } = pagerWithStatus();
      const errors: unknown[] = [];
      pager[older].errors.subscribe((error) => errors.push(error));
      pager[older].execute();
      pager[later].execute();
      // The commit re-signals both commands, also the one that still runs.
      fetches[1]!.resolve(notePage(1));
      await settle();
      expect(status()).toEqual(busy);
      fetches[0]!.reject("superseded fetch failed");
      await settle();
      expect(errors, "the command still reports it").toEqual(["superseded fetch failed"]);
      expect(status()).toEqual(idle);
      pager.dispose();
    }
  });

  it("keeps the error of the later operation when both fail", async () => {
    for (const order of [
      [0, 1],
      [1, 0],
    ]) {
      const { pager, fetches, settle, status } = pagerWithStatus();
      pager.loadMoreCommand.execute();
      pager.refreshCommand.execute();
      for (const index of order) {
        fetches[index]!.reject(index === 0 ? "load failed" : "refresh failed");
        await settle();
      }
      expect(status()).toEqual({ loading: false, lastError: "refresh failed" });
      pager.dispose();
    }
  });

  it("ignores the older error when a rerun starts as the command goes idle", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    let pending = true; // the pending-search pattern of the flagship GlobalSearchVM
    pager.refreshCommand.canExecuteChanged.subscribe(() => {
      if (!pending || pager.refreshCommand.isExecuting) return;
      pending = false;
      pager.refreshCommand.execute();
    });
    pager.refreshCommand.execute();
    fetches[0]!.reject("old term failed");
    await settle();
    expect(fetches).toHaveLength(2);
    expect(status()).toEqual(busy);
    fetches[1]!.resolve(notePage(1));
    await settle();
    expect(status()).toEqual(idle);
    pager.dispose();
  });

  it("clears the error for a retry that an errors subscriber starts", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    pager.refreshCommand.errors.subscribe(() => pager.refreshCommand.execute());
    pager.refreshCommand.execute();
    fetches[0]!.reject("offline");
    await settle();
    expect(fetches).toHaveLength(2);
    expect(status()).toEqual(busy);
    pager.dispose();
  });

  it("shows no error for a cancelled fetch", async () => {
    const { pager, fetches, settle, status } = pagerWithStatus();
    pager.refreshCommand.execute();
    pager.refreshCommand.cancel();
    expect(status(), "the fetch still runs").toEqual(busy);
    fetches[0]!.reject(new DOMException("aborted", "AbortError"));
    await settle();
    expect(status()).toEqual(idle);
    pager.dispose();
  });

  it("leaves the failure of an awaited executeAsync() to its caller", async () => {
    const { pager, fetches, status } = pagerWithStatus();
    const load = pager.loadMoreCommand.executeAsync();
    expect(status()).toEqual(busy);
    fetches[0]!.reject(new Error("offline"));
    await expect(load).rejects.toThrow("offline");
    expect(status()).toEqual(idle);
    pager.dispose();
  });

  it("drops an old error before a restore, and shows the next failure", async () => {
    const { pager, fetches, settle, seen, clearStatus, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    fetches[0]!.reject("load failed");
    await settle();
    clearStatus();
    expect(seen.at(-1), "the view was told").toEqual(idle);
    pager.restore([{ id: 1 }], "2");
    expect(status()).toEqual(idle);

    pager.loadMoreCommand.execute();
    fetches[1]!.reject("next page failed");
    await settle();
    expect(status()).toEqual({ loading: false, lastError: "next page failed" });
    pager.dispose();
  });

  it("ignores the failure of a run that a reset superseded", async () => {
    const { pager, fetches, settle, clearStatus, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    clearStatus();
    pager.reset();
    expect(status(), "the superseded fetch still runs").toEqual(busy);
    fetches[0]!.reject("superseded fetch failed");
    await settle();
    expect(status()).toEqual(idle);
    pager.dispose();
  });

  it("ends loading when the pager is disposed, and ignores a late error", async () => {
    const { pager, fetches, settle, seen, status } = pagerWithStatus();
    pager.loadMoreCommand.execute();
    pager.refreshCommand.execute();
    pager.dispose();
    expect(status()).toEqual(idle);
    expect(seen.at(-1)).toEqual(idle);
    const told = seen.length;
    fetches[0]!.reject("late");
    fetches[1]!.reject("late");
    await settle();
    expect(status()).toEqual(idle);
    expect(seen).toHaveLength(told);
  });
});

describe("async command recipe", () => {
  it("keeps IsExecuting true until the awaited work completes", async () => {
    let finish: () => void = () => undefined;
    const api = {
      exportNotes: () =>
        new Promise<void>((resolve) => {
          finish = resolve;
        }),
    };

    // docs-snippet:start async-command
    const exportCommand = AsyncRelayCommand.builder()
      .task(async () => {
        await api.exportNotes();
      })
      .build();
    // docs-snippet:end async-command

    const running = exportCommand.executeAsync();
    expect(exportCommand.isExecuting).toBe(true);
    finish();
    await running;
    expect(exportCommand.isExecuting).toBe(false);
    exportCommand.dispose();
  });
});
