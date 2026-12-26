// The wrapper commands with tracked predicates on (R10.7, R10.8, R10.9): a decorator raises once for a change of its
// extra predicate's input and forwards its inner command's raises; a composite and a confirmation decorator only
// forward. It ports the prototype cases `fix-r2` L239, `attack-r1-commands` K4 and `attack-r2-commands` CM1 to CM4, with
// an `AsyncResourceVM` in place of the keyed resource of #2152.
import { BehaviorSubject, type Observable, Subject } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  AsyncResourceStatus,
  AsyncResourceVM,
  ComponentVM,
  CompositeCommand,
  ConfirmationDecoratorCommand,
  DecoratorCommand,
  type ICommand,
  RelayCommand,
  succeedWith,
  wrapWith,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { asyncRelayCommand, computed, observable, relayCommand } from "../../../src/reactive/helpers.js";
import { dependencyCountForTests, setTrackedPredicatesForTests } from "../../../src/reactive/trackedPredicates.js";
import { stateOf } from "../../../src/reactive/vmState.js";
import {
  base,
  countRaises,
  Gate,
  type Services,
  services,
  useTrackedPredicates,
  watch,
} from "./vmSupport.js";

useTrackedPredicates();

const confirmed = (inner: ICommand): ConfirmationDecoratorCommand =>
  new ConfirmationDecoratorCommand(inner, () => Promise.resolve(true));

function resource(s: Services): AsyncResourceVM<string> {
  return new AsyncResourceVM<string>({ ...base(s, "query"), loader: () => Promise.resolve("data") });
}

/** A command of a type that VMx does not define, over the stream `canExecuteChanged`. */
class HostCommand implements ICommand {
  ready = false;

  constructor(readonly canExecuteChanged: Observable<void>) {}

  canExecute(): boolean {
    return this.ready;
  }

  execute(): void {
    // The host runs nothing.
  }
}

describe("R10.8 a decorator", () => {
  it("forwards its inner command's raise once, and raises once for its own predicate", () => {
    const s = services();
    const gate = new Gate(s, "gate");
    const other = new Gate(s, "other");
    const save = relayCommand(gate, () => undefined, () => gate.open);
    const guarded = wrapWith(save, () => other.open);
    const raises = countRaises(guarded, () => guarded.canExecute());
    expect(guarded.canExecute()).toBe(true);
    expect(dependencyCountForTests(guarded)).toBe(1);
    other.open = false;
    expect(raises.count).toBe(1); // the decorator's own predicate
    gate.open = false;
    expect(raises.count).toBe(2); // the inner command's raise, forwarded once
  });

  it("is raised when the state behind its extra predicate changes, over a library command (CM1)", async () => {
    const s = services();
    const gate = new Gate(s);
    const query = resource(s);
    await query.load();
    const retry = wrapWith(query.reloadCommand, () => gate.open);
    expect(retry.canExecute()).toBe(true);
    const raises = countRaises(retry);
    gate.open = false;
    expect(retry.canExecute()).toBe(false);
    expect(raises.count).toBe(1);
  });

  it("over the reason function of its inner command follows the inner raise", () => {
    const s = services();
    const gate = new Gate(s);
    const inner = RelayCommand.builder().blockedReason(() => (gate.open ? null : "closed")).build();
    const guarded = wrapWith(inner);
    const over = watch(s, () => guarded.blockedReason());
    expect(guarded.canExecute()).toBe(true); // arms the inner command
    gate.open = false;
    expect(over.announced).toEqual(["closed"]);
  });

  it("gives a computed its extra predicate's reads, and its inner command's raises only", () => {
    const s = services();
    const innerGate = new Gate(s, "inner");
    const extraGate = new Gate(s, "extra");
    const inner = RelayCommand.builder().predicate(() => innerGate.open).build();
    const guarded = wrapWith(inner, () => extraGate.open);
    const { vm, announced } = watch(s, () => guarded.canExecute());
    const runs = vm.evaluations;
    innerGate.open = false;
    expect(vm.evaluations).toBe(runs + 1);
    innerGate.open = true;
    expect(vm.evaluations).toBe(runs + 2);
    extraGate.open = false;
    expect(announced).toEqual([false, true, false]);
  });

  it("keeps no edge once it is disposed, and leaves its inner command alone (R10.9)", () => {
    const s = services();
    const gate = new Gate(s);
    const inner = RelayCommand.builder().build();
    const guarded = wrapWith(inner, () => gate.open);
    const raises = countRaises(guarded);
    expect(guarded.canExecute()).toBe(true);
    const node = stateOf(gate).entries.get("open")?.node;
    expect(node?.observers.size).toBe(1);
    guarded.dispose();
    expect(raises.count).toBe(1); // the final notification
    expect(node?.observers.size).toBe(0);
    gate.open = false;
    expect(raises.count).toBe(1);
    expect(inner.canExecute()).toBe(true);
  });

  it("follows its extra predicate, also when it was built before the switch was on", () => {
    setTrackedPredicatesForTests(false);
    const s = services();
    const gate = new Gate(s);
    const outside = { ready: true };
    const inner = RelayCommand.builder().predicate(() => outside.ready).build();
    const guarded = new DecoratorCommand(inner, { extraPredicate: () => gate.open });
    setTrackedPredicatesForTests(true);
    const { announced } = watch(s, () => guarded.canExecute());
    gate.open = false;
    gate.open = true;
    outside.ready = false;
    inner.raiseCanExecuteChanged();
    expect(announced).toEqual([false, true, false]);
  });
});

