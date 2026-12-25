// Conformance tests: CHOICE-001..CHOICE-005 — ChoiceState, one value among N.
// See spec/14-capabilities.md §5 and ADR-0449.

import { describe, expect, it } from "vitest";
import { ChoiceState, type ChoiceOption, type ChoiceStateOptions } from "../../src/index.js";
import { captureRxUnhandledErrors } from "../setup.js";

const make = (options?: ChoiceStateOptions<string>): ChoiceState<string> =>
  new ChoiceState(["a", "b", "c"], options);

/** The values of the rows for which `flag` is true. */
const rowsWith = (
  choice: ChoiceState<string>,
  flag: "isCurrent" | "isEnabled" | "isBeforeCurrent" | "isAfterCurrent",
): string[] => choice.options.filter((row: ChoiceOption<string>) => row[flag]).map((row) => row.value);

describe("CHOICE-001", () => {
  it("starts at the first value, or at a valid initial value that can be disabled", () => {
    const first = make();
    const second = make({ initial: "b", enabled: (value) => value !== "b" });

    expect(first.current).toBe("a");
    expect(second.current).toBe("b");
    expect(first.values).toEqual(["a", "b", "c"]);
    expect(second.values).toEqual(["a", "b", "c"]);
  });

  it("keeps its values when the caller changes the list", () => {
    const list = ["a", "b", "c"];
    const choice = new ChoiceState(list);

    list.push("d");
    list[0] = "z";

    expect(choice.values).toEqual(["a", "b", "c"]);
    expect(choice.current).toBe("a");
  });

  it.each<[string, () => unknown]>([
    ["an empty list", () => new ChoiceState<string>([])],
    ["a value twice", () => new ChoiceState(["a", "b", "a"])],
    ["an initial value outside the list", () => make({ initial: "z" })],
    // The key counts, not its value.
    ["an initial key that holds undefined", () => new ChoiceState<string | undefined>(["a"], { initial: undefined })],
  ])("fails with a RangeError for %s", (_, create) => {
    expect(create).toThrow(RangeError);
  });
});

describe("CHOICE-002", () => {
  it("emits once per effective selection, and in order for a re-entrant one", () => {
    const choice = new ChoiceState(["a", "b", "c", "d"], { enabled: (value) => value !== "d" });
    const first: string[] = [];
    const second: string[] = [];
    choice.currentChanged.subscribe((value) => {
      first.push(value);
      if (value === "c") {
        choice.select("a");
        // The state changes at once; only the delivery waits.
        expect(choice.current).toBe("a");
      }
    });
    choice.currentChanged.subscribe((value) => second.push(value));

    expect([first, second]).toEqual([[], []]);
    expect(["a", "b", "c", "d", "z"].map((value) => choice.canSelect(value))).toEqual([true, true, true, false, false]);

    for (const value of ["b", "b", "z", "d"]) choice.select(value);
    expect(choice.current).toBe("b");
    expect([first, second]).toEqual([["b"], ["b"]]);

    choice.select("c");
    expect(first).toEqual(["b", "c", "a"]);
    expect(second).toEqual(["b", "c", "a"]);
    expect(choice.current).toBe("a");
  });
});

describe("CHOICE-003", () => {
  it("describes the values around the current one", () => {
    const disabled = new Set(["c"]);
    const choice = make({
      initial: "b",
      label: (value) => value.toUpperCase(),
      enabled: (value) => !disabled.has(value),
    });

    expect(choice.options.map((row) => [row.value, row.label])).toEqual([["a", "A"], ["b", "B"], ["c", "C"]]);
    expect(rowsWith(choice, "isCurrent")).toEqual(["b"]);
    expect(rowsWith(choice, "isEnabled")).toEqual(["a", "b"]);
    expect(rowsWith(choice, "isBeforeCurrent")).toEqual(["a"]);
    expect(rowsWith(choice, "isAfterCurrent")).toEqual(["c"]);

    choice.select("a");
    expect(rowsWith(choice, "isCurrent")).toEqual(["a"]);
    expect(rowsWith(choice, "isBeforeCurrent")).toEqual([]);
    expect(rowsWith(choice, "isAfterCurrent")).toEqual(["b"]);

    disabled.clear();
    choice.select("c");
    expect(rowsWith(choice, "isCurrent")).toEqual(["c"]);
    expect(rowsWith(choice, "isBeforeCurrent")).toEqual(["b"]);
    expect(rowsWith(choice, "isAfterCurrent")).toEqual([]);

    disabled.add("c");
    expect(choice.current).toBe("c");
    expect(choice.options[2]).toMatchObject({ value: "c", isCurrent: true, isEnabled: false });
  });

  it("labels a string value with that string by default", () => {
    expect(make().options.map((row) => row.label)).toEqual(["a", "b", "c"]);
  });
});

describe("CHOICE-004", () => {
  it("selects its parameter and raises canExecuteChanged once per effective change", async () => {
    const unhandled = captureRxUnhandledErrors();
    const choice = make({ enabled: (value) => value !== "c" });
    choice.currentChanged.subscribe(() => {
      throw new Error("consumer fails");
    });
    const command = choice.selectCommand;
    let raised = 0;
    command.canExecuteChanged.subscribe(() => (raised += 1));

    for (const value of ["a", "b", "c", "z"]) {
      expect(command.canExecute(value), value).toBe(choice.canSelect(value));
    }
    expect(["a", "b", "c", "z"].map((value) => command.canExecute(value))).toEqual([true, true, false, false]);

    for (const value of ["c", "z", "a"]) command.execute(value);
    expect(choice.current).toBe("a");
    expect(raised).toBe(0);

    command.execute("b");
    expect(choice.current).toBe("b");
    expect(raised).toBe(1);

    expect(() => choice.select("a")).not.toThrow();
    expect(raised).toBe(2);
    expect(choice.selectCommand).toBe(command);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(unhandled).toHaveLength(2);
  });
});

describe("CHOICE-005", () => {
  it("completes the stream once and makes the helper inert", () => {
    const choice = make({ initial: "b" });
    const command = choice.selectCommand;
    const values: string[] = [];
    let completions = 0;
    choice.currentChanged.subscribe({ next: (value) => values.push(value), complete: () => (completions += 1) });

    choice.dispose();
    choice.dispose();
    choice.select("c");
    command.execute("c");

    expect(completions).toBe(1);
    expect(values).toEqual([]);
    expect(choice.current).toBe("b");
    expect(choice.values).toEqual(["a", "b", "c"]);
    expect(choice.canSelect("c")).toBe(false);
    expect(command.canExecute("c")).toBe(false);
    expect(rowsWith(choice, "isEnabled")).toEqual([]);

    const late: string[] = [];
    choice.currentChanged.subscribe({ next: (value) => late.push(value), complete: () => late.push("completed") });
    expect(late).toEqual(["completed"]);
  });

  it("gives an inert command to a first read after disposal", () => {
    const choice = make();
    choice.dispose();

    const command = choice.selectCommand;
    command.execute("b");

    expect(command.canExecute("b")).toBe(false);
    expect(choice.current).toBe("a");
    expect(choice.selectCommand).toBe(command);
  });
});
