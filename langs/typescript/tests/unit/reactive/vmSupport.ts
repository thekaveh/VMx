/**
 * Test support for registered reactive state on view-models (phases 2 and 3a): services, constructor options, a source
 * view-model, a recorder of hub and VM-local property changes, and the internal switches with a watching view-model.
 */
import type { Observable } from "rxjs";
import { afterEach, beforeEach, onTestFinished } from "vitest";
import {
  CollectionChangedMessage,
  ComponentVM,
  type ComponentVMBase,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  type IDispatcher,
  type IMessageHub,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
  TreeStructureChangedMessage,
} from "../../../src/index.js";
import { activate } from "../../../src/reactive/activation.js";
import { setReactiveDevelopmentDiagnostics } from "../../../src/reactive/diagnostics.js";
import { computed, observable } from "../../../src/reactive/helpers.js";
import { isNativeTrackingEnabled, setNativeTrackingForTests } from "../../../src/reactive/native.js";
import { resetReactiveReports, setReactiveReportSink } from "../../../src/reactive/reports.js";
import { isTrackedPredicatesEnabled, setTrackedPredicatesForTests } from "../../../src/reactive/trackedPredicates.js";

export interface Services {
  readonly hub: MessageHub;
  readonly dispatcher: IDispatcher;
}

/** A new hub and an immediate dispatcher. */
export function services(): Services {
  return { hub: new MessageHub(), dispatcher: RxDispatcher.immediate() };
}

/** The constructor options of a view-model named `name` on the services `s`. */
export function base(s: Services, name: string): { name: string; hub: IMessageHub; dispatcher: IDispatcher } {
  return { name, hub: s.hub, dispatcher: s.dispatcher };
}

/** A view-model with one registered state key `n`, which other view-models' computeds read. */
export class Source extends ComponentVM {
  declare n: number;

  constructor(s: Services, name = "source") {
    super(base(s, name));
    observable(this, { n: 1 });
  }
}

/** Records hub property changes as `hub:<sender>.<name>`, and optionally status messages and a VM-local surface. */
export class Recorder {
  readonly events: string[] = [];

  constructor(hub: IMessageHub, options: { readonly status?: boolean } = {}) {
    hub.messages.subscribe((message) => {
      if (message instanceof PropertyChangedMessage) {
        this.events.push(`hub:${message.senderName}.${message.propertyName}`);
      } else if (options.status === true && message instanceof ConstructionStatusChangedMessage) {
        this.events.push(`status:${message.senderName}.${ConstructionStatus[message.status]}`);
      }
    });
  }

  /** Also records the VM-local surface of `vm` as `local:<vm>.<name>`; the subscription activates it (R4.2 b). */
  local(vm: ComponentVMBase): this {
    vm.propertyChanged.subscribe((name) => this.events.push(`local:${vm.name}.${name}`));
    return this;
  }

  push(event: string): void {
    this.events.push(event);
  }

  /** The events so far, which are then cleared. */
  take(): string[] {
    return this.events.splice(0);
  }

  /** The hub property changes so far, as `<sender>.<name>`, which are then cleared. */
  hubNames(): string[] {
    return this.take()
      .filter((event) => event.startsWith("hub:"))
      .map((event) => event.slice(4));
  }
}

/** Runs `fn` and returns the error it throws, or undefined. */
export function thrownBy(fn: () => unknown): unknown {
  try {
    fn();
  } catch (error) {
    return error;
  }
  return undefined;
}

/**
 * Turns native tracking on for each test of the calling file (proposal §7.1), and after each test restores the run's
 * setting and the development-diagnostics override.
 */
export function useNativeTracking(): void {
  let previous = false;
  beforeEach(() => {
    previous = isNativeTrackingEnabled();
    setNativeTrackingForTests(true);
  });
  afterEach(() => {
    setNativeTrackingForTests(previous);
    setReactiveDevelopmentDiagnostics(null);
  });
}

/** Turns tracked command predicates and native tracking on for each test of the calling file, as above. */
export function useTrackedPredicates(): void {
  useNativeTracking();
  let previous = false;
  beforeEach(() => {
    previous = isTrackedPredicatesEnabled();
    setTrackedPredicatesForTests(true);
  });
  afterEach(() => {
    setTrackedPredicatesForTests(previous);
  });
}

/**
 * Collects the development reports of the running test, also those of the later tasks that run after its body. The test
 * starts with an empty "once" memory (R19.12).
 */
export function captureReports(): string[] {
  const reports: string[] = [];
  resetReactiveReports();
  setReactiveReportSink((message) => reports.push(message));
  onTestFinished(() => {
    setReactiveReportSink(null);
    resetReactiveReports();
  });
  return reports;
}

/** A view-model with one registered boolean, `open`, which other objects' predicates read. */
export class Gate extends ComponentVM {
  declare open: boolean;

  constructor(s: Services, name = "gate") {
    super(base(s, name));
    observable(this, { open: true });
  }
}

/** Counts the raises of `command`. With `requery`, each raise reads the command again, as a bound control does. */
export function countRaises(
  command: { readonly canExecuteChanged: Observable<void> },
  requery?: () => unknown,
): { count: number } {
  const counter = { count: 0 };
  command.canExecuteChanged.subscribe(() => {
    counter.count += 1;
    requery?.();
  });
  return counter;
}

/** A promise with its resolve and reject functions. */
export function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (error: unknown) => void } {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

/** A view-model with one registered computed, `value`, over `fn`. It counts the evaluations of `value`. */
export class Watch extends ComponentVM {
  evaluations = 0;
  readonly #fn: () => unknown;

  constructor(s: Services, fn: () => unknown, name = "watch") {
    super(base(s, name));
    this.#fn = fn;
    computed(this, "value");
  }

  get value(): unknown {
    this.evaluations += 1;
    return this.#fn();
  }
}

/** An activated `Watch` over `fn`. `announced` receives its value at each hub announcement of `value`. */
export function watch(s: Services, fn: () => unknown, name = "watch"): { vm: Watch; announced: unknown[] } {
  const vm = new Watch(s, fn, name);
  activate(vm);
  const announced: unknown[] = [];
  s.hub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage && message.sender === vm && message.propertyName === "value") {
      announced.push(vm.value);
    }
  });
  return { vm, announced };
}

/**
 * Every hub message in delivery order: `<sender>.<name>` for a property change, `<sender>:<status>`, and
 * `<sender>:<action>` for a collection or tree-structure change.
 */
export function hubLog(hub: IMessageHub): string[] {
  const events: string[] = [];
  hub.messages.subscribe((message) => {
    if (message instanceof PropertyChangedMessage) events.push(`${message.senderName}.${message.propertyName}`);
    else if (message instanceof ConstructionStatusChangedMessage) {
      events.push(`${message.senderName}:${ConstructionStatus[message.status]}`);
    } else if (message instanceof CollectionChangedMessage) events.push(`${message.senderName}:${message.action}`);
    else if (message instanceof TreeStructureChangedMessage) events.push(`${message.senderName}:${message.change}`);
  });
  return events;
}
