// Conformance tests: COMP-019..024 and COMP-056 — modeled CRUD commands.
// See spec/06-composite-vm.md §Modeled CRUD and ADR-0016.

import { describe, expect, it } from "vitest";

import {
  ConfirmationDecoratorCommand,
  ModeledCrudCommands,
} from "../../src/index.js";

describe("COMP-019", () => {
  it("CreateNewCommand invokes create-new action", () => {
    const log: string[] = [];
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => null,
      createNew: () => log.push("create"),
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
    });
    crud.createNewCommand.execute();
    expect(log).toEqual(["create"]);
  });
});

describe("COMP-020", () => {
  it("UpdateCurrentCommand invokes update with current VM", () => {
    const log: object[] = [];
    const vm1 = {};
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: (vm) => log.push(vm),
      deleteCurrent: () => undefined,
    });
    crud.updateCurrentCommand.execute();
    expect(log).toEqual([vm1]);
  });
});

describe("COMP-021", () => {
  it("UpdateCurrentCommand.canExecute false when current is null", () => {
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => null,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
    });
    expect(crud.updateCurrentCommand.canExecute()).toBe(false);
  });
});

describe("COMP-022", () => {
  it("DeleteCurrentCommand invokes delete with current VM", () => {
    const log: object[] = [];
    const vm1 = {};
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: (vm) => log.push(vm),
    });
    crud.deleteCurrentCommand.execute();
    expect(log).toEqual([vm1]);
  });
});

describe("COMP-023", () => {
  it("DeleteCurrentCommand.canExecute false when current is null", () => {
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => null,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
    });
    expect(crud.deleteCurrentCommand.canExecute()).toBe(false);
  });
});

describe("COMP-024", () => {
  it("DeleteCurrentCommand confirm gate", async () => {
    const log: object[] = [];
    const vm1 = {};

    const crudNo = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: (vm) => log.push(vm),
      confirmDelete: () => Promise.resolve(false),
    });
    expect(crudNo.deleteCurrentCommand).toBeInstanceOf(ConfirmationDecoratorCommand);
    await (crudNo.deleteCurrentCommand as ConfirmationDecoratorCommand).executeAsync();
    expect(log).toEqual([]);

    const crudYes = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: (vm) => log.push(vm),
      confirmDelete: () => Promise.resolve(true),
    });
    await (crudYes.deleteCurrentCommand as ConfirmationDecoratorCommand).executeAsync();
    expect(log).toEqual([vm1]);
  });
});

describe("COMP-056", () => {
  const vmA = { name: "A" };
  const vmB = { name: "B" };

  // Starts a confirmed Update or Delete while the selection is A, moves the
  // selection to B while the prompt is open, then approves. Returns the values
  // the prompt saw and the items the action received.
  async function selectionChangeWhileConfirming(operation: "update" | "delete") {
    let selection: object | null = vmA;
    const asked: unknown[] = [];
    const acted: unknown[] = [];
    let promptOpened: () => void = () => undefined;
    const opened = new Promise<void>((resolve) => {
      promptOpened = resolve;
    });
    let approve: (answer: boolean) => void = () => undefined;
    const answer = new Promise<boolean>((resolve) => {
      approve = resolve;
    });
    const confirm = async (): Promise<boolean> => {
      asked.push(selection);
      promptOpened();
      return answer;
    };
    const confirmation =
      operation === "update" ? { confirmUpdate: confirm } : { confirmDelete: confirm };
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => selection,
      createNew: () => undefined,
      updateCurrent: (vm) => {
        acted.push(vm);
      },
      deleteCurrent: (vm) => {
        acted.push(vm);
      },
      ...confirmation,
    });
    const command = (
      operation === "update" ? crud.updateCurrentCommand : crud.deleteCurrentCommand
    ) as ConfirmationDecoratorCommand;

    const running = command.executeAsync();
    await opened;
    selection = vmB;
    approve(true);
    await running;
    return { asked, acted };
  }

  it("an approved Update skips the action when the selection changed while confirming", async () => {
    const { asked, acted } = await selectionChangeWhileConfirming("update");
    expect(asked).toHaveLength(1);
    expect(asked[0]).toBe(vmA);
    expect(acted).toEqual([]);
  });

  it("an approved Delete skips the action when the selection changed while confirming", async () => {
    const { asked, acted } = await selectionChangeWhileConfirming("delete");
    expect(asked).toHaveLength(1);
    expect(asked[0]).toBe(vmA);
    expect(acted).toEqual([]);
  });
});

// Unit-style assertions for the dispose path (not a conformance ID — kept
// adjacent to the COMP-024 confirm tests for proximity to the helper).
describe("ModeledCrudCommands.dispose", () => {
  it("disposes inner RelayCommands and is idempotent", () => {
    const vm1 = {};
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
    });

    expect(crud.createNewCommand.canExecute()).toBe(true);
    expect(crud.updateCurrentCommand.canExecute()).toBe(true);
    expect(crud.deleteCurrentCommand.canExecute()).toBe(true);

    expect(() => crud.dispose()).not.toThrow();
    expect(() => crud.dispose()).not.toThrow();
  });

  it("completes inner canExecuteChanged after dispose", () => {
    const vm1 = {};
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
    });

    let completions = 0;
    const sub = (cmd: { canExecuteChanged: { subscribe: (o: { complete: () => void }) => unknown } }) =>
      cmd.canExecuteChanged.subscribe({
        complete: () => {
          completions++;
        },
      });

    sub(crud.createNewCommand);
    sub(crud.updateCurrentCommand);
    sub(crud.deleteCurrentCommand);

    crud.dispose();
    expect(completions).toBe(3);
  });

  it("is idempotent with confirmation wrappers present", () => {
    const vm1 = {};
    const crud = new ModeledCrudCommands<unknown, object>({
      current: () => vm1,
      createNew: () => undefined,
      updateCurrent: () => undefined,
      deleteCurrent: () => undefined,
      confirmUpdate: () => Promise.resolve(true),
      confirmDelete: () => Promise.resolve(true),
    });

    expect(crud.updateCurrentCommand).toBeInstanceOf(ConfirmationDecoratorCommand);
    expect(crud.deleteCurrentCommand).toBeInstanceOf(ConfirmationDecoratorCommand);
    // createNew has no confirm hook by spec.
    expect(crud.createNewCommand).not.toBeInstanceOf(ConfirmationDecoratorCommand);

    expect(() => crud.dispose()).not.toThrow();
    expect(() => crud.dispose()).not.toThrow();
  });
});
