import { describe, it, expect, vi } from "vitest";
import { readFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import { map, Subject, type Observable } from "rxjs";
import {
  AsyncRelayCommand,
  RelayCommand,
  RelayCommandOf,
} from "../../src/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

const __dirname = dirname(fileURLToPath(import.meta.url));

// ---------------------------------------------------------------------------
// CMD-001
// ---------------------------------------------------------------------------

describe("CMD-001", () => {
  it("execute invokes the configured task", () => {
    const fn = vi.fn();
    const cmd = RelayCommand.builder().task(fn).build();
    cmd.execute();
    expect(fn).toHaveBeenCalledTimes(1);
  });
});

// ---------------------------------------------------------------------------
// CMD-002
// ---------------------------------------------------------------------------

describe("CMD-002", () => {
  it("can_execute with no predicate returns true", () => {
    const cmd = RelayCommand.builder().build();
    expect(cmd.canExecute()).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// CMD-003
// ---------------------------------------------------------------------------

describe("CMD-003", () => {
  it("can_execute returns the predicate result", () => {
    const cmd = RelayCommand.builder().predicate(() => false).build();
    expect(cmd.canExecute()).toBe(false);
  });

  it("predicate disposal invalidates relay and parameterized admission", () => {
    const calls: number[] = [];
    let relay: RelayCommand;
    relay = RelayCommand.builder()
      .predicate(() => {
        relay.dispose();
        return true;
      })
      .task(() => calls.push(1))
      .build();
    let parameterized: RelayCommandOf<number>;
    parameterized = RelayCommandOf.builder<number>()
      .predicate(() => {
        parameterized.dispose();
        return true;
      })
      .task(() => calls.push(2))
      .build();

    expect(relay.canExecute()).toBe(false);
    relay.execute();
    expect(parameterized.canExecute(1)).toBe(false);
    parameterized.execute(1);
    expect(calls).toEqual([]);
  });
});

// ---------------------------------------------------------------------------
// CMD-024
// ---------------------------------------------------------------------------

describe("CMD-024", () => {
  it("a raising predicate makes canExecute return false", () => {
    const cmd = RelayCommand.builder()
      .predicate(() => {
        throw new Error("boom");
      })
      .build();
    expect(() => cmd.canExecute()).not.toThrow();
    expect(cmd.canExecute()).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// CMD-004
// ---------------------------------------------------------------------------

describe("CMD-004", () => {
  it("Trigger emission fires CanExecuteChanged", () => {
    const trigger = new Subject<void>();
    const cmd = RelayCommand.builder().triggers(trigger).build();
    const fired: number[] = [];
    cmd.canExecuteChanged.subscribe(() => fired.push(1));

    trigger.next();

    expect(fired).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// CMD-005
// ---------------------------------------------------------------------------

describe("CMD-005", () => {
  it("Parameterized variant passes parameter", () => {
    const recorder: number[] = [];
    const cmd = RelayCommandOf.builder<number>()
      .task((p) => recorder.push(p))
      .build();

    cmd.execute(42);

    expect(recorder).toEqual([42]);
  });
});

// ---------------------------------------------------------------------------
// CMD-006
// ---------------------------------------------------------------------------

describe("CMD-006", () => {
  it("execute with null task is a no-op", () => {
    const cmd = RelayCommand.builder().build(); // no task
    expect(() => cmd.execute()).not.toThrow();
  });
});

// ---------------------------------------------------------------------------
// CMD-007
// ---------------------------------------------------------------------------

describe("CMD-007", () => {
  it("Command truth-table matches fixture", () => {
    const raw = readFileSync(
      join(__dirname, "..", "..", "src", "fixtures", "command-truthtable.json"),
      "utf-8",
    );
    const data = JSON.parse(raw) as {
      cases: Array<{
        id: string;
        predicate: boolean | null;
        task: string | null;
        trigger_emits: boolean;
        can_execute: boolean;
        execute_invokes_task: boolean;
        can_execute_changed_fires: boolean;
      }>;
    };

    for (const row of data.cases) {
      const taskInvoked = { count: 0 };
      const trigger = new Subject<void>();
      const canExecuteChanged = { count: 0 };

      let builder = RelayCommand.builder();
      if (row.predicate !== null) builder = builder.predicate(() => row.predicate as boolean);
      if (row.task !== null) builder = builder.task(() => { taskInvoked.count++; });
      builder = builder.triggers(trigger);

      const cmd = builder.build();
      cmd.canExecuteChanged.subscribe(() => { canExecuteChanged.count++; });

      if (row.trigger_emits) trigger.next();
      const canExec = cmd.canExecute();
      cmd.execute();

      expect(canExec, `${row.id} can_execute`).toBe(row.can_execute);
      expect(taskInvoked.count > 0, `${row.id} execute_invokes_task`).toBe(row.execute_invokes_task);
      expect(canExecuteChanged.count > 0, `${row.id} can_execute_changed_fires`).toBe(row.can_execute_changed_fires);
    }
  });
});

describe("CMD-014", () => {
  it("imperative raise emits once without evaluating the predicate or task", () => {
    const predicate = vi.fn(() => true);
    const task = vi.fn();
    const cmd = RelayCommand.builder().predicate(predicate).task(task).build();
    let fired = 0;
    cmd.canExecuteChanged.subscribe(() => fired++);

    cmd.raiseCanExecuteChanged();

    expect(fired).toBe(1);
    expect(predicate).not.toHaveBeenCalled();
    expect(task).not.toHaveBeenCalled();
  });
});

describe("CMD-015", () => {
  it("repeated imperative and trigger notifications are additive", () => {
    const trigger = new Subject<void>();
    const cmd = RelayCommand.builder().triggers(trigger).build();
    let fired = 0;
    cmd.canExecuteChanged.subscribe(() => fired++);

    cmd.raiseCanExecuteChanged();
    cmd.raiseCanExecuteChanged();
    trigger.next();

    expect(fired).toBe(3);
  });
});

describe("CMD-016", () => {
  it("imperative raise after disposal is a no-op for every concrete relay", () => {
    const relay = RelayCommand.builder().build();
    const parameterized = RelayCommandOf.builder<number>().build();
    const asyncCommand = AsyncRelayCommand.builder().build();
    // Disposal completes each change subject, and a completed subject drops
    // later values. So the closed channel alone keeps a later raise from
    // reaching these subscribers, with or without the disposed check. The
    // next case observes the check itself.
    let fired = 0;
    relay.canExecuteChanged.subscribe(() => fired++);
    parameterized.canExecuteChanged.subscribe(() => fired++);
    asyncCommand.canExecuteChanged.subscribe(() => fired++);
    relay.dispose();
    parameterized.dispose();
    asyncCommand.dispose();
    fired = 0;

    relay.raiseCanExecuteChanged();
    parameterized.raiseCanExecuteChanged();
    asyncCommand.raiseCanExecuteChanged();

    expect(fired).toBe(0);
  });

  it("a raise from the final disposal notification publishes nothing more", () => {
    // RelayCommand, RelayCommandOf and AsyncRelayCommand set the disposed flag,
    // publish one final notification, then complete the subject. A raise from
    // that notification reaches the open subject, so only the disposed check
    // drops it (#1341, CMD-025).
    const commands = [
      RelayCommand.builder().build(),
      RelayCommandOf.builder<number>().build(),
      AsyncRelayCommand.builder().build(),
    ];
    for (const command of commands) {
      let fired = 0;
      command.canExecuteChanged.subscribe(() => {
        fired++;
        if (fired === 1) command.raiseCanExecuteChanged();
      });

      command.dispose();

      expect(fired).toBe(1);
    }
  });
});

describe("CMD-017", () => {
  it("parameterized imperative raise emits exactly once", () => {
    const cmd = RelayCommandOf.builder<number>().build();
    let fired = 0;
    cmd.canExecuteChanged.subscribe(() => fired++);

    cmd.raiseCanExecuteChanged();

    expect(fired).toBe(1);
  });
});

describe("CMD-018", () => {
  it("async imperative raise while idle emits exactly once and starts no execution", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((resolve) => { startedResolve = resolve; });
    let runs = 0;
    const cmd = AsyncRelayCommand.builder().task(() => {
      runs++;
      startedResolve();
      return Promise.resolve();
    }).build();
    let fired = 0;
    cmd.canExecuteChanged.subscribe(() => fired++);

    cmd.raiseCanExecuteChanged();

    expect(fired).toBe(1);
    // Bounded wait: a start that the raise would schedule has time to run.
    const outcome = await Promise.race([
      started.then(() => "started"),
      new Promise<string>((resolve) => setTimeout(() => resolve("idle"), 200)),
    ]);
    expect(outcome).toBe("idle");
    expect(runs).toBe(0);
    cmd.dispose();
  });
});

describe("CMD-019", () => {
  it("async imperative raise while in flight is additive", async () => {
    let startedResolve!: () => void;
    let releaseResolve!: () => void;
    const started = new Promise<void>((resolve) => { startedResolve = resolve; });
    const release = new Promise<void>((resolve) => { releaseResolve = resolve; });
    const cmd = AsyncRelayCommand.builder().task(async () => {
      startedResolve();
      await release;
    }).build();
    let fired = 0;
    cmd.canExecuteChanged.subscribe(() => fired++);

    const run = cmd.executeAsync();
    await started;
    expect(fired).toBe(1);
    cmd.raiseCanExecuteChanged();
    expect(fired).toBe(2);
    releaseResolve();
    await run;

    expect(fired).toBe(3);
  });
});

// ---------------------------------------------------------------------------
// CMD-013
// ---------------------------------------------------------------------------

describe("CMD-013", () => {
  it("disposed RelayCommand instances are inert", () => {
    const fn = vi.fn();
    const cmd = RelayCommand.builder().task(fn).build();

    cmd.dispose();
    cmd.execute();

    expect(cmd.canExecute()).toBe(false);
    expect(fn).not.toHaveBeenCalled();
  });

  it("disposed RelayCommandOf instances are inert", () => {
    const fn = vi.fn();
    const cmd = RelayCommandOf.builder<number>().task(fn).build();

    cmd.dispose();
    cmd.execute(42);

    expect(cmd.canExecute(42)).toBe(false);
    expect(fn).not.toHaveBeenCalled();
  });

  it("disposed AsyncRelayCommand instances are inert", async () => {
    const fn = vi.fn();
    const cmd = AsyncRelayCommand.builder().task(() => {
      fn();
      return Promise.resolve();
    }).build();

    cmd.dispose();
    cmd.execute();
    await cmd.executeAsync();

    expect(cmd.canExecute()).toBe(false);
    expect(fn).not.toHaveBeenCalled();
  });
});

// ---------------------------------------------------------------------------
// CMD-012 — async command cancellation (spec/04-commands.md §10, ADR-0056)
// ---------------------------------------------------------------------------

describe("CMD-012", () => {
  it("taskless async execution is a no-op", async () => {
    const command = AsyncRelayCommand.builder().build();
    let notifications = 0;
    command.canExecuteChanged.subscribe(() => notifications++);

    command.execute();
    await command.executeAsync();

    expect(command.isExecuting).toBe(false);
    expect(notifications).toBe(0);
  });

  it("does not admit a task when the predicate disposes the command", async () => {
    const task = vi.fn(() => Promise.resolve());
    let cmd!: AsyncRelayCommand;
    cmd = AsyncRelayCommand.builder()
      .predicate(() => {
        cmd.dispose();
        return true;
      })
      .task(task)
      .build();

    await cmd.executeAsync();

    expect(task).not.toHaveBeenCalled();
    expect(cmd.isExecuting).toBe(false);
    expect(cmd.canExecute()).toBe(false);
  });

  it("admits only one execution when the predicate reenters executeAsync", async () => {
    const task = vi.fn(() => Promise.resolve());
    let predicateCalls = 0;
    let cmd!: AsyncRelayCommand;
    cmd = AsyncRelayCommand.builder()
      .predicate(() => {
        predicateCalls++;
        if (predicateCalls === 1) void cmd.executeAsync();
        return true;
      })
      .task(task)
      .build();

    await cmd.executeAsync();

    expect(predicateCalls).toBe(1);
    expect(task).toHaveBeenCalledTimes(1);
  });

  it("removes the external abort listener after normal completion", async () => {
    const external = new AbortController();
    const addSpy = vi.spyOn(external.signal, "addEventListener");
    const removeSpy = vi.spyOn(external.signal, "removeEventListener");
    const cmd = AsyncRelayCommand.builder()
      .task(() => Promise.resolve())
      .build();

    await cmd.executeAsync(external.signal);

    const abortRegistration = addSpy.mock.calls.find(([type]) => type === "abort");
    expect(abortRegistration).toBeDefined();
    expect(removeSpy).toHaveBeenCalledWith("abort", abortRegistration?.[1]);
    cmd.dispose();
  });

  it("removes the external abort listener after a task fault", async () => {
    const external = new AbortController();
    const addSpy = vi.spyOn(external.signal, "addEventListener");
    const removeSpy = vi.spyOn(external.signal, "removeEventListener");
    const failure = new Error("task failed");
    const cmd = AsyncRelayCommand.builder()
      .task(() => Promise.reject(failure))
      .build();

    await expect(cmd.executeAsync(external.signal)).rejects.toBe(failure);

    const abortRegistration = addSpy.mock.calls.find(([type]) => type === "abort");
    expect(abortRegistration).toBeDefined();
    expect(removeSpy).toHaveBeenCalledWith("abort", abortRegistration?.[1]);
    cmd.dispose();
  });

  it("removes the external abort listener after disposal cancels execution", async () => {
    const external = new AbortController();
    const addSpy = vi.spyOn(external.signal, "addEventListener");
    const removeSpy = vi.spyOn(external.signal, "removeEventListener");
    let startedResolve!: () => void;
    const started = new Promise<void>((resolve) => {
      startedResolve = resolve;
    });
    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () =>
                reject(
                  signal.reason instanceof Error
                    ? signal.reason
                    : new DOMException("Aborted", "AbortError"),
                ),
              { once: true },
            );
          }),
      )
      .build();

    const run = cmd.executeAsync(external.signal);
    await started;
    cmd.dispose();
    await expect(run).resolves.toBeUndefined();

    const abortRegistration = addSpy.mock.calls.find(([type]) => type === "abort");
    expect(abortRegistration).toBeDefined();
    expect(removeSpy).toHaveBeenCalledWith("abort", abortRegistration?.[1]);
  });

  it("cancel() cancels an in-flight async task; returns to non-executing; no throw by default", async () => {
    let observedAbort = false;
    let startedResolve!: () => void;
    const started = new Promise<void>((r) => {
      startedResolve = r;
    });

    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () => {
                observedAbort = true;
                reject(signal.reason as Error);
              },
              { once: true },
            );
          }),
      )
      .build();

    expect(cmd.canExecute()).toBe(true);

    const run = cmd.executeAsync();
    await started; // the task is now in flight

    expect(cmd.isExecuting).toBe(true);
    expect(cmd.canExecute()).toBe(false); // an in-flight async command is not re-executable

    cmd.cancel();
    await expect(run).resolves.toBeUndefined(); // MUST NOT reject by default

    expect(observedAbort).toBe(true);
    expect(cmd.isExecuting).toBe(false); // returns to a non-executing state
    expect(cmd.canExecute()).toBe(true); // canExecute reflects the cleared in-flight state
    cmd.dispose();
  });

  it("re-raises a cancellation originating from the caller's supplied AbortSignal", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((r) => {
      startedResolve = r;
    });
    const external = new AbortController();

    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener("abort", () => reject(signal.reason as Error), {
              once: true,
            });
          }),
      )
      .build();

    const run = cmd.executeAsync(external.signal);
    await started;

    external.abort(); // the caller's signal — NOT cmd.cancel()

    // spec §10.3: an externally-originated cancellation is re-raised, not swallowed
    // by the non-throwing default (which covers only our own cancel()/dispose()).
    await expect(run).rejects.toBeDefined();
    expect(cmd.isExecuting).toBe(false);
    cmd.dispose();
  });

  it("preserves an external-first cancellation when command cancel follows", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((resolve) => {
      startedResolve = resolve;
    });
    const external = new AbortController();
    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () =>
                reject(
                  signal.reason instanceof Error
                    ? signal.reason
                    : new DOMException("Aborted", "AbortError"),
                ),
              { once: true },
            );
          }),
      )
      .build();
    const run = cmd.executeAsync(external.signal);
    await started;

    external.abort();
    cmd.cancel();

    await expect(run).rejects.toBeDefined();
    cmd.dispose();
  });

  it("preserves a command-first cancellation when external cancel follows", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((resolve) => {
      startedResolve = resolve;
    });
    const external = new AbortController();
    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () =>
                reject(
                  signal.reason instanceof Error
                    ? signal.reason
                    : new DOMException("Aborted", "AbortError"),
                ),
              { once: true },
            );
          }),
      )
      .build();
    const run = cmd.executeAsync(external.signal);
    await started;

    cmd.cancel();
    external.abort();

    await expect(run).resolves.toBeUndefined();
    cmd.dispose();
  });

  it("throwOnCancel() surfaces the cancellation to the awaiter", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((r) => {
      startedResolve = r;
    });

    const cmd = AsyncRelayCommand.builder()
      .throwOnCancel()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () => reject(signal.reason as Error),
              { once: true },
            );
          }),
      )
      .build();

    const run = cmd.executeAsync();
    await started;
    cmd.cancel();

    await expect(run).rejects.toBeDefined();
    expect(cmd.isExecuting).toBe(false);
    cmd.dispose();
  });

  it("execute() does not route command cancellation to errors when throwOnCancel is set", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((r) => {
      startedResolve = r;
    });
    const errors: unknown[] = [];

    const cmd = AsyncRelayCommand.builder()
      .throwOnCancel()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener(
              "abort",
              () => {
                const reason =
                  signal.reason instanceof Error
                    ? signal.reason
                    : new DOMException("Aborted", "AbortError");
                reject(reason);
              },
              { once: true },
            );
          }),
      )
      .build();
    cmd.errors.subscribe((err) => errors.push(err));

    cmd.execute();
    await started;
    cmd.cancel();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(errors).toEqual([]);
    expect(cmd.isExecuting).toBe(false);
    cmd.dispose();
  });

  it("execute() still routes non-cancellation faults after cancel() to errors", async () => {
    let startedResolve!: () => void;
    const started = new Promise<void>((r) => {
      startedResolve = r;
    });
    const failure = new Error("late fault");
    const errors: unknown[] = [];

    const cmd = AsyncRelayCommand.builder()
      .task(
        (signal) =>
          new Promise<void>((_, reject) => {
            startedResolve();
            signal.addEventListener("abort", () => reject(failure), { once: true });
          }),
      )
      .build();
    cmd.errors.subscribe((err) => errors.push(err));

    cmd.execute();
    await started;
    cmd.cancel();
    await new Promise((resolve) => setTimeout(resolve, 0));

    expect(errors).toEqual([failure]);
    expect(cmd.isExecuting).toBe(false);
    cmd.dispose();
  });
});

