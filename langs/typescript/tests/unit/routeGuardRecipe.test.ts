/**
 * Executable form of the route leave-guard recipe in
 * docs/content/primitives/viewmodel-families/specialized/discriminator-vm.md (#403).
 * The docs-snippet region is shown there verbatim, dedented, and `make docs-check`
 * keeps it equal. No conformance ID: this is a recipe over DiscriminatorVM.
 */
import { describe, expect, it } from "vitest";
import {
  DiscriminatorVM,
  FormVM,
  MessageHub,
  type IDialogService,
} from "../../src/index.js";

// docs-snippet:start route-leave-guard
// The app keeps its route table. The discriminator holds the active route key.
async function leaveTo<TKey>(
  route: DiscriminatorVM<TKey>,
  next: TKey,
  form: { readonly isDirty: boolean },
  dialogs: IDialogService,
): Promise<boolean> {
  if (route.isActive(next)) return true;
  if (form.isDirty && !(await dialogs.confirm("Discard unsaved changes?"))) {
    return false; // Denied: the active key and the router stay as they are.
  }
  route.setActiveKey(next);
  return route.isActive(next); // False when the route was disposed meanwhile.
}

// docs-snippet:end route-leave-guard

function fakeDialogs(confirm: () => Promise<boolean>) {
  let calls = 0;
  const service = new Proxy<Record<string, unknown>>({}, {
    get: (_target, property) => {
      if (property === "confirm") {
        return () => {
          calls += 1;
          return confirm();
        };
      }
      return () => {
        throw new Error(`unexpected dialog call: ${String(property)}`);
      };
    },
  }) as unknown as IDialogService;
  return { service, calls: () => calls };
}

function realDirtyForm(): FormVM<{ readonly title: string }> {
  const form = new FormVM<{ readonly title: string }>({
    initial: { title: "a" },
    persister: () => Promise.resolve(),
    hub: new MessageHub(),
  });
  form.setModel({ title: "b" });
  return form;
}

const clean = { isDirty: false };
const dirty = { isDirty: true };

describe("route leave guard recipe", () => {
  it("a clean form changes the key with no prompt and one emission", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    const emitted: string[] = [];
    route.activeChanged.subscribe((key) => emitted.push(key));
    const dialogs = fakeDialogs(() => Promise.resolve(false));
    expect(await leaveTo(route, "drafts", clean, dialogs.service)).toBe(true);
    expect(route.activeKey).toBe("drafts");
    expect(dialogs.calls()).toBe(0);
    expect(emitted).toEqual(["drafts"]);
    route.dispose();
  });

  it("a dirty form that is denied keeps the key and emits nothing", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    const emitted: string[] = [];
    route.activeChanged.subscribe((key) => emitted.push(key));
    const dialogs = fakeDialogs(() => Promise.resolve(false));
    expect(await leaveTo(route, "drafts", dirty, dialogs.service)).toBe(false);
    expect(route.activeKey).toBe("inbox");
    expect(dialogs.calls()).toBe(1);
    expect(emitted).toEqual([]);
    route.dispose();
  });

  it("a dirty form with consent changes the key once, using a real FormVM", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    const emitted: string[] = [];
    route.activeChanged.subscribe((key) => emitted.push(key));
    const form = realDirtyForm();
    expect(form.isDirty).toBe(true);
    const dialogs = fakeDialogs(() => Promise.resolve(true));
    expect(await leaveTo(route, "drafts", form, dialogs.service)).toBe(true);
    expect(route.activeKey).toBe("drafts");
    expect(dialogs.calls()).toBe(1);
    expect(emitted).toEqual(["drafts"]);
    route.dispose();
  });

  it("the active key returns true with no prompt and no emission", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    const emitted: string[] = [];
    route.activeChanged.subscribe((key) => emitted.push(key));
    const dialogs = fakeDialogs(() => Promise.resolve(false));
    expect(await leaveTo(route, "inbox", dirty, dialogs.service)).toBe(true);
    expect(dialogs.calls()).toBe(0);
    expect(emitted).toEqual([]);
    route.dispose();
  });

  it("a leave abandons the modal frames saved before it (DISC-009)", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    route.modalOpen("settings");
    expect(route.modalDepth).toBe(1);
    const dialogs = fakeDialogs(() => Promise.resolve(false));
    expect(await leaveTo(route, "drafts", clean, dialogs.service)).toBe(true);
    expect(route.activeKey).toBe("drafts");
    expect(route.modalDepth).toBe(0);
    route.dispose();
  });

  it("disposing the discriminator while the prompt is open returns false, quietly", async () => {
    const route = new DiscriminatorVM<string>("inbox");
    const emitted: string[] = [];
    route.activeChanged.subscribe((key) => emitted.push(key));
    let answer!: (value: boolean) => void;
    const dialogs = fakeDialogs(() => new Promise<boolean>((resolve) => (answer = resolve)));
    const pending = leaveTo(route, "drafts", dirty, dialogs.service);
    route.dispose();
    answer(true);
    expect(await pending).toBe(false);
    expect(emitted).toEqual([]);
  });
});
