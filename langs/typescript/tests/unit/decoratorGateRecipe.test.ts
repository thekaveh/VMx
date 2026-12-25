// A recipe shown in docs/content/primitives/command-families.md.
// `make docs-check` keeps the page equal to the docs-snippet region.
// No conformance ID (a recipe; ADR-0356, #372).
import { describe, expect, it } from "vitest";
import { merge, Subject } from "rxjs";
import { RelayCommand, type ICommand } from "../../src/index.js";

describe("gate a borrowed command on a host input (ADR-0356)", () => {
  it("raises once per host event and once per inner raise", () => {
    const host = { isOnline: false };
    const onlineChanged = new Subject<void>();
    const innerTrigger = new Subject<void>();
    let saves = 0;
    const save: ICommand = RelayCommand.builder()
      .predicate(() => true)
      .task(() => { saves++; })
      .triggers(innerTrigger)
      .build();
    // docs-snippet:start decorator-gate
    const gated = RelayCommand.builder()
      .predicate(() => host.isOnline && save.canExecute())
      .task(() => save.execute())
      .triggers(merge(save.canExecuteChanged, onlineChanged))
      .build();
    // docs-snippet:end decorator-gate
    let raises = 0;
    let innerRaises = 0;
    const sub = gated.canExecuteChanged.subscribe(() => raises++);
    const innerSub = save.canExecuteChanged.subscribe(() => innerRaises++);
    expect(gated.canExecute()).toBe(false);
    expect(raises).toBe(0);
    host.isOnline = true;
    onlineChanged.next();
    expect(raises).toBe(1);
    expect(innerRaises).toBe(0);
    expect(gated.canExecute()).toBe(true);
    innerTrigger.next();
    expect(raises).toBe(2);
    gated.execute();
    expect(saves).toBe(1);
    gated.dispose();
    const after = raises;
    onlineChanged.next();
    innerTrigger.next();
    expect(raises).toBe(after);
    expect(onlineChanged.observed).toBe(false);
    sub.unsubscribe();
    innerSub.unsubscribe();
  });
});