describe("R10.8 the wrappers without a predicate only forward", () => {
  it("a composite forwards each tracked raise of its commands (CM3)", () => {
    const s = services();
    const first = new Gate(s, "first");
    const second = new Gate(s, "second");
    const both = succeedWith(
      relayCommand(first, () => undefined, () => first.open),
      relayCommand(second, () => undefined, () => second.open),
    );
    const raises = countRaises(both, () => both.canExecute());
    expect(both.canExecute()).toBe(true);
    expect(dependencyCountForTests(both)).toBeNull();
    first.open = false;
    second.open = false;
    expect(raises.count).toBe(2);
  });

  it("a confirmation decorator forwards the tracked and the imperative raise", () => {
    const gate = new Gate(services());
    const inner = RelayCommand.builder().predicate(() => gate.open).build();
    const outer = confirmed(inner);
    const raises = countRaises(outer);
    expect(outer.canExecute()).toBe(true);
    gate.open = false;
    expect(raises.count).toBe(1);
    inner.raiseCanExecuteChanged();
    expect(raises.count).toBe(2);
  });
});

describe("R10.7 a frame that asks a wrapper follows its raises", () => {
  it("one evaluation per raise of the inner command, also through nested wrappers", () => {
    const s = services();
    const outside = { ready: false };
    const inner = RelayCommand.builder().predicate(() => outside.ready).build();
    const wrappers: ICommand[] = [
      wrapWith(inner),
      succeedWith(inner, RelayCommand.builder().predicate(() => false).build()),
      confirmed(inner),
      wrapWith(confirmed(wrapWith(inner))),
    ];
    const over = wrappers.map((wrapper) => watch(s, () => wrapper.canExecute()));
    outside.ready = true;
    inner.raiseCanExecuteChanged();
    for (const { vm, announced } of over) {
      expect(vm.evaluations).toBe(2);
      expect(announced).toEqual([true]);
    }
  });

  it("a listener that subscribed first reads the computed fresh", () => {
    const s = services();
    const outside = { ready: false };
    const inner = RelayCommand.builder().predicate(() => outside.ready).build();
    const outer = wrapWith(confirmed(inner));
    const seen: unknown[] = [];
    let read: () => unknown = () => undefined;
    outer.canExecuteChanged.subscribe(() => seen.push(read()));
    const { vm } = watch(s, () => outer.canExecute());
    read = () => vm.value;
    outside.ready = true;
    inner.raiseCanExecuteChanged();
    outer.dispose();
    expect(seen).toEqual([true, false]);
  });

  it("a composite follows the raise of a command that it did not evaluate, and its own disposal", () => {
    const s = services();
    const second = RelayCommand.builder().build();
    const composite = new CompositeCommand(RelayCommand.builder().build(), wrapWith(second));
    const { vm } = watch(s, () => composite.canExecute());
    second.raiseCanExecuteChanged();
    expect(vm.evaluations).toBe(2);
    composite.dispose();
    expect(vm.evaluations).toBe(3);
    expect(vm.value).toBe(false);
  });

  it("a composite follows nothing through a disposed wrapper (R10.9)", () => {
    const inner = RelayCommand.builder().build();
    const ended = wrapWith(inner);
    const composite = new CompositeCommand(ended);
    ended.dispose();
    const { vm } = watch(services(), () => composite.canExecute());
    inner.raiseCanExecuteChanged();
    expect(vm.evaluations).toBe(1);
  });

  it("a predicate that delegates to a composite is raised when the composite is", () => {
    const second = RelayCommand.builder().build();
    const composite = new CompositeCommand(RelayCommand.builder().build(), second);
    const outer = RelayCommand.builder().predicate(() => composite.canExecute()).build();
    const raises = countRaises(outer);
    expect(outer.canExecute()).toBe(true);
    second.raiseCanExecuteChanged();
    expect(raises.count).toBe(1);
  });

  it("follows the change stream of a command of another type", () => {
    const changes = new Subject<void>();
    const host = new HostCommand(changes);
    const wrapper = wrapWith(host);
    const { announced } = watch(services(), () => wrapper.canExecute());
    host.ready = true;
    changes.next();
    expect(announced).toEqual([true]);
  });

  it("subscribes to a command of another type only while a frame follows it", () => {
    const changes = new Subject<void>();
    const wrapper = wrapWith(new HostCommand(changes));
    const outer = RelayCommand.builder().predicate(() => wrapper.canExecute()).build();
    const raises = countRaises(outer);
    outer.canExecute();
    changes.next();
    expect(raises.count).toBe(1); // and the raise cleared the set
    changes.next();
    expect(raises.count).toBe(1);
    expect(changes.observed).toBe(false);
    outer.canExecute();
    changes.next();
    expect(raises.count).toBe(2);
  });

  it("takes no change from a stream that emits when it is subscribed", () => {
    const s = services();
    const changes = new BehaviorSubject<void>(undefined);
    const composite = new CompositeCommand(new HostCommand(changes));
    const { vm } = watch(s, () => composite.canExecute());
    expect(vm.evaluations).toBe(1);
    changes.next();
    expect(vm.evaluations).toBe(2);
  });

  it("a helper command over a library command and state is raised by the state (CM2)", async () => {
    const s = services();
    const gate = new Gate(s);
    const query = resource(s);
    await query.load();
    const retry = asyncRelayCommand(
      gate,
      (signal) => query.reload(signal),
      () => query.reloadCommand.canExecute() && gate.open,
    );
    expect(retry.canExecute()).toBe(true);
    const raises = countRaises(retry);
    gate.open = false;
    expect(raises.count).toBe(1);
    expect(retry.canExecute()).toBe(false);
  });

  it("a predicate that delegates to a library command is raised when the library command raises (K4)", async () => {
    const s = services();
    const item = new ComponentVM(base(s, "item"));
    const query = resource(s);
    const retry = relayCommand(item, () => undefined, () => query.reloadCommand.canExecute());
    const raises = countRaises(retry, () => retry.canExecute());
    expect(retry.canExecute()).toBe(false); // Idle: nothing to reload
    const loading = query.load();
    expect(query.state.status).toBe(AsyncResourceStatus.Loading);
    expect(raises.count).toBe(1);
    await loading;
    expect(raises.count).toBe(2);
    expect(retry.canExecute()).toBe(true);
  });

  it("a predicate over a computed of a view-model that is activated later keeps raising (CM4)", () => {
    const s = services();
    class Positive extends ComponentVM {
      declare n: number;

      constructor() {
        super(base(s, "source"));
        observable(this, { n: 0 });
        computed(this, "positive");
      }

      get positive(): boolean {
        return this.n > 0;
      }
    }
    const source = new Positive();
    const go = RelayCommand.builder().predicate(() => source.positive).build();
    const raises = countRaises(go, () => go.canExecute());
    expect(go.canExecute()).toBe(false); // a plain call of the getter: the frame reads `n`
    activate(source);
    source.n = 1;
    expect(raises.count).toBe(1);
    source.n = 2; // `positive` stays true
    source.n = 0;
    expect(raises.count).toBe(2);
    expect(go.canExecute()).toBe(false);
  });
});