// ---------------------------------------------------------------------------
// CMD-020 — fire-and-forget fault order (spec/04-commands.md §10.4, ADR-0195)
// ---------------------------------------------------------------------------

describe("CMD-020", () => {
  it.each([
    ["rejects at once", (e: Error) => () => Promise.reject(e)],
    [
      "throws after an await",
      (e: Error) => async () => {
        await Promise.resolve();
        throw e;
      },
    ],
  ])(
    "a fire-and-forget fault reaches errors after the completion notification (%s)",
    async (_, makeTask) => {
      const e = new Error("boom");
      const cmd = AsyncRelayCommand.builder().task(makeTask(e)).build();
      const log: unknown[] = [];
      cmd.canExecuteChanged.subscribe(() => log.push("change"));
      let reported!: () => void;
      const errorSeen = new Promise<void>((resolve) => {
        reported = resolve;
      });
      cmd.errors.subscribe((err) => {
        log.push(["error", err, cmd.isExecuting]);
        reported();
      });

      cmd.execute();
      await Promise.race([
        errorSeen,
        new Promise((_, reject) =>
          setTimeout(() => reject(new Error("no fault reported")), 1_000),
        ),
      ]);

      expect(log).toEqual(["change", "change", ["error", e, false]]);
    },
  );
});

