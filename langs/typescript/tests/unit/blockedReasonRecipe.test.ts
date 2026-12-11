/**
 * Executable form of the blocked-reason recipe in
 * docs/content/primitives/command-families.md. The docs-snippet region is
 * shown there verbatim, dedented, and `make docs-check` keeps them equal.
 * Spec 04 §5.1 and ADR-0330 state the rules; CMD-027 and CMD-028 cover them.
 * No conformance ID (recipe; #616).
 */
import { describe, expect, it } from "vitest";
import { Subject } from "rxjs";
import { RelayCommand } from "../../src/index.js";

describe("blocked reason recipe", () => {
  it("a view shows the reason and enables the button from one command", () => {
    // docs-snippet:start blocked-reason
    let credits = 40;
    const creditsChanged = new Subject<void>();
    const buy = RelayCommand.builder()
      .task(() => {
        credits -= 100;
      })
      .blockedReason(() => (credits < 100 ? "Not enough credits" : null))
      .triggers(creditsChanged)
      .build();

    // The view re-reads the gate and the reason on each notification.
    const buyButton = { enabled: false, tooltip: "" };
    buy.canExecuteChanged.subscribe(() => {
      buyButton.enabled = buy.canExecute();
      buyButton.tooltip = buy.blockedReason() ?? "";
    });

    creditsChanged.next(); // still short: disabled, with the reason as tooltip
    credits = 120;
    creditsChanged.next(); // enough credits: enabled, no tooltip
    // docs-snippet:end blocked-reason

    expect(buyButton).toEqual({ enabled: true, tooltip: "" });
    buy.execute();
    expect(credits).toBe(20);
  });
});
