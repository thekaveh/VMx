/**
 * Executable form of the N-way choice recipe in
 * docs/content/primitives/viewmodel-families/specialized/modal-vm.md. The
 * docs-snippet region is shown there verbatim, and `make docs-check` keeps the
 * two equal. ADR-0453 records why VMx ships no choice modal type. Spec 19 §3
 * and DIA-009 to DIA-015 state the modal rules. No conformance ID (recipe;
 * #619).
 */
import { describe, expect, it } from "vitest";
import {
  ModalVM,
  NullDialogService,
  RelayCommandOf,
  type IModalDialogService,
} from "../../src/index.js";

// docs-snippet:start choice-modal
type Choice = "save" | "discard" | "cancel";

interface PromptOption {
  readonly value: Choice;
  readonly label: string;
  readonly enabled: boolean;
}

class UnsavedChangesVM {
  readonly prompt = "Unsaved changes";
  readonly modal = new ModalVM<Choice>("cancel");
  readonly options: readonly PromptOption[];
  readonly select: RelayCommandOf<Choice>;

  constructor(options: readonly PromptOption[]) {
    this.options = options;
    this.select = RelayCommandOf.builder<Choice>()
      .predicate(
        (choice) =>
          !this.modal.isDismissed &&
          this.options.some((option) => option.value === choice && option.enabled),
      )
      .task((choice) => this.modal.dismiss(choice))
      // The host, a cancel or a disposal can also dismiss the modal.
      .triggers(this.modal.dismissed)
      .build();
  }

  dispose(): void {
    this.modal.dispose(); // Without a choice, the result is "cancel".
    this.select.dispose();
  }
}

/** Presents the prompt, and disposes the view-model after the result. */
async function askUnsavedChanges(
  vm: UnsavedChangesVM,
  dialogs: IModalDialogService,
): Promise<Choice> {
  try {
    return await dialogs.present(vm.modal); // No dialog service: vm.modal.completion
  } finally {
    vm.dispose();
  }
}
// docs-snippet:end choice-modal

const save: PromptOption = { value: "save", label: "Save", enabled: true };
const discard: PromptOption = { value: "discard", label: "Discard", enabled: true };

/** The view-model, and what a view that is bound to `select` reads on each notification. */
function openPrompt(options: readonly PromptOption[] = [save, discard]) {
  const vm = new UnsavedChangesVM(options);
  const saveEnabled: boolean[] = [];
  vm.select.canExecuteChanged.subscribe(() => saveEnabled.push(vm.select.canExecute("save")));
  return { vm, saveEnabled };
}

/** A host that answers a presented modal with `answer`. */
function hostThat(answer: <T>(modal: ModalVM<T>) => Promise<T>): IModalDialogService {
  return {
    pickFileToOpen: () => Promise.resolve(null),
    pickFileToSave: () => Promise.resolve(null),
    confirm: () => Promise.resolve(false),
    notify: () => Promise.resolve(),
    present: answer,
  };
}

describe("N-way choice modal recipe (ADR-0453)", () => {
  it("completes with the chosen value", async () => {
    const { vm } = openPrompt();
    vm.select.execute("save");
    await expect(vm.modal.completion).resolves.toBe("save");
  });

  it("refuses a second choice", async () => {
    const { vm } = openPrompt();
    vm.select.execute("save");
    expect(vm.select.canExecute("save")).toBe(false);
    vm.select.execute("discard");
    await expect(vm.modal.completion).resolves.toBe("save");
  });

  it("refuses an unknown value", () => {
    const { vm } = openPrompt();
    const other = "other" as Choice;
    expect(vm.select.canExecute(other)).toBe(false);
    vm.select.execute(other);
    expect(vm.modal.isDismissed).toBe(false);
  });

  it("refuses a disabled option and still takes an enabled one", async () => {
    const { vm } = openPrompt([{ ...save, enabled: false }, discard]);
    expect(vm.select.canExecute("save")).toBe(false);
    vm.select.execute("save");
    expect(vm.modal.isDismissed).toBe(false);
    vm.select.execute("discard");
    await expect(vm.modal.completion).resolves.toBe("discard");
  });

  it("completes with the cancellation result when it is disposed before a choice", async () => {
    const { vm } = openPrompt();
    vm.dispose();
    await expect(vm.modal.completion).resolves.toBe("cancel");
    expect(vm.select.canExecute("save")).toBe(false);
  });

  it("keeps the choice when it is disposed after it", async () => {
    const { vm } = openPrompt();
    vm.select.execute("save");
    vm.dispose();
    await expect(vm.modal.completion).resolves.toBe("save");
  });

  it("notifies a bound view once for a choice", () => {
    const { vm, saveEnabled } = openPrompt();
    vm.select.execute("save");
    expect(saveEnabled).toEqual([false]);
  });

  it("notifies a bound view when something else dismisses the modal", () => {
    const { vm, saveEnabled } = openPrompt();
    vm.modal.dismiss(vm.modal.cancellationResult);
    expect(saveEnabled).toEqual([false]);
  });

  it("ignores a choice that a subscriber makes during a choice", async () => {
    const { vm } = openPrompt();
    vm.modal.dismissed.subscribe(() => vm.select.execute("discard"));
    vm.select.canExecuteChanged.subscribe(() => vm.select.execute("discard"));
    vm.select.execute("save");
    await expect(vm.modal.completion).resolves.toBe("save");
  });

  it("allows a disposal from a subscriber during a choice", async () => {
    const { vm } = openPrompt();
    let completed = 0;
    vm.select.canExecuteChanged.subscribe({ complete: () => (completed += 1) });
    vm.modal.dismissed.subscribe(() => vm.dispose());
    vm.select.execute("save");
    await expect(vm.modal.completion).resolves.toBe("save");
    expect(completed).toBe(1);
  });

  it("resolves with the cancellation result through the null dialog service", async () => {
    const { vm, saveEnabled } = openPrompt();
    await expect(NullDialogService.INSTANCE.present(vm.modal)).resolves.toBe("cancel");
    expect(saveEnabled).toEqual([false]);
  });

  it("disposes the view-model after the presented choice", async () => {
    const { vm } = openPrompt();
    let completed = 0;
    vm.select.canExecuteChanged.subscribe({ complete: () => (completed += 1) });
    const answer = askUnsavedChanges(vm, hostThat((modal) => modal.completion));
    vm.select.execute("discard");
    expect(completed).toBe(0);
    await expect(answer).resolves.toBe("discard");
    expect(completed).toBe(1);
  });

  it("disposes the view-model when the host fails", async () => {
    const { vm } = openPrompt();
    let completed = 0;
    vm.select.canExecuteChanged.subscribe({ complete: () => (completed += 1) });
    const answer = askUnsavedChanges(
      vm,
      hostThat(() => Promise.reject(new Error("no window"))),
    );
    await expect(answer).rejects.toThrow("no window");
    await expect(vm.modal.completion).resolves.toBe("cancel");
    expect(completed).toBe(1);
  });
});