// ---------------------------------------------------------------------------
// CMD-021 — ADR-0191
// ---------------------------------------------------------------------------

interface RaisableCommand {
  readonly canExecuteChanged: Observable<void>;
  raiseCanExecuteChanged(): void;
  dispose(): void;
}

const cmd021Factories: ReadonlyArray<
  readonly [string, (trigger: Observable<unknown>) => RaisableCommand]
> = [
  ["RelayCommand", (trigger) => RelayCommand.builder().triggers(trigger).build()],
  [
    "RelayCommandOf",
    (trigger) => RelayCommandOf.builder<number>().triggers(trigger).build(),
  ],
  [
    "AsyncRelayCommand",
    (trigger) => AsyncRelayCommand.builder().triggers(trigger).build(),
  ],
];

describe("CMD-021", () => {
  for (const [name, create] of cmd021Factories) {
    it(`${name}: a failing handler stops neither other handlers nor a mapped trigger`, async () => {
      const subject = new Subject<number>();
      const cmd = create(subject.pipe(map(() => undefined)));
      let a = 0;
      let b = 0;
      cmd.canExecuteChanged.subscribe(() => {
        a++;
        throw new Error("handler A failed");
      });
      cmd.canExecuteChanged.subscribe(() => b++);

      const unhandled = await withUnhandledErrors(() => {
        expect(() => subject.next(1)).not.toThrow();
        expect(() => subject.next(2)).not.toThrow();
        expect(a).toBe(2);
        expect(b).toBe(2);

        expect(() => cmd.raiseCanExecuteChanged()).not.toThrow();
        expect(a).toBe(3);
        expect(b).toBe(3);

        // Command disposal is call-fed in C# and Python (spec/03 §3.6, ADR-0278);
        // TypeScript returns normally. A sync command's final notification
        // reaches A, which fails once more. The async command sends none until #1849.
        expect(() => cmd.dispose()).not.toThrow();
        if (name !== "AsyncRelayCommand") {
          expect(a).toBe(4);
          expect(b).toBe(4);
        }
      });

      // rxjs reports each of A's failures once.
      expect(unhandled).toHaveLength(a);
    });
  }
});

