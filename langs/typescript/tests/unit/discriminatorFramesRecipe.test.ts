/**
 * Executable form of the "keeping data per modal" recipe in
 * docs/content/primitives/viewmodel-families/specialized/discriminator-vm.md.
 * The docs-snippet region is shown there verbatim, dedented, and
 * `make docs-check` keeps them equal. No conformance ID (recipe; #143).
 */
import { describe, expect, it } from "vitest";
import { DiscriminatorVM } from "../../src/index.js";

// docs-snippet:start modal-frames
/** Keeps one consumer frame per open modal of a DiscriminatorVM. */
class ModalFrames<TKey, TFrame> {
  readonly #mode: DiscriminatorVM<TKey>;
  readonly #frames: TFrame[] = [];

  constructor(mode: DiscriminatorVM<TKey>) {
    this.#mode = mode;
  }

  /** Open every modal through this method, so each one has a frame. */
  open(modalKey: TKey, frame: TFrame): void {
    this.#trim();
    this.#frames.push(frame); // before the open, so change handlers see it
    this.#mode.modalOpen(modalKey);
    this.#trim(); // a disposed discriminator ignores the open
  }

  /** Close the innermost modal and return its frame. */
  close(): TFrame | undefined {
    this.#trim();
    if (this.#mode.modalDepth === 0) return undefined;
    const frame = this.#frames.pop(); // before the close, for the same reason
    this.#mode.modalClose();
    return frame;
  }

  /** The frame of the innermost open modal. */
  peek(): TFrame | undefined {
    this.#trim();
    return this.#frames[this.#frames.length - 1];
  }

  // setActiveKey, clearModals and dispose empty the stack: drop freed frames.
  #trim(): void {
    if (this.#frames.length > this.#mode.modalDepth) {
      this.#frames.length = this.#mode.modalDepth;
    }
  }
}
// docs-snippet:end modal-frames

interface Frame {
  title: string;
}

function collect<TKey>(mode: DiscriminatorVM<TKey>): TKey[] {
  const seen: TKey[] = [];
  mode.activeChanged.subscribe((key) => seen.push(key));
  return seen;
}

describe("DiscriminatorVM modal frames recipe", () => {
  it("restores keys and returns frames last-in-first-out", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);

    frames.open("a", { title: "A" });
    frames.open("b", { title: "B" });

    expect(frames.peek()).toEqual({ title: "B" });
    expect(frames.close()).toEqual({ title: "B" });
    expect(mode.activeKey).toBe("a");
    expect(frames.close()).toEqual({ title: "A" });
    expect(mode.activeKey).toBe("list");
  });

  it("closing with no modal returns undefined and emits nothing", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);
    const seen = collect(mode);

    expect(frames.close()).toBeUndefined();
    expect(seen).toEqual([]);
    expect(mode.activeKey).toBe("list");
  });

  it("a non-modal set drops every frame", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);
    frames.open("a", { title: "A" });
    frames.open("b", { title: "B" });

    mode.setActiveKey("detail");

    expect(frames.peek()).toBeUndefined();
    expect(frames.close()).toBeUndefined();
    expect(mode.activeKey).toBe("detail");
  });

  it("clearModals and dispose drop frames", () => {
    const cleared = new DiscriminatorVM("list");
    const clearedFrames = new ModalFrames<string, Frame>(cleared);
    clearedFrames.open("a", { title: "A" });
    clearedFrames.open("b", { title: "B" });

    cleared.clearModals();

    expect(clearedFrames.peek()).toBeUndefined();
    expect(clearedFrames.close()).toBeUndefined();
    expect(cleared.activeKey).toBe("b");

    const disposed = new DiscriminatorVM("list");
    const disposedFrames = new ModalFrames<string, Frame>(disposed);
    disposedFrames.open("a", { title: "A" });
    disposedFrames.open("b", { title: "B" });

    disposed.dispose();

    expect(disposedFrames.peek()).toBeUndefined();
    expect(disposedFrames.close()).toBeUndefined();

    disposedFrames.open("x", { title: "X" });

    expect(disposedFrames.peek()).toBeUndefined();
    expect(disposed.modalDepth).toBe(0);
  });

  it("retarget the only modal", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);
    frames.open("dialog", { title: "Dialog" });
    const seen = collect(mode);

    mode.setActiveKey("detail");

    expect(seen).toEqual(["detail"]);
    expect(mode.modalDepth).toBe(0);
    expect(frames.peek()).toBeUndefined();
  });

  it("keeps one frame per modal when a change handler opens a modal during a close", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);
    frames.open("a", { title: "A" });
    frames.open("b", { title: "B" });
    const subscription = mode.activeChanged.subscribe((key) => {
      if (key === "a") frames.open("c", { title: "C" });
    });

    expect(frames.close()).toEqual({ title: "B" });
    subscription.unsubscribe();

    expect(mode.activeKey).toBe("c");
    expect(mode.modalDepth).toBe(2);
    expect(frames.peek()).toEqual({ title: "C" });
    expect(frames.close()).toEqual({ title: "C" });
    expect(frames.close()).toEqual({ title: "A" });
    expect(mode.activeKey).toBe("list");
  });

  it("keeps one frame per modal when a change handler closes a modal during an open", () => {
    const mode = new DiscriminatorVM("list");
    const frames = new ModalFrames<string, Frame>(mode);
    frames.open("a", { title: "A" });
    const closed: (Frame | undefined)[] = [];
    const subscription = mode.activeChanged.subscribe((key) => {
      if (key === "b") closed.push(frames.close());
    });

    frames.open("b", { title: "B" });
    subscription.unsubscribe();

    expect(closed).toEqual([{ title: "B" }]);
    expect(mode.activeKey).toBe("a");
    expect(mode.modalDepth).toBe(1);
    expect(frames.peek()).toEqual({ title: "A" });
  });
});
