import type { Subscription } from "rxjs";
import type { IComponentVM } from "../components/types.js";
import { canonicalSender } from "./canonicalSender.js";
import { isPropertyChanged } from "./predicates.js";
import { senderMessages } from "./senderMessages.js";

export interface SubscribeValueOptions<TValue> {
  readonly equality?: (current: TValue, next: TValue) => boolean;
  readonly fireImmediately?: boolean;
}

export function subscribeValue<TSource extends IComponentVM, TValue>(
  source: TSource,
  selector: (source: TSource) => TValue,
  callback: (current: TValue, previous: TValue) => void,
  options?: SubscribeValueOptions<TValue>,
): Subscription {
  let current = selector(source);
  if (options?.fireImmediately === true) callback(current, current);
  const equality = options?.equality ?? Object.is;
  const identity = canonicalSender(source);

  return senderMessages(source.hub, source).subscribe((message) => {
    if (!isPropertyChanged(message, { sender: identity })) return;
    const next = selector(source);
    if (equality(current, next)) return;
    const previous = current;
    current = next;
    callback(next, previous);
  });
}
