/**
 * Executable form of the guarded-selection recipe in
 * docs/content/primitives/viewmodel-families/composite-family.md. The
 * docs-snippet region is shown there verbatim, dedented, and
 * `make docs-check` keeps them equal. ADR-0425 records why VMx adds no leave
 * guard: the library never asks a child before a switch. No conformance ID
 * (recipe; #1648).
 */
import { describe, expect, it } from "vitest";
import {
  ComponentVM,
  CompositeVM,
  MessageHub,
  RxDispatcher,
  type IDispatcher,
  type IMessageHub,
} from "../../src/index.js";

// docs-snippet:start composite-leave-guard
// Ask the current child before leaving it. True when `next` is current.
async function selectGuarded<VM extends ComponentVM>(
  composite: CompositeVM<VM>,
  next: VM,
  canLeave: (current: VM) => Promise<boolean>,
): Promise<boolean> {
  const from = composite.current;
  if (from === next) return true;
  if (from !== null && !(await canLeave(from))) return false; // Refused.
  // A stale answer: the selection moved, or `next` can no longer be selected.
  if (composite.current !== from || !composite.canSelectComponent(next)) {
    return false;
  }
  composite.selectComponent(next);
  return true;
}
// docs-snippet:end composite-leave-guard

function makeTab(name: string, hub: IMessageHub, dispatcher: IDispatcher): ComponentVM {
  return ComponentVM.builder().name(name).services(hub, dispatcher).build();
}

/** Three constructed tabs, no current child, and a record of current changes. */
function makeTabs() {
  const hub = new MessageHub();
  const dispatcher = RxDispatcher.immediate();
  const a = makeTab("a", hub, dispatcher);
  const b = makeTab("b", hub, dispatcher);
  const c = makeTab("c", hub, dispatcher);
  const changes: (ComponentVM | null)[] = [];
  const tabs = CompositeVM.builder<ComponentVM>()
    .name("tabs")
    .services(hub, dispatcher)
    .children(() => [a, b, c])
    .onCurrentChanged((tab) => {
      changes.push(tab);
    })
    .build();
  tabs.construct();
  return { tabs, a, b, c, changes };
}

/** A guard that answers at once and records the child it was asked about. */
function immediateGuard(consent: boolean) {
  const asked: ComponentVM[] = [];
  const canLeave = (current: ComponentVM): Promise<boolean> => {
    asked.push(current);
    return Promise.resolve(consent);
  };
  return { canLeave, asked };
}

/** A guard whose answer the test gives by hand with `answer`. */
function pendingGuard() {
  const asked: ComponentVM[] = [];
  let resolve: ((consent: boolean) => void) | null = null;
  const canLeave = (current: ComponentVM): Promise<boolean> => {
    asked.push(current);
    return new Promise<boolean>((settle) => {
      resolve = settle;
    });
  };
  const answer = (consent: boolean): void => {
    if (resolve === null) throw new Error("the guard was not asked");
    resolve(consent);
  };
  return { canLeave, asked, answer };
}

describe("composite leave guard recipe", () => {
  it("selects next without asking when no child is current", async () => {
    const { tabs, b, changes } = makeTabs();
    const guard = immediateGuard(false);

    expect(await selectGuarded(tabs, b, guard.canLeave)).toBe(true);

    expect(tabs.current).toBe(b);
    expect(guard.asked).toEqual([]);
    expect(changes).toEqual([b]);
    tabs.dispose();
  });

  it("returns true without asking when next is already current", async () => {
    const { tabs, b, changes } = makeTabs();
    tabs.selectComponent(b);
    changes.length = 0;
    const guard = immediateGuard(false);

    expect(await selectGuarded(tabs, b, guard.canLeave)).toBe(true);

    expect(tabs.current).toBe(b);
    expect(guard.asked).toEqual([]);
    expect(changes).toEqual([]);
    tabs.dispose();
  });

  it("changes nothing when the guard refuses", async () => {
    const { tabs, a, b, changes } = makeTabs();
    tabs.selectComponent(a);
    changes.length = 0;
    const guard = immediateGuard(false);

    expect(await selectGuarded(tabs, b, guard.canLeave)).toBe(false);

    expect(tabs.current).toBe(a);
    expect(guard.asked).toEqual([a]);
    expect(changes).toEqual([]);
    tabs.dispose();
  });

  it("selects next once when the guard consents", async () => {
    const { tabs, a, b, changes } = makeTabs();
    tabs.selectComponent(a);
    changes.length = 0;
    const guard = immediateGuard(true);

    expect(await selectGuarded(tabs, b, guard.canLeave)).toBe(true);

    expect(tabs.current).toBe(b);
    expect(guard.asked).toEqual([a]);
    expect(changes).toEqual([b]);
    tabs.dispose();
  });

  it("ignores a consent that arrives after the selection moved", async () => {
    const { tabs, a, b, c, changes } = makeTabs();
    tabs.selectComponent(a);
    changes.length = 0;
    const guard = pendingGuard();

    const switched = selectGuarded(tabs, b, guard.canLeave);
    tabs.selectComponent(c);
    guard.answer(true);

    expect(await switched).toBe(false);
    expect(tabs.current).toBe(c);
    expect(changes).toEqual([c]);
    tabs.dispose();
  });

  it("lets the first consent win when two switches overlap", async () => {
    const { tabs, a, b, c, changes } = makeTabs();
    tabs.selectComponent(a);
    changes.length = 0;
    const toB = pendingGuard();
    const toC = pendingGuard();

    const first = selectGuarded(tabs, b, toB.canLeave);
    const second = selectGuarded(tabs, c, toC.canLeave);
    expect(toB.asked).toEqual([a]);
    expect(toC.asked).toEqual([a]);
    toC.answer(true);
    expect(await second).toBe(true);
    toB.answer(true);

    expect(await first).toBe(false);
    expect(tabs.current).toBe(c);
    expect(changes).toEqual([c]);
    tabs.dispose();
  });

  it("returns false and does not throw when the composite is disposed meanwhile", async () => {
    const { tabs, a, b, changes } = makeTabs();
    tabs.selectComponent(a);
    changes.length = 0;
    const guard = pendingGuard();

    const switched = selectGuarded(tabs, b, guard.canLeave);
    tabs.dispose();
    guard.answer(true);

    await expect(switched).resolves.toBe(false);
    expect(tabs.current).not.toBe(b);
    expect(changes).toEqual([]);
  });
});