// ---------------------------------------------------------------------------
// CMD-022
// ---------------------------------------------------------------------------

describe("CMD-022", () => {
  it("an externally cancelled async execution stays in flight until its body ends", async () => {
    const external = new AbortController();
    let runs = 0;
    let started!: () => void;
    const startedSeen = new Promise<void>((resolve) => {
      started = resolve;
    });
    let release!: () => void;
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    const command = AsyncRelayCommand.builder()
      .task(async (signal) => {
        runs += 1;
        started();
        await new Promise<void>((_, reject) => {
          signal.addEventListener("abort", () => {
            void released.then(() => reject(new Error("cancelled after release")));
          });
        });
      })
      .build();
    const flags: boolean[] = [];
    command.canExecuteChanged.subscribe(() => flags.push(command.isExecuting));
    const run = command.executeAsync(external.signal);
    await startedSeen;

    external.abort(new Error("stop"));
    await Promise.resolve();
    await Promise.resolve();

    expect(command.isExecuting).toBe(true);
    expect(command.canExecute()).toBe(false);
    await command.executeAsync();
    expect(runs).toBe(1);

    release();
    await expect(run).rejects.toThrow("cancelled after release");
    expect(command.isExecuting).toBe(false);
    expect(command.canExecute()).toBe(true);
    expect(flags).toEqual([true, false]);
  });
});

