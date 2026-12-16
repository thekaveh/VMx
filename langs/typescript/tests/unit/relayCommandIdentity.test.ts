/**
 * RelayCommand and RelayCommandOf<T> share one internal body, but they stay two
 * public classes. A command built by either builder is an instance of its own
 * class only (ticket #1887).
 */
import { describe, expect, it } from "vitest";
import { RelayCommand, RelayCommandOf } from "../../src/index.js";

describe("RelayCommand and RelayCommandOf<T> stay distinct classes", () => {
  it("a built RelayCommand is not a RelayCommandOf", () => {
    const command = RelayCommand.builder().task(() => undefined).build();

    expect(command).toBeInstanceOf(RelayCommand);
    expect(command).not.toBeInstanceOf(RelayCommandOf);
  });

  it("a built RelayCommandOf<T> is not a RelayCommand", () => {
    const command = RelayCommandOf.builder<number>()
      .task(() => undefined)
      .build();

    expect(command).toBeInstanceOf(RelayCommandOf);
    expect(command).not.toBeInstanceOf(RelayCommand);
  });
});
