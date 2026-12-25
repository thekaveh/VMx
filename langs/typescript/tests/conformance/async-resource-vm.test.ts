import { describe, expect, it } from "vitest";
import {
  AsyncResourceRetention,
  AsyncResourceStatus,
  asyncResourceValueOr,
  AsyncResourceVM,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  MessageHub,
  NullDispatcher,
  PropertyChangedMessage,
  ViewModelType,
  type AsyncResourceState,
  type IMessage,
} from "../../src/index.js";

interface Deferred<T> {
  readonly promise: Promise<T>;
  resolve(value: T): void;
  reject(error: unknown): void;
}

function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function abortError(): DOMException {
  return new DOMException("cancelled", "AbortError");
}

function hasValue<T>(state: AsyncResourceState<T>): boolean {
  return "value" in state;
}

class CallbackMessageHub extends MessageHub {
  constructor(private readonly beforeSend: (message: IMessage) => void) {
    super({ developmentDiagnostics: false });
  }

  override send(message: IMessage): void {
    this.beforeSend(message);
    super.send(message);
  }
}

async function flush(): Promise<void> {
  await new Promise<void>((resolve) => setTimeout(resolve, 0));
}

function expectCommands(
  vm: AsyncResourceVM<number>,
  expected: { readonly load: boolean; readonly reload: boolean; readonly cancel: boolean },
): void {
  expect(vm.loadCommand.canExecute()).toBe(expected.load);
  expect(vm.reloadCommand.canExecute()).toBe(expected.reload);
  expect(vm.cancelCommand.canExecute()).toBe(expected.cancel);
}

