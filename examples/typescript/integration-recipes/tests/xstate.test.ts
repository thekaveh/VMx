import { VirtualTimeScheduler } from "rxjs";
import { describe, expect, it } from "vitest";
import { MessageHub, NullDispatcher, isConstructionStatusChanged } from "@thekaveh/vmx";
import { createActor, fromPromise } from "xstate";
import { noteMachine } from "../src/xstate/noteMachine";
import { WorkflowVM, schedulerClock, type ActorOwnership } from "../src/xstate/workflowVm";

const flush = () => new Promise<void>((resolve) => setTimeout(resolve, 0));
const machineWith = (save: () => Promise<void>) =>
  noteMachine.provide({ actors: { save: fromPromise(save) } });
const vmFor = (actor: ReturnType<typeof createActor<typeof noteMachine>>, ownership: ActorOwnership, hub = new MessageHub()) =>
  new WorkflowVM({ name: "note", actor, ownership, hub, dispatcher: NullDispatcher.INSTANCE });

describe("XState workflow recipe", () => {
  it("runs `after` delays on the injected scheduler and stops an owned actor", async () => {
    const scheduler = new VirtualTimeScheduler();
    const hub = new MessageHub();
    // docs-snippet:start xstate-use
    const actor = createActor(machineWith(() => Promise.resolve()), { clock: schedulerClock(scheduler) });
    const note = new WorkflowVM({ name: "note", actor, ownership: "owned", hub, dispatcher: NullDispatcher.INSTANCE });
    const save = note.commandFor({ type: "SAVE" });
    note.construct(); // starts the owned actor and shows its snapshot
    // docs-snippet:end xstate-use
    save.execute();
    expect(note.model.value).toBe("saving");
    expect(save.canExecute()).toBe(false);
    await flush();
    expect(note.model.value).toBe("saved");
    scheduler.maxFrames = 1_999;
    scheduler.flush();
    expect(note.model.value).toBe("saved");
    scheduler.maxFrames = 2_000;
    scheduler.flush();
    expect(note.model.value).toBe("editing");
    note.dispose();
    expect(actor.getSnapshot().status).toBe("stopped");
  });

  it("sends no lifecycle message for a workflow event", async () => {
    const hub = new MessageHub();
    let statusMessages = 0;
    hub.messages.subscribe((m) => void (isConstructionStatusChanged(m) && (statusMessages += 1)));
    const actor = createActor(machineWith(() => Promise.resolve()));
    const note = vmFor(actor, "owned", hub);
    note.construct();
    const before = statusMessages;
    actor.send({ type: "EDIT", text: "a" });
    actor.send({ type: "SAVE" });
    await flush();
    expect(statusMessages).toBe(before);
    note.dispose();
  });

  it("never starts or stops a borrowed actor, and detaches on destruct", () => {
    const actor = createActor(machineWith(() => Promise.resolve())).start();
    const note = vmFor(actor, "borrowed");
    note.construct();
    actor.send({ type: "EDIT", text: "a" });
    note.destruct();
    actor.send({ type: "EDIT", text: "b" });
    expect(note.model.context.text).toBe("a"); // detached
    note.construct();
    expect(note.model.context.text).toBe("b"); // reseeded
    note.dispose();
    expect(actor.getSnapshot().status).toBe("active");
    actor.stop();
  });
});
