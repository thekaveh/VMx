// Native nodes of FormVM (R15.1), state first (R15.2) and the producer flush of its hub sends (R9.8), with native
// tracking on (proposal §7.1). `snapshot` and `isApproving` are native nodes beyond the ticket's table, as in the Rust
// and Swift ports: `isDirty` reads the first, and approveCommand.canExecuteChanged announces the second.
import { describe, expect, it } from "vitest";
import { FormVM, type FormVMOptions } from "../../../src/index.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { ReactiveOverflowError } from "../../../src/reactive/errors.js";
import { nodeNamesForTests } from "../../../src/reactive/native.js";
import { tick } from "./support.js";
import { type Services, services, Source, useNativeTracking, type Watch, watch } from "./vmSupport.js";

useNativeTracking();

interface Doc {
  readonly title: string;
}

/** A form over { title: "a" } that needs a title. Each approval waits for `settle`, which can reject it. */
function form(
  s: Services,
  options: Partial<FormVMOptions<Doc>> = {},
): { vm: FormVM<Doc>; settle: (error?: Error) => Promise<void> } {
  let end: ((error?: Error) => void) | undefined;
  const vm = new FormVM<Doc>({
    initial: { title: "a" },
    hub: s.hub,
    persister: () =>
      new Promise<void>((resolve, reject) => {
        end = (error) => {
          if (error === undefined) resolve();
          else reject(error);
        };
      }),
    validators: { title: (model) => (model.title === "" ? "required" : null) },
    ...options,
  });
  return {
    vm,
    settle: async (error) => {
      end?.(error);
      await tick();
    },
  };
}

/** One computed per getter of `vm`. */
function getters(s: Services, vm: FormVM<Doc>): Readonly<Record<string, { vm: Watch; announced: unknown[] }>> {
  const reads: Record<string, () => unknown> = {
    model: () => vm.model.title,
    snapshot: () => vm.snapshot.title,
    isDirty: () => vm.isDirty,
    errors: () => vm.errors["title"],
    isValid: () => vm.isValid,
    fieldError: () => vm.fieldError("title"),
    isApproving: () => vm.isApproving,
  };
  return Object.fromEntries(Object.entries(reads).map(([name, read]) => [name, watch(s, read, name)]));
}

/** What each getter's computed announced since the last call, without the silent ones. */
function take(watched: ReturnType<typeof getters>): Record<string, unknown[]> {
  return Object.fromEntries(
    Object.entries(watched)
      .map(([name, { announced }]) => [name, announced.splice(0)] as const)
      .filter(([, values]) => values.length > 0),
  );
}

