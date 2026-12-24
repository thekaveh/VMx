import { Observable, type Subscriber } from "rxjs";

/** One subscriber, with the values that it has not received yet. */
interface Inbox<T> {
  readonly subscriber: Subscriber<T>;
  readonly pending: T[];
  busy: boolean;
  completed: boolean;
}

/**
 * The stream behind `DerivedProperty.values` (spec/15 §4.3, ADR-0450): it replays the current value to each new
 * subscriber, then delivers each later value.
 *
 * `set` puts a value into every inbox, and `deliver` empties the inboxes, so the property can deliver `valueChanged`
 * between them. An inbox is emptied by one call at a time. A value that a subscriber stores during a delivery
 * therefore arrives after the value that it handles, and no subscriber receives an older value last. An rxjs
 * `ReplaySubject` gives neither: a nested `next` overtakes the outer one for the later subscribers.
 */
export class CurrentValueStream<T> {
  /** The current value in an array, because `undefined` is a value; null before the first value and once complete. */
  #current: readonly [T] | null = null;
  /** Replaced and never changed in place, so a delivery can loop over it while a subscriber comes or goes. */
  #inboxes: readonly Inbox<T>[] = [];
  #completed = false;

  asObservable(): Observable<T> {
    return new Observable((subscriber) => {
      if (this.#completed) {
        subscriber.complete();
        return;
      }
      const inbox: Inbox<T> = {
        subscriber,
        pending: [...(this.#current ?? [])],
        busy: false,
        completed: false,
      };
      this.#inboxes = [...this.#inboxes, inbox];
      subscriber.add(() => {
        this.#inboxes = this.#inboxes.filter((other) => other !== inbox);
      });
      empty(inbox);
    });
  }

  /** Stores the current value and puts it into every inbox. Call {@link deliver} after it. */
  set(value: T): void {
    this.#current = [value];
    for (const inbox of this.#inboxes) inbox.pending.push(value);
  }

  deliver(): void {
    this.#inboxes.forEach(empty);
  }

  /** Releases the current value, delivers what the inboxes still hold, then completes each subscriber. */
  complete(): void {
    const inboxes = this.#inboxes;
    this.#completed = true;
    this.#current = null;
    this.#inboxes = [];
    for (const inbox of inboxes) {
      inbox.completed = true;
      empty(inbox);
    }
  }
}

/** Delivers the pending values in order, unless a call further up the stack already does. */
function empty<T>(inbox: Inbox<T>): void {
  if (inbox.busy) return;
  const { subscriber, pending } = inbox;
  inbox.busy = true;
  while (pending.length > 0 && !subscriber.closed) subscriber.next(pending.shift() as T);
  inbox.busy = false;
  if (inbox.completed && !subscriber.closed) subscriber.complete();
}
