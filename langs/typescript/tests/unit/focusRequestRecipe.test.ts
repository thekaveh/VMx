/**
 * Executable form of the focus request recipe in
 * docs/content/integration/index.md, section 9.1.12 (#413). The docs-snippet
 * regions are shown there verbatim, dedented, and `make docs-check` keeps them
 * equal. No conformance ID: this is a recipe over ComponentVMBase, not a primitive.
 */
import { Subject, type Observable } from "rxjs";
import { describe, expect, it } from "vitest";
import {
  ComponentVMBase,
  MessageHub,
  RxDispatcher,
  ViewModelType,
} from "../../src/index.js";

// docs-snippet:start focus-request
// App code, not a VMx type. One pending request; a target takes it once.
class FocusRequests<TKey> {
  #pending: TKey | null = null;
  readonly #requested = new Subject<void>();

  get pending(): TKey | null { return this.#pending; }
  get requested(): Observable<void> { return this.#requested.asObservable(); }

  request(key: TKey): void {
    this.#pending = key; // A newer request replaces an untaken one.
    this.#requested.next();
  }

  consume(key: TKey): boolean { // The matching target takes it once.
    if (this.#pending === null || this.#pending !== key) return false;
    this.#pending = null;
    return true;
  }

  consumeAny(): TKey | null { // The fallback owner takes what is left.
    const key = this.#pending;
    this.#pending = null;
    return key;
  }

  clear(): void { this.#pending = null; } // The view detached.

  dispose(): void {
    this.#pending = null;
    this.#requested.complete();
  }
}
// docs-snippet:end focus-request

// docs-snippet:start focus-request-owner
class NoteEditorVM extends ComponentVMBase {
  readonly focus = this.own(new FocusRequests<"title" | "body">());

  get type(): ViewModelType {
    return ViewModelType.Component;
  }

  rejectApproval(): void {
    this.focus.request("title");
  }
}
// docs-snippet:end focus-request-owner

describe("focus request recipe", () => {
  it("consumes a pending request once, for the matching target", () => {
    const focus = new FocusRequests<string>();
    focus.request("title");
    expect(focus.consume("title")).toBe(true);
    expect(focus.consume("title")).toBe(false);
  });

  it("keeps the request when another target asks", () => {
    const focus = new FocusRequests<string>();
    focus.request("title");
    expect(focus.consume("body")).toBe(false);
    expect(focus.pending).toBe("title");
  });

  it("lets a newer request replace an untaken one", () => {
    const focus = new FocusRequests<string>();
    focus.request("title");
    focus.request("body");
    expect(focus.consume("title")).toBe(false);
    expect(focus.consume("body")).toBe(true);
  });

  it("gives the fallback owner what no target took, once", () => {
    const focus = new FocusRequests<string>();
    focus.request("title");
    expect(focus.consumeAny()).toBe("title");
    expect(focus.consumeAny()).toBeNull();
  });

  it("drops a request on clear, so a later mount steals no focus", () => {
    const focus = new FocusRequests<string>();
    focus.request("title");
    focus.clear();
    expect(focus.consume("title")).toBe(false);
  });

  it("serves a request made before its field mounted, once", () => {
    const focus = new FocusRequests<string>();
    const focused: string[] = [];
    // The mount effect of a field: subscribe, then ask once.
    const mountField = (key: string): void => {
      const take = (): void => {
        if (focus.consume(key)) focused.push(key);
      };
      focus.requested.subscribe(take);
      take();
    };
    focus.request("title");
    mountField("body");
    expect(focused).toEqual([]);
    mountField("title");
    mountField("title");
    expect(focused).toEqual(["title"]);
  });

  it("notifies once per request", () => {
    const focus = new FocusRequests<string>();
    let notified = 0;
    focus.requested.subscribe(() => {
      notified += 1;
    });
    focus.request("title");
    focus.request("body");
    expect(notified).toBe(2);
  });

  it("clears the request and completes the stream when the owner disposes", () => {
    const vm = new NoteEditorVM({ name: "editor", hub: new MessageHub(), dispatcher: RxDispatcher.immediate() });
    vm.rejectApproval();
    expect(vm.focus.pending).toBe("title");
    let completed = false;
    vm.focus.requested.subscribe({
      complete: () => {
        completed = true;
      },
    });
    vm.dispose();
    expect(vm.focus.pending).toBeNull();
    expect(completed).toBe(true);
  });

  it("notifies the targets before a fallback that subscribes later", () => {
    const focus = new FocusRequests<string>();
    const order: string[] = [];
    focus.requested.subscribe(() => {
      order.push("target");
      focus.consume("title");
    });
    focus.requested.subscribe(() => {
      order.push("fallback");
      const left = focus.consumeAny();
      if (left !== null) order.push(left);
    });
    focus.request("title");
    expect(order).toEqual(["target", "fallback"]);
  });
});