describe("AsyncResourceVM conformance", () => {
  describe("ARES-001", () => {
    it("keeps the construction hint", () => {
      const hub = new MessageHub();
      const loader = () => Promise.resolve(1);
      const plain = new AsyncResourceVM<number>({
        name: "plain",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader,
      });
      const hinted = new AsyncResourceVM<number>({
        name: "hinted",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader,
        hint: "Orders",
      });

      expect(plain.hint).toBe("");
      expect(hinted.hint).toBe("Orders");
    });

    it("starts idle without invoking the loader and exposes exact command eligibility", () => {
      const hub = new MessageHub();
      const stateNotifications: string[] = [];
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.propertyName === "state") {
          stateNotifications.push(message.propertyName);
        }
      });
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(1);
        },
      });

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(Object.isFrozen(vm.state)).toBe(true);
      expect(calls).toBe(0);
      expect(stateNotifications).toEqual([]);
      expect(vm.loadCommand.canExecute()).toBe(true);
      expect(vm.reloadCommand.canExecute()).toBe(false);
      expect(vm.cancelCommand.canExecute()).toBe(false);
    });
  });

  describe("ARES-002", () => {
    it("publishes one ordinary state pair for loading and ready", async () => {
      const hub = new MessageHub();
      const result = deferred<number>();
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => result.promise,
      });
      const local: string[] = [];
      const shared: string[] = [];
      vm.propertyChanged.subscribe((name) => local.push(name));
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.sender === vm) {
          shared.push(message.propertyName);
        }
      });

      const load = vm.load();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      result.resolve(42);
      await load;

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 42 });
      expect(local).toEqual(["state", "state"]);
      expect(shared).toEqual(local);
      expect(vm.loadCommand.canExecute()).toBe(false);
      expect(vm.reloadCommand.canExecute()).toBe(true);
      expect(vm.cancelCommand.canExecute()).toBe(false);
    });
  });

  describe("ARES-003", () => {
    it("treats a loader result that is not a promise as a failure", async () => {
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: (() => undefined) as unknown as () => Promise<number>,
      });
      vm.construct();

      await vm.load();

      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      vm.dispose();
    });

    it("adopts a non-native thenable and fails a thenable whose then throws", async () => {
      const make = (loader: () => PromiseLike<number>) =>
        new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          loader: loader as unknown as () => Promise<number>,
        });
      const adopted = make(() => ({
        then(resolve?: ((value: number) => unknown) | null) {
          resolve?.(7);
          return undefined as unknown as PromiseLike<never>;
        },
      }));
      adopted.construct();
      await adopted.load();
      expect(adopted.state.status).toBe(AsyncResourceStatus.Ready);
      adopted.dispose();

      const throwing = make(() => ({
        then(): PromiseLike<never> {
          throw new Error("boom");
        },
      }));
      throwing.construct();
      await throwing.load();
      expect(throwing.state.status).toBe(AsyncResourceStatus.Error);
      throwing.dispose();
    });

    it("routes fire-and-forget loader failure only into error state", async () => {
      const failure = new Error("offline");
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => Promise.reject(failure),
      });
      const commandErrors: unknown[] = [];
      vm.loadCommand.errors.subscribe((error) => commandErrors.push(error));

      vm.loadCommand.execute();
      await flush();

      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      if (vm.state.status !== AsyncResourceStatus.Error) throw new Error("expected error");
      expect(vm.state.error).toBe(failure);
      expect(hasValue(vm.state)).toBe(false);
      expect(commandErrors).toEqual([]);
      expect(vm.reloadCommand.canExecute()).toBe(true);
    });
  });

  describe("ARES-004", () => {
    it("retries from error and replaces it with ready", async () => {
      const failure = new Error("first");
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          attempt += 1;
          if (attempt === 1) return Promise.reject(failure);
          return Promise.resolve(7);
        },
      });

      await vm.load();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      const reload = vm.reload();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      await reload;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 7 });
      expect("error" in vm.state).toBe(false);
    });
  });

  describe("ARES-005", () => {
    it("cancels an initial load back to idle without an error", async () => {
      let observedAbort = false;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: (signal) => new Promise<number>((_resolve, reject) => {
          signal.addEventListener("abort", () => {
            observedAbort = true;
            reject(abortError());
          }, { once: true });
        }),
      });
      const commandErrors: unknown[] = [];
      vm.loadCommand.errors.subscribe((error) => commandErrors.push(error));

      const load = vm.load();
      expect(vm.cancelCommand.canExecute()).toBe(true);
      vm.cancelCommand.execute();
      await load;

      expect(observedAbort).toBe(true);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(commandErrors).toEqual([]);
      vm.cancel();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    });

    it("cancels a command-started load without emitting a command error", async () => {
      let observedAbort = false;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: (signal) => new Promise<number>((_resolve, reject) => {
          signal.addEventListener("abort", () => {
            observedAbort = true;
            reject(abortError());
          }, { once: true });
        }),
      });
      const commandErrors: unknown[] = [];
      vm.loadCommand.errors.subscribe((error) => commandErrors.push(error));

      vm.loadCommand.execute();
      await flush();
      expect(vm.state.status).toBe(AsyncResourceStatus.Loading);
      vm.cancelCommand.execute();
      await flush();
      await flush();

      expect(observedAbort).toBe(true);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(commandErrors).toEqual([]);
    });
  });

  describe("ARES-006", () => {
    it("retains a ready value through reload cancellation and later failure", async () => {
      const second = deferred<number>();
      const failure = new Error("refresh failed");
      let attempt = 0;
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        cleanupValue: (value) => cleaned.push(value),
        loader: async () => {
          attempt += 1;
          if (attempt === 1) return 3;
          if (attempt === 2) return second.promise;
          throw failure;
        },
      });

      await vm.load();
      const reload = vm.reload();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading, value: 3 });
      vm.cancel();
      await reload;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 3 });
      expect(cleaned).toEqual([]);

      await vm.reload();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      if (vm.state.status !== AsyncResourceStatus.Error) throw new Error("expected error");
      expect(vm.state.value).toBe(3);
      expect(vm.state.error).toBe(failure);
    });
  });

  describe("ARES-007", () => {
    it("discards and cleans the previous value before loading is observed", async () => {
      const second = deferred<number>();
      const failure = new Error("still offline");
      let attempt = 0;
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: async () => {
          attempt += 1;
          if (attempt === 1) return 5;
          if (attempt === 2) return second.promise;
          throw failure;
        },
      });

      await vm.load();
      const cleanedWhenLoading: number[][] = [];
      vm.propertyChanged.subscribe((name) => {
        if (name === "state" && vm.state.status === AsyncResourceStatus.Loading) {
          cleanedWhenLoading.push([...cleaned]);
        }
      });
      const reload = vm.reload();
      expect(cleanedWhenLoading).toEqual([[5]]);
      expect(cleaned).toEqual([5]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      vm.cancel();
      await reload;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });

      await vm.load();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      expect(hasValue(vm.state)).toBe(false);
    });
  });

  describe("ARES-008", () => {
    it("admits only the latest overlapping completion", async () => {
      const first = deferred<number>();
      const second = deferred<number>();
      const signals: AbortSignal[] = [];
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: (signal) => {
          signals.push(signal);
          attempt += 1;
          return attempt === 1 ? first.promise : second.promise;
        },
      });

      const notifications: string[] = [];
      vm.propertyChanged.subscribe((name) => notifications.push(`prop:${name}`));
      for (const [label, command] of [
        ["load", vm.loadCommand],
        ["reload", vm.reloadCommand],
        ["cancel", vm.cancelCommand],
      ] as const) {
        command.canExecuteChanged.subscribe(() => notifications.push(`cmd:${label}`));
      }

      const older = vm.load();
      const newer = vm.reload();
      expect(signals[0]?.aborted).toBe(true);
      expect(signals[1]?.aborted).toBe(false);
      const beforeOlder = notifications.length;
      first.resolve(1);
      await older;
      await flush();
      // The older completion causes no state or command notification.
      expect(notifications.length).toBe(beforeOlder);
      expect(vm.state.status).toBe(AsyncResourceStatus.Loading);
      second.resolve(2);
      await newer;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
    });

    it("ignores an older failure settling after the newer success", async () => {
      const first = deferred<number>();
      const second = deferred<number>();
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          attempt += 1;
          return attempt === 1 ? first.promise : second.promise;
        },
      });
      const notifications: string[] = [];
      vm.propertyChanged.subscribe((name) => notifications.push(`prop:${name}`));
      for (const command of [vm.loadCommand, vm.reloadCommand, vm.cancelCommand]) {
        command.canExecuteChanged.subscribe(() => notifications.push("cmd"));
      }

      const older = vm.load();
      const newer = vm.reload();
      second.resolve(2);
      await newer;
      await flush();
      const afterNewer = notifications.length;
      first.reject(new Error("older failure"));
      await older;
      await flush();

      expect(notifications.length).toBe(afterNewer);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
    });
  });

  describe("ARES-009", () => {
    it("cleans a stale success once without notifying state", async () => {
      const first = deferred<number>();
      const second = deferred<number>();
      const cleaned: number[] = [];
      const changes: string[] = [];
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => {
          attempt += 1;
          return attempt === 1 ? first.promise : second.promise;
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));

      const older = vm.load();
      const newer = vm.reload();
      second.resolve(2);
      await newer;
      const countAfterCurrent = changes.length;
      first.resolve(1);
      await older;

      expect(cleaned).toEqual([1]);
      expect(changes).toHaveLength(countAfterCurrent);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
    });
  });

  describe("ARES-010", () => {
    it("cleans replaced and terminal accepted ownership exactly once", async () => {
      const cleaned: number[] = [];
      let value = 1;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        cleanupValue: (owned) => cleaned.push(owned),
        loader: () => Promise.resolve(value++),
      });

      await vm.load();
      await vm.reload();
      expect(cleaned).toEqual([1]);
      vm.dispose();
      vm.dispose();
      expect(cleaned).toEqual([1, 2]);
    });

    it("without cleanup never implicitly disposes a value", async () => {
      class Owned {
        disposeCount = 0;
        constructor(readonly id: number) {}
        dispose(): void {
          this.disposeCount += 1;
        }
      }
      const produced: Owned[] = [];
      const vm = new AsyncResourceVM<Owned>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        loader: () => {
          const owned = new Owned(produced.length + 1);
          produced.push(owned);
          return Promise.resolve(owned);
        },
      });

      await vm.load();
      await vm.reload();
      vm.dispose();
      vm.dispose();

      expect(produced).toHaveLength(2);
      expect(produced.map((o) => o.disposeCount)).toEqual([0, 0]);
    });
  });

  it("suppresses a replaced-value completion when cleanup starts a newer reload", async () => {
    let nextValue = 0;
    let reentered = false;
    let reentrantReload = Promise.resolve();
    const changes: string[] = [];
    let vm!: AsyncResourceVM<number>;
    vm = new AsyncResourceVM<number>({
      name: "resource",
      hub: new MessageHub(),
      dispatcher: NullDispatcher.INSTANCE,
      retention: AsyncResourceRetention.RetainPrevious,
      loader: () => Promise.resolve(++nextValue),
      cleanupValue: (value) => {
        if (value === 1 && !reentered) {
          reentered = true;
          reentrantReload = vm.reload();
        }
      },
    });
    vm.propertyChanged.subscribe((name) => changes.push(name));

    await vm.load();
    changes.length = 0;
    await vm.reload();
    await reentrantReload;

    expect(changes).toEqual(["state", "state", "state"]);
    expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 3 });
    expect(nextValue).toBe(3);
  });

  it("abandons a discarded-value reload when cleanup starts a newer reload", async () => {
    let nextValue = 0;
    let reentered = false;
    let reentrantReload = Promise.resolve();
    const changes: string[] = [];
    let vm!: AsyncResourceVM<number>;
    vm = new AsyncResourceVM<number>({
      name: "resource",
      hub: new MessageHub(),
      dispatcher: NullDispatcher.INSTANCE,
      loader: () => Promise.resolve(++nextValue),
      cleanupValue: (value) => {
        if (value === 1 && !reentered) {
          reentered = true;
          reentrantReload = vm.reload();
        }
      },
    });
    vm.propertyChanged.subscribe((name) => changes.push(name));

    await vm.load();
    changes.length = 0;
    await vm.reload();
    await reentrantReload;

    expect(changes).toEqual(["state", "state"]);
    expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
    expect(nextValue).toBe(2);
  });

  describe("ARES-011", () => {
    it("disposal cancels and makes late completion and intents inert", async () => {
      const late = deferred<number>();
      const cleaned: number[] = [];
      const changes: string[] = [];
      let signal: AbortSignal | undefined;
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: (currentSignal) => {
          calls += 1;
          signal = currentSignal;
          return late.promise;
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));

      const load = vm.load();
      vm.dispose();
      vm.dispose();
      const countAtDispose = changes.length;
      expect(signal?.aborted).toBe(true);
      expect(vm.loadCommand.canExecute()).toBe(false);
      expect(vm.reloadCommand.canExecute()).toBe(false);
      expect(vm.cancelCommand.canExecute()).toBe(false);

      late.resolve(9);
      await load;
      await vm.load();
      await vm.reload();
      vm.cancel();

      expect(cleaned).toEqual([9]);
      expect(changes).toHaveLength(countAtDispose);
      expect(calls).toBe(1);
    });

    it("finishes cleanup and makes intents inert after a reentrant disposal fault", async () => {
      const disposalError = new Error("disposed publication failed");
      const cleaned: number[] = [];
      let calls = 0;
      let vm!: AsyncResourceVM<number>;
      const hub = new CallbackMessageHub((message) => {
        if (
          message instanceof ConstructionStatusChangedMessage
          && message.status === ConstructionStatus.Disposed
        ) {
          vm.dispose();
          throw disposalError;
        }
      });
      vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => Promise.resolve(++calls),
      });
      await vm.load();

      let thrown: unknown;
      try {
        vm.dispose();
      } catch (error) {
        thrown = error;
      }

      expect(thrown).toBe(disposalError);
      expect(cleaned).toEqual([1]);
      expect(vm.loadCommand.canExecute()).toBe(false);
      expect(vm.reloadCommand.canExecute()).toBe(false);
      expect(vm.cancelCommand.canExecute()).toBe(false);
      await vm.load();
      await vm.reload();
      vm.cancel();
      vm.dispose();
      expect(calls).toBe(1);
      expect(cleaned).toEqual([1]);
    });

    it("load from a Disposed observer starts no loader and keeps the stable state", async () => {
      let calls = 0;
      let vm!: AsyncResourceVM<number>;
      const pending: Promise<void>[] = [];
      const hub = new CallbackMessageHub((message) => {
        if (
          message instanceof ConstructionStatusChangedMessage
          && message.status === ConstructionStatus.Disposed
        ) {
          pending.push(vm.load());
        }
      });
      vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(calls);
        },
      });

      vm.dispose();
      await Promise.all(pending);
      await flush();

      expect(calls).toBe(0);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    });

    it("reload from a Disposed observer starts no loader and cleans the held value once", async () => {
      const cleaned: number[] = [];
      let calls = 0;
      let vm!: AsyncResourceVM<number>;
      const hub = new CallbackMessageHub((message) => {
        if (
          message instanceof ConstructionStatusChangedMessage
          && message.status === ConstructionStatus.Disposed
        ) {
          void vm.reload();
        }
      });
      vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => {
          calls += 1;
          return Promise.resolve(calls);
        },
      });
      await vm.load();

      vm.dispose();
      await flush();

      expect(calls).toBe(1);
      expect(cleaned).toEqual([1]);
    });

    it("loadCommand execute from a Disposed observer starts no loader", async () => {
      let calls = 0;
      let vm!: AsyncResourceVM<number>;
      const hub = new CallbackMessageHub((message) => {
        if (
          message instanceof ConstructionStatusChangedMessage
          && message.status === ConstructionStatus.Disposed
        ) {
          vm.loadCommand.execute();
        }
      });
      vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(calls);
        },
      });

      vm.dispose();
      await flush();

      expect(calls).toBe(0);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    });
  });

  describe("ARES-012", () => {
    const signals = [
      ["DOMException AbortError", () => abortError()],
      ["Error named AbortError", () => Object.assign(new Error("cancelled"), { name: "AbortError" })],
    ] as const;

    function expectEligibility(
      vm: AsyncResourceVM<number>,
      load: boolean,
      reload: boolean,
      cancel: boolean,
    ): void {
      expect(vm.loadCommand.canExecute()).toBe(load);
      expect(vm.reloadCommand.canExecute()).toBe(reload);
      expect(vm.cancelCommand.canExecute()).toBe(cancel);
    }

    describe.each(signals)("with a %s", (_label, makeSignal) => {
      it.each(["direct", "command"] as const)(
        "restores Idle when the %s initial load cancels itself",
        async (entry) => {
          const result = deferred<number>();
          let signal: AbortSignal | undefined;
          const vm = new AsyncResourceVM<number>({
            name: "resource",
            hub: new MessageHub(),
            dispatcher: NullDispatcher.INSTANCE,
            loader: (current) => {
              signal = current;
              return result.promise;
            },
          });
          const commandErrors: unknown[] = [];
          vm.loadCommand.errors.subscribe((error) => commandErrors.push(error));

          const load = entry === "direct" ? vm.load() : vm.loadCommand.executeAsync();
          expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
          result.reject(makeSignal());
          await expect(load).resolves.toBeUndefined();

          expect(signal?.aborted).toBe(false);
          expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
          expect(commandErrors).toEqual([]);
          expectEligibility(vm, true, false, false);
        },
      );

      it("restores Idle and keeps the discarded value cleaned once on a discard reload", async () => {
        const second = deferred<number>();
        const cleaned: number[] = [];
        let attempt = 0;
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          cleanupValue: (value) => cleaned.push(value),
          loader: () => {
            attempt += 1;
            return attempt === 1 ? Promise.resolve(5) : second.promise;
          },
        });
        const commandErrors: unknown[] = [];
        vm.reloadCommand.errors.subscribe((error) => commandErrors.push(error));
        await vm.load();

        const reload = vm.reloadCommand.executeAsync();
        expect(cleaned).toEqual([5]);
        second.reject(makeSignal());
        await expect(reload).resolves.toBeUndefined();

        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
        expect(cleaned).toEqual([5]);
        expect(commandErrors).toEqual([]);
        expectEligibility(vm, true, false, false);
      });

      it("restores the retained Ready value without cleaning it", async () => {
        const second = deferred<number>();
        const cleaned: number[] = [];
        let attempt = 0;
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention: AsyncResourceRetention.RetainPrevious,
          cleanupValue: (value) => cleaned.push(value),
          loader: () => {
            attempt += 1;
            return attempt === 1 ? Promise.resolve(3) : second.promise;
          },
        });
        const commandErrors: unknown[] = [];
        vm.reloadCommand.errors.subscribe((error) => commandErrors.push(error));
        await vm.load();

        const reload = vm.reload();
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading, value: 3 });
        second.reject(makeSignal());
        await expect(reload).resolves.toBeUndefined();

        expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 3 });
        expect(cleaned).toEqual([]);
        expect(commandErrors).toEqual([]);
        expectEligibility(vm, false, true, false);
      });

      it("ignores a superseded loader's cancellation", async () => {
        const first = deferred<number>();
        const second = deferred<number>();
        let attempt = 0;
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          loader: () => {
            attempt += 1;
            return attempt === 1 ? first.promise : second.promise;
          },
        });
        const notifications: string[] = [];
        vm.propertyChanged.subscribe((name) => notifications.push(`prop:${name}`));
        for (const command of [vm.loadCommand, vm.reloadCommand, vm.cancelCommand]) {
          command.canExecuteChanged.subscribe(() => notifications.push("cmd"));
        }

        const older = vm.load();
        const newer = vm.reload();
        const beforeOlder = notifications.length;
        first.reject(makeSignal());
        await older;
        await flush();

        expect(notifications.length).toBe(beforeOlder);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
        expectEligibility(vm, false, true, true);
        second.resolve(2);
        await newer;
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
      });
    });
  });

  it("rolls back a failed loading publication before invoking the loader", async () => {
    const startError = new Error("loading publication failed");
    const rollbackError = new Error("rollback publication failed");
    let statePublications = 0;
    let loaderCalls = 0;
    const hub = new CallbackMessageHub((message) => {
      if (message instanceof PropertyChangedMessage && message.propertyName === "state") {
        statePublications += 1;
        throw statePublications === 1 ? startError : rollbackError;
      }
    });
    const vm = new AsyncResourceVM<number>({
      name: "resource",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      loader: () => Promise.resolve(++loaderCalls),
    });
    const commandNotifications = { load: 0, reload: 0, cancel: 0 };
    vm.loadCommand.canExecuteChanged.subscribe(() => { commandNotifications.load += 1; });
    vm.reloadCommand.canExecuteChanged.subscribe(() => { commandNotifications.reload += 1; });
    vm.cancelCommand.canExecuteChanged.subscribe(() => { commandNotifications.cancel += 1; });

    let thrown: unknown;
    try {
      await vm.load();
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBe(startError);
    expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    expect(loaderCalls).toBe(0);
    expect(vm.loadCommand.canExecute()).toBe(true);
    expect(vm.reloadCommand.canExecute()).toBe(false);
    expect(vm.cancelCommand.canExecute()).toBe(false);
    expect(commandNotifications).toEqual({ load: 2, reload: 2, cancel: 2 });
  });

  it("does not let an older publication rollback clobber a reentrant reload", async () => {
    const startError = new Error("older loading publication failed");
    let reentered = false;
    let loaderCalls = 0;
    let reload = Promise.resolve();
    let vm!: AsyncResourceVM<number>;
    const hub = new CallbackMessageHub((message) => {
      if (
        !reentered
        && message instanceof PropertyChangedMessage
        && message.propertyName === "state"
      ) {
        reentered = true;
        reload = vm.reload();
        throw startError;
      }
    });
    vm = new AsyncResourceVM<number>({
      name: "resource",
      hub,
      dispatcher: NullDispatcher.INSTANCE,
      loader: () => Promise.resolve(++loaderCalls),
    });

    let thrown: unknown;
    try {
      await vm.load();
    } catch (error) {
      thrown = error;
    }
    await reload;

    expect(thrown).toBe(startError);
    expect(loaderCalls).toBe(1);
    expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });
  });

  it.each(["direct", "command"] as const)(
    "keeps %s cancellation nonthrowing when rollback publication fails",
    async (entry) => {
      const cleaned: number[] = [];
      let statePublications = 0;
      const hub = new CallbackMessageHub((message) => {
        if (message instanceof PropertyChangedMessage && message.propertyName === "state") {
          statePublications += 1;
          if (statePublications === 2) throw new Error("cancel rollback publication");
        }
      });
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: (signal) => new Promise<number>((resolve) => {
          signal.addEventListener("abort", () => resolve(42), { once: true });
        }),
      });
      const load = vm.load();

      if (entry === "direct") {
        expect(() => vm.cancel()).not.toThrow();
      } else {
        expect(() => vm.cancelCommand.execute()).not.toThrow();
      }
      await load;

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(cleaned).toEqual([42]);
      expect(vm.loadCommand.canExecute()).toBe(true);
      expect(vm.reloadCommand.canExecute()).toBe(false);
      expect(vm.cancelCommand.canExecute()).toBe(false);
    },
  );

  it.each(["direct", "command"] as const)(
    "keeps a pre-aborted %s load completely silent",
    async (entry) => {
      const controller = new AbortController();
      controller.abort();
      let loaderCalls = 0;
      const changes: string[] = [];
      const shared: string[] = [];
      const hub = new MessageHub();
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          loaderCalls += 1;
          return Promise.resolve(1);
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.sender === vm) {
          shared.push(message.propertyName);
        }
      });

      if (entry === "direct") {
        await vm.load(controller.signal);
      } else {
        await vm.loadCommand.executeAsync(controller.signal);
      }

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(loaderCalls).toBe(0);
      expect(changes).toEqual([]);
      expect(shared).toEqual([]);
    },
  );

  describe("ARES-013", () => {
    it("restores Error when a discard retry from a value-less Error is cancelled", async () => {
      const second = deferred<number>();
      let attempt = 0;
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: async () => {
          attempt += 1;
          if (attempt === 1) throw new Error("offline");
          return second.promise;
        },
      });

      await vm.load();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      const published: AsyncResourceState<number>[] = [];
      const reloadErrors: unknown[] = [];
      vm.propertyChanged.subscribe((name) => {
        if (name === "state") published.push(vm.state);
      });
      vm.reloadCommand.errors.subscribe((error) => reloadErrors.push(error));
      vm.reloadCommand.execute();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      vm.cancel();
      await flush();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      expect(hasValue(vm.state)).toBe(false);
      expect(cleaned).toEqual([]);
      expect(published.map((state) => state.status)).not.toContain(AsyncResourceStatus.Idle);
      const last = published[published.length - 1];
      if (last === undefined) throw new Error("expected a published state");
      expect(last.status).toBe(AsyncResourceStatus.Error);
      expect(hasValue(last)).toBe(false);
      expect(reloadErrors).toEqual([]);
    });
  });

  describe("ARES-014", () => {
    it("loads from Idle as load does", async () => {
      const result = deferred<number>();
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return result.promise;
        },
      });

      const refresh = vm.refresh();
      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      result.resolve(1);
      await refresh;

      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("reloads once from Ready and once from Error", async () => {
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          attempt += 1;
          if (attempt === 2) return Promise.reject(new Error("second"));
          return Promise.resolve(attempt);
        },
      });

      await vm.load();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });

      await vm.refresh();
      expect(attempt).toBe(2);
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);
      expectCommands(vm, { load: false, reload: true, cancel: false });

      const retry = vm.refresh();
      expect(attempt).toBe(3);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      await retry;
      expect(attempt).toBe(3);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 3 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("reloads from Loading, and only the newer completion settles the state", async () => {
      const first = deferred<number>();
      const second = deferred<number>();
      const signals: AbortSignal[] = [];
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => cleaned.push(value),
        loader: (signal) => {
          signals.push(signal);
          return signals.length === 1 ? first.promise : second.promise;
        },
      });

      const older = vm.load();
      const newer = vm.refresh();
      expect(signals[0]?.aborted).toBe(true);
      expect(signals[1]?.aborted).toBe(false);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });

      first.resolve(1);
      await older;
      await flush();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      expect(cleaned).toEqual([1]);
      expectCommands(vm, { load: false, reload: true, cancel: true });

      second.resolve(2);
      await newer;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
      expect(cleaned).toEqual([1]);
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("is a silent no-op after disposal", async () => {
      let calls = 0;
      const hub = new MessageHub();
      const changes: string[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(1);
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.sender === vm) {
          changes.push(`shared:${message.propertyName}`);
        }
      });
      vm.dispose();
      const beforeCall = changes.length;

      await vm.refresh();

      expect(calls).toBe(0);
      expect(changes.length).toBe(beforeCall);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    });
  });

  describe("ARES-015", () => {
    it("loads from Idle as load does", async () => {
      const result = deferred<number>();
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return result.promise;
        },
      });

      const ensure = vm.ensureLoaded();
      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      result.resolve(5);
      await ensure;

      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 5 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("retries once from Error", async () => {
      let attempt = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          attempt += 1;
          if (attempt === 1) return Promise.reject(new Error("offline"));
          return Promise.resolve(attempt);
        },
      });

      await vm.load();
      expect(vm.state.status).toBe(AsyncResourceStatus.Error);

      const retry = vm.ensureLoaded();
      expect(attempt).toBe(2);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      await retry;
      expect(attempt).toBe(2);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("starts nothing from Ready and publishes nothing", async () => {
      let calls = 0;
      const hub = new MessageHub();
      const changes: string[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(1);
        },
      });
      await vm.load();
      vm.propertyChanged.subscribe((name) => changes.push(`prop:${name}`));
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.sender === vm) {
          changes.push(`shared:${message.propertyName}`);
        }
      });
      for (const command of [vm.loadCommand, vm.reloadCommand, vm.cancelCommand]) {
        command.canExecuteChanged.subscribe(() => changes.push("cmd"));
      }

      await vm.ensureLoaded();

      expect(calls).toBe(1);
      expect(changes).toEqual([]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("starts nothing while Loading and completes before that operation settles", async () => {
      const result = deferred<number>();
      let calls = 0;
      const signals: AbortSignal[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: (signal) => {
          calls += 1;
          signals.push(signal);
          return result.promise;
        },
      });
      const load = vm.load();
      let loadSettled = false;
      void load.then(() => {
        loadSettled = true;
      });

      await vm.ensureLoaded();

      expect(calls).toBe(1);
      expect(signals[0]?.aborted).toBe(false);
      expect(loadSettled).toBe(false);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      expectCommands(vm, { load: false, reload: true, cancel: true });

      result.resolve(9);
      await load;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 9 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("is a silent no-op after disposal", async () => {
      let calls = 0;
      const hub = new MessageHub();
      const changes: string[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(1);
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.sender === vm) {
          changes.push(`shared:${message.propertyName}`);
        }
      });
      vm.dispose();
      const beforeCall = changes.length;

      await vm.ensureLoaded();

      expect(calls).toBe(0);
      expect(changes.length).toBe(beforeCall);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
    });
  });

  describe("ARES-016", () => {
    it("returns Ready to Idle with one State change under each retention policy", async () => {
      for (const retention of [
        AsyncResourceRetention.DiscardPrevious,
        AsyncResourceRetention.RetainPrevious,
      ]) {
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention,
          loader: () => Promise.resolve(7),
        });
        await vm.load();
        const changes: string[] = [];
        vm.propertyChanged.subscribe((name) => changes.push(name));

        vm.reset();

        expect(changes).toEqual(["state"]);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
        expectCommands(vm, { load: true, reload: false, cancel: false });
      }
    });

    it("returns a value-bearing or value-less Error to Idle with one State change", async () => {
      for (const retention of [
        AsyncResourceRetention.DiscardPrevious,
        AsyncResourceRetention.RetainPrevious,
      ]) {
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention,
          loader: () => Promise.reject(new Error("offline")),
        });
        await vm.load();
        expect(vm.state.status).toBe(AsyncResourceStatus.Error);
        expect(hasValue(vm.state)).toBe(false);
        const changes: string[] = [];
        vm.propertyChanged.subscribe((name) => changes.push(name));

        vm.reset();

        expect(changes).toEqual(["state"]);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
        expectCommands(vm, { load: true, reload: false, cancel: false });
      }

      let attempt = 0;
      const retained = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        loader: () => {
          attempt += 1;
          return attempt === 1
            ? Promise.resolve(1)
            : Promise.reject(new Error("offline"));
        },
      });
      await retained.load();
      await retained.reload();
      expect(retained.state.status).toBe(AsyncResourceStatus.Error);
      expect(hasValue(retained.state)).toBe(true);
      const changes: string[] = [];
      retained.propertyChanged.subscribe((name) => changes.push(name));

      retained.reset();

      expect(changes).toEqual(["state"]);
      expect(retained.state).toEqual({ status: AsyncResourceStatus.Idle });
      expectCommands(retained, { load: true, reload: false, cancel: false });
    });

    it("returns Loading to Idle with one State change, cancels its operation and completes the awaited load", async () => {
      for (const retention of [
        AsyncResourceRetention.DiscardPrevious,
        AsyncResourceRetention.RetainPrevious,
      ]) {
        const result = deferred<number>();
        const signals: AbortSignal[] = [];
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention,
          loader: (signal) => {
            signals.push(signal);
            return result.promise;
          },
        });
        const load = vm.load();
        const changes: string[] = [];
        vm.propertyChanged.subscribe((name) => changes.push(name));

        vm.reset();

        expect(changes).toEqual(["state"]);
        expect(signals[0]?.aborted).toBe(true);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
        expectCommands(vm, { load: true, reload: false, cancel: false });

        result.resolve(1);
        await expect(load).resolves.toBeUndefined();
        expect(changes).toEqual(["state"]);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      }
    });

    it("is a silent no-op from Idle and after disposal, and never calls the loader", async () => {
      let calls = 0;
      const changes: string[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => {
          calls += 1;
          return Promise.resolve(calls);
        },
      });
      vm.propertyChanged.subscribe((name) => changes.push(name));

      vm.reset();

      expect(calls).toBe(0);
      expect(changes).toEqual([]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expectCommands(vm, { load: true, reload: false, cancel: false });

      await vm.load();
      changes.length = 0;
      vm.dispose();
      const stateAtDisposal = vm.state;
      const beforeReset = changes.length;

      vm.reset();

      expect(calls).toBe(1);
      expect(changes.length).toBe(beforeReset);
      expect(vm.state).toBe(stateAtDisposal);
    });
  });

  describe("ARES-017", () => {
    it("releases the Ready value exactly once under each retention policy", async () => {
      for (const retention of [
        AsyncResourceRetention.DiscardPrevious,
        AsyncResourceRetention.RetainPrevious,
      ]) {
        const cleaned: number[] = [];
        let next = 0;
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention,
          cleanupValue: (value) => cleaned.push(value),
          loader: () => Promise.resolve(++next),
        });
        await vm.load();

        vm.reset();
        vm.reset();
        vm.dispose();

        expect(cleaned).toEqual([1]);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      }
    });

    it("cleans the retained value and a late completion once each, never installs the late result, and completes the awaited reload", async () => {
      const cleaned: number[] = [];
      const late = deferred<number>();
      let calls = 0;
      const changes: string[] = [];
      const errors: unknown[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => {
          calls += 1;
          if (calls === 1) return Promise.resolve(1);
          if (calls === 2) return Promise.resolve(2);
          return late.promise;
        },
      });
      vm.reloadCommand.errors.subscribe((error) => errors.push(error));
      vm.loadCommand.errors.subscribe((error) => errors.push(error));
      await vm.load();
      await vm.reload();
      expect(cleaned).toEqual([1]);

      const reload = vm.reloadCommand.executeAsync();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading, value: 2 });
      vm.propertyChanged.subscribe((name) => changes.push(name));

      vm.reset();

      expect(cleaned).toEqual([1, 2]);
      expect(changes).toEqual(["state"]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });

      late.resolve(3);
      await expect(reload).resolves.toBeUndefined();
      await flush();

      expect(calls).toBe(3);
      expect(cleaned).toEqual([1, 2, 3]);
      expect(changes).toEqual(["state"]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(errors).toEqual([]);
      expectCommands(vm, { load: true, reload: false, cancel: false });
    });
  });

  describe("ARES-021", () => {
    it("publishes one State change, the load's own, when the cleanup callback starts a load", async () => {
      const release = deferred<number>();
      let calls = 0;
      let stateChanges = 0;
      let changesWhenCleanupReturned = -1;
      let started: Promise<void> | undefined;
      const vm: AsyncResourceVM<number> = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: (value) => {
          if (value !== 1 || started !== undefined) return;
          // The load publishes Loading before its first await, so on one thread the
          // counter already holds that change when the cleanup returns.
          started = vm.load();
          changesWhenCleanupReturned = stateChanges;
        },
        loader: () => {
          calls += 1;
          return calls === 1 ? Promise.resolve(1) : release.promise;
        },
      });
      await vm.load();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });
      vm.propertyChanged.subscribe((name) => {
        if (name === "state") stateChanges += 1;
      });

      vm.reset();

      expect(changesWhenCleanupReturned).toBe(1);
      expect(stateChanges).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });

      release.resolve(2);
      await started;
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 2 });
      vm.dispose();
    });

    it("publishes nothing further when the cleanup callback disposes the resource", async () => {
      let stateChanges = 0;
      let changesWhenCleanupReturned = -1;
      const hub = new MessageHub();
      const vm: AsyncResourceVM<number> = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        cleanupValue: () => {
          vm.dispose();
          changesWhenCleanupReturned = stateChanges;
        },
        loader: () => Promise.resolve(1),
      });
      await vm.load();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 1 });
      // The disposal completes propertyChanged, so only the hub can show a later change.
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage && message.propertyName === "state") {
          stateChanges += 1;
        }
      });

      vm.reset();

      expect(changesWhenCleanupReturned).toBeGreaterThanOrEqual(0);
      expect(stateChanges).toBe(changesWhenCleanupReturned);
      expect(vm.status).toBe(ConstructionStatus.Disposed);
    });
  });

  describe("ARES-018", () => {
    it("starts in Ready with the seed, calls no loader and publishes nothing", () => {
      const hub = new MessageHub();
      const notifications: string[] = [];
      hub.messages.subscribe((message) => {
        if (message instanceof PropertyChangedMessage) notifications.push(message.propertyName);
      });
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub,
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: 5,
        loader: () => {
          calls += 1;
          return Promise.resolve(9);
        },
      });

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 5 });
      expect(Object.isFrozen(vm.state)).toBe(true);
      expect(calls).toBe(0);
      expect(notifications).toEqual([]);
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("installs the value of a reload that succeeds", async () => {
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: 5,
        loader: () => {
          calls += 1;
          return Promise.resolve(9);
        },
      });

      await vm.reload();

      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 9 });
      expectCommands(vm, { load: false, reload: true, cancel: false });
    });

    it("starts nothing on ensureLoaded and reloads on refresh", async () => {
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: 5,
        loader: () => {
          calls += 1;
          return Promise.resolve(9);
        },
      });

      await vm.ensureLoaded();
      expect(calls).toBe(0);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 5 });

      await vm.refresh();
      expect(calls).toBe(1);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 9 });
    });

    it("gives Ready for a null or undefined seed when T admits it", () => {
      const nullSeeded = new AsyncResourceVM<number | null>({
        name: "nullable",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: null,
        loader: () => Promise.resolve(1),
      });
      const undefinedSeeded = new AsyncResourceVM<number | undefined>({
        name: "optional",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: undefined,
        loader: () => Promise.resolve(1),
      });

      expect(nullSeeded.state).toEqual({ status: AsyncResourceStatus.Ready, value: null });
      expect(nullSeeded.loadCommand.canExecute()).toBe(false);
      expect(undefinedSeeded.state).toEqual({
        status: AsyncResourceStatus.Ready,
        value: undefined,
      });
      expect(hasValue(undefinedSeeded.state)).toBe(true);
      expect(undefinedSeeded.loadCommand.canExecute()).toBe(false);
    });
  });

  describe("ARES-019", () => {
    it("under DiscardPrevious, a reload cleans the seed once before a value-less Loading, and a cancel restores Idle", async () => {
      const cleaned: number[] = [];
      const pending = deferred<number>();
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.DiscardPrevious,
        initialValue: 5,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => pending.promise,
      });

      const reload = vm.reload();

      expect(cleaned).toEqual([5]);
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading });
      expect(hasValue(vm.state)).toBe(false);
      vm.cancel();
      await expect(reload).resolves.toBeUndefined();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      expect(cleaned).toEqual([5]);
      expectCommands(vm, { load: true, reload: false, cancel: false });
    });

    it("under RetainPrevious, Loading and Error carry the seed, and a cancel restores Ready without cleanup", async () => {
      const cleaned: number[] = [];
      const pending = deferred<number>();
      let calls = 0;
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        initialValue: 5,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => {
          calls += 1;
          return calls === 1 ? pending.promise : Promise.reject(new Error("offline"));
        },
      });

      const reload = vm.reload();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Loading, value: 5 });
      vm.cancel();
      await expect(reload).resolves.toBeUndefined();
      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 5 });
      expect(cleaned).toEqual([]);

      await vm.reload();
      expect(vm.state).toMatchObject({ status: AsyncResourceStatus.Error, value: 5 });
      expect(cleaned).toEqual([]);
    });

    it("under RetainPrevious, a replacing success cleans the seed once, and disposal cleans the new value once", async () => {
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        retention: AsyncResourceRetention.RetainPrevious,
        initialValue: 5,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => Promise.resolve(9),
      });

      const reload = vm.reload();
      expect(cleaned).toEqual([]);
      await reload;

      expect(vm.state).toEqual({ status: AsyncResourceStatus.Ready, value: 9 });
      expect(cleaned).toEqual([5]);
      vm.dispose();
      vm.dispose();
      expect(cleaned).toEqual([5, 9]);
    });

    it("releases the seed once on reset and once on disposal, under each retention policy", () => {
      for (const retention of [
        AsyncResourceRetention.DiscardPrevious,
        AsyncResourceRetention.RetainPrevious,
      ]) {
        const cleaned: number[] = [];
        const vm = new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          retention,
          initialValue: 5,
          cleanupValue: (value) => cleaned.push(value),
          loader: () => Promise.resolve(9),
        });

        vm.reset();
        vm.reset();
        vm.dispose();

        expect(cleaned).toEqual([5]);
        expect(vm.state).toEqual({ status: AsyncResourceStatus.Idle });
      }
    });

    it("cleans an unreleased seed once across two disposals", () => {
      const cleaned: number[] = [];
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        initialValue: 5,
        cleanupValue: (value) => cleaned.push(value),
        loader: () => Promise.resolve(9),
      });

      vm.dispose();
      vm.dispose();

      expect(cleaned).toEqual([5]);
    });

    it("does not clean the seed when construction throws", () => {
      const cleaned: number[] = [];

      expect(() =>
        new AsyncResourceVM<number>({
          name: "resource",
          hub: new MessageHub(),
          dispatcher: NullDispatcher.INSTANCE,
          initialValue: 5,
          cleanupValue: (value) => cleaned.push(value),
          loader: () => Promise.resolve(9),
          get retention(): AsyncResourceRetention {
            throw new Error("retention unavailable");
          },
        }),
      ).toThrow("retention unavailable");
      expect(cleaned).toEqual([]);
    });
  });
  describe("ARES-020", () => {
    it("value-or follows the state shape, including a carried undefined", () => {
      const failure = new Error("offline");
      const cases: [AsyncResourceState<string | undefined>, string | undefined][] = [
        [{ status: AsyncResourceStatus.Idle }, "fallback"],
        [{ status: AsyncResourceStatus.Loading }, "fallback"],
        [{ status: AsyncResourceStatus.Loading, value: "kept" }, "kept"],
        [{ status: AsyncResourceStatus.Ready, value: "ready" }, "ready"],
        [{ status: AsyncResourceStatus.Ready, value: undefined }, undefined],
        [{ status: AsyncResourceStatus.Error, error: failure }, "fallback"],
        [{ status: AsyncResourceStatus.Error, error: failure, value: "kept" }, "kept"],
        [{ status: AsyncResourceStatus.Error, error: failure, value: undefined }, undefined],
      ];
      for (const [state, expected] of cases) {
        expect(asyncResourceValueOr(state, "fallback")).toBe(expected);
      }
    });
  });

  describe("ARES-022", () => {
    it("reports the Component view-model type", () => {
      const vm = new AsyncResourceVM<number>({
        name: "resource",
        hub: new MessageHub(),
        dispatcher: NullDispatcher.INSTANCE,
        loader: () => Promise.resolve(1),
      });

      expect(vm.type).toBe(ViewModelType.Component);

      vm.dispose();
    });
  });
});