// ---------------------------------------------------------------------------
// CMD-023
// ---------------------------------------------------------------------------

describe("CMD-023", () => {
  it("a failing start observer does not cancel the run", async () => {
    let calls = 0;
    const cmd = AsyncRelayCommand.builder()
      .task(() => {
        calls += 1;
        return Promise.resolve();
      })
      .build();
    let failing = true;
    const notified: boolean[] = [];
    cmd.canExecuteChanged.subscribe(() => {
      if (failing) {
        failing = false;
        throw new Error("start observer failed");
      }
    });
    cmd.canExecuteChanged.subscribe(() => notified.push(cmd.isExecuting));

    const unhandled = await withUnhandledErrors(async () => {
      await cmd.executeAsync();
    });

    expect(calls).toBe(1);
    expect(cmd.isExecuting).toBe(false);
    expect(notified).toEqual([true, false]);
    expect(unhandled).toHaveLength(1);
  });
});

// ---------------------------------------------------------------------------
// CMD-025
// ---------------------------------------------------------------------------

describe("CMD-025", () => {
  it("disposing an idle concrete command notifies CanExecuteChanged once, reading it inert", () => {
    const relay = RelayCommand.builder().build();
    const parameterized = RelayCommandOf.builder<number>().build();
    const asyncCommand = AsyncRelayCommand.builder().build();
    const seen: string[] = [];
    relay.canExecuteChanged.subscribe(() => seen.push(`relay:${relay.canExecute()}`));
    parameterized.canExecuteChanged.subscribe(() => seen.push(`of:${parameterized.canExecute(0)}`));
    asyncCommand.canExecuteChanged.subscribe(() => seen.push(`async:${asyncCommand.canExecute()}`));

    for (const command of [relay, parameterized, asyncCommand]) {
      command.dispose();
      command.dispose();
    }

    expect(seen).toEqual(["relay:false", "of:false", "async:false"]);
  });

  it("disposing an in-flight async command notifies once after its start and not when the cancelled run ends", async () => {
    let started!: () => void;
    const startedSeen = new Promise<void>((resolve) => {
      started = resolve;
    });
    const command = AsyncRelayCommand.builder()
      .task(async (signal) => {
        started();
        await new Promise<void>((_, reject) => {
          signal.addEventListener("abort", () => reject(new DOMException("cancelled", "AbortError")));
        });
      })
      .build();
    const seen: boolean[] = [];
    command.canExecuteChanged.subscribe(() => seen.push(command.canExecute()));
    const run = command.executeAsync();
    await startedSeen;

    command.dispose();
    command.dispose();
    // Start notification, then the one disposal notification, before the run ends.
    expect(seen).toEqual([false, false]);

    await run;
    expect(seen).toEqual([false, false]);
  });
});

