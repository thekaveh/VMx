// Conformance tests: DISC-011 — activeChanged delivers nested key changes in order.
// See spec/22 (DiscriminatorVM) and ADR-0474 §2.

import { describe, expect, it } from "vitest";
import { DiscriminatorVM } from "../../src/index.js";

describe("DISC-011", () => {
  it("activeChanged delivers the keys in order to every subscriber", () => {
    const sut = new DiscriminatorVM("a");
    const first: string[] = [];
    const second: string[] = [];
    sut.activeChanged.subscribe((key) => {
      first.push(key);
      if (key === "b") sut.setActiveKey("c");
    });
    sut.activeChanged.subscribe((key) => second.push(key));

    sut.setActiveKey("b");

    expect(first).toEqual(["b", "c"]);
    expect(second).toEqual(["b", "c"]);
    expect(sut.activeKey).toBe("c");
  });

  it("disposal inside a delivery drops the waiting key", () => {
    const sut = new DiscriminatorVM("a");
    const second: string[] = [];
    let completions = 0;
    sut.activeChanged.subscribe((key) => {
      if (key === "b") {
        sut.setActiveKey("c");
        sut.dispose();
      }
    });
    sut.activeChanged.subscribe({ next: (key) => second.push(key), complete: () => (completions += 1) });

    sut.setActiveKey("b");

    // Disposal completes the stream at once, so the current key does not reach the
    // later subscriber, and the waiting key "c" is dropped (ADR-0474 §2).
    expect(second).not.toContain("c");
    expect(completions).toBe(1);
  });
});
