/**
 * The stream that a sender-scoped helper subscribes to (spec/03-messages.md §3.7).
 *
 * A hub that offers the sender-keyed route delivers only the messages of `sender`,
 * so one send does not run a filter per subscription. A custom hub without
 * `messagesFrom` keeps the full `messages` stream, and the helper filters it by
 * sender as before.
 */
import { defer, type Observable } from "rxjs";
import { activateSender } from "../reactive/senderActivation.js";
import type { IMessageHub } from "../services/messageHub.js";
import type { IMessage } from "./types.js";

// The helpers keep their public `Pick<IMessageHub, "messages">` parameter, so the
// optional route is read here, not declared in their signatures.
export function senderMessages(
  hub: Pick<IMessageHub, "messages"> & Partial<Pick<IMessageHub, "messagesFrom">>,
  sender: object,
): Observable<IMessage> {
  return hub.messagesFrom ? hub.messagesFrom(sender) : hub.messages;
}

/**
 * The same stream, for a helper that names `sender` to its subscriber. Each subscription first activates the
 * view-model that `sender` stands for: trigger (f) of registered reactive state (R4.2).
 */
export function activatingSenderMessages(
  hub: Pick<IMessageHub, "messages">,
  sender: object,
): Observable<IMessage> {
  const messages = senderMessages(hub, sender);
  return defer(() => {
    activateSender(sender);
    return messages;
  });
}
