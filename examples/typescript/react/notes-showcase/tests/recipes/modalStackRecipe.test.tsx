/**
 * Executable form of the modal stack in the React guide
 * (docs/content/integration/react.md, ADR-0458, #1665). The docs-snippet region
 * is shown there verbatim, and `make docs-check` keeps the two equal.
 */
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { StrictMode, useSyncExternalStore, type JSX, type ReactNode } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ModalVM } from "@thekaveh/vmx";

afterEach(cleanup);

// docs-snippet:start react-modal-stack
// App code, not a VMx type. The newest open modal is on top.
type Entry = { readonly key: number; readonly modal: ModalVM<unknown> };

class ModalStack {
  #open: readonly Entry[] = [];
  #nextKey = 0;
  #disposed = false;
  readonly #listeners = new Set<() => void>();

  present<T>(modal: ModalVM<T>): Promise<T> {
    if (this.#disposed) modal.dismiss(modal.cancellationResult); // Nothing draws it.
    // A dismissed modal keeps its result. An open modal gets no second layer.
    if (modal.isDismissed || this.#open.some((entry) => entry.modal === modal)) {
      return modal.completion;
    }
    const entry: Entry = { key: this.#nextKey++, modal };
    // `dismissed` emits inside dismiss(), so the next render no longer lists the modal.
    modal.dismissed.subscribe(() => this.#set(this.#open.filter((other) => other !== entry)));
    this.#set([...this.#open, entry]);
    return modal.completion;
  }

  /** Cancels the open modals, newest first, so that no caller waits forever. */
  dispose(): void {
    this.#disposed = true;
    for (const { modal } of [...this.#open].reverse()) modal.dismiss(modal.cancellationResult);
  }

  readonly subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  readonly getSnapshot = (): readonly Entry[] => this.#open;

  #set(next: readonly Entry[]): void {
    this.#open = next;
    this.#listeners.forEach((listener) => listener());
  }
}

/** Draws the page and, above it, the open modals. Only the top layer takes input. */
function ModalLayer(props: {
  readonly stack: ModalStack;
  readonly children: ReactNode;
  readonly render: (modal: ModalVM<unknown>, topmost: boolean) => ReactNode;
}): JSX.Element {
  const { stack, children, render } = props;
  const open = useSyncExternalStore(stack.subscribe, stack.getSnapshot, stack.getSnapshot);
  const top = open.length - 1;
  return (
    <>
      <div inert={open.length > 0}>{children}</div>
      {open.map(({ key, modal }, index) => (
        // A lower modal stays mounted, so it keeps its state.
        <div key={key} inert={index < top}>
          {render(modal, index === top)}
        </div>
      ))}
    </>
  );
}
// docs-snippet:end react-modal-stack

/** A dialog with one text field, and a button that dismisses its modal. */
function dialog(name: string, modal: ModalVM<unknown>, result: unknown, topmost: boolean): JSX.Element {
  return (
    <div role="dialog" aria-modal="true" aria-label={name} data-topmost={topmost}>
      <input aria-label={`${name} text`} />
      <button onClick={() => modal.dismiss(result)}>{`close ${name}`}</button>
    </div>
  );
}

/** The names of the drawn dialogs from bottom to top; an inert one is in brackets. */
function drawn(): string[] {
  return [...document.querySelectorAll('[role="dialog"]')].map((element) => {
    const name = element.getAttribute("aria-label") ?? "";
    // jsdom does not implement `inert`, so read the attribute that React writes.
    return element.closest("[inert]") === null ? name : `[${name}]`;
  });
}

describe("react recipe: modal stack", () => {
  function setup() {
    const stack = new ModalStack();
    const names = new Map<unknown, readonly [name: string, result: unknown]>();
    const modal = <T,>(name: string, result: T, cancelled: T): ModalVM<T> => {
      const created = new ModalVM<T>(cancelled);
      names.set(created, [name, result]);
      return created;
    };
    const app = (
      <StrictMode>
        <ModalLayer
          stack={stack}
          render={(shown, topmost) => {
            const [name, result] = names.get(shown)!;
            return dialog(name, shown, result, topmost);
          }}
        >
          <main>page</main>
        </ModalLayer>
      </StrictMode>
    );
    const pageIsInert = (): boolean => screen.getByText("page").closest("[inert]") !== null;
    return { stack, modal, view: render(app), app, pageIsInert };
  }

  it("draws a nested confirmation on top and settles both dialogs", async () => {
    const { stack, modal, pageIsInert } = setup();
    const editor = modal("editor", "saved", "cancelled");
    const confirm = modal("confirm", true, false);
    expect(pageIsInert()).toBe(false);

    let saved: Promise<string> | undefined;
    act(() => { saved = stack.present(editor); });
    expect(drawn()).toEqual(["editor"]);
    expect(pageIsInert()).toBe(true);
    fireEvent.change(screen.getByLabelText("editor text"), { target: { value: "draft" } });

    let confirmed: Promise<boolean> | undefined;
    act(() => { confirmed = stack.present(confirm); });
    expect(drawn()).toEqual(["[editor]", "confirm"]);
    const topmost = [...document.querySelectorAll("[data-topmost]")].map((e) => e.getAttribute("data-topmost"));
    expect(topmost).toEqual(["false", "true"]);

    act(() => { fireEvent.click(screen.getByText("close confirm")); });
    expect(drawn()).toEqual(["editor"]); // gone inside dismiss(), before the promise settles
    await expect(confirmed).resolves.toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>("editor text").value).toBe("draft"); // stayed mounted

    act(() => { fireEvent.click(screen.getByText("close editor")); });
    expect(drawn()).toEqual([]);
    expect(pageIsInert()).toBe(false);
    await expect(saved).resolves.toBe("saved");
  });

  it("lists no dismissed modal when dismiss() returns", () => {
    const { stack, modal } = setup();
    const editor = modal("editor", "saved", "cancelled");
    act(() => {
      void stack.present(editor);
      editor.dismiss("saved");
      expect(stack.getSnapshot()).toHaveLength(0);
    });
  });

  it("returns the result of a modal that was dismissed before, and draws nothing", async () => {
    const { stack } = setup();
    let notifications = 0;
    stack.subscribe(() => { notifications += 1; });
    const done = new ModalVM<number>(0);
    done.dismiss(3);
    await expect(stack.present(done)).resolves.toBe(3);
    expect(stack.getSnapshot()).toHaveLength(0);
    expect(notifications).toBe(0);
  });

  it("draws a modal once when it is presented twice", async () => {
    const { stack, modal } = setup();
    const editor = modal("editor", "saved", "cancelled");
    const results: Promise<string>[] = [];
    act(() => { results.push(stack.present(editor), stack.present(editor)); });
    expect(drawn()).toEqual(["editor"]);
    act(() => { editor.dismiss("saved"); });
    expect(drawn()).toEqual([]);
    await expect(Promise.all(results)).resolves.toEqual(["saved", "saved"]);
  });

  it("removes a lower modal that its owner disposes, and keeps the one on top", async () => {
    const { stack, modal, pageIsInert } = setup();
    const editor = modal("editor", "saved", "cancelled");
    const confirm = modal("confirm", true, false);
    let saved: Promise<string> | undefined;
    act(() => { saved = stack.present(editor); });
    act(() => { void stack.present(confirm); });
    fireEvent.change(screen.getByLabelText("confirm text"), { target: { value: "typed" } });
    act(() => { editor.dispose(); });
    expect(drawn()).toEqual(["confirm"]);
    expect(pageIsInert()).toBe(true);
    expect(screen.getByLabelText<HTMLInputElement>("confirm text").value).toBe("typed");
    await expect(saved).resolves.toBe("cancelled");
  });

  it("keeps its modals open while the view is unmounted", () => {
    const { stack, modal, view, app } = setup();
    const editor = modal("editor", "saved", "cancelled");
    act(() => { void stack.present(editor); });
    view.unmount();
    expect(editor.isDismissed).toBe(false);
    render(app);
    expect(drawn()).toEqual(["editor"]);
  });

  it("cancels every open modal on dispose, newest first, and draws no later one", async () => {
    const { stack, modal } = setup();
    const order: string[] = [];
    const results: Promise<string>[] = [];
    act(() => {
      for (const name of ["editor", "confirm"]) {
        const opened = modal(name, "ok", `${name} cancelled`);
        opened.dismissed.subscribe((result) => {
          order.push(result);
          // A caller can react to the cancellation with one more dialog.
          results.push(stack.present(modal("notice", "ok", `${name} notice cancelled`)));
        });
        results.push(stack.present(opened));
      }
    });
    act(() => { stack.dispose(); }); // Once: a second call would also cancel a notice left open.
    expect(order).toEqual(["confirm cancelled", "editor cancelled"]);
    expect(drawn()).toEqual([]);
    await expect(Promise.all(results)).resolves.toEqual([
      "editor cancelled",
      "confirm cancelled",
      "confirm notice cancelled",
      "editor notice cancelled",
    ]);
    act(() => { stack.dispose(); });
    expect(order).toHaveLength(2);
  });
});
