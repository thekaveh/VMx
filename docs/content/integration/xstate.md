# 9.15. XState Workflows

Bind an XState actor to a view-model without mixing workflow and lifecycle.
VMx ships no XState package (ADR-0388).

## 9.15.1. Two State Machines

The lifecycle (spec 02) says whether a view-model is active: Constructed,
Destructed or Disposed. A workflow, such as Editing → Saving → Saved, is
application state. Workflow events change the model, never the lifecycle.

Flat states with timers need only `DiscriminatorVM` and `DelayedTask`. Use
XState for nested or parallel states, history, or invoked services.

## 9.15.2. Adapter

The code below is the exact file run by `examples/typescript/integration-recipes` against `xstate` 5, the major
version of the exact pin in the fixture's `package.json`. `xstate` is a
dependency of that example only, not of `@thekaveh/vmx`.

<!-- checked-snippet: examples/typescript/integration-recipes/src/xstate/workflowVm.ts#xstate-workflow-vm -->

```ts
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
```

- **Owned**: construct starts the actor; dispose stops it.
- **Borrowed**: another owner starts and stops it.
- Construct shows the current snapshot, then subscribes. Destruct
  unsubscribes; the actor keeps running. A command is enabled while
  `snapshot.can(event)`.

## 9.15.3. One Clock

XState runs `after` delays on native timers unless the actor gets a `clock`.
Build it over the view-model's scheduler (spec 11 §6), so a test or a paused
host controls the delays as it controls `DelayedTask`; the tests drive them
with a `VirtualTimeScheduler`. A borrowed actor runs on its owner's clock.

<!-- checked-snippet: examples/typescript/integration-recipes/src/xstate/workflowVm.ts#xstate-clock -->

```ts
/** An XState clock that runs `after` delays on the view-model's scheduler. */
export function schedulerClock(scheduler: SchedulerLike): Clock {
  return {
    setTimeout: (callback: (...args: unknown[]) => void, timeout: number) =>
      scheduler.schedule(() => callback(), timeout),
    clearTimeout: (id: unknown) => (id as Subscription).unsubscribe(),
  };
}
```

## 9.15.4. Example

<!-- checked-snippet: examples/typescript/integration-recipes/src/xstate/noteMachine.ts#xstate-machine -->

```ts
/** Editing → Saving → Saved for 2 s → Editing; a failed save returns to Editing. */
export const noteMachine = setup({
  types: {
    context: {} as { text: string },
    events: {} as { type: "EDIT"; text: string } | { type: "SAVE" },
  },
  actors: { save: fromPromise<void, { text: string }>(() => Promise.resolve()) },
}).createMachine({
  initial: "editing",
  context: { text: "" },
  states: {
    editing: {
      on: {
        EDIT: { actions: assign({ text: ({ event }) => event.text }) },
        SAVE: { target: "saving" },
      },
    },
    saving: {
      invoke: {
        src: "save",
        input: ({ context }) => ({ text: context.text }),
        onDone: "saved",
        onError: "editing",
      },
    },
    saved: { after: { 2000: "editing" } },
  },
});
```

<!-- checked-snippet: examples/typescript/integration-recipes/tests/xstate.test.ts#xstate-use -->

```ts
const actor = createActor(machineWith(() => Promise.resolve()), { clock: schedulerClock(scheduler) });
const note = new WorkflowVM({ name: "note", actor, ownership: "owned", hub, dispatcher: NullDispatcher.INSTANCE });
const save = note.commandFor({ type: "SAVE" });
note.construct(); // starts the owned actor and shows its snapshot
```