// ---------------------------------------------------------------------------
// CMD-027
// ---------------------------------------------------------------------------

describe("CMD-027", () => {
  it("a reason function gates CanExecute and reports the reason", () => {
    let reason: string | null = "busy";
    const task = vi.fn();
    const cmd = RelayCommand.builder()
      .task(task)
      .blockedReason(() => reason)
      .build();
    const notified = vi.fn();
    cmd.canExecuteChanged.subscribe(notified);

    expect(cmd.canExecute()).toBe(false);
    expect(cmd.blockedReason()).toBe("busy");
    cmd.execute();
    expect(task).not.toHaveBeenCalled();

    reason = null;
    cmd.raiseCanExecuteChanged();
    expect(notified).toHaveBeenCalledTimes(1);
    expect(cmd.canExecute()).toBe(true);
    expect(cmd.blockedReason()).toBeNull();
  });

  it("a false predicate blocks CanExecute, and a null reason reports nothing", () => {
    const cmd = RelayCommand.builder()
      .predicate(() => false)
      .blockedReason(() => null)
      .build();
    expect(cmd.canExecute()).toBe(false);
    expect(cmd.blockedReason()).toBeNull();
  });

  it("the parameterized form passes the parameter to the reason function", () => {
    const seen: number[] = [];
    const cmd = RelayCommandOf.builder<number>()
      .blockedReason((n) => {
        seen.push(n);
        return n > 5 ? "too large" : null;
      })
      .build();
    expect(cmd.canExecute(3)).toBe(true);
    expect(cmd.canExecute(9)).toBe(false);
    expect(cmd.blockedReason(9)).toBe("too large");
    expect(seen).toEqual([3, 9, 9]);
  });
});

