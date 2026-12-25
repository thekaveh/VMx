import { Subject, Observable } from "rxjs";
import { canonicalSender } from "../messages/canonicalSender.js";
import type { IMessage } from "../messages/types.js";
import { setHubDevelopmentDiagnostics } from "../reactive/diagnostics.js";
import { nativeTracking } from "../reactive/nativeSwitch.js";
import { NODE_DEVELOPMENT_DIAGNOSTICS } from "./developmentDefault.js";

export interface IMessageHub {
  readonly messages: Observable<IMessage>;
  /**
   * Sender-keyed route (spec/03-messages.md §3.7): the messages whose sender is
   * the canonical identity of `sender`. Optional, so a released custom hub stays
   * source-compatible; the sender-scoped helpers filter `messages` when it is absent.
   */
  messagesFrom?(sender: object): Observable<IMessage>;
  send(message: IMessage): void;
}

/** Additive capability for hubs that support lossless message transactions. */
export interface ITransactionalMessageHub extends IMessageHub {
  batch(transaction: () => void): void;
}

export interface MessageHubOptions {
  /**
   * Enable the bounded development cycle diagnostic. Node development/test
   * processes enable it automatically; browser hosts opt in because the web
   * platform has no standard development-mode flag.
   */
  readonly developmentDiagnostics?: boolean;
}

const DEVELOPMENT_DRAIN_LIMIT = 10_000;

/** Test seam: reads a hub's sender-keyed route. Set by the class static block below. */
let readRouteForTesting: ((hub: MessageHub) => ReadonlyMap<unknown, unknown>) | undefined;

/**
 * MessageHub — hot Subject-backed pub/sub stream for IMessage events.
 *
 * See spec/03-messages.md for the hub contract (HUB-001..HUB-013).
 *
 * HUB-007: a subscriber throwing in its next handler must not break other
 * subscribers or stop the hub. rxjs v7 isolates observer failures and reports
 * them through config.onUnhandledError asynchronously; tests that intentionally
 * throw opt into scoped suppression in tests/setup.ts.
 */
