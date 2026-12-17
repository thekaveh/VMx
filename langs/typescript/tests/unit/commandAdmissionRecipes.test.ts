/**
 * Recipes for overlapping async work without an admission-policy API
 * (ADR-0360). The docs-snippet regions are shown verbatim, dedented, in the
 * "Overlapping Runs" subsection of docs/content/primitives/command-families.md.
 */
import { describe, expect, it } from "vitest";
import {
  AsyncRelayCommand,
  AsyncResourceStatus,
  AsyncResourceVM,
  MessageHub,
  NullDispatcher,
  RelayCommand,
} from "../../src/index.js";

async function flush(): Promise<void> {
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
}

describe("overlapping async work without an admission policy (ADR-0360)", () => {
  it("restarts latest-result work through AsyncResourceVM", async () => {
    const finish: ((hits: string) => void)[] = [];
    const signals: AbortSignal[] = [];
    let query = "a";
    const api = {
      search: (term: string, signal: AbortSignal): Promise<string> => {
        signals.push(signal);
        return new Promise<string>((resolve) => {
          finish.push((hits) => resolve(`${term}:${hits}`));
        });
      },
    };
    const hub = new MessageHub();
    const dispatcher = NullDispatcher.INSTANCE;

    // docs-snippet:start restart-latest
    const results = new AsyncResourceVM<string>({
      name: "results",
      hub,
      dispatcher,
      // The loader reads its input when it starts.
      loader: (signal) => api.search(query, signal),
    });
    // Each run cancels the previous one; only the newest result is published.
    const searchNow = RelayCommand.builder()
      .task(() => {
        void results.refresh();
      })
      .build();
    // docs-snippet:end restart-latest

    searchNow.execute();
    query = "ab";
    searchNow.execute();
    query = "abc";
    searchNow.execute();
    expect(signals.map((s) => s.aborted)).toEqual([true, true, false]);

    finish[2]?.("3");
    await flush();
    finish[0]?.("1");
    finish[1]?.("2");
    await flush();
    expect(results.state).toEqual({ status: AsyncResourceStatus.Ready, value: "abc:3" });

    searchNow.dispose();
    results.dispose();
  });

  it("coalesces requests made during a run into one more run", async () => {
    const runs: string[] = [];
    let release: () => void = () => undefined;
    let draft = "v1";
    const api = {
      persist: (text: string, signal: AbortSignal): Promise<void> => {
        runs.push(text);
        return new Promise<void>((resolve) => {
          release = resolve;
          signal.addEventListener("abort", () => resolve(), { once: true });
        });
      },
    };

    // docs-snippet:start coalesce-latest
    let again = false;
    const save = AsyncRelayCommand.builder()
      .task(async (signal) => {
        again = false; // clear before reading, so a later request runs again
        await api.persist(draft, signal);
      })
      .build();
    // The completion notification starts one more run if a request came in.
    const rerun = save.canExecuteChanged.subscribe(() => {
      if (again) save.execute();
    });
    const requestSave = (): void => {
      again = true;
      save.execute(); // a no-op while a run is in flight
    };
    const cancelSave = (): void => {
      again = false;
      save.cancel();
    };
    // docs-snippet:end coalesce-latest

    let raises = 0;
    save.canExecuteChanged.subscribe(() => {
      raises += 1;
    });

    requestSave();
    draft = "v2";
    requestSave();
    draft = "v3";
    requestSave();
    expect(runs).toEqual(["v1"]);

    release();
    await flush();
    expect(runs).toEqual(["v1", "v3"]);
    release();
    await flush();
    expect(runs).toEqual(["v1", "v3"]);
    expect(save.isExecuting).toBe(false);
    // One start and one completion notification per run.
    expect(raises).toBe(4);

    // Cancelling drops a pending request and starts no further run.
    requestSave();
    requestSave();
    cancelSave();
    await flush();
    expect(runs).toEqual(["v1", "v3", "v3"]);
    expect(save.isExecuting).toBe(false);

    rerun.unsubscribe();
    save.dispose();
  });

  it("keeps the default drop rule: a second start during a run is a no-op", async () => {
    let release: () => void = () => undefined;
    let bodies = 0;
    const command = AsyncRelayCommand.builder()
      .task(
        () =>
          new Promise<void>((resolve) => {
            bodies += 1;
            release = resolve;
          }),
      )
      .build();
    let raises = 0;
    command.canExecuteChanged.subscribe(() => {
      raises += 1;
    });

    const first = command.executeAsync();
    await command.executeAsync();
    expect(bodies).toBe(1);
    expect(raises).toBe(1);
    release();
    await first;
    expect(raises).toBe(2);
    command.dispose();
  });
});
