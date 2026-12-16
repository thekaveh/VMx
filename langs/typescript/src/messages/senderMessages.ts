/**
 * The stream that a sender-scoped helper subscribes to (spec/03-messages.md §3.7).
 *
 * A hub that offers the sender-keyed route delivers only the messages of `sender`,
 * so one send does not run a filter per subscription. A custom hub without
 * `messagesFrom` keeps the full `messages` stream, and the helper filters it by
 * sender as before.
 */
import type { Observable } from "rxjs";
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
