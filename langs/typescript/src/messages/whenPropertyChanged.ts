/**
 * whenPropertyChanged — typed observable of PropertyChangedMessage events for a
 * specific sender + property (spec/03-messages.md §7.2).
 *
 * Replaces the hand-wired
 * `hub.messages.pipe(filter(m => m instanceof PropertyChangedMessage && m.sender === x && m.propertyName === "P"))`
 * filter that otherwise gets copy-pasted into every cross-VM binding. Unlike
 * {@link propertyValueChangedMessagesFor} (which maps to the property *value*),
 * this emits the matching message so the subscriber can react and read whatever
 * state it needs — mirroring the C# `IMessageHub.WhenPropertyChanged` helper.
 *
 * Informative-only (ADR-0032); the underlying `messages` stream is the
 * conformance-tested contract.
 *
 * See spec/03-messages.md §"Convenience helpers".
 */
import { filter, type Observable } from "rxjs";
import type { IMessageHub } from "../services/messageHub.js";
import { canonicalSender } from "./canonicalSender.js";
import { isPropertyChanged } from "./predicates.js";
import type { PropertyChangedMessage } from "./propertyChanged.js";
import { activatingSenderMessages } from "./senderMessages.js";

/**
 * Returns the stream of {@link PropertyChangedMessage} events published to `hub`
 * by `sender` for the property named `propertyName`. The sender is compared by
 * its canonical identity, so a forwarding decorator matches the messages of the
 * VM it wraps (spec/03 §7.2, ADR-0233).
 *
 * Pass an array to watch several properties of one sender (spec/03 §7.2,
 * ADR-0160): `whenPropertyChanged(hub, chart, ["plot", "range"])`. A message
 * matches when its `propertyName` equals any of the names. Each subscription
 * makes one subscription to the hub's sender-keyed route (`messagesFrom`),
 * or to `hub.messages` when the hub has no route, and each matching message is
 * emitted once, in hub order, even when its name appears more than once in the
 * array. The names are copied when the function is called, so a later change
 * to the array has no effect. A single string behaves as before.
 *
 * @param hub - The message hub to observe.
 * @param sender - The sender instance to match (identity check).
 * @param propertyName - Name of the property to match, or a non-empty array of
 *   names to match.
 * @throws RangeError if `propertyName` is an empty array.
 */
export function whenPropertyChanged<
  TSender extends object,
  TName extends keyof TSender & string,
>(
  hub: Pick<IMessageHub, "messages">,
  sender: TSender,
  propertyName: TName | readonly TName[],
): Observable<PropertyChangedMessage<unknown>>;
export function whenPropertyChanged(
  hub: Pick<IMessageHub, "messages">,
  sender: object,
  propertyName: string | readonly string[],
): Observable<PropertyChangedMessage<unknown>>;
export function whenPropertyChanged(
  hub: Pick<IMessageHub, "messages">,
  sender: object,
  propertyName: string | readonly string[],
): Observable<PropertyChangedMessage<unknown>> {
  const identity = canonicalSender(sender);
  if (typeof propertyName === "string") {
    return activatingSenderMessages(hub, sender).pipe(
      filter(
        (m): m is PropertyChangedMessage<unknown> =>
          isPropertyChanged(m, { sender: identity, propertyName }),
      ),
    );
  }
  if (propertyName.length === 0) {
    throw new RangeError("whenPropertyChanged requires at least one property name.");
  }
  const names: ReadonlySet<string> = new Set(propertyName);
  return activatingSenderMessages(hub, sender).pipe(
    filter(
      (m): m is PropertyChangedMessage<unknown> =>
        isPropertyChanged(m, { sender: identity }) && names.has(m.propertyName),
    ),
  );
}
