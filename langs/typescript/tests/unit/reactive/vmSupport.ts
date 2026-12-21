/**
 * Test support for registered reactive state on view-models (phase 2): services, constructor options, a source
 * view-model and a recorder of hub and VM-local property changes.
 */
import {
  ComponentVM,
  type ComponentVMBase,
  ConstructionStatus,
  ConstructionStatusChangedMessage,
  type IDispatcher,
  type IMessageHub,
  MessageHub,
  PropertyChangedMessage,
  RxDispatcher,
} from "../../../src/index.js";
import { observable } from "../../../src/reactive/helpers.js";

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
