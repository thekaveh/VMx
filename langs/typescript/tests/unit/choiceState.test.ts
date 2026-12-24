// Edge cases of ChoiceState that no conformance ID covers (spec/14 §5, ADR-0449).
import { describe, expect, it } from "vitest";
import { ChoiceState } from "../../src/index.js";

describe("ChoiceState edge cases", () => {
  it("passes a failure of enabled to the caller and changes nothing", () => {
    const choice = new ChoiceState(["a", "b"], {
      enabled: () => {
        throw new Error("enabled");
      },
    });
    const seen: string[] = [];
    choice.currentChanged.subscribe((value) => seen.push(value));

    expect(() => choice.select("b")).toThrow("enabled");
    expect(choice.selectCommand.canExecute("b")).toBe(false);
    expect(choice.current).toBe("a");
    expect(seen).toEqual([]);
  });

  it("lets enabled select or dispose", () => {
    let react: (() => void) | undefined;
    const choice = new ChoiceState(["a", "b", "c"], {
      enabled: () => {
        const run = react;
        react = undefined;
        run?.();
        return true;
      },
    });
    const seen: string[] = [];
    choice.currentChanged.subscribe((value) => seen.push(value));

    react = () => choice.select("b");
    choice.select("b");
    expect(seen).toEqual(["b"]);

    react = () => choice.dispose();
    choice.select("c");
    expect(choice.current).toBe("b");
  });

  it("completes once when a subscriber disposes it during a delivery", () => {
    const choice = new ChoiceState(["a", "b", "c"]);
    const log: string[] = [];
    choice.currentChanged.subscribe({
      next: (value) => {
        log.push(value);
        choice.select("c");
        choice.dispose();
      },
      complete: () => log.push("completed"),
    });

    choice.select("b");
    expect(log).toEqual(["b", "completed"]);
    expect(choice.current).toBe("c");
  });

  it("compares values with Object.is", () => {
    const choice = new ChoiceState([1, Number.NaN]);
    choice.select(Number.NaN);
    expect(choice.current).toBeNaN();
    expect(() => new ChoiceState([Number.NaN, Number.NaN])).toThrow(RangeError);
  });
});