describe("the native nodes of FormVM (R15.1)", () => {
  it("R15.1 each getter is announced once per update that changes it: setModel, reset and deny", () => {
    const s = services();
    const { vm } = form(s);
    const watched = getters(s, vm);

    vm.setModel({ title: "" });
    expect(take(watched)).toEqual({
      model: [""],
      isDirty: [true],
      errors: ["required"],
      isValid: [false],
      fieldError: ["required"],
    });
    vm.setModel({ title: "b" });
    expect(take(watched)).toEqual({ model: ["b"], errors: [undefined], isValid: [true], fieldError: [undefined] });
    vm.denyCommand.execute();
    expect(take(watched)).toEqual({ model: ["a"], isDirty: [false] });
    vm.reset({ title: "c" });
    expect(take(watched)).toEqual({ model: ["c"], snapshot: ["c"] });
  });

  it("R15.1 an approval announces isApproving at admission and at settlement, and the state it commits once", async () => {
    const s = services();
    const { vm, settle } = form(s);
    vm.setModel({ title: "b" });
    const watched = getters(s, vm);

    const approval = vm.approveAsync();
    expect(take(watched)).toEqual({ isApproving: [true] });
    await settle();
    await approval;
    expect(take(watched)).toEqual({ snapshot: ["b"], isDirty: [false], isApproving: [false] });

    const failing = expect(vm.tryApproveAsync()).rejects.toThrow("persister failed");
    expect(take(watched)).toEqual({ isApproving: [true] });
    await settle(new Error("persister failed"));
    await failing;
    expect(take(watched)).toEqual({ isApproving: [false] });
  });

  it("R15.1 an approval with resetOnApproved commits the model, the snapshot and the errors that it installs", async () => {
    const s = services();
    const { vm, settle } = form(s, { resetOnApproved: () => ({ title: "" }) });
    const watched = getters(s, vm);

    const approval = vm.approveAsync();
    take(watched);
    await settle();
    await approval;
    expect(take(watched)).toEqual({
      model: [""],
      snapshot: [""],
      errors: ["required"],
      isValid: [false],
      fieldError: ["required"],
      isApproving: [false],
    });
  });

  it("R15.1 an approval that a preparation callback starts commits its admission, and its release after a failed send", async () => {
    const s = services();
    let start: (() => void) | null = null;
    const { vm, settle } = form(s, {
      equals: (a, b) => {
        const run = start;
        start = null;
        run?.();
        return a.title === b.title;
      },
    });
    const approving = watch(s, () => vm.isApproving);
    let nested: Promise<boolean> | undefined;
    start = () => {
      nested = vm.tryApproveAsync();
    };

    vm.setModel({ title: "b" });
    expect(approving.announced.splice(0)).toEqual([true]);
    await settle();
    await expect(nested).resolves.toBe(true);
    expect(approving.announced.splice(0)).toEqual([false]);

    // Between the admission and the release, an observer reads the computed.
    const between: unknown[] = [];
    vm.approveCommand.canExecuteChanged.subscribe(() => between.push(approving.vm.value));
    const send = s.hub.send.bind(s.hub);
    s.hub.send = (message) => {
      if (message.sender === vm) throw new Error("send failed");
      send(message);
    };
    start = () => {
      nested = vm.tryApproveAsync();
    };
    expect(() => vm.setModel({ title: "c" })).toThrow("send failed");
    await expect(nested).resolves.toBe(false);
    expect(between).toEqual([true, false]);
    expect(vm.isApproving).toBe(false);
    expect(approving.vm.value).toBe(false);
  });

  it("R15.1 dispose() during an approval commits isApproving, and drops the nodes", async () => {
    const s = services();
    const { vm, settle } = form(s);
    const approving = watch(s, () => vm.isApproving);
    void vm.approveAsync();
    approving.announced.length = 0;

    vm.dispose();
    expect(approving.announced).toEqual([false]);
    expect(nodeNamesForTests(vm)).toBeNull();
    await settle();
    expect(approving.announced).toEqual([false]);

    const idle = form(s).vm;
    const { vm: reader } = watch(s, () => idle.isApproving);
    const evaluations = reader.evaluations;
    idle.dispose();
    expect(reader.evaluations).toBe(evaluations);
  });
});

