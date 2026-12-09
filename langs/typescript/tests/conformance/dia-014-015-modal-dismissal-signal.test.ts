import { describe, expect, it } from "vitest";
import { ModalVM } from "../../src/index.js";
import { captureRxUnhandledErrors } from "../setup.js";

describe("DIA-014", () => {
  it("dismissed emits the result once inside dismiss, then completes", () => {
    const modal = new ModalVM("cancel");
    const seen: Array<{ value: string; isDismissed: boolean; result: string | null }> = [];
    let completed = false;
    modal.dismissed.subscribe({
      next: (value) => seen.push({ value, isDismissed: modal.isDismissed, result: modal.result }),
      complete: () => {
        completed = true;
      },
    });

    modal.dismiss("r");

    // Delivered before dismiss returned, with isDismissed and result already set.
    expect(seen).toEqual([{ value: "r", isDismissed: true, result: "r" }]);
    expect(completed).toBe(true);
  });

  it("a later dismiss or dispose delivers nothing", () => {
    const modal = new ModalVM("cancel");
    const seen: string[] = [];
    modal.dismissed.subscribe((value) => seen.push(value));

    modal.dismiss("r");
    modal.dismiss("later");
    modal.dispose();

    expect(seen).toEqual(["r"]);
    expect(modal.result).toBe("r");
  });

  it("dispose on an undismissed modal delivers the cancellation result", () => {
    const modal = new ModalVM("cancel");
    const seen: string[] = [];
    modal.dismissed.subscribe((value) => seen.push(value));

    modal.dispose();

    expect(seen).toEqual(["cancel"]);
  });

  it("a presenter drops the dismissed modal in the same turn", () => {
    const modal = new ModalVM("cancel");
    const stack: Array<ModalVM<string>> = [modal];
    modal.dismissed.subscribe(() => {
      stack.splice(stack.indexOf(modal), 1);
    });

    modal.dismiss("r");

    // No await between dismiss and the check: the presenter stack is already empty.
    expect(stack).toEqual([]);
  });
});

describe("DIA-015", () => {
  it("a late subscriber receives the stored result at once, then completion", () => {
    const modal = new ModalVM("cancel");
    modal.dismiss("r");
    const seen: string[] = [];
    let completed = false;

    modal.dismissed.subscribe({
      next: (value) => seen.push(value),
      complete: () => {
        completed = true;
      },
    });

    expect(seen).toEqual(["r"]);
    expect(completed).toBe(true);
  });

  it("a failing subscriber is reported, and the other subscriber still receives the result", async () => {
    const reports = captureRxUnhandledErrors();
    const modal = new ModalVM("cancel");
    const seen: string[] = [];
    modal.dismissed.subscribe(() => {
      throw new Error("boom");
    });
    modal.dismissed.subscribe((value) => seen.push(value));

    // Reaching the next line means dismiss returned normally.
    modal.dismiss("r");

    expect(modal.result).toBe("r");
    expect(seen).toEqual(["r"]);
    // rxjs reports the failure on a macrotask, so drain the queue first.
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toHaveLength(1);
  });

  it("a failing completion is reported, and the other subscriber still completes", async () => {
    const reports = captureRxUnhandledErrors();
    const modal = new ModalVM("cancel");
    const seen: string[] = [];
    let completed = false;
    modal.dismissed.subscribe({
      complete: () => {
        throw new Error("completion boom");
      },
    });
    modal.dismissed.subscribe({
      next: (value) => seen.push(value),
      complete: () => {
        completed = true;
      },
    });

    // Reaching the next line means dismiss returned normally.
    modal.dismiss("r");

    expect(seen).toEqual(["r"]);
    expect(completed).toBe(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(reports).toHaveLength(1);
  });
});
