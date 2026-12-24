import { describe, expect, it, vi } from "vitest";
import {
  AsyncRelayCommand,
  ConfirmationDecoratorCommand,
  hasCapability,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
} from "@thekaveh/vmx";
import { NotificationHub } from "@thekaveh/vmx/notifications";

import type { NoteModel } from "../../src/models/noteModel.js";
import { NoteVM } from "../../src/viewmodels/noteVM.js";

function model(over: Partial<NoteModel> = {}): NoteModel {
  return {
    id: "note-01",
    notebookId: "nb-reviews",
    title: "T",
    tags: [],
    body: "B",
    starred: false,
    createdAt: new Date().toISOString(),
    updatedAt: new Date().toISOString(),
    ...over,
  };
}

function makeVM(overrides: {
  onClose?: (vm: NoteVM) => void;
  onSave?: (vm: NoteVM) => void | Promise<void>;
  onDelete?: (vm: NoteVM) => void | Promise<void>;
} = {}): { vm: NoteVM; hub: MessageHub } {
  const hub = new MessageHub();
  const vm = new NoteVM({
    name: "note:01",
    model: model(),
    hub,
    dispatcher: RxDispatcher.immediate(),
    ...overrides,
  });
  vm.construct();
  return { vm, hub };
}

describe("NoteVM", () => {
  it("declares the documented capability set", () => {
    const { vm } = makeVM();
    for (const cap of [
      "ISelectable",
      "IClosable",
      "IDeletable",
      "ISavable",
      "IReconstructable",
    ] as const) {
      expect(hasCapability(vm, cap)).toBe(true);
    }
  });

  it("close invokes the host callback", () => {
    const onClose = vi.fn();
    const { vm } = makeVM({ onClose });
    expect(vm.canClose()).toBe(true);
    vm.closeCommand.execute();
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(onClose).toHaveBeenCalledWith(vm);
  });

  it("save invokes the host callback only for self-target", () => {
    const onSave = vi.fn();
    const { vm } = makeVM({ onSave });
    const other = new NoteVM({
      name: "note:other",
      model: model({ id: "other" }),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
    });
    expect(vm.canSave(vm)).toBe(true);
    expect(vm.canSave(other)).toBe(false);
    vm.save(vm);
    expect(onSave).toHaveBeenCalledTimes(1);
    vm.save(other);
    expect(onSave).toHaveBeenCalledTimes(1);
  });

  it("delete invokes the host callback", () => {
    const onDelete = vi.fn();
    const { vm } = makeVM({ onDelete });
    vm.deleteCommand.execute();
    expect(onDelete).toHaveBeenCalledTimes(1);
  });

  it("modeled property change publishes title + starred PropertyChangedMessage", () => {
    const { vm, hub } = makeVM();
    const messages: PropertyChangedMessage<unknown>[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) messages.push(m);
    });
    vm.model = model({ title: "Updated", starred: true });
    const names = messages.map((m) => m.propertyName);
    expect(names).toContain("model");
    expect(names).toContain("title");
    expect(names).toContain("starred");
    expect(vm.title).toBe("Updated");
    expect(vm.starred).toBe(true);
  });

  it("setting the same model reference is a no-op", () => {
    const { vm, hub } = makeVM();
    const messages: PropertyChangedMessage<unknown>[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) messages.push(m);
    });
    const sameModel = vm.model;
    vm.model = sameModel;
    expect(messages.length).toBe(0);
  });

  it("a nested assignment from a model subscriber publishes each change once", () => {
    const { vm, hub } = makeVM();
    const names: string[] = [];
    let nested = false;
    hub.messages.subscribe((m) => {
      if (!(m instanceof PropertyChangedMessage)) return;
      names.push(m.propertyName);
      if (m.propertyName !== "model" || nested) return;
      nested = true;
      vm.model = { ...vm.model, body: "trimmed" };
    });

    vm.model = model({ title: "Updated", starred: true });

    expect(vm.title).toBe("Updated");
    expect(vm.body).toBe("trimmed");
    expect(names).toEqual(["model", "model", "title", "starred"]);
  });

  it("after dispose, a model assignment is ignored", () => {
    const { vm, hub } = makeVM();
    const before = vm.model;
    vm.dispose();
    const messages: PropertyChangedMessage<unknown>[] = [];
    hub.messages.subscribe((m) => {
      if (m instanceof PropertyChangedMessage) messages.push(m);
    });

    vm.model = model({ title: "Updated", starred: true });

    expect(vm.model).toBe(before);
    expect(messages).toEqual([]);
  });

  it("close / save / delete are no-ops when no host callback is wired", () => {
    const { vm } = makeVM();
    expect(() => vm.closeCommand.execute()).not.toThrow();
    expect(() => vm.saveCommand.execute()).not.toThrow();
    expect(() => vm.deleteCommand.execute()).not.toThrow();
  });

  it("after dispose, commands are inert", () => {
    const onSave = vi.fn();
    const { vm } = makeVM({ onSave });
    vm.dispose();
    // calling execute on a disposed command silently no-ops
    expect(() => vm.saveCommand.execute()).not.toThrow();
  });

  it("noteId, body, and tags proxy the underlying model", () => {
    const { vm } = makeVM();
    expect(vm.noteId).toBe("note-01");
    expect(vm.body).toBe("B");
    expect(vm.tags).toEqual([]);
  });

  it("the constructor requires name, model, hub and dispatcher (checked by tsc)", () => {
    const dispatcher = RxDispatcher.immediate();
    // @ts-expect-error -- `hub` is a required constructor option.
    const withoutHub = () => new NoteVM({ name: "n", model: model(), dispatcher });
    // @ts-expect-error -- `model` is a required constructor option.
    const withoutModel = () => new NoteVM({ name: "n", hub: new MessageHub(), dispatcher });
    expect([typeof withoutHub, typeof withoutModel]).toEqual(["function", "function"]);
  });

  it("the constructor defaults hint to an empty string", () => {
    const vm = new NoteVM({
      name: "n",
      model: model(),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
    });
    expect(vm.hint).toBe("");
  });

  // ── confirmation-decorator parity: ConfirmationDecoratorCommand parity (mirrors C# trio) ──

  it("deleteCommand with confirm returning false does NOT invoke onDelete", async () => {
    const onDelete = vi.fn();
    const vm = new NoteVM({
      name: "note",
      model: model(),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: onDelete,
      confirmDelete: async () => false, // user clicks "No"
    });
    vm.construct();

    expect(vm.deleteCommand).toBeInstanceOf(ConfirmationDecoratorCommand);
    await (vm.deleteCommand as ConfirmationDecoratorCommand).executeAsync();

    expect(onDelete).not.toHaveBeenCalled();
  });

  it("disposing the VM while a delete confirmation is pending deletes nothing", async () => {
    const onDelete = vi.fn();
    let confirm!: (value: boolean) => void;
    const vm = new NoteVM({
      name: "note",
      model: model(),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: onDelete,
      confirmDelete: () => new Promise<boolean>((resolve) => (confirm = resolve)),
    });
    vm.construct();
    const pending = (vm.deleteCommand as ConfirmationDecoratorCommand).executeAsync();

    vm.dispose();
    confirm(true);
    await pending;

    expect(onDelete).not.toHaveBeenCalled();
    expect(vm.deleteCommand.canExecute()).toBe(false);
  });

  it("deleteCommand with confirm returning true invokes onDelete", async () => {
    const onDelete = vi.fn();
    const vm = new NoteVM({
      name: "note",
      model: model(),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: onDelete,
      confirmDelete: async () => true, // user clicks "Yes"
    });
    vm.construct();

    expect(vm.deleteCommand).toBeInstanceOf(ConfirmationDecoratorCommand);
    await (vm.deleteCommand as ConfirmationDecoratorCommand).executeAsync();

    expect(onDelete).toHaveBeenCalledTimes(1);
    expect(onDelete).toHaveBeenCalledWith(vm);
  });

  it("deleteCommand with confirm returning true publishes a 'Note deleted' notification", async () => {
    const notifs = new NotificationHub();
    const observed: string[] = [];
    notifs.pending.subscribe((snapshot) => {
      for (const n of snapshot) if (!observed.includes(n.message)) observed.push(n.message);
    });
    const vm = new NoteVM({
      name: "note",
      model: model({ title: "Important" }),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: () => {},
      confirmDelete: async () => true,
      notificationHub: notifs,
    });
    vm.construct();

    await (vm.deleteCommand as ConfirmationDecoratorCommand).executeAsync();

    expect(
      observed.some((m) => m.includes("Note deleted") && m.includes("Important")),
    ).toBe(true);
  });

  it("saveCommand awaits async persistence and propagates failure", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const { vm } = makeVM({
      onSave: async () => {
        await gate;
        throw new Error("disk full");
      },
    });
    expect(vm.saveCommand).toBeInstanceOf(AsyncRelayCommand);
    const command = vm.saveCommand as AsyncRelayCommand;

    const execution = command.executeAsync();

    expect(command.isExecuting).toBe(true);
    release();
    await expect(execution).rejects.toThrow("disk full");
    expect(command.isExecuting).toBe(false);
  });

  it("awaiting a confirmed delete completes only after async persistence and its notification", async () => {
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    const notifs = new NotificationHub();
    const observed: string[] = [];
    notifs.pending.subscribe((snapshot) => {
      observed.push(...snapshot.map((notification) => notification.message));
    });
    const vm = new NoteVM({
      name: "note",
      model: model({ title: "Important" }),
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: async () => { await gate; },
      confirmDelete: async () => true,
      notificationHub: notifs,
    });
    vm.construct();

    // ADR-0145: the awaited confirmation awaits the async inner delete.
    let settled = false;
    const deletion = (vm.deleteCommand as ConfirmationDecoratorCommand)
      .executeAsync()
      .then(() => { settled = true; });
    for (let i = 0; i < 25; i += 1) await Promise.resolve();

    expect(settled).toBe(false);
    expect(observed.some((message) => message.includes("Note deleted"))).toBe(false);

    release();
    await deletion;

    expect(observed.some((message) => message.includes("Note deleted"))).toBe(true);
  });

  it("delete failure propagates without a success notification", async () => {
    const notifs = new NotificationHub();
    const observed: string[] = [];
    notifs.pending.subscribe((snapshot) => {
      observed.push(...snapshot.map((notification) => notification.message));
    });
    const { vm } = makeVM({ onDelete: async () => { throw new Error("disk full"); } });
    const failed = new NoteVM({
      name: "note",
      model: vm.model,
      hub: new MessageHub(),
      dispatcher: RxDispatcher.immediate(),
      onDelete: async () => { throw new Error("disk full"); },
      notificationHub: notifs,
    });
    failed.construct();
    expect(failed.deleteCommand).toBeInstanceOf(AsyncRelayCommand);

    await expect((failed.deleteCommand as AsyncRelayCommand).executeAsync())
      .rejects.toThrow("disk full");

    expect(observed.some((message) => message.includes("Note deleted"))).toBe(false);
  });
});