describe("state first and one write (R15.2)", () => {
  it("R15.2 every observer of an update and of an approval, subscribed first, reads the computeds fresh", async () => {
    const s = services();
    const { vm, settle } = form(s, { resetOnApproved: () => ({ title: "" }) });
    let state: Watch | undefined;
    const seen: string[] = [];
    const observe = (channel: string): void => void seen.push(`${channel} ${String(state?.value)}`);
    vm.errorsChanged.subscribe(() => observe("errors"));
    vm.approveCommand.canExecuteChanged.subscribe(() => observe("canExecute"));
    vm.onApproved.subscribe(() => observe("approved"));
    s.hub.messages.subscribe((message) => {
      if (message.sender === vm) observe("hub");
    });
    const watched = watch(s, () => `${vm.model.title}/${String(vm.isDirty)}/${String(vm.isValid)}/${String(vm.isApproving)}`);
    state = watched.vm;

    vm.setModel({ title: "" });
    expect(seen.splice(0)).toEqual(["errors /true/false/false", "canExecute /true/false/false", "hub /true/false/false"]);
    vm.setModel({ title: "b" });
    seen.length = 0;
    const approval = vm.approveAsync();
    expect(seen.splice(0)).toEqual(["canExecute b/true/true/true"]);
    await settle();
    await approval;
    expect(seen).toEqual(["errors /false/false/false", "canExecute /false/false/false", "approved /false/false/false"]);
    expect(watched.announced).toEqual(["/true/false/false", "b/true/true/false", "b/true/true/true", "/false/false/false"]);
  });

  it("R15.2 a write by an observer of the form is announced after the form's own messages, also at a settlement", async () => {
    const s = services();
    const { vm, settle } = form(s);
    const other = new Source(s, "other");
    const log: string[] = [];
    vm.errorsChanged.subscribe(() => (other.n += 1));
    vm.approveCommand.canExecuteChanged.subscribe(() => {
      if (!vm.isApproving) other.n += 1;
    });
    vm.onApproved.subscribe(() => log.push("approved"));
    s.hub.messages.subscribe((message) => log.push(message.sender === vm ? "form" : "other"));

    vm.setModel({ title: "" });
    expect(log.splice(0)).toEqual(["form", "other", "other"]);
    vm.setModel({ title: "b" });
    log.length = 0;
    void vm.approveAsync();
    await settle();
    expect(log).toEqual(["approved", "other"]);
  });

  it("R15.2 a deny, a reset, an admission and a failed settlement each hold the drain", async () => {
    const s = services();
    const { vm, settle } = form(s);
    const other = new Source(s, "other");
    const log: string[] = [];
    s.hub.messages.subscribe((message) => {
      if (message.sender === vm) other.n += 1;
      log.push(message.sender === vm ? "form" : "other");
    });
    vm.approveCommand.canExecuteChanged.subscribe(() => (other.n += 1));
    vm.approveCommand.canExecuteChanged.subscribe(() => log.push("raise"));

    vm.setModel({ title: "" });
    log.length = 0;
    vm.denyCommand.execute();
    expect(log.splice(0)).toEqual(["form", "form", "raise", "other", "other", "other"]);
    vm.setModel({ title: "" });
    log.length = 0;
    vm.reset({ title: "c" });
    expect(log.splice(0)).toEqual(["raise", "form", "other", "other"]);
    const failing = expect(vm.approveAsync()).rejects.toThrow("persister failed");
    expect(log.splice(0)).toEqual(["raise", "other"]);
    await settle(new Error("persister failed"));
    await failing;
    expect(log).toEqual(["raise", "other"]);
  });

  it("R5.7, R15.2 an approval settles its admission before it calls the persister", async () => {
    const s = services();
    const log: string[] = [];
    const vm = new FormVM<Doc>({
      initial: { title: "a" },
      persister: () => {
        log.push("persister");
        return Promise.resolve();
      },
    });
    watch(s, () => vm.isApproving);
    s.hub.messages.subscribe(() => log.push("announced"));

    await vm.approveAsync();
    expect(log).toEqual(["announced", "persister", "announced"]);
  });

  it("R9.6 an admission whose drain passes the development bound rejects, and the form can approve again", async () => {
    setReactiveDevelopmentDiagnostics(true);
    const s = services();
    const { vm, settle } = form(s);
    const approving = watch(s, () => vm.isApproving);
    const loop = new Source(s, "loop");
    let looping = true;
    s.hub.messages.subscribe((message) => {
      if (looping && (message.sender === approving.vm || message.sender === loop)) loop.n += 1;
    });

    const failed = vm.tryApproveAsync();
    looping = false;
    await expect(failed).rejects.toBeInstanceOf(ReactiveOverflowError);
    expect(vm.isApproving).toBe(false);
    const approval = vm.tryApproveAsync();
    await settle();
    await expect(approval).resolves.toBe(true);
  });

  it("an approval called without its receiver still rejects instead of throwing", async () => {
    const { approveAsync, tryApproveAsync } = form(services()).vm;
    await expect(approveAsync()).rejects.toThrow(TypeError);
    await expect(tryApproveAsync()).rejects.toThrow(TypeError);
  });
});