// ---------------------------------------------------------------------------
// CMD-028
// ---------------------------------------------------------------------------

describe("CMD-028", () => {
  it("a disposed command reports no reason and does not call the function", () => {
    const reason = vi.fn(() => "busy");
    const cmd = RelayCommand.builder().blockedReason(reason).build();

    cmd.dispose();

    expect(cmd.blockedReason()).toBeNull();
    expect(cmd.canExecute()).toBe(false);
    expect(reason).not.toHaveBeenCalled();
  });

  it("an in-flight async command reports no reason, although its reason function returns text", async () => {
    // Null until the body starts, because a non-null reason at admission refuses the run.
    // The body sets the flag once it waits for the release, and the function reads it.
    let waiting = false;
    const reasonOf = (): string | null => (waiting ? "busy" : null);
    let started!: () => void;
    const startedSeen = new Promise<void>((resolve) => {
      started = resolve;
    });
    let release!: () => void;
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    const cmd = AsyncRelayCommand.builder()
      .task(async () => {
        started();
        waiting = true;
        await released;
      })
      .blockedReason(reasonOf)
      .build();
    const run = cmd.executeAsync();
    await startedSeen;

    expect(reasonOf(), "the reason function itself reports text").toBe("busy");
    expect(cmd.isExecuting).toBe(true);
    expect(cmd.blockedReason(), "an in-flight command reports no reason").toBeNull();

    release();
    await run;
    expect(cmd.isExecuting).toBe(false);
    expect(cmd.blockedReason(), "a completed command reports its reason again").toBe("busy");
  });
});

