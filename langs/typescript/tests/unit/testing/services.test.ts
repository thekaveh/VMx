import { Subscription } from "rxjs";
import { describe, expect, it } from "vitest";
import { PropertyChangedMessage } from "../../../src/messages/propertyChanged.js";
import {
  ManualDispatcher,
  RecordingMessageHub,
  createTestServices,
} from "../../../src/testing/index.js";

const sender = { name: "subject" };
const changed = (propertyName: string) =>
  PropertyChangedMessage.create(sender, "Subject", propertyName);

describe("RecordingMessageHub", () => {
  it("records delivered messages in reentrant drain order", () => {
    const hub = new RecordingMessageHub();
    const seen: string[] = [];
    const subscription = hub.messages.subscribe((message) => {
      if (!(message instanceof PropertyChangedMessage)) return;
      seen.push(message.propertyName);
      if (message.propertyName === "first") hub.send(changed("second"));
    });

    hub.send(changed("first"));

    expect(seen).toEqual(["first", "second"]);
    expect(hub.records.map((message) => (message as PropertyChangedMessage<object>).propertyName))
      .toEqual(["first", "second"]);
    subscription.unsubscribe();
    hub.dispose();
  });

  it("defers nested batches and exposes immutable copied snapshots", () => {
    const hub = new RecordingMessageHub();
    let duringBatch: readonly unknown[] = [];

    hub.batch(() => {
      hub.send(changed("first"));
      hub.batch(() => hub.send(changed("second")));
      duringBatch = hub.records;
    });

    expect(duringBatch).toEqual([]);
    const snapshot = hub.records;
    expect(snapshot).toHaveLength(2);
    hub.clear();
    expect(hub.records).toEqual([]);
    expect(snapshot).toHaveLength(2);
    hub.dispose();
  });

  it("is inert after idempotent disposal", () => {
    const hub = new RecordingMessageHub();
    let completed = 0;
    hub.messages.subscribe({ complete: () => completed++ });

    hub.dispose();
    hub.dispose();
    hub.send(changed("ignored"));
    hub.batch(() => hub.send(changed("alsoIgnored")));

    expect(completed).toBe(1);
    expect(hub.records).toEqual([]);
  });

  it("runs a batch body after disposal and records nothing", () => {
    const hub = new RecordingMessageHub();
    hub.dispose();
    let ran = 0;

    hub.batch(() => {
      ran++;
      hub.send(changed("afterDisposal"));
    });

    expect(ran).toBe(1);
    expect(hub.records).toEqual([]);
  });

  it("propagates a batch body error after disposal", () => {
    const hub = new RecordingMessageHub();
    hub.dispose();
    const failure = new Error("x");
    let thrown: unknown;

    try {
      hub.batch(() => {
        throw failure;
      });
    } catch (error) {
      thrown = error;
    }

    expect(thrown).toBe(failure);
  });

  it("offers the sender-keyed route of the hub it wraps", () => {
    const hub = new RecordingMessageHub();
    const other = { name: "other" };
    const routed: string[] = [];
    const subscription = hub.messagesFrom(sender).subscribe((message) => {
      routed.push((message as PropertyChangedMessage<object>).propertyName);
    });

    hub.send(changed("mine"));
    hub.send(PropertyChangedMessage.create(other, "Other", "theirs"));

    expect(routed).toEqual(["mine"]);
    expect(hub.records).toHaveLength(2);
    subscription.unsubscribe();
    hub.dispose();
  });

  it("completes a route subscription made after disposal", () => {
    const hub = new RecordingMessageHub();
    hub.dispose();
    let completed = 0;
    hub.messagesFrom(sender).subscribe({ complete: () => completed++ });
    expect(completed).toBe(1);
  });
});

describe("ManualDispatcher", () => {
  it("keeps foreground and background queues ordered and independent", () => {
    const dispatcher = new ManualDispatcher();
    const seen: string[] = [];
    dispatcher.background.schedule(() => seen.push("background-1"));
    dispatcher.foreground.schedule(() => seen.push("foreground-1"));
    dispatcher.background.schedule(() => seen.push("background-2"));

    expect(seen).toEqual([]);
    dispatcher.flushForeground();
    expect(seen).toEqual(["foreground-1"]);
    dispatcher.flushBackground();
    expect(seen).toEqual(["foreground-1", "background-1", "background-2"]);
    dispatcher.dispose();
  });

  it("flushes both queues and cancels pending or future work on disposal", () => {
    const dispatcher = new ManualDispatcher();
    const seen: string[] = [];
    dispatcher.foreground.schedule(() => seen.push("foreground"));
    dispatcher.background.schedule(() => seen.push("background"));

    dispatcher.flushAll();
    expect(seen).toEqual(["foreground", "background"]);

    dispatcher.foreground.schedule(() => seen.push("cancelled"));
    dispatcher.dispose();
    dispatcher.dispose();
    expect(dispatcher.background.schedule(() => seen.push("ignored")))
      .toBe(Subscription.EMPTY);
    dispatcher.flushAll();
    expect(seen).toEqual(["foreground", "background"]);
  });

  it("counts queued work per queue until a flush", () => {
    const dispatcher = new ManualDispatcher();
    dispatcher.foreground.schedule(() => undefined);
    dispatcher.foreground.schedule(() => undefined);
    dispatcher.background.schedule(() => undefined);

    expect(dispatcher.foregroundQueuedCount).toBe(2);
    expect(dispatcher.backgroundQueuedCount).toBe(1);
    expect(dispatcher.queuedCount).toBe(3);
    dispatcher.flushForeground();
    expect(dispatcher.foregroundQueuedCount).toBe(0);
    expect(dispatcher.backgroundQueuedCount).toBe(1);
    expect(dispatcher.queuedCount).toBe(1);
    dispatcher.flushBackground();
    expect(dispatcher.queuedCount).toBe(0);
    dispatcher.dispose();
  });

  it("counts a delayed action and drops a cancelled one", () => {
    const dispatcher = new ManualDispatcher();
    const seen: string[] = [];
    dispatcher.foreground.schedule(() => seen.push("delayed"), 10);
    dispatcher.foreground.schedule(() => seen.push("cancelled"), 0).unsubscribe();

    expect(dispatcher.foregroundQueuedCount).toBe(1);
    dispatcher.flushForeground();
    expect(seen).toEqual(["delayed"]);
    expect(dispatcher.foregroundQueuedCount).toBe(0);
    dispatcher.dispose();
  });

  it("reports zero queued work after disposal", () => {
    const dispatcher = new ManualDispatcher();
    dispatcher.foreground.schedule(() => undefined);
    dispatcher.background.schedule(() => undefined);

    dispatcher.dispose();
    expect(dispatcher.queuedCount).toBe(0);
    expect(dispatcher.foregroundQueuedCount).toBe(0);
    expect(dispatcher.backgroundQueuedCount).toBe(0);
  });
});

describe("createTestServices", () => {
  it("returns an owned recording hub and synchronous dispatcher", () => {
    const services = createTestServices();
    const seen: string[] = [];

    services.dispatcher.background.schedule(() => seen.push("ran"));
    services.hub.send(changed("name"));

    expect(seen).toEqual(["ran"]);
    expect(services.hub.records).toHaveLength(1);
    services.dispose();
    services.dispose();
  });

  it("runs a hub batch body after services disposal", () => {
    const services = createTestServices();
    services.dispose();
    let ran = 0;

    services.hub.batch(() => {
      ran++;
      services.hub.send(changed("afterDisposal"));
    });

    expect(ran).toBe(1);
    expect(services.hub.records).toEqual([]);
  });
});
