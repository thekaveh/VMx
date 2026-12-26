// Conformance tests: COL-094 and COL-102 — a failed token-page fetch fails
// through the command that triggered it, changes no state, and publishes
// nothing, also when a later run superseded it (spec 21 §6.2).

import { describe, expect, it, vi } from "vitest";
import { TokenPagedComposition } from "../../src/index.js";

type Page<T> = { items: T[]; nextToken: string | null };

/** The first page loads once; the next fetch fails while `state.error` is set. */
function backend() {
  const state: { error: Error | null } = { error: null };
  const fetch = (token: string | null): Promise<Page<number>> => {
    if (state.error !== null) return Promise.reject(state.error);
    return Promise.resolve(
      token === null ? { items: [1, 2], nextToken: "t2" } : { items: [3, 4], nextToken: "t3" },
    );
  };
  return { state, fetch };
}

/**
 * Records what the pager publishes. A command's own in-flight canExecuteChanged
 * flips belong to the command (chapter 04), so each test records the other
 * command's signal, which only a commit re-sends.
 */
function recordTrace(sut: TokenPagedComposition<number, string>): string[] {
  const trace: string[] = [];
  sut.collectionChanged.subscribe((event) => trace.push(`collection:${event.action}`));
  sut.propertyChanged.subscribe((name) => trace.push(`property:${name}`));
  return trace;
}

describe("COL-094", () => {
  it("a failed load fails through the load command and changes nothing", async () => {
    const api = backend();
    const sut = new TokenPagedComposition<number, string>(api.fetch);
    await sut.loadMoreCommand.executeAsync();
    api.state.error = new Error("offline");
    const trace = recordTrace(sut);
    sut.refreshCommand.canExecuteChanged.subscribe(() => trace.push("refresh:canExecuteChanged"));

    await expect(sut.loadMoreCommand.executeAsync()).rejects.toThrow("offline");

    expect(sut.items).toEqual([1, 2]);
    expect(sut.currentToken).toBe("t2");
    expect(sut.hasMore).toBe(true);
    expect(trace).toEqual([]);
    expect(sut.loadMoreCommand.isExecuting).toBe(false);
  });

  it("a failed refresh fails through the refresh command and changes nothing", async () => {
    const api = backend();
    const sut = new TokenPagedComposition<number, string>(api.fetch);
    await sut.loadMoreCommand.executeAsync();
    api.state.error = new Error("offline");
    const trace = recordTrace(sut);
    sut.loadMoreCommand.canExecuteChanged.subscribe(() => trace.push("loadMore:canExecuteChanged"));

    await expect(sut.refreshCommand.executeAsync()).rejects.toThrow("offline");

    expect(sut.items).toEqual([1, 2]);
    expect(sut.currentToken).toBe("t2");
    expect(sut.hasMore).toBe(true);
    expect(trace).toEqual([]);
    expect(sut.refreshCommand.isExecuting).toBe(false);
  });

  it("a load after a failed fetch commits normally", async () => {
    const api = backend();
    const sut = new TokenPagedComposition<number, string>(api.fetch);
    await sut.loadMoreCommand.executeAsync();
    api.state.error = new Error("offline");
    await expect(sut.loadMoreCommand.executeAsync()).rejects.toThrow("offline");
    api.state.error = null;

    await sut.loadMoreCommand.executeAsync();

    expect(sut.items).toEqual([1, 2, 3, 4]);
    expect(sut.currentToken).toBe("t3");
  });
});

describe("COL-102", () => {
  for (const [olderName, newerName, expected] of [
    ["loadMoreCommand", "refreshCommand", { items: [7], currentToken: "t7", hasMore: true }],
    ["refreshCommand", "loadMoreCommand", { items: [1, 2], currentToken: "t2", hasMore: true }],
  ] as const) {
    it(`a failed ${olderName} run that a ${newerName} run superseded reaches its own command`, async () => {
      let fail!: (error: Error) => void;
      let fetches = 0;
      const sut = new TokenPagedComposition<number, string>((token) => {
        fetches += 1;
        if (fetches === 1) return new Promise<Page<number>>((_, reject) => { fail = reject; });
        return Promise.resolve(token === null ? { items: [7], nextToken: "t7" } : { items: [2], nextToken: "t2" });
      });
      sut.restore([1], "t1");
      const older = sut[olderName];
      const newer = sut[newerName];
      const errors: string[] = [];
      older.errors.subscribe((error) => errors.push(`older:${(error as Error).message}`));
      newer.errors.subscribe((error) => errors.push(`newer:${(error as Error).message}`));
      older.execute();
      await newer.executeAsync();
      // VMx does not cancel the superseded run.
      expect(older.isExecuting).toBe(true);
      const trace = recordTrace(sut);
      newer.canExecuteChanged.subscribe(() => trace.push("newer:canExecuteChanged"));

      fail(new Error("offline"));
      await vi.waitFor(() => {
        expect(older.isExecuting).toBe(false);
        expect(errors).toEqual(["older:offline"]);
      });

      expect({ items: sut.items, currentToken: sut.currentToken, hasMore: sut.hasMore }).toEqual(expected);
      expect(trace).toEqual([]);
    });
  }
});