// ---------------------------------------------------------------------------
// CMD-029 and CMD-030: the settlement awaitable (spec 04 §10.7, ADR-0468)
// ---------------------------------------------------------------------------

describe("CMD-029", () => {
  it("the wait completes after the cancelled run has settled", async () => {
    const log: string[] = [];
    let release!: () => void;
    const released = new Promise<void>((resolve) => {
      release = resolve;
    });
    const command = AsyncRelayCommand.builder()
      .task(async (signal) => {
        await new Promise<void>((resolve) => {
          signal.addEventListener("abort", () => resolve());
        });
        await released;
        log.push("handler finished");
        throw signal.reason;
      })
      .build();
    command.canExecuteChanged.subscribe(() => log.push(command.isExecuting ? "started" : "completed"));
    command.execute();

    command.cancel();
    const waited = command.whenIdle().then(() => log.push(`idle, executing=${String(command.isExecuting)}`));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(command.isExecuting).toBe(true);
    expect(log).toEqual(["started"]);

    release();
    await waited;
    expect(log).toEqual(["started", "handler finished", "completed", "idle, executing=false"]);
  });
});

describe("CMD-030", () => {
  it("the wait completes at once on an idle command, also after disposal", async () => {
    const fresh = AsyncRelayCommand.builder().task(() => Promise.resolve()).build();
    const used = AsyncRelayCommand.builder().task(() => Promise.resolve()).build();
    await used.executeAsync();
    for (const command of [fresh, used]) {
      let notifications = 0;
      command.canExecuteChanged.subscribe(() => (notifications += 1));
      const completesAtOnce = async (): Promise<boolean> => {
        let completed = false;
        void command.whenIdle().then(() => (completed = true));
        await Promise.resolve(); // one microtask: the promise was already resolved
        return completed;
      };

      expect(await completesAtOnce()).toBe(true);
      expect(notifications).toBe(0);

      command.dispose();
      expect(notifications).toBe(1); // the one disposal notification
      expect(await completesAtOnce()).toBe(true);
      expect(notifications).toBe(1);
    }
  });
});
