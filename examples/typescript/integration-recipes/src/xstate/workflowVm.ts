// The XState recipe of docs/content/integration/xstate.md (#405).
import { filter, type SchedulerLike, type Subscription } from "rxjs";
import {
  ComponentVMOf,
  RelayCommand,
  type IDispatcher,
  type IMessageHub,
} from "@thekaveh/vmx";
import type { ActorOptions, AnyStateMachine } from "xstate";

type Clock = NonNullable<ActorOptions<AnyStateMachine>["clock"]>;

// docs-snippet:start xstate-clock
/** An XState clock that runs `after` delays on the view-model's scheduler. */
export function schedulerClock(scheduler: SchedulerLike): Clock {
  return {
    setTimeout: (callback: (...args: unknown[]) => void, timeout: number) =>
      scheduler.schedule(() => callback(), timeout),
    clearTimeout: (id: unknown) => (id as Subscription).unsubscribe(),
  };
}
// docs-snippet:end xstate-clock

// docs-snippet:start xstate-workflow-vm
/** Who ends the actor's life: the view-model, or another owner. */
export type ActorOwnership = "owned" | "borrowed";

/** The part of an XState actor that the view-model uses. */
export interface WorkflowActor<TSnapshot, TEvent> {
  getSnapshot(): TSnapshot;
  subscribe(next: (snapshot: TSnapshot) => void): { unsubscribe(): void };
  send(event: TEvent): void;
  start(): unknown;
  stop(): unknown;
}

/** Shows an actor's snapshot as the model. Dispose stops only an owned actor. */
export class WorkflowVM<
  TSnapshot extends { can(event: TEvent): boolean },
  TEvent,
> extends ComponentVMOf<TSnapshot> {
  readonly #actor: WorkflowActor<TSnapshot, TEvent>;
  readonly #ownership: ActorOwnership;
  #subscription: { unsubscribe(): void } | null = null;

  constructor(options: {
    readonly name: string;
    readonly actor: WorkflowActor<TSnapshot, TEvent>;
    readonly ownership: ActorOwnership;
    readonly hub: IMessageHub;
    readonly dispatcher: IDispatcher;
  }) {
    super({ ...options, model: options.actor.getSnapshot() });
    this.#actor = options.actor;
    this.#ownership = options.ownership;
  }

  /** A command that sends `event`, enabled while the actor accepts it. */
  commandFor(event: TEvent): RelayCommand {
    return RelayCommand.builder()
      .task(() => this.#actor.send(event))
      .predicate(() => this.isConstructed && this.model.can(event))
      .triggers(this.propertyChanged.pipe(filter((name) => name === "model" || name === "status")))
      .build();
  }

  protected override _onConstruct(): void {
    super._onConstruct();
    if (this.#ownership === "owned") this.#actor.start(); // a no-op once started
    this.model = this.#actor.getSnapshot(); // seed before the first event
    this.#subscription = this.#actor.subscribe((snapshot) => {
      this.model = snapshot;
    });
  }

  protected override _onDestruct(): void {
    this.#subscription?.unsubscribe(); // the actor keeps running
    this.#subscription = null;
    super._onDestruct();
  }

  protected override _onDispose(): void {
    this.#subscription?.unsubscribe();
    this.#subscription = null;
    if (this.#ownership === "owned") this.#actor.stop();
    super._onDispose();
  }
}
// docs-snippet:end xstate-workflow-vm
