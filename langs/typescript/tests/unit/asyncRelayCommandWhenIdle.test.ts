// AsyncRelayCommand.whenIdle (spec 04 §10.7, ADR-0468).
import { describe, expect, it } from "vitest";
import { AsyncRelayCommand } from "../../src/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

function gate(): { promise: Promise<void>; open: () => void } {
  let open!: () => void;
  const promise = new Promise<void>((resolve) => {
    open = resolve;
  });
  return { promise, open };
}

/** "pending", "resolved" or "rejected" once every queued microtask has run. */
async function stateOf(promise: Promise<void>): Promise<string> {
  let state = "pending";
  promise.then(
    () => (state = "resolved"),
    () => (state = "rejected"),
  );
  await new Promise((resolve) => setTimeout(resolve, 0));
  return state;
}

describe("AsyncRelayCommand.whenIdle", () => {
  it("resolves when the body faults, and the fault keeps its route", async () => {
    const command = AsyncRelayCommand.builder()
      .task(() => Promise.reject(new Error("boom")))
      .throwOnCancel()
      .build();
    const errors: unknown[] = [];
    command.errors.subscribe((error) => errors.push(error));

    command.execute();
    expect(await stateOf(command.whenIdle())).toBe("resolved");
    expect(errors).toEqual([new Error("boom")]);

    const run = command.executeAsync();
    const waited = command.whenIdle();
    await expect(run).rejects.toThrow("boom");
    expect(await stateOf(waited)).toBe("resolved");
    expect(errors).toHaveLength(1);
  });

  it("does not wait for a run that the completion notification starts", async () => {
    const gates = [gate(), gate()] as const;
    let runs = 0;
    const command = AsyncRelayCommand.builder()
      .task(() => (runs++ === 0 ? gates[0] : gates[1]).promise)
      .build();
    command.canExecuteChanged.subscribe(() => {
      if (!command.isExecuting && runs === 1) command.execute();
    });
    command.execute();
    const first = command.whenIdle();

    gates[0].open();
    expect(await stateOf(first)).toBe("resolved");
    expect(command.isExecuting).toBe(true);

    const second = command.whenIdle();
    expect(await stateOf(second)).toBe("pending");
    gates[1].open();
    expect(await stateOf(second)).toBe("resolved");
    expect(command.isExecuting).toBe(false);
  });

  it("waits after dispose for the run that ignores the cancellation", async () => {
    const release = gate();
    const command = AsyncRelayCommand.builder().task(() => release.promise).build();
    let notifications = 0;
    command.canExecuteChanged.subscribe(() => (notifications += 1));
    command.execute();
    const before = command.whenIdle();
    command.dispose();
    const after = command.whenIdle();

    expect(await stateOf(before)).toBe("pending");
    expect(await stateOf(after)).toBe("pending");
    expect(command.isExecuting).toBe(true);

    release.open();
    expect(await stateOf(before)).toBe("resolved");
    expect(await stateOf(after)).toBe("resolved");
    expect(command.isExecuting).toBe(false);
    expect(notifications).toBe(2); // the start and the one disposal notification
  });

  it("covers the notification that a subscriber calls it from", async () => {
    const release = gate();
    const command = AsyncRelayCommand.builder().task(() => release.promise).build();
    const order: string[] = [];
    command.canExecuteChanged.subscribe(() => {
      const label = command.isExecuting ? "start" : "completion";
      void command.whenIdle().then(() => order.push(`${label} idle`));
    });
    command.canExecuteChanged.subscribe(() => order.push(command.isExecuting ? "started" : "completed"));
    command.execute();
    release.open();
    expect(await stateOf(command.whenIdle())).toBe("resolved");
    expect(order).toEqual(["started", "completed", "start idle", "completion idle"]);
  });

  it("resolves although a subscriber fails", async () => {
    const command = AsyncRelayCommand.builder().task(() => Promise.resolve()).build();
    command.canExecuteChanged.subscribe(() => {
      throw new Error("observer failed");
    });
    const unhandled = await withUnhandledErrors(async () => {
      command.execute();
      expect(await stateOf(command.whenIdle())).toBe("resolved");
    });
    expect(unhandled).toHaveLength(2);
  });

  it("resolves although a subclass fails in the start notification, and the run goes on", async () => {
    class Failing extends AsyncRelayCommand {
      override raiseCanExecuteChanged(): void {
        super.raiseCanExecuteChanged();
        if (this.isExecuting) throw new Error("raise failed");
      }
    }
    let runs = 0;
    const command = new Failing(() => Promise.resolve(void (runs += 1)), null, [], false);
    const unhandled = await withUnhandledErrors(async () => {
      const run = command.executeAsync();
      const waited = command.whenIdle();
      await run;
      expect(await stateOf(waited)).toBe("resolved");
    });
    // The start is stream-fed: its failure goes to rxjs, not to the caller (spec 03 §3.6, ADR-0276).
    expect(unhandled).toEqual([new Error("raise failed")]);
    expect([runs, command.isExecuting, command.canExecute()]).toEqual([1, false, true]);
  });

  it("a direct raise that a subclass fails still throws to its caller", () => {
    class Failing extends AsyncRelayCommand {
      override raiseCanExecuteChanged(): void {
        throw new Error("raise failed");
      }
    }
    const command = new Failing(() => Promise.resolve(), null, [], false);
    expect(() => command.raiseCanExecuteChanged()).toThrow("raise failed");
  });

  it("resolves although a subclass fails in the completion notification", async () => {
    class Failing extends AsyncRelayCommand {
      override raiseCanExecuteChanged(): void {
        super.raiseCanExecuteChanged();
        if (!this.isExecuting) throw new Error("raise failed");
      }
    }
    const command = new Failing(() => Promise.resolve(), null, [], false);
    const run = command.executeAsync();
    const waited = command.whenIdle();
    await expect(run).rejects.toThrow("raise failed");
    expect(await stateOf(waited)).toBe("resolved");
  });

  it("stays pending while a body waits for its own run", async () => {
    const release = gate();
    const command: AsyncRelayCommand = AsyncRelayCommand.builder()
      .task(() => Promise.race([command.whenIdle(), release.promise]))
      .build();
    command.execute();
    const waited = command.whenIdle();
    expect(await stateOf(waited)).toBe("pending");
    release.open();
    expect(await stateOf(waited)).toBe("resolved");
  });
});
