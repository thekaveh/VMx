// Conformance tests: CMD-026 — withParameter (spec/04-commands.md §9.5, ADR-0329).

import { describe, expect, it } from "vitest";
import { RelayCommandOf } from "../../src/commands/index.js";
import { confirm, withParameter } from "../../src/commands/fluent.js";

describe("CMD-026", () => {
  it("withParameter reads its source at call time and composes with the wrappers", async () => {
    let selected = "locked";
    const received: string[] = [];
    const remove = RelayCommandOf.builder<string>()
      .predicate((tag) => tag !== "locked")
      .task((tag) => {
        received.push(tag);
      })
      .build();
    const bound = withParameter(remove, () => selected);
    let notes = 0;
    bound.canExecuteChanged.subscribe(() => {
      notes += 1;
    });

    selected = "locked";
    expect(bound.canExecute()).toBe(false);

    selected = "beta";
    bound.execute();
    selected = "gamma";
    await confirm(bound, () => Promise.resolve(true)).executeAsync();
    expect(received).toEqual(["beta", "gamma"]);

    remove.raiseCanExecuteChanged();
    expect(notes).toBe(1);

    bound.dispose();
    expect(bound.canExecute()).toBe(false);
    remove.execute("delta");
    expect(received).toEqual(["beta", "gamma", "delta"]);
  });
});
