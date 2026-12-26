import { describe, expect, it } from "vitest";
import { MessageHub } from "../../src/index.js";

/** Subscribes to both streams of `hub` and returns the completions, in order. */
function completionsOf(hub: MessageHub): string[] {
  const completed: string[] = [];
  hub.messages.subscribe({ complete: () => completed.push("messages") });
  hub.messagesFrom({}).subscribe({ complete: () => completed.push("keyed") });
  return completed;
}

describe("MessageHub disposal outside a delivery", () => {
  it("completes the stream before dispose() returns", () => {
    const hub = new MessageHub();
    const completed = completionsOf(hub);

    hub.dispose();

    expect(completed).toEqual(["messages", "keyed"]);
  });

  it("completes the stream before dispose() returns inside a batch body", () => {
    const hub = new MessageHub();
    const completed = completionsOf(hub);
    let atReturn: string[] = [];

    hub.batch(() => {
      hub.send({ senderName: "A", sender: {} });
      hub.dispose();
      atReturn = [...completed];
    });

    expect(atReturn).toEqual(["messages", "keyed"]);
    expect(completed).toHaveLength(2);
  });
});
