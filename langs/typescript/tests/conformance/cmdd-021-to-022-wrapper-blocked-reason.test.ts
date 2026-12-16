// Conformance tests: CMDD-021 and CMDD-022 — the command wrappers forward the
// blocked reason. See spec/04-commands.md §8.1 to §8.3 and ADR-0331.
import { describe, expect, it, vi } from "vitest";

import {
  CompositeCommand,
  ConfirmationDecoratorCommand,
  DecoratorCommand,
  RelayCommand,
  type ICommand,
} from "../../src/index.js";

describe("CMDD-021", () => {
  it("a decorator and a confirmation decorator report their inner command's reason, and null once disposed", () => {
    const wrappers: [string, (inner: ICommand) => DecoratorCommand | ConfirmationDecoratorCommand][] = [
      ["decorator", (inner) => new DecoratorCommand(inner)],
      ["confirmation", (inner) => new ConfirmationDecoratorCommand(inner, () => Promise.resolve(true))],
    ];

    for (const [kind, wrap] of wrappers) {
      const reason = vi.fn(() => "locked");
      const inner = RelayCommand.builder().task(() => {}).blockedReason(reason).build();
      const wrapper = wrap(inner);
      expect(wrapper.blockedReason(), kind).toBe("locked");

      wrapper.dispose();
      const readsBefore = reason.mock.calls.length;
      expect(wrapper.blockedReason(), `${kind} after disposal`).toBeNull();
      expect(reason.mock.calls.length, `${kind} reads no inner reason after disposal`).toBe(readsBefore);
    }
  });
});

describe("CMDD-022", () => {
  it("a composite reports a reason only while every child is blocked, taking the first non-null child reason in order", () => {
    let bReason: string | null = "b";
    const a = RelayCommand.builder().task(() => {}).blockedReason(() => "a").build();
    const b = RelayCommand.builder().task(() => {}).blockedReason(() => bReason).build();
    const composite = new CompositeCommand(a, b);

    expect(composite.canExecute()).toBe(false);
    expect(composite.blockedReason()).toBe("a");

    bReason = null;
    b.raiseCanExecuteChanged();

    expect(composite.canExecute()).toBe(true);
    expect(composite.blockedReason()).toBeNull();

    // A child blocked by its predicate alone has no reason to report, so the
    // reason comes from the next child in order.
    const idle = RelayCommand.builder().task(() => {}).predicate(() => false).build();
    const skipping = new CompositeCommand(idle, a);
    expect(skipping.blockedReason()).toBe("a");

    // A disposed composite reports no reason, though its child is still blocked.
    skipping.dispose();
    expect(skipping.blockedReason()).toBeNull();
  });
});
