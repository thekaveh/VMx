/**
 * Executable form of the "running async steps in order" recipe (ADR-0427) in
 * docs/content/primitives/command-families.md. The docs-snippet region is shown
 * there verbatim, dedented, and `make docs-check` keeps them equal. No conformance
 * ID (recipe; #363).
 */
import { describe, expect, it } from "vitest";
import { AsyncRelayCommand, type IAsyncCommand } from "../../src/index.js";

// docs-snippet:start required-steps
function inOrder(save: IAsyncCommand, refresh: IAsyncCommand): AsyncRelayCommand {
  return AsyncRelayCommand.builder()
    // The sequence can start when its first step can.
    .predicate(() => save.canExecute())
    .task(async (signal) => {
      // Each await waits until the step finishes. A failure rejects here,
      // so the later step never starts.
      await save.executeAsync(signal);
      if (signal.aborted || !refresh.canExecute()) return;
      await refresh.executeAsync(signal);
    })
    .triggers(save.canExecuteChanged)
    .triggers(refresh.canExecuteChanged)
    .build();
}
// docs-snippet:end required-steps

function refreshStep(log: string[]): AsyncRelayCommand {
  return AsyncRelayCommand.builder()
    .task(() => {
      log.push("refresh");
      return Promise.resolve();
    })
    .build();
}

describe("running async steps in order (recipe)", () => {
  it("refresh starts only after save completes", async () => {
    const log: string[] = [];
    let finishSave = (): void => undefined;
    const save = AsyncRelayCommand.builder()
      .task(async () => {
        log.push("save:start");
        await new Promise<void>((resolve) => {
          finishSave = resolve;
        });
        log.push("save:end");
      })
      .build();
    const seq = inOrder(save, refreshStep(log));

    const running = seq.executeAsync();
    await Promise.resolve();
    expect(log).toEqual(["save:start"]);
    expect(seq.isExecuting).toBe(true);
    finishSave();
    await running;
    expect(log).toEqual(["save:start", "save:end", "refresh"]);
  });

  it("a failing step rejects and stops the sequence", async () => {
    const log: string[] = [];
    const save = AsyncRelayCommand.builder()
      .task(() => Promise.reject(new Error("boom")))
      .build();
    const seq = inOrder(save, refreshStep(log));

    await expect(seq.executeAsync()).rejects.toThrow("boom");
    expect(log).not.toContain("refresh");
  });

  it("cancelling the sequence cancels the running step", async () => {
    const log: string[] = [];
    const save = AsyncRelayCommand.builder()
      .task((signal) => {
        log.push("save:start");
        return new Promise<void>((_, reject) =>
          signal.addEventListener("abort", () =>
            reject(new DOMException("aborted", "AbortError")),
          ),
        );
      })
      .build();
    const seq = inOrder(save, refreshStep(log));

    const running = seq.executeAsync();
    seq.cancel();
    await running;
    expect(log).toEqual(["save:start"]);
    expect(save.isExecuting).toBe(false);
  });

  it("cannot start while the first step cannot", () => {
    const save = AsyncRelayCommand.builder()
      .predicate(() => false)
      .task(() => Promise.resolve())
      .build();
    const seq = inOrder(save, refreshStep([]));

    expect(seq.canExecute()).toBe(false);
  });
});
