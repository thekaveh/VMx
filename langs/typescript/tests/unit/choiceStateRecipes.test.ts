/**
 * Executable form of the ChoiceState owner recipe in
 * docs/content/primitives/state-reactive-helpers.md. The docs-snippet region
 * is shown there verbatim, dedented, and `make docs-check` keeps them equal.
 * No conformance ID (a recipe; CHOICE-001..CHOICE-005 cover the helper itself).
 */
import { describe, expect, it } from "vitest";
import {
  type ChoiceOption,
  ChoiceState,
  ComponentVMBase,
  type IDispatcher,
  type IMessageHub,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

// docs-snippet:start choice-forwarder
type Range = "day" | "week" | "month";

class ChartVM extends ComponentVMBase {
  #hasMonthData = false;
  readonly #range = this.own(
    new ChoiceState<Range>(["day", "week", "month"], {
      label: (range) => range.toUpperCase(),
      enabled: (range) => range !== "month" || this.#hasMonthData,
    }),
  );
  // The helper owns its command; the owner only re-exports it.
  readonly selectRange = this.#range.selectCommand;

  constructor(name: string, hub: IMessageHub, dispatcher: IDispatcher) {
    super({ name, hub, dispatcher });
    // The forwarder: the owner publishes its own property names (spec 14 rule 6).
    this.own(
      this.#range.currentChanged.subscribe(() => {
        this._notifyPropertyChanged("range");
        this._notifyPropertyChanged("rangeOptions");
      }),
    );
  }

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  get range(): Range {
    return this.#range.current;
  }

  get rangeOptions(): readonly ChoiceOption<Range>[] {
    return this.#range.options;
  }

  /** An input of `enabled` changed, and the helper does not observe it. */
  monthDataLoaded(): void {
    this.#hasMonthData = true;
    this.selectRange.raiseCanExecuteChanged();
    this._notifyPropertyChanged("rangeOptions");
  }
}
// docs-snippet:end choice-forwarder

function create(): { chart: ChartVM; published: string[] } {
  const hub = new MessageHub();
  const chart = new ChartVM("chart", hub, RxDispatcher.immediate());
  chart.construct();
  const published: string[] = [];
  hub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage && message.sender === chart) {
      published.push(message.propertyName);
    }
  });
  return { chart, published };
}

describe("ChoiceState owner recipe", () => {
  it("publishes its property names once per effective change", () => {
    const { chart, published } = create();

    chart.selectRange.execute("week");
    chart.selectRange.execute("week");
    chart.selectRange.execute("month");

    expect(chart.range).toBe("week");
    expect(published).toEqual(["range", "rangeOptions"]);
    expect(chart.rangeOptions.map((row) => [row.label, row.isCurrent])).toEqual([
      ["DAY", false],
      ["WEEK", true],
      ["MONTH", false],
    ]);
  });

  it("raises the command and republishes the rows when an input of enabled changes", () => {
    const { chart, published } = create();
    let raised = 0;
    chart.selectRange.canExecuteChanged.subscribe(() => (raised += 1));
    expect(chart.selectRange.canExecute("month")).toBe(false);

    chart.monthDataLoaded();

    expect(raised).toBe(1);
    expect(published).toEqual(["rangeOptions"]);
    expect(chart.selectRange.canExecute("month")).toBe(true);
    chart.selectRange.execute("month");
    expect(chart.range).toBe("month");
  });

  it("leaves the re-exported command inert after the owner is disposed", () => {
    const { chart } = create();
    chart.dispose();
    chart.selectRange.execute("week");
    expect(chart.selectRange.canExecute("week")).toBe(false);
    expect(chart.range).toBe("day");
  });
});
