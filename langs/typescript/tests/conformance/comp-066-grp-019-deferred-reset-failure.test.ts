/**
 * COMP-066 and GRP-019 — a deferred batch Reset failure after a failed
 * operation takes the stream-fed route (spec/06-composite-vm.md §4.1,
 * spec/07-group-vm.md §5, spec/03-messages.md §3.6 rule 4, ADR-0408).
 *
 * A local subscriber's failure already reaches rxjs `config.onUnhandledError`,
 * so the publication itself fails here: the hub's `send` throws on the
 * container's `Reset` message. The add's own error is thrown, and the `send`
 * error reaches `config.onUnhandledError`.
 */
import { describe, expect, it } from "vitest";
import {
  CollectionChangedMessage,
  ComponentVM,
  CompositeVM,
  GroupVM,
  MessageHub,
  RxDispatcher,
  type CollectionChangedEvent,
  type IMessage,
} from "../../src/index.js";
import { withUnhandledErrors } from "../support/helpers.js";

/** A hub whose `send` throws on the `Reset` message of one sender. */
class ResetSendFailsHub extends MessageHub {
  readonly sendError = new Error("hub send of the Reset failed");
  failingSender: unknown = null;

  override send(message: IMessage): void {
    if (
      message instanceof CollectionChangedMessage &&
      message.action === "reset" &&
      message.sender === this.failingSender
    ) {
      throw this.sendError;
    }
    super.send(message);
  }
}

type Kind = "composite" | "group";

function reportsTheResetFailure(kind: Kind): void {
  it("throws the add's error and reports the deferred Reset's failure as unhandled", async () => {
    const hub = new ResetSendFailsHub();
    const dispatcher = RxDispatcher.immediate();
    const child = (name: string, onConstruct: () => void = () => {}): ComponentVM =>
      ComponentVM.builder().name(name).services(hub, dispatcher).onConstruct(onConstruct).build();
    const members = [child("x"), child("y")];
    const c =
      kind === "composite"
        ? CompositeVM.builder<ComponentVM>()
            .name("p")
            .services(hub, dispatcher)
            .children(() => members)
            .autoConstructOnAdd(true)
            .build()
        : GroupVM.builder<ComponentVM>()
            .name("g")
            .services(hub, dispatcher)
            .children(() => members)
            .autoConstructOnAdd(true)
            .build();
    c.construct();
    hub.failingSender = c;

    const batch = c.batchUpdate();
    c.move(0, 1); // suppressed, so the batch is dirty
    const resets: CollectionChangedEvent[] = [];
    c.collectionChanged.subscribe((event) => {
      if (event.action === "reset") resets.push(event);
    });
    const constructError = new Error("construct failed");
    // The hook completes the batch inside the add's transaction, so the Reset waits.
    const v = child("v", () => {
      batch.dispose();
      throw constructError;
    });

    let thrown: unknown;
    const unhandled = await withUnhandledErrors(() => {
      try {
        c.add(v);
      } catch (error) {
        thrown = error;
      }
    });

    expect(thrown).toBe(constructError);
    expect(resets).toHaveLength(1);
    expect(c.snapshot()).not.toContain(v);
    expect(unhandled).toHaveLength(1);
    expect(unhandled[0]).toBe(hub.sendError);
  });
}

describe("COMP-066", () => {
  reportsTheResetFailure("composite");
});

describe("GRP-019", () => {
  reportsTheResetFailure("group");
});
