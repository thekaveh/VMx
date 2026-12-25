// Checked recipe for docs/content/primitives/command-families.md, "Awaited And Confirmed Save And Delete Per Item" (#1652).
import { describe, expect, it } from "vitest";
import { AsyncRelayCommand, type IDialogService, NullDialogService } from "../../src/index.js";

interface Note {
  readonly id: string;
  readonly title: string;
}

class FakeRepository {
  readonly saved: string[] = [];
  readonly deleted: string[] = [];
  failSave = false;

  async save(note: Note): Promise<void> {
    await Promise.resolve();
    if (this.failSave) throw new Error("disk full");
    this.saved.push(note.id);
  }

  async delete(id: string): Promise<void> {
    await Promise.resolve();
    this.deleted.push(id);
  }
}

function approvingDialog(prompts: string[]): IDialogService {
  const fallback = NullDialogService.INSTANCE;
  return {
    pickFileToOpen: (...args) => fallback.pickFileToOpen(...args),
    pickFileToSave: (...args) => fallback.pickFileToSave(...args),
    confirm: (message) => {
      prompts.push(message);
      return Promise.resolve(true);
    },
    notify: (...args) => fallback.notify(...args),
  };
}

function buildNoteCommands(
  note: Note,
  repository: FakeRepository,
  services: { dialog: IDialogService },
): { saveCommand: AsyncRelayCommand; deleteCommand: AsyncRelayCommand } {
  // docs-snippet:start awaited-confirmed-crud
  const saveCommand = AsyncRelayCommand.builder()
    .task(async () => {
      await repository.save(note);
    })
    .build();
  const deleteCommand = AsyncRelayCommand.builder()
    .task(async (signal) => {
      // Read the dialog service when the user deletes, not when the note is built.
      const confirmed = await services.dialog.confirm(`Delete "${note.title}"?`);
      if (!confirmed || signal.aborted) return;
      await repository.delete(note.id);
    })
    .build();
  // docs-snippet:end awaited-confirmed-crud
  return { saveCommand, deleteCommand };
}

describe("awaited and confirmed per-item CRUD recipe", () => {
  const note: Note = { id: "n1", title: "Groceries" };

  it("awaits the save and rejects on a failed save", async () => {
    const repository = new FakeRepository();
    const { saveCommand } = buildNoteCommands(note, repository, {
      dialog: NullDialogService.INSTANCE,
    });
    await saveCommand.executeAsync();
    expect(repository.saved).toEqual(["n1"]);
    repository.failSave = true;
    await expect(saveCommand.executeAsync()).rejects.toThrow("disk full");
  });

  it("uses the dialog service current at delete time", async () => {
    const repository = new FakeRepository();
    const services: { dialog: IDialogService } = { dialog: NullDialogService.INSTANCE };
    const { deleteCommand } = buildNoteCommands(note, repository, services);
    await deleteCommand.executeAsync();
    expect(repository.deleted).toEqual([]);
    const prompts: string[] = [];
    services.dialog = approvingDialog(prompts);
    await deleteCommand.executeAsync();
    expect(prompts).toEqual(['Delete "Groceries"?']);
    expect(repository.deleted).toEqual(["n1"]);
  });

  it("asks once when the delete is invoked twice", async () => {
    const repository = new FakeRepository();
    const prompts: string[] = [];
    const { deleteCommand } = buildNoteCommands(note, repository, {
      dialog: approvingDialog(prompts),
    });
    await Promise.all([deleteCommand.executeAsync(), deleteCommand.executeAsync()]);
    expect(prompts).toEqual(['Delete "Groceries"?']);
    expect(repository.deleted).toEqual(["n1"]);
  });
});
