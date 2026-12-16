// Typed property-name overloads of whenPropertyChanged and isPropertyChanged
// (ADR-0344). Every string call still compiles and matches as before.

import { describe, expect, it } from "vitest";
import { isPropertyChanged } from "../../../src/messages/predicates.js";
import { PropertyChangedMessage } from "../../../src/messages/propertyChanged.js";
import type { IMessage } from "../../../src/messages/types.js";
import { whenPropertyChanged } from "../../../src/messages/whenPropertyChanged.js";
import { MessageHub } from "../../../src/services/messageHub.js";

class Editor {
  model = 1;
  isValid = true;
}

describe("typed property names (ADR-0344)", () => {
  it("compiles typed, array, widened and misspelled names and matches by string", () => {
    const hub = new MessageHub();
    const editor = new Editor();
    const names: string = "isValid";
    const seen: string[] = [];
    const subscriptions = [
      whenPropertyChanged(hub, editor, "model"),
      whenPropertyChanged(hub, editor, ["model", "isValid"]),
      whenPropertyChanged(hub, editor, names),
      whenPropertyChanged(hub, editor, "modle"),
    ].map((stream) => stream.subscribe((m) => seen.push(m.propertyName)));

    hub.send(PropertyChangedMessage.create(editor, "Editor", "model"));
    expect(seen).toEqual(["model", "model"]);

    hub.send(PropertyChangedMessage.create(editor, "Editor", "isValid"));
    expect(seen).toEqual(["model", "model", "isValid", "isValid"]);

    for (const subscription of subscriptions) subscription.unsubscribe();
  });

  it("isPropertyChanged accepts a typed name and still matches a misspelled string", () => {
    const editor = new Editor();
    const message: IMessage = PropertyChangedMessage.create(editor, "Editor", "model");
    const typed = isPropertyChanged(message, { sender: editor, propertyName: "model" });
    const misspelled = isPropertyChanged(message, { sender: editor, propertyName: "modle" });
    expect(typed).toBe(true);
    expect(misspelled).toBe(false);
  });
});
