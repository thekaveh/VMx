/**
 * A subclass of RelayCommand or RelayCommandOf<T> that overrides `canExecute`
 * or `raiseCanExecuteChanged` controls `execute` and the trigger wiring, as in
 * the 3.30.0 release (#2448).
 */
import { BehaviorSubject, Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import { RelayCommand, RelayCommandOf } from "../../src/index.js";

class NeverRelay extends RelayCommand {
  override canExecute(): boolean {
    return false;
  }
}

class NeverRelayOf extends RelayCommandOf<number> {
  override canExecute(_parameter: number): boolean {
    return false;
  }
}

class CountingRelay extends RelayCommand {
  raised = 0;
  override raiseCanExecuteChanged(): void {
    this.raised += 1;
    super.raiseCanExecuteChanged();
  }
}

class CountingRelayOf extends RelayCommandOf<number> {
  raised = 0;
  override raiseCanExecuteChanged(): void {
    this.raised += 1;
    super.raiseCanExecuteChanged();
  }
}

describe("RelayCommand subclass overrides", () => {
  it("an overridden canExecute that returns false stops execute", () => {
    let runs = 0;
    const command = new NeverRelay(() => (runs += 1), null, []);

    command.execute();

    expect(runs).toBe(0);
  });

  it("an overridden raiseCanExecuteChanged sees each trigger emission", () => {
    const trigger = new Subject<void>();
    const command = new CountingRelay(null, null, [trigger]);
    let notified = 0;
    command.canExecuteChanged.subscribe(() => (notified += 1));

    trigger.next();
    trigger.next();

    expect(command.raised).toBe(2);
    expect(notified).toBe(2);
  });

  it("a BehaviorSubject trigger does not throw at construction", () => {
    expect(() => new RelayCommand(null, null, [new BehaviorSubject(1)])).not.toThrow();
  });
});

describe("RelayCommandOf<T> subclass overrides", () => {
  it("an overridden canExecute that returns false stops execute", () => {
    const seen: number[] = [];
    const command = new NeverRelayOf((value) => seen.push(value), null, []);

    command.execute(7);

    expect(seen).toEqual([]);
  });

  it("an overridden raiseCanExecuteChanged sees each trigger emission", () => {
    const trigger = new Subject<void>();
    const command = new CountingRelayOf(null, null, [trigger]);

    trigger.next();

    expect(command.raised).toBe(1);
  });

  it("a BehaviorSubject trigger does not throw at construction", () => {
    expect(
      () => new RelayCommandOf<number>(null, null, [new BehaviorSubject(1)]),
    ).not.toThrow();
  });
});
