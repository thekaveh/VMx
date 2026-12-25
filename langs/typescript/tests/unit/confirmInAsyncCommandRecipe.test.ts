/**
 * Single-flight, cancellable confirmation without a new wrapper (ADR-0361).
 * The docs-snippet regions are shown verbatim, dedented, in the "Confirming
 * Async Work" subsection of docs/content/primitives/command-families.md.
 */
import { describe, expect, it } from "vitest";
import { AsyncRelayCommand, ModalVM } from "../../src/index.js";

function setup() {
  const answers: ((ok: boolean) => void)[] = [];
  const dialogs = {
    confirm: (_message: string): Promise<boolean> =>
      new Promise<boolean>((resolve) => answers.push(resolve)),
  };
  const note = { canDelete: true };
  const deleted: AbortSignal[] = [];
  let fail = false;
  const api = {
    deleteNote: (signal: AbortSignal): Promise<void> => {
      deleted.push(signal);
      return fail ? Promise.reject(new Error("offline")) : Promise.resolve();
    },
  };

  // docs-snippet:start confirm-in-task
  const deleteNote = AsyncRelayCommand.builder()
    .predicate(() => note.canDelete)
    .task(async (signal) => {
      const confirmed = await dialogs.confirm("Delete this note?");
      // Cancelled, disposed, or no longer allowed while the prompt was open.
      if (!confirmed || signal.aborted || !note.canDelete) return;
      await api.deleteNote(signal);
    })
    .build();
  // docs-snippet:end confirm-in-task

  return { answers, note, deleted, deleteNote, setFail: () => (fail = true) };
}

describe("confirm inside an async command (ADR-0361)", () => {
  it("opens one prompt for two rapid calls", async () => {
    const { answers, deleted, deleteNote } = setup();
    const first = deleteNote.executeAsync();
    await deleteNote.executeAsync();
    expect(answers.length).toBe(1);
    answers[0]?.(true);
    await first;
    expect(deleted.length).toBe(1);
  });

  it("starts nothing when cancelled or disposed during the prompt", async () => {
    for (const stop of ["cancel", "dispose"] as const) {
      const { answers, deleted, deleteNote } = setup();
      const run = deleteNote.executeAsync();
      if (stop === "cancel") deleteNote.cancel();
      else deleteNote.dispose();
      answers[0]?.(true);
      await run;
      expect(deleted.length).toBe(0);
      expect(deleteNote.isExecuting).toBe(false);
    }
  });

  it("skips when the command stopped being allowed during the prompt", async () => {
    const { answers, note, deleted, deleteNote } = setup();
    const run = deleteNote.executeAsync();
    note.canDelete = false;
    answers[0]?.(true);
    await run;
    expect(deleted.length).toBe(0);
  });

  it("rejects the awaiter once on a fault and emits nothing on errors", async () => {
    const { answers, deleteNote, setFail } = setup();
    setFail();
    const errors: unknown[] = [];
    deleteNote.errors.subscribe((e) => errors.push(e));
    const run = deleteNote.executeAsync();
    answers[0]?.(true);
    await expect(run).rejects.toThrow("offline");
    expect(errors).toEqual([]);
  });

  it("closes a modal prompt when the command is cancelled", async () => {
    const opened: ModalVM<boolean>[] = [];
    const host = {
      present: (modal: ModalVM<boolean>): Promise<boolean> => {
        opened.push(modal);
        return modal.completion;
      },
    };
    let deletes = 0;
    const api = {
      deleteNote: (_signal: AbortSignal): Promise<void> => {
        deletes += 1;
        return Promise.resolve();
      },
    };

    // docs-snippet:start confirm-closable
    const deleteNote = AsyncRelayCommand.builder()
      .task(async (signal) => {
        const modal = new ModalVM<boolean>(false);
        // A cancel or dispose closes the prompt with its cancellation result.
        signal.addEventListener("abort", () => modal.dispose(), { once: true });
        if (!(await host.present(modal)) || signal.aborted) return;
        await api.deleteNote(signal);
      })
      .build();
    // docs-snippet:end confirm-closable

    const run = deleteNote.executeAsync();
    deleteNote.cancel();
    await run;
    expect(opened[0]?.isDismissed).toBe(true);
    expect(deletes).toBe(0);
    // The host stays usable: the command closed only its own modal.
    const again = deleteNote.executeAsync();
    expect(opened).toHaveLength(2);
    expect(opened[1]?.isDismissed).toBe(false);
    opened[1]?.dismiss(true);
    await again;
    expect(deletes).toBe(1);
  });
});