export class MessageHub implements ITransactionalMessageHub {
  static {
    readRouteForTesting = (hub) => hub.#route;
    // Registered reactive state: a view-model's development switch follows its hub's (R19.11).
    setHubDevelopmentDiagnostics((hub) => (#developmentDiagnostics in hub ? hub.#developmentDiagnostics : null));
  }

  readonly #subject = new Subject<IMessage>();
  readonly #messages: Observable<IMessage> = this.#subject.asObservable();
  /** Keyed by canonical sender identity; an entry exists only while it has subscribers. */
  readonly #route = new Map<unknown, Subject<IMessage>>();
  readonly #pending: IMessage[] = [];
  readonly #developmentDiagnostics: boolean;
  #pendingHead = 0;
  #disposed = false;
  #draining = false;
  #batchDepth = 0;
  /** Counts deliveries; a keyed subscription skips the delivery it joined during. */
  #deliverySeq = 0;

  constructor(options: MessageHubOptions = {}) {
    this.#developmentDiagnostics =
      options.developmentDiagnostics ?? NODE_DEVELOPMENT_DIAGNOSTICS;
  }

  get messages(): Observable<IMessage> {
    // Per HUB-007: each subscriber is isolated by rxjs observer boundaries.
    return this.#messages;
  }

  /**
   * Sender-keyed route (spec/03-messages.md §3.7). The sender is resolved to its
   * canonical identity once, here; each delivery then reaches only the subscribers
   * of that identity. A subscriber added during a delivery does not receive it.
   */
  messagesFrom(sender: object): Observable<IMessage> {
    const identity = canonicalSender(sender);
    return new Observable<IMessage>((subscriber) => {
      if (this.#disposed) {
        subscriber.complete();
        return undefined;
      }
      let entry = this.#route.get(identity);
      if (entry === undefined) {
        entry = new Subject<IMessage>();
        this.#route.set(identity, entry);
      }
      const routed = entry;
      const joinedAt = this.#deliverySeq;
      // The keyed subject is the rxjs boundary, so a throwing subscriber is
      // isolated exactly as it is on the `messages` stream (HUB-007).
      const subscription = routed.subscribe({
        next: (message) => {
          if (this.#deliverySeq !== joinedAt) subscriber.next(message);
        },
        complete: () => subscriber.complete(),
      });
      return () => {
        subscription.unsubscribe();
        if (!routed.observed && this.#route.get(identity) === routed) {
          this.#route.delete(identity);
        }
      };
    });
  }

  send(message: IMessage): void {
    if (this.#disposed) return;
    this.#pending.push(message);
    if (this.#batchDepth === 0 && !this.#draining) this.#drain();
  }

  batch(transaction: () => void): void {
    this.#batchDepth++;
    let callbackFailed = false;
    let callbackError: unknown;
    try {
      transaction();
    } catch (error) {
      callbackFailed = true;
      callbackError = error;
    }

    this.#batchDepth--;
    let drainFailed = false;
    let drainError: unknown;
    if (this.#batchDepth === 0 && !this.#disposed && !this.#draining) {
      try {
        this.#drain();
      } catch (error) {
        drainFailed = true;
        drainError = error;
      }
    }

    if (callbackFailed) throw callbackError;
    if (drainFailed) throw drainError;
  }

  /**
   * Delivers one message to the `messages` stream, then to the keyed route.
   * `messages` subscribers run first, so a `messages` subscriber that a keyed
   * subscriber adds during this delivery is not in the rxjs snapshot. A keyed
   * subscription made during this delivery, by either kind of subscriber,
   * skips it because of the delivery stamp (spec/03-messages.md §3.1, §3.7
   * rule 4). The order between the two is not fixed (§3.7 rule 3).
   */
  #deliver(message: IMessage): void {
    this.#deliverySeq++;
    this.#subject.next(message);
    if (this.#route.size > 0) this.#route.get(message.sender)?.next(message);
  }

  #drain(): void {
    const native = nativeTracking;
    if (native === null) this.#drainNow();
    // R5.8: a delivery runs untracked, so an observer never records into the frame of the code that sent.
    else native.untracked(() => {
      this.#drainNow();
    });
  }

  #drainNow(): void {
    this.#draining = true;
    let delivered = 0;
    const messageTypes = new Set<string>();
    try {
      while (!this.#disposed && this.#pendingHead < this.#pending.length) {
        const message = this.#pending[this.#pendingHead++];
        if (message === undefined) continue;
        if (this.#developmentDiagnostics) {
          messageTypes.add(message.constructor.name || "IMessage");
        }
        this.#deliver(message);
        if (this.#developmentDiagnostics) {
          delivered++;
          if (delivered >= DEVELOPMENT_DRAIN_LIMIT && this.#pendingHead < this.#pending.length) {
            for (let i = this.#pendingHead; i < this.#pending.length; i++) {
              const pending = this.#pending[i];
              if (pending !== undefined) messageTypes.add(pending.constructor.name || "IMessage");
            }
            this.#pending.length = 0;
            this.#pendingHead = 0;
            throw new Error(
              `MessageHub drain exceeded ${String(DEVELOPMENT_DRAIN_LIMIT)} messages; ` +
              `possible publish cycle involving: ${[...messageTypes].sort().join(", ")}`,
            );
          }
        }
      }
    } finally {
      if (this.#disposed || this.#pendingHead >= this.#pending.length) {
        this.#pending.length = 0;
        this.#pendingHead = 0;
      }
      this.#draining = false;
      if (this.#disposed) this.#complete();
    }
  }

  /**
   * Drops the queued messages and completes the stream. A call from inside a
   * delivery returns first: the current message reaches the remaining
   * subscribers, and then the drain completes the stream (spec/03-messages.md
   * §3.8 rule 2).
   */
  dispose(): void {
    if (this.#disposed) return;
    this.#disposed = true;
    this.#pending.length = 0;
    this.#pendingHead = 0;
    if (!this.#draining) this.#complete();
  }

  /** Completes the `messages` stream and each keyed entry. Runs once per hub. */
  #complete(): void {
    this.#subject.complete();
    const routed = [...this.#route.values()];
    this.#route.clear();
    for (const entry of routed) entry.complete();
  }
}

/**
 * Test seam (not exported from the package index): the number of senders that
 * hold a keyed entry on `hub`.
 * @internal
 */
export function keyedSenderCountForTesting(hub: MessageHub): number {
  return readRouteForTesting?.(hub).size ?? 0;
}

/**
 * Test seam (not exported from the package index): whether the sender-keyed route
 * of `hub` is attached, that is, holds at least one keyed entry (spec/03 §3.7 rule 5).
 * @internal
 */
export function isRouteAttachedForTesting(hub: MessageHub): boolean {
  return keyedSenderCountForTesting(hub) > 0;
}
