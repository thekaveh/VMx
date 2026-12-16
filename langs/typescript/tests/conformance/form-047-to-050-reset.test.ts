// FORM-047..FORM-050 conformance tests — FormVM reset without persisting.
// See spec/20-form-vm.md §5.6.
//
// The persister of the in-flight approval blocks on a gate the test releases,
// so each window is deterministic. No test sleeps or waits on a real timer.

import { describe, expect, it } from "vitest";

import {
  FormRevertedMessage,
  FormVM,
  MessageHub,
  PropertyChangedMessage,
  type FormVMOptions,
} from "../../src/index.js";

interface Model {
  readonly value: string;
}

const m = (value: string): Model => ({ value });

const required = (model: Model): string | null =>
  model.value.length === 0 ? "required" : null;

/** A persister that blocks until the test calls `succeed`. */
function blockingPersister() {
  const persisted: Model[] = [];
  let finish: () => void = () => {};
  return {
    persisted,
    persister: (model: Model): Promise<void> => {
      persisted.push(model);
      return new Promise<void>((resolve) => {
        finish = resolve;
      });
    },
    succeed: (): void => finish(),
  };
}

// ---------------------------------------------------------------------------
// FORM-047
// ---------------------------------------------------------------------------

describe("FORM-047", () => {
  it("replaces the model and the snapshot without persisting, then publishes in order", () => {
    const trace: string[] = [];
    const hub = new MessageHub();
    let persisted = 0;
    const form = new FormVM<Model>({
      initial: m("saved"),
      persister: () => {
        persisted += 1;
        return Promise.resolve();
      },
      hub,
      validators: { value: required },
    });
    form.setModel(m(""));
    expect(form.isDirty).toBe(true);
    expect(form.isValid).toBe(false);

    form.errorsChanged.subscribe(() => trace.push("errors"));
    form.approveCommand.canExecuteChanged.subscribe(() => trace.push("can_execute"));
    hub.messages.subscribe((message) => {
      if (message instanceof FormRevertedMessage) trace.push("reverted");
      if (
        message instanceof PropertyChangedMessage &&
        message.sender === form &&
        message.propertyName === "model"
      ) {
        trace.push("model");
      }
    });

    form.reset(m("fresh"));

    expect(form.model).toEqual(m("fresh"));
    expect(form.snapshot).toEqual(m("fresh"));
    expect(form.model).not.toBe(form.snapshot);
    expect(form.isDirty).toBe(false);
    expect(form.errors).toEqual({});
    expect(persisted).toBe(0);
    expect(trace).toEqual(["errors", "can_execute", "model"]);

    trace.length = 0;
    form.reset(m("fresh"));
    expect(trace).toEqual(["model"]);
  });
});

// ---------------------------------------------------------------------------
// FORM-048
// ---------------------------------------------------------------------------

describe("FORM-048", () => {
  it("is failure-atomic when a validator throws for the reset model", () => {
    const hub = new MessageHub();
    const published: unknown[] = [];
    hub.messages.subscribe((message) => published.push(message));
    let errorsChanged = 0;
    let canExecuteChanged = 0;
    const form = new FormVM<Model>({
      initial: m("saved"),
      persister: async () => {},
      hub,
      strict: true,
      validators: {
        value: (model) => {
          if (model.value === "boom") throw new Error("validator failed");
          return required(model);
        },
      },
    });
    form.setModel(m(""));
    form.errorsChanged.subscribe(() => {
      errorsChanged += 1;
    });
    form.approveCommand.canExecuteChanged.subscribe(() => {
      canExecuteChanged += 1;
    });
    const publishedBefore = published.length;

    expect(() => form.reset(m("boom"))).toThrow("validator failed");

    expect(form.model).toEqual(m(""));
    expect(form.snapshot).toEqual(m("saved"));
    expect(form.errors).toEqual({ value: "required" });
    expect(form.isDirty).toBe(true);
    expect(published).toHaveLength(publishedBefore);
    expect(errorsChanged).toBe(0);
    expect(canExecuteChanged).toBe(0);
  });

  it("runs no callback and publishes nothing after dispose", () => {
    const hub = new MessageHub();
    const published: unknown[] = [];
    hub.messages.subscribe((message) => published.push(message));
    let snapshots = 0;
    let validations = 0;
    const form = new FormVM<Model>({
      initial: m("saved"),
      persister: async () => {},
      hub,
      strict: true,
      snapshotter: (model) => {
        snapshots += 1;
        return { ...model };
      },
      validators: {
        value: (model) => {
          validations += 1;
          return required(model);
        },
      },
    });
    snapshots = 0;
    validations = 0;
    const publishedBefore = published.length;

    form.dispose();
    form.reset(m("fresh"));

    expect(snapshots).toBe(0);
    expect(validations).toBe(0);
    expect(published).toHaveLength(publishedBefore);
    expect(form.model).toEqual(m("saved"));
  });
});

// ---------------------------------------------------------------------------
// FORM-049
// ---------------------------------------------------------------------------

describe("FORM-049", () => {
  it.each([
    ["with resetOnApproved", true],
    ["without resetOnApproved", false],
  ])("supersedes the post-persist commit of an in-flight approval %s", async (_label, withReset) => {
    const persist = blockingPersister();
    let resetCalls = 0;
    const options: FormVMOptions<Model> = {
      initial: m("initial"),
      persister: persist.persister,
    };
    if (withReset) {
      options.resetOnApproved = (model) => {
        resetCalls += 1;
        return m(`${model.value}-reset`);
      };
    }
    const form = new FormVM<Model>(options);
    const approved: Model[] = [];
    form.onApproved.subscribe((model) => approved.push(model));

    form.setModel(m("a"));
    const approval = form.approveAsync();
    expect(persist.persisted).toEqual([m("a")]);

    form.reset(m("b"));
    expect(form.model).toEqual(m("b"));

    persist.succeed();
    await approval;

    expect(form.model).toEqual(m("b"));
    expect(form.snapshot).toEqual(m("b"));
    expect(form.isDirty).toBe(false);
    expect(resetCalls).toBe(0);
    expect(approved).toEqual([m("a")]);
    expect(form.approveCommand.canExecute()).toBe(true);
  });
});

// ---------------------------------------------------------------------------
// FORM-050
// ---------------------------------------------------------------------------

describe("FORM-050", () => {
  it("queues a reset made by resetOnApproved until after onApproved", async () => {
    const observed: Array<[string, string]> = [];
    let form!: FormVM<Model>;
    form = new FormVM<Model>({
      initial: m("initial"),
      persister: async () => {},
      resetOnApproved: () => {
        form.reset(m("c"));
        return m("x");
      },
    });
    form.onApproved.subscribe(() => {
      observed.push([form.model.value, form.snapshot.value]);
    });

    form.setModel(m("a"));
    await form.approveAsync();

    expect(observed).toEqual([["x", "x"]]);
    expect(form.model).toEqual(m("c"));
    expect(form.snapshot).toEqual(m("c"));
    expect(form.isDirty).toBe(false);
  });

  it("commits a reset made by an onApproved subscriber before the subscriber returns", async () => {
    const inside: Array<[string, string]> = [];
    const form = new FormVM<Model>({
      initial: m("initial"),
      persister: async () => {},
    });
    form.onApproved.subscribe(() => {
      form.reset(m("d"));
      inside.push([form.model.value, form.snapshot.value]);
    });

    form.setModel(m("a"));
    await form.approveAsync();

    expect(inside).toEqual([["d", "d"]]);
    expect(form.model).toEqual(m("d"));
    expect(form.isDirty).toBe(false);
  });
});
